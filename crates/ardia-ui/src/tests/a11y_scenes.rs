use std::sync::Arc;
use std::time::Duration;

use ardia_state::model::{TabLayout, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab, TabId};
use gpui::accesskit::{Action as A11yAction, Role};
use gpui::{
    AnyWindowHandle, SharedString, TestAppContext, VisualTestContext, WindowHandle, point, px,
};

use super::support::{AnyWindow, Browser, OpenWindow, SteppedClock};
use crate::mock::MockUiHost;
use crate::msg::Msg;
use crate::settings::SettingsWindowView;
use crate::settings::rows::Pane;
use crate::sidebar::motion_clock;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

#[derive(Clone, Debug)]
pub struct Node {
    pub role: Role,
    pub label: String,
    pub presses: bool,
}

pub fn tree(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<Node> {
    window.with_view(cx, |_, window, _| window.activate_a11y_for_tests());
    cx.run_until_parked();
    window.with_view(cx, |_, window, cx| {
        window.refresh();
        cx.refresh_windows();
    });
    cx.run_until_parked();
    window
        .with_view(cx, |_, window, _| window.a11y_tree_for_tests())
        .expect("an accessibility tree once assistive technology is active")
        .nodes
        .iter()
        .map(|(_, data)| Node {
            role: data.role(),
            label: data.label().unwrap_or_default().to_owned(),
            presses: data.supports_action(A11yAction::Click),
        })
        .collect()
}

pub fn titled(browser: &Browser, cx: &mut TestAppContext, url: &str, title: &str) -> TabId {
    let tab = browser.new_tab(cx, url);
    browser.act(
        cx,
        Action::RenameTab {
            tab: tab.clone(),
            title: Some(title.to_owned()),
        },
    );
    tab
}

pub fn send(browser: &Browser, cx: &mut TestAppContext, msg: Msg) {
    browser.update(cx, |view, window, cx| view.handle(msg, window, cx));
    cx.run_until_parked();
}

pub fn frames(browser: &Browser, cx: &mut TestAppContext, for_ms: u64) {
    const FRAME_MS: u64 = 16;
    assert!(
        motion_clock::stepped(),
        "hold a SteppedClock across the scene"
    );
    let frame = Duration::from_millis(FRAME_MS);
    for _ in 0..for_ms.div_ceil(FRAME_MS).max(1) {
        motion_clock::advance(frame);
        cx.executor().advance_clock(frame);
        browser.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn consecutive_frame_batches_advance_both_clocks_together(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let start = motion_clock::now();
    let executor_start = cx.executor().now();
    frames(&browser, cx, 17);
    frames(&browser, cx, 16);
    let elapsed = Duration::from_millis(48);
    assert_eq!(motion_clock::now(), start + elapsed);
    assert_eq!(cx.executor().now(), executor_start + elapsed);
}

pub fn click(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &'static str) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::none());
    visual.run_until_parked();
}

pub fn sidebar(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let tile = titled(&browser, cx, "https://tile.example", "Tile Page");
    browser.set_pin(cx, &tile, Some(TabPin::TILE));
    let first = titled(&browser, cx, "https://one.example", "First Page");
    let second = titled(&browser, cx, "https://two.example", "Second Page");
    browser.create_group(cx, vec![first, second], "Kyrra");
    let loud = titled(&browser, cx, "https://loud.example", "Loud Page");
    browser.update_page(
        cx,
        &loud,
        ardia_state::PageUpdate {
            audible: Some(true),
            ..Default::default()
        },
    );
    let third = titled(&browser, cx, "https://three.example", "Third Page");
    browser.update_page(
        cx,
        &third,
        ardia_state::PageUpdate {
            loading: Some(true),
            ..Default::default()
        },
    );
    frames(&browser, cx, 400);
    tree(cx, browser.handle.into())
}

pub fn away(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    let tab = titled(&browser, cx, "https://home.example/start", "Home Page");
    browser.set_pin(cx, &tab, Some(TabPin::Row));
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: ardia_state::PageUpdate {
                url: Some("https://elsewhere.example/page".into()),
                title: Some("Elsewhere".into()),
                ..Default::default()
            },
        },
    );
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn peek(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    let source = browser.active();
    browser.open_peek(cx, "https://peek.example/page", Some(source));
    browser.open_peek_fully(cx);
    tree(cx, browser.handle.into())
}

pub fn tile_letters(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.set_pin(cx, &tab, Some(TabPin::TILE));
    send(&browser, cx, Msg::TileLetters(Some(tab)));
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn strip(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.patch(cx, SettingsPatch::new().set("tabStripMode", "simple"));
    for i in 0..40 {
        browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: NewTab {
                    url: Some(format!("https://site{i}.example/page")),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a tab");
    }
    cx.run_until_parked();
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn engine(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open_with(cx, |host| host.set_webkit(true, false, false));
    browser.new_tab(cx, "https://app.example/inbox");
    browser.patch(
        cx,
        SettingsPatch::new().set(
            "websiteEngines",
            serde_json::json!({ "https://app.example": "webkit" }),
        ),
    );
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn new_tab_page(cx: &mut TestAppContext, personalize: bool) -> Vec<Node> {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    if personalize {
        click(cx, browser.handle.into(), "ntp-customize");
        browser.redraw(cx);
    }
    tree(cx, browser.handle.into())
}

pub fn settings_window(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    prepare(&host);
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    (host, handle)
}

pub fn settings_command(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    command: &str,
) {
    let command = SharedString::from(command.to_owned());
    handle.with_view(cx, |view, window, cx| {
        view.handle(Msg::Command(command), window, cx)
    });
    cx.run_until_parked();
}

pub fn pane(cx: &mut TestAppContext, pane: Pane, prepare: impl FnOnce(&MockUiHost)) -> Vec<Node> {
    let (_, handle) = settings_window(cx, prepare);
    handle.with_view(cx, |view, _, cx| view.select(pane, cx));
    cx.run_until_parked();
    tree(cx, handle.into())
}

pub fn subpage(cx: &mut TestAppContext, command: &str) -> Vec<Node> {
    let (_, handle) = settings_window(cx, |_| {});
    settings_command(cx, handle, command);
    tree(cx, handle.into())
}

pub fn webkit_limits(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = settings_window(cx, |host| host.set_webkit(true, false, false));
    click(cx, handle.into(), "engine-mode-about");
    tree(cx, handle.into())
}

pub fn recovery_kit(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = settings_window(cx, |host| {
        host.queue_sync_answer(crate::sync_api::SyncAnswer::Folder(Some(
            crate::sync_api::FolderInfo {
                path: "/tmp/sync-test/Ardia Sync".into(),
                default_path: "/tmp/sync-test/Ardia Sync".into(),
                icloud_available: true,
                exists: true,
                writable: true,
                ..Default::default()
            },
        )));
    });
    settings_command(cx, handle, "settings:sync:turnOn");
    tree(cx, handle.into())
}

pub fn live_folders(cx: &mut TestAppContext) -> Vec<Node> {
    use crate::sidebar::live_folders::rows::fixtures::{folder, pr};
    use crate::sidebar::live_folders::rows::{
        ErrorKind, FetchState, FolderData, FolderKind, LiveSource, Section, Status,
    };
    let browser = Browser::open(cx);
    let tab = titled(&browser, cx, "https://github.com/o/r/pull/9", "PR 9");
    browser.act(
        cx,
        Action::SetTabLiveItem {
            tab: tab.clone(),
            live_item: Some(ardia_state::model::LiveItem {
                folder_id: "lf".into(),
                item_id: "9".into(),
                completed: false,
            }),
            home: Some(Some("https://github.com/o/r/pull/9".into())),
        },
    );
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: ardia_state::PageUpdate {
                url: Some("https://github.com/o/r/pull/9/files".into()),
                ..Default::default()
            },
        },
    );
    let data = FolderData {
        items: vec![
            pr("9", Section::Authored, None),
            pr("s1", Section::Authored, Some(("stack", 1))),
            pr("s2", Section::Authored, Some(("stack", 2))),
        ],
        status: Some(Status {
            state: FetchState::Idle,
            last_fetch: Some(0),
            error: Some((ErrorKind::SignedOut, LiveSource::Github)),
        }),
        ..FolderData::default()
    };
    browser
        .host
        .set_live_folder(folder(FolderKind::PullRequests), data);
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn shared_folder(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    let first = titled(&browser, cx, "https://one.example", "First Page");
    let second = titled(&browser, cx, "https://two.example", "Second Page");
    browser.create_group(cx, vec![first, second], "Shared");
    let state = browser.state();
    let group = state
        .groups
        .values()
        .find(|g| g.name == "Shared")
        .expect("the group")
        .clone();
    browser.update_group(
        cx,
        &group.id,
        ardia_state::actions::GroupPatch {
            pinned: Some(true),
            ..Default::default()
        },
    );
    let group = browser
        .state()
        .group(group.id.as_str())
        .expect("the group")
        .clone();
    browser.host.set_sync_status(crate::host_data::SyncStatus {
        loaded: true,
        enabled: true,
        shared_folders: vec![crate::host_data::SharedFolderStatus {
            profile_id: group.profile_id.clone(),
            group_key: group.pin_key().to_owned(),
            path: "/tmp/shared".into(),
            reachable: true,
            added_at: None,
            state: crate::host_data::SharedFolderState::default(),
            status_text: String::new(),
        }],
        ..Default::default()
    });
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn hover_card(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let sleeper = browser.new_tab(cx, "https://sleep.example/");
    browser.new_tab(cx, "https://awake.example/");
    browser.sleep_tabs(cx, vec![sleeper.clone()]);
    browser.settle_rows(cx);
    let selector: &'static str =
        Box::leak(format!("tab-row:{}", sleeper.as_str()).into_boxed_str());
    let row = browser.drawn(cx, selector);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        gpui::Modifiers::none(),
    );
    for _ in 0..200 {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        if visual.debug_bounds("tab-hover-card").is_some() {
            break;
        }
    }
    frames(&browser, cx, 300);
    tree(cx, browser.handle.into())
}

pub fn now_playing(duration: Option<f64>) -> crate::media::session::NowPlaying {
    crate::media::session::NowPlaying::sanitized(&serde_json::json!({
        "title": "A Song",
        "artist": "A Band",
        "playbackState": "playing",
        "position": 30.0,
        "duration": duration,
        "playbackRate": 1.0,
        "timestamp": crate::media::mini_player::now_ms(),
        "actions": ["play", "pause"],
        "controllable": true,
    }))
    .expect("a report")
}

pub fn player(cx: &mut TestAppContext, live: bool) -> Vec<Node> {
    let browser = Browser::open(cx);
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.activate_tab(cx, &music);
    browser.host.set_now_playing(
        &music,
        Some(now_playing(if live { None } else { Some(240.0) })),
        crate::media::mini_player::now_ms(),
    );
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn share_picker(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_display_request(
        &tab,
        crate::media::share::DisplayRequest {
            id: "req-1".into(),
            origin: "https://meet.example".into(),
            frame_origin: "https://meet.example".into(),
            audio: None,
            controller: false,
        },
    );
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn site_controls(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://news.example/story");
    browser.host.set_site_panel(
        tab,
        crate::site::SitePanel {
            settings: Some(crate::site::model::SiteSettings::from_json(
                &serde_json::json!({
                    "camera": {"value": "allow", "isDefault": false},
                    "location": {"value": "ask", "isDefault": true}
                }),
            )),
            blocker: Some(crate::site::model::SiteBlocker {
                enabled: true,
                allowed: false,
            }),
            ..Default::default()
        },
    );
    send(
        &browser,
        cx,
        Msg::TogglePopover(ardia_state::windows::Popover::SiteControls),
    );
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn bookmarks(cx: &mut TestAppContext, open_folder: bool) -> Vec<Node> {
    use crate::pages::bookmarks::edits;
    let browser = Browser::open(cx);
    let profile = browser
        .state()
        .tab(browser.active().as_str())
        .expect("a tab")
        .profile_id
        .clone();
    let store = browser.host.store();
    edits::add_url_to_bar(store, &profile, "Alpha", "https://alpha.example/").expect("added");
    let folder = edits::add_folder_to_bar(store, &profile, "Work").expect("added");
    edits::add_url(
        store,
        &profile,
        &folder,
        None,
        "Inside",
        "https://inside.example/",
    )
    .expect("added");
    browser.patch(cx, SettingsPatch::new().set("bookmarksBar", "always"));
    browser.redraw(cx);
    if open_folder {
        browser.click(cx, "bookmarks-bar-item:Work");
    }
    tree(cx, browser.handle.into())
}

pub fn report(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    browser
        .host
        .set_report(Some(crate::report::state::ReportView {
            window: Some(browser.window.clone()),
            ..Default::default()
        }));
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub fn icon_picker(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let profile = browser
        .state()
        .tab(browser.active().as_str())
        .expect("a tab")
        .profile_id
        .clone();
    send(
        &browser,
        cx,
        Msg::People(crate::profiles::layer::PeopleMsg::OpenIconPicker {
            profile,
            place: crate::profiles::layer::ProfilePlace::Sidebar,
        }),
    );
    frames(&browser, cx, 300);
    tree(cx, browser.handle.into())
}

pub fn ntp_extras(cx: &mut TestAppContext, notes_open: bool) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.ntp_extras = Some(ardia_state::ntp_extras::NtpExtras {
                check_in: true,
                telemetry: ardia_state::ntp_extras::TelemetryChoice {
                    sharing: false,
                    decided: false,
                    ask_done: false,
                },
                existing_user: true,
                release_notes: ardia_state::ntp_extras::RELEASE_NOTES.first(),
            })
        })
    });
    browser.keys(cx, "cmd-t");
    frames(&browser, cx, 600);
    if notes_open && browser.bounds(cx, "ntp-postcard-card").is_some() {
        click(cx, browser.handle.into(), "ntp-postcard-card");
        frames(&browser, cx, 600);
    }
    tree(cx, browser.handle.into())
}

pub fn control_pill(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(crate::window::page_overlays::ProgramControl {
                connected: true,
                runs: 1,
                ..Default::default()
            })
        })
    });
    frames(&browser, cx, 400);
    tree(cx, browser.handle.into())
}

pub fn new_tab_notice(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let opened = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some("https://opened.example/".into()),
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("a tab id");
    cx.run_until_parked();
    browser.act(
        cx,
        Action::PushToast {
            window: browser.window.clone(),
            toast: crate::popovers::toast::new_tab_toast(&opened, motion_clock::now_ms()),
        },
    );
    frames(&browser, cx, 400);
    tree(cx, browser.handle.into())
}

pub fn developer_bar(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "http://localhost:3000/");
    browser.patch(
        cx,
        SettingsPatch::new().set(
            "developerModeSites",
            serde_json::json!({ "localhost:3000": true, "localhost": true }),
        ),
    );
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}
