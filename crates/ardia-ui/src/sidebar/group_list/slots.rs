use super::*;

pub(super) fn group_row(c: &Chrome, group: Arc<TabGroup>, state: HeaderState) -> AnyElement {
    crate::window::parts::sidebar_part(
        c,
        row_key("group-header", group.id.as_str()),
        chrome_slots::revision(SlotId::SidebarGroupRow)
            ^ crate::window::parts::tab_deps(
                group.tab_ids.iter().filter_map(|id| c.state.tabs.get(id)),
            ),
        crate::sidebar::tab_row::list_in_motion(c),
        move |c| {
            chrome_slots::compose(
                SlotId::SidebarGroupRow,
                c.window.id.as_str(),
                Some(group.id.as_str()),
                || header(c, &group, state),
            )
        },
    )
}
