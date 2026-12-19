use crate::platform::layout_write_counts_fields::burst_field;

pub fn install() {
    gpui_macos::observe_layout_write_bursts(Some(count_burst));
    gpui_macos::observe_layout_exceptions(Some(
        ardia_telemetry::native_crash::save_layout_exception,
    ));
}

fn count_burst(writer: gpui_macos::LayoutWriter) {
    if let Some(field) = burst_field(writer.name()) {
        ardia_telemetry::counts::count(field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn every_window_code_writer_has_a_burst_count() {
        for writer in gpui_macos::LayoutWriter::ALL {
            assert!(burst_field(writer.name()).is_some(), "{}", writer.name());
        }
    }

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

    #[test]
    fn nothing_is_counted_while_sharing_is_off() {
        let counts = burst_counts(false);
        assert!(
            !counts.keys().any(|k| k.starts_with("layout_write_bursts_")),
            "{counts:?}"
        );
    }
}
