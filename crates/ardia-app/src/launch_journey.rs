use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_state::BrowserState;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

pub const LAUNCH_GIVE_UP_MS: i64 = 30_000;
pub const FIELD_TIMING_CALL: &str = "fieldTiming";
pub const FIELD_TIMING_ON: &str = r#"{"on":true}"#;
pub const PERF_MESSAGE: &str = "perf";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabMarks {
    pub request: Option<i64>,
    pub commit: Option<i64>,
    pub fcp: Option<i64>,
}

#[derive(Debug, Default)]
struct Journey {
    startup: Option<i64>,
    chromium: Option<i64>,
    appkit_will_finish: Option<i64>,
    appkit_did_finish: Option<i64>,
    keys: Option<Vec<String>>,
    obscured: Option<(String, i64)>,
    tabs: HashMap<String, TabMarks>,
}

static JOURNEY: Mutex<Option<Journey>> = Mutex::new(None);
static OVER: AtomicBool = AtomicBool::new(false);

fn now_ms() -> i64 {
    ardia_telemetry::ids::now_ms()
}

fn with<R>(change: impl FnOnce(&mut Journey) -> R) -> R {
    change(JOURNEY.lock().get_or_insert_with(Journey::default))
}

pub fn watching_pages() -> bool {
    !OVER.load(Ordering::Acquire)
}

pub fn end() {
    OVER.store(true, Ordering::Release);
    with(|j| j.tabs.clear());
}

pub fn mark_startup() {
    with(|j| {
        j.startup.get_or_insert(now_ms());
    });
}

pub fn mark_chromium() {
    with(|j| {
        j.chromium.get_or_insert(now_ms());
    });
}

pub fn mark_appkit_will_finish() {
    with(|j| {
        j.appkit_will_finish.get_or_insert(now_ms());
    });
}

pub fn mark_appkit_did_finish() {
    with(|j| {
        j.appkit_did_finish.get_or_insert(now_ms());
    });
}

pub fn launch_keys(state: &BrowserState) -> Vec<String> {
    state
        .window_order
        .iter()
        .filter_map(|window| state.active_tab(window.as_str()))
        .filter(|tab| !tab.url.is_empty() && !tab.page.is_asleep())
        .map(|tab| tab.id.as_str().to_owned())
        .collect()
}

pub fn note_launch_keys(state: &BrowserState) {
    let keys = launch_keys(state);
    with(|j| {
        j.keys.get_or_insert(keys);
    });
}

pub fn note_release_notes(state: &BrowserState, tab: &ardia_state::TabId) {
    if watching_pages() {
        with(|j| j.note_release_notes(state, tab, now_ms()));
    }
}

impl Journey {
    fn note_release_notes(&mut self, state: &BrowserState, tab: &ardia_state::TabId, at: i64) {
        let (Some(keys), Some(notes)) = (&mut self.keys, state.tab(tab.as_str())) else {
            return;
        };
        if notes.url.is_empty()
            || notes.page.is_asleep()
            || state
                .active_tab(notes.window_id.as_str())
                .is_none_or(|active| active.id != *tab)
            || keys.iter().any(|key| key == tab.as_str())
        {
            return;
        }
        let Some(previous) = keys.iter().find(|key| {
            state
                .tab(key)
                .is_some_and(|old| old.window_id == notes.window_id)
        }) else {
            return;
        };
        self.obscured = Some((previous.clone(), at));
        keys.insert(0, tab.as_str().to_owned());
    }

    fn snapshot(&self) -> LaunchJourney {
        let mut keys = self.keys.clone().unwrap_or_default();
        if let Some((old, at)) = &self.obscured
            && self
                .tabs
                .get(old)
                .and_then(|m| m.fcp)
                .is_none_or(|paint| paint > *at)
        {
            keys.retain(|key| key != old);
        }
        LaunchJourney {
            startup: self.startup,
            chromium: self.chromium,
            appkit_will_finish: self.appkit_will_finish,
            appkit_did_finish: self.appkit_did_finish,
            keys,
            tabs: self.tabs.clone(),
        }
    }
}

fn note_tab(tab: &str, at: i64, pick: impl FnOnce(&mut TabMarks) -> &mut Option<i64>) {
    if OVER.load(Ordering::Acquire) {
        return;
    }
    with(|j| {
        let marks = j.tabs.entry(tab.to_owned()).or_default();
        pick(marks).get_or_insert(at);
    });
}

pub fn note_request(tab: &str, at: i64) {
    note_tab(tab, at, |m| &mut m.request);
}

pub fn note_commit(tab: &str, at: i64) {
    note_tab(tab, at, |m| &mut m.commit);
}

pub fn note_fcp(tab: &str, at: i64) {
    if watching_pages() {
        note_tab(tab, at, |m| &mut m.fcp);
        crate::telemetry_events::launch_mark_arrived();
    }
}

fn epoch_field(message_json: &str, field: &str) -> Option<i64> {
    let data: Value = serde_json::from_str(message_json).ok()?;
    let at = data.get(field)?.as_f64()?;
    (at.is_finite() && at > 0.0).then(|| at.round() as i64)
}

pub fn switch_starts(state: &BrowserState, tab: &ardia_state::TabId) -> bool {
    let Some(listed) = state.tab(tab.as_str()) else {
        return false;
    };
    state
        .active_tab(listed.window_id.as_str())
        .is_some_and(|active| active.id != *tab)
}

pub fn note_switch_asked(state: &BrowserState, tab: &ardia_state::TabId) {
    if switch_starts(state, tab) {
        let now = now_ms();
        ardia_telemetry::journeys::begin_switch(tab.as_str(), now, now);
    }
}

pub fn fcp_of(message_json: &str) -> Option<i64> {
    epoch_field(message_json, "fcp")
}

pub fn shown_of(message_json: &str) -> Option<i64> {
    epoch_field(message_json, "shown")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchJourney {
    pub startup: Option<i64>,
    pub chromium: Option<i64>,
    pub appkit_will_finish: Option<i64>,
    pub appkit_did_finish: Option<i64>,
    pub keys: Vec<String>,
    pub tabs: HashMap<String, TabMarks>,
}

pub fn snapshot() -> LaunchJourney {
    with(|j| j.snapshot())
}

impl LaunchJourney {
    fn paint_of(&self, key: &str, t0: i64) -> Option<i64> {
        self.tabs
            .get(key)
            .and_then(|m| m.fcp)
            .filter(|at| *at >= t0 - 1)
    }

    pub fn paints_settled(&self, t0: i64) -> bool {
        self.keys.is_empty() || self.keys.iter().any(|k| self.paint_of(k, t0).is_some())
    }

    pub fn shown_tab(&self, t0: i64) -> (Option<&TabMarks>, Option<i64>) {
        let paint = self.keys.iter().filter_map(|k| self.paint_of(k, t0)).min();
        let key = match paint {
            Some(paint) => self
                .keys
                .iter()
                .find(|k| self.paint_of(k, t0) == Some(paint)),
            None => self.keys.first(),
        };
        (key.and_then(|k| self.tabs.get(k)), paint)
    }
}

pub fn settled(
    journey: &LaunchJourney,
    t0: i64,
    first_window: Option<i64>,
    content: Option<i64>,
    usable: Option<i64>,
    now: i64,
) -> bool {
    let done = usable.is_some()
        && first_window.is_some()
        && content.is_some()
        && journey.paints_settled(t0);
    done || first_window.is_some_and(|at| now - at >= LAUNCH_GIVE_UP_MS)
}

pub fn launch_mark_properties(
    journey: &LaunchJourney,
    t0: i64,
    content: Option<i64>,
    usable: Option<i64>,
    ms: impl Fn(Option<i64>) -> Option<i64>,
) -> Map<String, Value> {
    let (tab, paint) = journey.shown_tab(t0);
    let mut props = Map::new();
    props.insert("startup_ms".into(), json!(ms(journey.startup)));
    props.insert("chromium_ms".into(), json!(ms(journey.chromium)));
    props.insert(
        "appkit_will_finish_ms".into(),
        json!(ms(journey.appkit_will_finish)),
    );
    props.insert(
        "appkit_did_finish_ms".into(),
        json!(ms(journey.appkit_did_finish)),
    );
    props.insert("content_ms".into(), json!(ms(content)));
    props.insert(
        "usable_ms".into(),
        json!(ms(usable.map(|at| at.max(content.unwrap_or(0))))),
    );
    props.insert(
        "tab_request_ms".into(),
        json!(ms(tab.and_then(|m| m.request))),
    );
    props.insert(
        "tab_commit_ms".into(),
        json!(ms(tab.and_then(|m| m.commit))),
    );
    props.insert("tab_paint_ms".into(), json!(ms(paint)));
    props
}

pub fn watch_appkit() {
    #[cfg(target_os = "macos")]
    {
        use block2::RcBlock;
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;

        static WATCHING: AtomicBool = AtomicBool::new(false);
        if WATCHING.swap(true, Ordering::AcqRel) {
            return;
        }
        let center: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
        let Some(center) = center else {
            return;
        };
        let observe = |name: &str, mark: fn()| {
            let name = NSString::from_str(name);
            let carried = crate::counted::carried();
            let block = RcBlock::new(move |_: *mut AnyObject| {
                let _counting = carried.enter();
                mark();
            });
            let observer: Option<Retained<AnyObject>> = unsafe {
                msg_send![&*center, addObserverForName: &*name, object: std::ptr::null::<AnyObject>(), queue: std::ptr::null::<AnyObject>(), usingBlock: &*block]
            };
            std::mem::forget(observer);
            std::mem::forget(block);
        };
        observe(
            "NSApplicationWillFinishLaunchingNotification",
            mark_appkit_will_finish,
        );
        observe(
            "NSApplicationDidFinishLaunchingNotification",
            mark_appkit_did_finish,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journey(keys: &[&str], tabs: &[(&str, TabMarks)]) -> LaunchJourney {
        LaunchJourney {
            startup: Some(1_010),
            chromium: Some(1_020),
            appkit_will_finish: Some(1_100),
            appkit_did_finish: Some(1_150),
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
            tabs: tabs.iter().map(|(k, m)| ((*k).to_owned(), *m)).collect(),
        }
    }

    #[test]
    fn the_launch_reports_the_tab_that_painted_first() {
        let late = TabMarks {
            request: Some(1_300),
            commit: Some(1_500),
            fcp: Some(1_900),
        };
        let early = TabMarks {
            request: Some(1_250),
            commit: Some(1_400),
            fcp: Some(1_700),
        };
        let j = journey(&["a", "b"], &[("a", late), ("b", early)]);
        let t0 = 1_000;
        let props =
            launch_mark_properties(&j, t0, Some(1_600), Some(1_650), |at| at.map(|at| at - t0));
        assert_eq!(props["tab_paint_ms"], json!(700));
        assert_eq!(props["tab_request_ms"], json!(250));
        assert_eq!(props["tab_commit_ms"], json!(400));
        assert_eq!(props["content_ms"], json!(600));
        assert_eq!(props["usable_ms"], json!(650));
        assert_eq!(props["startup_ms"], json!(10));
        assert_eq!(props["appkit_did_finish_ms"], json!(150));
    }

    #[test]
    fn update_launch_follows_foreground_notes_without_losing_an_earlier_paint() {
        use ardia_state::{Action, NewTab, windows::WindowKind};
        let store =
            crate::test_fixtures::fresh_store(ardia_state::ids::IdGen::with_launch("update"));
        let open = || {
            store
                .dispatch(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://restored.example/".into()),
                    frame: None,
                })
                .unwrap()
                .window
                .unwrap()
        };
        let window = open();
        let other = open();
        let initial = store.snapshot();
        let restored = initial.active_tab(window.as_str()).unwrap().id.as_str();
        let other = initial.active_tab(other.as_str()).unwrap().id.as_str();
        let mut j = Journey {
            keys: Some(launch_keys(&initial)),
            ..Journey::default()
        };
        let notes = store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://notes.example/".into()),
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        let state = store.snapshot();
        assert_eq!(j.snapshot().keys, launch_keys(&initial));
        for keys in [Vec::new(), vec![other.to_owned()]] {
            let mut unrelated = Journey {
                keys: Some(keys.clone()),
                ..Journey::default()
            };
            unrelated.note_release_notes(&state, &notes, 1_130);
            assert_eq!(unrelated.snapshot().keys, keys);
            assert_eq!(unrelated.obscured, None);
        }
        let foreground = TabMarks {
            request: Some(1_140),
            commit: Some(1_200),
            fcp: None,
        };
        j.tabs.insert(notes.as_str().to_owned(), foreground);
        j.note_release_notes(&state, &notes, 1_130);
        assert_eq!(j.snapshot().keys, [notes.as_str(), other]);
        j.tabs.insert(
            restored.to_owned(),
            TabMarks {
                request: Some(6_000),
                commit: Some(6_600),
                fcp: Some(6_800),
            },
        );
        assert_eq!(j.snapshot().shown_tab(1_000), (Some(&foreground), None));
        j.tabs.get_mut(notes.as_str()).unwrap().fcp = Some(1_350);
        let props =
            launch_mark_properties(&j.snapshot(), 1_000, None, None, |at| at.map(|t| t - 1_000));
        assert_eq!(props["tab_request_ms"], 140);
        assert_eq!(props["tab_commit_ms"], 200);
        assert_eq!(props["tab_paint_ms"], 350);
        let earlier = TabMarks {
            request: Some(1_030),
            commit: Some(1_080),
            fcp: Some(1_120),
        };
        j.tabs.insert(restored.to_owned(), earlier);
        assert_eq!(j.snapshot().shown_tab(1_000), (Some(&earlier), Some(1_120)));
    }

    #[test]
    fn usable_is_never_before_the_first_content_frame() {
        let j = journey(&[], &[]);
        let props = launch_mark_properties(&j, 0, Some(900), Some(800), |at| at);
        assert_eq!(props["usable_ms"], json!(900));
    }

    #[test]
    fn a_launch_waits_for_its_marks_and_gives_up_after_thirty_seconds() {
        let painted = journey(
            &["a"],
            &[(
                "a",
                TabMarks {
                    fcp: Some(1_200),
                    ..TabMarks::default()
                },
            )],
        );
        let unpainted = journey(&["a"], &[]);
        let at = Some(1_100);
        assert!(settled(
            &painted,
            1_000,
            at,
            Some(1_150),
            Some(1_160),
            2_000
        ));
        assert!(!settled(
            &unpainted,
            1_000,
            at,
            Some(1_150),
            Some(1_160),
            2_000
        ));
        assert!(!settled(&painted, 1_000, at, Some(1_150), None, 2_000));
        assert!(settled(
            &unpainted,
            1_000,
            at,
            None,
            None,
            1_100 + LAUNCH_GIVE_UP_MS
        ));
        assert!(settled(
            &journey(&[], &[]),
            1_000,
            at,
            Some(1_150),
            Some(1_160),
            2_000
        ));
    }

    #[test]
    fn only_activating_another_tab_starts_a_switch() {
        use ardia_state::{Action, NewTab};
        let store =
            crate::test_fixtures::fresh_store(ardia_state::ids::IdGen::with_launch("w129-switch"));
        let window = store
            .dispatch(Action::OpenLastWindowOrNew)
            .ok()
            .and_then(|o| o.window)
            .expect("a window");
        let first = store
            .snapshot()
            .active_tab(window.as_str())
            .expect("a tab")
            .id
            .clone();
        let second = store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some("https://b.example/".into()),
                    ..NewTab::default()
                },
            })
            .ok()
            .and_then(|o| o.tab)
            .expect("a second tab");
        let state = store.snapshot();
        let active = state
            .active_tab(window.as_str())
            .expect("active")
            .id
            .clone();
        let other = if active == first { second } else { first };
        assert!(switch_starts(&state, &other));
        assert!(!switch_starts(&state, &active));
        assert!(!switch_starts(
            &state,
            &ardia_state::TabId::from("gone".to_owned())
        ));
    }

    #[test]
    fn a_page_reports_first_contentful_paint_as_epoch_ms() {
        assert_eq!(
            fcp_of(r#"{"fcp": 1795000000123.4}"#),
            Some(1_795_000_000_123)
        );
        assert_eq!(fcp_of(r#"{"shown": 5}"#), None);
        assert_eq!(
            shown_of(r#"{"shown": 1795000000500}"#),
            Some(1_795_000_000_500)
        );
        assert_eq!(fcp_of("nope"), None);
    }
}
