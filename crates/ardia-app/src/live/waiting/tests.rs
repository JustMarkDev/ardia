use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ardia_state::live::{CompletionState, LiveFolderKind, LiveSourceId};
use ardia_state::model::{LiveItem as TabLiveItem, Orientation};
use ardia_state::tab_use::TabUse;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, NewTab, PageUpdate, TabId, WindowId};

use crate::live::{Endpoints, LiveHub, SecretStore};

const ITEM: &str = "bitbucket:1";

struct MergedPullRequest {
    hub: Arc<LiveHub>,
    store: Arc<BrowserStore>,
    window: WindowId,
    start: TabId,
    folder: String,
    tab: TabId,
}

impl MergedPullRequest {
    fn new() -> Self {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("waiting"),
        ));
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://start.example/".into()),
                frame: None,
            })
            .expect("open a window")
            .window
            .expect("a window");
        let hub = LiveHub::new(
            None,
            SecretStore::isolated(std::env::temp_dir()),
            None,
            Endpoints { mock: None },
            Some(Arc::clone(&store)),
        );
        hub.watch_waiting_tabs();
        let state = store.snapshot();
        let start = state
            .active_tab(window.as_str())
            .expect("a start tab")
            .id
            .clone();
        let profile = state.windows[&window].profile_id.as_str().to_owned();
        let folder = hub.update(false, |live| {
            let id = live.create_folder(
                "lf-waiting".into(),
                &profile,
                LiveFolderKind::PullRequests,
                Some(vec![LiveSourceId::Bitbucket]),
                0,
            );
            live.update_folder(&id, |folder| folder.show_completed = false);
            id
        });
        let mut this = Self {
            hub,
            store,
            window,
            start,
            folder,
            tab: TabId::new(""),
        };
        this.tab = this.open_tab("https://bitbucket.org/a/b/pull-requests/1");
        this.own(&this.tab);
        this
    }

    fn act(&self, action: Action) -> ardia_state::Outcome {
        self.store.dispatch(action).expect("the action applies")
    }

    fn open_tab(&self, url: &str) -> TabId {
        self.act(Action::NewTab {
            window: self.window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                background: true,
                ..NewTab::default()
            },
        })
        .tab
        .expect("a tab")
    }

    fn own(&self, tab: &TabId) {
        self.act(Action::SetTabLiveItem {
            tab: tab.clone(),
            live_item: Some(TabLiveItem {
                folder_id: self.folder.clone(),
                item_id: ITEM.into(),
                completed: false,
            }),
            home: None,
        });
    }

    fn activate(&self, tab: &TabId) {
        self.act(Action::ActivateTab { tab: tab.clone() });
    }

    fn update(&self, update: PageUpdate) {
        self.act(Action::UpdatePage {
            tab: self.tab.clone(),
            update,
        });
    }

    fn uses(&self, in_use: TabUse) {
        self.update(PageUpdate {
            in_use: Some(in_use),
            ..PageUpdate::default()
        });
    }

    fn merge(&self) {
        self.hub.mark_completed_tabs_for(
            &self.folder,
            &HashMap::from([(ITEM.to_owned(), CompletionState::Merged)]),
            &HashSet::new(),
            None,
        );
    }

    fn is_open(&self) -> bool {
        self.store.snapshot().tab(self.tab.as_str()).is_some()
    }

    fn stays_open_while(&self, in_use: TabUse) {
        self.uses(in_use);
        self.merge();
        assert!(self.is_open(), "{in_use:?} keeps the tab open");
        self.uses(TabUse::NONE);
        assert!(!self.is_open(), "the tab closes once {in_use:?} ends");
    }
}

#[test]
fn a_merged_pull_requests_tab_nobody_uses_closes() {
    let pr = MergedPullRequest::new();
    pr.merge();
    assert!(!pr.is_open());
    assert!(pr.hub.waiting.tabs.lock().is_empty());
}

#[test]
fn a_merged_pull_requests_tab_you_look_at_closes_when_you_switch_away() {
    let pr = MergedPullRequest::new();
    pr.activate(&pr.tab);
    pr.merge();
    assert!(pr.is_open());
    pr.activate(&pr.start);
    assert!(!pr.is_open());
}

#[test]
fn a_merged_pull_requests_tab_beside_the_active_pane_waits_for_the_split_to_leave_the_screen() {
    let pr = MergedPullRequest::new();
    let beside = pr.open_tab("https://beside.example/");
    pr.act(Action::SplitTabs {
        tabs: vec![beside.clone(), pr.tab.clone()],
        orientation: Orientation::Horizontal,
    });
    pr.activate(&beside);
    pr.merge();
    assert!(pr.is_open(), "the pane is on screen");
    pr.activate(&pr.start);
    assert!(!pr.is_open());
}

#[test]
fn a_merged_pull_requests_tab_closes_when_its_split_on_screen_is_separated() {
    let pr = MergedPullRequest::new();
    let beside = pr.open_tab("https://beside.example/");
    pr.act(Action::SplitTabs {
        tabs: vec![beside.clone(), pr.tab.clone()],
        orientation: Orientation::Horizontal,
    });
    pr.activate(&beside);
    pr.merge();
    assert!(pr.is_open());
    pr.act(Action::RemoveFromSplit {
        tab: pr.tab.clone(),
    });
    if pr.is_open() {
        pr.activate(&pr.start);
    }
    assert!(!pr.is_open());
}

#[test]
fn a_merged_pull_requests_tab_shown_in_a_peek_waits_for_the_peek_to_close() {
    let mut pr = MergedPullRequest::new();
    let page = pr
        .act(Action::OpenPeek {
            window: pr.window.clone(),
            url: "https://bitbucket.org/a/b/pull-requests/1".into(),
            source: Some(pr.start.clone()),
        })
        .tab
        .or_else(|| {
            pr.store
                .snapshot()
                .shown_peek(pr.window.as_str())
                .map(|peek| peek.tab_id.clone())
        })
        .expect("a peek");
    pr.own(&page);
    pr.tab = page;
    pr.merge();
    assert!(pr.is_open(), "the peek is on screen");
    assert!(pr.store.snapshot().shown_peek(pr.window.as_str()).is_some());
    pr.act(Action::ClosePeek {
        window: pr.window.clone(),
    });
    assert!(!pr.is_open());
}

#[test]
fn a_merged_pull_requests_tab_shown_in_another_window_waits_for_that_window() {
    let pr = MergedPullRequest::new();
    let other = pr
        .act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://other.example/".into()),
            frame: None,
        })
        .window
        .expect("another window");
    let there = pr
        .store
        .snapshot()
        .active_tab(other.as_str())
        .expect("its tab")
        .id
        .clone();
    pr.act(Action::MoveTab {
        tab: pr.tab.clone(),
        window: other,
        index: 0,
    });
    pr.activate(&pr.tab);
    pr.act(Action::FocusWindow {
        window: pr.window.clone(),
    });
    pr.merge();
    assert!(pr.is_open(), "the unfocused window still shows it");
    pr.activate(&there);
    assert!(!pr.is_open());
}

#[test]
fn a_merged_pull_requests_tab_with_a_picture_in_picture_video_waits_for_it_to_close() {
    MergedPullRequest::new().stays_open_while(TabUse::PICTURE_IN_PICTURE);
}

#[test]
fn a_merged_pull_requests_tab_playing_through_a_silent_passage_waits_for_the_pause() {
    let pr = MergedPullRequest::new();
    let audible = |on| PageUpdate {
        audible: Some(on),
        ..PageUpdate::default()
    };
    pr.uses(TabUse::PLAYING);
    pr.update(audible(true));
    pr.merge();
    assert!(pr.is_open());
    pr.update(audible(false));
    assert!(pr.is_open(), "silence isn't the end of playback");
    pr.uses(TabUse::NONE);
    assert!(!pr.is_open());
}

#[test]
fn a_merged_pull_requests_tab_playing_sound_closes_when_the_sound_stops() {
    let pr = MergedPullRequest::new();
    let audible = |on| PageUpdate {
        audible: Some(on),
        ..PageUpdate::default()
    };
    pr.update(audible(true));
    pr.merge();
    assert!(pr.is_open());
    pr.update(audible(false));
    assert!(!pr.is_open());
}

#[test]
fn a_merged_pull_requests_tab_in_a_tab_share_waits_for_the_share_to_end() {
    MergedPullRequest::new().stays_open_while(TabUse::SHARING);
}

#[test]
fn a_merged_pull_requests_tab_using_the_camera_microphone_or_screen_waits_for_it_to_stop() {
    MergedPullRequest::new().stays_open_while(TabUse::CAPTURING);
}

#[test]
fn a_waiting_tab_stays_when_show_completed_turns_on_before_you_leave_it() {
    let pr = MergedPullRequest::new();
    pr.activate(&pr.tab);
    pr.merge();
    pr.hub.update(false, |live| {
        live.update_folder(&pr.folder, |folder| folder.show_completed = true);
    });
    pr.activate(&pr.start);
    assert!(pr.is_open());
    assert!(pr.hub.waiting.tabs.lock().is_empty());
}

#[test]
fn a_merged_pull_requests_tab_moved_into_a_pinned_group_is_the_users_now() {
    let pr = MergedPullRequest::new();
    pr.act(Action::GroupTabs {
        tabs: vec![pr.tab.clone()],
        name: "Mine".into(),
        pinned: true,
    });
    pr.merge();
    assert!(pr.is_open());
    assert!(pr.hub.waiting.tabs.lock().is_empty());
}
