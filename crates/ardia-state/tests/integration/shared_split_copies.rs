use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::model::{Orientation, TabPage};
use ardia_state::settings::SettingsPatch;
use ardia_state::{TabId, WindowId};
use std::collections::HashSet;
use std::sync::Arc;

const X: &str = "https://x.example/";
const Y: &str = "https://y.example/";

struct Shared {
    w: World,
    a: WindowId,
    b: WindowId,
}

fn shared() -> Shared {
    let mut w = World::new();
    let a = w.open();
    w.open_tab(&a, X);
    let b = w.open();
    w.open_tab(&b, Y);
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("shareTabsAcrossWindows", true),
        from_sync: false,
    });
    Shared { w, a, b }
}

fn row(w: &World, window: &WindowId, url: &str) -> TabId {
    w.order(window)
        .into_iter()
        .find(|t| w.state.tabs[t].url == url)
        .unwrap_or_else(|| panic!("no {url} row"))
}

fn rows_of(w: &World, window: &WindowId, key: &str) -> usize {
    w.state.windows[window]
        .tab_ids
        .iter()
        .filter(|t| w.state.tabs[*t].pin_key() == key)
        .count()
}

fn owners(w: &World) -> HashSet<TabId> {
    w.state
        .tabs
        .values()
        .filter(|t| t.page.has_page() || t.page.wake.is_some())
        .map(|t| t.id.clone())
        .collect()
}

fn split_x_and_y_in_a(s: &mut Shared) {
    let x = row(&s.w, &s.a, X);
    let y = row(&s.w, &s.a, Y);
    let before = owners(&s.w);
    s.w.act(Action::SplitTabs {
        tabs: vec![x, y],
        orientation: Orientation::Horizontal,
    });
    let after = owners(&s.w);
    assert!(
        before.iter().all(|t| s.w.state.tabs.contains_key(t)),
        "no tab with a page or a restore was closed: {before:?} -> {after:?}"
    );
    for url in [X, Y] {
        let key = s.w.state.tabs[&row(&s.w, &s.a, url)].pin_key().to_owned();
        assert_eq!(
            rows_of(&s.w, &s.a, &key),
            1,
            "{url} is listed once in A: {:?}",
            s.w.urls(&s.a)
        );
    }
    check_invariants(&s.w.state);
}

#[test]
fn a_split_made_while_another_window_is_focused_lists_each_tab_once() {
    let mut s = shared();
    s.w.act(Action::FocusWindow {
        window: s.b.clone(),
    });
    split_x_and_y_in_a(&mut s);
}

#[test]
fn a_split_made_in_the_focused_window_lists_each_tab_once() {
    let mut s = shared();
    s.w.act(Action::FocusWindow {
        window: s.a.clone(),
    });
    split_x_and_y_in_a(&mut s);
}

#[test]
fn a_copy_on_its_own_address_stays_as_a_tab_of_its_own() {
    let mut s = shared();
    let copy = row(&s.w, &s.b, X);
    let tabs = Arc::make_mut(&mut s.w.state.tabs);
    let t = Arc::make_mut(tabs.get_mut(&copy).unwrap());
    t.url = "https://x.example/elsewhere".into();
    t.page = TabPage::default();
    let pane_key = s.w.state.tabs[&row(&s.w, &s.a, X)].pin_key().to_owned();

    split_x_and_y_in_a(&mut s);

    let kept = &s.w.state.tabs[&copy];
    assert_eq!(kept.url, "https://x.example/elsewhere");
    assert_ne!(
        kept.pin_key(),
        pane_key,
        "it no longer shares the pane's key"
    );
}

#[test]
fn a_copy_waiting_on_a_restore_stays_as_a_tab_of_its_own() {
    let mut s = shared();
    let copy = row(&s.w, &s.b, X);
    let tabs = Arc::make_mut(&mut s.w.state.tabs);
    Arc::make_mut(tabs.get_mut(&copy).unwrap()).page = TabPage {
        wake: Some(format!("restore:{copy}")),
        ..TabPage::ASLEEP
    };
    let pane_key = s.w.state.tabs[&row(&s.w, &s.a, X)].pin_key().to_owned();

    split_x_and_y_in_a(&mut s);

    let kept = &s.w.state.tabs[&copy];
    assert_eq!(kept.page.wake, Some(format!("restore:{copy}")));
    assert_ne!(kept.pin_key(), pane_key);
}

#[test]
fn the_live_page_in_another_window_moves_into_the_split() {
    let mut s = shared();
    s.w.act(Action::FocusWindow {
        window: s.b.clone(),
    });
    s.w.act(Action::ActivateTab {
        tab: row(&s.w, &s.b, X),
    });
    let live = row(&s.w, &s.b, X);
    assert!(s.w.state.tabs[&live].page.has_page(), "B holds x's page");

    split_x_and_y_in_a(&mut s);

    assert_eq!(
        s.w.state.tabs[&live].window_id, s.a,
        "the live page is the pane now"
    );
    assert!(s.w.state.split_of(live.as_str()).is_some());
}

#[test]
fn a_split_of_a_live_tab_and_a_sleeping_tab_lists_each_tab_once() {
    let mut s = shared();
    s.w.act(Action::FocusWindow {
        window: s.a.clone(),
    });
    let ys: Vec<TabId> =
        s.w.state
            .tabs
            .values()
            .filter(|t| t.url == Y)
            .map(|t| t.id.clone())
            .collect();
    let tabs = Arc::make_mut(&mut s.w.state.tabs);
    for id in &ys {
        Arc::make_mut(tabs.get_mut(id).unwrap()).page = TabPage::ASLEEP;
    }
    assert!(s.w.state.tabs[&row(&s.w, &s.a, X)].page.has_page());
    assert!(
        ys.iter()
            .all(|id| !s.w.state.tabs[id].page.has_page() && s.w.state.tabs[id].page.wake.is_none()),
        "y has neither a page nor a restore anywhere"
    );

    split_x_and_y_in_a(&mut s);

    let y_key = s.w.state.tabs[&row(&s.w, &s.a, Y)].pin_key().to_owned();
    assert_eq!(
        rows_of(&s.w, &s.b, &y_key),
        0,
        "B no longer lists the sleeping pane: {:?}",
        s.w.urls(&s.b)
    );
}

#[test]
fn a_slept_tab_in_another_window_moves_into_the_split_with_its_history() {
    let mut s = shared();
    s.w.act(Action::FocusWindow {
        window: s.b.clone(),
    });
    let slept = row(&s.w, &s.b, Y);
    assert!(s.w.state.tabs[&slept].page.has_page(), "B holds y's page");
    s.w.act(Action::ActivateTab {
        tab: row(&s.w, &s.b, X),
    });
    s.w.act(Action::SleepTabs {
        tabs: vec![slept.clone()],
    });
    let t = &s.w.state.tabs[&slept];
    assert!(
        t.live.discarded && !t.page.has_page(),
        "y's native tab in B is discarded, not closed"
    );
    s.w.act(Action::FocusWindow {
        window: s.a.clone(),
    });
    s.w.act(Action::ActivateTab {
        tab: row(&s.w, &s.a, X),
    });

    split_x_and_y_in_a(&mut s);

    let kept =
        s.w.state
            .tabs
            .get(&slept)
            .expect("the slept tab keeps its native tab and history");
    assert_eq!(kept.window_id, s.a, "the slept tab is the pane now");
    assert!(s.w.state.split_of(slept.as_str()).is_some());
    assert!(kept.live.discarded);
}

#[test]
fn a_slept_row_split_in_its_own_window_keeps_its_native_tab() {
    let mut s = shared();
    s.w.act(Action::FocusWindow {
        window: s.b.clone(),
    });
    let slept = row(&s.w, &s.b, Y);
    s.w.act(Action::ActivateTab {
        tab: row(&s.w, &s.b, X),
    });
    s.w.act(Action::SleepTabs {
        tabs: vec![slept.clone()],
    });
    s.w.act(Action::FocusWindow {
        window: s.a.clone(),
    });
    let live = row(&s.w, &s.a, Y);
    s.w.act(Action::ActivateTab { tab: live.clone() });
    s.w.act(Action::UpdatePage {
        tab: live.clone(),
        update: ardia_state::actions::PageUpdate {
            url: Some(Y.into()),
            ..Default::default()
        },
    });
    assert!(s.w.state.tabs[&live].page.has_page(), "A holds y's page");
    let t = &s.w.state.tabs[&slept];
    assert!(t.live.discarded, "B's y keeps its discarded native tab");
    assert_eq!(
        ardia_state::pin_share::holder_of_page(Some(t)),
        Some(&live),
        "B's y shows A's page"
    );
    s.w.act(Action::FocusWindow {
        window: s.b.clone(),
    });

    s.w.act(Action::SplitTabs {
        tabs: vec![row(&s.w, &s.b, X), slept.clone()],
        orientation: Orientation::Horizontal,
    });

    assert!(
        s.w.state.tabs.contains_key(&live),
        "A's live tab survives the split"
    );
    let kept =
        s.w.state
            .tabs
            .get(&slept)
            .expect("B's slept tab keeps its native tab and history");
    assert_eq!(
        kept.window_id, s.a,
        "the slept tab takes the live tab's place"
    );
    assert_eq!(
        s.w.state.tabs[&live].window_id, s.b,
        "the live page is the pane now"
    );
    assert!(s.w.state.split_of(live.as_str()).is_some());
    check_invariants(&s.w.state);
}
