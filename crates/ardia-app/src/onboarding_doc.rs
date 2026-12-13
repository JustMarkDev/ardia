use std::path::Path;

use ardia_state::persistence::DataDir;
use ardia_state::persistence::documents::{self, Onboarding};
use ardia_state::store::now_ms;
use ardia_ui::OnboardingRecord;
use ardia_ui::onboarding::flow::SetupMode;

pub fn read(dir: &Path) -> Option<OnboardingRecord> {
    let doc = documents::load_onboarding(&DataDir::new(dir))?;
    Some(OnboardingRecord {
        completed: doc.completed(),
        mode: if doc
            .extra
            .get("customSetup")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            SetupMode::Custom
        } else {
            SetupMode::Quick
        },
        step: doc.step,
        source: doc.source,
        preset: doc.preset,
    })
}

fn merge_record(doc: &mut Onboarding, record: &OnboardingRecord, now: i64) {
    if doc.started_at.is_none() {
        doc.started_at = Some(now);
    }
    if record.completed {
        doc.completed_at = Some(now);
    }
    if record.step.is_some() {
        doc.extra.insert(
            "customSetup".into(),
            serde_json::json!(record.mode == SetupMode::Custom),
        );
        doc.step.clone_from(&record.step);
    }
    doc.source.clone_from(&record.source);
    if record.preset.is_some() {
        doc.preset.clone_from(&record.preset);
    }
}

pub fn write(dir: &Path, record: &OnboardingRecord) {
    let data = DataDir::new(dir);
    if let Err(problem) = documents::update_onboarding(&data, |doc| {
        merge_record(doc, record, now_ms());
    }) {
        log::warn!("couldn't save onboarding progress: {problem}");
    }
}

pub fn intro_music_muted(dir: &Path) -> bool {
    documents::load_onboarding(&DataDir::new(dir))
        .and_then(|doc| {
            doc.extra
                .get("introMusicMuted")
                .and_then(serde_json::Value::as_bool)
        })
        .unwrap_or(false)
}

pub fn save_intro_music_muted(dir: &Path, muted: bool) {
    let data = DataDir::new(dir);
    if let Err(problem) = documents::update_onboarding(&data, |doc| {
        doc.extra
            .insert("introMusicMuted".into(), serde_json::json!(muted));
    }) {
        log::warn!("couldn't save the intro music choice: {problem}");
    }
}

pub fn record_trial(dir: &Path, now: i64) {
    let data = DataDir::new(dir);
    if let Err(problem) = documents::update_onboarding(&data, |doc| {
        doc.extra.insert(
            ardia_state::ntp_extras::TRIAL_FIELD.into(),
            serde_json::json!(now),
        );
    }) {
        log::warn!("couldn't record the default browser trial: {problem}");
    }
}

pub fn mark_completed_for_existing_session(dir: &Path) {
    write(
        dir,
        &OnboardingRecord {
            completed: true,
            ..OnboardingRecord::default()
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_check_in_writes_wait_for_a_trial_and_preserve_all_fields() {
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let wait = Duration::from_secs(5);
        let (reached, resume) = ardia_state::persistence::pause_next_rename_in(&root);
        let trial = std::thread::spawn({
            let root = root.clone();
            move || record_trial(&root, 42)
        });
        reached
            .recv_timeout(wait)
            .expect("trial loaded the document");
        let (starting, started) = std::sync::mpsc::channel();
        let (finished, done) = std::sync::mpsc::channel();
        let onboarding = std::thread::spawn({
            let root = root.clone();
            move || {
                starting.send(()).unwrap();
                mark_completed_for_existing_session(&root);
                assert!(ardia_state::ntp_extras::record_check_in_done(
                    &DataDir::new(root),
                    70,
                ));
                finished.send(()).unwrap();
            }
        });
        started.recv_timeout(wait).unwrap();
        let completed_while_trial_was_pending = done.recv_timeout(Duration::from_millis(250));
        resume.send(()).unwrap();
        trial.join().unwrap();
        onboarding.join().unwrap();

        assert_eq!(
            completed_while_trial_was_pending,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        );
        let check_in = ardia_state::ntp_extras::load_check_in(&DataDir::new(root));
        assert!(check_in.onboarding_completed);
        assert_eq!(check_in.trial_started, Some(42));
        assert_eq!(check_in.done, Some(70));
    }

    #[test]
    fn the_trial_keeps_the_old_key_beside_progress() {
        let dir = tempfile::tempdir().expect("dir");
        write(
            dir.path(),
            &OnboardingRecord {
                step: Some("home".into()),
                ..OnboardingRecord::default()
            },
        );
        record_trial(dir.path(), 42);
        let doc = documents::load_onboarding(&DataDir::new(dir.path())).expect("doc");
        assert_eq!(
            doc.extra.get("defaultBrowserTrialStartedAt"),
            Some(&serde_json::json!(42))
        );
        assert_eq!(doc.step.as_deref(), Some("home"));
    }

    #[test]
    fn progress_keeps_the_start_and_completion_sets_the_time() {
        let mut saved = Onboarding::default();
        merge_record(
            &mut saved,
            &OnboardingRecord {
                step: Some("layout".into()),
                source: Some("arc".into()),
                preset: Some("arc".into()),
                ..OnboardingRecord::default()
            },
            10,
        );
        assert_eq!(saved.started_at, Some(10));
        assert_eq!(saved.completed_at, None);
        assert_eq!(saved.step.as_deref(), Some("layout"));
        merge_record(
            &mut saved,
            &OnboardingRecord {
                completed: true,
                source: Some("arc".into()),
                ..OnboardingRecord::default()
            },
            20,
        );
        assert_eq!(saved.started_at, Some(10));
        assert_eq!(saved.completed_at, Some(20));
        assert_eq!(saved.step.as_deref(), Some("layout"));
        assert_eq!(saved.preset.as_deref(), Some("arc"));
    }

    #[test]
    fn records_round_trip_through_the_document() {
        let dir = std::env::temp_dir().join(format!("ardia-onboarding-doc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        assert_eq!(read(&dir), None);
        write(
            &dir,
            &OnboardingRecord {
                step: Some("tabs".into()),
                mode: SetupMode::Custom,
                source: Some("chrome".into()),
                preset: Some("chrome".into()),
                ..OnboardingRecord::default()
            },
        );
        let saved = read(&dir).expect("saved");
        assert!(!saved.completed);
        assert_eq!(saved.mode, SetupMode::Custom);
        assert_eq!(saved.step.as_deref(), Some("tabs"));
        mark_completed_for_existing_session(&dir);
        assert!(read(&dir).expect("saved").completed);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
