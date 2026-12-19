use crate::history::DAY_MS;

pub const MAX_DEVICE_TABS: usize = 30;
pub const SEND_LIFETIME_MS: i64 = 7 * DAY_MS;
pub const RECEIVED_KEPT_MS: i64 = 90 * DAY_MS;
pub const MAX_SENT_URL: usize = 8_192;
pub const MAX_SENT_TITLE: usize = 500;

#[must_use]
pub fn is_web_page_url(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("file:")
}

#[must_use]
pub fn is_web_url(url: &str) -> bool {
    let lower = |n: usize| url.get(..n).map(str::to_ascii_lowercase);
    lower(7).as_deref() == Some("http://") || lower(8).as_deref() == Some("https://")
}

fn script_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

#[must_use]
pub fn sendable_url(url: &str) -> bool {
    if url.encode_utf16().count() > MAX_SENT_URL {
        return false;
    }
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        url.get(8..).unwrap_or_default()
    } else if lower.starts_with("http://") {
        url.get(7..).unwrap_or_default()
    } else {
        return false;
    };
    if rest.chars().next().is_none_or(script_space) {
        return false;
    }
    url::Url::parse(url).is_ok_and(|parsed| {
        matches!(parsed.scheme(), "http" | "https")
            && parsed.host_str().is_some_and(|host| !host.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_predicates_match_desktop_and_mobile_rules() {
        assert!(is_web_page_url("https://example.com"));
        assert!(is_web_page_url("HTTP://example.com"));
        assert!(is_web_page_url("file:///tmp/a.html"));
        assert!(!is_web_page_url("ardia://settings"));

        assert!(is_web_url("https://example.com"));
        assert!(is_web_url("HTTP://example.com"));
        assert!(!is_web_url("file:///tmp/a.html"));
        assert!(!is_web_url("http:example.com"));

        assert!(sendable_url("https://example.com"));
        assert!(sendable_url("HTTPS://Example.com/a b"));
        assert!(!sendable_url("https:// x"));
        assert!(!sendable_url("file:///etc"));
        assert!(!sendable_url("https://\u{feff}bom.example/"));
        assert!(!sendable_url("HTTP://\u{a0}x.example/"));
        assert!(!sendable_url("https://"));
        assert!(!sendable_url(&format!(
            "https://e.example/{}",
            "a".repeat(MAX_SENT_URL)
        )));
    }
}

#[test]
fn every_utf8_boundary_preserves_scheme_and_length_rules() {
    for prefix in ["http://", "HTTPS://", "file://", ""] {
        for suffix in ["例.org", "🦀.example", "\u{feff}host", "a/文", ""] {
            let url = format!("{prefix}{suffix}");
            for (end, _) in url.char_indices().chain(std::iter::once((url.len(), ' '))) {
                let Some(piece) = url.get(..end) else {
                    continue;
                };
                let lower = piece.to_ascii_lowercase();
                let web = lower.starts_with("http://") || lower.starts_with("https://");
                assert_eq!(is_web_url(piece), web);
                assert!(!sendable_url(piece) || web && is_web_page_url(piece));
            }
        }
    }
    let at_limit = format!("https://a/{}", "🦀".repeat((MAX_SENT_URL - 10) / 2));
    assert!(sendable_url(&at_limit));
    assert!(!sendable_url(&(at_limit + "x")));
}
