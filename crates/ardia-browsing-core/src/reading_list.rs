use ardia_omnibox::safety::{LONGEST_URL, UrlKind, UrlSource, clean_title, validate_external_url};

use crate::url::is_syncable_url;

pub const MOST_READING_ITEMS: u32 = 5000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingItem {
    pub url: String,
    pub title: String,
    pub added_ms: i64,
    pub read_ms: Option<i64>,
}

#[must_use]
pub fn normalize_reading_url(url: &str) -> Option<String> {
    validate_external_url(url, UrlSource::Page)
        .ok()
        .filter(|validated| {
            validated.kind == UrlKind::Web
                && is_syncable_url(&validated.url)
                && validated.url.len() <= LONGEST_URL
                && !validated.url.chars().any(char::is_control)
        })
        .map(|validated| validated.url)
}

#[must_use]
pub fn clean_reading_title(title: &str) -> String {
    clean_title(title)
}

#[cfg(test)]
mod tests {
    use ardia_omnibox::safety::LONGEST_TITLE;

    use super::*;

    #[test]
    fn reading_list_limit_matches_contract() {
        assert_eq!(MOST_READING_ITEMS, 5000);
    }

    #[test]
    fn normalize_reading_url_strips_credentials_and_lowercases_host() {
        assert_eq!(
            normalize_reading_url("https://Me:secret@Read.EXAMPLE/post").as_deref(),
            Some("https://read.example/post")
        );
        assert_eq!(
            normalize_reading_url("  HTTP://EXAMPLE.COM/a?b=1#c  ").as_deref(),
            Some("http://example.com/a?b=1#c")
        );
    }

    #[test]
    fn normalize_reading_url_rejects_non_web_and_malformed_urls() {
        for bad in [
            "",
            "https://",
            "javascript:alert(1)",
            "about:blank",
            "mailto:a@b.example",
            "ardia://settings",
            "file:///tmp/index.html",
            "https://example.com/\nline",
            &format!("https://example.com/{}", "a".repeat(LONGEST_URL)),
        ] {
            assert_eq!(normalize_reading_url(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn clean_reading_title_trims_flattens_controls_and_clamps() {
        assert_eq!(clean_reading_title("  Hello\n\tWorld\r  "), "Hello World");
        assert_eq!(clean_reading_title("  \u{202E}Title  "), "Title");
        let long = "a".repeat(LONGEST_TITLE + 64);
        assert_eq!(clean_reading_title(&long).chars().count(), LONGEST_TITLE);
    }

    #[test]
    fn reading_item_holds_expected_fields() {
        let item = ReadingItem {
            url: "https://example.com/article".to_owned(),
            title: "Article".to_owned(),
            added_ms: 100,
            read_ms: Some(200),
        };
        assert_eq!(item.added_ms, 100);
        assert_eq!(item.read_ms, Some(200));
    }
}
