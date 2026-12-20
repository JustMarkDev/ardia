use ardia_state::model::TabPin;
use ardia_state::omnibox::suggest::{Suggestion, SuggestionResult, best_by_key};
use ardia_state::settings::{NewTabCommandBar, Settings};
use ardia_state::{BrowserState, WindowId};

const OPEN_TAB_START_LIMIT: usize = 8;

pub(super) fn open_tab_start(state: &BrowserState, window: &WindowId) -> SuggestionResult {
    let Some(shown) = state.window(window.as_str()) else {
        return SuggestionResult::default();
    };
    let active = shown.active_tab_ids.get(&shown.profile_id).cloned();
    let start = StartRows::of(&state.settings);
    if start.limit == 0 || (start.compact && !start.show_pinned) {
        return SuggestionResult::default();
    }
    let tabs = ardia_state::tab_share::open_tabs_by_use(state, &shown.profile_id, &shown.id)
        .into_iter()
        .filter(|(t, _)| start.keeps(t.pin.as_ref()))
        .filter(|(t, _)| !t.url.is_empty() && Some(&t.id) != active.as_ref());
    let tabs = best_by_key(tabs, start.limit, |(_, used)| std::cmp::Reverse(*used));
    SuggestionResult {
        items: tabs
            .into_iter()
            .map(|(t, _)| Suggestion::Page {
                url: t.url.clone(),
                title: t
                    .custom_title
                    .clone()
                    .filter(|c| !c.is_empty())
                    .unwrap_or_else(|| t.title.clone()),
                favicon: t.favicon.clone(),
                tab_id: Some(t.id.clone()),
                bookmarked: false,
                visited: false,
            })
            .collect(),
        ..Default::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StartRows {
    compact: bool,
    show_pinned: bool,
    hide_top_apps: bool,
    limit: usize,
}

impl StartRows {
    pub(super) fn of(settings: &Settings) -> Self {
        let tabs = settings.command_bar_start.get("openTabs");
        StartRows {
            compact: settings.new_tab_command_bar == NewTabCommandBar::Compact,
            show_pinned: settings.command_bar_shows_pinned(),
            hide_top_apps: tabs
                .and_then(|tabs| tabs.get("hideTopApps"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            limit: tabs
                .and_then(|t| t.get("limit"))
                .and_then(serde_json::Value::as_u64)
                .map_or(OPEN_TAB_START_LIMIT, |n| n as usize),
        }
    }

    fn keeps(&self, pin: Option<&TabPin>) -> bool {
        match pin {
            None => !self.compact,
            Some(TabPin::Row) => self.show_pinned,
            Some(_) => !self.compact && !self.hide_top_apps,
        }
    }
}
