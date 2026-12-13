pub fn install() {
    #[cfg(target_os = "macos")]
    {
        gpui_macos::observe_layout_write_bursts(Some(count_burst));
        gpui_macos::observe_layout_exceptions(Some(
            ardia_telemetry::native_crash::save_layout_exception,
        ));
    }
}

#[cfg(target_os = "macos")]
fn count_burst(writer: gpui_macos::LayoutWriter) {
    if let Some(field) = burst_field(writer.name()) {
        ardia_telemetry::counts::count(field);
    }
}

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

    #[cfg(target_os = "macos")]
    #[test]
    fn every_window_code_writer_has_a_burst_count() {
        for writer in gpui_macos::LayoutWriter::ALL {
            assert!(burst_field(writer.name()).is_some(), "{}", writer.name());
        }
    }

    #[test]
    fn each_writer_counts_under_its_own_field() {
        let mut fields: Vec<&str> = WRITERS.iter().filter_map(|w| burst_field(w)).collect();
        assert_eq!(fields.len(), WRITERS.len());
        fields.sort_unstable();
        fields.dedup();
        assert_eq!(fields.len(), WRITERS.len());
        assert_eq!(burst_field("other"), None);
    }

    #[cfg(target_os = "macos")]
    fn burst_counts(sharing: bool) -> serde_json::Map<String, Value> {
        let _started = crate::telemetry::test_client::start_isolated(sharing);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        for writer in [
            gpui_macos::LayoutWriter::LiquidGlass,
            gpui_macos::LayoutWriter::LiquidGlass,
            gpui_macos::LayoutWriter::PageView,
        ] {
            count_burst(writer);
        }
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_burst_is_counted_by_writer_while_sharing_is_on() {
        let counts = burst_counts(true);
        assert_eq!(
            counts
                .get("layout_write_bursts_glass")
                .and_then(Value::as_u64),
            Some(2),
            "{counts:?}"
        );
        assert_eq!(
            counts
                .get("layout_write_bursts_page")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
        assert!(!counts.contains_key("layout_write_bursts_traffic"));
        assert!(!counts.contains_key("layout_write_bursts_effect"));
        assert!(!counts.contains_key("layout_write_bursts_appearance"));
        assert!(!counts.contains_key("layout_write_bursts_appearance_changes"));
        assert!(!counts.contains_key("layout_write_bursts_callbacks"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn nothing_is_counted_while_sharing_is_off() {
        let counts = burst_counts(false);
        assert!(
            !counts.keys().any(|k| k.starts_with("layout_write_bursts_")),
            "{counts:?}"
        );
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
