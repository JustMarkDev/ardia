use std::fmt;

use ardia_omnibox::safety::{LONGEST_TITLE, LONGEST_URL, clamp_text, is_clean_id};

use crate::url::is_syncable_url;

pub const MOST_BOOKMARKS_PER_SPACE: usize = 50_000;
pub const BAR_ROOT: &str = "bar";
pub const OTHER_ROOT: &str = "other";
pub const MAX_BOOKMARK_DEPTH: usize = 64;
pub const UNTITLED_FOLDER: &str = "Untitled Folder";
const LEGACY_BOOKMARK_SEED: &str = "netnyahoo-bookmark:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BookmarkKind {
    Folder,
    Bookmark,
}

impl BookmarkKind {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Bookmark => "bookmark",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub id: String,
    pub parent_id: Option<String>,
    pub space_id: Option<String>,
    pub kind: BookmarkKind,
    pub title: String,
    pub url: Option<String>,
    pub position: f64,
    pub updated_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BookmarkError {
    InvalidId,
    InvalidParentId,
    SelfParent,
    MissingUrl,
    InvalidUrl,
}

impl fmt::Display for BookmarkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId => f.write_str("invalid bookmark id"),
            Self::InvalidParentId => f.write_str("invalid bookmark parent id"),
            Self::SelfParent => f.write_str("bookmark cannot be its own parent"),
            Self::MissingUrl => f.write_str("bookmark url is missing"),
            Self::InvalidUrl => f.write_str("invalid bookmark url"),
        }
    }
}

impl std::error::Error for BookmarkError {}

#[must_use]
pub fn is_bookmark_uuid(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(i, b)| {
        if matches!(i, 8 | 13 | 18 | 23) {
            *b == b'-'
        } else {
            b.is_ascii_digit() || (b'a'..=b'f').contains(b)
        }
    })
}

fn uuid_from([w0, w1, w2, w3]: [u32; 4]) -> String {
    let time_mid = w1 >> 16;
    let time_hi = 0x4000 | (w1 & 0x0fff);
    let clock_seq = 0x8000 | ((w2 >> 16) & 0x3fff);
    let node_hi = w2 & 0xffff;
    format!("{w0:08x}-{time_mid:04x}-{time_hi:04x}-{clock_seq:04x}-{node_hi:04x}{w3:08x}")
}

#[must_use]
pub fn bookmark_uuid_for(id: &str) -> String {
    if is_bookmark_uuid(id) {
        return id.to_owned();
    }
    let text = format!("{LEGACY_BOOKMARK_SEED}{id}");
    let (mut h1, mut h2, mut h3, mut h4): (u32, u32, u32, u32) =
        (1_779_033_703, 3_144_134_277, 1_013_904_242, 2_773_480_762);
    for k in text.encode_utf16() {
        let k = u32::from(k);
        h1 = h2 ^ (h1 ^ k).wrapping_mul(597_399_067);
        h2 = h3 ^ (h2 ^ k).wrapping_mul(2_869_860_233);
        h3 = h4 ^ (h3 ^ k).wrapping_mul(951_274_213);
        h4 = h1 ^ (h4 ^ k).wrapping_mul(2_716_044_179);
    }
    h1 = (h3 ^ (h1 >> 18)).wrapping_mul(597_399_067);
    h2 = (h4 ^ (h2 >> 22)).wrapping_mul(2_869_860_233);
    h3 = (h1 ^ (h3 >> 17)).wrapping_mul(951_274_213);
    h4 = (h2 ^ (h4 >> 19)).wrapping_mul(2_716_044_179);
    h1 ^= h2 ^ h3 ^ h4;
    h2 ^= h1;
    h3 ^= h1;
    h4 ^= h1;
    uuid_from([h1, h2, h3, h4])
}

fn keeps_bookmark_url(raw: &str) -> bool {
    let Some(after_scheme) = raw.find("://").and_then(|idx| raw.get(idx + 3..)) else {
        return false;
    };
    if after_scheme
        .chars()
        .next()
        .is_none_or(|c| c == '/' || c == '\\' || c.is_whitespace())
    {
        return false;
    }
    is_syncable_url(raw)
        && raw.len() <= LONGEST_URL
        && !raw.chars().any(char::is_control)
        && url::Url::parse(raw).is_ok_and(|parsed| {
            matches!(parsed.scheme(), "http" | "https")
                && parsed.host_str().is_some_and(|host| !host.is_empty())
        })
}

pub fn clean_bookmark(bookmark: &Bookmark) -> Result<Bookmark, BookmarkError> {
    if !is_clean_id(&bookmark.id) {
        return Err(BookmarkError::InvalidId);
    }
    if let Some(parent) = bookmark.parent_id.as_deref() {
        if !is_clean_id(parent) {
            return Err(BookmarkError::InvalidParentId);
        }
        if parent == bookmark.id {
            return Err(BookmarkError::SelfParent);
        }
    }
    let url = match bookmark.kind {
        BookmarkKind::Folder => None,
        BookmarkKind::Bookmark => {
            let raw = bookmark.url.as_deref().ok_or(BookmarkError::MissingUrl)?;
            if !keeps_bookmark_url(raw) {
                return Err(BookmarkError::InvalidUrl);
            }
            Some(raw.to_owned())
        }
    };
    Ok(Bookmark {
        title: clamp_text(bookmark.title.trim(), LONGEST_TITLE),
        url,
        position: if bookmark.position.is_finite() {
            bookmark.position
        } else {
            0.0
        },
        ..bookmark.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bookmark() -> Bookmark {
        Bookmark {
            id: "bm-1".to_owned(),
            parent_id: Some("folder-1".to_owned()),
            space_id: Some("space-1".to_owned()),
            kind: BookmarkKind::Bookmark,
            title: "  Rust Docs  ".to_owned(),
            url: Some("https://doc.rust-lang.org/".to_owned()),
            position: 1.5,
            updated_ms: 42,
        }
    }

    #[test]
    fn constants_and_kind_keys_match_contract() {
        assert_eq!(MOST_BOOKMARKS_PER_SPACE, 50_000);
        assert_eq!(BAR_ROOT, "bar");
        assert_eq!(OTHER_ROOT, "other");
        assert_eq!(MAX_BOOKMARK_DEPTH, 64);
        assert_eq!(UNTITLED_FOLDER, "Untitled Folder");
        assert_eq!(BookmarkKind::Folder.key(), "folder");
        assert_eq!(BookmarkKind::Bookmark.key(), "bookmark");
    }

    #[test]
    fn bookmark_uuid_validation_accepts_only_lowercase_hyphenated_uuids() {
        assert!(is_bookmark_uuid("de8f26f1-cf94-4896-bcf5-f260fa6f106a"));
        assert!(!is_bookmark_uuid("DE8F26F1-CF94-4896-BCF5-F260FA6F106A"));
        assert!(!is_bookmark_uuid("de8f26f1cf944896bcf5f260fa6f106a"));
        assert!(!is_bookmark_uuid("de8f26f1-cf94-4896-bcf5-f260fa6f106g"));
        assert!(!is_bookmark_uuid("de8f26f1-cf94-4896-bcf5-f260fa6f106"));
        assert!(!is_bookmark_uuid(""));
    }

    #[test]
    fn bookmark_uuid_for_is_deterministic_and_idempotent() {
        let generated = bookmark_uuid_for("bm-1");
        assert_eq!(generated, "de8f26f1-cf94-4896-bcf5-f260fa6f106a");
        assert!(is_bookmark_uuid(&generated));
        assert_eq!(bookmark_uuid_for(&generated), generated);
        assert_ne!(bookmark_uuid_for("bm-1"), bookmark_uuid_for("bm-2"));
        assert!(is_bookmark_uuid(&bookmark_uuid_for("é😀x")));
    }

    #[test]
    fn clean_bookmark_accepts_valid_bookmark_and_normalizes_fields() {
        let mut item = sample_bookmark();
        item.position = f64::NAN;
        let cleaned = clean_bookmark(&item).unwrap();
        assert_eq!(cleaned.title, "Rust Docs");
        assert_eq!(cleaned.url.as_deref(), Some("https://doc.rust-lang.org/"));
        assert_eq!(cleaned.position.to_bits(), 0.0_f64.to_bits());

        let mut inf_item = sample_bookmark();
        inf_item.position = f64::INFINITY;
        assert_eq!(
            clean_bookmark(&inf_item).unwrap().position.to_bits(),
            0.0_f64.to_bits()
        );
    }

    #[test]
    fn clean_bookmark_strips_url_for_folders_and_clamps_long_titles() {
        let mut folder = sample_bookmark();
        folder.kind = BookmarkKind::Folder;
        folder.title = "x".repeat(LONGEST_TITLE + 50);
        let cleaned = clean_bookmark(&folder).unwrap();
        assert_eq!(cleaned.url, None);
        assert_eq!(cleaned.title.chars().count(), LONGEST_TITLE);
    }

    #[test]
    fn clean_bookmark_rejects_invalid_ids_parents_and_urls() {
        let mut bad_id = sample_bookmark();
        bad_id.id = String::new();
        assert_eq!(clean_bookmark(&bad_id), Err(BookmarkError::InvalidId));

        let mut bad_parent = sample_bookmark();
        bad_parent.parent_id = Some("bad\nid".to_owned());
        assert_eq!(
            clean_bookmark(&bad_parent),
            Err(BookmarkError::InvalidParentId)
        );

        let mut self_parent = sample_bookmark();
        self_parent.parent_id = Some(self_parent.id.clone());
        assert_eq!(clean_bookmark(&self_parent), Err(BookmarkError::SelfParent));

        let mut missing_url = sample_bookmark();
        missing_url.url = None;
        assert_eq!(clean_bookmark(&missing_url), Err(BookmarkError::MissingUrl));

        for bad_url in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ardia://settings",
            "https://",
            "http://",
            "https:///path",
            "https://   /path",
            "https://example.com/\nfoo",
            &format!("https://example.com/{}", "a".repeat(LONGEST_URL)),
        ] {
            let mut item = sample_bookmark();
            item.url = Some(bad_url.to_owned());
            assert_eq!(
                clean_bookmark(&item),
                Err(BookmarkError::InvalidUrl),
                "{bad_url:?}"
            );
        }
    }

    #[test]
    fn bookmark_error_display_is_non_empty() {
        for err in [
            BookmarkError::InvalidId,
            BookmarkError::InvalidParentId,
            BookmarkError::SelfParent,
            BookmarkError::MissingUrl,
            BookmarkError::InvalidUrl,
        ] {
            assert_ne!(err.to_string(), "");
        }
    }
}
