//! The SQL tab strip: one button per tab with a close button beside it, and New query, which says why it is off at the cap.

use codeyard_extension::prelude::{Tone, ui};

use crate::query_tabs::{MAX_TABS, QueryTab, QueryTabs};
use crate::view::label;

/// The tab and its close button. The active tab is drawn pressed where the host can (`api14`); an older host gets the accent tone instead.
pub(crate) fn tab(item: &QueryTab, active: bool, busy: bool, api14: bool) -> [ui::Node; 2] {
    let title = label(&item.title);
    let button = ui::button(format!("query-tab-{}", item.id), title.clone()).disabled(busy);
    let button = match (active, api14) {
        (true, true) => button.selected(true),
        (true, false) => button.tone(Tone::Accent),
        (false, _) => button,
    };
    let close = ui::button(format!("close-query-tab-{}", item.id), format!("Close {title}")).icon("x").disabled(busy);
    [button.into(), close.into()]
}

pub(crate) fn new_tab_button(tabs: &QueryTabs, busy: bool, api14: bool) -> ui::El<ui::kind::Button> {
    let button = ui::button("new-query-tab", "New query").icon("plus").disabled(busy || tabs.check_can_open().is_err());
    if api14 && tabs.tabs.len() >= MAX_TABS { button.hint(format!("{MAX_TABS} tabs are open. Close one first.")) } else { button }
}
