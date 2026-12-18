use super::{BrowserState, MenuEntry, MenuItem, Msg, SharedString, profile_menu_rows};

impl MenuItem {
    pub fn profile(
        key: impl Into<SharedString>,
        row: &crate::primitives::pop_up_menu::ProfileMenuRow<'_>,
    ) -> Self {
        Self::new(key, row.title.to_owned())
            .verbatim()
            .swatch(Some(crate::primitives::theme_bridge::hsla(row.accent)))
    }
}

pub(super) fn profile_items(
    state: &BrowserState,
    current: impl Fn(&ardia_state::ProfileId) -> bool,
    msgs: impl Fn(&ardia_state::ProfileId) -> Vec<Msg>,
) -> Vec<MenuEntry> {
    profile_menu_rows(state)
        .map(|row| {
            let id = row.id;
            let here = current(id);
            let mut item = MenuItem::profile(format!("profile:{id}"), &row)
                .checked(here)
                .enabled(!here);
            for msg in msgs(id) {
                item = item.msg(msg);
            }
            item.entry()
        })
        .collect()
}
