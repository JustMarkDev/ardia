use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ardia_state::ntp_extras::{self, NtpExtras, NtpExtrasChange};
use ardia_state::omnibox::SuggestRequest;
use ardia_state::omnibox::suggest_pace::{Turn, refused};
use ardia_state::persistence::DataDir;
use ardia_state::store::now_ms;
use ardia_state::{ProfileId, ntp_extras::TelemetryChoice};
use parking_lot::Mutex;
use serde_json::{Value, json};

use ardia_telemetry::{AskPlacement, SharingSource};

use crate::coordinator::AppCoordinator;

const SESSION_DOC: &str = "session.json";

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
    if reply.get("stopped").and_then(Value::as_bool) == Some(true) || status != 200 {
        return None;
    }
    reply
        .get("body")
        .and_then(Value::as_str)
        .filter(|body| !body.is_empty())
        .map(str::to_owned)
}

impl AppCoordinator {
    pub fn fetch_search_suggestions(
        &self,
        profile: &ProfileId,
        request: SuggestRequest,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        let (mut answer, reply) = futures::channel::oneshot::channel();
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
        let consent = crate::counted::token();
        let (pacer, clock) = (self.suggest_pacer.clone(), self.clock());
        self.spawn(async move {
            loop {
                let turn = pacer.lock().turn(request.url(), clock.now());
                let due = match turn {
                    Turn::Now => break,
                    Turn::At(due) => due,
                    Turn::Resting => {
                        crate::telemetry_events::note_search_suggest(
                            crate::telemetry_events::SuggestOutcome::Throttled,
                            consent.as_ref(),
                        );
                        let _ = answer.send(None);
                        return;
                    }
                };
                let rested = Box::pin(clock.sleep_until("search-suggest-gap", due));
                let dropped = Box::pin(answer.cancellation());
                if !matches!(
                    futures::future::select(dropped, rested).await,
                    futures::future::Either::Right((Ok(()), _))
                ) {
                    return;
                }
            }
            let id = NEXT_SUGGEST.fetch_add(1, Ordering::Relaxed);
            let call = engine.call_service(
                "ac_search_suggest",
                &folder,
                &json!({ "url": request.url(), "id": id }).to_string(),
            );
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
            let settled = reply
                .as_ref()
                .filter(|r| r.get("stopped").and_then(Value::as_bool) != Some(true));
            if let Some(status) = settled.and_then(|r| r.get("status").and_then(Value::as_u64)) {
                let net_error = settled
                    .and_then(|r| r.get("netError").and_then(Value::as_i64))
                    .unwrap_or(0);
                pacer.lock().answered(request.url(), status, clock.now());
                crate::telemetry_events::note_search_suggest(
                    crate::telemetry_events::suggest_outcome(status, net_error, refused(status)),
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

        let reply = world.app.fetch_search_suggestions(
            &profile,
            ardia_state::omnibox::built_in_engines()[0]
                .suggest_request("ardia")
                .expect("a request"),
        );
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

    const GOOGLE: usize = 0;
    const BING: usize = 1;

    struct SuggestRun {
        world: crate::tab_lifecycle::tests::World,
        status: std::sync::Arc<AtomicU64>,
        sent: std::sync::Arc<Mutex<Vec<String>>>,
        passed: std::sync::Arc<AtomicU64>,
    }

    impl SuggestRun {
        fn new() -> Self {
            let world = crate::tab_lifecycle::tests::World::new(1);
            let start = std::time::Instant::now();
            let passed = std::sync::Arc::new(AtomicU64::new(0));
            let reading = passed.clone();
            world.app.set_clock(move || {
                start + std::time::Duration::from_millis(reading.load(Ordering::Relaxed))
            });
            let status = std::sync::Arc::new(AtomicU64::new(200));
            let sent = std::sync::Arc::new(Mutex::new(Vec::new()));
            let (answered, asked) = (status.clone(), sent.clone());
            world
                .engine
                .set_service_handler("ac_search_suggest", move |_, request| {
                    let url = request["url"].as_str().unwrap_or_default();
                    let (host, typed) = (url.split('/').nth(2), url.rsplit('=').next());
                    asked.lock().push(format!(
                        "{} {}",
                        host.unwrap_or_default(),
                        typed.unwrap_or_default()
                    ));
                    Ok(json!({ "status": answered.load(Ordering::Relaxed), "body": "[\"a\", []]" }))
                });
            Self {
                world,
                status,
                sent,
                passed,
            }
        }

        fn ask(
            &self,
            engine: usize,
            typed: &str,
        ) -> futures::channel::oneshot::Receiver<Option<String>> {
            let request = ardia_state::omnibox::built_in_engines()[engine]
                .suggest_request(typed)
                .expect("a request");
            let reply = self
                .world
                .app
                .fetch_search_suggestions(&ProfileId::default_profile(), request);
            self.world.pump();
            reply
        }

        fn wait(&self, ms: u64) {
            self.passed.fetch_add(ms, Ordering::Relaxed);
            self.world.app.clock().moved();
            self.world.app.poll_parked();
            self.world.pump();
        }

        fn sent(&self) -> Vec<String> {
            std::mem::take(&mut self.sent.lock())
        }
    }

    #[test]
    fn requests_to_one_engine_keep_apart_and_a_dropped_one_is_never_sent() {
        let run = SuggestRun::new();
        let mut first = run.ask(GOOGLE, "w");
        assert!(matches!(first.try_recv(), Ok(Some(Some(_)))));
        for typed in ["we", "wea", "weat"] {
            drop(run.ask(GOOGLE, typed));
            run.wait(60);
        }
        let mut last = run.ask(GOOGLE, "weath");
        let _other = run.ask(BING, "weath");
        assert_eq!(run.sent(), ["www.google.com w", "api.bing.com weath"]);
        run.wait(250);
        assert_eq!(run.sent(), ["www.google.com weath"]);
        assert!(matches!(last.try_recv(), Ok(Some(Some(_)))));
    }

    #[test]
    fn an_engine_that_refuses_is_left_alone_for_longer_each_time() {
        let run = SuggestRun::new();
        for (status, rest) in [(429, 30_000), (403, 60_000), (429, 120_000)] {
            run.status.store(status, Ordering::Relaxed);
            let _refused = run.ask(GOOGLE, "a");
            assert_eq!(run.sent().len(), 1, "asked once the rest is over");
            run.wait(rest - 1);
            let mut held = run.ask(GOOGLE, "ab");
            assert!(run.sent().is_empty(), "sent during a {rest} ms rest");
            assert_eq!(held.try_recv(), Ok(Some(None)));
            let _other = run.ask(BING, "ab");
            assert_eq!(run.sent().len(), 1, "another engine is still asked");
            run.wait(1);
        }
        run.wait(120_000);
        run.status.store(200, Ordering::Relaxed);
        let _answered = run.ask(GOOGLE, "a");
        run.wait(1_000);
        let _next = run.ask(GOOGLE, "ab");
        assert_eq!(run.sent().len(), 2, "an answer ends the rest");
    }
}
