use crate::host::UiHost;
use crate::msg::Msg;
use ardia_state::tabs::Tab;
use ardia_state::{Action, BrowserState};

pub fn back_closes_tab(state: &BrowserState, tab: &Tab) -> bool {
    let Some(opener) = tab.opener_id.as_ref() else {
        return false;
    };
    if !tab.live.peek && tab.link_opener_id.as_ref() != Some(opener) {
        return false;
    }
    let Some(source) = state.tab(opener.as_str()) else {
        return false;
    };
    if source.window_id != tab.window_id || source.profile_id != tab.profile_id {
        return false;
    }
    !state.in_pinned_container(tab.id.as_str())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct History {
    pub back: bool,
    pub forward: bool,
    pub back_closes: bool,
}

pub fn history_of(state: &BrowserState, tab: &Tab, host: &dyn UiHost) -> History {
    history_with(
        state,
        tab,
        host.back_to_new_tab(&tab.id),
        host.new_tab_shown(&tab.id),
    )
}

pub fn history_with(
    state: &BrowserState,
    tab: &Tab,
    back_to_new_tab: bool,
    new_tab_shown: bool,
) -> History {
    let closes = back_closes_tab(state, tab);
    let behind = back_to_new_tab && !tab.url.is_empty();
    History {
        back: !new_tab_shown && (tab.live.can_go_back || behind || closes),
        forward: new_tab_shown || tab.live.can_go_forward,
        back_closes: !new_tab_shown && !tab.live.can_go_back && !behind && closes,
    }
}

pub fn back_msgs(state: &BrowserState, tab: &Tab, back_to_new_tab: bool) -> Vec<Msg> {
    if tab.live.can_go_back || back_to_new_tab || !back_closes_tab(state, tab) {
        return vec![Msg::Back(tab.id.clone())];
    }
    if tab.live.peek {
        return vec![Msg::Store(Action::ClosePeek {
            window: tab.window_id.clone(),
        })];
    }
    let shown = state.active_tab(tab.window_id.as_str()).map(|t| &t.id) == Some(&tab.id);
    let mut msgs = vec![
        Msg::Count("back_closes_to_opener"),
        Msg::CloseTab(tab.id.clone()),
    ];
    if let (true, Some(opener)) = (shown, tab.opener_id.clone()) {
        msgs.push(Msg::Store(Action::ActivateTab { tab: opener }));
    }
    msgs
}
