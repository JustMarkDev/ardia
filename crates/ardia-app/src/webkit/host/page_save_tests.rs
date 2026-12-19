use crate::page_actions::{
    SAVE_PAGE_WRITE_FAILED, finish_webkit_page_save,
    tests::{WebkitTelemetryGuard, save_test_app},
};
use crate::webkit::page_file;
use ardia_state::windows::ToastKind;

#[test]
fn webkit_save_page_background_write_failure_notifies_coordinator() {
    use std::sync::mpsc;
    use std::time::Duration;

    use serde_json::Value;

    let _scope = crate::control_scope::ControlScope::isolated();
    let _telemetry = crate::telemetry::test_client::start_isolated(true);
    let _webkit_telemetry = WebkitTelemetryGuard::allow();
    let consent = ardia_telemetry::consent_now();
    let taken = || crate::webkit::telemetry::take_for(consent.as_ref());
    let count_of = |counts: &serde_json::Map<String, Value>, name: &str| {
        counts.get(name).and_then(Value::as_u64).unwrap_or(0)
    };
    let (app, window, tab) = save_test_app("save-page-bg-write-fail");
    let weak = app.weak();
    taken();

    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("missing").join("Page.webarchive");
    let caller = std::thread::current().id();
    let (done_tx, done_rx) = mpsc::channel();
    page_file::write_file_in_background(
        b"archive-bytes".to_vec(),
        missing,
        true,
        Some("https://example.com/".into()),
        Box::new(move |saved| {
            let worker = std::thread::current().id();
            finish_webkit_page_save(&weak, &tab, true, saved);
            let _ = done_tx.send((saved, worker));
        }),
    );

    let (saved, worker) = done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("background write completed");
    assert!(!saved);
    assert_ne!(worker, caller);
    app.pump();

    let counts = taken();
    assert_eq!(count_of(&counts, "webkit_save_page_failures"), 1);
    assert_eq!(count_of(&counts, "webkit_pages_saved"), 0);
    let state = app.store().snapshot();
    let toast = state.windows[&window]
        .chrome
        .toasts
        .back()
        .expect("a write failure toast");
    assert_eq!(toast.kind, ToastKind::Error);
    assert_eq!(toast.message, SAVE_PAGE_WRITE_FAILED);
}
