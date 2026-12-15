use ardia_state::model::PageEngine;

use super::{Base, Merged, StorageChange, StorageItems, merge_site_storage};

const MAX_KEY_BYTES: usize = 128;
const MAX_VALUE_BYTES: usize = 65_536;

const VETO_WORDS: &[&str] = &[
    "account",
    "accounts",
    "auth",
    "autoplay",
    "bookmark",
    "bookmarks",
    "caption",
    "captions",
    "cookie",
    "cookies",
    "csrf",
    "email",
    "history",
    "jwt",
    "lang",
    "language",
    "locale",
    "login",
    "logout",
    "muted",
    "oauth",
    "passwd",
    "password",
    "pref",
    "preference",
    "preferences",
    "prefs",
    "profile",
    "profiles",
    "progress",
    "refresh",
    "resume",
    "secret",
    "session",
    "sessions",
    "setting",
    "settings",
    "signin",
    "signup",
    "subtitle",
    "subtitles",
    "theme",
    "token",
    "tokens",
    "user",
    "users",
    "volume",
    "watchlist",
    "xsrf",
];

const DRM_KEY_WORDS: &[&str] = &[
    "cdm",
    "clearkey",
    "drm",
    "eme",
    "encryption",
    "fairplay",
    "hdcp",
    "keysystem",
    "keysystems",
    "playready",
    "primetime",
    "widevine",
];

const WIDEVINE_TOKENS: &[&str] = &[
    "widevine",
    "l1",
    "l2",
    "l3",
    "sw_secure_crypto",
    "sw_secure_decode",
    "hw_secure_crypto",
    "hw_secure_decode",
];

const PLAYREADY_TOKENS: &[&str] = &["playready", "sl150", "sl2000", "sl3000"];

const GENERIC_DRM_TOKENS: &[&str] = &[
    "cbcs",
    "cenc",
    "clearkey",
    "eme",
    "hdcp",
    "mediakeys",
    "persistent",
    "primetime",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrmStorageKind {
    Ordinary,
    EngineSpecific {
        widevine: bool,
        fairplay: bool,
        playready: bool,
        cenc_only: bool,
    },
}

impl DrmStorageKind {
    pub fn is_engine_specific(self) -> bool {
        matches!(self, Self::EngineSpecific { .. })
    }

    pub fn is_foreign_for_webkit(self) -> bool {
        matches!(
            self,
            Self::EngineSpecific {
                widevine,
                fairplay,
                playready,
                cenc_only,
            } if (widevine || playready || cenc_only) && !fairplay
        )
    }
}

fn split_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let bytes = input.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if !b.is_ascii_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let camel_boundary = !current.is_empty()
            && b.is_ascii_uppercase()
            && (i > 0 && (bytes[i - 1].is_ascii_lowercase() || bytes[i - 1].is_ascii_digit())
                || bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase));
        if camel_boundary {
            words.push(std::mem::take(&mut current));
        }
        current.push((b as char).to_ascii_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn has_drm_key_context(words: &[String]) -> bool {
    words.iter().any(|w| DRM_KEY_WORDS.contains(&w.as_str()))
        || words.windows(2).any(|pair| {
            matches!(
                (pair[0].as_str(), pair[1].as_str()),
                ("security", "level" | "levels")
                    | ("key", "system" | "systems")
                    | ("cached", "capabilities")
                    | ("media", "capabilities")
                    | ("playback", "capabilities")
                    | ("wide", "vine")
                    | ("fair", "play")
                    | ("play", "ready")
            )
        })
}

fn value_tokens(lower: &str) -> Vec<&str> {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .filter(|t| !t.is_empty())
        .collect()
}

pub fn classify_drm_storage(key: &str, value: &str) -> DrmStorageKind {
    if key.is_empty() || key.len() > MAX_KEY_BYTES || value.len() > MAX_VALUE_BYTES {
        return DrmStorageKind::Ordinary;
    }
    let key_words = split_words(key);
    if key_words.iter().any(|w| VETO_WORDS.contains(&w.as_str())) {
        return DrmStorageKind::Ordinary;
    }
    let lower = value.to_ascii_lowercase();
    let explicit_widevine = lower.contains("com.widevine.alpha");
    let explicit_fairplay = lower.contains("com.apple.fps");
    let explicit_playready =
        lower.contains("com.microsoft.playready") || lower.contains("com.youtube.playready");
    let explicit_other = lower.contains("org.w3.clearkey") || lower.contains("com.adobe.primetime");
    let has_explicit_key_system =
        explicit_widevine || explicit_fairplay || explicit_playready || explicit_other;

    let key_is_drm = has_drm_key_context(&key_words);
    if !has_explicit_key_system && !key_is_drm {
        return DrmStorageKind::Ordinary;
    }

    let tokens = value_tokens(&lower);
    let has_token = |list: &[&str]| tokens.iter().any(|t| list.contains(t));

    let widevine = explicit_widevine || (key_is_drm && has_token(WIDEVINE_TOKENS));
    let fairplay = explicit_fairplay || (key_is_drm && tokens.contains(&"fairplay"));
    let playready = explicit_playready || (key_is_drm && has_token(PLAYREADY_TOKENS));
    let saw_cenc = tokens.contains(&"cenc");
    let saw_cbcs = tokens
        .iter()
        .any(|t| *t == "cbcs" || t.starts_with("cbcs-"));
    let cenc_only = saw_cenc && !saw_cbcs;
    let generic_drm = has_token(GENERIC_DRM_TOKENS);

    if has_explicit_key_system || widevine || fairplay || playready || generic_drm {
        DrmStorageKind::EngineSpecific {
            widevine,
            fairplay,
            playready,
            cenc_only,
        }
    } else {
        DrmStorageKind::Ordinary
    }
}

pub fn foreign_webkit_drm_entries(items: &StorageItems) -> StorageItems {
    items
        .iter()
        .filter(|(k, v)| classify_drm_storage(k, v).is_foreign_for_webkit())
        .cloned()
        .collect()
}

pub fn plan_origin_storage_carry(
    source: Option<&StorageItems>,
    dest: Option<&StorageItems>,
    before: &Base,
    wins: bool,
    to: PageEngine,
    webkit_can_drop: bool,
) -> Option<(Option<StorageChange>, Merged<String>)> {
    let remove_if = if to == PageEngine::Webkit {
        dest.map(foreign_webkit_drm_entries).unwrap_or_default()
    } else {
        Vec::new()
    };
    let (Some(s), Some(d)) = (source, dest) else {
        if remove_if.is_empty() {
            return None;
        }
        let mut cleaned_base = before.clone();
        for (k, _) in &remove_if {
            cleaned_base.remove(k);
        }
        let change = StorageChange {
            set: Vec::new(),
            remove: Vec::new(),
            remove_if,
        };
        return Some((
            Some(change),
            Merged {
                base: cleaned_base,
                ..Default::default()
            },
        ));
    };
    let merged = merge_site_storage(s, d, before, wins, to, webkit_can_drop);
    let change =
        (!merged.put.is_empty() || !merged.drop.is_empty() || !remove_if.is_empty()).then(|| {
            StorageChange {
                set: merged.put.clone(),
                remove: merged.drop.iter().map(|(k, _)| k.clone()).collect(),
                remove_if,
            }
        });
    Some((change, merged))
}

#[cfg(test)]
mod tests {
    use ardia_state::model::PageEngine;

    use super::*;
    use crate::site_data::{Base, merge_site_storage, storage_fingerprint};

    #[test]
    fn classifies_widevine_fairplay_and_preserves_auth() {
        assert!(classify_drm_storage("encryption", "cenc").is_foreign_for_webkit());
        assert!(classify_drm_storage("security_levels", r#"["L1","L3"]"#).is_foreign_for_webkit());
        assert!(
            classify_drm_storage(
                "_watch_cached_capabilities",
                r#"{"keySystems":["com.widevine.alpha"],"encryption":"cenc"}"#,
            )
            .is_foreign_for_webkit()
        );

        let fairplay = classify_drm_storage(
            "_watch_cached_capabilities",
            r#"{"keySystems":["com.apple.fps"],"encryption":"cbcs"}"#,
        );
        assert!(fairplay.is_engine_specific());
        assert!(!fairplay.is_foreign_for_webkit());

        assert_eq!(
            classify_drm_storage("loginState", r#"{"loggedIn":true,"widevine":true}"#),
            DrmStorageKind::Ordinary
        );
        assert_eq!(
            classify_drm_storage("userPrefs", r#"{"theme":"dark"}"#),
            DrmStorageKind::Ordinary
        );
        assert_eq!(
            classify_drm_storage("drm_blob", &"a".repeat(MAX_VALUE_BYTES + 1)),
            DrmStorageKind::Ordinary
        );
    }

    #[test]
    fn merge_isolates_drm_storage_in_both_directions() {
        let chromium = vec![
            ("loginState".into(), r#"{"ok":true}"#.into()),
            ("encryption".into(), "cenc".into()),
            ("security_levels".into(), r#"["L1"]"#.into()),
            (
                "_watch_cached_capabilities".into(),
                r#"{"keySystems":["com.widevine.alpha"]}"#.into(),
            ),
        ];
        let webkit = vec![(
            "fairplay_caps".into(),
            r#"{"keySystems":["com.apple.fps"]}"#.into(),
        )];
        let mut stale_base = Base::new();
        stale_base.insert("encryption".into(), storage_fingerprint("cenc"));

        let to_webkit = merge_site_storage(
            &chromium,
            &webkit,
            &stale_base,
            true,
            PageEngine::Webkit,
            true,
        );
        assert_eq!(
            to_webkit.put,
            vec![("loginState".into(), r#"{"ok":true}"#.into())]
        );
        assert!(to_webkit.drop.is_empty());
        assert_eq!(to_webkit.skipped_drm, 3);
        assert!(!to_webkit.base.contains_key("encryption"));

        let to_chromium = merge_site_storage(
            &webkit,
            &chromium,
            &stale_base,
            true,
            PageEngine::Chromium,
            true,
        );
        assert!(to_chromium.put.is_empty());
        assert!(to_chromium.drop.is_empty());
        assert_eq!(to_chromium.skipped_drm, 1);
    }

    #[test]
    fn foreign_webkit_drm_entries_only_picks_incompatible_entries() {
        let webkit_store = vec![
            ("loginState".into(), r#"{"ok":true}"#.into()),
            ("encryption".into(), "cenc".into()),
            ("security_levels".into(), r#"["L1"]"#.into()),
            (
                "fairplay_caps".into(),
                r#"{"keySystems":["com.apple.fps"]}"#.into(),
            ),
        ];
        assert_eq!(
            foreign_webkit_drm_entries(&webkit_store),
            vec![
                ("encryption".into(), "cenc".into()),
                ("security_levels".into(), r#"["L1"]"#.into()),
            ]
        );
    }
}
