use std::collections::{BTreeMap, HashMap};

use ardia_browsing_core::adaptive_dark;
use ardia_omnibox::site_search::{CustomSiteSearch, custom_site_searches_from};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::{StoreError, StoreResult};

#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Unset,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Flag,
    OptionalFlag,
    Choice(&'static [&'static str]),
    OptionalChoice(&'static [&'static str]),
    Number { min: f64, max: f64, step: f64 },
    Text { longest: usize },
    Json { longest: usize },
    Pattern(fn(&str) -> bool),
}

macro_rules! settings {
    ($($variant:ident = $key:literal, $kind:expr, $default:expr;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum SettingKey {
            $($variant,)+
        }

        impl SettingKey {
            pub const ALL: &'static [SettingKey] = &[$(SettingKey::$variant,)+];

            #[must_use]
            pub const fn key(self) -> &'static str {
                match self {
                    $(SettingKey::$variant => $key,)+
                }
            }

            fn kind(self) -> Kind {
                match self {
                    $(SettingKey::$variant => $kind,)+
                }
            }

            #[must_use]
            pub fn default_value(self) -> SettingValue {
                match self {
                    $(SettingKey::$variant => $default,)+
                }
            }
        }
    };
}

const AUTO_ARCHIVE: &[&str] = &[
    "oneHour",
    "fourHours",
    "twelveHours",
    "day",
    "threeDays",
    "week",
    "never",
];
const NIGHT_SHADE: &[&str] = &["disabled", "automatic", "always"];
const SWIPE: &[&str] = &["anywhere", "screenEdges", "disabled"];
const APP_LINKS: &[&str] = &["ardia", "app"];
const COLORS: &[&str] = &[
    "plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral", "custom",
];
const BAR_TINTS: &[&str] = &["bar", "plus", "none"];
const INTERFACE: &[&str] = &["glass", "classic"];
const SCHEMES: &[&str] = &["matchMac", "system", "light", "dark"];
const READER_THEMES: &[&str] = &["light", "sepia", "dark"];
const SKIP_SECONDS: &[&str] = &["10", "15", "30"];
const ON_OFF: &[&str] = &["on", "off"];
const LEGACY_SETTLED: &[&str] = &["imported", "startedFresh"];
const ONBOARDING_STEPS: &[&str] = &["welcome", "blocking", "defaultBrowser", "sync", "allSet"];

fn keyboard_heights(raw: &str) -> bool {
    if raw.is_empty() {
        return true;
    }
    let entries: Vec<&str> = raw.split(';').collect();
    entries.len() <= 4
        && entries.iter().all(|entry| {
            let Some((size, height)) = entry.split_once('=') else {
                return false;
            };
            let Some((width, tall)) = size.split_once('x') else {
                return false;
            };
            [width, tall, height].iter().all(|part| {
                (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
            })
        })
}

fn host_list(raw: &str) -> bool {
    serde_json::from_str::<Vec<String>>(raw).is_ok_and(|hosts| {
        hosts.len() <= 10_000
            && hosts
                .iter()
                .all(|h| !h.is_empty() && h.len() <= 253 && !h.chars().any(char::is_control))
    })
}

fn id_list(raw: &str) -> bool {
    serde_json::from_str::<Vec<String>>(raw).is_ok_and(|ids| {
        ids.len() <= 1_000 && ids.iter().all(|id| ardia_omnibox::safety::is_clean_id(id))
    })
}

pub const LONGEST_SITE_SEARCHES: usize = 256 * 1024;

#[must_use]
pub fn adaptive_dark_sites_from(raw: &str) -> Option<BTreeMap<String, bool>> {
    let sites: BTreeMap<String, bool> = serde_json::from_str(raw).ok()?;
    (sites.len() <= adaptive_dark::MAX_SITES
        && sites
            .keys()
            .all(|site| adaptive_dark::normalize_site(site).as_deref() == Some(site.as_str())))
    .then_some(sites)
}

fn adaptive_dark_sites(raw: &str) -> bool {
    adaptive_dark_sites_from(raw).is_some()
}

#[must_use]
pub fn custom_site_searches_of(raw: &str) -> Option<Vec<CustomSiteSearch>> {
    if raw.len() > LONGEST_SITE_SEARCHES {
        return None;
    }
    let sites: Vec<CustomSiteSearch> = serde_json::from_str(raw).ok()?;
    (custom_site_searches_from(&sites) == sites).then_some(sites)
}

fn custom_site_searches(raw: &str) -> bool {
    custom_site_searches_of(raw).is_some()
}

fn engine_id(raw: &str) -> bool {
    ardia_omnibox::safety::is_clean_id(raw)
}

fn language_code(raw: &str) -> bool {
    (2..=16).contains(&raw.len()) && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

settings! {
    AutoArchiveInterval = "tabs.autoArchiveInterval", Kind::Choice(AUTO_ARCHIVE), SettingValue::Text("day".into());
    NightShade = "browsing.nightShade", Kind::Choice(NIGHT_SHADE), SettingValue::Text("disabled".into());
    AdaptiveDarkSites = "browsing.adaptiveDarkSites", Kind::Pattern(adaptive_dark_sites), SettingValue::Text("{}".into());
    SwipeNavigation = "browsing.swipeNavigation", Kind::Choice(SWIPE), SettingValue::Text("screenEdges".into());
    AppLinks = "browsing.appLinks", Kind::Choice(APP_LINKS), SettingValue::Text("app".into());
    SearchSuggestions = "browsing.searchSuggestions", Kind::Flag, SettingValue::Bool(true);
    SearchEngine = "browsing.searchEngine", Kind::Pattern(engine_id), SettingValue::Text("google".into());
    CustomSiteSearches = "search.customSiteSearches", Kind::Pattern(custom_site_searches), SettingValue::Text("[]".into());
    CollapseBottomBar = "settings.collapseBottomBar", Kind::OptionalFlag, SettingValue::Bool(true);
    AutoOpenKeyboard = "settings.autoOpenKeyboard", Kind::Flag, SettingValue::Bool(false);
    FinishedOnboarding = "settings.finishedOnboarding", Kind::Flag, SettingValue::Bool(false);
    OnboardingStep = "onboarding.step", Kind::OptionalChoice(ONBOARDING_STEPS), SettingValue::Unset;
    ArchiveCardShown = "tabs.archiveCardShown", Kind::Flag, SettingValue::Bool(false);
    SwipeHintShown = "tabs.swipeHintShown", Kind::Flag, SettingValue::Bool(false);
    DeckGrid = "tabs.deckGrid", Kind::Flag, SettingValue::Bool(false);
    Color = "settings.color", Kind::OptionalChoice(COLORS), SettingValue::Unset;
    CustomTheme = "settings.customTheme", Kind::Json { longest: 16 * 1024 }, SettingValue::Unset;
    PresetThemes = "settings.presetThemes", Kind::Json { longest: 64 * 1024 }, SettingValue::Text("{}".into());
    DynamicColors = "settings.dynamicColors", Kind::OptionalFlag, SettingValue::Unset;
    MaterialYou = "settings.materialYou", Kind::Flag, SettingValue::Bool(false);
    BarMatchesPage = "settings.barMatchesPage", Kind::Flag, SettingValue::Bool(true);
    BarTint = "settings.barTint", Kind::Choice(BAR_TINTS), SettingValue::Text("none".into());
    TintNewTabMenu = "settings.tintNewTabMenu", Kind::Flag, SettingValue::Bool(false);
    InterfaceStyle = "settings.interfaceStyle", Kind::Choice(INTERFACE), SettingValue::Text("glass".into());
    SchemeChoice = "settings.schemeChoice", Kind::Choice(SCHEMES), SettingValue::Text("matchMac".into());
    ReaderSizeStep = "reader.sizeStep", Kind::Number { min: 0.0, max: 6.0, step: 1.0 }, SettingValue::Number(2.0);
    KeyboardHeights = "search.keyboardHeights", Kind::Pattern(keyboard_heights), SettingValue::Text(String::new());
    ReaderSerif = "reader.serif", Kind::Flag, SettingValue::Bool(true);
    ReaderTheme = "reader.theme", Kind::OptionalChoice(READER_THEMES), SettingValue::Unset;
    PageBorder = "browsing.pageBorder", Kind::Flag, SettingValue::Bool(true);
    PageCornerRadius = "browsing.pageCornerRadius", Kind::Number { min: 0.0, max: 24.0, step: 1.0 }, SettingValue::Number(16.0);
    GlassClarity = "settings.glassClarity", Kind::Number { min: 0.0, max: 1.0, step: 0.01 }, SettingValue::Number(0.5);
    AutoPictureInPicture = "media.autoPictureInPicture", Kind::Flag, SettingValue::Bool(true);
    KeepsPlaying = "media.keepsPlaying", Kind::Flag, SettingValue::Bool(true);
    MiniPlayer = "media.miniPlayer", Kind::Flag, SettingValue::Bool(true);
    MiniPlayerEverySpace = "media.miniPlayerEverySpace", Kind::Flag, SettingValue::Bool(false);
    MediaSkipSeconds = "media.skipSeconds", Kind::Choice(SKIP_SECONDS), SettingValue::Text("15".into());
    ClearDataOnExit = "privacy.clearDataOnExit", Kind::Flag, SettingValue::Bool(false);
    ClearDataOnExitPending = "privacy.clearDataOnExitPending", Kind::Flag, SettingValue::Bool(false);
    HiddenHistory = "library.hiddenHistory", Kind::Json { longest: 256 * 1024 }, SettingValue::Unset;
    BlockingEnabled = "blocking.enabled", Kind::Flag, SettingValue::Bool(true);
    BlockingAds = "blocking.ads", Kind::Flag, SettingValue::Bool(true);
    BlockingTrackers = "blocking.trackers", Kind::Flag, SettingValue::Bool(true);
    BlockingCookieBanners = "blocking.cookieBanners", Kind::Flag, SettingValue::Bool(true);
    BlockingExemptHosts = "blocking.exemptHosts", Kind::Pattern(host_list), SettingValue::Text("[]".into());
    FilterSelection = "filters.selection", Kind::Pattern(id_list), SettingValue::Unset;
    MyFilters = "filters.myFilters", Kind::Text { longest: 1024 * 1024 }, SettingValue::Text(String::new());
    TranslateLanguage = "browsing.translateLanguage", Kind::Pattern(language_code), SettingValue::Unset;
    PageSummaries = "pageSummaries.enabled", Kind::Flag, SettingValue::Bool(true);
    TalkToMe = "talkToMe.enabled", Kind::Flag, SettingValue::Bool(false);
    TalkToMeVoice = "talkToMe.voice", Kind::Text { longest: 64 }, SettingValue::Text("Harper".into());
    TalkToMeSpeed = "talkToMe.speed", Kind::Number { min: 0.5, max: 3.0, step: 0.05 }, SettingValue::Number(1.0);
    TelemetrySharing = "telemetry.sharing", Kind::Choice(ON_OFF), SettingValue::Text("off".into());
    LegacySettled = "legacy.settled", Kind::OptionalChoice(LEGACY_SETTLED), SettingValue::Unset;
}

impl SettingKey {
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.key() == key)
    }

    #[must_use]
    pub fn parse(self, raw: &str) -> Option<SettingValue> {
        match self.kind() {
            Kind::Flag | Kind::OptionalFlag => match raw {
                "true" => Some(SettingValue::Bool(true)),
                "false" => Some(SettingValue::Bool(false)),
                _ => None,
            },
            Kind::Choice(choices) | Kind::OptionalChoice(choices) => choices
                .contains(&raw)
                .then(|| SettingValue::Text(raw.to_owned())),
            Kind::Number { min, max, step } => {
                let looks_numeric = !raw.is_empty()
                    && raw.len() <= 24
                    && raw
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, '-' | '.'));
                let number: f64 = raw.parse().ok().filter(|_| looks_numeric)?;
                number
                    .is_finite()
                    .then(|| SettingValue::Number(clamp_number(number, min, max, step)))
            }
            Kind::Text { longest } => (raw.len() <= longest && !raw.contains('\0'))
                .then(|| SettingValue::Text(raw.to_owned())),
            Kind::Json { longest } => (raw.len() <= longest
                && serde_json::from_str::<serde_json::Value>(raw).is_ok())
            .then(|| SettingValue::Text(raw.to_owned())),
            Kind::Pattern(accepts) => accepts(raw).then(|| SettingValue::Text(raw.to_owned())),
        }
    }

    pub fn validate(self, value: &SettingValue) -> StoreResult<Option<String>> {
        let serialized = match value {
            SettingValue::Unset => return Ok(None),
            SettingValue::Bool(flag) => flag.to_string(),
            SettingValue::Number(number) => {
                if !number.is_finite() {
                    return Err(StoreError::Invalid("setting number"));
                }
                format_number(*number)
            }
            SettingValue::Text(text) => text.clone(),
        };
        match self.parse(&serialized) {
            Some(parsed) => Ok(Some(match parsed {
                SettingValue::Number(n) => format_number(n),
                _ => serialized,
            })),
            None => Err(StoreError::Invalid("setting value")),
        }
    }
}

fn clamp_number(number: f64, min: f64, max: f64, step: f64) -> f64 {
    let clamped = number.clamp(min, max);
    if step > 0.0 {
        let steps = ((clamped - min) / step).round();
        (min + steps * step).clamp(min, max)
    } else {
        clamped
    }
}

fn format_number(number: f64) -> String {
    let rounded = (number * 1_000_000.0).round() / 1_000_000.0;
    if rounded.fract() == 0.0 && rounded.abs() < 1e15 {
        format!("{rounded:.0}")
    } else {
        rounded.to_string()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    values: HashMap<SettingKey, SettingValue>,
}

impl Settings {
    pub fn load(conn: &Connection) -> StoreResult<Self> {
        let mut statement = conn.prepare("SELECT key, value FROM settings")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut values = HashMap::new();
        for row in rows {
            let (key, raw) = row?;
            if let Some(key) = SettingKey::from_key(&key)
                && let Some(value) = key.parse(&raw)
            {
                values.insert(key, value);
            }
        }
        Ok(Self { values })
    }

    #[must_use]
    pub fn get(&self, key: SettingKey) -> SettingValue {
        self.values
            .get(&key)
            .cloned()
            .unwrap_or_else(|| key.default_value())
    }

    #[must_use]
    pub fn is_explicit(&self, key: SettingKey) -> bool {
        self.values.contains_key(&key)
    }

    pub fn set(&mut self, key: SettingKey, value: &SettingValue) -> StoreResult<Option<String>> {
        let stored = key.validate(value)?;
        match &stored {
            Some(raw) => {
                if let Some(parsed) = key.parse(raw) {
                    self.values.insert(key, parsed);
                }
            }
            None => {
                self.values.remove(&key);
            }
        }
        Ok(stored)
    }

    #[must_use]
    pub fn all(&self) -> Vec<(SettingKey, SettingValue, bool)> {
        SettingKey::ALL
            .iter()
            .map(|key| (*key, self.get(*key), self.is_explicit(*key)))
            .collect()
    }
}

pub fn write_setting(
    tx: &Transaction<'_>,
    key: SettingKey,
    stored: Option<&str>,
) -> StoreResult<()> {
    match stored {
        Some(raw) => tx.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key.key(), raw],
        )?,
        None => tx.execute("DELETE FROM settings WHERE key = ?1", params![key.key()])?,
    };
    Ok(())
}

pub fn read_meta(conn: &Connection, key: &str) -> StoreResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn write_meta(tx: &Transaction<'_>, key: &str, value: &str) -> StoreResult<()> {
    tx.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_unique_and_its_default_validates() {
        let mut seen = std::collections::HashSet::new();
        for key in SettingKey::ALL {
            assert!(seen.insert(key.key()), "{}", key.key());
            assert!(key.validate(&key.default_value()).is_ok(), "{}", key.key());
        }
    }

    #[test]
    fn auto_archive_defaults_to_one_day() {
        assert_eq!(
            Settings::default().get(SettingKey::AutoArchiveInterval),
            SettingValue::Text("day".into())
        );
    }

    #[test]
    fn numbers_are_clamped_and_stepped() {
        assert_eq!(
            SettingKey::PageCornerRadius.parse("99"),
            Some(SettingValue::Number(24.0))
        );
        assert_eq!(
            SettingKey::GlassClarity.parse("0.333"),
            Some(SettingValue::Number(0.33))
        );
        assert_eq!(SettingKey::GlassClarity.parse("NaN"), None);
        assert_eq!(SettingKey::ReaderSizeStep.parse("1e3"), None);
    }

    #[test]
    fn invalid_values_are_refused() {
        let mut settings = Settings::default();
        assert!(
            settings
                .set(
                    SettingKey::NightShade,
                    &SettingValue::Text("sometimes".into())
                )
                .is_err()
        );
        assert!(
            settings
                .set(
                    SettingKey::KeyboardHeights,
                    &SettingValue::Text("1x1=1;2x2=2;3x3=3;4x4=4;5x5=5".into())
                )
                .is_err()
        );
        assert!(
            settings
                .set(
                    SettingKey::BlockingExemptHosts,
                    &SettingValue::Text("[\"a\u{0}\"]".into())
                )
                .is_err()
        );
        assert_eq!(
            settings
                .set(
                    SettingKey::KeyboardHeights,
                    &SettingValue::Text("390x844=336".into())
                )
                .unwrap()
                .as_deref(),
            Some("390x844=336")
        );
    }

    #[test]
    fn adaptive_dark_sites_and_site_searches_only_take_clean_lists() {
        assert_eq!(
            SettingKey::AdaptiveDarkSites.parse(r#"{"a.example":true,"b.example":false}"#),
            Some(SettingValue::Text(
                r#"{"a.example":true,"b.example":false}"#.into()
            ))
        );
        assert_eq!(
            SettingKey::AdaptiveDarkSites.parse(r#"{"A.example":true}"#),
            None
        );
        assert_eq!(SettingKey::AdaptiveDarkSites.parse(r#"{"a b":true}"#), None);
        assert_eq!(
            SettingKey::AdaptiveDarkSites.parse(r#"{"a.example":1}"#),
            None
        );
        let good =
            r#"[{"id":"s1","name":"Docs","keyword":"docs","url":"https://docs.example/?q=%s"}]"#;
        assert!(SettingKey::CustomSiteSearches.parse(good).is_some());
        let shouting = good.replace("\"docs\"", "\"DOCS\"");
        assert_eq!(SettingKey::CustomSiteSearches.parse(&shouting), None);
        let script = good.replace("https://docs.example/?q=%s", "javascript:%s");
        assert_eq!(SettingKey::CustomSiteSearches.parse(&script), None);
        assert_eq!(SettingKey::CustomSiteSearches.parse("{}"), None);
    }

    #[test]
    fn unset_returns_the_default() {
        let mut settings = Settings::default();
        settings
            .set(SettingKey::NightShade, &SettingValue::Text("always".into()))
            .unwrap();
        assert!(settings.is_explicit(SettingKey::NightShade));
        settings
            .set(SettingKey::NightShade, &SettingValue::Unset)
            .unwrap();
        assert_eq!(
            settings.get(SettingKey::NightShade),
            SettingValue::Text("disabled".into())
        );
    }
}
