use codeyard_extension::prelude::*;
use serde::Serialize;

use crate::driver::{self, Object, Request, Source};
use crate::{view, workspace};

#[derive(Serialize)]
pub(crate) struct SearchRequest<'a> {
    query: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<&'a Object>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SearchPage {
    pub query: String,
    pub schema: Option<String>,
    pub objects: Vec<Object>,
    pub more: bool,
    after: Option<Object>,
    previous: Vec<Option<Object>>,
}

impl SearchPage {
    pub fn has_previous(&self) -> bool {
        !self.previous.is_empty()
    }

    fn has_next(&self) -> bool {
        self.more && !self.objects.is_empty()
    }

    fn set_query(&mut self, query: &str) {
        self.query = query.trim().chars().take(256).collect();
        self.restart();
    }

    fn restart(&mut self) {
        self.previous.clear();
        self.after = None;
    }

    fn previous(&mut self) -> bool {
        let Some(after) = self.previous.pop() else { return false };
        self.after = after;
        true
    }

    fn next(&mut self) -> bool {
        let Some(last) = self.objects.last().filter(|_| self.more) else { return false };
        self.previous.push(self.after.replace(last.clone()));
        true
    }

    async fn prompt_schema(&mut self, ctx: &Context) -> Result<bool> {
        let options =
            InputOptions { prompt: Some("Exact schema name. Leave empty to search all schemas.".into()), value: self.schema.clone(), ..Default::default() };
        let Some(schema) = ctx.input(options).await? else { return Ok(false) };
        self.schema = (!schema.is_empty()).then_some(schema);
        self.restart();
        Ok(true)
    }

    async fn load(&mut self, ctx: &Context, source: &Source) -> Result<()> {
        let request = SearchRequest { query: &self.query, schema: self.schema.as_deref(), after: self.after.as_ref() };
        let response = driver::run(ctx, source, Request::new("search-objects").search_objects(request)).await?;
        self.objects = response.objects;
        self.more = response.more_objects;
        Ok(())
    }
}

pub(crate) enum Navigation {
    Search(String),
    Schema,
    Previous,
    Next,
    Refresh,
}

pub(crate) async fn navigate(ctx: &Context, navigation: Navigation) -> Result<()> {
    let Some((source, generation, draft, mut page)) = workspace(|workspace| -> Result<_> {
        workspace.verify_no_changes()?;
        Ok((workspace.source.clone(), workspace.generation, workspace.object_search.clone(), workspace.object_catalog.clone().unwrap_or_default()))
    })
    .transpose()?
    else {
        return Ok(());
    };
    match navigation {
        Navigation::Search(query) => page.set_query(&query),
        Navigation::Schema => {
            if !page.prompt_schema(ctx).await? {
                return Ok(());
            }
            page.set_query(&draft);
        }
        Navigation::Previous => {
            if !page.previous() {
                return Ok(());
            }
        }
        Navigation::Next => {
            if !page.next() {
                return Ok(());
            }
        }
        Navigation::Refresh => {}
    }
    page.load(ctx, &source).await?;
    workspace(|workspace| {
        if workspace.generation == generation {
            workspace.object_catalog = Some(page);
            workspace.object_catalog_epoch = workspace.object_catalog_epoch.wrapping_add(1);
        }
    });
    Ok(())
}

#[derive(Clone, Copy)]
enum ComparisonAction {
    Search,
    Schema,
    Previous,
    Next,
}

/// Choose an exact result from a separate server search without changing the active navigator.
pub(crate) async fn pick_for_comparison(ctx: &Context, source: &Source, focal: &Object) -> Result<Option<Object>> {
    let mut page = SearchPage { query: focal.name.chars().take(256).collect(), ..SearchPage::default() };
    page.load(ctx, source).await?;
    loop {
        let actions = [
            Some(ComparisonAction::Search),
            matches!(source, Source::Server(_)).then_some(ComparisonAction::Schema),
            page.has_previous().then_some(ComparisonAction::Previous),
            page.has_next().then_some(ComparisonAction::Next),
        ];
        let action_count = actions.iter().flatten().count();
        let action_items = actions.iter().flatten().map(|action| match action {
            ComparisonAction::Search => PickItem {
                label: "Search objects…".into(),
                detail: Some(if page.query.is_empty() { "All objects".into() } else { view::label(&page.query) }),
                picked: false,
            },
            ComparisonAction::Schema => PickItem {
                label: "Filter by schema…".into(),
                detail: Some(page.schema.as_deref().map_or_else(|| "All schemas".into(), view::label)),
                picked: false,
            },
            ComparisonAction::Previous => "Previous page".into(),
            ComparisonAction::Next => "Next page".into(),
        });
        let results = page.objects.iter().map(|object| {
            let kind = view::label(&object.kind);
            // Dots can occur in quoted identifiers and make two qualified labels look the same.
            let detail = if object.schema.is_empty() { kind } else { format!("{kind} · Schema {:?}", view::label(&object.schema)) };
            PickItem { label: view::label(&object.label()), detail: Some(detail), picked: object == focal }
        });
        let options = PickOptions { title: Some("Choose the object to compare".into()), ..Default::default() };
        let Some(index) = ctx.quick_pick(action_items.chain(results), options).await? else { return Ok(None) };
        match actions.into_iter().flatten().nth(index) {
            Some(ComparisonAction::Search) => {
                let options = InputOptions {
                    prompt: Some("Search object names. Leave empty to browse all objects.".into()),
                    value: Some(page.query.clone()),
                    ..Default::default()
                };
                let Some(query) = ctx.input(options).await? else { continue };
                page.set_query(&query);
            }
            Some(ComparisonAction::Schema) => {
                if !page.prompt_schema(ctx).await? {
                    continue;
                }
            }
            Some(ComparisonAction::Previous) => {
                page.previous();
            }
            Some(ComparisonAction::Next) => {
                page.next();
            }
            None => return Ok(page.objects.into_iter().nth(index - action_count)),
        }
        page.load(ctx, source).await?;
    }
}

#[cfg(test)]
mod tests {
    use codeyard_extension_test::{Call, MockHost, ProcessFixture};

    use super::*;
    use crate::driver::Profile;

    struct ComparisonPicker;

    impl Extension for ComparisonPicker {
        fn activate(ctx: Context) -> Result<()> {
            ctx.command("pick-comparison", async |ctx, _| {
                let profile: Profile = serde_json::from_value(json!({
                    "id": 41, "name": "Fixture", "engine": "postgres", "host": "127.0.0.1", "port": 5432,
                    "database": "sample", "user": "reader", "local_plaintext": false,
                }))?;
                ctx.storage().set_json("saved-profiles", &[&profile])?;
                let focal = Object { schema: "public".into(), name: "orders".into(), kind: "table".into() };
                pick_for_comparison(&ctx, &Source::Server(profile), &focal).await
            });
            Ok(())
        }
    }

    fn fixture() -> MockHost {
        let host = MockHost::new();
        host.secret("database-profile-41", "fixture password");
        let response = json!({"objects":[
            {"schema":" archive.older ", "name":"orders", "kind":"table"},
            {"schema":" archive", "name":"older .orders", "kind":"table"}
        ]});
        host.process("./bin/database-driver", &["search-objects"], ProcessFixture::ok(response.to_string().into_bytes()));
        host.activate::<ComparisonPicker>().unwrap();
        host
    }

    fn sent_searches(host: &MockHost) -> Vec<Value> {
        host.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Spawn(command) => command.stdin.map(|input| serde_json::from_slice::<Value>(&input).unwrap()["object_search"].clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn comparison_uses_an_exact_schema_and_disambiguates_dotted_labels() {
        let host = fixture();
        host.answer_pick(&[1]).answer_input(" archive.older ").answer_pick(&[2]);
        let selected = host.command("pick-comparison", Value::Null).unwrap();
        assert_eq!(selected, json!({"schema":" archive.older ", "name":"orders", "kind":"table"}));
        assert_eq!(sent_searches(&host), [json!({"query":"orders"}), json!({"query":"orders", "schema":" archive.older "})]);
        let items = host
            .calls()
            .into_iter()
            .find_map(|call| match call {
                Call::QuickPick { items, .. } => Some(items),
                _ => None,
            })
            .unwrap();
        assert_eq!(items[2].label, items[3].label);
        assert_ne!(items[2].detail, items[3].detail);
    }

    #[test]
    fn dismissing_comparison_prompts_leaves_the_server_search_unchanged() {
        let host = fixture();
        host.answer_pick(&[0]).dismiss_input().answer_pick(&[1]).dismiss_input().answer_pick(&[]);
        assert_eq!(host.command("pick-comparison", Value::Null).unwrap(), Value::Null);
        assert_eq!(sent_searches(&host), [json!({"query":"orders"})]);
        assert_eq!(host.calls().iter().filter(|call| matches!(call, Call::QuickPick { .. })).count(), 3);
    }
}
