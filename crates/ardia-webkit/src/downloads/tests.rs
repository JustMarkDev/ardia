use super::*;

#[test]
fn download_reports_and_names() {
    let value = report_json(
        "wk-download-1",
        "https://a.com/f.zip",
        "f.zip",
        "/tmp/f.zip",
        Phase::Paused,
        5,
        10,
        1.0,
        "application/zip",
        "",
        false,
        None,
        0.0,
    );
    assert_eq!(value["state"], "downloading");
    assert_eq!(value["paused"], true);
    assert_eq!(value["offTheRecord"], false);
    let private = report_json(
        "wk-download-2",
        "https://a.com/g.zip",
        "g.zip",
        "/tmp/g.zip",
        Phase::Paused,
        5,
        10,
        1.0,
        "application/zip",
        "work@private-1",
        true,
        None,
        0.0,
    );
    assert_eq!(
        private["offTheRecord"], true,
        "a private WebKit download says so, so it never lists in a regular window"
    );
    assert!(handles("wk-download-x"));
    let names: Vec<PathBuf> = placed_candidates(std::path::Path::new("/d/a.txt"))
        .take(3)
        .collect();
    assert_eq!(
        names,
        vec![
            PathBuf::from("/d/a.txt"),
            PathBuf::from("/d/a (1).txt"),
            PathBuf::from("/d/a (2).txt")
        ]
    );
    assert_eq!(
        quarantine_url("https://u:p@a.com/x").as_deref(),
        Some("https://a.com/x")
    );
    assert_eq!(quarantine_url("data:text/plain,x"), None);
}

#[test]
fn a_paused_download_without_resume_data_starts_again_from_its_url() {
    assert_eq!(
        resume_source(true, "https://a.com/f.zip"),
        Some(ResumeSource::ResumeData)
    );
    assert_eq!(
        resume_source(false, "https://a.com/f.zip"),
        Some(ResumeSource::Restart("https://a.com/f.zip".into()))
    );
    assert_eq!(resume_source(false, ""), None);
}

#[test]
fn a_late_pause_answer_leaves_a_resumed_download_alone() {
    let resumed = pause_settled(Phase::Running, false, false);
    assert!(!resumed.detach, "the new download stays attached");
    assert!(!resumed.paused && !resumed.resume && !resumed.keeps_resume_data);
    let resuming = pause_settled(Phase::Resuming, false, false);
    assert!(!resuming.detach && !resuming.paused && !resuming.keeps_resume_data);
    let settled_by_failure = pause_settled(Phase::Paused, false, true);
    assert!(
        !settled_by_failure.resume,
        "the failure already ran the queued Resume"
    );
    let normal = pause_settled(Phase::Pausing, true, true);
    assert!(normal.detach && normal.paused && normal.resume && normal.keeps_resume_data);
}

#[test]
fn resume_pressed_while_pausing_waits_for_the_pause() {
    assert_eq!(resume_step(Phase::Paused), ResumeStep::Now);
    assert_eq!(resume_step(Phase::Pausing), ResumeStep::AfterPause);
    assert_eq!(resume_step(Phase::Running), ResumeStep::Ignore);
    assert_eq!(resume_step(Phase::Resuming), ResumeStep::Ignore);
    assert_eq!(resume_step(Phase::Cancelled), ResumeStep::Ignore);
}
