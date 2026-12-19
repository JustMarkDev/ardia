use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ardia_state::ntp_extras::{self, NtpExtras, NtpExtrasChange};
use ardia_state::persistence::DataDir;
use ardia_state::store::now_ms;
use ardia_state::{ProfileId, ntp_extras::TelemetryChoice};
use parking_lot::Mutex;
use serde_json::{Value, json};

use ardia_telemetry::{AskPlacement, SharingSource};

use crate::coordinator::AppCoordinator;

const SESSION_DOC: &str = "session.json";
const BLOCKED_STATUS: [u64; 2] = [403, 429];
const MAX_SUGGEST_URL: usize = 2048;

struct Store {
    dir: PathBuf,
    extras: Mutex<NtpExtras>,
    retired_release_notes: AtomicBool,
    telemetry_updated: AtomicBool,
    check_in_dismissed: AtomicBool,
}

impl Store {
    fn new(dir: PathBuf, extras: NtpExtras) -> Self {
        Self {
            dir,
            extras: Mutex::new(extras),
            retired_release_notes: AtomicBool::new(false),
            telemetry_updated: AtomicBool::new(false),
            check_in_dismissed: AtomicBool::new(false),
        }
    }

    fn refresh_from_preload(&self, fresh: NtpExtras) {
        let mut extras = self.extras.lock();
        extras.existing_user = fresh.existing_user;
        if !self.check_in_dismissed.load(Ordering::Acquire) {
            extras.check_in = fresh.check_in;
        }
        if !self.telemetry_updated.load(Ordering::Acquire) {
            extras.telemetry = fresh.telemetry;
        }
        if !self.retired_release_notes.load(Ordering::Acquire) {
            extras.release_notes = fresh.release_notes;
        }
    }
}

static STORE: OnceLock<Store> = OnceLock::new();
static NEXT_SUGGEST: AtomicU64 = AtomicU64::new(1);

fn initial_extras_for_dir(dir: &Path, version: &str) -> NtpExtras {
    let data = DataDir::new(dir);
    let has_session = dir.join(SESSION_DOC).exists();
    let mut extras = ntp_extras::inspect_ntp_extras(&data, version, has_session, now_ms()).extras;
    let onboarding_missing = data
        .path(ardia_state::persistence::documents::ONBOARDING)
        .is_ok_and(|path| {
            matches!(
                std::fs::metadata(path),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound
            )
        });
    if onboarding_missing && has_session {
        extras.existing_user = true;
    }
    extras
}

fn store(dir: &Path) -> &'static Store {
    STORE.get_or_init(|| {
        let version = crate::cli::current_app_version();
        Store::new(dir.to_path_buf(), initial_extras_for_dir(dir, &version))
    })
}

pub fn inspect_release_notes_for_launch(
    dir: &Path,
    version: &str,
    has_saved_session: bool,
) -> ntp_extras::InspectedReleaseNotes {
    ntp_extras::inspect_release_notes(&DataDir::new(dir), version, has_saved_session, now_ms())
}

fn is_release_notes_retired(dir: &Path) -> bool {
    STORE
        .get()
        .is_some_and(|s| s.dir == dir && s.retired_release_notes.load(Ordering::Acquire))
}

pub fn save_release_notes_for_launch(dir: &Path, doc: &ntp_extras::ReleaseNotesDoc) -> bool {
    let mut doc = doc.clone();
    if is_release_notes_retired(dir) {
        doc.pending = None;
    }
    ntp_extras::save_release_notes(&DataDir::new(dir), &doc)
}

pub fn preload_from_release_notes(dir: &Path, release_notes: &ntp_extras::ReleaseNotesDoc) {
    let fresh =
        ntp_extras::ntp_extras_with_release_notes(&DataDir::new(dir), release_notes, now_ms());
    if STORE.set(Store::new(dir.to_path_buf(), fresh)).is_err()
        && let Some(existing) = STORE.get()
        && existing.dir == dir
    {
        existing.refresh_from_preload(fresh);
    }
}

pub fn extras(dir: &Path) -> NtpExtras {
    *store(dir).extras.lock()
}

pub fn change(dir: &Path, change: NtpExtrasChange) {
    let shown = store(dir);
    match change {
        NtpExtrasChange::CheckInFeedback | NtpExtrasChange::CheckInDismissed => {
            shown.check_in_dismissed.store(true, Ordering::Release);
        }
        NtpExtrasChange::TelemetryShare
        | NtpExtrasChange::TelemetryNotNow
        | NtpExtrasChange::TelemetryAskDismissed => {
            shown.telemetry_updated.store(true, Ordering::Release);
        }
        NtpExtrasChange::ReleaseNotesRetired => {
            shown.retired_release_notes.store(true, Ordering::Release);
        }
    }
    shown.extras.lock().apply(change);
    let handled = match change {
        NtpExtrasChange::TelemetryShare => {
            crate::telemetry::set_sharing(&shown.dir, true, SharingSource::Ask, None)
        }
        NtpExtrasChange::TelemetryNotNow => {
            crate::telemetry::set_sharing(&shown.dir, false, SharingSource::Ask, None)
        }
        NtpExtrasChange::TelemetryAskDismissed => crate::telemetry::dismiss_ask(&shown.dir),
        _ => false,
    };
    if handled {
        return;
    }
    let folder = shown.dir.clone();
    let version = crate::cli::current_app_version();
    std::thread::spawn(move || {
        ntp_extras::persist_change(&DataDir::new(&folder), change, now_ms(), &version, || {
            uuid::Uuid::new_v4().to_string()
        });
    });
}

pub fn sharing(dir: &Path) -> bool {
    extras(dir).telemetry.sharing
}

pub fn set_sharing(dir: &Path, on: bool, source: SharingSource, placement: Option<AskPlacement>) {
    let shown = store(dir);
    shown.telemetry_updated.store(true, Ordering::Release);
    {
        let mut extras = shown.extras.lock();
        extras.telemetry = TelemetryChoice {
            sharing: on,
            decided: true,
            ask_done: true,
        };
    }
    if crate::telemetry::set_sharing(&shown.dir, on, source, placement) {
        return;
    }
    let folder = shown.dir.clone();
    let version = crate::cli::current_app_version();
    std::thread::spawn(move || {
        ntp_extras::set_sharing(&DataDir::new(&folder), on, now_ms(), &version, || {
            uuid::Uuid::new_v4().to_string()
        });
    });
}

pub fn suggestion_body(reply: &Value) -> Option<String> {
    let status = reply.get("status").and_then(Value::as_u64)?;
    if reply.get("stopped").and_then(Value::as_bool) == Some(true)
        || status != 200
        || BLOCKED_STATUS.contains(&status)
    {
        return None;
    }
    reply
        .get("body")
        .and_then(Value::as_str)
        .filter(|body| !body.is_empty())
        .map(str::to_owned)
}

pub fn suggest_url_allowed(url: &str) -> bool {
    url.len() <= MAX_SUGGEST_URL && (url.starts_with("https://") || url.starts_with("http://"))
}

impl AppCoordinator {
    pub fn fetch_search_suggestions(
        &self,
        profile: &ProfileId,
        url: String,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        let (mut answer, reply) = futures::channel::oneshot::channel();
        if !suggest_url_allowed(&url) {
            let _ = answer.send(None);
            return reply;
        }
        let Some(engine) = self.engine() else {
            let _ = answer.send(None);
            return reply;
        };
        let Some(folder) = self.service_profile_dir(profile) else {
            let _ = self.resolve_profile(profile);
            let _ = answer.send(None);
            return reply;
        };
        let engine_profile = self.engine_profile(profile);
        let profile = profile.clone();
        let me = self.weak();
        let id = NEXT_SUGGEST.fetch_add(1, Ordering::Relaxed);
        let call = engine.call_service(
            "ac_search_suggest",
            &folder,
            &json!({ "url": url, "id": id }).to_string(),
        );
        let consent = crate::counted::token();
        self.spawn(async move {
            let finished = {
                let dropped = answer.cancellation();
                match futures::future::select(Box::pin(dropped), Box::pin(call)).await {
                    futures::future::Either::Left(_) => None,
                    futures::future::Either::Right((reply, _)) => Some(reply),
                }
            };
            let Some(reply) = finished else {
                drop(engine.call_service(
                    "ac_search_suggest_stop",
                    &folder,
                    &json!({ "id": id }).to_string(),
                ));
                ardia_telemetry::counts::add_for(consent.as_ref(), "search_suggest_stops", 1);
                return;
            };
            let reply = match reply {
                Ok(reply) => Some(reply),
                Err(problem) => {
                    if let (Some(me), Some(engine_profile)) = (me.upgrade(), engine_profile)
                        && (matches!(
                            problem,
                            ardia_engine::EngineError::UnknownProfile(id) if id == engine_profile
                        ) || crate::reconcile::engine_profile_gone(
                            engine.as_ref(),
                            engine_profile,
                        ))
                    {
                        me.recover_stale_engine_profile(engine_profile, &profile);
                        let _ = me.resolve_profile(&profile);
                    }
                    None
                }
            };
            if let Some(status) = reply
                .as_ref()
                .filter(|r| r.get("stopped").and_then(Value::as_bool) != Some(true))
                .and_then(|r| r.get("status").and_then(Value::as_u64))
            {
                crate::telemetry_events::note_search_suggest(
                    crate::telemetry_events::suggest_outcome(
                        status,
                        BLOCKED_STATUS.contains(&status),
                    ),
                    consent.as_ref(),
                );
            }
            let body = reply.as_ref().and_then(suggestion_body);
            let _ = answer.send(body);
        });
        reply
    }
}

pub use crate::native_ui::platform::start_dictation;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ok_replies_with_a_body_become_suggestions() {
        assert_eq!(
            suggestion_body(&json!({ "status": 200, "body": "[\"a\",[\"ab\"]]" })).as_deref(),
            Some("[\"a\",[\"ab\"]]")
        );
        assert_eq!(
            suggestion_body(&json!({ "status": 429, "body": "x" })),
            None
        );
        assert_eq!(suggestion_body(&json!({ "status": 200, "body": "" })), None);
        assert_eq!(
            suggestion_body(&json!({ "status": 200, "body": "x", "stopped": true })),
            None
        );
        assert!(suggest_url_allowed("https://suggest.example/?q=a"));
        assert!(!suggest_url_allowed("file:///etc/passwd"));
    }

    #[test]
    fn launch_version_inspection_tracks_bundle_version_without_touching_global_store() {
        let dir = tempfile::tempdir().expect("dir");
        let data = DataDir::new(dir.path());
        assert!(ntp_extras::save_release_notes(
            &data,
            &ntp_extras::ReleaseNotesDoc {
                last_version: env!("CARGO_PKG_VERSION").to_owned(),
                pending: None,
                version_tracked: false,
            },
        ));
        let first = inspect_release_notes_for_launch(dir.path(), "0.2.50-nightly.4", true);
        assert!(first.updated);
        assert!(first.needs_save);
        assert!(ntp_extras::save_release_notes(&data, &first.doc));
        assert_eq!(
            ntp_extras::load_release_notes(&data)
                .map(|doc| (doc.last_version, doc.version_tracked)),
            Some(("0.2.50-nightly.4".into(), true))
        );
        let same = inspect_release_notes_for_launch(dir.path(), "0.2.50-nightly.4", true);
        assert!(!same.updated);
        let next = inspect_release_notes_for_launch(dir.path(), "0.2.50-nightly.5", true);
        assert!(next.updated);
        assert!(ntp_extras::save_release_notes(&data, &next.doc));
        assert_eq!(
            ntp_extras::load_release_notes(&data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.5".into())
        );
        assert!(
            STORE.get().is_none_or(|store| store.dir != dir.path()),
            "isolated test inspection never binds the process-wide store to a temporary folder"
        );
    }

    #[test]
    fn store_preload_refreshes_existing_user_without_clobbering_retired_release_notes() {
        let dir = tempfile::tempdir().expect("dir");
        let store = Store::new(
            dir.path().to_path_buf(),
            NtpExtras {
                check_in: false,
                telemetry: TelemetryChoice::default(),
                existing_user: false,
                release_notes: ntp_extras::notes_for("1.0"),
            },
        );
        store.retired_release_notes.store(true, Ordering::Release);
        store
            .extras
            .lock()
            .apply(NtpExtrasChange::ReleaseNotesRetired);
        store.refresh_from_preload(NtpExtras {
            check_in: true,
            telemetry: TelemetryChoice {
                sharing: true,
                decided: true,
                ask_done: true,
            },
            existing_user: true,
            release_notes: ntp_extras::notes_for("1.0"),
        });
        let updated = *store.extras.lock();
        assert!(updated.existing_user);
        assert!(updated.check_in);
        assert!(updated.telemetry.sharing);
        assert!(updated.release_notes.is_none());
    }

    #[test]
    fn incomplete_onboarding_with_saved_session_never_marks_existing_user_while_missing_doc_does() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join(SESSION_DOC), "{}").expect("session");
        assert!(initial_extras_for_dir(dir.path(), "0.2.50-nightly.3").existing_user);

        std::fs::write(
            dir.path().join("onboarding.json"),
            r#"{"version":1,"completed":false,"step":"import"}"#,
        )
        .expect("incomplete onboarding");
        let incomplete = initial_extras_for_dir(dir.path(), "0.2.50-nightly.3");
        assert!(!incomplete.existing_user);
        assert!(!incomplete.telemetry_ask_due(false, false));

        let store = Store::new(
            dir.path().to_path_buf(),
            NtpExtras {
                existing_user: true,
                ..incomplete
            },
        );
        store.refresh_from_preload(incomplete);
        assert!(!store.extras.lock().existing_user);

        std::fs::write(
            dir.path().join("onboarding.json"),
            r#"{"version":99,"completed":false}"#,
        )
        .expect("newer onboarding");
        let newer = initial_extras_for_dir(dir.path(), "0.2.50-nightly.3");
        assert!(!newer.existing_user);
        assert!(!newer.telemetry_ask_due(false, false));
    }

    #[test]
    fn search_suggestions_service_error_does_not_evict_live_profile() {
        use ardia_engine::EngineError;
        let world = crate::tab_lifecycle::tests::World::new(1);
        let profile = ProfileId::default_profile();
        let engine_profile = world
            .app
            .engine_profile(&profile)
            .expect("default profile loaded");
        world
            .engine
            .set_service_handler("ac_search_suggest", |_, _| {
                Err(EngineError::failed("suggestion service not loaded"))
            });

        let reply = world
            .app
            .fetch_search_suggestions(&profile, "https://suggest.example/?q=ardia".into());
        world.pump();
        let answer = futures::executor::block_on(reply);

        assert_eq!(answer, Ok(None));
        assert_eq!(world.app.engine_profile(&profile), Some(engine_profile));
        assert!(
            !world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .contains_key(&profile)
        );
    }
}
