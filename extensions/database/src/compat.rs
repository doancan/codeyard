//! What the host running this extension understands.

use codeyard_extension::prelude::Context;

/// Hints, `selected` buttons and table row actions need API 1.4. An older host refuses the whole view that carries one, so send none there.
/// The view-scoped key bindings already give the package a minimum of API 1.4; this keeps a view drawn by an older host working anyway.
pub(crate) fn supports_hints(ctx: &Context) -> bool {
    api_at_least(&ctx.env().api_version, 1, 4)
}

fn api_at_least(version: &str, major: u32, minor: u32) -> bool {
    let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
    let (Some(Some(have_major)), Some(Some(have_minor))) = (parts.next(), parts.next()) else { return false };
    (have_major, have_minor) >= (major, minor)
}
