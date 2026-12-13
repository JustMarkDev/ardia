use super::*;

pub(super) fn group_row(
    c: &Chrome,
    group: Arc<TabGroup>,
    children: Vec<Entry>,
    label: SharedString,
) -> AnyElement {
    crate::window::parts::sidebar_part(
        c,
        SharedString::from(format!("group-header:{}", group.id)),
        chrome_slots::revision(SlotId::SidebarGroupRow),
        crate::sidebar::tab_row::list_in_motion(c),
        move |c| {
            chrome_slots::compose(
                SlotId::SidebarGroupRow,
                c.window.id.as_str(),
                Some(group.id.as_str()),
                || header(c, &group, &children, label.clone()),
            )
        },
    )
}
