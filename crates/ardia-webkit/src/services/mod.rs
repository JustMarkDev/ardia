use ardia_state::TabId;
use serde_json::Value;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

pub use platform::*;

const SHARED_PAGE_SCRIPT_BLOCKS: [(&str, &str, &str); 5] = [
    (
        "ARDIA_APP_BADGE",
        "if (isTop && window.isSecureContext && window.Navigator) {",
        "const PO = window.PerformanceObserver;",
    ),
    (
        "ARDIA_CSS_COLOR_PARSE",
        "const parse = (css) => {",
        "const hex = (c) =>",
    ),
    (
        "ARDIA_SCROLL_DIRECTION",
        "const scrollDirection = () => {",
        "direction = scrollDirection();",
    ),
    (
        "ARDIA_SELECTION_POPOVER",
        "let selectionShown = false;",
        "if (isTop) try {",
    ),
    (
        "ARDIA_FIELD_PROVIDER_KIT",
        "const fieldProviderKit = (env) => {",
        "const nativeMutationObserver",
    ),
];

fn with_shared_page_script_blocks(script: &str) -> String {
    script
        .split_inclusive('\n')
        .map(|line| {
            SHARED_PAGE_SCRIPT_BLOCKS
                .iter()
                .find(|(placeholder, ..)| line.trim() == *placeholder)
                .map_or(line, |(_, start, end)| {
                    ardia_engine::page_script_block(start, end)
                })
        })
        .collect()
}

pub static WORLD_SCRIPT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    with_shared_page_script_blocks(include_str!("../../assets/webkit/world.js"))
});
pub static PAGE_MEDIA_SCRIPT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    with_shared_page_script_blocks(include_str!("../../assets/webkit/page_media.js"))
});
pub const LOGINS_SCRIPT: &str = include_str!("../../assets/webkit/logins.js");
pub const AUTOFILL_SCRIPT: &str = include_str!("../../assets/webkit/autofill.js");
pub const NOTIFY_WORLD_SCRIPT: &str = include_str!("../../assets/webkit/notify_world.js");
pub const NOTIFY_PAGE_SCRIPT: &str = include_str!("../../assets/webkit/notify_page.js");
pub const AUTOFILL_HANDLER: &str = "ardiaAutofill";
pub const MAX_MESSAGE: usize = 64 << 10;
pub const FRAMES_PER_TAB: usize = 64;

#[derive(Default)]
pub struct FrameOrder {
    order: std::collections::HashMap<TabId, std::collections::VecDeque<String>>,
}

impl FrameOrder {
    pub fn note(&mut self, tab: &TabId, key: &str) -> Option<String> {
        let keys = self.order.entry(tab.clone()).or_default();
        if let Some(at) = keys.iter().position(|k| k == key) {
            keys.remove(at);
        }
        keys.push_back(key.to_owned());
        if keys.len() > FRAMES_PER_TAB {
            keys.pop_front()
        } else {
            None
        }
    }

    pub fn forget(&mut self, tab: &TabId) {
        self.order.remove(tab);
    }

    pub fn retain(&mut self, keep: impl Fn(&TabId) -> bool) {
        self.order.retain(|tab, _| keep(tab));
    }
}

pub const OWNED_KINDS: &[&str] = &[
    "nowPlaying",
    "media",
    "pip",
    "loginField",
    "loginSubmit",
    "notification",
    "field",
    "submit",
    "mediaFault",
];

#[derive(Clone, Debug, PartialEq)]
pub struct PageMessage {
    pub kind: String,
    pub data: Value,
    pub frame: String,
    pub main_frame: bool,
    pub origin: Option<String>,
    pub autofill: bool,
    pub page_url: Option<String>,
}

pub fn parse_body(body: &Value) -> Option<(String, Value, String)> {
    let kind = body.get("kind")?.as_str()?.to_owned();
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    let frame = body
        .get("frame")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Some((kind, data, frame))
}

pub fn origin_of(protocol: &str, host: &str, port: isize) -> Option<String> {
    let scheme = protocol.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") || host.is_empty() {
        return None;
    }
    let default = if scheme == "https" { 443 } else { 80 };
    let host = host.to_ascii_lowercase();
    Some(if port > 0 && port != default {
        format!("{scheme}://{host}:{port}")
    } else {
        format!("{scheme}://{host}")
    })
}

pub fn url_origin(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let port = parsed.port().map_or(0, |port| port as isize);
    origin_of(parsed.scheme(), parsed.host_str()?, port)
}

pub fn js_string(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_page_scripts_streaming_list_matches_the_apps() {
        assert_eq!(
            streaming_sites_in(&super::WORLD_SCRIPT, "const mediaFaultSites = ["),
            ardia_state::engines::PROTECTED_VIDEO_SITES
        );
    }

    #[test]
    fn the_page_media_scripts_streaming_list_matches_the_apps() {
        assert_eq!(
            streaming_sites_in(&super::PAGE_MEDIA_SCRIPT, "const sites = ["),
            ardia_state::engines::PROTECTED_VIDEO_SITES
        );
    }

    fn streaming_sites_in<'a>(script: &'a str, marker: &str) -> Vec<&'a str> {
        let start = script
            .find(marker)
            .expect("the page script lists streaming sites");
        let listed = &script[start..];
        let listed = &listed[listed.find('[').unwrap() + 1..listed.find(']').unwrap()];
        listed
            .split(',')
            .map(|site| site.trim().trim_matches('"'))
            .collect()
    }

    #[test]
    fn a_long_lived_page_keeps_only_its_latest_frames() {
        use super::{FRAMES_PER_TAB, FrameOrder, TabId};
        let tab = TabId::new("frames-tab");
        let other = TabId::new("frames-other");
        let mut order = FrameOrder::default();
        for n in 0..FRAMES_PER_TAB {
            assert_eq!(order.note(&tab, &format!("f{n}")), None);
        }
        assert_eq!(order.note(&tab, "f0"), None);
        assert_eq!(order.note(&tab, "late").as_deref(), Some("f1"));
        assert_eq!(order.note(&other, "f1"), None);
        order.forget(&tab);
        assert_eq!(order.note(&tab, "again"), None);
        order.retain(|t| *t != other);
        assert!(!order.order.contains_key(&other));
    }

    use super::*;

    #[test]
    fn origins_drop_default_ports() {
        assert_eq!(
            origin_of("HTTPS", "Example.com", 443).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            origin_of("http", "a.b", 8080).as_deref(),
            Some("http://a.b:8080")
        );
        assert_eq!(origin_of("file", "", 0), None);
        assert_eq!(
            url_origin("https://x.com:443/a?b").as_deref(),
            Some("https://x.com")
        );
    }

    #[test]
    fn bodies_carry_kind_data_and_frame() {
        let body = serde_json::json!({ "kind": "nowPlaying", "data": { "a": 1 }, "frame": "f1" });
        let (kind, data, frame) = parse_body(&body).unwrap();
        assert_eq!(kind, "nowPlaying");
        assert_eq!(data["a"], 1);
        assert_eq!(frame, "f1");
        assert!(parse_body(&serde_json::json!({ "data": 1 })).is_none());
        assert_eq!(js_string("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn scripts_are_bundled() {
        for script in [
            WORLD_SCRIPT.as_str(),
            PAGE_MEDIA_SCRIPT.as_str(),
            LOGINS_SCRIPT,
            AUTOFILL_SCRIPT,
            NOTIFY_WORLD_SCRIPT,
            NOTIFY_PAGE_SCRIPT,
        ] {
            assert!(script.trim_start().starts_with("(() =>"));
        }
        let raw = [
            include_str!("../../assets/webkit/world.js"),
            include_str!("../../assets/webkit/page_media.js"),
        ]
        .concat();
        let expanded = [WORLD_SCRIPT.as_str(), PAGE_MEDIA_SCRIPT.as_str()].concat();
        for (placeholder, start, end) in SHARED_PAGE_SCRIPT_BLOCKS {
            let block = ardia_engine::page_script_block(start, end);
            assert!(
                block.contains(start) && !block.contains(end),
                "{placeholder}"
            );
            assert_eq!(raw.matches(placeholder).count(), 1, "{placeholder}");
            assert!(!expanded.contains(placeholder), "{placeholder}");
            assert_eq!(expanded.matches(block).count(), 1, "{placeholder}");
        }
        assert!(LOGINS_SCRIPT.contains("__ardiaLogins"));
        assert!(AUTOFILL_SCRIPT.contains(AUTOFILL_HANDLER));
    }
}
