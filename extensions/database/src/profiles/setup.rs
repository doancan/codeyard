//! Adding a server connection, one prompt at a time. Esc on a later step goes back to the one before with its answer
//! kept (Esc on the first cancels), and an answer that cannot be used reopens its prompt with the reason and the text.

use codeyard_extension::prelude::*;

use super::{
    CredentialChange, Environment, Transport, TransportPolicy, apply_transport, choose_environment, choose_transport, cleanup_credentials, parse,
    persist_credential, prompt_name, prompt_new_credential, set_environment,
};
use crate::driver::{Engine, Profile};

const PORT: &str = "Port must be a number from 1 to 65535.";
const DATABASE: &str = "Add the database name after a space.";
const USER: &str = "Add the user before @.";
const SERVER: &str = "Add the server after @.";
const PASSWORD: &str = "Leave the password out of the address. You enter it in the next step.";

#[derive(Clone, Copy)]
enum Step {
    Engine,
    Address,
    Name,
    Environment,
    Transport,
}

pub(super) async fn add(ctx: &Context) -> Result<Option<Profile>> {
    cleanup_credentials(ctx).await;
    let mut engine = None;
    let mut address: Option<String> = None;
    let mut name: Option<String> = None;
    let mut environment = Environment::default();
    let mut transport: Option<Transport> = None;
    let mut step = Step::Engine;
    loop {
        step = match step {
            Step::Engine => match choose_engine(ctx, engine).await? {
                Some(chosen) => {
                    engine = Some(chosen);
                    Step::Address
                }
                None => return Ok(None),
            },
            Step::Address => match ask_address(ctx, engine.unwrap_or(Engine::Postgres), address.clone()).await? {
                Some((text, _)) => {
                    address = Some(text);
                    Step::Name
                }
                None => Step::Engine,
            },
            Step::Name => {
                let suggested = match &name {
                    Some(name) => name.clone(),
                    None => profile(engine, address.as_deref(), None, environment)?.name,
                };
                match prompt_name(ctx, &suggested).await? {
                    Some(answer) => {
                        name = Some(answer);
                        Step::Environment
                    }
                    None => Step::Address,
                }
            }
            Step::Environment => match choose_environment(ctx, environment).await? {
                Some(chosen) => {
                    environment = chosen;
                    Step::Transport
                }
                None => Step::Name,
            },
            Step::Transport => {
                // Built again from the answers on every pass, so a choice made before going back does not linger.
                let mut candidate = profile(engine, address.as_deref(), name.as_deref(), environment)?;
                let Some(mode) = choose_transport(ctx, &candidate, TransportPolicy::New, transport).await? else {
                    step = Step::Environment;
                    continue;
                };
                transport = Some(mode);
                if apply_transport(ctx, &mut candidate, mode).await?
                    && let Some(credential) = prompt_new_credential(ctx, &candidate).await?
                {
                    return persist_credential(ctx, candidate, CredentialChange::New { source: None }, &credential).await.map(Some);
                }
                Step::Transport
            }
        };
    }
}

fn profile(engine: Option<Engine>, address: Option<&str>, name: Option<&str>, environment: Environment) -> Result<Profile> {
    let mut profile = parse(address.unwrap_or_default(), engine.unwrap_or(Engine::Postgres))?;
    if let Some(name) = name {
        profile.name = name.to_owned();
    }
    set_environment(&mut profile, environment);
    Ok(profile)
}

async fn choose_engine(ctx: &Context, previous: Option<Engine>) -> Result<Option<Engine>> {
    let engines = [(Engine::Postgres, "PostgreSQL"), (Engine::Mysql, "MySQL")];
    let items = engines.map(|(engine, label)| PickItem { label: label.into(), detail: None, picked: previous == Some(engine) });
    let options = PickOptions { title: Some("Database engine".into()), ..Default::default() };
    Ok(ctx.quick_pick(items, options).await?.and_then(|index| engines.get(index)).map(|(engine, _)| *engine))
}

/// The server, user and database as one line, with an example for the engine. Returns the text as typed with the profile it describes.
/// Codeyard draws the prompt in the empty field, so the example is in the prompt as well as in `placeholder`.
pub(super) async fn ask_address(ctx: &Context, engine: Engine, value: Option<String>) -> Result<Option<(String, Profile)>> {
    let port = if engine == Engine::Mysql { 3306 } else { 5432 };
    let example = format!("user@db.example.com:{port} sales");
    let options = InputOptions { prompt: Some(format!("Server and database, such as {example}")), placeholder: Some(example), value, ..Default::default() };
    ask_refilled(ctx, options, |text| parse(text, engine), without_password).await
}

/// `text` with any password taken out of its user part (`alice:secret@host` becomes `alice@host`), in the short form or a
/// URL, so a refused address is never put back on screen with a password in it. What follows the last `@` is the host;
/// before it, the user name runs to the first `:` (it may hold `@` itself, as `user@server` does) and the password is the
/// rest, whatever it holds (whitespace, `/`, `?`, `#`, `:`, `@`). Without a `:` before the last `@` there is no password.
/// An odd address may lose more than its password, never less.
pub(crate) fn without_password(text: &str) -> String {
    let start = text.find("://").map_or(0, |scheme| scheme + 3);
    let rest = &text[start..];
    let Some(last_at) = rest.rfind('@') else { return text.to_owned() };
    let Some(colon) = rest[..last_at].find(':') else { return text.to_owned() };
    format!("{}{}", &text[..start + colon], &rest[last_at..])
}

/// Ask until `check` accepts the answer or the prompt is dismissed. A refused answer reopens the prompt with the answer to
/// fix and the reason as its prompt. Codeyard hides the prompt while the field has text, so the reason is also a notice.
pub(super) async fn ask<T>(ctx: &Context, options: InputOptions, check: impl Fn(&str) -> Result<T>) -> Result<Option<(String, T)>> {
    ask_refilled(ctx, options, check, str::to_owned).await
}

/// `ask`, refilling a refused answer as `refill` gives it back.
async fn ask_refilled<T>(
    ctx: &Context,
    mut options: InputOptions,
    check: impl Fn(&str) -> Result<T>,
    refill: impl Fn(&str) -> String,
) -> Result<Option<(String, T)>> {
    loop {
        let Some(text) = ctx.input(options.clone()).await? else { return Ok(None) };
        match check(&text) {
            Ok(value) => return Ok(Some((text, value))),
            Err(Error::Invalid(problem)) => {
                ctx.notice(&problem);
                options.prompt = Some(problem);
                options.value = Some(refill(&text));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Which part of `user@host:port database` is missing or wrong, for the short form only (a URL gets the general message).
pub(super) fn address_problem(text: &str) -> Option<&'static str> {
    let (address, database) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let Some((user, server)) = address.rsplit_once('@') else { return Some(USER) };
    if user.is_empty() {
        return Some(USER);
    }
    if user.contains(':') {
        return Some(PASSWORD);
    }
    let (host, port) = match server.strip_prefix('[') {
        Some(bracketed) => match bracketed.split_once(']') {
            Some((host, rest)) => (host, rest.strip_prefix(':')),
            None => return None,
        },
        None => match server.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (server, None),
        },
    };
    if host.is_empty() {
        return Some(SERVER);
    }
    if server.contains('/') {
        return Some(DATABASE);
    }
    if server.contains(['?', '#']) {
        return None;
    }
    if port.is_some_and(|port| !port.bytes().all(|byte| byte.is_ascii_digit()) || !matches!(port.parse::<u16>(), Ok(1..))) {
        return Some(PORT);
    }
    database.trim().is_empty().then_some(DATABASE)
}
