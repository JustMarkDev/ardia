use std::sync::Arc;

use ardia_engine::ArmedPanel;
use ardia_state::TabId;
use parking_lot::Mutex;

pub const CUSTOM_FILES: &str = "Custom Files";
pub const ALL_FILES: &str = "All Files";
pub const FORMAT_LABEL: &str = "Format:";

const GROUPS: &[(&str, &str)] = &[
    ("image/*", "public.image"),
    ("audio/*", "public.audio"),
    ("video/*", "public.movie"),
    ("text/*", "public.text"),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UploadAsk {
    pub multiple: bool,
    pub directories: bool,
    pub origin: String,
    pub documents: Option<i32>,
}

pub fn frame_origin(protocol: &str, host: &str, port: isize) -> String {
    let scheme = protocol.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return String::new();
    }
    let host = host.trim();
    if host.is_empty() {
        return String::new();
    }
    let bracketed = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let raw = if port > 0 && port <= u16::MAX as isize {
        format!("{scheme}://{bracketed}:{port}/")
    } else {
        format!("{scheme}://{bracketed}/")
    };
    crate::site_settings::origin_of(&raw).unwrap_or_default()
}

pub type Answerer = Arc<dyn Fn(&TabId, &UploadAsk) -> ArmedPanel + Send + Sync>;

static ANSWERER: Mutex<Option<Answerer>> = Mutex::new(None);

pub fn install(answerer: Answerer) {
    *ANSWERER.lock() = Some(answerer);
}

pub fn armed(tab: &TabId, ask: &UploadAsk) -> ArmedPanel {
    let answerer = ANSWERER.lock().clone();
    answerer.map_or(ArmedPanel::NotArmed, |answer| answer(tab, ask))
}

pub const MAX_ACCEPTED: usize = 64;
pub const MAX_ACCEPTED_RAW: usize = MAX_ACCEPTED * 4;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Accepted {
    Identifier(&'static str),
    Mime(String),
    Extension(String),
}

pub fn accepted(mimes: &[String], extensions: &[String]) -> Vec<Accepted> {
    let by_mime = mimes.iter().filter_map(|mime| {
        let mime = mime.trim().to_ascii_lowercase();
        if mime.is_empty() {
            return None;
        }
        Some(
            GROUPS
                .iter()
                .find(|(group, _)| *group == mime)
                .map_or(Accepted::Mime(mime), |(_, id)| Accepted::Identifier(id)),
        )
    });
    let by_extension = extensions.iter().filter_map(|ext| {
        let ext = ext.trim();
        let ext = ext.strip_prefix('.').unwrap_or(ext);
        (!ext.is_empty()).then(|| Accepted::Extension(ext.to_owned()))
    });
    let mut seen = std::collections::HashSet::new();
    by_mime
        .chain(by_extension)
        .filter(|item| seen.insert(item.clone()))
        .take(MAX_ACCEPTED)
        .collect()
}

pub fn picks(paths: Vec<String>, multiple: bool) -> Option<Vec<String>> {
    let mut paths: Vec<String> = paths.into_iter().filter(|p| !p.is_empty()).collect();
    if !multiple {
        paths.truncate(1);
    }
    (!paths.is_empty()).then_some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn accept_types_follow_the_old_app_groups_mimes_and_extensions() {
        assert_eq!(
            accepted(
                &owned(&["IMAGE/*", "application/pdf", " ", "video/*", "image/*"]),
                &owned(&[".PNG", "txt", ".", ""]),
            ),
            vec![
                Accepted::Identifier("public.image"),
                Accepted::Mime("application/pdf".into()),
                Accepted::Identifier("public.movie"),
                Accepted::Extension("PNG".into()),
                Accepted::Extension("txt".into()),
            ]
        );
        assert!(accepted(&[], &[]).is_empty());
        let many: Vec<String> = (0..100_000).map(|n| format!(".x{n}")).collect();
        assert_eq!(accepted(&[], &many).len(), MAX_ACCEPTED);
    }

    #[test]
    fn picks_keep_one_file_unless_the_field_takes_many() {
        let two = owned(&["/a", "", "/b"]);
        assert_eq!(picks(two.clone(), false), Some(owned(&["/a"])));
        assert_eq!(picks(two, true), Some(owned(&["/a", "/b"])));
        assert_eq!(picks(owned(&[""]), true), None);
        assert_eq!(picks(Vec::new(), false), None);
    }

    #[test]
    fn frame_origin_matches_web_origin_rules() {
        assert_eq!(
            frame_origin("HTTPS", "Example.COM", 443),
            "https://example.com"
        );
        assert_eq!(
            frame_origin("http", "example.com", 8080),
            "http://example.com:8080"
        );
        assert_eq!(frame_origin("http", "example.com", 0), "http://example.com");
        assert_eq!(frame_origin("http", "::1", 8080), "http://[::1]:8080");
        assert_eq!(frame_origin("file", "", 0), "");
        assert_eq!(frame_origin("https", "", 0), "");
    }
}
