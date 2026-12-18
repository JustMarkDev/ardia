#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

pub use platform::install;

#[cfg(any(target_os = "macos", test))]
fn burst_field(writer: &str) -> Option<&'static str> {
    match writer {
        "traffic" => Some("layout_write_bursts_traffic"),
        "glass" => Some("layout_write_bursts_glass"),
        "effect" => Some("layout_write_bursts_effect"),
        "page" => Some("layout_write_bursts_page"),
        "appearance" => Some("layout_write_bursts_appearance"),
        "appearance_changes" => Some("layout_write_bursts_appearance_changes"),
        "callbacks" => Some("layout_write_bursts_callbacks"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
