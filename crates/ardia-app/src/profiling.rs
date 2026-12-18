use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::App;
use serde_json::{Map, Value};

pub fn start(data_dir: &Path) {
    let mode = ardia_profile::Mode::from_env(std::env::var(ardia_profile::ENV).ok().as_deref());
    if !ardia_profile::start(mode, Some(data_dir)) {
        return;
    }
    ardia_profile::set_telemetry(
        Arc::new(|| crate::counted::token().map(|consent| consent.epoch().to_owned())),
        Arc::new(submit),
    );
    ardia_profile::set_action_in_flight(action_in_flight);
}

pub fn action_in_flight() -> &'static str {
    ardia_telemetry::journeys::in_flight(ardia_telemetry::ids::now_ms()).unwrap_or(
        if crate::launch_journey::watching_pages() {
            "launch"
        } else {
            "none"
        },
    )
}

pub fn input_wait(event_uptime: f64, now_uptime: f64) -> Option<Duration> {
    (event_uptime > 0.0 && now_uptime >= event_uptime)
        .then(|| Duration::try_from_secs_f64(now_uptime - event_uptime).ok())
        .flatten()
}

#[cfg(target_os = "macos")]
fn watch_input_waits() {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventType};

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let carried = crate::counted::carried();
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let _counting = carried.enter();
            let at = unsafe { event.as_ref() }.timestamp();
            let info: Retained<AnyObject> =
                unsafe { msg_send![class!(NSProcessInfo), processInfo] };
            let now: f64 = unsafe { msg_send![&*info, systemUptime] };
            if let Some(waited) = input_wait(at, now) {
                ardia_profile::input_waited(waited);
            }
            event.as_ptr()
        });
        let mask: u64 = (1 << NSEventType::KeyDown.0)
            | (1 << NSEventType::LeftMouseDown.0)
            | (1 << NSEventType::LeftMouseUp.0);
        let monitor: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
        };
        std::mem::forget(monitor);
        std::mem::forget(handler);
    });
}

#[cfg(not(target_os = "macos"))]
fn watch_input_waits() {}

#[cfg(target_os = "macos")]
fn watch_app_active() {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        ardia_profile::set_app_active(crate::main_thread::mac::app_active());
        for (name, active) in [
            ("NSApplicationDidBecomeActiveNotification", true),
            ("NSApplicationDidResignActiveNotification", false),
        ] {
            let handler = RcBlock::new(move |_: NonNull<AnyObject>| {
                ardia_profile::set_app_active(active);
            });
            crate::note_center::observe_forever(
                crate::note_center::Center::App,
                name,
                crate::note_center::Queue::Posting,
                &handler,
            );
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn watch_app_active() {}

pub fn take_freeze_raw(fields: &mut Map<String, Value>) -> Map<String, Value> {
    let mut raw = Map::new();
    for key in ardia_profile::FREEZE_RAW_FIELDS {
        if let Some(value) = fields.remove(key) {
            raw.insert(key.to_owned(), value);
        }
    }
    raw
}

pub fn freeze_sends_now(fields: &Map<String, Value>) -> bool {
    fields.get("freeze_ongoing").and_then(Value::as_bool) == Some(true)
}

fn submit(event: &'static str, mut fields: Map<String, Value>, epoch: &str) {
    let Some(gathered) = ardia_telemetry::Consent::from_epoch(epoch) else {
        return;
    };
    if !ardia_telemetry::still_valid(Some(&gathered)) {
        return;
    }
    match event {
        ardia_profile::report::FPS_EVENT | ardia_profile::report::SLOW_FRAME_EVENT => {
            ardia_telemetry::capture_urgent_for(event, fields, &gathered);
            return;
        }
        "app_freeze" => {
            let sends_now = freeze_sends_now(&fields);
            crate::telemetry_events::freeze_context(&mut fields);
            let raw = take_freeze_raw(&mut fields);
            if sends_now {
                ardia_telemetry::capture_raw_now_for(event, fields, raw, Some(&gathered));
            } else {
                ardia_telemetry::capture_raw_for(event, fields, raw, Some(&gathered));
            }
            return;
        }
        "perf_omnibox" => fields.extend(crate::telemetry_events::take_search_suggests(Some(
            &gathered,
        ))),
        _ => {}
    }
    ardia_telemetry::capture_for(event, fields, Some(&gathered));
}

pub fn observe_keys(cx: &mut App) {
    if !ardia_profile::ENABLED {
        return;
    }
    watch_input_waits();
    watch_app_active();
    cx.intercept_keystrokes(|_, window, _| {
        ardia_profile::keystroke_began();
        ardia_profile::note_window_input(window.window_handle().window_id().as_u64());
    })
    .detach();
    cx.observe_keystrokes(|event, _, _| {
        ardia_profile::keystroke_handled(event.action.as_ref().map(|action| action.name()));
    })
    .detach();
}

pub fn stop() {
    ardia_profile::stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_waits_from_its_event_time_until_the_main_thread_takes_it() {
        assert_eq!(input_wait(100.0, 100.25), Some(Duration::from_millis(250)));
        assert_eq!(input_wait(100.0, 100.0), Some(Duration::ZERO));
        assert_eq!(input_wait(100.5, 100.0), None);
        assert_eq!(input_wait(0.0, 100.0), None);
    }

    #[test]
    fn only_a_freeze_still_running_is_sent_at_once() {
        let event = |us, ongoing| {
            ardia_profile::report::freeze_event(
                &ardia_profile::Hang {
                    at_ns: 1,
                    us,
                    ongoing,
                    ..ardia_profile::Hang::default()
                },
                Duration::from_secs(60),
            )
        };
        assert!(freeze_sends_now(&event(10_000_000, true)));
        assert!(!freeze_sends_now(&event(600_000, false)));
    }

    #[test]
    fn a_freeze_sends_its_frames_beside_its_properties_not_among_them() {
        let mut fields = Map::new();
        fields.insert("freeze_ms".into(), 500.into());
        fields.insert(
            "freeze_frames".into(),
            serde_json::json!([{"module": "Ardia"}]),
        );
        fields.insert("freeze_images".into(), serde_json::json!([]));
        fields.insert("freeze_system_cache".into(), Value::Null);
        let raw = take_freeze_raw(&mut fields);
        assert_eq!(fields.keys().collect::<Vec<_>>(), ["freeze_ms"]);
        assert_eq!(
            raw.keys().collect::<Vec<_>>(),
            ["freeze_frames", "freeze_images", "freeze_system_cache"]
        );
        assert_eq!(raw["freeze_frames"][0]["module"], "Ardia");
    }

    #[test]
    fn the_journey_in_flight_names_the_latest_one_begun() {
        let _started = crate::telemetry::test_client::start(true);
        ardia_telemetry::journeys::clear();
        let now = ardia_telemetry::ids::now_ms();
        ardia_telemetry::journeys::begin_navigate("t", now - 10);
        assert_eq!(action_in_flight(), "navigate");
        ardia_telemetry::journeys::begin_switch("u", now - 5, now - 5);
        assert_eq!(action_in_flight(), "switchTab");
        ardia_telemetry::journeys::clear();
    }
}
