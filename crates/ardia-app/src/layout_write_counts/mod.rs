pub use crate::platform::layout_write_counts::install;

#[cfg(test)]
mod tests {
    use crate::platform::layout_write_counts_fields::burst_field;
    use serde_json::Value;

    const WRITERS: [&str; 7] = [
        "traffic",
        "glass",
        "effect",
        "page",
        "appearance",
        "appearance_changes",
        "callbacks",
    ];

    #[test]
    fn each_writer_counts_under_its_own_field() {
        let mut fields: Vec<&str> = WRITERS.iter().filter_map(|w| burst_field(w)).collect();
        assert_eq!(fields.len(), WRITERS.len());
        fields.sort_unstable();
        fields.dedup();
        assert_eq!(fields.len(), WRITERS.len());
        assert_eq!(burst_field("other"), None);
    }

    #[test]
    fn a_count_is_a_plain_usage_count_with_no_text() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        for writer in WRITERS {
            if let Some(field) = burst_field(writer) {
                ardia_telemetry::counts::count(field);
            }
        }
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        for writer in WRITERS {
            let field = burst_field(writer).expect("a field");
            assert_eq!(
                counts.get(field).and_then(Value::as_u64),
                Some(1),
                "{field}"
            );
        }
    }
}
