use ardia_state::model::TabPin;
use ardia_state::{Action, TabId};
use gpui::AppContext as _;
use gpui::TestAppContext;

use super::support::MacGlass;
use super::support::leaked;
use crate::media::session::{MediaAction, NowPlaying};
use crate::mock::HostCall;
use crate::tests::support::Browser;
use crate::{HostCommand, UiHost};

fn playing() -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": "A Song",
        "artist": "A Band",
        "playbackState": "playing",
        "position": 30.0,
        "duration": 240.0,
        "playbackRate": 1.0,
        "timestamp": crate::media::mini_player::now_ms(),
        "actions": ["play", "pause"],
        "controllable": true,
    }))
    .expect("a report")
}

#[gpui::test]
fn leaving_a_playing_tab_shows_the_sidebar_player_and_going_back_ends_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-player").is_none(),
        "no player for the shown tab"
    );

    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-player").is_some(),
        "the hidden playing tab gets a player"
    );

    browser.click(cx, "sidebar-player-row");
    assert_eq!(browser.active(), music, "the row goes back to the tab");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-player").is_none(),
        "going back ends the player"
    );
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::MediaAction { .. })),
        "going back never touches playback"
    );
}

#[gpui::test]
fn the_sidebar_player_has_room_above_it_with_new_tab_at_the_top(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabButtonPosition", "top"),
            from_sync: false,
        },
    );
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    for n in 0..20 {
        browser.new_tab(cx, &format!("https://example.com/{n}"));
    }
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);

    let list = browser.bounds(cx, "sidebar-list").expect("sidebar list");
    let card = browser.bounds(cx, "sidebar-player").expect("media card");
    let gap = crate::scale::points(card.top() - list.bottom());
    assert!((gap - crate::media::sidebar_player::SLOT_PAD).abs() < 0.5);
}

#[gpui::test]
fn dismissing_the_player_hides_it_without_pausing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player").is_some());

    browser.host.send(HostCommand::DismissPlayer(music.clone()));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player").is_none());
    assert!(
        browser
            .host
            .media_session(&music)
            .is_some_and(|s| s.now.is_playing())
    );
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::MediaAction { .. })),
        "dismissing never pauses"
    );
}

#[gpui::test]
fn a_tab_left_paused_gets_no_player(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    let now = crate::media::mini_player::now_ms();
    browser.host.set_now_playing(&music, Some(playing()), now);
    let mut paused = playing();
    paused.playback = crate::media::session::Playback::Paused;
    browser.host.set_now_playing(&music, Some(paused), now);
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player").is_none());
}

fn ready(state: &str, controllable: bool) -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": "Preloaded clip",
        "playbackState": state,
        "position": 0.0,
        "duration": 138.0,
        "playbackRate": 1.0,
        "timestamp": crate::media::mini_player::now_ms(),
        "actions": ["play", "pause"],
        "controllable": controllable,
    }))
    .expect("a report")
}

#[gpui::test]
fn a_pinned_tabs_hover_card_shows_the_player_only_once_its_media_has_played(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let clip = browser.new_tab(cx, "https://video.example.com/clip");
    browser.act(
        cx,
        Action::SetPin {
            tab: clip.clone(),
            pin: Some(TabPin::TILE),
        },
    );
    let now = crate::media::mini_player::now_ms();
    browser
        .host
        .set_now_playing(&clip, Some(ready("paused", true)), now);
    assert!(
        !browser.host.shows_mini_player(&clip),
        "a preloaded clip is no player"
    );
    assert!(browser.host.hover_player_waits_for_playback(&clip));
    browser
        .host
        .set_now_playing(&clip, Some(ready("playing", true)), now + 1.0);
    assert!(browser.host.shows_mini_player(&clip));
    assert!(!browser.host.hover_player_waits_for_playback(&clip));
    browser
        .host
        .set_now_playing(&clip, Some(ready("paused", true)), now + 2.0);
    assert!(
        browser.host.shows_mini_player(&clip),
        "paused after playing keeps its controls"
    );
    browser.host.set_now_playing(&clip, None, now + 3.0);
    browser
        .host
        .set_now_playing(&clip, Some(ready("playing", false)), now + 4.0);
    browser
        .host
        .set_now_playing(&clip, Some(ready("paused", true)), now + 5.0);
    assert!(
        !browser.host.shows_mini_player(&clip),
        "a sound that was never controllable is no playback"
    );
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("sidebarMediaControls", false),
            from_sync: false,
        },
    );
    assert!(!browser.host.hover_player_waits_for_playback(&clip));
}

#[gpui::test]
fn only_pinned_tabs_with_media_controls_get_the_mini_player(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    assert!(!browser.host.shows_mini_player(&music));
    browser.act(
        cx,
        Action::SetPin {
            tab: music.clone(),
            pin: Some(TabPin::TILE),
        },
    );
    assert!(browser.host.shows_mini_player(&music));
    browser
        .host
        .send(HostCommand::Media(music.clone(), MediaAction::Toggle));
    assert!(browser.host.calls().contains(&HostCall::MediaAction {
        tab: music,
        action: MediaAction::Toggle,
    }));
}

fn display_request() -> crate::media::share::DisplayRequest {
    crate::media::share::DisplayRequest {
        id: "req-1".into(),
        origin: "https://meet.example".into(),
        frame_origin: "https://meet.example".into(),
        audio: Some(crate::media::share::AudioOffer {
            tab: true,
            screen: false,
            window: None,
        }),
        controller: false,
    }
}

#[gpui::test]
fn a_page_asking_to_share_shows_the_picker_and_cancel_refuses(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_display_request(&tab, display_request());
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-picker").is_some());
    browser.click(cx, "share-cancel");
    assert!(browser.host.calls().contains(&HostCall::AnswerDisplay {
        tab,
        source: None,
        audio: false,
    }));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-picker").is_none());
}

#[gpui::test]
fn a_shared_tab_shows_the_share_bar_until_dismissed(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    let share = crate::media::share::TabShare {
        id: 1,
        switchable: true,
        captured: tab.clone(),
        origin: "https://meet.example".into(),
        dismissed: Default::default(),
    };
    browser.host.set_share_bar(&tab, &capturer, share.clone());
    for _ in 0..3 {
        browser.redraw(cx);
    }
    assert!(browser.bounds(cx, "share-bar").is_some());
    browser
        .host
        .screen_share_command(crate::host::ScreenShareCommand::DismissBar {
            capturer: capturer.clone(),
            share,
            tab: tab.clone(),
        });
    browser.redraw(cx);
    std::thread::sleep(std::time::Duration::from_millis(200));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-bar").is_none());
    assert!(
        badge_on(&browser, cx, &tab),
        "dismissing the bar keeps the share going"
    );
    assert!(badge_on(&browser, cx, &capturer));
}

#[gpui::test]
fn a_capture_badge_hides_the_peek_mark_it_would_share_a_corner_with(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let shared = browser.active();
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    let mark: &'static str = Box::leak(format!("peek-mark:{}", capturer.as_str()).into_boxed_str());
    browser.act(
        cx,
        Action::OpenPeek {
            window: browser.window.clone(),
            url: "https://peek.example/page".into(),
            source: Some(capturer.clone()),
        },
    );
    assert!(browser.bounds(cx, mark).is_some());
    share_into(&browser, cx, &shared, &capturer);
    assert!(badge_on(&browser, cx, &capturer));
    assert!(browser.bounds(cx, mark).is_none());
}

#[gpui::test]
fn a_capture_badge_hides_the_engine_mark_it_would_share_a_corner_with(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| host.set_webkit(true, false, false));
    let shared = browser.active();
    let capturer = browser.new_tab(cx, "https://app.example/call");
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(
                "websiteEngines",
                serde_json::json!({ "https://app.example": "webkit" }),
            ),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "engine-mark:safari").is_some());
    share_into(&browser, cx, &shared, &capturer);
    assert!(badge_on(&browser, cx, &capturer));
    assert!(browser.bounds(cx, "engine-mark:safari").is_none());
}

fn share_into(
    browser: &Browser,
    cx: &mut TestAppContext,
    shared: &ardia_state::TabId,
    capturer: &ardia_state::TabId,
) {
    browser.host.set_share_bar(
        shared,
        capturer,
        crate::media::share::TabShare {
            id: 1,
            switchable: true,
            captured: shared.clone(),
            origin: "https://meet.example".into(),
            dismissed: Default::default(),
        },
    );
    for _ in 0..3 {
        browser.redraw(cx);
    }
}

fn badge_on(browser: &Browser, cx: &mut TestAppContext, tab: &ardia_state::TabId) -> bool {
    let selector: &'static str =
        Box::leak(format!("capture-badge:{}", tab.as_str()).into_boxed_str());
    browser.bounds(cx, selector).is_some()
}

#[gpui::test]
fn the_shared_tab_and_the_tab_sharing_it_carry_the_screen_share_badge_in_the_sidebar(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let shared = browser.active();
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    let bystander = browser.new_tab(cx, "https://news.example/");
    browser.act(
        cx,
        Action::ActivateTab {
            tab: shared.clone(),
        },
    );
    share_into(&browser, cx, &shared, &capturer);
    assert!(badge_on(&browser, cx, &shared));
    assert!(badge_on(&browser, cx, &capturer));
    assert!(!badge_on(&browser, cx, &bystander));
}

#[gpui::test]
fn a_pinned_tile_being_shared_carries_the_screen_share_badge(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let shared = browser.new_tab(cx, "https://docs.example/");
    browser.act(
        cx,
        Action::SetPin {
            tab: shared.clone(),
            pin: Some(TabPin::TILE),
        },
    );
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    share_into(&browser, cx, &shared, &capturer);
    assert!(badge_on(&browser, cx, &shared));
}

#[gpui::test]
fn the_share_bar_says_who_sees_what_on_one_line(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    share_into(&browser, cx, &tab, &capturer);
    std::thread::sleep(std::time::Duration::from_millis(200));
    browser.redraw(cx);
    let bar = browser.bounds(cx, "share-bar").expect("the share bar");
    let label = browser.bounds(cx, "share-bar-label").expect("its label");
    assert!(
        label.size.height < gpui::px(24.),
        "the label wraps onto several lines: {label:?}"
    );
    assert!(
        label.top() >= bar.top() && label.bottom() <= bar.bottom(),
        "{label:?} spills out of {bar:?}"
    );
}

#[gpui::test]
fn escape_refuses_the_share_request(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_display_request(&tab, display_request());
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-picker").is_some());
    browser.keys(cx, "escape");
    assert!(browser.host.calls().contains(&HostCall::AnswerDisplay {
        tab,
        source: None,
        audio: false,
    }));
}

#[gpui::test]
fn enter_shares_this_tab_which_is_picked_first(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::PageUpdate {
                url: Some("https://example.com/docs/start".into()),
                ..Default::default()
            },
        },
    );
    browser.host.set_display_request(&tab, display_request());
    browser.redraw(cx);
    browser.keys(cx, "enter");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::ShareTabWith { shared, .. } if *shared == tab))
    );
}

#[gpui::test]
fn a_webkit_page_asking_to_share_is_offered_no_tabs(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::PageUpdate {
                url: Some("https://example.com/docs/start".into()),
                ..Default::default()
            },
        },
    );
    browser.act(
        cx,
        Action::SetEngine {
            tab: tab.clone(),
            engine: Some(ardia_state::model::PageEngine::Webkit),
        },
    );
    browser.host.set_display_request(&tab, display_request());
    browser.redraw(cx);
    browser.keys(cx, "enter");
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::ShareTabWith { .. }))
    );
}

#[gpui::test]
fn the_share_picker_offers_no_webkit_tab_to_share(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let asking = browser.active();
    let chromium = browser.new_tab(cx, "https://docs.example/notes");
    let webkit = browser.new_tab(cx, "https://video.example/watch");
    for tab in [&asking, &chromium, &webkit] {
        browser.act(
            cx,
            Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::PageUpdate {
                    url: Some(
                        browser
                            .state()
                            .tab(tab.as_str())
                            .map(|t| t.url.clone())
                            .filter(|url| url.starts_with("https:"))
                            .unwrap_or_else(|| "https://meet.example/room".into()),
                    ),
                    ..Default::default()
                },
            },
        );
    }
    browser.act(
        cx,
        Action::SetEngine {
            tab: webkit.clone(),
            engine: Some(ardia_state::model::PageEngine::Webkit),
        },
    );
    browser.act(
        cx,
        Action::ActivateTab {
            tab: asking.clone(),
        },
    );
    browser.host.set_display_request(&asking, display_request());
    browser.redraw(cx);
    let card = |tab: &TabId| -> &'static str {
        Box::leak(format!("share-card:tab:{tab}").into_boxed_str())
    };
    assert!(browser.bounds(cx, "share-picker").is_some());
    assert!(browser.bounds(cx, card(&asking)).is_some());
    assert!(browser.bounds(cx, card(&chromium)).is_some());
    assert!(
        browser.bounds(cx, card(&webkit)).is_none(),
        "a tab whose page is in WebKit can't be captured, so it gets no card"
    );
}

fn click_share_segment(browser: &Browser, cx: &mut TestAppContext, index: usize) {
    let strip = browser
        .bounds(cx, "share-segments")
        .expect("share-segments");
    let third = strip.size.width / 3.0;
    let point = gpui::point(
        strip.origin.x + third * (index as f32 + 0.5),
        strip.center().y,
    );
    browser.click_at(cx, point);
}

#[gpui::test]
fn native_display_picker_offers_window_and_screen_cards_without_screen_recording(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_native_display_picker(true);
    let mut request = display_request();
    request.audio = Some(crate::media::share::AudioOffer {
        tab: true,
        screen: true,
        window: Some("application".into()),
    });
    browser.host.set_display_request(&tab, request.clone());
    browser.redraw(cx);

    click_share_segment(&browser, cx, 1);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-card:window:pick").is_some());
    assert!(browser.bounds(cx, "share-open-settings").is_none());
    assert_eq!(browser.host.display_sources_calls(), 0);
    assert_eq!(browser.host.display_thumbnails_calls(), 0);
    browser.keys(cx, "enter");
    assert!(browser.host.calls().contains(&HostCall::AnswerDisplay {
        tab: tab.clone(),
        source: Some(crate::media::share::NATIVE_WINDOW_PICK.into()),
        audio: false,
    }));

    request.id = "req-2".into();
    browser.host.set_display_request(&tab, request);
    browser.redraw(cx);
    click_share_segment(&browser, cx, 2);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-card:screen:pick").is_some());
    assert!(browser.bounds(cx, "share-open-settings").is_none());
    assert_eq!(browser.host.display_sources_calls(), 0);
    assert_eq!(browser.host.display_thumbnails_calls(), 0);
    browser.keys(cx, "enter");
    assert!(browser.host.calls().contains(&HostCall::AnswerDisplay {
        tab,
        source: Some(crate::media::share::NATIVE_SCREEN_PICK.into()),
        audio: false,
    }));
}

#[gpui::test]
fn without_native_display_picker_windows_and_screen_show_permission_notice(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_native_display_picker(false);
    browser.host.set_display_request(&tab, display_request());
    browser.redraw(cx);

    click_share_segment(&browser, cx, 1);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-open-settings").is_some());
    assert!(browser.bounds(cx, "share-card:window:pick").is_none());

    click_share_segment(&browser, cx, 2);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "share-open-settings").is_some());
    assert!(browser.bounds(cx, "share-card:screen:pick").is_none());
}

fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ardia-ui-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn drop_paths(cx: &mut TestAppContext, paths: &[std::path::PathBuf]) -> Vec<String> {
    let browser = Browser::open(cx);
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    let at = gpui::point(gpui::px(600.), gpui::px(400.));
    let paths = gpui::ExternalPaths(paths.iter().cloned().collect());
    visual.simulate_event(gpui::FileDropEvent::Entered {
        position: at,
        paths,
    });
    visual.simulate_event(gpui::FileDropEvent::Pending { position: at });
    visual.simulate_event(gpui::FileDropEvent::Submit { position: at });
    visual.run_until_parked();
    browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::InstallCrx { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_crx_dropped_on_the_window_installs_it(cx: &mut TestAppContext) {
    let crx = scratch_dir("crx-drop").join("blocker.crx");
    std::fs::write(&crx, b"Cr24").unwrap();
    assert_eq!(
        drop_paths(cx, std::slice::from_ref(&crx)),
        vec![crx.to_string_lossy().into_owned()]
    );
}

#[gpui::test]
fn a_drop_installs_nothing_unless_every_file_is_a_crx_on_disk(cx: &mut TestAppContext) {
    let root = scratch_dir("crx-refused");
    let crx = root.join("blocker.crx");
    std::fs::write(&crx, b"Cr24").unwrap();
    let page = root.join("page.html");
    std::fs::write(&page, b"<p>").unwrap();
    let folder = root.join("folder.crx");
    std::fs::create_dir(&folder).unwrap();
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut refused: Vec<Vec<std::path::PathBuf>> = vec![
        vec![crx, page],
        vec![root.join("missing.crx")],
        vec![folder],
        vec![std::path::PathBuf::from("relative.crx")],
        vec![],
    ];
    #[cfg(unix)]
    let socket = root.join("socket.crx");
    #[cfg(unix)]
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    #[cfg(unix)]
    refused.push(vec![socket]);
    for paths in refused {
        assert!(
            drop_paths(cx, &paths).is_empty(),
            "{paths:?} installed something"
        );
    }
}

#[gpui::test]
fn the_sidebar_players_glass_shadow_is_not_cut_at_the_card(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    gpui::VisualTestContext::from_window(browser.handle.into(), cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("interfaceStyle", "glass"),
            from_sync: false,
        },
    );
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    let card = browser.bounds(cx, "sidebar-player").expect("the player");
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
        let around: Vec<_> = scene
            .shadows
            .iter()
            .filter(|shadow| {
                !shadow.inset.as_bool()
                    && near(
                        shadow.shape_bounds.origin.x.0 / scale,
                        f32::from(card.origin.x),
                    )
                    && near(
                        shadow.shape_bounds.size.width.0 / scale,
                        f32::from(card.size.width),
                    )
                    && near(
                        shadow.shape_bounds.origin.y.0 / scale,
                        f32::from(card.origin.y),
                    )
            })
            .collect();
        assert!(!around.is_empty(), "the player's glass casts a shadow");
        for shadow in around {
            let mask = shadow.content_mask.bounds;
            let shape = shadow.shape_bounds;
            let ends = |b: gpui::Bounds<gpui::ScaledPixels>| {
                (
                    b.origin.x.0 + b.size.width.0,
                    b.origin.y.0 + b.size.height.0,
                )
            };
            let (mask_right, mask_bottom) = ends(mask);
            let (shape_right, shape_bottom) = ends(shape);
            assert!(
                mask.origin.x.0 < shape.origin.x.0
                    && mask.origin.y.0 < shape.origin.y.0
                    && mask_right > shape_right
                    && mask_bottom > shape_bottom,
                "the shadow is masked to the card itself: mask {mask:?}, card {shape:?}"
            );
        }
    })
    .expect("open");
}

fn keyboard_to(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    for _ in 0..200 {
        browser
            .handle
            .update(cx, |_, window, cx| window.focus_next(cx))
            .expect("the window is open");
        for _ in 0..2 {
            crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(150));
            browser.redraw(cx);
        }
        let ringed = browser
            .bounds(cx, "focus-ring")
            .zip(browser.bounds(cx, selector))
            .is_some_and(|(ring, target)| {
                let apart = ring.center() - target.center();
                crate::scale::points(apart.x).abs() <= 0.5
                    && crate::scale::points(apart.y).abs() <= 0.5
            });
        if ringed {
            return;
        }
    }
    panic!("the keyboard reaches {selector}");
}

fn press_enter(browser: &Browser, cx: &mut TestAppContext) {
    let keystroke = gpui::Keystroke::parse("enter").expect("a key");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    visual.run_until_parked();
}

fn meet_call() -> NowPlaying {
    NowPlaying::sanitized(&serde_json::json!({
        "title": "Meet - abc-defg-hij",
        "playbackState": "playing",
        "position": 0.0,
        "duration": null,
        "playbackRate": 1.0,
        "timestamp": crate::media::mini_player::now_ms(),
        "hasVideo": true,
        "actions": [],
        "controllable": true,
    }))
    .expect("a report")
}

fn on_a_call(browser: &Browser, tab: &ardia_state::TabId) {
    browser.host.set_media_access(
        tab,
        crate::host_data::MediaCapture {
            camera: true,
            microphone: true,
            screen: false,
        },
    );
}

#[gpui::test]
fn a_call_card_trades_pause_and_skips_for_the_tabs_mute(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let sharing = super::page_chrome_counts::sharing_on("call-card");
    let browser = Browser::open(cx);
    let first = browser.active();
    let meet = browser.new_tab(cx, "https://meet.google.com/abc-defg-hij");
    browser.act(cx, Action::ActivateTab { tab: meet.clone() });
    on_a_call(&browser, &meet);
    browser.host.set_now_playing(
        &meet,
        Some(meet_call()),
        crate::media::mini_player::now_ms(),
    );
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-player").is_some());
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    let key = format!("sidebar-player:{}:{}", browser.window, profile);
    for gone in ["back", "ahead", "speed", "mute"] {
        assert!(
            browser
                .bounds(cx, leaked(format!("{key}:{gone}")))
                .is_none(),
            "a call has no {gone} button"
        );
    }
    let nodes = super::a11y_scenes::tree(cx, browser.handle.into());
    assert!(
        !nodes
            .iter()
            .any(|node| node.label == "Pause" || node.label == "Play"),
        "the call's artwork never pauses it"
    );
    keyboard_to(&browser, cx, leaked(format!("{key}:call-mute")));
    press_enter(&browser, cx);
    let state = browser.state();
    let tab = state.tab(meet.as_str()).expect("the call's tab");
    assert!(
        ardia_state::mute::silenced(&state, tab),
        "the keyboard reaches the resting call card's mute and Enter mutes the tab"
    );
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::MediaAction { .. })),
        "the call is never paused or skipped"
    );
    let taken = super::page_chrome_counts::taken(&sharing);
    assert_eq!(taken("media_card_call_mutes"), 1);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_live_stream_sharing_the_screen_keeps_its_playback_controls(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let radio = browser.new_tab(cx, "https://radio.example.com/live");
    browser.act(cx, Action::ActivateTab { tab: radio.clone() });
    browser.host.set_media_access(
        &radio,
        crate::host_data::MediaCapture {
            camera: false,
            microphone: false,
            screen: true,
        },
    );
    let mut stream = meet_call();
    stream.actions = vec!["play".into(), "pause".into()];
    browser
        .host
        .set_now_playing(&radio, Some(stream), crate::media::mini_player::now_ms());
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.redraw(cx);
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    let key = format!("sidebar-player:{}:{}", browser.window, profile);
    for kept in ["back", "ahead"] {
        assert!(
            browser
                .bounds(cx, leaked(format!("{key}:{kept}")))
                .is_some(),
            "a live stream keeps its {kept} button"
        );
    }
    let nodes = super::a11y_scenes::tree(cx, browser.handle.into());
    assert!(
        nodes.iter().any(|node| node.label == "Pause"),
        "a live stream's artwork still pauses it"
    );
    assert!(
        browser
            .bounds(cx, leaked(format!("{key}:call-mute")))
            .is_none()
    );
}

#[gpui::test]
fn a_pinned_calls_hover_player_shows_mute_not_pause_or_skips(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let meet = browser.new_tab(cx, "https://meet.google.com/abc-defg-hij");
    browser.new_tab(cx, "https://example.org/");
    browser.act(
        cx,
        Action::SetPin {
            tab: meet.clone(),
            pin: Some(TabPin::TILE),
        },
    );
    on_a_call(&browser, &meet);
    browser.host.set_now_playing(
        &meet,
        Some(meet_call()),
        crate::media::mini_player::now_ms(),
    );
    browser.settle_rows(cx);
    let tile = browser
        .bounds(cx, leaked(format!("tile:{}", meet.as_str())))
        .expect("the tile");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(tile.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        tile.center() + gpui::point(gpui::px(2.), gpui::px(0.)),
        None,
        gpui::Modifiers::none(),
    );
    let mut waited = 0;
    while visual.debug_bounds("mini-player").is_none() {
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(
            waited < 3000,
            "the hover player shows once the pointer rests"
        );
    }
    let key = format!("mini:{}:{}", browser.window, meet);
    assert!(
        visual
            .debug_bounds(leaked(format!("{key}:call-mute")))
            .is_some(),
        "the call's hover player offers the tab's mute"
    );
    for gone in ["back", "play", "ahead"] {
        assert!(
            visual
                .debug_bounds(leaked(format!("{key}:{gone}")))
                .is_none(),
            "a call's hover player has no {gone} button"
        );
    }
}

fn card_glass(browser: &Browser, cx: &mut TestAppContext) -> Vec<u64> {
    let card = crate::media::compact::metrics(
        ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH - 2.0 * ardia_theme::layout::sidebar::INSET,
    )
    .height();
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let radius = ardia_theme::tokens::radius::panel() * scale;
        window
            .rendered_scene()
            .liquid_glass_regions
            .iter()
            .filter(|region| {
                (region.corner_radius.0 - radius).abs() < 0.5
                    && (region.alpha - crate::primitives::glass::CONTROL_GLASS_STRENGTH).abs()
                        < 1e-3
                    && (region.bounds.size.height.0 / scale - card).abs() < 0.5
            })
            .map(|region| region.id)
            .collect()
    })
    .expect("open")
}

fn swipe_step(
    at: gpui::Point<gpui::Pixels>,
    dx: f32,
    phase: gpui::ScrollPhase,
) -> gpui::ScrollEvent {
    gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(dx), gpui::px(0.))),
        gesture_phase: phase,
        ..gpui::ScrollEvent::default()
    }
}

#[gpui::test]
fn the_shared_cards_glass_stays_one_native_view_through_a_space_swipe(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    gpui::VisualTestContext::from_window(browser.handle.into(), cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("interfaceStyle", "glass")
                .set("playingNowAcrossProfiles", true),
            from_sync: false,
        },
    );
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        },
    );
    crate::sidebar::motion_clock::step_by_hand();
    browser.redraw(cx);
    browser.settle_rows(cx);
    let window = browser.window.as_str().to_owned();
    let position = || {
        crate::sidebar::pager::with_pager(&window, |pager| {
            pager.position(crate::sidebar::motion_clock::now())
        })
    };
    let resting = card_glass(&browser, cx);
    assert_eq!(resting.len(), 1, "one card glass at rest: {resting:?}");
    let id = resting[0];
    assert!(position().abs() < 1e-3);

    let sidebar = browser.bounds(cx, "sidebar").expect("the sidebar");
    let at = sidebar.center();
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
    visual.simulate_event(swipe_step(at, 0.0, gpui::ScrollPhase::Began));
    let mut seen = Vec::new();
    for _ in 0..400 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(8));
        let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_event(swipe_step(at, -4.0, gpui::ScrollPhase::Changed));
        visual.run_until_parked();
        let now = position();
        let glass = card_glass(&browser, cx);
        assert_eq!(
            glass,
            vec![id],
            "the card keeps one native glass view at position {now}"
        );
        seen.push(now);
        if now >= 1.0 {
            break;
        }
    }
    assert!(
        seen.iter().any(|p| (0.45..0.5).contains(p))
            && seen.iter().any(|p| (0.5..0.55).contains(p)),
        "the swipe is filmed on both sides of the handover: {seen:?}"
    );
    assert!(seen.last().is_some_and(|p| *p >= 0.95), "{seen:?}");

    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(swipe_step(at, 0.0, gpui::ScrollPhase::Ended));
    visual.run_until_parked();
    for _ in 0..90 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(16));
        let glass = card_glass(&browser, cx);
        assert_eq!(
            glass,
            vec![id],
            "the card keeps its glass as the page settles"
        );
    }
    crate::sidebar::motion_clock::run_freely();
    assert_ne!(
        browser
            .state()
            .window(browser.window.as_str())
            .expect("window")
            .profile_id,
        browser.state().profile_order[0],
        "the swipe lands on the next space"
    );
}

fn card_and_room(
    browser: &Browser,
    cx: &mut TestAppContext,
) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
    let card = browser
        .bounds(cx, "sidebar-player")
        .expect("the shared card");
    let room = browser
        .bounds(cx, "sidebar-player-room")
        .expect("the page's room for the card");
    (card, room)
}

fn assert_card_on_room(
    card: gpui::Bounds<gpui::Pixels>,
    room: gpui::Bounds<gpui::Pixels>,
    when: &str,
) {
    let near = |a: gpui::Pixels, b: gpui::Pixels| (f32::from(a) - f32::from(b)).abs() < 0.5;
    assert!(
        near(card.top(), room.top()) && near(card.bottom(), room.bottom()),
        "{when}: the card {card:?} sits on its room {room:?}"
    );
}

#[gpui::test]
fn moving_new_tab_to_the_top_moves_the_docked_shared_card_on_that_same_frame(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("playingNowAcrossProfiles", true)
                .set("newTabButtonPosition", "bottom"),
            from_sync: false,
        },
    );
    let first = browser.active();
    let music = browser.new_tab(cx, "https://music.example.com/play");
    for n in 0..30 {
        browser.new_tab(cx, &format!("https://example.com/{n}"));
    }
    browser.act(cx, Action::ActivateTab { tab: music.clone() });
    browser
        .host
        .set_now_playing(&music, Some(playing()), crate::media::mini_player::now_ms());
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser.redraw(cx);
    let (card, room) = card_and_room(&browser, cx);
    let new_tab = browser.bounds(cx, "new-tab-row").expect("the new tab row");
    assert!(
        new_tab.top() >= card.bottom(),
        "the new tab row is docked under the card: {new_tab:?} under {card:?}"
    );
    assert_card_on_room(card, room, "docked at the bottom");

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabButtonPosition", "top"),
            from_sync: false,
        },
    );
    let (moved, room) = card_and_room(&browser, cx);
    assert!(
        moved.top() > card.top(),
        "the card drops into the room the new tab row left: {moved:?} from {card:?}"
    );
    assert_card_on_room(
        moved,
        room,
        "the first frame after New Tab moves to the top",
    );
}

#[test]
fn a_share_cards_double_click_never_spans_two_pickers() {
    let mut chain = crate::click_chain::Chain::default();
    let window = gpui::WindowId::from(1);
    let first = crate::media::share::share_card_chain("request-1", "tab:shared");
    let second = crate::media::share::share_card_chain("request-2", "tab:shared");
    assert_eq!(chain.count(1, window, &first, 1), 1);
    assert_eq!(chain.count(2, window, &second, 2), 1);
}

#[gpui::test]
fn the_share_bar_offers_share_this_tab_instead_only_for_a_switchable_share(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    let shared = browser.new_tab(cx, "https://docs.example/");
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    for switchable in [true, false] {
        browser.host.set_share_bar(
            &tab,
            &capturer,
            crate::media::share::TabShare {
                id: 1,
                switchable,
                captured: shared.clone(),
                origin: "https://meet.example".into(),
                dismissed: Default::default(),
            },
        );
        for _ in 0..3 {
            browser.redraw(cx);
        }
        assert!(browser.bounds(cx, "share-bar").is_some());
        assert_eq!(browser.bounds(cx, "share-instead").is_some(), switchable);
    }
}
