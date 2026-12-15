use std::path::Path;
use std::sync::Arc;

use ardia_state::store::{BrowserStore, Interest, Subscription};
use ardia_state::{BrowserState, Topics};
use ardia_telemetry::{AppInfo, Config, Poster, SharingSource, counts};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::net::Transport;

pub struct SharedNetPoster;

impl Poster for SharedNetPoster {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &[u8]) -> u16 {
        crate::net::shared().map_or(0, |net| post_with(net.as_ref(), url, headers, body))
    }
}

fn post_with(net: &dyn Transport, url: &str, headers: &[(&str, &str)], body: &[u8]) -> u16 {
    let headers: Vec<(&str, String)> = headers
        .iter()
        .map(|(name, value)| (*name, (*value).to_owned()))
        .collect();
    net.send("POST", url, &headers, Some(body.to_vec()))
        .map_or(0, |reply| reply.status)
}

fn warm_off_main() {
    let _ = std::thread::Builder::new()
        .name("ardia-net-warm".into())
        .spawn(|| {
            crate::net::shared();
        });
    let _ = std::thread::Builder::new()
        .name("ardia-telemetry-warm".into())
        .spawn(|| {
            ardia_telemetry::sanitize::clean_properties(&Map::from_iter([(
                "warm".to_owned(),
                json!("warm"),
            )]));
        });
}

pub fn os_version() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let name = c"kern.osproductversion";
        let mut buffer = [0u8; 64];
        let mut size = buffer.len();
        let ok = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        if ok {
            let text = String::from_utf8_lossy(&buffer[..size])
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            return Some(text).filter(|t| !t.is_empty());
        }
    }
    None
}

pub fn boot_time_ms() -> Option<i64> {
    #[cfg(target_os = "macos")]
    {
        let name = c"kern.boottime";
        let mut value = libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        };
        let mut size = std::mem::size_of::<libc::timeval>();
        let ok = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut value as *mut libc::timeval).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        if ok && value.tv_sec > 0 {
            return Some(value.tv_sec * 1000 + i64::from(value.tv_usec) / 1000);
        }
    }
    None
}

pub const ENGINE_MATCHES: [&str; 4] = ["exact", "nearest", "local", "unknown"];
pub const ENGINE_MATCH_KEY: &str = "ArdiaEngineMatch";

pub fn engine_match(recorded: Option<&str>) -> Option<&'static str> {
    ENGINE_MATCHES
        .into_iter()
        .find(|known| Some(*known) == recorded)
}

pub fn launch_props(recorded_engine_match: Option<&str>) -> Map<String, Value> {
    let mut props = Map::new();
    props.insert("memory_gb".into(), json!(memory_gb()));
    if let Some(matched) = engine_match(recorded_engine_match) {
        props.insert("engine_match".into(), json!(matched));
    }
    props
}

#[cfg(target_os = "macos")]
fn recorded_engine_match() -> Option<String> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let bundle = bundle?;
    let key = NSString::from_str(ENGINE_MATCH_KEY);
    let value: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
    let value = value?;
    let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
    if !is_string {
        return None;
    }
    let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
    Some(text.to_string())
}

#[cfg(not(target_os = "macos"))]
fn recorded_engine_match() -> Option<String> {
    None
}

pub fn memory_gb() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let name = c"hw.memsize";
        let mut value: u64 = 0;
        let mut size = std::mem::size_of::<u64>();
        let ok = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut value as *mut u64).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        if ok && value > 0 {
            return Some(value.div_ceil(1 << 30));
        }
    }
    None
}

pub fn app_info(scratch: bool) -> AppInfo {
    AppInfo {
        app_version: crate::cli::current_app_version(),
        app_build: Some("gpui".to_owned()),
        os_version: os_version(),
        dev: cfg!(debug_assertions),
        isolated: scratch,
        engine_version: None,
        process_start: Some(ardia_telemetry::ids::now_ms()),
        boot_time: boot_time_ms(),
        ..AppInfo::default()
    }
}

pub(crate) fn existing_install_for_daily(data_dir: &Path, has_saved_session: bool) -> bool {
    has_saved_session || crate::onboarding_doc::read(data_dir).is_some_and(|o| o.completed)
}

pub fn start(data_dir: &Path, scratch: bool, has_saved_session: bool) {
    let info = app_info(scratch);
    let url = ardia_telemetry::test_endpoint(
        scratch,
        std::env::var(ardia_telemetry::TEST_ENDPOINT_ENV)
            .ok()
            .as_deref(),
    );
    let poster = Some(Arc::new(SharedNetPoster) as Arc<dyn Poster>);
    counts::register_source(webkit_counts);
    counts::register_source(|_| {
        let taken = crate::theme_preset_counts::take();
        Map::from_iter([
            (
                "theme_presets_edited".to_owned(),
                json!(taken.theme_presets_edited),
            ),
            (
                "theme_presets_reset".to_owned(),
                json!(taken.theme_presets_reset),
            ),
        ])
    });
    ardia_engine::desktop::count_rejected_host_input_with(|| {
        counts::count("engine_host_input_rejected");
    });
    ardia_engine::desktop::count_unsupported_ops_with(|| {
        counts::count("engine_unsupported_ops");
    });
    ardia_telemetry::consent::on_period_change(|| {
        crate::webkit::telemetry::set_allowed(crate::counted::current_period().is_some());
        share_native_consent();
        ardia_profile::notify_consent_change();
    });
    warm_off_main();
    #[cfg(unix)]
    let launch_props = {
        let mut props = launch_props(recorded_engine_match().as_deref());
        props.extend(crate::native_messaging::launch_props());
        props
    };
    #[cfg(not(unix))]
    let launch_props = launch_props(recorded_engine_match().as_deref());
    ardia_telemetry::start_probing_launch(
        Config {
            data_dir: data_dir.to_path_buf(),
            info,
            url,
            poster,
            continuing: false,
            launch_props,
        },
        Box::new(crate::telemetry_events::hardware_props_after_first_window),
    );
    crate::webkit::telemetry::set_allowed(crate::counted::current_period().is_some());
    share_native_consent();
    ardia_telemetry::crash::install_panic_hook();
    if let Some(client) = ardia_telemetry::client() {
        let existing = existing_install_for_daily(data_dir, has_saved_session);
        ardia_telemetry::daily::start_daily(client, existing, None);
    }
    if let Some(client) = ardia_telemetry::client() {
        client.every(
            ardia_telemetry::HOUR,
            Some(ardia_telemetry::HOUR),
            crate::telemetry_snapshot::hourly,
        );
    }
}

fn webkit_counts(consent: Option<&ardia_telemetry::Consent>) -> Map<String, Value> {
    crate::webkit::telemetry::take_for(consent)
}

fn share_native_consent() {
    #[cfg(target_os = "macos")]
    ardia_engine::macos::platform::set_consent_epoch(&ardia_telemetry::consent_epoch());
}

pub fn started(coordinator: &Arc<crate::coordinator::AppCoordinator>) {
    let unclean = ardia_telemetry::client()
        .and_then(|client| client.session_start())
        .is_some_and(|session| session.previous == ardia_telemetry::PreviousSession::Unclean);
    crate::telemetry_events::start(coordinator, unclean);
    crate::engine_cli_counts::start(coordinator);
    ardia_state::telemetry_hooks::release_top_apps_sharing(capture_top_apps_sharing);
    show_watch_notice_when_a_window_is_open(coordinator.store());
    follow_watch_changes(coordinator);
}

static WATCH_FOLLOWER: Mutex<Option<std::sync::Weak<crate::coordinator::AppCoordinator>>> =
    Mutex::new(None);

fn follow_watch_changes(coordinator: &Arc<crate::coordinator::AppCoordinator>) {
    static LISTENING: std::sync::Once = std::sync::Once::new();
    *WATCH_FOLLOWER.lock() = Some(Arc::downgrade(coordinator));
    LISTENING.call_once(|| {
        ardia_telemetry::client::on_watch_change(|| {
            let Some(coordinator) = WATCH_FOLLOWER
                .lock()
                .as_ref()
                .and_then(|weak| weak.upgrade())
            else {
                return;
            };
            coordinator.post(|coordinator| {
                coordinator.refresh_settings_values(vec![
                    ardia_ui::settings::data::SettingsQuery::SavedInstallId,
                ]);
                show_watch_notice(coordinator.store());
            });
        });
    });
}

pub const WATCH_ENDED_TITLE: &str = "Sharing is off again";
static WATCH_NOTICE: Mutex<Option<Subscription>> = Mutex::new(None);

pub fn watch_ended_message(report: &str) -> String {
    format!("The 14 days you shared for {report} are over. Thanks for helping fix it.")
}

fn show_watch_notice_when_a_window_is_open(store: &Arc<BrowserStore>) {
    show_watch_notice(store);
    let watched = Arc::downgrade(store);
    let subscription = store.subscribe(
        Interest::Topics(Topics::FOCUS | Topics::WINDOWS),
        move |_| {
            if let Some(store) = watched.upgrade() {
                show_watch_notice(&store);
            }
        },
    );
    *WATCH_NOTICE.lock() = Some(subscription);
}

fn show_watch_notice(store: &BrowserStore) -> bool {
    static SHOWING: Mutex<()> = Mutex::new(());
    let _showing = SHOWING.lock();
    let Some(client) = ardia_telemetry::client() else {
        return false;
    };
    let Some(report) = client.saved_text("watchEndedNotice") else {
        return false;
    };
    let Some(window) = crate::menu_bridge::focused_window(&store.snapshot()) else {
        return false;
    };
    let now = ardia_state::store::now_ms();
    let toast = ardia_state::windows::Toast {
        id: ardia_ui::popovers::toast::next_toast_id(),
        kind: ardia_state::windows::ToastKind::Info,
        message: format!("{WATCH_ENDED_TITLE}\n{}", watch_ended_message(&report)),
        action: Some(ardia_ui::popovers::toast::open_settings_action("general")),
        icon: Some("checkmark.shield".to_owned()),
        created_at: now,
        expires_at: Some(now + ardia_ui::popovers::toast::TOAST_ACTION_MS),
    };
    if store
        .dispatch(ardia_state::Action::PushToast { window, toast })
        .is_err()
    {
        return false;
    }
    client.save_fields(Map::from_iter([(
        "watchEndedNotice".to_owned(),
        Value::Null,
    )]));
    true
}

fn capture_top_apps_sharing(
    event: &'static str,
    props: serde_json::Map<String, serde_json::Value>,
) {
    ardia_telemetry::capture(event, props);
}

pub fn shown(dir: &Path) -> Option<ardia_telemetry::choice::Shown> {
    ardia_telemetry::client()
        .filter(|client| client.data_dir() == dir)
        .map(|client| client.shown())
}

pub fn set_sharing(
    dir: &Path,
    on: bool,
    source: SharingSource,
    placement: Option<ardia_telemetry::AskPlacement>,
) -> bool {
    match ardia_telemetry::client().filter(|client| client.data_dir() == dir) {
        Some(client) => {
            client.set_sharing(on, source, placement);
            true
        }
        None => false,
    }
}

pub fn dismiss_ask(dir: &Path) -> bool {
    match ardia_telemetry::client().filter(|client| client.data_dir() == dir) {
        Some(client) => {
            client.dismiss_ask();
            true
        }
        None => false,
    }
}

pub fn replace_install_id(dir: &Path) -> Option<String> {
    ardia_telemetry::client()
        .filter(|client| client.data_dir() == dir)
        .map(|client| ardia_telemetry::reset_anonymous_id(&client))
}

pub fn session_ending_captures() {
    crate::telemetry_snapshot::session_ending();
    crate::telemetry_events::session_ending();
}

pub fn quit() {
    crate::telemetry_snapshot::session_ending();
    crate::telemetry_events::session_ending();
    ardia_telemetry::session_ending();
    ardia_telemetry::client::stop();
}

#[derive(Default)]
struct Seen {
    tabs: usize,
    windows: usize,
    full_screens: Vec<(String, bool)>,
    splits: Vec<String>,
}

pub fn watch_store(store: &BrowserStore) -> Subscription {
    let seen = Arc::new(Mutex::new(seen_of(&store.snapshot())));
    store.subscribe(
        Interest::Topics(Topics::TABS | Topics::WINDOWS | Topics::SPLITS),
        move |update| note_update(&mut seen.lock(), &update.state),
    )
}

fn seen_of(state: &BrowserState) -> Seen {
    Seen {
        tabs: state.tabs.len(),
        windows: state.windows.len(),
        full_screens: state
            .windows
            .iter()
            .map(|(id, w)| (id.as_str().to_owned(), w.is_full_screen()))
            .collect(),
        splits: state
            .splits
            .keys()
            .map(|id| id.as_str().to_owned())
            .collect(),
    }
}

fn note_update(seen: &mut Seen, state: &BrowserState) {
    let now = seen_of(state);
    counts::add("tabs_opened", now.tabs.saturating_sub(seen.tabs) as u64);
    counts::add(
        "windows_opened",
        now.windows.saturating_sub(seen.windows) as u64,
    );
    let entered = now
        .full_screens
        .iter()
        .filter(|(id, on)| {
            *on && seen
                .full_screens
                .iter()
                .any(|(was, before)| was == id && !before)
        })
        .count();
    counts::add("full_screens_entered", entered as u64);
    if ardia_telemetry::is_sharing() {
        for (id, split) in state.splits.iter() {
            if seen.splits.iter().any(|known| known == id.as_str()) {
                continue;
            }
            let mut props = Map::new();
            props.insert("panes".into(), json!(split.tab_ids().len()));
            props.insert(
                "orientation".into(),
                serde_json::to_value(split.orientation).unwrap_or(Value::Null),
            );
            ardia_telemetry::capture("split_view_opened", props);
        }
    }
    *seen = now;
}

#[cfg(test)]
pub(crate) mod test_client {
    use std::sync::Arc;

    use serde_json::{Map, json};

    pub(crate) use ardia_telemetry::test_client::*;
    #[test]
    fn launches_say_which_engine_the_app_was_built_against_only_by_the_known_names() {
        for known in ["exact", "nearest", "local", "unknown"] {
            assert_eq!(super::launch_props(Some(known))["engine_match"], known);
        }
        for odd in [
            None,
            Some(""),
            Some("EXACT"),
            Some("nearest "),
            Some("09fc41004ed8"),
        ] {
            assert!(
                super::launch_props(odd).get("engine_match").is_none(),
                "{odd:?}"
            );
        }
        assert!(super::launch_props(None).contains_key("memory_gb"));
    }

    #[test]
    fn a_restarted_test_client_carries_no_counts_from_the_last_one() {
        let first = start(true);
        ardia_telemetry::counts::add_for(
            ardia_telemetry::consent_now().as_ref(),
            "cli_control_restored",
            1,
        );
        drop(first);
        let _second = start(true);
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(counts.get("cli_control_restored"), None);
    }

    #[test]
    fn webkit_counts_from_before_an_anonymous_id_reset_never_land_in_the_new_period() {
        let started = start(true);
        crate::webkit::telemetry::set_allowed(true);
        let first = ardia_telemetry::consent_now();
        super::webkit_counts(first.as_ref());
        crate::webkit::telemetry::note_webkit_count("notification");
        crate::webkit::telemetry::note_webkit_media_fault("media_error_decode", false, false);
        started.client.replace_install_id();
        let next = ardia_telemetry::consent_now();
        assert_ne!(first, next);
        let fields = super::webkit_counts(next.as_ref());
        assert_eq!(
            fields
                .get("webkit_notifications")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            0
        );
        assert!(fields.get("webkit_fault_media_error_decode").is_none());
        crate::webkit::telemetry::note_webkit_count("notification");
        let fields = super::webkit_counts(next.as_ref());
        assert_eq!(fields["webkit_notifications"], 1);
        crate::webkit::telemetry::set_allowed(false);
    }

    #[test]
    fn the_watch_ended_notice_waits_for_a_window_and_shows_once() {
        let started = start(true);
        started.client.save_fields(Map::from_iter([(
            "watchEndedNotice".to_owned(),
            json!("FB-7"),
        )]));
        let store = ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("watch-notice"),
        );
        assert!(!super::show_watch_notice(&store));
        assert_eq!(
            started.client.saved_text("watchEndedNotice").as_deref(),
            Some("FB-7")
        );
        let window = store
            .dispatch(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://a.example/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        assert!(super::show_watch_notice(&store));
        assert!(!super::show_watch_notice(&store));
        assert_eq!(started.client.saved_text("watchEndedNotice"), None);
        let state = store.snapshot();
        let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
        assert_eq!(toasts.len(), 1);
        assert_eq!(
            toasts[0].message,
            "Sharing is off again\nThe 14 days you shared for FB-7 are over. Thanks for helping fix it."
        );
        assert_eq!(toasts[0].action.as_deref(), Some("openSettings:general"));
    }

    #[test]
    fn a_watch_that_ends_while_a_window_is_focused_shows_its_notice_and_clears_the_settings_row() {
        let started = start(false);
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("watch-focused"),
        ));
        let engine: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = crate::coordinator::AppCoordinator::new(
            store.clone(),
            engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(started.client.data_dir().to_path_buf()),
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        app.start();
        app.pump();
        let window = store
            .dispatch(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://a.example/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        super::follow_watch_changes(&app);
        app.pump();
        started.client.start_watch("FB-33", 14);
        let query = ardia_ui::settings::data::SettingsQuery::SavedInstallId;
        app.refresh_settings_values(vec![query.clone()]);
        let watching = |app: &crate::coordinator::AppCoordinator| {
            app.cached_settings_value(&query)
                .as_ref()
                .and_then(ardia_ui::settings::data::watch_status)
                .is_some()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !watching(&app) && std::time::Instant::now() < deadline {
            app.pump();
            app.poll_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(watching(&app));
        let now = ardia_state::store::now_ms();
        started.client.save_fields(Map::from_iter([
            ("watchUntil".to_owned(), json!(now - 1)),
            ("sharingUntil".to_owned(), json!(now - 1)),
        ]));
        started.client.check_watch(now);
        let toasts = |store: &ardia_state::BrowserStore| {
            store
                .snapshot()
                .window(window.as_str())
                .map_or(0, |w| w.chrome.toasts.len())
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while (toasts(&store) == 0 || watching(&app)) && std::time::Instant::now() < deadline {
            app.pump();
            app.poll_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            toasts(&store),
            1,
            "the ended notice waited for a focus change"
        );
        assert!(!watching(&app), "Settings kept the ended watch's row");
        assert_eq!(started.client.saved_text("watchEndedNotice"), None);
    }

    #[test]
    fn freeze_event_activities_survive_telemetry_sanitization_without_host_masking() {
        for span in ardia_profile::Span::ALL {
            let hang = ardia_profile::Hang {
                at_ns: 1,
                us: 600_000,
                culprit: span.name(),
                ..ardia_profile::Hang::default()
            };
            let raw =
                ardia_profile::report::freeze_event(&hang, std::time::Duration::from_secs(10));
            let clean = ardia_telemetry::sanitize::clean_properties(&raw);
            let expected = ardia_profile::field_name(span.name());
            assert_eq!(
                clean.get("activity").and_then(serde_json::Value::as_str),
                Some(expected.as_str())
            );
        }
        for slot in ardia_profile::FrameSlot::ALL {
            let name = slot.trace_name(ardia_profile::FrameMetric::Frame);
            let hang = ardia_profile::Hang {
                at_ns: 1,
                us: 600_000,
                culprit: name,
                ..ardia_profile::Hang::default()
            };
            let raw =
                ardia_profile::report::freeze_event(&hang, std::time::Duration::from_secs(10));
            let clean = ardia_telemetry::sanitize::clean_properties(&raw);
            let expected = ardia_profile::field_name(name);
            assert_eq!(
                clean.get("activity").and_then(serde_json::Value::as_str),
                Some(expected.as_str())
            );
        }
    }
}

#[cfg(test)]
mod existing_install_tests {
    use super::existing_install_for_daily;

    #[test]
    fn saved_session_without_onboarding_doc_counts_as_existing_install() {
        let dir = tempfile::tempdir().expect("dir");
        assert!(!existing_install_for_daily(dir.path(), false));
        assert!(existing_install_for_daily(dir.path(), true));
        crate::onboarding_doc::mark_completed_for_existing_session(dir.path());
        assert!(existing_install_for_daily(dir.path(), false));
    }
}
