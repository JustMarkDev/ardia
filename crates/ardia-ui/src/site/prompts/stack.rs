use ardia_state::TabId;
use ardia_state::tabs::Tab;
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, prelude::*};

use super::{
    PromptPlace, autofill_prompt, device_chooser, engine_offer_prompt, external_app_prompt,
    password_prompt, permission_prompt, verification_prompt,
};
use crate::primitives::appear::{OriginX, Rise};
use crate::primitives::presence::{Presences, Showing, present, ticking};
use crate::site::SiteUi;
use crate::site::model::{
    AutofillAsk, DeviceAsk, EngineOfferAsk, ExternalAppAsk, PasswordAsk, PermissionAsk, SitePage,
    VerificationAsk,
};
use crate::window::chrome::Chrome;

pub(super) const PROMPT_RISE: Rise = Rise::popover(OriginX::Left, false);

pub(super) fn shown(
    id: &'static str,
    key: String,
    at: (f32, f32),
    body: AnyElement,
    showing: Showing,
) -> AnyElement {
    super::placed(
        id,
        at,
        present(
            gpui::ElementId::Name(key.into()),
            body,
            PROMPT_RISE,
            showing,
        ),
    )
}

#[derive(Clone, Debug, PartialEq)]
enum Prompt {
    Permission(PermissionAsk),
    Password(PasswordAsk),
    Autofill(AutofillAsk),
    Verification(VerificationAsk),
    ExternalApp(ExternalAppAsk),
    EngineOffer(EngineOfferAsk),
    Device(DeviceAsk),
}

impl Prompt {
    fn kind(&self) -> &'static str {
        match self {
            Prompt::Permission(_) => "permission",
            Prompt::Password(_) => "password",
            Prompt::Autofill(_) => "autofill",
            Prompt::Verification(_) => "verification",
            Prompt::ExternalApp(_) => "external-app",
            Prompt::EngineOffer(_) => "engine-offer",
            Prompt::Device(_) => "device",
        }
    }

    fn asked(page: &SitePage) -> Vec<Prompt> {
        [
            page.permission.clone().map(Prompt::Permission),
            page.password.clone().map(Prompt::Password),
            page.autofill.clone().map(Prompt::Autofill),
            page.verification.clone().map(Prompt::Verification),
            page.external_app.clone().map(Prompt::ExternalApp),
            page.engine_offer.clone().map(Prompt::EngineOffer),
            page.device.clone().map(Prompt::Device),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn render(
        &self,
        c: &Chrome,
        ui: &SiteUi,
        place: &PromptPlace,
        tab: &TabId,
        showing: Showing,
    ) -> AnyElement {
        match self {
            Prompt::Permission(ask) => permission_prompt(c, ui, place, ask, showing),
            Prompt::Password(ask) => password_prompt(c, ui, place, tab, ask, showing),
            Prompt::Autofill(ask) => autofill_prompt(c, ui, place, tab, ask, showing),
            Prompt::Verification(ask) => verification_prompt(c, ui, place, tab, ask, showing),
            Prompt::ExternalApp(ask) => external_app_prompt(c, ui, place, tab, ask, showing),
            Prompt::EngineOffer(offer) => engine_offer_prompt(c, ui, place, tab, offer, showing),
            Prompt::Device(chooser) => device_chooser(c, ui, place, tab, chooser, showing),
        }
    }
}

struct Visit {
    since: ardia_state::Millis,
    prompts: Presences<&'static str, Prompt>,
}

crate::window::forget::window_state! {
    static PROMPTS: std::collections::HashMap<(ardia_state::WindowId, TabId), Visit>;
}

pub fn page_prompts(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    tab: &Tab,
    page: &SitePage,
) -> Option<AnyElement> {
    let new_tab_over_page =
        place.new_tab_shown && page.external_app.is_some() && c.host.new_tab_shown(&tab.id);
    let page = &page.on_screen(place.new_tab_shown, new_tab_over_page);
    let now = crate::sidebar::motion_clock::now();
    let still = crate::sidebar::motion_clock::still();
    let key = (c.window.id.clone(), tab.id.clone());
    let (shown, running) = PROMPTS.with_borrow_mut(|prompts| {
        let visit = prompts.entry(key.clone()).or_insert_with(|| Visit {
            since: tab.last_active_at,
            prompts: Presences::default(),
        });
        let returned =
            std::mem::replace(&mut visit.since, tab.last_active_at) != tab.last_active_at;
        let wanted = Prompt::asked(page)
            .into_iter()
            .map(|prompt| (prompt.kind(), prompt));
        let shown = visit.prompts.update(wanted, now, still || returned);
        let running = visit.prompts.running(now);
        if shown.is_empty() {
            prompts.remove(&key);
        }
        (shown, running)
    });
    if shown.is_empty() {
        return None;
    }
    Some(
        div()
            .id("site-prompts")
            .debug_selector(|| "site-prompts".into())
            .absolute()
            .size_full()
            .children(
                shown.iter().map(|(_, present)| {
                    present.item.render(c, ui, place, &tab.id, present.showing)
                }),
            )
            .child(ticking(running))
            .into_any_element(),
    )
}

#[cfg(test)]
mod exit_tests {
    use std::time::Duration;

    use gpui::{Bounds, ScaledPixels, TestAppContext, point};

    use crate::mock::HostCall;
    use crate::site::model::{PermissionAsk, SitePage};
    use crate::tests::support::{Browser, InWindow, SteppedClock};

    const PROMPT: &str = "site-permission-prompt";
    const STEP: Duration = Duration::from_millis(8);

    fn asking() -> SitePage {
        SitePage {
            permission: Some(PermissionAsk {
                id: "p1".into(),
                origin: "https://images.example".into(),
                permissions: vec!["geolocation".into()],
            }),
            ..SitePage::default()
        }
    }

    fn alpha(browser: &Browser, cx: &mut TestAppContext) -> f32 {
        browser.redraw(cx);
        let Some(near) = browser.bounds(cx, PROMPT) else {
            return 0.0;
        };
        cx.in_window(browser.handle.into(), |_, window, _| {
            let scale = window.scale_factor();
            let scaled = |x: gpui::Pixels| ScaledPixels(f32::from(x) * scale);
            let near = Bounds::from_corners(
                point(scaled(near.left()), scaled(near.top())),
                point(scaled(near.right()), scaled(near.bottom())),
            );
            window
                .rendered_scene()
                .groups
                .iter()
                .filter(|group| group.bounds.intersects(&near) && group.alpha < 0.999)
                .map(|group| group.alpha)
                .fold(1.0, f32::min)
        })
    }

    fn tick(browser: &Browser, cx: &mut TestAppContext) -> f32 {
        crate::sidebar::motion_clock::advance(STEP);
        cx.executor().advance_clock(STEP);
        alpha(browser, cx)
    }

    fn settled_prompt(cx: &mut TestAppContext) -> (Browser, ardia_state::TabId) {
        let browser = Browser::open(cx);
        let tab = browser.new_tab(cx, "https://images.example/");
        browser.host.set_site_page(tab.clone(), Some(asking()));
        let mut entering = vec![alpha(&browser, cx)];
        for _ in 0..30 {
            entering.push(tick(&browser, cx));
        }
        assert_eq!(entering.last().copied(), Some(1.0), "{entering:?}");
        idle(cx);
        (browser, tab)
    }

    fn idle(cx: &mut TestAppContext) {
        let resting = Duration::from_secs(2);
        crate::sidebar::motion_clock::advance(resting);
        cx.executor().advance_clock(resting);
    }

    fn never_rises(values: &[f32]) -> bool {
        values.windows(2).all(|pair| pair[1] <= pair[0] + 1e-4)
    }

    #[gpui::test]
    fn a_closed_permission_prompt_eases_out_faster_than_it_came_in(cx: &mut TestAppContext) {
        let _clock = SteppedClock::start();
        let (browser, tab) = settled_prompt(cx);
        browser.host.set_site_page(tab, None);
        let mut leaving = vec![alpha(&browser, cx)];
        for _ in 0..20 {
            leaving.push(tick(&browser, cx));
        }
        assert!(
            leaving[0] > 0.95,
            "the prompt is still on screen the frame it closes: {leaving:?}"
        );
        assert!(never_rises(&leaving), "{leaving:?}");
        let gone = leaving
            .iter()
            .position(|value| *value == 0.0)
            .expect("the prompt goes");
        assert!(
            (10..=14).contains(&gone),
            "it leaves over about 100ms: {gone} frames {leaving:?}"
        );
        let largest = leaving
            .windows(2)
            .map(|pair| pair[0] - pair[1])
            .fold(0.0, f32::max);
        assert!(largest < 0.35, "no frame cuts: {largest} {leaving:?}");
    }

    #[gpui::test]
    fn a_leaving_prompt_lets_the_press_through(cx: &mut TestAppContext) {
        let _clock = SteppedClock::start();
        let (browser, tab) = settled_prompt(cx);
        let allow = browser.drawn(cx, "prompt-allow");
        browser.host.set_site_page(tab, None);
        tick(&browser, cx);
        assert!(browser.bounds(cx, PROMPT).is_some(), "still leaving");
        browser.click_at(cx, allow.center());
        assert!(
            !browser
                .host
                .calls()
                .iter()
                .any(|call| matches!(call, HostCall::Permission { .. })),
            "the leaving prompt took the press"
        );
    }

    #[gpui::test]
    fn reasking_mid_exit_carries_on_from_where_the_prompt_was(cx: &mut TestAppContext) {
        let _clock = SteppedClock::start();
        let (browser, tab) = settled_prompt(cx);
        browser.host.set_site_page(tab.clone(), None);
        alpha(&browser, cx);
        let mut before = 0.0;
        for _ in 0..6 {
            before = tick(&browser, cx);
        }
        assert!(before > 0.0 && before < 1.0, "{before}");
        browser.host.set_site_page(tab, Some(asking()));
        let mut back = vec![before, alpha(&browser, cx)];
        for _ in 0..30 {
            back.push(tick(&browser, cx));
        }
        assert!((back[1] - before).abs() < 0.05, "no jump: {back:?}");
        assert!(
            back.windows(2).all(|pair| pair[1] >= pair[0] - 1e-4),
            "{back:?}"
        );
        assert_eq!(back.last().copied(), Some(1.0));
    }

    #[gpui::test]
    fn returning_to_a_tab_shows_its_prompt_without_replaying_the_entrance(cx: &mut TestAppContext) {
        let _clock = SteppedClock::start();
        let (browser, tab) = settled_prompt(cx);
        browser.new_tab(cx, "https://other.example/");
        for _ in 0..40 {
            tick(&browser, cx);
        }
        browser.activate_tab(cx, &tab);
        assert_eq!(alpha(&browser, cx), 1.0);
    }

    #[gpui::test]
    fn a_prompt_that_closed_while_its_tab_was_hidden_is_gone_on_return(cx: &mut TestAppContext) {
        let _clock = SteppedClock::start();
        let (browser, tab) = settled_prompt(cx);
        browser.new_tab(cx, "https://other.example/");
        for _ in 0..40 {
            tick(&browser, cx);
        }
        browser.host.set_site_page(tab.clone(), None);
        idle(cx);
        browser.activate_tab(cx, &tab);
        assert_eq!(alpha(&browser, cx), 0.0);
        assert!(browser.bounds(cx, PROMPT).is_none());
    }
}
