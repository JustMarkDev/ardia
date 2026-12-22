use std::sync::Arc;

use ardia_state::TabId;
use ardia_state::windows::WindowKind;
use ardia_theme::layout::panel::POPOVER_MARGIN;
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, WindowHandle, px, size};

use super::support::OpenWindow;
use crate::host_data::HostTopics;
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::{HostCall, MockUiHost};
use crate::site::model::{
    AutofillAsk, DeviceAsk, DeviceOptionView, EngineOfferAsk, ExternalAppAsk, PasswordAsk,
    PermissionAsk, VerificationAsk,
};
use crate::site::{PAGE_MARGIN, SiteAnswer, SitePage};
use crate::tests::support::{Browser, CLICK_REACH};
use crate::{OpenWindowTarget, UiHost, open_little_ardia_window};

const PAGE_PROMPTS: [&str; 7] = [
    "site-permission-prompt",
    "site-password-prompt",
    "site-autofill-prompt",
    "site-verification-prompt",
    "site-external-app-prompt",
    "site-engine-offer-prompt",
    "site-device-chooser",
];

const PROMPT_BUTTONS: [&str; 14] = [
    "prompt-block",
    "prompt-allow",
    "password-never",
    "password-save",
    "autofill-skip",
    "autofill-fill",
    "verification-not-now",
    "verification-set-up",
    "external-app-cancel",
    "external-app-open",
    "engine-offer-stay",
    "engine-offer-open",
    "device-cancel",
    "device-connect",
];

fn every_page_prompt() -> SitePage {
    SitePage {
        permission: Some(PermissionAsk {
            id: "req-camera".into(),
            origin: "https://meet.example".into(),
            permissions: vec!["camera".into()],
        }),
        password: Some(PasswordAsk {
            origin: "https://login.example".into(),
            username: "ada".into(),
            ..PasswordAsk::default()
        }),
        autofill: Some(AutofillAsk {
            id: 4,
            kind: "saveAddress".into(),
            title: "Save address?".into(),
            accept: "Save".into(),
            decline: "No Thanks".into(),
            ..AutofillAsk::default()
        }),
        external_app: Some(ExternalAppAsk {
            id: "x-every".into(),
            title: "Open Music?".into(),
            ..ExternalAppAsk::default()
        }),
        verification: Some(VerificationAsk {
            token: "verify-1".into(),
            app: "Authenticator".into(),
            host: "bank.example".into(),
        }),
        device: Some(DeviceAsk {
            id: 3,
            title: "news.example wants to connect".into(),
            ok_label: "Connect".into(),
            cancel_label: "Cancel".into(),
            options: vec![DeviceOptionView {
                name: "Keyboard".into(),
                ..DeviceOptionView::default()
            }],
            ..DeviceAsk::default()
        }),
        engine_offer: Some(EngineOfferAsk {
            site: "https://tv.example".into(),
            host: "tv.example".into(),
            can_remember: true,
        }),
        popups: Vec::new(),
    }
}

fn external_app(id: &str) -> SitePage {
    SitePage {
        external_app: Some(ExternalAppAsk {
            id: id.into(),
            title: "Open Music?".into(),
            message: Some("news.example wants to open this application.".into()),
            remember: Some("Always allow news.example to open links of this type".into()),
            ..ExternalAppAsk::default()
        }),
        ..SitePage::default()
    }
}

fn devices(count: usize) -> SitePage {
    SitePage {
        device: Some(DeviceAsk {
            id: 7,
            title: "news.example wants to pair".into(),
            ok_label: "Connect".into(),
            cancel_label: "Cancel".into(),
            options: (0..count)
                .map(|n| DeviceOptionView {
                    name: format!("Keyboard {n}"),
                    ..DeviceOptionView::default()
                })
                .collect(),
            ..DeviceAsk::default()
        }),
        ..SitePage::default()
    }
}

struct Little {
    host: Arc<MockUiHost>,
    handle: WindowHandle<LittleArdiaWindowView>,
    tab: TabId,
}

impl Little {
    fn open(cx: &mut TestAppContext) -> Little {
        cx.update(crate::bind_global_keybindings);
        let host = MockUiHost::fresh();
        let id = host
            .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
            .expect("a little window");
        let tab = host
            .store()
            .snapshot()
            .active_tab(id.as_str())
            .map(|tab| tab.id.clone())
            .expect("a tab");
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                open_little_ardia_window(
                    shared,
                    OpenWindowTarget {
                        window_id: id,
                        ..OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("little ardia opens")
            .downcast::<LittleArdiaWindowView>()
            .expect("a little ardia window");
        handle.with_view(cx, |_, window, _| window.activate_window());
        cx.run_until_parked();
        Little { host, handle, tab }
    }

    fn ask(&self, cx: &mut TestAppContext, page: SitePage) {
        self.host.set_site_page(self.tab.clone(), Some(page));
        self.host.signal().emit(HostTopics::SITE);
        cx.run_until_parked();
    }

    fn settle_motion(&self, cx: &mut TestAppContext) {
        let past = crate::primitives::tokens::duration::slow();
        crate::sidebar::motion_clock::advance(past);
        cx.executor().advance_clock(past);
        self.handle
            .update(cx, |_, window, _| window.refresh())
            .expect("little ardia is open");
        cx.run_until_parked();
    }

    fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.handle.into(), cx)
    }

    fn bounds(&self, cx: &mut TestAppContext, selector: &'static str) -> Option<Bounds<Pixels>> {
        let mut visual = self.visual(cx);
        visual.run_until_parked();
        visual.debug_bounds(selector)
    }

    fn drawn(&self, cx: &mut TestAppContext, selector: &'static str) -> Bounds<Pixels> {
        self.bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} is on screen in Little Ardia"))
    }

    fn click(&self, cx: &mut TestAppContext, selector: &'static str) {
        cx.executor().advance_clock(CLICK_REACH);
        let bounds = self.drawn(cx, selector);
        let mut visual = self.visual(cx);
        visual.simulate_click(bounds.center(), gpui::Modifiers::none());
        visual.run_until_parked();
    }

    fn external_answers(&self) -> Vec<(String, bool, bool)> {
        self.host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::SiteAnswer(tab, SiteAnswer::ExternalApp { id, open, remember })
                    if tab == self.tab =>
                {
                    Some((id, open, remember))
                }
                _ => None,
            })
            .collect()
    }
}

fn shown(mut bounds: impl FnMut(&'static str) -> Option<Bounds<Pixels>>) -> Vec<&'static str> {
    PAGE_PROMPTS
        .into_iter()
        .filter(|&selector| bounds(selector).is_some())
        .collect()
}

#[gpui::test]
fn little_ardia_shows_the_open_in_app_prompt_below_its_bar_and_answers_it(cx: &mut TestAppContext) {
    let little = Little::open(cx);
    assert!(little.bounds(cx, "site-external-app-prompt").is_none());
    little.ask(cx, external_app("x-cancel"));
    let prompt = little.drawn(cx, "site-external-app-prompt");
    let card = little.drawn(cx, "little-ardia-card");
    let gap = |from: Pixels, to: Pixels| f32::from(to - from);
    assert!(
        (gap(card.top(), prompt.top()) - POPOVER_MARGIN).abs() < 0.5,
        "the prompt sits {POPOVER_MARGIN} pt below Little Ardia's bar, not {} pt",
        gap(card.top(), prompt.top())
    );
    assert!(
        (gap(card.left(), prompt.left()) - PAGE_MARGIN).abs() < 0.5,
        "the prompt keeps the page margin from the card's left edge, not {} pt",
        gap(card.left(), prompt.left())
    );
    assert!(
        prompt.right() <= card.right() && prompt.bottom() <= card.bottom(),
        "the prompt stays inside the page card: {prompt:?} in {card:?}"
    );

    little.click(cx, "external-app-cancel");
    assert_eq!(
        little.external_answers(),
        [("x-cancel".to_owned(), false, false)]
    );

    little.ask(cx, external_app("x-open"));
    little.click(cx, "external-app-remember");
    little.click(cx, "external-app-open");
    assert_eq!(
        little.external_answers(),
        [
            ("x-cancel".to_owned(), false, false),
            ("x-open".to_owned(), true, true)
        ]
    );
}

#[gpui::test]
fn escape_leaves_little_ardia_open_while_a_prompt_waits_and_closes_it_after(
    cx: &mut TestAppContext,
) {
    let _clock = crate::tests::support::SteppedClock::start();
    let little = Little::open(cx);
    let closes = |little: &Little| {
        little
            .host
            .calls()
            .into_iter()
            .filter(|call| matches!(call, HostCall::CloseWindow(_)))
            .count()
    };
    little.ask(cx, external_app("x-escape"));
    assert!(little.bounds(cx, "site-external-app-prompt").is_some());
    cx.simulate_keystrokes(little.handle.into(), "escape");
    cx.run_until_parked();
    assert_eq!(
        closes(&little),
        0,
        "Escape never throws away a waiting prompt"
    );
    assert!(little.bounds(cx, "site-external-app-prompt").is_some());
    assert!(little.external_answers().is_empty());

    little.click(cx, "external-app-cancel");
    little.host.set_site_page(little.tab.clone(), None);
    little.host.signal().emit(HostTopics::SITE);
    cx.run_until_parked();
    little.settle_motion(cx);
    assert!(little.bounds(cx, "site-external-app-prompt").is_none());
    cx.simulate_keystrokes(little.handle.into(), "escape");
    cx.run_until_parked();
    assert_eq!(
        closes(&little),
        1,
        "with the prompt answered, Escape closes Little Ardia again"
    );
}

#[gpui::test]
fn little_ardia_draws_every_page_prompt_the_browser_window_draws(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://news.example/story");
    browser.host.set_site_page(tab, Some(every_page_prompt()));
    browser.redraw(cx);
    let in_browser = shown(|selector| {
        let mut visual = browser.visual(cx);
        visual.run_until_parked();
        visual.debug_bounds(selector)
    });
    assert_eq!(
        in_browser, PAGE_PROMPTS,
        "the browser window draws them all"
    );

    let little = Little::open(cx);
    little.ask(cx, every_page_prompt());
    let in_little = shown(|selector| little.bounds(cx, selector));
    assert_eq!(
        in_little, in_browser,
        "Little Ardia draws every tab prompt the browser window draws"
    );
    let card = little.drawn(cx, "little-ardia-card");
    for selector in PAGE_PROMPTS {
        let prompt = little.drawn(cx, selector);
        assert!(
            prompt.top() >= card.top() && prompt.left() >= card.left(),
            "{selector} sits inside the page card below the bar: {prompt:?} in {card:?}"
        );
    }
}

#[gpui::test]
fn a_long_device_list_keeps_its_buttons_inside_a_short_little_ardia(cx: &mut TestAppContext) {
    let little = Little::open(cx);
    let resize = |cx: &mut TestAppContext, width: f32, height: f32| {
        let visual = little.visual(cx);
        visual.simulate_resize(size(px(width), px(height)));
        visual.run_until_parked();
    };
    little.ask(cx, devices(10));
    resize(cx, 900.0, 800.0);
    let tall = little.drawn(cx, "site-device-chooser");
    let [min_width, min_height] = ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE;
    resize(cx, min_width, min_height);
    let card = little.drawn(cx, "little-ardia-card");
    let short = little.drawn(cx, "site-device-chooser");
    for button in ["device-connect", "device-cancel"] {
        let bounds = little.drawn(cx, button);
        assert!(
            bounds.bottom() <= card.bottom(),
            "{button} stays inside the {min_height} pt window: {bounds:?} in {card:?}"
        );
    }
    assert!(short.bottom() <= card.bottom());
    assert_eq!(short.top(), tall.top(), "the chooser keeps its place");
    assert!(
        short.size.height < tall.size.height,
        "only the device list gives up height: {short:?} vs {tall:?}"
    );
}

#[gpui::test]
fn every_page_prompt_and_its_buttons_fit_a_little_ardia_at_the_largest_interface_scale(
    cx: &mut TestAppContext,
) {
    let little = Little::open(cx);
    little.host.dispatch(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set(
            "interfaceScale",
            serde_json::json!(ardia_state::settings::INTERFACE_SCALE_MAX),
        ),
        from_sync: false,
    });
    let [min_width, min_height] = ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE;
    let visual = little.visual(cx);
    visual.simulate_resize(size(px(min_width), px(min_height)));
    visual.run_until_parked();
    little.ask(cx, every_page_prompt());
    let card = little.drawn(cx, "little-ardia-card");
    let inside = |inner: Bounds<Pixels>| {
        inner.left() >= card.left()
            && inner.right() <= card.right()
            && inner.top() >= card.top()
            && inner.bottom() <= card.bottom()
    };
    for selector in PAGE_PROMPTS {
        let prompt = little.drawn(cx, selector);
        assert!(
            inside(prompt),
            "{selector} fits the card at the largest interface scale: {prompt:?} in {card:?}"
        );
    }
    for button in PROMPT_BUTTONS {
        let bounds = little.drawn(cx, button);
        assert!(
            inside(bounds),
            "{button} stays inside the card at the largest interface scale: {bounds:?} in {card:?}"
        );
    }
}

#[gpui::test]
fn window_prompt_actions_fit_a_narrow_window_at_maximum_scale(cx: &mut TestAppContext) {
    cx.update(crate::alert::install_prompt_builder);
    let little = Little::open(cx);
    little.host.dispatch(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new()
            .set("interfaceScale", ardia_state::settings::INTERFACE_SCALE_MAX),
        from_sync: false,
    });
    let [width, height] = ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE;
    let mut visual = little.visual(cx);
    visual.simulate_resize(size(px(width), px(height)));
    visual.run_until_parked();
    let mut reply = visual.update(|window, cx| {
        crate::host::confirmation_prompt(
            false,
            "A download is still in progress. Closing the window cancels it.",
            "Close",
            "Keep Downloading",
        )
        .show(window, cx, "Close and cancel downloads?")
    });
    visual.run_until_parked();
    let cancel = visual.debug_bounds("prompt-action-1").expect("keep");
    let close = visual.debug_bounds("prompt-action-0").expect("close");
    let detail = visual.debug_bounds("prompt-detail").expect("detail");
    assert!(
        cancel.left() > px(0.) && close.right() < px(width),
        "{cancel:?} {close:?}"
    );
    assert!(
        detail.size.height > px(0.)
            && detail.bottom() < cancel.top()
            && close.bottom() < px(height),
        "{detail:?} {cancel:?} {close:?}"
    );
    assert!(cancel.bottom() < close.top(), "{cancel:?} {close:?}");
    visual.simulate_click(gpui::point(px(5.), px(5.)), gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(reply.try_recv(), Ok(Some(1)));

    let _control = visual.update(|window, cx| {
        use gpui::PromptButton;
        window.prompt(
            gpui::PromptLevel::Warning,
            "A program wants to control Ardia",
            Some(&"Application details.\n".repeat(20)),
            &[
                PromptButton::new("Allow Once"),
                PromptButton::new("Allow for 30 Minutes"),
                PromptButton::new("Always Allow"),
                PromptButton::cancel("Don't Allow"),
            ],
            cx,
        )
    });
    visual.run_until_parked();
    let message = visual.debug_bounds("prompt-detail").expect("app details");
    let last = visual
        .debug_bounds("prompt-action-2")
        .expect("Always Allow");
    let line = crate::scale::px(crate::primitives::tokens::line_height::PROSE_BODY);
    assert!(
        message.size.height >= line && last.bottom() < px(height),
        "{message:?} {last:?}"
    );
}

#[gpui::test]
fn little_ardia_runs_pinned_and_unpinned_extensions_on_its_own_tab(cx: &mut TestAppContext) {
    let little = Little::open(cx);
    let extension = |name: &str, pinned| crate::host_data::ExtensionItem {
        id: name.into(),
        name: name.into(),
        enabled: true,
        pinned,
        has_action: true,
        action_enabled: true,
        ..Default::default()
    };
    little
        .host
        .set_extensions(vec![extension("a", true), extension("b", false)]);
    cx.run_until_parked();
    let field = little.bounds(cx, "little-ardia-address").unwrap();
    let icon = little
        .bounds(cx, "toolbar-action:a")
        .expect("pinned action");
    assert!(field.right() <= icon.left());
    assert!(little.bounds(cx, "toolbar-action:b").is_none());
    little.click(cx, "toolbar-action:a");
    little.click(cx, "toolbar-extensions");
    little.click(cx, "menu-extension:b");
    for id in ["a", "b"] {
        assert!(little.host.calls().contains(&HostCall::Extension {
            tab: little.tab.clone(),
            extension: id.into(),
        }));
    }
    let [width, height] = ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE;
    let mut visual = VisualTestContext::from_window(little.handle.into(), cx);
    visual.simulate_resize(size(px(width), px(height)));
    visual.run_until_parked();
    let field = visual.debug_bounds("little-ardia-address").unwrap();
    let menu = visual
        .debug_bounds("toolbar-extensions")
        .expect("overflow menu");
    assert!(field.right() <= menu.left());
}

#[gpui::test]
fn little_ardia_shows_an_extension_requested_popup_and_dismisses_it_first(cx: &mut TestAppContext) {
    let little = Little::open(cx);
    let id = little
        .handle
        .read_with(cx, |view, _| view.window_id.clone())
        .unwrap();
    let popup = |sized| crate::host_data::ExtensionPopupView {
        extension_id: "a".into(),
        anchor: None,
        name: "Alpha".into(),
        view: Some(crate::tests::support::handle_of(0x5000)),
        size: (490., 600.),
        content_scale: None,
        sized,
    };
    little
        .host
        .set_extension_popup(id.clone(), Some(popup(false)));
    cx.run_until_parked();
    assert_eq!(
        little
            .bounds(cx, "extension-popup")
            .expect("layout before resize")
            .size
            .width,
        px(26.)
    );
    little
        .host
        .set_extension_popup(id.clone(), Some(popup(true)));
    cx.run_until_parked();
    let card = little
        .bounds(cx, "extension-popup")
        .expect("popup after resize");
    assert_eq!(card.size.width, px(491.));
    assert!(card.top() >= little.bounds(cx, "little-ardia-bar").unwrap().bottom());
    cx.executor().advance_clock(CLICK_REACH);
    cx.run_until_parked();
    assert!(
        cx.hit_test_native_view(little.handle.into(), card.center())
            .is_some(),
        "the extension view receives clicks"
    );
    let [width, height] = ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE;
    let mut visual = VisualTestContext::from_window(little.handle.into(), cx);
    visual.simulate_resize(size(px(width), px(height)));
    visual.run_until_parked();
    let card = visual.debug_bounds("extension-popup").unwrap();
    assert!(card.right() <= px(width) && card.bottom() <= px(height));
    cx.simulate_keystrokes(little.handle.into(), "escape");
    cx.run_until_parked();
    assert!(
        little
            .host
            .calls()
            .contains(&HostCall::CloseExtensionPopup(id))
    );
    assert!(
        !little
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::CloseWindow(_)))
    );
}
