#[must_use]
pub fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

#[must_use]
pub fn is_syncable_url(url: &str) -> bool {
    starts_with_ignore_case(url, "http://") || starts_with_ignore_case(url, "https://")
}

#[must_use]
pub fn is_web_url(url: &str) -> bool {
    let trimmed = url.trim_start();
    is_syncable_url(trimmed) || starts_with_ignore_case(trimmed, "file://")
}

#[must_use]
pub fn is_web_page_url(url: &str) -> bool {
    ["http:", "https:", "file:"]
        .iter()
        .any(|scheme| starts_with_ignore_case(url, scheme))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syncable_url_matches_http_and_https_case_insensitively() {
        assert!(is_syncable_url("https://example.com/path"));
        assert!(is_syncable_url("HTTP://EXAMPLE.COM"));
        assert!(is_syncable_url("http://é.example"));
        assert!(!is_syncable_url("file:///tmp/index.html"));
        assert!(!is_syncable_url("ardia://settings"));
        assert!(!is_syncable_url("javascript:alert(1)"));
        assert!(!is_syncable_url("https:no-slashes"));
        assert!(!is_syncable_url(""));
    }

    #[test]
    fn web_url_allows_leading_whitespace_and_file_scheme() {
        assert!(is_web_url("https://example.com"));
        assert!(is_web_url("  HTTP://example.com"));
        assert!(is_web_url("FILE:///Users/test/page.html"));
        assert!(!is_web_url("about:blank"));
        assert!(!is_web_url("chrome://settings"));
    }

    #[test]
    fn web_page_url_accepts_http_https_and_file_schemes() {
        assert!(is_web_page_url("https://example.com"));
        assert!(is_web_page_url("HTTP://example.com"));
        assert!(is_web_page_url("file:///tmp/a.html"));
        assert!(is_web_page_url("http:relative"));
        assert!(!is_web_page_url("ardia://newtab"));
        assert!(!is_web_page_url("about:blank"));
        assert!(!is_web_page_url(""));
    }
}
