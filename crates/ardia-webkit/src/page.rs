use std::path::{Component, Path, PathBuf};

use ardia_engine::Rgba;
use ardia_state::TabId;
use sha2::{Digest, Sha256};

use super::WebKitSink;

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
mod paint;
#[cfg_attr(target_os = "macos", path = "page/macos/mod.rs")]
#[cfg_attr(not(target_os = "macos"), path = "page/stub.rs")]
mod platform;

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
pub use paint::PaintMark;

#[cfg(target_os = "macos")]
pub use platform::{
    DIALOG_FIELD_TAG, DIALOG_FIRST_BUTTON, adopt_held, any_web, capture_history,
    clear_browsing_data, close, close_main_pump, closed_before_adoption, committed_document,
    copy_history, count, current_url, document_count, drain_on_exit, drop_held,
    end_private_session, evaluate, exit_fullscreen, find, flush_history, focus,
    focus_fullscreen_window, forget_external_asks, generation, go_back, go_forward, has,
    held_count, held_in_store, history_save_scheduled, history_saved_by, hold_retiring,
    hold_worker_window, holds, is_held_in_fullscreen, is_in_fullscreen, keep_copied_history,
    live_tab_for, load, open, open_blocked, owner_of, page_frame, page_under_press, picture,
    popup_decisions_waiting, profile_of, recolor_backdrop, release_retiring, reload,
    resolve_external, retiring_tabs, retiring_view, set_history_dir, set_host_zoom, set_muted,
    set_visible, set_zoom, show_unpainted, shown_in_window, stop, stop_capture, stop_finding,
    store_for, view, view_has_fullscreen_window, web_of, when_fullscreen_exits, zoom_step,
};
#[cfg(all(any(test, feature = "test-hooks"), target_os = "macos"))]
pub use platform::{
    has_external_grant_for_test, has_pending_external_for_test, seed_external_ask_for_test,
};

#[cfg(not(target_os = "macos"))]
pub use platform::*;

pub static FRAUD_WARNINGS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn set_fraud_warnings(on: bool) -> bool {
    let changed = FRAUD_WARNINGS.swap(on, std::sync::atomic::Ordering::Relaxed) != on;
    if changed {
        platform::apply_fraud_warnings(on);
    }
    changed
}

static DEFAULT_ZOOM: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1.0f64.to_bits());

pub fn default_zoom() -> f64 {
    f64::from_bits(DEFAULT_ZOOM.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_default_zoom(zoom: f64) -> bool {
    if !zoom.is_finite() || zoom <= 0.0 {
        return false;
    }
    let changed =
        DEFAULT_ZOOM.swap(zoom.to_bits(), std::sync::atomic::Ordering::Relaxed) != zoom.to_bits();
    if changed {
        platform::follow_default_zoom(zoom);
    }
    changed
}

pub fn opening_zoom(stored: Option<f64>, carried: f64, default: f64) -> (f64, bool) {
    if let Some(stored) = stored {
        return (stored, false);
    }
    if carried.is_finite() && carried > 0.0 && (carried - default).abs() >= 0.001 {
        return (carried, true);
    }
    (default, false)
}

pub fn without_default_zooms<K>(zooms: &mut std::collections::HashMap<K, f64>, default: f64) {
    zooms.retain(|_, kept| (*kept - default).abs() >= 0.001);
}

#[derive(Clone)]
pub struct PageSpec {
    pub tab: TabId,
    pub profile: String,
    pub private: bool,
    pub url: String,
    pub zoom: f64,
    pub muted: bool,
    pub inspectable: bool,
    pub hidden_until_painted: bool,
    pub backdrop: Option<Rgba>,
    pub generation: u64,
    pub sink: WebKitSink,
}

static NEXT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub type Evaluated = Box<dyn FnOnce(Option<String>) + Send>;
pub type Pictured = Box<dyn FnOnce(Option<Vec<u8>>) + Send>;

pub const FALLBACK_SAFARI_VERSION: &str = "18.6";
pub const EVALUATE_TIMEOUT_MS: u32 = 3000;
pub const FIND_MAX_COUNT: usize = 10_000;

pub fn store_identifier(scope: &str, profile: &str) -> [u8; 16] {
    let digest = Sha256::digest(format!("ardia.webkit|{scope}|{profile}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0F) | 0x50;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    bytes
}

pub fn uuid_string(bytes: &[u8; 16]) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub fn normalized_scope(dir: Option<&str>, cwd: &Path) -> String {
    let Some(dir) = dir.filter(|d| !d.is_empty()) else {
        return String::new();
    };
    let joined = if Path::new(dir).is_absolute() {
        PathBuf::from(dir)
    } else {
        cwd.join(dir)
    };
    let mut parts: Vec<String> = Vec::new();
    for component in joined.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    format!("/{}", parts.join("/"))
}

pub fn private_base(profile: &str) -> &str {
    profile
        .split_once('@')
        .map_or(profile, |(_, original)| original)
}

pub const CACHE_DATA_TYPES: [&str; 3] = [
    "WKWebsiteDataTypeDiskCache",
    "WKWebsiteDataTypeMemoryCache",
    "WKWebsiteDataTypeFetchCache",
];

pub fn clear_types(all: &[String], site_data: bool, cache: bool) -> Vec<String> {
    let mut types: Vec<String> = all
        .iter()
        .filter(|kind| {
            if CACHE_DATA_TYPES.contains(&kind.as_str()) {
                cache
            } else {
                site_data
            }
        })
        .cloned()
        .collect();
    if cache {
        for kind in CACHE_DATA_TYPES {
            if !types.iter().any(|t| t == kind) {
                types.push(kind.to_owned());
            }
        }
    }
    types
}

pub fn safari_version(short: Option<&str>) -> String {
    short
        .filter(|s| !s.is_empty())
        .map(|s| s.split('.').take(2).collect::<Vec<_>>().join("."))
        .unwrap_or_else(|| FALLBACK_SAFARI_VERSION.to_owned())
}

pub fn application_name(safari: &str) -> String {
    format!("Version/{safari} Safari/605.1.15")
}

pub fn hex_color(red: f64, green: f64, blue: f64) -> String {
    let channel = |c: f64| (c * 255.0).round().clamp(0.0, 255.0) as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(red),
        channel(green),
        channel(blue)
    )
}

pub fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

pub fn evaluate_body(code: &str) -> String {
    format!(
        "return await new Promise((resolve) => {{ const post = (kind, json) => {{ if (kind === \"result\") resolve(json); }}; setTimeout(() => resolve(null), {EVALUATE_TIMEOUT_MS}); try {{\n{code}\n}} catch (e) {{ resolve(null); }} }});"
    )
}

pub fn is_web_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http"
            | "https"
            | "file"
            | "about"
            | "data"
            | "blob"
            | "javascript"
            | "webkit-pdfjs-viewer"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    Foreground,
    Background,
    Popup,
}

pub fn disposition(command: bool, shift: bool, middle: bool, sized: bool) -> Disposition {
    if command || middle {
        if shift {
            Disposition::Foreground
        } else {
            Disposition::Background
        }
    } else if sized {
        Disposition::Popup
    } else {
        Disposition::Foreground
    }
}

pub fn popup_blocked(disposition: Disposition, user_initiated: bool) -> bool {
    !user_initiated && matches!(disposition, Disposition::Popup | Disposition::Foreground)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageTheme {
    pub color: String,
    pub sampled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageNote {
    Icons(Vec<String>),
    Theme(Option<PageTheme>),
}

fn page_theme(data: &serde_json::Value) -> Option<PageTheme> {
    let color = data.get("color")?.as_str()?;
    let sampled = match data.get("source")?.as_str()? {
        "meta" => false,
        "header" | "background" => true,
        _ => return None,
    };
    let digits = color.strip_prefix('#')?;
    let hex = digits.len() == 6
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b));
    hex.then(|| PageTheme {
        color: color.to_owned(),
        sampled,
    })
}

pub fn page_message(value: &serde_json::Value) -> Option<PageNote> {
    match value.get("kind")?.as_str()? {
        "theme" => Some(PageNote::Theme(value.get("data").and_then(page_theme))),
        "icons" => {
            let icons = value.get("data")?.get("icons")?.as_array()?;
            Some(PageNote::Icons(
                icons
                    .iter()
                    .filter_map(|icon| icon.as_str())
                    .filter(|icon| icon.starts_with("https://") || icon.starts_with("http://"))
                    .take(16)
                    .map(str::to_owned)
                    .collect(),
            ))
        }
        _ => None,
    }
}

pub const PAGE_SCRIPT: &str = r#"(() => {
  const post = (kind, data) => { try { window.webkit.messageHandlers.ardia.postMessage(JSON.stringify({ kind, data })); } catch (e) {} };
  const icons = () => {
    const out = [];
    for (const link of document.querySelectorAll("link[rel]")) {
      const rel = (link.getAttribute("rel") || "").toLowerCase().split(/\s+/);
      if ((rel.includes("icon") || rel.includes("apple-touch-icon")) && link.href) out.push(link.href);
    }
    if (!out.length && /^https?:$/.test(location.protocol)) out.push(location.origin + "/favicon.ico");
    return out;
  };
  let last = null;
  let queued = false;
  const send = () => {
    queued = false;
    const list = icons();
    const key = list.join("\n");
    if (key === last) return;
    last = key;
    post("icons", { icons: list });
  };
  const soon = () => { if (!queued) { queued = true; setTimeout(send, 50); } };
  send();
  addEventListener("load", soon); addEventListener("pageshow", (event) => { if (event.persisted) { last = null; soon(); } });
  try { new MutationObserver(soon).observe(document.head || document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["href", "rel"] }); } catch (e) {}
})();"#;

pub const HIDE_PASSKEYS: &str = r#"(() => {
  try { delete window.PublicKeyCredential; } catch (e) {}
  const container = window.CredentialsContainer && CredentialsContainer.prototype;
  if (!container) return;
  for (const name of ["create", "get"]) {
    const original = container[name];
    if (typeof original !== "function") continue;
    Object.defineProperty(container, name, {
      configurable: true, writable: true,
      value: {
        [name](options) {
          if (options && typeof options === "object" && "publicKey" in options) {
            return Promise.reject(new DOMException("Passkeys aren't available in this browser.", "NotSupportedError"));
          }
          return original.apply(this, arguments);
        },
      }[name],
    });
  }
})();"#;

pub fn swallows_paused_video_click(class_name: &str) -> bool {
    class_name == "VKCImageSubjectHighlightView"
}

pub fn is_fullscreen_window_class(class_name: &str) -> bool {
    class_name.contains("FullScreenWindow")
}

pub fn is_plain_escape_key(
    is_key_down: bool,
    is_repeat: bool,
    key_code: u16,
    characters_ignoring_modifiers: Option<&str>,
    has_blocked_modifiers: bool,
) -> bool {
    is_key_down
        && !is_repeat
        && !has_blocked_modifiers
        && (key_code == 53 || characters_ignoring_modifiers == Some("\u{1b}"))
}

pub fn count_script(query: &str) -> String {
    let quoted = serde_json::Value::String(query.to_owned()).to_string();
    format!(
        "(() => {{ const q = {quoted}.toLowerCase(); if (!q) return 0; const text = (document.body ? document.body.innerText : \"\").toLowerCase(); let n = 0; let at = text.indexOf(q); while (at >= 0 && n < {FIND_MAX_COUNT}) {{ n++; at = text.indexOf(q, at + q.length); }} return n; }})()"
    )
}

#[cfg(test)]
mod tests;
