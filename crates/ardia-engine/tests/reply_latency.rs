use ardia_engine::reply::{Completion, CompletionStatus, PendingRequests};

#[test]
fn only_finished_engine_requests_record_latency() {
    let requests = PendingRequests::new();
    let samples =
        || ardia_profile::report::totals().spans[ardia_profile::Span::EngineReply as usize].count;
    let before = samples();
    let cancelled =
        requests.register(|reply| assert_eq!(reply.status, CompletionStatus::Cancelled));
    assert!(requests.cancel(cancelled));
    let native = requests.register(|reply| assert_eq!(reply.status, CompletionStatus::Cancelled));
    assert!(requests.complete(
        native,
        Completion {
            status: CompletionStatus::Cancelled,
            ..Completion::default()
        }
    ));
    assert_eq!(samples(), before);
    let completed = requests.register(|reply| assert_eq!(reply.status, CompletionStatus::Ok));
    assert!(requests.complete(completed, Completion::default()));
    assert_eq!(samples(), before + u64::from(ardia_profile::ENABLED));
}
