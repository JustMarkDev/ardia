use super::*;
pub(super) fn in_a_group(
    groups: &HashMap<TabId, GroupId>,
    folded: &HashMap<TabId, FoldedHead>,
    tab: &TabId,
) -> bool {
    groups.contains_key(tab) || folded.values().any(|head| head.members.contains(tab))
}
pub(super) fn drop_event(state: &ActiveDrag) -> &'static str {
    match state.aim.spot.as_ref() {
        Some(DropSpot::Pane(..) | DropSpot::Split(..)) => "drop.split",
        Some(DropSpot::Group(_)) => "drop.group",
        Some(DropSpot::Folder(..)) => "drop.folder",
        Some(DropSpot::PinnedEnd | DropSpot::Tile(_)) => "drop.pin",
        _ if state.subject.is_group_or_folder() => "drop.group",
        _ => "drop.tab",
    }
}
