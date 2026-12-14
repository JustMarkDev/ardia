use std::time::{Duration, Instant};

use ardia_state::DownloadId;
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::history::HistoryEntry;
use ardia_state::{Action, ProfileId};
use gpui::AppContext;
use gpui::Focusable;
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle};
use serde_json::json;

use super::support::{Browser, active_profile as profile, open_settings as settings};
use crate::UiHost;
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::data::SettingsQuery;

const FRAMES: u32 = 40;

fn frame_cost(cx: &mut TestAppContext, window: AnyWindowHandle) -> Duration {
    for _ in 0..5 {
        cx.update_window(window, |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
    }
    let mut samples = Vec::new();
    for _ in 0..FRAMES {
        let spent = cx
            .update_window(window, |_, w, cx| {
                w.refresh();
                let at = Instant::now();
                w.draw(cx).clear(cx);
                at.elapsed()
            })
            .unwrap();
        samples.push(spent);
    }
    samples.sort();
    samples[samples.len() / 2]
}

fn report(name: &str, n: usize, cost: Duration) {
    println!("PERF\t{name}\t{n}\t{:.1}", cost.as_secs_f64() * 1e6);
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in sidebar timing measurement, #9472"]
fn list_perf_favicon(cx: &mut TestAppContext) {
    use base64::Engine as _;
    let completed = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = completed.clone();
    cx.update(|cx| {
        crate::primitives::favicon::start_data_uri_decoder(cx, move |_, _| {
            seen.set(seen.get() + 1);
        });
    });
    let browser = Browser::open(cx);
    cx.simulate_window_resize(
        browser.handle.into(),
        gpui::size(gpui::px(1200.), gpui::px(4600.)),
    );
    cx.run_until_parked();
    for i in 0..100u8 {
        let uri = if i % 2 == 0 {
            format!(
                "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><circle cx='16' cy='16' r='15' fill='#{i:02x}20dc'/></svg>"
            )
        } else {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(32, 32, image::Rgba([i, 32, 220, 255]))
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(png.into_inner())
            )
        };
        let tab = browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: ardia_state::NewTab {
                    url: Some(format!("https://site{i}.example/")),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        browser.host.dispatch(Action::UpdatePage {
            tab,
            update: ardia_state::PageUpdate {
                favicon: Some(Some(uri)),
                ..Default::default()
            },
        });
    }
    let start = Instant::now();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.on_store(ardia_state::Topics::ALL, window, cx);
        })
        .unwrap();
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        report("sidebar", 100, start.elapsed());
    })
    .unwrap();
    assert_eq!(completed.get(), 0);
    cx.run_until_parked();
    assert_eq!(completed.get(), 100);
}

fn download(i: usize) -> Download {
    let name = format!("file-{i}.pdf");
    Download {
        id: DownloadId::new(format!("d{i}")),
        url: format!("https://files.example/{name}"),
        path: format!("/nowhere/{name}"),
        filename: name,
        state: DownloadState::Finished,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: String::new(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    }
}

fn history_case(cx: &mut TestAppContext, n: usize, query: &str) -> Duration {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    let now = ardia_state::store::now_ms();
    let entries = (0..n)
        .map(|i| HistoryEntry {
            url: format!("https://site{}.example/page/{i}", i % 97),
            title: format!("Page number {i} about things"),
            favicon: None,
            visits: 1,
            last_visit: now - (i as i64) * 600_000,
            visit_times: Vec::new(),
        })
        .collect();
    browser.act(cx, Action::ReplaceHistory { profile, entries });
    let url = if query.is_empty() {
        "ardia://history".to_owned()
    } else {
        format!("ardia://history?q={query}")
    };
    browser.new_tab(cx, &url);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "history-list").is_some());
    frame_cost(cx, browser.handle.into())
}

fn bookmarks_case(cx: &mut TestAppContext, n: usize, query: &str) -> Duration {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    for i in 0..n {
        browser.host.dispatch(Action::AddBookmark {
            profile: profile.clone(),
            parent: None,
            title: format!("Bookmark {i}"),
            url: format!("https://site{}.example/b/{i}", i % 89),
        });
    }
    cx.run_until_parked();
    let url = if query.is_empty() {
        "ardia://bookmarks".to_owned()
    } else {
        format!("ardia://bookmarks?q={query}")
    };
    browser.new_tab(cx, &url);
    browser.redraw(cx);
    frame_cost(cx, browser.handle.into())
}

fn downloads_case(cx: &mut TestAppContext, n: usize) -> Duration {
    let browser = Browser::open(cx);
    for i in 0..n {
        browser.host.dispatch(Action::UpsertDownload {
            download: Box::new(download(i)),
        });
    }
    cx.run_until_parked();
    browser.new_tab(cx, "ardia://downloads");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "downloads-page").is_some());
    frame_cost(cx, browser.handle.into())
}

fn tab_menu_case(cx: &mut TestAppContext, tabs: usize) -> Duration {
    let browser = Browser::open(cx);
    for i in 0..tabs {
        browser.new_tab(cx, &format!("https://site{i}.example/"));
    }
    let tab = browser.active();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(
                crate::msg::Msg::Menu(Some((
                    crate::msg::MenuTarget::Tab(tab),
                    gpui::point(gpui::px(400.), gpui::px(60.)),
                ))),
                window,
                cx,
            )
        })
        .expect("open");
    browser.redraw(cx);
    frame_cost(cx, browser.handle.into())
}

fn idle_browser_case(cx: &mut TestAppContext) -> Duration {
    let browser = Browser::open(cx);
    browser.redraw(cx);
    frame_cost(cx, browser.handle.into())
}

fn settings_profile(host: &MockUiHost) -> ProfileId {
    ProfileId::from(host.store().snapshot().settings.default_profile_id.clone())
}

fn send(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, command: &str) {
    let command = gpui::SharedString::from(command.to_owned());
    handle
        .update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::Command(command), window, cx)
        })
        .expect("open");
    cx.run_until_parked();
}

fn passwords_case(cx: &mut TestAppContext, n: usize) -> Duration {
    let (host, handle) = settings(cx);
    let profile = settings_profile(&host);
    host.set_settings_value(
        SettingsQuery::PasswordsUnlocked(profile.clone()),
        json!(true),
    );
    let rows: Vec<_> = (0..n)
        .map(|i| json!({"origin": format!("https://site{i}.example"), "username": format!("user{i}")}))
        .collect();
    host.set_settings_value(
        SettingsQuery::Passwords(profile),
        json!({ "passwords": rows }),
    );
    send(cx, handle, crate::settings::subpages::OPEN_PASSWORDS);
    frame_cost(cx, handle.into())
}

fn sites_case(cx: &mut TestAppContext, n: usize) -> Duration {
    let (host, handle) = settings(cx);
    let profile = settings_profile(&host);
    let origins: Vec<_> = (0..n).map(|i| format!("https://site{i}.example")).collect();
    host.set_settings_value(
        SettingsQuery::SiteOrigins(profile),
        json!({ "origins": origins }),
    );
    send(cx, handle, crate::settings::subpages::OPEN_SITES);
    frame_cost(cx, handle.into())
}

fn extensions_case(cx: &mut TestAppContext, n: usize) -> Duration {
    let (host, handle) = settings(cx);
    let profile = settings_profile(&host);
    let icon = format!("data:image/png;base64,{}", "iVBORw0KGgo".repeat(200));
    let rows: Vec<_> = (0..n)
        .map(|i| {
            json!({"id": format!("ext{i}"), "name": format!("Extension {i}"), "version": "1.0",
            "enabled": true, "icon": icon, "permissions": ["storage", "tabs"]})
        })
        .collect();
    host.set_settings_value(
        SettingsQuery::Extensions(profile),
        json!({ "extensions": rows }),
    );
    handle
        .update(cx, |view, _, cx| {
            view.go_to(crate::settings::rows::Pane::Profiles, cx);
            view.reveal("profiles.extensions", cx)
        })
        .expect("open");
    cx.run_until_parked();
    frame_cost(cx, handle.into())
}

fn pane_case(cx: &mut TestAppContext, pane: &str) -> Duration {
    let (_, handle) = settings(cx);
    handle
        .update(cx, |view, _, cx| {
            let pane = crate::settings::rows::Pane::ALL
                .into_iter()
                .find(|p| format!("{p:?}") == pane)
                .unwrap();
            view.go_to(pane, cx)
        })
        .expect("open");
    cx.run_until_parked();
    frame_cost(cx, handle.into())
}

fn settings_search_case(cx: &mut TestAppContext, query: &str) -> Duration {
    let (_, handle) = settings(cx);
    let search = handle.read_with(cx, |view, _| view.search.clone()).unwrap();
    let window: AnyWindowHandle = handle.into();
    cx.update_window(window, |_, w, cx| {
        let focus = search.read(cx).focus_handle(cx);
        w.focus(&focus, cx);
    })
    .unwrap();
    cx.simulate_input(window, query);
    cx.run_until_parked();
    frame_cost(cx, window)
}

fn whats_sent_case(cx: &mut TestAppContext) -> Duration {
    let (_, handle) = settings(cx);
    send(cx, handle, "settings:sub:open:crashDetails");
    frame_cost(cx, handle.into())
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in list timing measurement, cargo test --release -p ardia-ui -- --ignored, #4901"]
fn list_perf_history(cx: &mut TestAppContext) {
    for n in [100, 10_000] {
        let cost = history_case(cx, n, "");
        report("history", n, cost);
    }
    let cost = history_case(cx, 10_000, "page");
    report("history?q", 10_000, cost);
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in list timing measurement, cargo test --release -p ardia-ui -- --ignored, #4901"]
fn list_perf_bookmarks(cx: &mut TestAppContext) {
    for n in [50, 5_000] {
        let cost = bookmarks_case(cx, n, "");
        report("bookmarks", n, cost);
    }
    let cost = bookmarks_case(cx, 5_000, "bookmark");
    report("bookmarks?q", 5_000, cost);
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in list timing measurement, cargo test --release -p ardia-ui -- --ignored, #4901"]
fn list_perf_downloads(cx: &mut TestAppContext) {
    for n in [10, 1_000] {
        let cost = downloads_case(cx, n);
        report("downloads", n, cost);
    }
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in list timing measurement, cargo test --release -p ardia-ui -- --ignored, #4901"]
fn list_perf_idle_browser(cx: &mut TestAppContext) {
    let cost = idle_browser_case(cx);
    report("browser-idle", 0, cost);
    let cost = tab_menu_case(cx, 60);
    report("tab-menu", 60, cost);
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in list timing measurement, cargo test --release -p ardia-ui -- --ignored, #4901"]
fn list_perf_settings(cx: &mut TestAppContext) {
    for n in [10, 1_000] {
        let cost = passwords_case(cx, n);
        report("passwords", n, cost);
    }
    for n in [5, 500] {
        let cost = sites_case(cx, n);
        report("site-exceptions", n, cost);
    }
    for n in [5, 200] {
        let cost = extensions_case(cx, n);
        report("extensions", n, cost);
    }
    let cost = pane_case(cx, "Shortcuts");
    report("shortcuts-pane", 150, cost);
    let cost = pane_case(cx, "General");
    report("general-pane", 0, cost);
    let cost = settings_search_case(cx, "a");
    report("settings-search:a", 158, cost);
    let cost = whats_sent_case(cx);
    report("whats-sent", 239, cost);
}

fn omnibox_browser(cx: &mut TestAppContext, n: usize, bookmarks: usize) -> Browser {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    super::support::setting(&browser, cx, "newTabOpens", "commandBar");
    super::support::setting(&browser, cx, "searchSuggestions", false);
    for i in 0..400 {
        browser.host.dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab {
                url: Some(format!("https://tab{i}.example.org/work/{i}")),
                background: true,
                ..Default::default()
            },
        });
    }
    for i in 0..bookmarks {
        browser.host.dispatch(Action::AddBookmark {
            profile: profile.clone(),
            parent: None,
            title: format!("Saved guide {i}"),
            url: format!("https://docs.example.org/book/{i}"),
        });
    }
    let entries = (0..n)
        .map(|i| HistoryEntry {
            url: format!("https://site{}.example.org/project/{i}/issues", i % 5000),
            title: format!("Project {i} · Issue tracker and release notes"),
            favicon: None,
            visits: (i % 37 + 1) as u32,
            last_visit: 1_800_000_000_000 - i as i64 * 60_000,
            visit_times: Vec::new(),
        })
        .collect();
    browser.act(cx, Action::ReplaceHistory { profile, entries });
    browser
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in omnibox timing measurement, #9248"]
fn list_perf_omnibox(cx: &mut TestAppContext) {
    let n = 100_000;
    let browser = omnibox_browser(cx, n, 1000);
    let window = browser.handle.into();
    let press = |cx: &mut TestAppContext, name, key| {
        let os = cx.read(|cx| cx.platform_info().os);
        let key = gpui::Keystroke::parse_with_os(&super::support::chord(key), os).unwrap();
        let at = Instant::now();
        cx.dispatch_keystroke(window, key);
        report(name, n, at.elapsed());
    };
    press(cx, "open", "cmd-t");
    let at = Instant::now();
    cx.update_window(window, |_, w, cx| w.draw(cx).clear(cx))
        .unwrap();
    report("open-draw", n, at.elapsed());
    press(cx, "first", "s");
    cx.run_until_parked();
    assert_eq!(browser.view(cx, |v| v.panel().typed().to_owned()), "s");
    assert!(browser.view(cx, |v| !v.panel().shown_completion().is_empty()));
    report("draw", n, frame_cost(cx, window));
    for key in ["i", "t", "e", "4", "2"] {
        press(cx, "warm", key);
        cx.run_until_parked();
    }
    browser.act(
        cx,
        Action::RecordVisit {
            profile: profile(&browser),
            url: "https://site420.example.org/new".into(),
            title: "Recent page".into(),
            favicon: None,
        },
    );
    press(cx, "after-visit", "0");
    cx.run_until_parked();
    assert_eq!(
        browser.view(cx, |v| v.panel().typed().to_owned()),
        "site420"
    );
    for (name, url, key) in [
        ("new-host", "https://fresh.example.net/page", "1"),
        ("bookmark", "https://docs.example.org/book/25", "2"),
        ("revisit-bookmark", "https://docs.example.org/book/25", "3"),
    ] {
        let at = Instant::now();
        browser.act(
            cx,
            Action::RecordVisit {
                profile: profile(&browser),
                url: url.into(),
                title: "Visited guide".into(),
                favicon: None,
            },
        );
        press_without_workers(&browser, cx, key);
        cx.run_until_parked();
        report(name, n, at.elapsed());
        assert!(browser.view(cx, |v| v.panel().typed().ends_with(key)));
    }
    for (prefix, key, query) in [("c", "o", "co"), ("a ", "b", "a b")] {
        browser.keys(cx, "cmd-a");
        browser.typed(cx, prefix);
        press(cx, query, key);
        cx.run_until_parked();
        assert_eq!(browser.view(cx, |v| v.panel().typed().to_owned()), query);
    }
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in cold omnibox timing measurement, #9469"]
fn list_perf_omnibox_first(cx: &mut TestAppContext) {
    let browser = omnibox_browser(cx, 1800, 0);
    browser.keys(cx, "cmd-t");
    let at = Instant::now();
    press_without_workers(&browser, cx, "s");
    report("cold-first", 1800, at.elapsed());
    cx.run_until_parked();
    assert!(browser.view(cx, |v| !v.panel().shown_completion().is_empty()));
    browser.keys(cx, "cmd-a");
    let at = Instant::now();
    for ch in ["!", "g", "h"] {
        browser.typed(cx, ch);
    }
    report("first-bang", 1800, at.elapsed());
    assert_eq!(browser.view(cx, |v| v.panel().typed().to_owned()), "!gh");
}

fn cold_omnibox(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    super::support::setting(&browser, cx, "newTabOpens", "commandBar");
    super::support::setting(&browser, cx, "searchSuggestions", false);
    let entries = (0..4096)
        .map(|i| HistoryEntry {
            url: format!("https://site{i}.example.org/"),
            title: format!("Site {i}"),
            favicon: None,
            visits: if i == 4095 { 50 } else { 1 },
            last_visit: 1_800_000_000_000,
            visit_times: Vec::new(),
        })
        .collect();
    browser.host.dispatch(Action::ReplaceHistory {
        profile: profile(&browser),
        entries,
    });
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.on_store(ardia_state::Topics::HISTORY, window, cx);
        })
        .unwrap();
    press_without_workers(&browser, cx, "cmd-t");
    cx.update_window(browser.handle.into(), |_, w, cx| w.draw(cx).clear(cx))
        .unwrap();
    browser
}

fn press_without_workers(browser: &Browser, cx: &mut TestAppContext, key: &str) {
    let os = cx.read(|cx| cx.platform_info().os);
    let key = gpui::Keystroke::parse_with_os(&super::support::chord(key), os).unwrap();
    cx.dispatch_keystroke(browser.handle.into(), key);
}

#[gpui::test]
fn omnibox_accepts_keys_while_the_first_index_is_pending(cx: &mut TestAppContext) {
    let browser = cold_omnibox(cx);
    press_without_workers(&browser, cx, "s");
    press_without_workers(&browser, cx, "i");
    browser.view(cx, |view| {
        assert_eq!(view.panel().typed(), "si");
        assert!(view.panel().chosen().is_none());
    });
    let before = browser.active();
    press_without_workers(&browser, cx, "enter");
    assert_eq!(browser.active(), before);
    cx.run_until_parked();
    assert_eq!(
        browser
            .state()
            .active_tab(browser.window.as_str())
            .unwrap()
            .url,
        "https://site4095.example.org/"
    );
}

#[gpui::test]
fn closing_the_bar_cancels_an_enter_waiting_for_history(cx: &mut TestAppContext) {
    let browser = cold_omnibox(cx);
    let before = browser.active();
    for key in ["s", "down", "enter", "escape"] {
        press_without_workers(&browser, cx, key);
    }
    cx.run_until_parked();
    assert_eq!(browser.active(), before);
    assert!(!browser.view(cx, |view| view.panel().is_open()));
}

#[gpui::test]
fn a_pending_site_keyword_keeps_text_typed_after_the_space(cx: &mut TestAppContext) {
    let browser = cold_omnibox(cx);
    for key in [
        "s", "i", "t", "e", "1", ".", "e", "x", "a", "m", "p", "l", "e", ".", "o", "r", "g",
        "space", "a", "b",
    ] {
        press_without_workers(&browser, cx, key);
    }
    cx.run_until_parked();
    browser.view(cx, |view| {
        assert_eq!(view.panel().typed(), "ab");
        assert_eq!(
            view.panel().scope.as_ref().unwrap().host,
            "site1.example.org"
        );
    });
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in list timing measurement, cargo test --release -p ardia-ui -- --ignored, #9470"]
fn list_perf_tab_strip(cx: &mut TestAppContext) {
    use crate::sidebar::{motion_clock, strip_motion};
    use gpui::{InputEvent, ScrollDelta, ScrollEvent, point, px};

    let _clock = super::support::SteppedClock::start();
    let (browser, _) = super::sidebar_scale::open_400_tabs(cx, true, false);
    browser.settle_strip(cx);
    let scroll = crate::sidebar::tab_strip::scroll_handle(&browser.window);
    assert!(scroll.max_offset().x > px(96.));
    let position = scroll.bounds().center();
    let window = browser.handle.into();
    for case in ["strip-scroll", "strip-hover", "strip-close"] {
        let mut samples = Vec::new();
        for i in 0..FRAMES + 6 {
            motion_clock::advance(super::support::FRAME);
            let direction = if i % 2 == 0 { -1. } else { 1. };
            let close = case == "strip-close";
            if close {
                let state = browser.state();
                let ids = &state.window(browser.window.as_str()).unwrap().tab_ids;
                assert_eq!(ids.len(), 400);
                browser.host.dispatch(Action::CloseTabs {
                    tabs: vec![ids[2].clone()],
                    last_closes_window: false,
                });
                browser
                    .handle
                    .update(cx, |view, w, cx| {
                        view.on_store(ardia_state::Topics::ALL, w, cx)
                    })
                    .unwrap();
            }
            let prior = scroll.offset().x;
            let elapsed = cx
                .update_window(window, |_, w, cx| {
                    match case {
                        "strip-scroll" => {
                            let event = ScrollEvent {
                                position,
                                delta: ScrollDelta::Pixels(point(px(direction * 96.), px(0.))),
                                touch_phase: gpui::TouchPhase::Moved,
                                source: gpui::ScrollSource::Pointer,
                                ..Default::default()
                            };
                            w.dispatch_event(event.to_platform_input(), cx);
                        }
                        "strip-hover" => w.simulate_mouse_move(
                            position + point(px(direction * 100.), px(0.)),
                            cx,
                        ),
                        _ => {}
                    }
                    w.refresh();
                    let at = Instant::now();
                    w.draw(cx).clear(cx);
                    at.elapsed()
                })
                .unwrap();
            if case == "strip-scroll" {
                assert_ne!(scroll.offset().x, prior);
            }
            if i >= 6 {
                samples.push(elapsed);
            }
            if close {
                strip_motion::with(&browser.window, |m| assert_eq!(m.ghosts.len(), 1));
                browser.act(
                    cx,
                    Action::NewTab {
                        window: browser.window.clone(),
                        tab: ardia_state::NewTab {
                            background: true,
                            url: Some(format!("https://extra{i}.example/")),
                            ..Default::default()
                        },
                    },
                );
                motion_clock::advance(strip_motion::SLIDE);
                browser.redraw(cx);
            }
        }
        samples.sort();
        report(case, 400, samples[samples.len() / 2]);
    }
}
