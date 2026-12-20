use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::windows::WindowKind;
use ardia_state::{BrowserStore, WindowId};
use ardia_telemetry::Consent;
use ardia_telemetry::perf::dead_click::{COOLDOWN, EVENT, GRACE, RETRY};
use gpui::{ControlClick, Window};
use serde_json::{Map, Value};

pub(crate) const ICON_BUTTON: u16 = 1;
pub(crate) const TAB_CLOSE: u16 = 2;
pub(crate) const NEW_TAB: u16 = 3;
pub(crate) const PROFILE_SWITCH: u16 = 4;
pub(crate) const GROUP_TOGGLE: u16 = 5;
pub(crate) const SIDEBAR_TOGGLE: u16 = 6;
pub(crate) const PINNED_FOLD: u16 = 7;
pub(crate) const FIND_CLOSE: u16 = 8;
pub(crate) const DOWNLOADS: u16 = 9;
pub(crate) const SETTINGS_TOGGLE: u16 = 10;
pub(crate) const SITE_CONTROLS: u16 = 11;
pub(crate) const EXTENSIONS: u16 = 12;
const REPEATED: u8 = 2;

fn control(tag: u16) -> Option<(&'static str, Option<u8>)> {
    Some(match tag {
        65000 => ("control", None),
        65001 => ("button", None),
        65002 => ("tab", None),
        65003 => ("menu_item", None),
        65004 => ("toggle", None),
        65005 => ("link", None),
        ICON_BUTTON => ("icon_button", None),
        TAB_CLOSE => ("tab_close", None),
        NEW_TAB => ("new_tab", None),
        PROFILE_SWITCH => ("profile_switch", Some(1)),
        GROUP_TOGGLE => ("group_toggle", Some(1)),
        PINNED_FOLD => ("pinned_fold", Some(1)),
        SETTINGS_TOGGLE => ("settings_toggle", Some(1)),
        SIDEBAR_TOGGLE => ("sidebar_toggle", Some(2)),
        FIND_CLOSE => ("find_close", Some(2)),
        DOWNLOADS => ("downloads", Some(2)),
        SITE_CONTROLS => ("site_controls", Some(2)),
        EXTENSIONS => ("extensions", Some(2)),
        _ => return None,
    })
}

pub(crate) enum Surface {
    Browser(WindowId),
    Settings,
    Onboarding,
    Import,
    Inspector,
    LittleSearch,
}

impl Surface {
    fn ready(&self, store: Option<&BrowserStore>) -> Option<&'static str> {
        match self {
            Self::Browser(id) => {
                let state = store?.try_snapshot_for(Duration::ZERO)?;
                let browser = state.window(id.as_str())?;
                let active = state.active_tab(id.as_str());
                if active.is_some_and(|tab| tab.live.loading) {
                    return None;
                }
                let private = browser.profile_id.is_incognito()
                    || active.is_some_and(|tab| tab.is_incognito());
                match browser.kind {
                    WindowKind::Incognito => Some("private"),
                    WindowKind::Main | WindowKind::LittleArdia if private => Some("private"),
                    WindowKind::Main => Some("main"),
                    WindowKind::LittleArdia => Some("little"),
                    _ => None,
                }
            }
            Self::Settings => Some("settings"),
            Self::Onboarding => Some("onboarding"),
            Self::Import => Some("import"),
            Self::Inspector => Some("inspector"),
            Self::LittleSearch => {
                let state = store?.try_snapshot_for(Duration::ZERO)?;
                Some(if state.last_active_profile().is_incognito() {
                    "private"
                } else {
                    "little"
                })
            }
        }
    }
}

#[derive(Clone)]
struct Attempt {
    tag: u16,
    revision: u64,
    consent: Consent,
    began: Instant,
    attempts: u8,
    pressed: bool,
}

impl Attempt {
    fn matches(&self, tag: u16, revision: u64, consent: &Consent) -> bool {
        self.tag == tag && self.revision == revision && self.consent == *consent
    }

    fn fields(&self, kind: &'static str, dispatched: bool) -> Map<String, Value> {
        Map::from_iter([
            ("window_kind".into(), kind.into()),
            ("control".into(), control(self.tag).unwrap().0.into()),
            (
                "reason".into(),
                if dispatched {
                    "unchanged"
                } else {
                    "no_dispatch"
                }
                .into(),
            ),
            ("attempts".into(), self.attempts.into()),
            ("wait_ms".into(), (GRACE.as_millis() as u64).into()),
        ])
    }
}

#[derive(Default)]
struct Tracker(Option<Attempt>);

impl Tracker {
    fn observe(
        &mut self,
        event: ControlClick,
        revision: u64,
        consent: Consent,
        now: Instant,
    ) -> Option<Attempt> {
        let previous = self.0.take();
        match event {
            ControlClick::Cancelled => None,
            ControlClick::Pressed(tag) => {
                control(tag)?;
                let mut attempt = previous
                    .filter(|a| {
                        !a.pressed
                            && a.matches(tag, revision, &consent)
                            && now.saturating_duration_since(a.began) <= RETRY
                    })
                    .unwrap_or(Attempt {
                        tag,
                        revision,
                        consent,
                        began: now,
                        attempts: 0,
                        pressed: false,
                    });
                attempt.pressed = true;
                self.0 = Some(attempt);
                None
            }
            ControlClick::Released { tag, dispatched } => {
                let mut attempt =
                    previous.filter(|a| a.pressed && a.matches(tag, revision, &consent))?;
                attempt.pressed = false;
                attempt.attempts = attempt.attempts.saturating_add(1);
                if dispatched {
                    let required = control(tag)?.1?;
                    if attempt.attempts < required {
                        self.0 = Some(attempt);
                        return None;
                    }
                }
                self.0 = Some(attempt.clone());
                Some(attempt)
            }
        }
    }
}

pub(crate) fn watch(window: &Window, store: Option<&Arc<BrowserStore>>, surface: Surface) {
    let store = store.map(Arc::downgrade);
    let mut tracker = Tracker::default();
    let mut pending = None;
    let last = Arc::new(parking_lot::Mutex::new(None));
    let repeated = Arc::new(parking_lot::Mutex::new(None));
    window
        .on_control_click(move |event, window, cx| {
            drop(pending.take());
            if matches!(event, ControlClick::Cancelled)
                || !window.is_window_active()
                || !window.is_visible()
            {
                tracker.0 = None;
                return;
            }
            let Some(consent) = ardia_telemetry::consent::try_consent_now() else {
                tracker.0 = None;
                return;
            };
            let now = cx.background_executor().now();
            let current = store.as_ref().and_then(std::sync::Weak::upgrade);
            let revision = current.as_deref().map_or(0, BrowserStore::revision);
            let Some(attempt) = tracker.observe(event, revision, consent, now) else {
                return;
            };
            let Some(kind) = surface.ready(current.as_deref()) else {
                return;
            };
            let dispatched = matches!(
                event,
                ControlClick::Released {
                    dispatched: true,
                    ..
                }
            );
            let wait = cx.background_executor().timer(GRACE);
            let scope = ardia_telemetry::scope::Carried::here();
            let last = Arc::clone(&last);
            let repeated = Arc::clone(&repeated);
            let store = store.clone();
            pending = Some(cx.background_executor().spawn(async move {
                wait.await;
                scope.run(|| {
                    if !ardia_telemetry::still_valid(Some(&attempt.consent))
                        || store.is_some_and(|store| {
                            store
                                .upgrade()
                                .is_none_or(|s| s.revision() != attempt.revision)
                        })
                    {
                        return;
                    }
                    if attempt.attempts >= REPEATED
                        && repeated.lock().replace(attempt.began) != Some(attempt.began)
                    {
                        ardia_profile::expect::note(ardia_profile::expect::Signal::DeadClickRepeat);
                    }
                    let mut last = last.lock();
                    if last.is_some_and(|at| now.saturating_duration_since(at) < COOLDOWN) {
                        return;
                    }
                    *last = Some(now);
                    drop(last);
                    ardia_telemetry::capture_urgent_for(
                        EVENT,
                        attempt.fields(kind, dispatched),
                        &attempt.consent,
                    );
                });
            }));
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MockUiHost, UiHost};
    use gpui::{IntoElement, Modifiers, Render, TestAppContext, div, point, prelude::*, px};

    fn click(tracker: &mut Tracker, tag: u16, dispatched: bool, at: Instant) -> Option<Attempt> {
        let consent = Consent::from_epoch("test").unwrap();
        tracker.observe(ControlClick::Pressed(tag), 1, consent.clone(), at);
        tracker.observe(ControlClick::Released { tag, dispatched }, 1, consent, at)
    }

    #[test]
    fn unknown_tags_and_delivered_commands_without_a_state_contract_stay_quiet() {
        let at = Instant::now();
        let mut tracker = Tracker::default();
        for tag in [0, 1234, u16::MAX] {
            assert!(click(&mut tracker, tag, false, at).is_none());
        }
        for tag in [
            65000,
            65001,
            65002,
            65003,
            65004,
            65005,
            ICON_BUTTON,
            TAB_CLOSE,
            NEW_TAB,
        ] {
            for _ in 0..4 {
                assert!(click(&mut tracker, tag, true, at).is_none());
            }
            assert!(click(&mut tracker, tag, false, at).is_some());
        }
        let missed = click(&mut tracker, 65003, false, at).unwrap();
        assert_eq!(
            Value::Object(missed.fields("main", false)),
            serde_json::json!({"control":"menu_item", "reason":"no_dispatch", "window_kind":"main", "attempts":1, "wait_ms":1500})
        );
    }

    #[test]
    fn only_repeated_ambiguous_attempts_in_one_context_can_report_an_unchanged_control() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        let consent = Consent::from_epoch("test").unwrap();
        assert!(click(&mut tracker, SIDEBAR_TOGGLE, true, now).is_none());
        tracker.observe(ControlClick::Cancelled, 1, consent.clone(), now);
        assert!(click(&mut tracker, SIDEBAR_TOGGLE, true, now).is_none());
        let later = now + RETRY + Duration::from_millis(1);
        assert!(click(&mut tracker, SIDEBAR_TOGGLE, true, later).is_none());
        assert_eq!(
            click(&mut tracker, SIDEBAR_TOGGLE, true, later)
                .unwrap()
                .attempts,
            2
        );
        assert_eq!(
            click(&mut tracker, SIDEBAR_TOGGLE, true, later)
                .unwrap()
                .attempts,
            3
        );
        for (tag, revision, epoch) in [
            (PROFILE_SWITCH, 2, "test"),
            (PROFILE_SWITCH, 1, "new"),
            (GROUP_TOGGLE, 1, "test"),
        ] {
            tracker.observe(
                ControlClick::Pressed(PROFILE_SWITCH),
                1,
                consent.clone(),
                later,
            );
            assert!(
                tracker
                    .observe(
                        ControlClick::Released {
                            tag,
                            dispatched: true
                        },
                        revision,
                        Consent::from_epoch(epoch).unwrap(),
                        later,
                    )
                    .is_none()
            );
        }
    }

    #[test]
    fn private_windows_report_as_private_and_missing_windows_stay_quiet() {
        let host = MockUiHost::fresh();
        let private = host.open_window(WindowKind::Incognito, None).unwrap();
        assert_eq!(
            Surface::Browser(private).ready(Some(host.store())),
            Some("private")
        );
        assert!(
            Surface::Browser(WindowId::new("unknown"))
                .ready(Some(host.store()))
                .is_none()
        );
        let missed = click(&mut Tracker::default(), FIND_CLOSE, false, Instant::now()).unwrap();
        let fields = Value::Object(missed.fields("private", false));
        assert_eq!(fields["window_kind"], "private");
        let mut keys: Vec<_> = fields.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["attempts", "control", "reason", "wait_ms", "window_kind"]
        );
    }

    struct Broken;

    impl Render for Broken {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
                .id("sensitive-test-id")
                .size_full()
                .observe_control_click(SETTINGS_TOGGLE)
                .on_click(|_, _, _| {})
        }
    }

    #[gpui::test]
    fn a_private_window_reports_its_dead_clicks_as_private_and_notes_the_repeat(
        cx: &mut TestAppContext,
    ) {
        let sharing = crate::tests::page_chrome_counts::sharing_on("dead-click-private");
        let host = MockUiHost::fresh();
        let private = host.open_window(WindowKind::Incognito, None).unwrap();
        let (_, cx) = cx.add_window_view(|window, _| {
            watch(
                window,
                Some(host.store()),
                Surface::Browser(private.clone()),
            );
            Broken
        });
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        cx.simulate_click(point(px(20.), px(20.)), Modifiers::none());
        cx.executor().advance_clock(GRACE);
        cx.run_until_parked();
        let sent = sharing.events(EVENT);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["window_kind"], "private");
        let text = serde_json::to_string(&sent).unwrap();
        assert!(!text.contains(private.as_str()), "{text}");
        assert!(!text.contains("sensitive-test-id"), "{text}");
    }

    #[gpui::test]
    fn real_clicks_wait_for_delayed_effects_recheck_consent_and_limit_reports(
        cx: &mut TestAppContext,
    ) {
        let sharing = crate::tests::page_chrome_counts::sharing_on("dead-click-outcome");
        let host = MockUiHost::fresh();
        let (_, cx) = cx.add_window_view(|window, _| {
            watch(window, Some(host.store()), Surface::Settings);
            Broken
        });
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        let at = point(px(20.), px(20.));
        cx.simulate_click(at, Modifiers::none());
        host.open_window(WindowKind::Main, None).unwrap();
        cx.executor().advance_clock(GRACE);
        cx.run_until_parked();
        assert!(sharing.events(EVENT).is_empty());

        cx.simulate_click(at, Modifiers::none());
        cx.executor()
            .advance_clock(GRACE - Duration::from_millis(1));
        cx.run_until_parked();
        assert!(sharing.events(EVENT).is_empty());
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        let sent = sharing.events(EVENT);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["control"], "settings_toggle");
        assert_eq!(sent[0]["reason"], "unchanged");
        assert!(
            !serde_json::to_string(&sent)
                .unwrap()
                .contains("sensitive-test-id")
        );

        cx.simulate_click(at, Modifiers::none());
        cx.executor().advance_clock(COOLDOWN);
        cx.run_until_parked();
        assert_eq!(sharing.events(EVENT).len(), 1);
        cx.simulate_click(at, Modifiers::none());
        ardia_telemetry::set_sharing(false, ardia_telemetry::SharingSource::Settings, None);
        ardia_telemetry::set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        cx.executor().advance_clock(GRACE);
        cx.run_until_parked();
        assert_eq!(sharing.events(EVENT).len(), 1);
    }
}
