//! The SQL tab strip: one button per tab, then New query (which says why it is off at the cap) and Close Tab for the active tab.

use codeyard_extension::prelude::{Tone, ui};

use crate::query_tabs::{MAX_TABS, QueryTab, QueryTabs};
use crate::view::label;

/// The active tab is drawn pressed where the host can (`api14`); an older host gets the accent tone instead.
pub(crate) fn tab(item: &QueryTab, active: bool, busy: bool, api14: bool) -> ui::El<ui::kind::Button> {
    let button = ui::button(format!("query-tab-{}", item.id), label(&item.title)).disabled(busy);
    match (active, api14) {
        (true, true) => button.selected(true),
        (true, false) => button.tone(Tone::Accent),
        (false, _) => button,
    }
}

pub(crate) fn new_tab_button(tabs: &QueryTabs, busy: bool, api14: bool) -> ui::El<ui::kind::Button> {
    let button = ui::button("new-query-tab", "New query").icon("plus").disabled(busy || tabs.check_can_open().is_err());
    if api14 && tabs.tabs.len() >= MAX_TABS { button.hint(format!("{MAX_TABS} tabs are open. Close one first.")) } else { button }
}

/// Closes the active tab (`close-query-tab`, which asks first when the tab holds SQL). The hint names the tab where the host can show it.
pub(crate) fn close_tab_button(tabs: &QueryTabs, busy: bool, api14: bool) -> ui::El<ui::kind::Button> {
    let button = ui::button("close-query-tab", "Close Tab").icon("x").disabled(busy);
    if api14 { button.hint(format!("Close {}", label(&tabs.active().title))) } else { button }
}
