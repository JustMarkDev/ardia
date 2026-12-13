use std::time::{Duration, Instant};

use ardia_state::actions::PageUpdate;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab, TabId, WindowId};
use gpui::{AppContext as _, Modifiers, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;
use crate::{OpenWindowTarget, UiHost, open_browser_window};

const TABS: usize = 200;
const PER_GROUP: usize = 10;
const TICKS: usize = 20;

struct Two {
    first: Browser,
    second: gpui::AnyWindowHandle,
    first_tabs: Vec<TabId>,
    second_tab: TabId,
}

fn two_windows(cx: &mut TestAppContext) -> Two {
    let first = Browser::open(cx);
    let first_tabs: Vec<TabId> = (0..TABS)
        .map(|i| {
            first
                .host
                .store()
                .dispatch(Action::NewTab {
                    window: first.window.clone(),
                    tab: NewTab {
                        url: Some(format!("https://tick{i}.test/")),
                        background: true,
                        ..NewTab::default()
                    },
                })
                .ok()
                .and_then(|outcome| outcome.tab)
                .expect("a tab")
        })
        .collect();
    for (at, chunk) in first_tabs.chunks(PER_GROUP).enumerate() {
        let _ = first.host.store().dispatch(Action::GroupTabs {
            tabs: chunk.to_vec(),
            name: format!("Group {at}"),
            pinned: false,
        });
    }
    let second_id: WindowId = first
        .host
        .open_window(WindowKind::Main, Some("https://second.test/"))
        .expect("a second window");
    let shared: std::sync::Arc<dyn UiHost> = first.host.clone();
    let second = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: second_id.clone(),
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the second window opens");
    cx.run_until_parked();
    for handle in [first.handle.into(), second] {
        let mut visual = VisualTestContext::from_window(handle, cx);
        visual.simulate_mouse_move(point(px(900.), px(420.)), None, Modifiers::none());
        visual.run_until_parked();
    }
    first.redraw(cx);
    let second_tab = first
        .state()
        .window(second_id.as_str())
        .and_then(|w| w.active_tab().cloned())
        .expect("the second window's tab");
    Two {
        first,
        second,
        first_tabs,
        second_tab,
    }
}

fn tick(cx: &mut TestAppContext, two: &Two, tab: &TabId, update: PageUpdate) -> (u64, Duration) {
    let before = crate::sidebar::tab_row::rows_built();
    let at = Instant::now();
    let _ = two.first.host.store().dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update,
    });
    cx.run_until_parked();
    (crate::sidebar::tab_row::rows_built() - before, at.elapsed())
}

fn progress(i: usize) -> PageUpdate {
    PageUpdate {
        progress: Some(0.1 + (i as f32) * 0.04),
        ..PageUpdate::default()
    }
}

fn median(mut spent: Vec<Duration>) -> Duration {
    spent.sort();
    spent[spent.len() / 2]
}

fn run(cx: &mut TestAppContext, two: &Two, tab: &TabId, name: &str) -> Run {
    let _ = two.first.host.store().dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            loading: Some(true),
            ..PageUpdate::default()
        },
    });
    cx.run_until_parked();
    for handle in [two.first.handle.into(), two.second] {
        let _ = cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
    let mut rows = 0;
    let mut spent = Vec::new();
    let sections_before = crate::sidebar::model::sections_built();
    for i in 0..TICKS {
        let (built, took) = tick(cx, two, tab, progress(i));
        rows += built;
        spent.push(took);
    }
    let sections = crate::sidebar::model::sections_built() - sections_before;
    let per_tick = median(spent);
    println!(
        "PERF\ttick_scope\t{name}\trows_built={rows}\tsections_built={sections}\tticks={TICKS}\tmedian_tick_us={:.0}",
        per_tick.as_secs_f64() * 1e6
    );
    Run { rows, sections }
}

struct Run {
    rows: u64,
    sections: u64,
}

#[gpui::test]
fn a_loading_page_rebuilds_no_rows_in_either_window(cx: &mut TestAppContext) {
    let two = two_windows(cx);
    let own = two.first_tabs[TABS / 2].clone();
    let second = two.second_tab.clone();
    let own_run = run(cx, &two, &own, "progress in the 200-tab window");
    let other_run = run(cx, &two, &second, "progress in the other window");
    let (own_rows, other_rows) = (own_run.rows, other_run.rows);
    let title_before = crate::sidebar::tab_row::rows_built();
    let _ = two.first.host.store().dispatch(Action::UpdatePage {
        tab: second.clone(),
        update: PageUpdate {
            title: Some("Second, renamed".into()),
            ..PageUpdate::default()
        },
    });
    cx.run_until_parked();
    let other_title_rows = crate::sidebar::tab_row::rows_built() - title_before;
    println!("PERF\ttick_scope\ttitle in the other window\trows_built={other_title_rows}");
    assert_eq!(
        other_rows, 0,
        "a page loading in another window rebuilds no rows in the 200-tab window"
    );
    assert!(
        other_title_rows <= 2,
        "a title change in another window rebuilds only that window's row, not the 200-tab window's ({other_title_rows})"
    );
    assert_eq!(
        own_rows, 0,
        "a progress tick redraws the load bar, not the sidebar rows"
    );
    assert_eq!(
        (own_run.sections, other_run.sections),
        (0, 0),
        "a progress tick builds no sidebar sections in either window"
    );
}

fn recorder(
    browser: &Browser,
) -> (
    ardia_state::Subscription,
    std::sync::Arc<std::sync::Mutex<Vec<crate::store_link::StoreChange>>>,
) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&seen);
    let subscription = browser.host.store().subscribe(
        ardia_state::Interest::Topics(ardia_state::Topics::ALL),
        move |update| {
            if let Ok(mut seen) = sink.lock() {
                seen.push(crate::store_link::StoreChange::of(update));
            }
        },
    );
    (subscription, seen)
}

fn title(browser: &Browser, tab: &TabId, title: &str) {
    let _ = browser.host.store().dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            title: Some(title.into()),
            ..PageUpdate::default()
        },
    });
}

fn deliver_first(
    cx: &mut TestAppContext,
    browser: &Browser,
    seen: &std::sync::Mutex<Vec<crate::store_link::StoreChange>>,
) {
    let first = seen
        .lock()
        .ok()
        .and_then(|seen| seen.first().cloned())
        .expect("a recorded change");
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.on_store_change(first, window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    browser.redraw(cx);
}

fn drawn_title(cx: &mut TestAppContext, browser: &Browser, tab: &TabId) -> Option<String> {
    browser.view(cx, |view| {
        view.sidebar_drawn()
            .and_then(|state| state.tab(tab.as_str()).map(|t| t.title.clone()))
    })
}

#[gpui::test]
fn opening_the_new_tab_bar_reuses_an_unchanged_sidebar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    super::support::setting(&browser, cx, "newTabOpens", "commandBar");
    browser.redraw(cx);
    let before = browser.view(cx, |view| view.sidebar_drawn().unwrap());
    browser.keys(cx, "cmd-t");
    assert!(browser.bounds(cx, "command-panel").is_some());
    browser.view(cx, |view| {
        assert!(view.panel().is_open());
        assert!(std::sync::Arc::ptr_eq(
            &before,
            &view.sidebar_drawn().unwrap()
        ));
    });
}

#[gpui::test]
fn opening_the_new_tab_bar_includes_a_pending_title_change(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.redraw(cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            title(&browser, &tab, "Renamed before opening");
            view.open_panel(true, None, window, cx);
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert_eq!(
        drawn_title(cx, &browser, &tab).as_deref(),
        Some("Renamed before opening")
    );
}

#[gpui::test]
fn a_title_committed_while_a_progress_tick_waits_still_reaches_the_sidebar(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                loading: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
    let (_subscription, seen) = recorder(&browser);
    let _ = browser.host.store().dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update: progress(3),
    });
    title(&browser, &tab, "Renamed while loading");
    deliver_first(cx, &browser, &seen);
    assert_eq!(
        drawn_title(cx, &browser, &tab).as_deref(),
        Some("Renamed while loading"),
        "the sidebar draws a title that landed behind a progress tick"
    );
}

#[gpui::test]
fn a_title_committed_while_another_windows_change_waits_still_reaches_the_sidebar(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let own = browser.active();
    let other_window = browser
        .host
        .open_window(WindowKind::Main, Some("https://elsewhere.test/"))
        .expect("another window");
    let other = browser
        .state()
        .window(other_window.as_str())
        .and_then(|w| w.active_tab().cloned())
        .expect("the other window's tab");
    cx.run_until_parked();
    browser.redraw(cx);
    let (_subscription, seen) = recorder(&browser);
    title(&browser, &other, "Elsewhere, renamed");
    title(&browser, &own, "Here, renamed");
    deliver_first(cx, &browser, &seen);
    assert_eq!(
        drawn_title(cx, &browser, &own).as_deref(),
        Some("Here, renamed"),
        "a skipped change for another window doesn't swallow this window's title"
    );
}

fn download_tick(i: usize) -> Action {
    Action::UpsertDownload {
        download: Box::new(ardia_state::downloads::Download {
            id: ardia_state::DownloadId::new("tick-download"),
            url: "https://example.com/big.zip".into(),
            filename: "big.zip".into(),
            path: "/tmp/big.zip".into(),
            state: ardia_state::downloads::DownloadState::Downloading,
            paused: false,
            dangerous: None,
            received: 1_000_000.0 * (i as f64 + 1.0),
            total: 100_000_000.0,
            speed: 1_000_000.0,
            mime_type: "application/zip".into(),
            profile: None,
            off_the_record: None,
            staging: None,
            start_time: None,
            file: None,
            extra: Default::default(),
        }),
    }
}

fn library_run(
    cx: &mut TestAppContext,
    two: &Two,
    name: &str,
    action: impl Fn(usize) -> Action,
) -> Run {
    for handle in [two.first.handle.into(), two.second] {
        let _ = cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
    let mut rows = 0;
    let mut spent = Vec::new();
    let sections_before = crate::sidebar::model::sections_built();
    for i in 0..TICKS {
        let before = crate::sidebar::tab_row::rows_built();
        let at = Instant::now();
        let _ = two.first.host.store().dispatch(action(i));
        cx.run_until_parked();
        rows += crate::sidebar::tab_row::rows_built() - before;
        spent.push(at.elapsed());
    }
    let sections = crate::sidebar::model::sections_built() - sections_before;
    println!(
        "PERF\ttick_scope\t{name}\trows_built={rows}\tsections_built={sections}\tticks={TICKS}\tmedian_tick_us={:.0}",
        median(spent).as_secs_f64() * 1e6
    );
    Run { rows, sections }
}

#[gpui::test]
fn cached_tab_rows_release_old_sections_after_page_updates(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.test/");
    browser.new_tab(cx, "https://third.test/");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(point(px(900.), px(420.)), None, Modifiers::none());
    visual.run_until_parked();
    browser.settle_rows(cx);
    title(&browser, &first, "Changed first");
    cx.run_until_parked();
    let old = std::rc::Rc::downgrade(&crate::sidebar::model::shared_sections(
        &browser.state(),
        browser.window.as_str(),
    ));
    assert!(
        old.strong_count() > 1,
        "the sidebar uses the memoized sections"
    );
    let before = crate::sidebar::tab_row::rows_built();
    title(&browser, &second, "Changed second");
    cx.run_until_parked();
    assert_eq!(crate::sidebar::tab_row::rows_built() - before, 1);
    assert_eq!(
        drawn_title(cx, &browser, &second).as_deref(),
        Some("Changed second")
    );
    assert!(
        old.upgrade().is_none(),
        "the first row kept the previous tab list alive"
    );
}

#[gpui::test]
fn cached_tab_rows_release_cleared_history(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.store()
            .dispatch(Action::RecordVisit {
                profile: super::support::default_profile(host),
                url: "https://visited.test/".into(),
                title: "Visited".into(),
                favicon: None,
            })
            .unwrap();
    });
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(point(px(900.), px(420.)), None, Modifiers::none());
    visual.run_until_parked();
    browser.settle_rows(cx);
    let tab = browser.active();
    let row = super::support::tab_row(&browser, cx, &tab);
    let profile = super::support::active_profile(&browser);
    let history = std::sync::Arc::downgrade(browser.state().history_of(&profile).unwrap());
    assert!(!history.upgrade().unwrap().is_empty());
    let before = crate::sidebar::tab_row::rows_built();
    browser.act(
        cx,
        Action::ClearHistory {
            profile: profile.clone(),
            since: None,
            until: i64::MAX,
        },
    );
    assert_eq!(super::support::tab_row(&browser, cx, &tab), row);
    assert_eq!(crate::sidebar::tab_row::rows_built(), before);
    assert!(browser.view(cx, |view| {
        view.sidebar_drawn()
            .unwrap()
            .history_of(&profile)
            .unwrap()
            .is_empty()
    }));
    assert!(history.upgrade().is_none());
}

#[gpui::test]
fn download_progress_and_history_visits_rebuild_no_sidebar_rows(cx: &mut TestAppContext) {
    let two = two_windows(cx);
    let profile = two
        .first
        .state()
        .window(two.first.window.as_str())
        .expect("the first window")
        .profile_id
        .clone();
    let downloads = library_run(cx, &two, "download progress", download_tick);
    let visits = library_run(cx, &two, "history visit", |i| Action::RecordVisit {
        profile: profile.clone(),
        url: format!("https://visited{i}.test/"),
        title: format!("Visited {i}"),
        favicon: None,
    });
    let drawn_received = two.first.view(cx, |view| {
        view.sidebar_drawn()
            .and_then(|state| state.downloads.items().first().map(|d| d.received))
    });
    assert_eq!(
        drawn_received,
        Some(1_000_000.0 * TICKS as f64),
        "the sidebar draws the latest download progress"
    );
    assert_eq!(
        (downloads.rows, visits.rows),
        (0, 0),
        "download progress and history visits redraw no tab rows in either window"
    );
    assert_eq!(
        (downloads.sections, visits.sections),
        (0, 0),
        "download progress and history visits build no sidebar sections"
    );
}

#[gpui::test]
fn a_window_notify_sharing_an_update_with_a_library_change_still_rebuilds_rows(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.redraw(cx);
    let (_subscription, seen) = recorder(&browser);
    let _ = browser.host.store().dispatch(download_tick(0));
    let change = seen
        .lock()
        .ok()
        .and_then(|seen| seen.first().cloned())
        .expect("a recorded change");
    let before = crate::sidebar::tab_row::rows_built();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.on_store_change(change, window, cx);
            cx.notify();
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert!(
        crate::sidebar::tab_row::rows_built() > before,
        "a window notify in the same update as a library change still invalidates the rows"
    );
}

fn detail_tick(i: usize) -> PageUpdate {
    match i % 3 {
        0 => PageUpdate {
            title: Some(format!("Inbox ({i})")),
            ..PageUpdate::default()
        },
        1 => PageUpdate {
            unread_count: Some(i as u32),
            ..PageUpdate::default()
        },
        _ => PageUpdate {
            audible: Some(i.is_multiple_of(2)),
            ..PageUpdate::default()
        },
    }
}

#[gpui::test]
fn a_background_tab_changing_rebuilds_only_its_own_row(cx: &mut TestAppContext) {
    let two = two_windows(cx);
    let tab = two.first_tabs[1].clone();
    for handle in [two.first.handle.into(), two.second] {
        let _ = cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
    let mut rows = 0;
    let mut spent = Vec::new();
    for i in 0..TICKS {
        let (built, took) = tick(cx, &two, &tab, detail_tick(i));
        rows += built;
        spent.push(took);
    }
    println!(
        "PERF\ttick_scope\tbackground tab details in the 200-tab window\trows_built={rows}\tticks={TICKS}\tmedian_tick_us={:.0}",
        median(spent).as_secs_f64() * 1e6
    );
    title(&two.first, &tab, "Renamed in place");
    cx.run_until_parked();
    assert_eq!(
        drawn_title(cx, &two.first, &tab).as_deref(),
        Some("Renamed in place"),
        "the sidebar draws the tab's new title"
    );
    assert_eq!(
        rows, TICKS as u64,
        "a shown background tab's title, unread count or sound rebuilds its own row, and only it, each tick"
    );
}

#[gpui::test]
fn pinning_a_tab_still_rebuilds_the_other_rows(cx: &mut TestAppContext) {
    let two = two_windows(cx);
    let tab = two.first_tabs[1].clone();
    for handle in [two.first.handle.into(), two.second] {
        let _ = cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
    let before = crate::sidebar::tab_row::rows_built();
    let _ = two.first.host.store().dispatch(Action::SetPin {
        tab,
        pin: Some(ardia_state::model::TabPin::Row),
    });
    cx.run_until_parked();
    let rows = crate::sidebar::tab_row::rows_built() - before;
    assert!(
        rows > 1,
        "a pin moves rows between lanes, so every row's drag tables are built again ({rows} rows)"
    );
}

#[gpui::test]
fn a_peek_tab_s_favicon_redraws_its_source_row(cx: &mut TestAppContext) {
    let two = two_windows(cx);
    let source = two.first_tabs[1].clone();
    let _ = two.first.host.store().dispatch(Action::OpenPeek {
        window: two.first.window.clone(),
        url: "https://peeked.test/".into(),
        source: Some(source),
    });
    cx.run_until_parked();
    let peek = two
        .first
        .state()
        .window(two.first.window.as_str())
        .and_then(|w| w.chrome.peek.as_ref().map(|p| p.tab_id.clone()))
        .expect("a Peek opens");
    for handle in [two.first.handle.into(), two.second] {
        let _ = cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
    let before = crate::sidebar::tab_row::rows_built();
    let _ = two.first.host.store().dispatch(Action::UpdatePage {
        tab: peek,
        update: PageUpdate {
            favicon: Some(Some("data:image/png;base64,AAAA".into())),
            ..PageUpdate::default()
        },
    });
    cx.run_until_parked();
    let rows = crate::sidebar::tab_row::rows_built() - before;
    assert!(
        rows >= 1,
        "the source row draws the Peek's icon, so a Peek favicon rebuilds the rows ({rows} rows)"
    );
}

#[gpui::test]
fn a_structural_change_skipped_for_another_window_still_rebuilds_rows_later(
    cx: &mut TestAppContext,
) {
    let two = two_windows(cx);
    let local = two.first_tabs[1].clone();
    for handle in [two.first.handle.into(), two.second] {
        let _ = cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
    let _ = two.first.host.store().dispatch(Action::SetEngine {
        tab: two.second_tab.clone(),
        engine: Some(ardia_state::model::PageEngine::Chromium),
    });
    cx.run_until_parked();
    let before = crate::sidebar::tab_row::rows_built();
    title(&two.first, &local, "After an engine change elsewhere");
    cx.run_until_parked();
    let rows = crate::sidebar::tab_row::rows_built() - before;
    assert!(
        rows > 1,
        "a change another window absorbed quietly can still change rows here, so the next tick rebuilds them ({rows} rows)"
    );
}

#[gpui::test]
fn a_redraw_after_a_skipped_change_still_leaves_the_next_tick_to_rebuild_rows(
    cx: &mut TestAppContext,
) {
    let two = two_windows(cx);
    let local = two.first_tabs[1].clone();
    let _ = two.first.host.store().dispatch(Action::RenameTab {
        tab: two.second_tab.clone(),
        title: Some("Renamed elsewhere".into()),
    });
    cx.run_until_parked();
    let _ = cx.update_window(two.first.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    let before = crate::sidebar::tab_row::rows_built();
    title(&two.first, &local, "After a redraw");
    cx.run_until_parked();
    let rows = crate::sidebar::tab_row::rows_built() - before;
    assert!(
        rows > 1,
        "rows are reused only against the state they were built from, whatever was drawn in between ({rows} rows)"
    );
}

#[test]
fn the_page_details_comparison_lets_cleared_history_go() {
    use std::sync::Arc;

    use crate::window::panes::page_details_only;

    let host = crate::mock::MockUiHost::new(Arc::new(ardia_state::BrowserStore::in_memory(
        crate::mock::fresh_state(),
        ardia_state::IdGen::with_launch("page-details-history"),
    )));
    let store = host.store();
    let profile = store.snapshot().profile_order[0].clone();
    let before = store.snapshot();
    store
        .dispatch(Action::RecordVisit {
            profile: profile.clone(),
            url: "https://github.com/".into(),
            title: "GitHub".into(),
            favicon: None,
        })
        .unwrap();
    let after = store.snapshot();
    let history = Arc::downgrade(after.history_of(&profile).unwrap());
    store
        .dispatch(Action::AddBookmark {
            profile: profile.clone(),
            parent: None,
            title: "GitHub".into(),
            url: "https://github.com/".into(),
        })
        .unwrap();
    let marked = store.snapshot();
    assert!(page_details_only(&before, &after));
    assert!(page_details_only(&before, &after));
    assert!(!page_details_only(&after, &marked));
    assert!(!page_details_only(&after, &marked));
    assert!(page_details_only(&before, &after));
    drop((after, marked));
    store
        .dispatch(Action::ClearHistory {
            profile: profile.clone(),
            since: None,
            until: i64::MAX,
        })
        .unwrap();
    assert!(store.snapshot().history_of(&profile).unwrap().is_empty());
    assert_eq!(history.strong_count(), 0);
}
