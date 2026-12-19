pub(crate) fn dispatch_cancel_events<E>(
    responds_to_short_circuit: bool,
    build_cancel: impl FnOnce() -> Option<E>,
    build_teardown: impl FnOnce() -> Option<E>,
    send: impl FnOnce(&E, Option<&E>) -> bool,
    counts_on_success: &[&'static str],
) -> bool {
    let Some(cancel_event) = build_cancel() else {
        ardia_telemetry::counts::count("scroll_phase_cancel_failures");
        return false;
    };
    let teardown_event = if responds_to_short_circuit {
        let Some(event) = build_teardown() else {
            ardia_telemetry::counts::count("scroll_phase_cancel_failures");
            return false;
        };
        Some(event)
    } else {
        None
    };
    if !send(&cancel_event, teardown_event.as_ref()) {
        return false;
    }
    ardia_telemetry::counts::count("scroll_phase_cancellations");
    for name in counts_on_success {
        ardia_telemetry::counts::count(name);
    }
    true
}
