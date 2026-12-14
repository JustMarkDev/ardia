use ardia_state::BrowserState;

use crate::msg::MenuTarget;

pub fn drop_menu_without_target<At>(state: &BrowserState, menu: &mut Option<(MenuTarget, At)>) {
    if menu
        .as_ref()
        .is_some_and(|(target, _)| !target_exists(state, target))
    {
        *menu = None;
    }
}

fn target_exists(state: &BrowserState, target: &MenuTarget) -> bool {
    match target {
        MenuTarget::Page(tab)
        | MenuTarget::Tab(tab)
        | MenuTarget::Reload(tab)
        | MenuTarget::UrlBar(tab, _)
        | MenuTarget::SplitPane(tab)
        | MenuTarget::CastSource(tab) => state.tab(tab.as_str()).is_some(),
        MenuTarget::Group(group) | MenuTarget::StripFolder(group) => {
            state.group(group.as_str()).is_some()
        }
        MenuTarget::Download(id) => state.downloads.get(id).is_some(),
        MenuTarget::ProfileItem(profile) => state.profile(profile.as_str()).is_some(),
        _ => true,
    }
}
