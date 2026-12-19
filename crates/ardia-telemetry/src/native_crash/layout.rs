use super::{Client, Consent, NativeFrame, Report, now_ms};
use serde_json::{Value, json};

const LAYOUT_WRITES_PREFIX: &str = "ardia-layout-writes ";
const MAX_LAYOUT_WRITE_DIGITS: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutWrites {
    pub traffic: Option<i64>,
    pub glass: Option<i64>,
    pub effect: Option<i64>,
    pub page: Option<i64>,
    pub appearance: Option<i64>,
    pub appearance_changes: Option<i64>,
    pub callbacks: Option<i64>,
    pub reentrant: Option<i64>,
    pub exception_kind: Option<&'static str>,
    pub last_writer: Option<&'static str>,
    pub dirty_view: Option<&'static str>,
}

fn layout_write_count(digits: &str) -> Option<i64> {
    if digits.is_empty()
        || digits.len() > MAX_LAYOUT_WRITE_DIGITS
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    digits.parse().ok()
}

const LAYOUT_EXCEPTIONS: [&str; 3] = ["layout_loop", "constraints_loop", "reentrant_layout"];

const LAYOUT_DIRTY_VIEWS: [&str; 27] = [
    "liquid_glass",
    "glass_group",
    "glass_content_holder",
    "glass_hosting",
    "glass_group_hosting",
    "theme_widget_hosting",
    "scroll_pocket",
    "web_contents",
    "page_cover",
    "popup_origin_strip",
    "gesture_trail",
    "appkit_swift",
    "visual_effect",
    "backdrop",
    "gpui_view",
    "titlebar",
    "traffic_light",
    "page_container",
    "compositor_superview",
    "swiftui_hosting",
    "render_widget",
    "bridged_content",
    "pip",
    "webkit",
    "appkit_other",
    "other",
    "none",
];

fn allowlisted(value: &str, allowed: &[&'static str]) -> Option<&'static str> {
    allowed.iter().copied().find(|token| *token == value)
}

fn classify_asi_layout_exception(line: &str) -> Option<&'static str> {
    if line.contains("needing another Layout Window pass")
        || line.contains("_postWindowNeedsLayout")
    {
        Some("layout_loop")
    } else if line.contains("needing another Update Constraints")
        || line.contains("_postWindowNeedsUpdateConstraints")
    {
        Some("constraints_loop")
    } else if line.contains("layoutSubtreeIfNeeded on a view which is already being laid out") {
        Some("reentrant_layout")
    } else {
        None
    }
}

pub fn layout_writes_note(body: &Value) -> LayoutWrites {
    let all_lines = body["asi"]
        .as_object()
        .into_iter()
        .flat_map(|asi| asi.values())
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(Value::as_str)
        .flat_map(|message| message.split(['\n', '\r']));
    parse_lines(all_lines)
}

fn parse_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> LayoutWrites {
    let mut writes = LayoutWrites::default();
    for raw in lines {
        if let Some(line) = raw.strip_prefix(LAYOUT_WRITES_PREFIX) {
            for pair in line.split_whitespace() {
                let Some((key, value)) = pair.split_once('=') else {
                    continue;
                };
                match key {
                    "exc" => {
                        writes.exception_kind =
                            allowlisted(value, &LAYOUT_EXCEPTIONS).or(writes.exception_kind);
                    }
                    "writer" => {
                        writes.last_writer = allowlisted(
                            value,
                            &["traffic", "glass", "effect", "page", "appearance"],
                        )
                        .or(writes.last_writer);
                    }
                    "dirty" => {
                        writes.dirty_view =
                            allowlisted(value, &LAYOUT_DIRTY_VIEWS).or(writes.dirty_view);
                    }
                    _ => {
                        let slot = match key {
                            "traffic" => &mut writes.traffic,
                            "glass" => &mut writes.glass,
                            "effect" => &mut writes.effect,
                            "page" => &mut writes.page,
                            "appearance" => &mut writes.appearance,
                            "appearance_changes" => &mut writes.appearance_changes,
                            "callbacks" => &mut writes.callbacks,
                            "reentrant" => &mut writes.reentrant,
                            _ => continue,
                        };
                        if let Some(count) = layout_write_count(value) {
                            *slot = Some(count);
                        }
                    }
                }
            }
        } else if writes.exception_kind.is_none()
            && let Some(kind) = classify_asi_layout_exception(raw)
        {
            writes.exception_kind = Some(kind);
        }
    }
    writes
}

pub(super) fn from_report(body: &Value, exception_frames: &[NativeFrame]) -> LayoutWrites {
    let mut writes = layout_writes_note(body);
    if writes.exception_kind.is_none() {
        writes.exception_kind = body["exceptionReason"]["message"]
            .as_str()
            .and_then(classify_asi_layout_exception)
            .or_else(|| {
                exception_frames
                    .iter()
                    .filter(|frame| frame.image == "AppKit" && !frame.third_party)
                    .filter_map(|frame| frame.symbol.as_deref())
                    .find_map(classify_asi_layout_exception)
            });
    }
    writes
}

const LAYOUT_NOTE_FILE: &str = "telemetry-layout-exception.json";

pub fn save_layout_exception(line: &str) {
    let (Some(client), Some(consent)) = (crate::client(), crate::consent_now()) else {
        return;
    };
    let note = json!({
        "epoch": consent.epoch(),
        "pid": std::process::id(),
        "at": now_ms(),
        "line": line,
    });
    crate::counted(Some(&consent), || {
        client.write_under_profile(|| {
            let _exclusive = client.layout_note_lock.lock();
            let _ = crate::store::write_atomic(
                &client.data_dir().join(LAYOUT_NOTE_FILE),
                note.to_string().as_bytes(),
            );
        });
    });
}

pub(super) fn restore_layout_exception(
    report: &mut Report,
    note: &Value,
    consent: &Consent,
) -> bool {
    if report.process != "browser"
        || report.pid.is_none()
        || report.pid != note["pid"].as_u64()
        || note["epoch"].as_str() != Some(consent.epoch())
        || !note["at"]
            .as_i64()
            .is_some_and(|at| (report.time - at as f64).abs() <= 5_000.)
        || report.exception_frames.is_empty()
    {
        return false;
    }
    let writes = parse_lines(note["line"].as_str().filter(|line| line.len() < 256));
    if writes.exception_kind.is_none()
        || report
            .layout_writes
            .exception_kind
            .is_some_and(|kind| Some(kind) != writes.exception_kind)
    {
        return false;
    }
    if report.layout_writes.dirty_view.is_none() {
        report.layout_writes = writes;
    }
    true
}

pub(super) fn restore(client: &Client, reports: &mut [Report], consent: Option<&Consent>) {
    client.write_under_profile(|| {
        let _exclusive = client.layout_note_lock.lock();
        let path = client.data_dir().join(LAYOUT_NOTE_FILE);
        if let Some(note) = crate::store::read_json(&path)
            && consent.is_none_or(|consent| {
                note["epoch"].as_str() != Some(consent.epoch())
                    || reports
                        .iter_mut()
                        .any(|report| restore_layout_exception(report, &note, consent))
            })
        {
            let _ = std::fs::remove_file(path);
        }
    });
}
