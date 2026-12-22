use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use gpui::{TestAppContext, point, px, size};

use super::support::send_and_park as send;
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::sidebar::motion_clock;
use crate::site::model::ZOOM_BUBBLE_TIMEOUT_MS;
use crate::site::model::{
    AutofillAsk, BlockedPopupItem, DeviceAsk, DeviceOptionView, EngineOfferAsk, ExternalAppAsk,
    HiddenElement, HiddenList, PageSelection, PasswordAsk, PermissionAsk, PopupsAnswer,
    SelectionRect, SettingValue, SiteBlocker, SiteSettings,
};
use crate::site::{SiteAnswer, SiteMsg, SitePage, SitePanel};
use crate::tests::support::{Browser, SteppedClock};

fn web_browser(cx: &mut TestAppContext) -> (Browser, ardia_state::TabId) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://news.example/story");
    (browser, tab)
}

fn answers(browser: &Browser) -> Vec<SiteAnswer> {
    browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::SiteAnswer(_, answer) => Some(answer),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn permission_prompt_reads_and_answers_like_the_old_one(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_page(
        tab,
        Some(SitePage {
            permission: Some(PermissionAsk {
                id: "req-7".into(),
                origin: "https://meet.example".into(),
                permissions: vec!["camera".into(), "microphone".into()],
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "site-permission-prompt").is_some());
    browser.click(cx, "prompt-allow");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::Permission { request, result: ardia_engine::PermissionResult::Accept, remember: true }
            if request == "req-7"
    )));
}

#[gpui::test]
fn password_update_offers_username_choices(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_page(
        tab,
        Some(SitePage {
            password: Some(PasswordAsk {
                origin: "https://login.example".into(),
                username: "ada".into(),
                usernames: vec!["ada".into(), "grace".into()],
                update: true,
                ..PasswordAsk::default()
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "password-never").is_none());
    browser.click(cx, "password-choice:1");
    browser.click(cx, "password-save");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::Password {
            action: ardia_engine::PasswordPromptAction::Update,
            username: Some(name),
            ..
        } if name == "grace"
    )));
}

#[gpui::test]
fn autofill_external_app_and_engine_offer_answer(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_page(
        tab.clone(),
        Some(SitePage {
            autofill: Some(AutofillAsk {
                id: 9,
                kind: "saveCard".into(),
                title: "Save card?".into(),
                accept: "Save".into(),
                decline: "No Thanks".into(),
                lines: vec!["Visa •••• 4242".into()],
                ..AutofillAsk::default()
            }),
            external_app: Some(ExternalAppAsk {
                id: "x1".into(),
                title: "Open Zoom?".into(),
                remember: Some("Always allow zoom.us to open Zoom".into()),
                ..ExternalAppAsk::default()
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    browser.click(cx, "autofill-fill");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::Autofill {
            prompt: 9,
            action: ardia_engine::AutofillPromptAction::Accept,
            ..
        }
    )));
    browser.click(cx, "external-app-remember");
    browser.click(cx, "external-app-open");
    browser.host.set_site_page(
        tab,
        Some(SitePage {
            engine_offer: Some(EngineOfferAsk {
                site: "https://tv.example".into(),
                host: "tv.example".into(),
                can_remember: true,
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    browser.click(cx, "engine-offer-remember");
    browser.click(cx, "engine-offer-stay");
    let answers = answers(&browser);
    assert!(answers.contains(&SiteAnswer::ExternalApp {
        id: "x1".into(),
        open: true,
        remember: true,
    }));
    assert!(answers.contains(&SiteAnswer::EngineOffer {
        accept: false,
        remember: true
    }));
}

#[gpui::test]
fn external_app_remember_label_wraps_inside_the_prompt(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_page(
        tab,
        Some(SitePage {
            external_app: Some(ExternalAppAsk {
                id: "music-label".into(),
                title: "Open Music?".into(),
                remember: Some(
                    "Always allow http://127.0.0.1:43885 to open links of this type in Music"
                        .into(),
                ),
                ..ExternalAppAsk::default()
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    let prompt = browser.drawn(cx, "site-external-app-prompt");
    let label = browser.drawn(cx, "external-app-remember-label");
    let open = browser.drawn(cx, "external-app-open");
    assert!(
        label.right() <= prompt.right() - gpui::px(16.),
        "the complete label must stay within the prompt inset: {label:?}, {prompt:?}"
    );
    assert!(label.size.height > gpui::px(20.), "the long label wraps");
    assert!(label.bottom() < open.top(), "buttons stay below the label");
    browser.click(cx, "external-app-remember");
    browser.click(cx, "external-app-open");
    assert!(answers(&browser).iter().any(|answer| matches!(
        answer,
        SiteAnswer::ExternalApp {
            open: true,
            remember: true,
            ..
        }
    )));
}

#[gpui::test]
fn device_chooser_selects_then_connects(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_page(
        tab,
        Some(SitePage {
            device: Some(DeviceAsk {
                id: 4,
                title: "news.example wants to pair".into(),
                options: vec![
                    DeviceOptionView {
                        name: "Keyboard".into(),
                        ..DeviceOptionView::default()
                    },
                    DeviceOptionView {
                        name: "Mouse".into(),
                        paired: true,
                        ..DeviceOptionView::default()
                    },
                ],
                can_refresh: true,
                ..DeviceAsk::default()
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    browser.click(cx, "device-connect");
    assert!(answers(&browser).is_empty());
    browser.click(cx, "device:1");
    browser.click(cx, "device-connect");
    browser.click(cx, "device-rescan");
    let answers = answers(&browser);
    assert!(answers.contains(&SiteAnswer::ChooseDevice {
        chooser: 4,
        index: 1
    }));
    assert!(answers.contains(&SiteAnswer::RescanDevices(4)));
}

#[gpui::test]
fn site_controls_show_live_settings_and_expand(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_panel(
        tab.clone(),
        SitePanel {
            settings: Some(SiteSettings::from_json(&serde_json::json!({
                "camera": {"value": "allow", "isDefault": false},
                "location": {"value": "ask", "isDefault": true}
            }))),
            blocker: Some(SiteBlocker {
                enabled: true,
                allowed: false,
            }),
            ..SitePanel::default()
        },
    );
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    assert!(browser.bounds(cx, "site-controls").is_some());
    assert!(browser.bounds(cx, "site-permission:camera").is_some());
    assert!(browser.bounds(cx, "site-permission:location").is_none());
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::RefreshSitePanel(known) if *known == tab))
    );
    browser.click(cx, "site-blocker");
    assert!(answers(&browser).contains(&SiteAnswer::SetBlocking(false)));
    let more = browser.pick_from_menu(cx, "site-more", None);
    assert!(more.iter().any(|item| item.id == "site-other:location"));
    assert!(more.iter().any(|item| item.id == "site-settings"));
    let connection = browser.pick_from_menu(cx, "site-connection", None);
    assert!(!connection.is_empty());
    assert!(connection.iter().all(|item| !item.enabled));
    assert!(!connection.iter().any(|item| item.id == "site-settings"));
}

#[gpui::test]
fn site_controls_scroll_to_connection_after_a_resize(cx: &mut TestAppContext) {
    use gpui::Bounds;

    let (browser, tab) = web_browser(cx);
    super::support::apply_settings_and_redraw(
        &browser,
        cx,
        SettingsPatch::new()
            .set("tabLayout", "sidebar")
            .set("addressBar", "toolbar")
            .set("addressBarButtons", "always")
            .set("interfaceScale", 1.5),
    );
    let resize = |cx: &mut TestAppContext, size| {
        cx.simulate_window_resize(browser.handle.into(), size);
        browser.redraw(cx);
    };
    let roomy = size(px(1440.), px(1500.));
    resize(cx, roomy);
    browser.click(cx, "url-site-controls");
    cx.executor().advance_clock(super::support::CLICK_REACH);
    browser.redraw(cx);
    let roomy_panel = browser.bounds(cx, "site-controls").unwrap();
    let first = browser.bounds(cx, "site-copy").unwrap();
    let window = Bounds::new(
        Default::default(),
        size(
            px(ardia_theme::layout::MIN_WINDOW_WIDTH),
            px(crate::window::MIN_HEIGHT),
        ),
    );
    resize(cx, window.size);
    let panel = browser.bounds(cx, "site-controls").unwrap();
    assert_eq!(panel.intersect(&window), panel);
    assert_eq!(
        panel.size.width,
        px(crate::site::parts::SITE_PANEL_WIDTH * 1.5)
    );
    assert!(browser.bounds(cx, "site-connection").unwrap().top() > panel.bottom());
    scroll_to_site_footer(&browser, cx);
    let connection = browser.pick_from_menu(cx, "site-connection", None);
    assert!(!connection.is_empty());
    assert_eq!(browser.active(), tab);
    resize(cx, roomy);
    assert_eq!(browser.bounds(cx, "site-controls"), Some(roomy_panel));
    assert_eq!(browser.bounds(cx, "site-copy"), Some(first));
}

fn scroll_to_site_footer(browser: &Browser, cx: &mut TestAppContext) {
    let panel = browser.bounds(cx, "site-controls").unwrap();
    let mut visual = super::motion_check::visual(browser, cx);
    for _ in 0..5 {
        visual.simulate_event(gpui::ScrollEvent {
            position: panel.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-300.))),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    browser.redraw(cx);
    assert_eq!(browser.bounds(cx, "site-controls"), Some(panel));
    for button in ["site-connection", "site-more"] {
        let target = browser.bounds(cx, button).unwrap();
        assert_eq!(target.intersect(&panel), target);
    }
}

fn short_toolbar_window(cx: &mut TestAppContext) -> (Browser, ardia_state::TabId) {
    use crate::UiHost;

    let browser = Browser::open(cx);
    let other = browser.active();
    browser.new_tab(cx, "https://news.example/story");
    crate::pages::bookmarks::edits::add_url_to_bar(
        browser.host.store(),
        &super::support::active_profile(&browser),
        "News",
        "https://news.example/",
    )
    .unwrap();
    super::support::apply_settings_and_redraw(
        &browser,
        cx,
        SettingsPatch::new()
            .set("tabLayout", "top")
            .set("addressBar", "toolbar")
            .set("addressBarButtons", "always")
            .set("bookmarksBar", "always")
            .set("compactToolbar", false)
            .set("interfaceScale", 1.5),
    );
    cx.simulate_window_resize(browser.handle.into(), size(px(1280.), px(400.)));
    browser.redraw(cx);
    (browser, other)
}

#[gpui::test]
fn site_controls_make_room_for_whole_rows_below_a_top_dock(cx: &mut TestAppContext) {
    use crate::chrome_slots::{DockPanel, register_dock_panel_checked};
    use gpui::AppContext as _;

    let (browser, _) = short_toolbar_window(cx);
    let dock = cx.update(|cx| {
        let panel = DockPanel {
            id: "news.top".into(),
            title: "News".into(),
            owner: "plugin:news".into(),
            view: cx.new(|_| gpui::Empty).into(),
        };
        register_dock_panel_checked(ardia_state::docks::DockEdge::Top, panel, cx).unwrap()
    });
    browser.click(cx, "url-site-controls");
    cx.executor().advance_clock(super::support::CLICK_REACH);
    browser.redraw(cx);
    let panel = browser.bounds(cx, "site-controls").unwrap();
    let first = browser.bounds(cx, "site-copy").unwrap();
    assert_eq!(first.intersect(&panel), first);
    let page = browser.view(cx, |view| view.chrome_layout().unwrap().page());
    assert!(panel.top() < crate::scale::px(page.y));
    assert!(panel.bottom() <= px(400.));
    scroll_to_site_footer(&browser, cx);
    let more = browser.pick_from_menu(cx, "site-more", None);
    assert!(more.iter().any(|item| item.id == "site-settings"));
    browser.keys(cx, "escape");
    assert_eq!(super::support::popover(&browser), None);
    cx.update(|cx| dock.dispose(cx));
}

#[gpui::test]
fn site_controls_reopen_at_the_top_during_dismissal(cx: &mut TestAppContext) {
    use super::support::{SteppedClock, click_selector, popover, tab_selector};

    let _clock = SteppedClock::start();
    let (browser, other) = short_toolbar_window(cx);
    let advance = |cx: &mut TestAppContext, ms| {
        browser.redraw(cx);
        let duration = std::time::Duration::from_millis(ms);
        crate::sidebar::motion_clock::advance(duration);
        cx.executor().advance_clock(duration);
        browser.redraw(cx);
    };
    advance(cx, 400);
    browser.click(cx, "url-site-controls");
    advance(cx, 400);
    let panel = browser.bounds(cx, "site-controls").unwrap();
    let first = browser.bounds(cx, "site-copy").unwrap();
    for switch in [true, false] {
        scroll_to_site_footer(&browser, cx);
        assert!(browser.bounds(cx, "site-copy").unwrap().top() < panel.top());
        browser.click_at(cx, point(panel.left() * 0.5, panel.center().y));
        advance(cx, 25);
        assert_eq!(popover(&browser), None);
        if switch {
            click_selector(cx, browser.handle.into(), tab_selector("strip-tab", &other));
            advance(cx, 50);
        }
        assert_eq!(browser.active(), other);
        assert!(browser.bounds(cx, "site-controls").is_some());
        click_selector(cx, browser.handle.into(), "url-site-controls");
        advance(cx, 400);
        assert_eq!(popover(&browser), Some(Popover::SiteControls));
        assert_eq!(browser.bounds(cx, "site-copy"), Some(first));
    }
}

#[gpui::test]
fn permission_menu_sets_the_chosen_value(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_panel(
        tab.clone(),
        SitePanel {
            settings: Some(SiteSettings::from_json(&serde_json::json!({
                "camera": {"value": "allow", "isDefault": false}
            }))),
            ..SitePanel::default()
        },
    );
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.click(cx, "site-permission:camera");
    let entries = browser.view(cx, |view| view.ui.menu.clone());
    assert!(matches!(
        entries,
        Some((crate::msg::MenuTarget::Site(_), _))
    ));
    send(
        &browser,
        cx,
        Msg::Site(SiteMsg::Answer(
            tab,
            SiteAnswer::SetPermission {
                kind: "camera".into(),
                value: SettingValue::Block,
            },
        )),
    );
    assert!(answers(&browser).contains(&SiteAnswer::SetPermission {
        kind: "camera".into(),
        value: SettingValue::Block
    }));
}

#[gpui::test]
fn blocked_popups_and_hidden_elements_panels(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_page(
        tab.clone(),
        Some(SitePage {
            popups: vec![BlockedPopupItem {
                id: "pop-1".into(),
                url: "https://ads.example/x".into(),
                origin: "https://news.example".into(),
            }],
            ..SitePage::default()
        }),
    );
    browser.host.set_site_panel(
        tab,
        SitePanel {
            hidden: Some(HiddenList {
                host: "news.example".into(),
                elements: vec![
                    HiddenElement {
                        filter: "news.example##.ad".into(),
                        host: "news.example".into(),
                        selector: ".ad".into(),
                        session: false,
                    },
                    HiddenElement {
                        filter: "news.example##.promo".into(),
                        host: "news.example".into(),
                        selector: ".promo".into(),
                        session: true,
                    },
                ],
            }),
            ..SitePanel::default()
        },
    );
    send(&browser, cx, Msg::TogglePopover(Popover::BlockedPopups));
    browser.click(cx, "popups-allow");
    assert!(answers(&browser).contains(&SiteAnswer::Popups(PopupsAnswer::AlwaysAllow)));
    send(
        &browser,
        cx,
        Msg::TogglePopover(Popover::Custom("hiddenElements".into())),
    );
    assert!(browser.bounds(cx, "site-hidden-elements").is_some());
    browser.click(cx, "hidden-show-all");
    assert!(answers(&browser).contains(&SiteAnswer::RestoreHidden(vec![
        "news.example##.ad".into(),
        "news.example##.promo".into()
    ])));
}

fn open_popover(browser: &Browser) -> Option<Popover> {
    browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| w.chrome.popover.clone())
}

#[gpui::test]
fn zoom_bubble_opens_on_keyboard_zoom_and_closes_itself(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _tab) = web_browser(cx);
    send(&browser, cx, Msg::command("zoomIn"));
    assert_eq!(open_popover(&browser), Some(Popover::Zoom));
    assert!(browser.bounds(cx, "site-zoom-panel").is_some());
    let past_close = std::time::Duration::from_millis(ZOOM_BUBBLE_TIMEOUT_MS + 100);
    motion_clock::advance(past_close);
    cx.executor().advance_clock(past_close);
    cx.run_until_parked();
    assert_eq!(open_popover(&browser), None);
}

#[gpui::test]
fn zoom_bubble_closes_on_the_motion_clock_not_the_executor(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _tab) = web_browser(cx);
    send(&browser, cx, Msg::command("zoomIn"));
    assert_eq!(open_popover(&browser), Some(Popover::Zoom));
    let close = std::time::Duration::from_millis(ZOOM_BUBBLE_TIMEOUT_MS);
    cx.executor().advance_clock(close * 2);
    cx.run_until_parked();
    assert_eq!(
        open_popover(&browser),
        Some(Popover::Zoom),
        "the executor passing the close delay alone keeps the bubble while the motion clock holds"
    );
    motion_clock::advance(close - std::time::Duration::from_millis(1));
    cx.executor().advance_clock(close);
    cx.run_until_parked();
    assert_eq!(
        open_popover(&browser),
        Some(Popover::Zoom),
        "the bubble stays until the motion clock reaches the close delay"
    );
    motion_clock::advance(std::time::Duration::from_millis(1));
    cx.executor().advance_clock(close);
    cx.run_until_parked();
    assert_eq!(
        open_popover(&browser),
        None,
        "the bubble closes once the motion clock reaches the close delay"
    );
}

#[gpui::test]
fn clicking_the_zoom_indicator_under_the_bubble_keeps_the_popover_open(cx: &mut TestAppContext) {
    let (browser, _tab) = web_browser(cx);
    send(&browser, cx, Msg::command("zoomIn"));
    let open = |browser: &Browser| {
        browser
            .state()
            .window(browser.window.as_str())
            .and_then(|w| w.chrome.popover.clone())
    };
    assert_eq!(open(&browser), Some(Popover::Zoom));
    assert!(browser.view(cx, |view| view.site.zoom_bubble()));
    send(&browser, cx, Msg::TogglePopover(Popover::Zoom));
    assert_eq!(
        open(&browser),
        Some(Popover::Zoom),
        "the click closed the bubble"
    );
    assert!(!browser.view(cx, |view| view.site.zoom_bubble()));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1600));
    cx.run_until_parked();
    assert_eq!(
        open(&browser),
        Some(Popover::Zoom),
        "the promoted popover timed out"
    );
    send(&browser, cx, Msg::TogglePopover(Popover::Zoom));
    assert_eq!(open(&browser), None);
}

#[gpui::test]
fn clicking_the_zoom_badge_keeps_the_open_bubble_in_place(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _tab) = web_browser(cx);
    crate::tests::support::apply_settings_and_redraw(
        &browser,
        cx,
        SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("addressBarButtons", "always"),
    );
    send(&browser, cx, Msg::command("zoomIn"));
    motion_clock::advance(crate::primitives::tokens::duration::LONG);
    browser.redraw(cx);
    let bubble = browser.drawn(cx, "site-zoom-panel");
    browser.click(cx, "url-zoom");
    browser.redraw(cx);
    assert_eq!(open_popover(&browser), Some(Popover::Zoom));
    assert!(!browser.view(cx, |view| view.site.zoom_bubble()));
    assert_eq!(browser.drawn(cx, "site-zoom-panel"), bubble);
}

#[gpui::test]
fn command_scroll_zoom_shows_the_zoom_bubble(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tab) = web_browser(cx);
    assert_eq!(open_popover(&browser), None);
    browser.host.zoom_by_user(browser.window.clone(), tab);
    cx.run_until_parked();
    assert_eq!(open_popover(&browser), Some(Popover::Zoom));
    assert!(browser.view(cx, |view| view.site.zoom_bubble()));
    let past_close = std::time::Duration::from_millis(ZOOM_BUBBLE_TIMEOUT_MS + 100);
    motion_clock::advance(past_close);
    cx.executor().advance_clock(past_close);
    cx.run_until_parked();
    assert_eq!(open_popover(&browser), None);
}

#[gpui::test]
fn selection_search_bar_appears_after_its_delay(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_page_selection(
        tab,
        Some(PageSelection {
            text: "rust gpui".into(),
            rect: SelectionRect {
                x: 200.0,
                y: 200.0,
                width: 80.0,
                height: 16.0,
            },
        }),
    );
    send(&browser, cx, Msg::Site(SiteMsg::SelectionChanged));
    assert!(browser.bounds(cx, "selection-bar").is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(browser.bounds(cx, "selection-bar").is_some());
    let before = browser.tab_count();
    browser.click(cx, "selection-search");
    assert_eq!(browser.tab_count(), before + 1);
    assert!(browser.bounds(cx, "selection-bar").is_none());
}

#[gpui::test]
fn scrolling_over_the_selection_search_bar_dismisses_it(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_page_selection(
        tab,
        Some(PageSelection {
            text: "rust gpui".into(),
            rect: SelectionRect {
                x: 200.0,
                y: 200.0,
                width: 80.0,
                height: 16.0,
            },
        }),
    );
    send(&browser, cx, Msg::Site(SiteMsg::SelectionChanged));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    browser.redraw(cx);
    let bar = browser.drawn(cx, "selection-bar");
    let tabs = browser.tab_count();
    {
        let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        for _ in 0..5 {
            visual.simulate_event(gpui::ScrollEvent {
                position: bar.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(40.))),
                ..Default::default()
            });
            visual.run_until_parked();
        }
    }
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "selection-bar").is_none(),
        "a scroll over the bar hides it"
    );
    assert!(
        answers(&browser).contains(&SiteAnswer::DismissSelection),
        "the app drops the page's selection too, so the bar doesn't return"
    );
    assert_eq!(browser.tab_count(), tabs, "the scroll doesn't search");
}

#[gpui::test]
fn translate_items_answer_from_the_more_menu(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.host.set_site_panel(
        tab,
        SitePanel {
            settings: Some(SiteSettings::default()),
            translate: crate::site::model::TranslateView {
                available: true,
                source: Some("fr".into()),
                translated: false,
                never: false,
                source_name: "French".into(),
                target_name: "English".into(),
            },
            ..SitePanel::default()
        },
    );
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    let more = browser.pick_from_menu(cx, "site-more", Some("translate"));
    assert!(more.iter().any(|item| item.id == "never"));
    assert!(answers(&browser).contains(&SiteAnswer::Translate));
}

#[gpui::test]
fn zoom_bubble_opens_with_the_address_field_in_the_sidebar(cx: &mut TestAppContext) {
    let (browser, _tab) = web_browser(cx);
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    browser.keys(cx, "cmd-=");
    let open = browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| w.chrome.popover.clone());
    assert_eq!(open, Some(Popover::Zoom), "⌘= zooms and opens the bubble");
    browser.redraw(cx);
    let panel = browser.drawn(cx, "site-zoom-panel");
    let page = browser.drawn(cx, "page");
    assert!(
        page.intersects(&panel) && panel.size.width > gpui::px(40.),
        "the bubble sits on the page: {panel:?} over {page:?}"
    );
}

#[gpui::test]
fn a_zoom_reset_at_100_percent_still_reaches_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    let resets = |browser: &Browser| {
        browser
            .host
            .calls()
            .into_iter()
            .filter(|call| {
                *call
                    == HostCall::ZoomStep {
                        tab: tab.clone(),
                        direction: 0,
                    }
            })
            .count()
    };
    assert_eq!(browser.state().tab(tab.as_str()).expect("tab").zoom, 1.0);
    browser.keys(cx, "cmd-0");
    assert_eq!(
        resets(&browser),
        1,
        "⌘0 at 100% still resets the page, which is what clears a trackpad pinch"
    );
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.pick_from_menu(cx, "site-more", Some("site-zoom-reset"));
    assert_eq!(
        resets(&browser),
        2,
        "Site Controls' Reset at 100% resets the page too"
    );
}

#[gpui::test]
fn the_zoom_popover_buttons_and_shortcuts_step_the_page_in_out_and_back(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    let steps = |browser: &Browser| -> Vec<i32> {
        browser
            .host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::ZoomStep { tab: t, direction } if t == tab => Some(direction),
                _ => None,
            })
            .collect()
    };
    let zoom = |browser: &Browser| browser.state().tab(tab.as_str()).expect("tab").zoom;
    send(&browser, cx, Msg::TogglePopover(Popover::Zoom));
    browser.click(cx, "site-zoom-in");
    assert_eq!(zoom(&browser), 1.1, "+ zooms in");
    browser.click(cx, "site-zoom-out");
    browser.click(cx, "site-zoom-out");
    assert_eq!(zoom(&browser), 0.9, "- zooms out");
    browser.click(cx, "site-zoom-panel-reset");
    assert_eq!(zoom(&browser), 1.0, "Reset goes back to the default");
    assert_eq!(steps(&browser), [1, -1, -1, 0]);
    browser.keys(cx, "cmd-=");
    assert_eq!(zoom(&browser), 1.1, "the zoom-in shortcut zooms in");
    browser.keys(cx, "cmd--");
    browser.keys(cx, "cmd--");
    assert_eq!(zoom(&browser), 0.9, "the zoom-out shortcut zooms out");
    browser.keys(cx, "cmd-0");
    assert_eq!(zoom(&browser), 1.0, "the reset shortcut goes back");
    assert_eq!(steps(&browser), [1, -1, -1, 0, 1, -1, -1, 0]);
}

#[gpui::test]
fn command_zero_returns_to_the_default_page_zoom_and_only_other_zooms_show(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = web_browser(cx);
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("defaultPageZoom", 1.25)
                .set("addressBarButtons", "always"),
            from_sync: false,
        },
    );
    let zoom = |browser: &Browser| browser.state().tab(tab.as_str()).expect("tab").zoom;
    assert_eq!(
        zoom(&browser),
        1.25,
        "the open page follows the new default"
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "url-zoom").is_none(),
        "the default zoom is not marked as zoomed"
    );
    browser.keys(cx, "cmd-=");
    assert_eq!(zoom(&browser), 1.5);
    send(&browser, cx, Msg::TogglePopover(Popover::Zoom));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "url-zoom").is_some(), "150% is marked");
    browser.keys(cx, "cmd-0");
    assert_eq!(
        zoom(&browser),
        1.25,
        "⌘0 goes back to the default, not 100%"
    );
    browser.keys(cx, "cmd--");
    assert_eq!(zoom(&browser), 1.1);
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.pick_from_menu(cx, "site-more", Some("site-zoom-reset"));
    assert_eq!(
        zoom(&browser),
        1.25,
        "Site Controls' Reset goes to the default too"
    );
}

#[gpui::test]
fn a_menu_zoom_handed_to_the_window_zooms_once_and_shows_the_bubble(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    let zooms = |browser: &Browser| {
        browser
            .host
            .calls()
            .into_iter()
            .filter(|call| matches!(call, HostCall::ZoomStep { tab: t, .. } if *t == tab))
            .count()
    };
    let before = zooms(&browser);
    browser.act(
        cx,
        ardia_state::Action::SetPopover {
            window: browser.window.clone(),
            popover: Some(Popover::Custom("command:zoomIn".into())),
        },
    );
    browser.redraw(cx);
    assert_eq!(zooms(&browser), before + 1, "the page zooms once");
    let open = browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| w.chrome.popover.clone());
    assert_eq!(
        open,
        Some(Popover::Zoom),
        "and the bubble shows, as for ⌘= in the window"
    );
}

#[gpui::test]
fn the_toolbar_translate_button_toggles_and_opens_its_menu(cx: &mut TestAppContext) {
    let (browser, tab) = web_browser(cx);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "url-translate").is_none(),
        "a page in your language has no translate button"
    );
    let offered = crate::site::model::TranslateView {
        available: true,
        source: Some("fr".into()),
        translated: false,
        never: false,
        source_name: "French".into(),
        target_name: "English".into(),
    };
    browser.host.set_site_panel(
        tab.clone(),
        SitePanel {
            translate: offered.clone(),
            ..SitePanel::default()
        },
    );
    send(&browser, cx, Msg::UrlHover(true));
    browser.redraw(cx);
    browser.click(cx, "url-translate");
    assert!(answers(&browser).contains(&SiteAnswer::ToggleTranslation));
    let bounds = browser.drawn(cx, "url-translate");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        bounds.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    visual.simulate_mouse_up(
        bounds.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let menu = browser.view(cx, |view| view.ui.menu.clone());
    assert!(matches!(
        menu,
        Some((
            crate::msg::MenuTarget::Site(crate::site::menus::SiteMenu::Translate(ref on)),
            _
        )) if *on == tab
    ));
    send(&browser, cx, Msg::Menu(None));
    send(&browser, cx, Msg::UrlHover(false));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "url-translate").is_none(),
        "it waits for the pointer while the page isn't translated"
    );
    browser.host.set_site_panel(
        tab,
        SitePanel {
            translate: crate::site::model::TranslateView {
                translated: true,
                ..offered
            },
            ..SitePanel::default()
        },
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "url-translate").is_some(),
        "a translated page keeps its button so you can show the original"
    );
}

fn auto_pip_panel(browser: &Browser, tab: &ardia_state::TabId, site_off: bool) {
    browser.host.set_site_panel(
        tab.clone(),
        SitePanel {
            video: true,
            settings: Some(SiteSettings::from_json(&serde_json::json!({
                crate::site::model::AUTO_PIP: {
                    "value": if site_off { "block" } else { "allow" },
                    "isDefault": !site_off
                }
            }))),
            ..SitePanel::default()
        },
    );
}

fn open_auto_pip_menu(browser: &Browser, cx: &mut TestAppContext) {
    send(browser, cx, Msg::CloseOverlays);
    send(browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.click(cx, "site-auto-pip");
    browser.redraw(cx);
}

fn auto_pip_row_shown(browser: &Browser, cx: &mut TestAppContext) -> bool {
    send(browser, cx, Msg::CloseOverlays);
    send(browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.bounds(cx, "site-auto-pip").is_some()
}

#[gpui::test]
fn site_controls_turn_automatic_picture_in_picture_off_for_a_site_or_everywhere(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = web_browser(cx);
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    assert!(browser.bounds(cx, "site-auto-pip").is_none());
    browser.host.set_site_panel(
        tab.clone(),
        SitePanel {
            video: true,
            settings: Some(SiteSettings::from_json(&serde_json::json!({
                "javascript": {"value": "allow", "isDefault": true}
            }))),
            ..SitePanel::default()
        },
    );
    assert!(
        !auto_pip_row_shown(&browser, cx),
        "an engine that doesn't report the setting can't save it, so the row stays out"
    );
    auto_pip_panel(&browser, &tab, false);
    assert!(auto_pip_row_shown(&browser, cx));
    open_auto_pip_menu(&browser, cx);
    browser.click(cx, "menu-site-auto-pip:offForSite");
    assert!(answers(&browser).contains(&SiteAnswer::SetPermission {
        kind: crate::site::model::AUTO_PIP.into(),
        value: SettingValue::Block,
    }));
    assert!(browser.state().settings.auto_picture_in_picture);
    auto_pip_panel(&browser, &tab, true);
    assert!(auto_pip_row_shown(&browser, cx));
    open_auto_pip_menu(&browser, cx);
    browser.click(cx, "menu-site-auto-pip:offEverywhere");
    assert!(!browser.state().settings.auto_picture_in_picture);
    assert!(answers(&browser).contains(&SiteAnswer::AutoPipOffEverywhere));
    assert!(auto_pip_row_shown(&browser, cx));
    open_auto_pip_menu(&browser, cx);
    browser.click(cx, "menu-site-auto-pip:on");
    assert!(browser.state().settings.auto_picture_in_picture);
    assert!(answers(&browser).contains(&SiteAnswer::SetPermission {
        kind: crate::site::model::AUTO_PIP.into(),
        value: SettingValue::Default,
    }));
}

#[gpui::test]
fn private_windows_offer_no_per_site_automatic_picture_in_picture(cx: &mut TestAppContext) {
    let browser = Browser::open_kind(cx, ardia_state::windows::WindowKind::Incognito, |_| {});
    let tab = browser.new_tab(cx, "https://video.example/watch");
    auto_pip_panel(&browser, &tab, false);
    assert!(!auto_pip_row_shown(&browser, cx));
}

#[gpui::test]
fn off_for_this_site_leaves_auto_pip_off_everywhere_until_the_site_block_is_saved(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = web_browser(cx);
    auto_pip_panel(&browser, &tab, false);
    send(
        &browser,
        cx,
        Msg::Store(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set(crate::site::model::AUTO_PIP, false),
            from_sync: false,
        }),
    );
    assert!(!browser.state().settings.auto_picture_in_picture);
    open_auto_pip_menu(&browser, cx);
    browser.click(cx, "menu-site-auto-pip:offForSite");
    assert!(answers(&browser).contains(&SiteAnswer::AutoPipOffOnlyHere));
    assert!(!answers(&browser).iter().any(|answer| matches!(
        answer,
        SiteAnswer::SetPermission { kind, .. } if kind == crate::site::model::AUTO_PIP
    )));
    assert!(
        !browser.state().settings.auto_picture_in_picture,
        "the switch turns on only after the engine saves the site block"
    );
    open_auto_pip_menu(&browser, cx);
    browser.click(cx, "menu-site-auto-pip:offEverywhere");
    assert!(
        answers(&browser).contains(&SiteAnswer::AutoPipOffEverywhere),
        "choosing Off Everywhere while it already reads off still cancels the pending turn-on"
    );
    assert!(!browser.state().settings.auto_picture_in_picture);
}

fn adaptive_dark_row_shown(browser: &Browser, cx: &mut TestAppContext) -> bool {
    send(browser, cx, Msg::CloseOverlays);
    send(browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.bounds(cx, "site-adaptive-dark").is_some()
}

fn set_appearance(browser: &Browser, cx: &mut TestAppContext, appearance: &str) {
    send(
        browser,
        cx,
        Msg::Store(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", appearance),
            from_sync: false,
        }),
    );
}

#[gpui::test]
fn site_controls_turn_adaptive_dark_mode_on_and_off_for_a_site_in_dark_mode(
    cx: &mut TestAppContext,
) {
    let (browser, _tab) = web_browser(cx);
    set_appearance(&browser, cx, "light");
    assert!(
        !adaptive_dark_row_shown(&browser, cx),
        "nothing adapts while Ardia is light, so the row stays out"
    );
    set_appearance(&browser, cx, "dark");
    assert!(adaptive_dark_row_shown(&browser, cx));
    browser.click(cx, "site-adaptive-dark");
    assert_eq!(
        browser
            .state()
            .settings
            .adaptive_dark_mode_sites
            .get("news.example"),
        Some(&true)
    );
    assert!(!browser.state().settings.adaptive_dark_mode);
    assert!(adaptive_dark_row_shown(&browser, cx));
    browser.click(cx, "site-adaptive-dark");
    assert!(
        browser.state().settings.adaptive_dark_mode_sites.is_empty(),
        "back to the default forgets the site"
    );
    send(&browser, cx, Msg::command("toggleAdaptiveDarkModeForSite"));
    assert_eq!(
        browser
            .state()
            .settings
            .adaptive_dark_mode_sites
            .get("news.example"),
        Some(&true)
    );
    send(&browser, cx, Msg::command("toggleAdaptiveDarkMode"));
    assert!(browser.state().settings.adaptive_dark_mode);
}

#[gpui::test]
fn private_windows_offer_no_per_site_adaptive_dark_mode(cx: &mut TestAppContext) {
    let browser = Browser::open_kind(cx, ardia_state::windows::WindowKind::Incognito, |_| {});
    browser.new_tab(cx, "https://news.example/story");
    set_appearance(&browser, cx, "dark");
    assert!(!adaptive_dark_row_shown(&browser, cx));
}

#[gpui::test]
fn private_tabs_do_not_change_saved_adaptive_dark_choices(cx: &mut TestAppContext) {
    let browser = Browser::open_kind(cx, ardia_state::windows::WindowKind::Incognito, |_| {});
    let tab = browser.new_tab(cx, "https://private.example/");
    set_appearance(&browser, cx, "dark");
    let before = browser.state();
    assert!(before.tab(tab.as_str()).unwrap().profile_id.is_incognito());
    send(&browser, cx, Msg::command("toggleAdaptiveDarkModeForSite"));
    assert_eq!(
        browser.state().settings.adaptive_dark_mode_sites,
        before.settings.adaptive_dark_mode_sites
    );
}

#[gpui::test]
fn the_adaptive_dark_site_command_targets_the_visible_peek(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let source = browser.new_tab(cx, "https://source.example/");
    set_appearance(&browser, cx, "dark");
    browser.open_peek(cx, "https://peek.example/", Some(source));
    assert!(
        browser
            .state()
            .shown_peek(browser.window.as_str())
            .is_some()
    );
    send(&browser, cx, Msg::command("toggleAdaptiveDarkModeForSite"));
    let state = browser.state();
    assert_eq!(state.settings.adaptive_dark_mode_sites.len(), 1);
    assert_eq!(
        state.settings.adaptive_dark_mode_sites.get("peek.example"),
        Some(&true)
    );
}

#[gpui::test]
fn the_adaptive_dark_site_limit_is_reported_without_changing_settings(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://new.example/");
    set_appearance(&browser, cx, "dark");
    let sites: ardia_state::sync_engine::IndexMap<_, _> = (0
        ..ardia_state::adaptive_dark::MAX_SITES)
        .map(|i| (format!("s{i}.example"), true))
        .collect();
    browser.patch(
        cx,
        SettingsPatch::new().set(ardia_state::adaptive_dark::SITES_KEY, &sites),
    );
    assert!(adaptive_dark_row_shown(&browser, cx));
    browser.click(cx, "site-adaptive-dark");
    let state = browser.state();
    assert_eq!(state.settings.adaptive_dark_mode_sites, sites);
    let toasts = &state.window(browser.window.as_str()).unwrap().chrome.toasts;
    assert!(toasts.iter().any(|toast| {
        toast.kind == ardia_state::windows::ToastKind::Error
            && toast.message == "Adaptive Dark Mode has reached its site limit."
    }));
}

#[gpui::test]
fn internal_pages_offer_no_adaptive_dark_mode(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "ardia://settings");
    set_appearance(&browser, cx, "dark");
    assert!(!adaptive_dark_row_shown(&browser, cx));
}
