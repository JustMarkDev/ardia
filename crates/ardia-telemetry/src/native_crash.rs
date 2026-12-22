pub mod dump_folder;
mod dump_scan;
mod layout;
pub mod minidump;
mod runs;
mod sending;

pub use dump_scan::{report_new_dumps, trust_dumps_from_now_on};
pub use layout::{LayoutWrites, layout_writes_note, save_layout_exception};
pub use runs::{Ran, note_run, note_still_running};
pub use sending::report_new;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::client::{CaptureOptions, Client};
use crate::consent::Consent;
use crate::ids::now_ms;

pub const PER_PROCESS_KIND: usize = 5;
pub const MAX_FRAMES: usize = 64;
pub const MAX_IMAGES: usize = 24;
pub const MAX_POSTED_FRAMES: usize = 17;
const NEAREST_EXPORT_DISTANCE: i64 = 0x4000;
const MAX_CODE: u64 = 0xffff_ffff;
const NULL_PAGE_END: u64 = 0x10_0000;
const MAX_REPORT_BYTES: u64 = 8 * 1_048_576;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Owner {
    pub executable: String,
    pub bundle: String,
    pub bundle_id: String,
    pub executable_uuid: Option<String>,
    pub helpers: Vec<(String, Option<String>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NativeFrame {
    pub image: String,
    pub symbol: Option<String>,
    pub symbol_offset: Option<i64>,
    pub offset: Option<i64>,
    pub third_party: bool,
}

pub const THIRD_PARTY_IMAGE: &str = "third party";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub file_name: String,
    pub pid: Option<u64>,
    pub parent: Option<u64>,
    pub launched: Option<f64>,
    pub time: f64,
    pub file_time: f64,
    pub process: String,
    pub frames: Vec<NativeFrame>,
    pub exception_frames: Vec<NativeFrame>,
    pub images: Vec<(String, String)>,
    pub exception_name: Option<String>,
    pub exception_subtype: Option<String>,
    pub exception_type: Option<String>,
    pub signal: Option<String>,
    pub app_version: Option<String>,
    pub build: Option<String>,
    pub engine_version: Option<String>,
    pub termination_namespace: Option<String>,
    pub termination_indicator: Option<String>,
    pub termination_code: Option<i64>,
    pub exception_codes: Option<String>,
    pub crashed_thread: Option<String>,
    pub crashed_queue: Option<String>,
    pub uptime_seconds: Option<i64>,
    pub vm_writable_mb: Option<i64>,
    pub fatal_at: Option<String>,
    pub posted_from: Option<String>,
    pub posted_frames: Vec<NativeFrame>,
    pub stalled_frames: Option<Vec<NativeFrame>>,
    pub layout_writes: LayoutWrites,
}

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| {
        Regex::new(pattern).unwrap_or_else(|_| Regex::new("$^").expect("empty pattern"))
    })
}

macro_rules! pattern {
    ($name:ident, $text:expr) => {
        fn $name() -> &'static Regex {
            static CELL: OnceLock<Regex> = OnceLock::new();
            regex(&CELL, $text)
        }
    };
}

pattern!(
    our_images,
    r"^(Ardia|ArdiaCore|ArdiaShell|Chromium Framework|Expo|ExpoModulesCore|React|hermes|RCT|Sparkle|ardia$|chrome$|chrome_crashpad_handler$|chrome(?:[_ ]elf)?\.dll$|libardia[_ ]app\.so$|lib(?:EGL|GLESv2|vk_swiftshader|vulkan|qt5_shim|qt6_shim)\.so)"
);
pattern!(
    system_path,
    r"^/(?:System/(?:Library|iOSSupport|DriverKit|Cryptexes)/|System/Volumes/Preboot/Cryptexes/|usr/lib/|usr/lib64/|usr/libexec/|Library/Apple/|lib/|lib64/)"
);
pattern!(
    linux_system_library,
    r"^(?:linux-(?:vdso|gate)|ld-linux[a-z0-9_-]*|lib(?:c|m|dl|rt|pthread|util|resolv|gcc_s|stdc\+\+|glib-2|gobject-2|gio-2|gmodule-2|gtk-[34]|gdk-3|gdk_pixbuf-2|cairo|pango[a-z0-9-]*|harfbuzz|fontconfig|freetype|dbus-1|atk[a-z0-9-]*|atspi|nss3|nssutil3|nspr4|smime3|softokn3|freebl3|X[A-Za-z0-9-]*|xcb[a-z0-9-]*|xkbcommon[a-z0-9-]*|wayland-[a-z]+|drm[a-z_]*|gbm|GL[A-Za-z0-9]*|EGL[A-Za-z0-9_]*|vulkan[a-z0-9_]*|gallium[a-z0-9.-]*|nvidia-[a-z0-9-]+|asound|pulse[a-z-]*|pipewire-[0-9.]+|udev|systemd|cups|expat|z|ffi))[.-][a-zA-Z0-9.+-]*$"
);
pattern!(
    stripped_export,
    r"^(?:ArdiaCoreMain|ChromeMain|ChromeWebAppShortcutCopierMain|ac_[a-z0-9_]+)$"
);
pattern!(
    image_id,
    r"^(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9a-f]{40})$"
);
pattern!(system_name, r"^[A-Z][A-Z0-9_ ()]{1,40}$");
pattern!(exception_name, r"^[A-Z]{2,4}[A-Z][a-z][A-Za-z0-9]{1,60}$");
pattern!(subtype, r"^[A-Z][A-Z0-9_]{2,40}$");
pattern!(thrown_name, r"^[A-Z][A-Za-z0-9_]{2,63}$");
pattern!(
    uncaught_name,
    r"uncaught exception '([A-Za-z0-9_]{1,64})[':]"
);
pattern!(
    exception_codes,
    r"^0x([0-9a-f]{1,16})(?:, 0x([0-9a-f]{1,16})(?:, 0x[0-9a-f]{1,16}){0,2})?$"
);
pattern!(path_like, r"\S*/\S*");
pattern!(quoted, r#""[^"]*""#);
pattern!(version, r"^\d+\.\d+\.\d+(?:-[a-z]+\.\d+)?$");
pattern!(build, r"^[A-Za-z0-9_.-]{1,32}$");
pattern!(engine_version, r"^[0-9]+(?:\.[0-9]+){1,3}$");
pattern!(exact_image_name, r"^[A-Za-z0-9][A-Za-z0-9_ .+%-]{0,63}$");
pattern!(
    posted_from_line,
    r"^ardia-posted-from (\S{1,160}) (\S+)(?:\s+(.*))?$"
);
pattern!(
    posted_frame,
    r"^([A-Za-z0-9_.%-]{1,192})\+0x([0-9a-f]{1,16})$"
);

const FATAL_PREFIX: &str = "ardia-fatal ";
const TASK_TRACE_PREFIX: &str = "ardia-task-trace";

fn percent_decoded(encoded: &str) -> Option<String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = encoded.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn parsed_posted_frames(text: &str) -> Vec<NativeFrame> {
    text.split(' ')
        .filter_map(|word| {
            let caps = posted_frame().captures(word)?;
            let image = percent_decoded(caps.get(1)?.as_str())?;
            if image.is_empty() || image.chars().count() > 64 {
                return None;
            }
            let offset = i64::from_str_radix(caps.get(2)?.as_str(), 16).ok()?;
            Some(NativeFrame {
                image,
                offset: Some(offset),
                ..NativeFrame::default()
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineFatalNote {
    pub fatal_at: Option<String>,
    pub posted_from: Option<String>,
    pub posted_frames: Vec<NativeFrame>,
}

pub fn engine_fatal_note(body: &Value) -> EngineFatalNote {
    let mut note = EngineFatalNote::default();
    let Some(asi) = body["asi"].as_object() else {
        return note;
    };
    let lines = asi
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(Value::as_str)
        .flat_map(|message| message.split(['\n', '\r']))
        .filter(|line| !line.is_empty());
    for line in lines {
        if let Some(place) = line
            .strip_prefix(FATAL_PREFIX)
            .filter(|place| crate::sanitize::is_source_place(place))
        {
            note.fatal_at = Some(place.to_owned());
        } else if let Some(caps) = posted_from_line().captures(line) {
            if let Some(place) = caps
                .get(2)
                .map(|m| m.as_str())
                .filter(|place| crate::sanitize::is_source_place(place))
            {
                note.posted_from = Some(place.to_owned());
            }
            note.posted_frames = parsed_posted_frames(caps.get(3).map_or("", |m| m.as_str()));
        } else if let Some(rest) = line.strip_prefix(TASK_TRACE_PREFIX) {
            note.posted_frames.extend(parsed_posted_frames(rest));
        }
    }
    note.posted_frames.truncate(MAX_POSTED_FRAMES);
    note
}

fn frame_file(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '(' | ')'))
        .take(100)
        .collect();
    if cleaned.is_empty() {
        "<unknown>".into()
    } else {
        cleaned
    }
}

pub fn image_name(image: &str) -> String {
    frame_file(&image.replace(char::is_whitespace, "_")).replace('_', " ")
}

fn real_symbol(frame: &NativeFrame, in_app: bool) -> Option<String> {
    let symbol = frame.symbol.as_deref().filter(|s| !s.is_empty())?;
    if in_app {
        let stripped = match frame.symbol_offset {
            Some(distance) => distance >= NEAREST_EXPORT_DISTANCE,
            None => stripped_export().is_match(symbol),
        };
        if stripped {
            return None;
        }
    }
    let cleaned = path_like().replace_all(symbol, "<path>");
    let cleaned = quoted().replace_all(&cleaned, "<text>");
    Some(cleaned.chars().take(200).collect())
}

pub fn native_frames(frames: &[NativeFrame]) -> Vec<Value> {
    native_frames_limited(frames, MAX_FRAMES, false)
}

pub fn native_frames_limited(
    frames: &[NativeFrame],
    limit: usize,
    exact_images: bool,
) -> Vec<Value> {
    let mut out: Vec<Value> = frames
        .iter()
        .take(limit)
        .map(|frame| {
            let image = if frame.third_party {
                THIRD_PARTY_IMAGE.to_owned()
            } else if exact_images && exact_image_name().is_match(&frame.image) {
                frame.image.clone()
            } else {
                image_name(&frame.image)
            };
            let in_app = !frame.third_party && our_images().is_match(&image);
            let symbol = (!frame.third_party)
                .then(|| real_symbol(frame, in_app))
                .flatten();
            let offset = frame
                .offset
                .filter(|o| *o >= 0)
                .map(|o| format!("0x{o:x}"));
            let mut entry = json!({
                "platform": "custom",
                "lang": "native",
                "function": symbol.clone().unwrap_or_else(|| format!("{image} + {}", offset.as_deref().unwrap_or("0x0"))),
                "module": image,
                "filename": image,
                "lineno": Value::Null,
                "colno": Value::Null,
                "resolved": symbol.is_some(),
                "in_app": in_app,
            });
            if let (Some(offset), Some(map)) = (offset, entry.as_object_mut()) {
                map.insert("image_offset".into(), json!(offset));
            }
            entry
        })
        .collect();
    out.reverse();
    out
}

pub fn native_images(images: &[(String, String)]) -> Vec<Value> {
    images
        .iter()
        .filter_map(|(name, uuid)| {
            let uuid = uuid.to_lowercase();
            let name = image_name(name);
            (image_id().is_match(&uuid) && our_images().is_match(&name))
                .then(|| json!({"name": name, "uuid": uuid}))
        })
        .take(MAX_IMAGES)
        .collect()
}

fn checked(value: Option<&str>, pattern: &Regex) -> Option<String> {
    value.filter(|v| pattern.is_match(v)).map(str::to_owned)
}

pub struct Exceptions {
    pub name: Option<String>,
    pub signal: Option<String>,
    pub subtype: Option<String>,
    pub images: Vec<Value>,
    pub entries: Vec<(String, String, Vec<Value>)>,
}

pub fn exceptions(report: &Report) -> Exceptions {
    let mach_type =
        checked(report.exception_type.as_deref(), system_name()).unwrap_or_else(|| "Crash".into());
    let signal = checked(report.signal.as_deref(), system_name());
    let name = checked(report.exception_name.as_deref(), exception_name());
    let subtype = checked(report.exception_subtype.as_deref(), subtype());
    let value = match &signal {
        Some(signal) => format!("{mach_type} ({signal})"),
        None => mach_type.clone(),
    };
    let crash = (mach_type, value, native_frames(&report.frames));
    let images = native_images(&report.images);
    let stalled = report
        .stalled_frames
        .as_ref()
        .filter(|frames| !frames.is_empty())
        .map(|frames| {
            (
                "StalledCompositor".to_owned(),
                "Compositor thread when the GPU process crashed because it stopped running tasks"
                    .to_owned(),
                native_frames(frames),
            )
        });
    let posted = (!report.posted_frames.is_empty()).then(|| {
        (
            "PostedTask".to_owned(),
            "Task posted from".to_owned(),
            native_frames_limited(&report.posted_frames, MAX_POSTED_FRAMES, true),
        )
    });
    if report.exception_frames.is_empty() && name.is_none() {
        return Exceptions {
            name,
            signal,
            subtype,
            images,
            entries: std::iter::once(crash)
                .chain(posted)
                .chain(stalled)
                .collect(),
        };
    }
    let kind = name.clone().unwrap_or_else(|| "NSException".into());
    let thrown = (
        kind.clone(),
        format!("Uncaught {kind}"),
        native_frames(&report.exception_frames),
    );
    Exceptions {
        name,
        signal,
        subtype,
        images,
        entries: [thrown, crash]
            .into_iter()
            .chain(posted)
            .chain(stalled)
            .collect(),
    }
}

fn indicator_kind(indicator: Option<&str>) -> Option<&'static str> {
    let indicator = indicator.filter(|i| !i.is_empty())?;
    let shown = match indicator.rsplit_once(':') {
        Some((head, tail))
            if tail.trim().chars().all(|c| c.is_ascii_digit()) && !tail.trim().is_empty() =>
        {
            head.trim_end()
        }
        _ => indicator,
    };
    Some(match shown {
        "Trace/BPT trap" => "trace_trap",
        "Segmentation fault" => "segmentation_fault",
        "Bus error" => "bus_error",
        "Abort trap" => "abort_trap",
        "Illegal instruction" => "illegal_instruction",
        "Killed" => "killed",
        "Terminated" => "terminated",
        "Floating point exception" => "floating_point",
        "Invalid Page" => "invalid_page",
        _ => "other",
    })
}

pattern!(
    thread_chrome_main,
    r"^Cr(?:Browser|Renderer|Gpu|Utility)Main$"
);
pattern!(
    thread_pool,
    r"^(?:ThreadPool(?:Foreground|Background|SingleThread)|ThreadPoolServiceThread$)"
);
pattern!(thread_io, r"^Chrome_(?:Child)?IOThread$");
pattern!(
    thread_compositor,
    r"^(?:Compositor|VizCompositorThread|CompositorTileWorker\w*)$"
);
pattern!(
    thread_worker,
    r"^(?:DedicatedWorker|ServiceWorker|SharedWorker) thread$"
);
pattern!(
    thread_media,
    r"^(?:Media|AudioOutputDevice|AudioThread|media::\w+)$"
);
pattern!(thread_react_js, r"^com\.facebook\.react\.JavaScript$");
pattern!(thread_react, r"^com\.facebook\.react\.\w+$");
pattern!(thread_events, r"^com\.apple\.NSEventThread$");
pattern!(thread_apple, r"^com\.apple\.");

fn thread_kind(name: Option<&str>) -> Option<&'static str> {
    let name = name.filter(|n| !n.is_empty())?;
    let table: [(&Regex, &'static str); 10] = [
        (thread_chrome_main(), "chrome_main"),
        (thread_pool(), "thread_pool"),
        (thread_io(), "io"),
        (thread_compositor(), "compositor"),
        (thread_worker(), "web_worker"),
        (thread_media(), "media"),
        (thread_react_js(), "react_js"),
        (thread_react(), "react_other"),
        (thread_events(), "appkit_events"),
        (thread_apple(), "apple_other"),
    ];
    Some(
        table
            .iter()
            .find(|(p, _)| p.is_match(name))
            .map_or("other", |(_, kind)| kind),
    )
}

fn queue_kind(queue: Option<&str>) -> Option<&'static str> {
    let queue = queue.filter(|q| !q.is_empty())?;
    Some(if queue == "com.apple.main-thread" {
        "main"
    } else {
        "other"
    })
}

fn small_code(value: Option<i64>) -> Option<i64> {
    value.filter(|v| *v >= 0 && (*v as u64) <= MAX_CODE)
}

fn exception_code(kind: Option<&str>, codes: Option<&str>) -> (Option<i64>, Option<bool>) {
    let Some(caps) = codes.map(str::to_lowercase).and_then(|c| {
        exception_codes().captures(&c).map(|m| {
            (
                m.get(1).map(|g| g.as_str().to_owned()),
                m.get(2).map(|g| g.as_str().to_owned()),
            )
        })
    }) else {
        return (None, None);
    };
    let code = caps
        .0
        .and_then(|hex| u64::from_str_radix(&hex, 16).ok())
        .filter(|c| *c <= MAX_CODE)
        .map(|c| c as i64);
    let near_null = (kind == Some("EXC_BAD_ACCESS"))
        .then(|| {
            caps.1
                .and_then(|hex| u64::from_str_radix(&hex, 16).ok())
                .map(|a| a < NULL_PAGE_END)
        })
        .flatten();
    (code, near_null)
}

fn source_place(place: Option<&str>) -> Option<&str> {
    place.filter(|place| crate::sanitize::is_source_place(place))
}

pub fn crash_details(report: &Report) -> Map<String, Value> {
    let (code, near_null) = exception_code(
        report.exception_type.as_deref(),
        report.exception_codes.as_deref(),
    );
    Map::from_iter([
        (
            "crash_termination_indicator".to_owned(),
            json!(indicator_kind(report.termination_indicator.as_deref())),
        ),
        (
            "crash_termination_code".to_owned(),
            json!(small_code(report.termination_code)),
        ),
        ("crash_exception_code".to_owned(), json!(code)),
        ("crash_fault_near_null".to_owned(), json!(near_null)),
        (
            "crash_thread".to_owned(),
            json!(thread_kind(report.crashed_thread.as_deref())),
        ),
        (
            "crash_queue".to_owned(),
            json!(queue_kind(report.crashed_queue.as_deref())),
        ),
        (
            "crash_fatal_at".to_owned(),
            json!(source_place(report.fatal_at.as_deref())),
        ),
        (
            "crash_posted_from".to_owned(),
            json!(source_place(report.posted_from.as_deref())),
        ),
        (
            "crash_gpu_compositor_hang".to_owned(),
            json!(report.stalled_frames.is_some()),
        ),
        (
            "crash_layout_writes_traffic".to_owned(),
            json!(report.layout_writes.traffic),
        ),
        (
            "crash_layout_writes_glass".to_owned(),
            json!(report.layout_writes.glass),
        ),
        (
            "crash_layout_writes_effect".to_owned(),
            json!(report.layout_writes.effect),
        ),
        (
            "crash_layout_writes_page".to_owned(),
            json!(report.layout_writes.page),
        ),
        (
            "crash_layout_writes_appearance".to_owned(),
            json!(report.layout_writes.appearance),
        ),
        (
            "crash_layout_writes_appearance_changes".to_owned(),
            json!(report.layout_writes.appearance_changes),
        ),
        (
            "crash_layout_writes_callbacks".to_owned(),
            json!(report.layout_writes.callbacks),
        ),
        (
            "crash_layout_writes_reentrant".to_owned(),
            json!(report.layout_writes.reentrant),
        ),
        (
            "crash_layout_exception".to_owned(),
            json!(report.layout_writes.exception_kind),
        ),
        (
            "crash_layout_last_writer".to_owned(),
            json!(report.layout_writes.last_writer),
        ),
        (
            "crash_layout_dirty_view".to_owned(),
            json!(report.layout_writes.dirty_view),
        ),
    ])
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

fn report_time(value: Option<&Value>) -> Option<f64> {
    let raw = value?.as_str()?;
    let mut parts = raw.split_whitespace();
    let (date, clock, zone) = (parts.next()?, parts.next()?, parts.next()?);
    let clock = clock.split('.').next()?;
    let ymd: Vec<i64> = date.split('-').filter_map(|p| p.parse().ok()).collect();
    let hms: Vec<i64> = clock.split(':').filter_map(|p| p.parse().ok()).collect();
    if ymd.len() != 3 || hms.len() != 3 || zone.len() != 5 {
        return None;
    }
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let zh: i64 = zone.get(1..3)?.parse().ok()?;
    let zm: i64 = zone.get(3..5)?.parse().ok()?;
    let days = days_from_civil(ymd[0], ymd[1], ymd[2]);
    let seconds =
        days * 86_400 + hms[0] * 3600 + hms[1] * 60 + hms[2] - sign * (zh * 3600 + zm * 60);
    Some(seconds as f64 * 1000.0)
}

fn report_time_exact(value: Option<&Value>) -> Option<f64> {
    let whole = report_time(value)?;
    let fraction = value
        .and_then(Value::as_str)
        .and_then(|raw| raw.split_whitespace().nth(1))
        .and_then(|clock| clock.split_once('.'))
        .map(|(_, digits)| digits)
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| format!("0.{digits}").parse::<f64>().ok())
        .unwrap_or(0.0);
    Some(whole + fraction * 1000.0)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn megabytes(text: &str) -> Option<i64> {
    let unit = text.chars().last()?;
    let number: f64 = text[..text.len() - unit.len_utf8()].parse().ok()?;
    let mb = match unit {
        'K' => number / 1024.0,
        'M' => number,
        'G' => number * 1024.0,
        'T' => number * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(mb.round() as i64)
}

fn writable_megabytes(summary: Option<&str>) -> Option<i64> {
    let line = summary?
        .lines()
        .find(|l| l.starts_with("Writable regions:"))?;
    let total = line.split(' ').find(|w| w.starts_with("Total="))?;
    megabytes(&total["Total=".len()..])
}

fn main_thread_name(body: &Value) -> Option<String> {
    body["threads"]
        .as_array()?
        .iter()
        .find(|t| t["queue"].as_str() == Some("com.apple.main-thread"))
        .and_then(|t| text(t.get("name")))
}

fn faulting_index(body: &Value) -> Option<usize> {
    if let Some(index) = body["faultingThread"].as_u64() {
        return Some(index as usize);
    }
    body["threads"]
        .as_array()?
        .iter()
        .position(|t| t["triggered"].as_bool() == Some(true))
}

fn named_thread_frames(body: &Value, name: &str, images: &[(String, bool)]) -> Vec<NativeFrame> {
    body["threads"]
        .as_array()
        .and_then(|threads| threads.iter().find(|t| t["name"].as_str() == Some(name)))
        .map(|t| simplified(t.get("frames"), images))
        .unwrap_or_default()
}

fn crashed_thread(body: &Value) -> (Option<String>, Option<String>) {
    let Some(thread) = faulting_index(body).and_then(|i| body["threads"].get(i)) else {
        return (None, None);
    };
    (text(thread.get("name")), text(thread.get("queue")))
}

fn wildcard_match(pattern: &str, candidate: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == candidate;
    }
    let mut rest = candidate;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(after) = rest.strip_prefix(part) else {
                return false;
            };
            rest = after;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(at) = rest.find(part) else {
                return false;
            };
            rest = &rest[at + part.len()..];
        }
    }
    true
}

fn is_ours(bundle_id: Option<&str>, owner: &Owner) -> bool {
    match bundle_id {
        None => true,
        Some(id) => {
            id == owner.bundle_id
                || owner
                    .helpers
                    .iter()
                    .any(|(_, helper)| helper.as_deref() == Some(id))
        }
    }
}

pub fn process_kind(
    proc_path: &str,
    header: &Value,
    main_thread: Option<&str>,
    owner: &Owner,
) -> Option<&'static str> {
    if !is_ours(header["bundleID"].as_str(), owner) {
        return None;
    }
    let at = proc_path.find(".app/Contents/")?;
    let inside = &proc_path[at + ".app/Contents/".len()..];
    let candidate = format!("{}/Contents/{inside}", owner.bundle);
    let pattern = proc_path.replace("/Users/USER/", "/Users/*/");
    if proc_path != candidate && !wildcard_match(&pattern, &candidate) {
        return None;
    }
    if candidate == owner.executable {
        return Some("browser");
    }
    if !inside.contains("/Helpers/") {
        return None;
    }
    match main_thread {
        Some("CrRendererMain") => return Some("renderer"),
        Some("CrGpuMain") => return Some("gpu"),
        Some("CrUtilityMain") => return Some("utility"),
        _ => {}
    }
    let name = proc_path.rsplit('/').next().unwrap_or("");
    Some(
        if name.contains("(Renderer)") || name.contains(" Renderer)") {
            "renderer"
        } else if name.contains("GPU)") {
            "gpu"
        } else if name.contains("Alerts)") {
            "alerts"
        } else if name.contains("Plugin)") {
            "plugin"
        } else {
            "utility"
        },
    )
}

fn image_label(image: &Value) -> String {
    if let Some(name) = image["name"].as_str().filter(|n| !n.is_empty()) {
        return name.to_owned();
    }
    image["path"]
        .as_str()
        .and_then(|p| p.rsplit('/').next())
        .map_or_else(|| "???".into(), str::to_owned)
}

fn install_root(proc_path: &str) -> Option<&str> {
    const BUNDLE: &str = ".app/Contents/";
    if let Some(at) = proc_path.find(BUNDLE) {
        return Some(&proc_path[..at + BUNDLE.len()]);
    }
    let dir = &proc_path[..=proc_path.rfind('/')?];
    (dir.len() > 1).then_some(dir)
}

fn clean_path(image: &Value) -> Option<&str> {
    image["path"].as_str().filter(|path| !path.contains("/../"))
}

fn in_bundle(image: &Value, root: Option<&str>) -> bool {
    clean_path(image).is_some_and(|path| root.is_some_and(|root| path.starts_with(root)))
}

fn third_party(image: &Value, root: Option<&str>) -> bool {
    let Some(path) = clean_path(image) else {
        return true;
    };
    !in_bundle(image, root) && !system_path().is_match(path)
}

fn simplified(frames: Option<&Value>, images: &[(String, bool)]) -> Vec<NativeFrame> {
    frames
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .take(MAX_FRAMES)
                .map(|frame| {
                    let (image, third_party) = frame["imageIndex"]
                        .as_u64()
                        .and_then(|i| images.get(i as usize))
                        .cloned()
                        .unwrap_or_else(|| ("???".into(), true));
                    NativeFrame {
                        image,
                        symbol: text(frame.get("symbol")),
                        symbol_offset: frame["symbolLocation"].as_i64(),
                        offset: frame["imageOffset"].as_i64(),
                        third_party,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn bundled_images(images: &[Value], proc_path: &str) -> Vec<(String, String)> {
    if !proc_path.contains(".app/Contents/") {
        return Vec::new();
    }
    let root = install_root(proc_path);
    let mut seen = std::collections::HashSet::new();
    images
        .iter()
        .filter_map(|image| {
            let uuid = image["uuid"].as_str()?.to_lowercase();
            (in_bundle(image, root) && seen.insert(uuid.clone()))
                .then(|| (image_label(image), uuid))
        })
        .take(MAX_IMAGES)
        .collect()
}

fn thrown_exception_name(body: &Value) -> Option<String> {
    let check = |full: &str| {
        let name: String = full.chars().take_while(|c| *c != ':').collect();
        thrown_name().is_match(&name).then_some(name)
    };
    if let Some(name) = body["exceptionReason"]["name"].as_str() {
        return check(name);
    }
    for lines in body["asi"].as_object()?.values() {
        for line in lines
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(m) = uncaught_name().captures(line).and_then(|c| c.get(1)) {
                return check(m.as_str());
            }
        }
    }
    None
}

fn from_another_build(header: &Value, owner: &Owner) -> bool {
    header["slice_uuid"]
        .as_str()
        .zip(owner.executable_uuid.as_deref())
        .is_some_and(|(crashed, running)| crashed.to_lowercase() != running)
}

pub fn parse(contents: &[u8], owner: &Owner, modified_ms: f64) -> Option<Report> {
    let newline = contents.iter().position(|b| *b == b'\n')?;
    let header: Value = serde_json::from_slice(&contents[..newline]).ok()?;
    let body: Value = serde_json::from_slice(&contents[newline + 1..]).ok()?;
    let proc_path = body["procPath"].as_str()?;
    let process = process_kind(
        proc_path,
        &header,
        main_thread_name(&body).as_deref(),
        owner,
    )?;
    let used: Vec<Value> = body["usedImages"].as_array().cloned().unwrap_or_default();
    let images: Vec<(String, bool)> = used
        .iter()
        .map(|image| {
            (
                image_label(image),
                third_party(image, install_root(proc_path)),
            )
        })
        .collect();
    let frames = faulting_index(&body)
        .and_then(|i| body["threads"].get(i))
        .map(|t| simplified(t.get("frames"), &images))
        .unwrap_or_default();
    let (thread, queue) = crashed_thread(&body);
    let exception = &body["exception"];
    let termination = &body["termination"];
    let browser = process == "browser";
    let labelled = browser && !from_another_build(&header, owner);
    let note = if browser {
        engine_fatal_note(&body)
    } else {
        EngineFatalNote::default()
    };
    let exception_frames = simplified(body.get("lastExceptionBacktrace"), &images);
    let layout_writes = if browser {
        layout::from_report(&body, &exception_frames)
    } else {
        LayoutWrites::default()
    };
    let stalled_frames = (process == "gpu" && thread.as_deref() == Some("VizCompositorWatchdog"))
        .then(|| named_thread_frames(&body, "VizCompositorThread", &images));
    let launched = report_time(body.get("procLaunch"));
    let captured = report_time(body.get("captureTime"));
    Some(Report {
        file_name: String::new(),
        pid: body["pid"].as_u64(),
        parent: body["parentPid"].as_u64(),
        launched: report_time_exact(body.get("procLaunch")),
        time: report_time_exact(body.get("captureTime")).unwrap_or(modified_ms),
        file_time: modified_ms,
        process: process.to_owned(),
        frames,
        exception_frames,
        images: bundled_images(&used, proc_path),
        exception_name: thrown_exception_name(&body),
        exception_subtype: exception["subtype"]
            .as_str()
            .and_then(|s| s.split(' ').next())
            .map(str::to_owned),
        exception_type: text(exception.get("type")),
        signal: text(exception.get("signal")),
        app_version: labelled.then(|| text(header.get("app_version"))).flatten(),
        build: labelled
            .then(|| text(header.get("build_version")))
            .flatten(),
        engine_version: (!browser)
            .then(|| text(header.get("app_version")))
            .flatten(),
        termination_namespace: text(termination.get("namespace")),
        termination_indicator: text(termination.get("indicator")),
        termination_code: termination["code"].as_i64().filter(|c| *c >= 0),
        exception_codes: text(exception.get("codes")),
        crashed_thread: thread,
        crashed_queue: queue,
        uptime_seconds: match (launched, captured) {
            (Some(l), Some(c)) if c >= l => Some(((c - l) / 1000.0).round() as i64),
            _ => None,
        },
        vm_writable_mb: writable_megabytes(body["vmSummary"].as_str()),
        fatal_at: note.fatal_at,
        posted_from: note.posted_from,
        posted_frames: note.posted_frames,
        stalled_frames,
        layout_writes,
    })
}

pub fn reports_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Logs/DiagnosticReports"))
}

fn read_since(dir: &Path, since: f64, owner: &Owner, runs: &runs::Runs) -> Vec<Report> {
    let executable_name = owner.executable.rsplit('/').next().unwrap_or("").to_owned();
    let prefixes: Vec<String> = std::iter::once(executable_name)
        .chain(owner.helpers.iter().map(|(n, _)| n.clone()))
        .filter(|p| !p.is_empty())
        .map(|p| format!("{p}-"))
        .collect();
    let mut reports: Vec<Report> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".ips") || !prefixes.iter().any(|p| name.starts_with(p.as_str())) {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if meta.len() > MAX_REPORT_BYTES {
                return None;
            }
            let modified = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_millis() as f64;
            if modified <= since {
                return None;
            }
            let mut report = parse(&std::fs::read(entry.path()).ok()?, owner, modified)?;
            report.file_name = name;
            let ran = runs.that_crashed(&report)?.clone();
            if ran.version.is_some() {
                report.app_version = ran.version;
                report.build = ran.build;
            }
            Some(report)
        })
        .collect();
    reports.sort_by(|a, b| a.file_time.total_cmp(&b.file_time));
    let (browser, helpers): (Vec<Report>, Vec<Report>) =
        reports.into_iter().partition(|r| r.process == "browser");
    let mut kept: Vec<Report> = browser
        .into_iter()
        .rev()
        .take(PER_PROCESS_KIND)
        .chain(helpers.into_iter().rev().take(PER_PROCESS_KIND))
        .collect();
    kept.sort_by(|a, b| a.file_time.total_cmp(&b.file_time));
    kept
}

fn whole(value: Option<i64>) -> Option<i64> {
    value.filter(|v| *v >= 0)
}

pub fn properties(report: &Report, now: i64) -> (Map<String, Value>, Map<String, Value>) {
    let browser = report.process == "browser";
    let mechanism = if browser {
        "native_crash"
    } else {
        "helper_crash"
    };
    let found = exceptions(report);
    let mut props = Map::new();
    props.insert("$exception_level".into(), json!("fatal"));
    props.insert("source".into(), json!(mechanism));
    props.insert("crash_process".into(), json!(report.process));
    props.insert("crash_signal".into(), json!(found.signal));
    props.insert("crash_subtype".into(), json!(found.subtype));
    props.insert(
        "crash_termination".into(),
        json!(checked(report.termination_namespace.as_deref(), subtype())),
    );
    props.extend(crash_details(report));
    props.insert("objc_exception".into(), json!(found.name));
    props.insert(
        "crashed_minutes_ago".into(),
        json!(((now as f64 - report.time) / 60_000.0).round() as i64),
    );
    props.insert(
        "crashed_version".into(),
        json!(checked(report.app_version.as_deref(), version())),
    );
    props.insert(
        "crashed_build".into(),
        json!(
            browser
                .then(|| checked(report.build.as_deref(), build()))
                .flatten()
        ),
    );
    props.insert(
        "crashed_engine_version".into(),
        json!(
            (!browser)
                .then(|| checked(report.engine_version.as_deref(), engine_version()))
                .flatten()
        ),
    );
    props.insert("crash_uptime_s".into(), json!(whole(report.uptime_seconds)));
    props.insert(
        "crash_vm_writable_mb".into(),
        json!(whole(report.vm_writable_mb)),
    );
    let mut raw = Map::new();
    raw.insert(
        "$exception_types".into(),
        json!(
            found
                .entries
                .iter()
                .map(|e| e.0.clone())
                .collect::<Vec<_>>()
        ),
    );
    raw.insert(
        "$exception_values".into(),
        json!(
            found
                .entries
                .iter()
                .map(|e| e.1.clone())
                .collect::<Vec<_>>()
        ),
    );
    raw.insert(
        "$exception_list".into(),
        json!(
            found
                .entries
                .iter()
                .map(|(kind, value, frames)| json!({
                    "type": kind,
                    "value": value,
                    "mechanism": {"type": mechanism, "handled": false, "synthetic": false},
                    "stacktrace": {"type": "raw", "frames": frames},
                }))
                .collect::<Vec<_>>()
        ),
    );
    raw.insert("crash_images".into(), json!(found.images));
    (props, raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> Owner {
        Owner {
            executable: "/Applications/Ardia.app/Contents/MacOS/Ardia".into(),
            bundle: "/Applications/Ardia.app".into(),
            bundle_id: "dev.ardia".into(),
            executable_uuid: None,
            helpers: vec![(
                "Ardia Helper (Renderer)".into(),
                Some("dev.ardia.helper.renderer".into()),
            )],
        }
    }

    fn ips() -> Vec<u8> {
        let header = json!({"app_version": "0.3.0", "build_version": "42", "bundleID": "dev.ardia", "incident_id": "X"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "captureTime": "2026-11-26 10:00:30.1234 +0000",
            "procLaunch": "2026-11-26 10:00:00.0000 +0000",
            "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV", "codes": "0x0000000000000001, 0x0000000000000010", "subtype": "KERN_INVALID_ADDRESS at 0x10"},
            "termination": {"namespace": "SIGNAL", "indicator": "Segmentation fault: 11", "code": 11},
            "faultingThread": 0,
            "threads": [{"queue": "com.apple.main-thread", "name": "CrBrowserMain", "frames": [
                {"imageIndex": 0, "symbol": "ardia_app::shell::open \"/Users/me/secret.txt\"", "symbolLocation": 20, "imageOffset": 4096},
                {"imageIndex": 1, "symbol": "objc_msgSend", "imageOffset": 12}
            ]}],
            "usedImages": [
                {"name": "Ardia", "path": "/Applications/Ardia.app/Contents/MacOS/Ardia", "uuid": "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"},
                {"name": "libobjc.A.dylib", "path": "/usr/lib/libobjc.A.dylib", "uuid": "11111111-2222-3333-4444-555555555555"}
            ],
            "vmSummary": "Writable regions: Total=1.5G written=10M"
        });
        format!("{header}\n{body}").into_bytes()
    }

    fn note_of(asi: Value) -> EngineFatalNote {
        engine_fatal_note(&json!({ "asi": asi }))
    }

    fn frame(image: &str, offset: i64) -> NativeFrame {
        NativeFrame {
            image: image.into(),
            offset: Some(offset),
            ..NativeFrame::default()
        }
    }

    #[test]
    fn the_engines_fatal_note_gives_the_fatal_place_the_posting_place_and_the_tasks_frames() {
        let note = [
            "ardia-fatal partition_alloc_support.cc:843",
            "ardia-posted-from LoginHandler::BuildViewAndNotify login_handler.cc:430 Chromium%20Framework+0x83ab024",
            "ardia-task-trace Chromium%20Framework+0x2b092fc Chromium%20Framework+0x2c378fc",
            "",
        ]
        .join("\n");
        assert_eq!(
            note_of(json!({ "Chromium Framework": [note] })),
            EngineFatalNote {
                fatal_at: Some("partition_alloc_support.cc:843".into()),
                posted_from: Some("login_handler.cc:430".into()),
                posted_frames: vec![
                    frame("Chromium Framework", 0x83ab024),
                    frame("Chromium Framework", 0x2b092fc),
                    frame("Chromium Framework", 0x2c378fc),
                ],
            }
        );
        let unnamed = "ardia-fatal logging.cc:12\nardia-posted-from - -:-1 Chromium%20Framework+0x10\nardia-task-trace\n";
        assert_eq!(
            note_of(json!({ "Chromium Framework": [unnamed] })),
            EngineFatalNote {
                fatal_at: Some("logging.cc:12".into()),
                posted_from: None,
                posted_frames: vec![frame("Chromium Framework", 0x10)],
            }
        );
        let names = "ardia-fatal check.cc:7\nardia-posted-from f a.cc:1 Ardia%20Core+0x10\nardia-task-trace libfoo_bar.dylib+0x20 100%25%20sure+0x30\n";
        assert_eq!(
            note_of(json!({ "Ardia Core": [names] })).posted_frames,
            vec![
                frame("Ardia Core", 0x10),
                frame("libfoo_bar.dylib", 0x20),
                frame("100% sure", 0x30),
            ]
        );
        let long_name = format!("{:x<57}.cc:123", "soft_navigation_heuristics_");
        let long = format!(
            "ardia-fatal {long_name}\nardia-posted-from f internal.example.rs:8443 Chromium%20Framework+0x1\n"
        );
        assert_eq!(
            note_of(json!({ "Chromium Framework": [long] })).fatal_at,
            Some(long_name)
        );
        assert_eq!(
            note_of(
                json!({ "Chromium Framework": ["ardia-fatal internal.example.rs:8443\nardia-posted-from f internal.example.rs:8443 Chromium%20Framework+0x1\n"] })
            ),
            EngineFatalNote {
                posted_frames: vec![frame("Chromium Framework", 1)],
                ..EngineFatalNote::default()
            }
        );
        let oversized = format!("{}.cc:1234567", "x".repeat(70));
        assert_eq!(
            note_of(
                json!({ "Chromium Framework": [format!("ardia-posted-from f {oversized} Chromium%20Framework+0x1\n")] })
            ),
            EngineFatalNote {
                posted_frames: vec![frame("Chromium Framework", 1)],
                ..EngineFatalNote::default()
            }
        );
        assert_eq!(
            note_of(
                json!({ "Chromium Framework": ["ardia-posted-from f foo.cc:123Chromium+0x2\n"] })
            ),
            EngineFatalNote::default()
        );
        let hostile = "ardia-fatal /Users/someone/secret.cc:1\nardia-posted-from f https://example.com/a.cc:2 /Users/x/y+0x1 a b+0x2\n";
        assert_eq!(
            note_of(json!({ "Chromium Framework": [hostile] })),
            EngineFatalNote {
                posted_frames: vec![frame("b", 2)],
                ..EngineFatalNote::default()
            }
        );
        assert_eq!(
            note_of(json!({ "libsystem_c": ["abort() called"] })),
            EngineFatalNote::default()
        );
        assert_eq!(engine_fatal_note(&json!({})), EngineFatalNote::default());
        let many = format!(
            "ardia-task-trace {}",
            (1..=20)
                .map(|n| format!("Chromium%20Framework+0x{n:x}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        assert_eq!(
            note_of(json!({ "Chromium Framework": [many] }))
                .posted_frames
                .len(),
            MAX_POSTED_FRAMES
        );
    }

    #[test]
    fn a_browser_crash_sends_the_fatal_places_and_the_posted_task_after_the_crash() {
        let header =
            json!({"app_version": "0.3.0", "build_version": "42", "bundleID": "dev.ardia"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "exception": {"type": "EXC_BREAKPOINT", "signal": "SIGTRAP"},
            "faultingThread": 0,
            "threads": [{"queue": "com.apple.main-thread", "name": "CrBrowserMain", "frames": [
                {"imageIndex": 0, "imageOffset": 0x896a2b8}
            ]}],
            "usedImages": [{"name": "Chromium Framework", "path": "/Applications/Ardia.app/Contents/Frameworks/Chromium Framework.framework/Chromium Framework", "uuid": "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"}],
            "asi": {"Chromium Framework": ["ardia-fatal partition_alloc_support.cc:843\nardia-posted-from f login_handler.cc:430 Chromium%20Framework+0x83ab024\nardia-task-trace Chromium%20Framework+0x2b092fc libfoo_bar.dylib+0x20 100%25%20sure+0x30 %2FUsers%2Fsomeone%2Fx.dylib+0x1\n"]}
        });
        let report =
            parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("a report");
        let details = crash_details(&report);
        assert_eq!(details["crash_fatal_at"], "partition_alloc_support.cc:843");
        assert_eq!(details["crash_posted_from"], "login_handler.cc:430");
        let (props, raw) = properties(&report, 0);
        assert_eq!(props["crash_fatal_at"], "partition_alloc_support.cc:843");
        assert_eq!(
            raw["$exception_types"],
            json!(["EXC_BREAKPOINT", "PostedTask"])
        );
        let posted = &raw["$exception_list"][1]["stacktrace"]["frames"];
        let modules: Vec<&str> = posted
            .as_array()
            .expect("frames")
            .iter()
            .filter_map(|f| f["module"].as_str())
            .collect();
        assert_eq!(
            modules,
            vec![
                "x.dylib",
                "100% sure",
                "libfoo_bar.dylib",
                "Chromium Framework",
                "Chromium Framework"
            ]
        );
        assert_eq!(posted[3]["function"], "Chromium Framework + 0x2b092fc");
        assert_eq!(posted[4]["function"], "Chromium Framework + 0x83ab024");
    }

    #[test]
    fn places_that_are_not_a_plain_file_and_line_are_sent_as_nothing() {
        let mut report = Report {
            fatal_at: Some("https://example.com/a.cc:1".into()),
            posted_from: Some("a b.cc:1".into()),
            ..Report::default()
        };
        let details = crash_details(&report);
        assert_eq!(details["crash_fatal_at"], Value::Null);
        assert_eq!(details["crash_posted_from"], Value::Null);
        for bad in [
            "/Users/someone/src/a.cc:12",
            "a.cc",
            "a.cc:1234567",
            "internal.example.rs:8443",
        ] {
            report.fatal_at = Some(bad.into());
            assert_eq!(
                crash_details(&report)["crash_fatal_at"],
                Value::Null,
                "{bad}"
            );
        }
        report.fatal_at = Some(format!("{}.cc:1", "x".repeat(71)));
        assert_eq!(crash_details(&report)["crash_fatal_at"], Value::Null);
        assert!(exceptions(&Report::default()).entries.len() == 1);
    }

    fn layout_note_of(lines: &[&str]) -> LayoutWrites {
        layout_writes_note(&json!({ "asi": {"Ardia": [lines.join("\n")]} }))
    }

    fn browser_crash_with_note(note: &str) -> Report {
        let header =
            json!({"app_version": "0.3.0", "build_version": "42", "bundleID": "dev.ardia"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "exception": {"type": "EXC_CRASH", "signal": "SIGABRT"},
            "faultingThread": 0,
            "threads": [{"queue": "com.apple.main-thread", "name": "CrBrowserMain", "frames": []}],
            "asi": {"Ardia": [note], "CoreFoundation": ["*** Terminating app due to uncaught exception 'NSGenericException'"]}
        });
        parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("a report")
    }

    #[test]
    fn a_browser_crash_sends_how_often_each_part_moved_views_in_the_crashing_pass() {
        let report = browser_crash_with_note(
            "ardia-layout-writes traffic=3 glass=40 effect=0 page=1 appearance=2 appearance_changes=5 callbacks=4 reentrant=1 exc=layout_loop dirty=titlebar",
        );
        assert_eq!(
            report.layout_writes,
            LayoutWrites {
                traffic: Some(3),
                glass: Some(40),
                effect: Some(0),
                page: Some(1),
                appearance: Some(2),
                appearance_changes: Some(5),
                callbacks: Some(4),
                reentrant: Some(1),
                exception_kind: Some("layout_loop"),
                dirty_view: Some("titlebar"),
                last_writer: None,
            }
        );
        let (props, _) = properties(&report, 0);
        let props = crate::sanitize::clean_properties(&props);
        assert_eq!(props["crash_layout_writes_traffic"], 3);
        assert_eq!(props["crash_layout_writes_glass"], 40);
        assert_eq!(props["crash_layout_writes_effect"], 0);
        assert_eq!(props["crash_layout_writes_page"], 1);
        assert_eq!(props["crash_layout_writes_appearance"], 2);
        assert_eq!(props["crash_layout_writes_appearance_changes"], 5);
        assert_eq!(props["crash_layout_writes_callbacks"], 4);
        assert_eq!(props["crash_layout_writes_reentrant"], 1);
        assert_eq!(props["crash_layout_exception"], "layout_loop");
        assert_eq!(props["crash_layout_dirty_view"], "titlebar");
    }

    #[test]
    fn appkit_layout_loop_exception_in_asi_is_classified_even_without_a_layout_note() {
        let header =
            json!({"app_version": "0.3.0", "build_version": "42", "bundleID": "dev.ardia"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "exception": {"type": "EXC_BREAKPOINT", "signal": "SIGTRAP"},
            "faultingThread": 0,
            "threads": [{"queue": "com.apple.main-thread", "name": "CrBrowserMain", "frames": []}],
            "asi": {
                "CoreFoundation": [
                    "*** Terminating app due to uncaught exception 'NSGenericException', reason: 'The window has been marked as needing another Layout Window pass, but it has already had more Layout Window passes than there are views in the window.'"
                ]
            }
        });
        let report =
            parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("a report");
        assert_eq!(report.layout_writes.exception_kind, Some("layout_loop"));
        assert_eq!(report.layout_writes.dirty_view, None);
    }

    #[test]
    fn appkit_layout_throw_survives_missing_application_specific_information() {
        let header = json!({"bundleID": "dev.ardia"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "exception": {"type": "EXC_BREAKPOINT", "signal": "SIGTRAP"},
            "usedImages": [{"name":"AppKit","path":"/System/Library/Frameworks/AppKit.framework/AppKit"}],
            "lastExceptionBacktrace": [
                {"imageIndex":0, "symbol":"-[NSWindow(NSDisplayCycle) _postWindowNeedsLayout]"},
                {"imageIndex":0, "symbol":"-[NSWindow(NSConstraintBasedLayoutInternal) _layoutViewTree]"}
            ]
        });
        let report = parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.).unwrap();
        let (props, _) = properties(&report, 2);
        let props = crate::sanitize::clean_properties(&props);
        assert_eq!(props["crash_layout_exception"], "layout_loop");
        assert_eq!(props["crash_layout_dirty_view"], Value::Null);
    }

    #[test]
    fn only_a_matching_browser_exception_gets_the_saved_layout_note() {
        let mut report = browser_crash_with_note("");
        report.pid = Some(42);
        report.exception_frames.push(frame("AppKit", 1));
        let consent = Consent::from_epoch("current").unwrap();
        let note = json!({
            "pid": 42, "at": 1, "epoch": "current",
            "line": "ardia-layout-writes page=2 callbacks=4 exc=layout_loop dirty=page_container writer=page"
        });
        for (field, value) in [
            ("pid", json!(43)),
            ("at", json!(6000)),
            ("epoch", json!("previous")),
        ] {
            let mut stale = note.clone();
            stale[field] = value;
            assert!(!layout::restore_layout_exception(
                &mut report,
                &stale,
                &consent
            ));
        }
        assert!(layout::restore_layout_exception(
            &mut report,
            &note,
            &consent
        ));
        let (props, _) = properties(&report, 2);
        let props = crate::sanitize::clean_properties(&props);
        assert_eq!(props["crash_layout_exception"], "layout_loop");
        assert_eq!(props["crash_layout_writes_page"], 2);
        assert_eq!(props["crash_layout_dirty_view"], "page_container");
        assert_eq!(props["crash_layout_last_writer"], "page");
    }

    #[test]
    fn a_crash_without_the_note_sends_no_layout_write_counts() {
        let report = browser_crash_with_note("some other note");
        assert_eq!(report.layout_writes, LayoutWrites::default());
        let details = crash_details(&report);
        for key in [
            "crash_layout_writes_traffic",
            "crash_layout_writes_glass",
            "crash_layout_writes_effect",
            "crash_layout_writes_page",
            "crash_layout_writes_appearance",
            "crash_layout_writes_appearance_changes",
            "crash_layout_writes_callbacks",
            "crash_layout_writes_reentrant",
            "crash_layout_exception",
            "crash_layout_dirty_view",
            "crash_layout_last_writer",
        ] {
            assert_eq!(details[key], Value::Null, "{key}");
        }
    }

    #[test]
    fn layout_notes_preserve_glass_content_and_hosting_categories() {
        for dirty in ["glass_content_holder", "glass_hosting"] {
            let report = browser_crash_with_note(&format!(
                "ardia-layout-writes exc=layout_loop dirty={dirty}"
            ));
            assert_eq!(report.layout_writes.dirty_view, Some(dirty));
        }
    }

    #[test]
    fn the_layout_write_note_ignores_unknown_keys_and_anything_but_small_integers() {
        let counts = |lines: &[&str]| {
            let writes = layout_note_of(lines);
            [writes.traffic, writes.glass, writes.effect, writes.page]
        };
        assert_eq!(
            counts(&["ardia-layout-writes traffic=3 glass=40 effect=0 page=1 url=7 window=9"]),
            [Some(3), Some(40), Some(0), Some(1)]
        );
        let untrusted = layout_note_of(&[
            "ardia-layout-writes exc=https://secret.example dirty=PrivateUserWindow writer=PrivateWriter",
        ]);
        assert_eq!(untrusted.exception_kind, None);
        assert_eq!(untrusted.dirty_view, None);
        assert_eq!(untrusted.last_writer, None);
        assert_eq!(
            counts(&["ardia-layout-writes traffic=-3 glass=4.5 effect=1e3 page=0x10"]),
            [None; 4]
        );
        assert_eq!(
            counts(&["ardia-layout-writes traffic= glass=abc effect=999999 page=1000000"]),
            [None, None, Some(999_999), None]
        );
        assert_eq!(
            counts(&["ardia-layout-writes traffic=+5 glass=١٢ effect=1,2 page"]),
            [None; 4]
        );
        assert_eq!(
            counts(&["ardia-layout-writes https://example.com/?glass=1"]),
            [None; 4]
        );
        assert_eq!(
            counts(&[
                "ardia-layout-writes-extra traffic=3",
                " ardia-layout-writes traffic=3"
            ]),
            [None; 4]
        );
        assert_eq!(
            counts(&[
                "ardia-fatal a.cc:1",
                "ardia-layout-writes traffic=2",
                "ardia-layout-writes traffic=5 page=1"
            ]),
            [Some(5), None, None, Some(1)],
            "the last note's value wins, and keys it leaves out keep the earlier ones"
        );
        assert_eq!(layout_writes_note(&json!({})), LayoutWrites::default());
        assert_eq!(
            layout_writes_note(&json!({"asi": {"Ardia": "ardia-layout-writes traffic=1"}})),
            LayoutWrites::default()
        );
    }

    #[test]
    fn a_helper_process_crash_never_reads_the_layout_write_note() {
        let header = json!({"app_version": "0.3.0", "bundleID": "dev.ardia.helper.renderer"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/Frameworks/X.framework/Helpers/Ardia Helper (Renderer).app/Contents/MacOS/Ardia Helper (Renderer)",
            "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV"},
            "faultingThread": 0,
            "threads": [{"queue": "com.apple.main-thread", "name": "CrRendererMain", "frames": []}],
            "asi": {"Ardia": ["ardia-layout-writes traffic=3 glass=40 effect=0 page=1"]}
        });
        let report =
            parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("a report");
        assert_eq!(report.process, "renderer");
        assert_eq!(report.layout_writes, LayoutWrites::default());
    }

    #[test]
    fn a_crash_time_keeps_its_fraction_of_a_second() {
        let at = |text: &str| report_time_exact(Some(&json!(text)));
        let whole = at("2026-11-26 10:00:30 +0000").expect("parsed");
        let near = |got: Option<f64>, want: f64| got.is_some_and(|got| (got - want).abs() < 0.001);
        assert!(near(at("2026-11-26 10:00:30.8 +0000"), whole + 800.0));
        assert!(near(at("2026-11-26 10:00:30.1234 +0000"), whole + 123.4));
        assert_eq!(at("2026-11-26 10:00:30.x +0000"), Some(whole));
        assert_eq!(
            report_time(Some(&json!("2026-11-26 10:00:30.8 +0000"))),
            Some(whole),
            "uptime keeps reading whole seconds, as the old app did"
        );
    }

    #[test]
    fn a_gpu_compositor_hang_report_sends_the_compositor_threads_frames() {
        let gpu = |crashed: &str| {
            let header = json!({"bundleID": "dev.ardia.helper.renderer"});
            let body = json!({
                "procPath": "/Applications/Ardia.app/Contents/Frameworks/Chromium Framework.framework/Helpers/Ardia Helper (GPU).app/Contents/MacOS/Ardia Helper (GPU)",
                "exception": {"type": "EXC_BREAKPOINT", "signal": "SIGTRAP"},
                "faultingThread": 2,
                "threads": [
                    {"queue": "com.apple.main-thread", "name": "CrGpuMain", "frames": [{"imageIndex": 0, "imageOffset": 16}]},
                    {"name": "VizCompositorThread", "frames": [{"imageIndex": 0, "imageOffset": 4096}]},
                    {"name": crashed, "frames": [{"imageIndex": 0, "imageOffset": 32}]}
                ],
                "usedImages": [{"name": "Chromium Framework", "path": "/Applications/Ardia.app/Contents/Frameworks/Chromium Framework.framework/Chromium Framework", "uuid": "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"}]
            });
            parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("parsed")
        };
        let hung = gpu("VizCompositorWatchdog");
        assert_eq!(crash_details(&hung)["crash_gpu_compositor_hang"], true);
        let found = exceptions(&hung);
        let stalled = found.entries.last().expect("an entry");
        assert_eq!(stalled.0, "StalledCompositor");
        assert_eq!(stalled.2[0]["image_offset"], "0x1000");
        let elsewhere = gpu("GpuWatchdog");
        assert_eq!(
            crash_details(&elsewhere)["crash_gpu_compositor_hang"],
            false
        );
        assert_eq!(exceptions(&elsewhere).entries.len(), 1);
    }

    #[test]
    fn an_ips_report_parses_into_scrubbed_enums() {
        let report = parse(&ips(), &owner(), 1.0).expect("parsed");
        assert_eq!(report.process, "browser");
        assert_eq!(report.uptime_seconds, Some(30));
        assert_eq!(report.vm_writable_mb, Some(1536));
        let details = crash_details(&report);
        assert_eq!(details["crash_termination_indicator"], "segmentation_fault");
        assert_eq!(details["crash_exception_code"], 1);
        assert_eq!(details["crash_fault_near_null"], true);
        assert_eq!(details["crash_thread"], "chrome_main");
        assert_eq!(details["crash_queue"], "main");
        let (props, raw) = properties(&report, report.time as i64 + 120_000);
        assert_eq!(props["source"], "native_crash");
        assert_eq!(props["crash_signal"], "SIGSEGV");
        assert_eq!(props["crash_subtype"], "KERN_INVALID_ADDRESS");
        assert_eq!(props["crashed_minutes_ago"], 2);
        assert_eq!(props["crashed_version"], "0.3.0");
        let text = serde_json::to_string(&raw).unwrap_or_default();
        assert!(!text.contains("secret"));
        assert!(text.contains("<path>"));
        assert_eq!(raw["crash_images"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn reports_from_other_apps_are_ignored() {
        let mut other = owner();
        other.bundle_id = "com.example".into();
        other.helpers.clear();
        assert!(parse(&ips(), &other, 1.0).is_none());
        let helper = json!({"bundleID": "dev.ardia.helper.renderer"});
        assert_eq!(
            process_kind(
                "/Applications/Ardia.app/Contents/Frameworks/X.framework/Helpers/Ardia Helper (Renderer).app/Contents/MacOS/Ardia Helper (Renderer)",
                &helper,
                Some("CrRendererMain"),
                &owner()
            ),
            Some("renderer")
        );
    }

    #[test]
    fn third_party_images_keep_only_a_generic_name_and_offset() {
        let header = json!({"app_version": "0.3.0", "bundleID": "dev.ardia"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "captureTime": "2026-11-26 10:00:30.1234 +0000",
            "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV"},
            "faultingThread": 0,
            "threads": [{"frames": [
                {"imageIndex": 0, "symbol": "-[SecretKeyboard handleKey:]", "symbolLocation": 8, "imageOffset": 64},
                {"imageIndex": 1, "symbol": "objc_msgSend", "imageOffset": 12},
                {"imageIndex": 2, "symbol": "ardia_app::run", "symbolLocation": 4, "imageOffset": 4096},
                {"imageIndex": 3, "symbol": "hook_everything", "imageOffset": 9}
            ]}],
            "usedImages": [
                {"name": "SecretKeyboard", "path": "/Library/Input Methods/SecretKeyboard.app/Contents/MacOS/SecretKeyboard", "uuid": "22222222-2222-3333-4444-555555555555"},
                {"name": "libobjc.A.dylib", "path": "/usr/lib/libobjc.A.dylib", "uuid": "11111111-2222-3333-4444-555555555555"},
                {"name": "Ardia", "path": "/Applications/Ardia.app/Contents/MacOS/Ardia", "uuid": "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"},
                {"name": "InjectedHelper.dylib", "uuid": "33333333-2222-3333-4444-555555555555"}
            ]
        });
        let report = parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("parsed");
        let (_, raw) = properties(&report, report.time as i64);
        let text = serde_json::to_string(&raw).unwrap_or_default();
        assert!(!text.contains("SecretKeyboard"), "{text}");
        assert!(!text.contains("InjectedHelper"), "{text}");
        assert!(!text.contains("hook_everything"), "{text}");
        let frames = native_frames(&report.frames);
        let third = &frames[3];
        assert_eq!(third["function"], "third party + 0x40");
        assert_eq!(third["module"], "third party");
        assert_eq!(third["resolved"], false);
        assert_eq!(third["in_app"], false);
        assert_eq!(frames[2]["function"], "objc_msgSend");
        assert_eq!(frames[2]["module"], "libobjc.A.dylib");
        assert_eq!(frames[1]["function"], "ardia_app::run");
        assert_eq!(frames[0]["function"], "third party + 0x9");
    }

    #[test]
    fn an_image_is_ours_only_when_it_lives_in_the_app_bundle_whatever_its_name() {
        let header = json!({"app_version": "0.3.0", "bundleID": "dev.ardia"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "captureTime": "2026-11-26 10:00:30.1234 +0000",
            "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV"},
            "faultingThread": 0,
            "threads": [{"frames": [
                {"imageIndex": 0, "symbol": "-[ReactiveKeyboard handleKey:]", "symbolLocation": 8, "imageOffset": 64},
                {"imageIndex": 1, "symbol": "ardia_app::run", "symbolLocation": 4, "imageOffset": 4096},
                {"imageIndex": 2, "symbol": "sneaky", "imageOffset": 9}
            ]}],
            "usedImages": [
                {"name": "ReactiveKeyboard", "path": "/Library/Input Methods/ReactiveKeyboard.app/Contents/MacOS/ReactiveKeyboard", "uuid": "22222222-2222-3333-4444-555555555555"},
                {"name": "Ardia", "path": "/Applications/Ardia.app/Contents/MacOS/Ardia", "uuid": "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"},
                {"name": "ArdiaCore", "path": "/Applications/Ardia.app/Contents/../../tmp/ArdiaCore", "uuid": "33333333-2222-3333-4444-555555555555"}
            ]
        });
        let report = parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("parsed");
        let (_, raw) = properties(&report, report.time as i64);
        let text = serde_json::to_string(&raw).unwrap_or_default();
        assert!(!text.contains("ReactiveKeyboard"), "{text}");
        assert!(!text.contains("sneaky"), "{text}");
        let frames = native_frames(&report.frames);
        assert_eq!(frames[2]["module"], "third party");
        assert_eq!(frames[1]["function"], "ardia_app::run");
        assert_eq!(frames[0]["module"], "third party");
    }

    #[test]
    fn the_linux_browser_binary_is_ours_under_its_packaged_and_built_names() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        let images = native_images(&[
            ("ardia".into(), id.into()),
            ("chrome".into(), id.into()),
            ("ardia-helper".into(), id.into()),
            ("libfoo.so".into(), id.into()),
        ]);
        let names: Vec<&str> = images.iter().filter_map(|i| i["name"].as_str()).collect();
        assert_eq!(names, ["ardia", "chrome"]);
    }

    #[test]
    fn crash_images_and_frames_agree_on_which_images_are_ours() {
        let header = json!({"app_version": "0.3.0", "bundleID": "dev.ardia"});
        let body = json!({
            "procPath": "/Applications/Ardia.app/Contents/MacOS/Ardia",
            "captureTime": "2026-11-26 10:00:30.1234 +0000",
            "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV"},
            "faultingThread": 0,
            "threads": [{"frames": [
                {"imageIndex": 0, "symbol": "-[DataVolumeKeys handleKey:]", "symbolLocation": 8, "imageOffset": 64},
                {"imageIndex": 1, "symbol": "ardia_app::run", "symbolLocation": 4, "imageOffset": 4096},
                {"imageIndex": 2, "symbol": "escaped", "imageOffset": 9},
                {"imageIndex": 3, "symbol": "copied", "imageOffset": 9}
            ]}],
            "usedImages": [
                {"name": "DataVolumeKeys", "path": "/System/Volumes/Data/Library/Input Methods/DataVolumeKeys.app/Contents/MacOS/DataVolumeKeys", "uuid": "22222222-2222-3333-4444-555555555555"},
                {"name": "Ardia", "path": "/Applications/Ardia.app/Contents/MacOS/Ardia", "uuid": "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"},
                {"name": "ArdiaCore", "path": "/Applications/Ardia.app/Contents/../../tmp/ArdiaCore", "uuid": "33333333-2222-3333-4444-555555555555"},
                {"name": "ArdiaShell", "path": "/Users/me/Downloads/Ardia.app/Contents/Frameworks/ArdiaShell", "uuid": "44444444-2222-3333-4444-555555555555"}
            ]
        });
        let report = parse(format!("{header}\n{body}").as_bytes(), &owner(), 1.0).expect("parsed");
        let (_, raw) = properties(&report, report.time as i64);
        let text = serde_json::to_string(&raw).unwrap_or_default();
        assert!(!text.contains("DataVolumeKeys"), "{text}");
        assert!(!text.contains("33333333"), "{text}");
        assert!(!text.contains("44444444"), "{text}");
        assert!(text.contains("aaaaaaaa"), "{text}");
        let frames = native_frames(&report.frames);
        assert_eq!(frames[3]["module"], "third party");
        assert_eq!(frames[2]["function"], "ardia_app::run");
        assert_eq!(frames[1]["module"], "third party");
        assert_eq!(frames[0]["module"], "third party");
    }

    #[test]
    fn stripped_in_app_symbols_fall_back_to_image_offsets() {
        let frames = native_frames(&[NativeFrame {
            image: "Ardia".into(),
            symbol: Some("ChromeMain".into()),
            symbol_offset: Some(0x5000),
            offset: Some(255),
            third_party: false,
        }]);
        assert_eq!(frames[0]["function"], "Ardia + 0xff");
        assert_eq!(frames[0]["resolved"], false);
        assert_eq!(frames[0]["in_app"], true);
    }
}
