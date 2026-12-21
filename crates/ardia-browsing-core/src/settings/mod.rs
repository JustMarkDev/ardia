use std::collections::{BTreeMap, HashMap};
use std::fmt;

use ardia_omnibox::site_search::{CustomSiteSearch, custom_site_searches_from};

use crate::adaptive_dark;
use crate::archive::AutoArchiveInterval;

#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Unset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingError {
    InvalidNumber,
    InvalidValue,
}

impl SettingError {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::InvalidNumber => "setting number",
            Self::InvalidValue => "setting value",
        }
    }
}

impl fmt::Display for SettingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid {}", self.label())
    }
}

impl std::error::Error for SettingError {}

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

fn auto_archive_interval(raw: &str) -> bool {
    AutoArchiveInterval::from_key(raw).is_some()
}

#[must_use]
pub fn keyboard_heights(raw: &str) -> bool {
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

#[must_use]
pub fn host_list(raw: &str) -> bool {
    serde_json::from_str::<Vec<String>>(raw).is_ok_and(|hosts| {
        hosts.len() <= 10_000
            && hosts
                .iter()
                .all(|h| !h.is_empty() && h.len() <= 253 && !h.chars().any(char::is_control))
    })
}

#[must_use]
pub fn id_list(raw: &str) -> bool {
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

#[must_use]
pub fn engine_id(raw: &str) -> bool {
    ardia_omnibox::safety::is_clean_id(raw)
}

#[must_use]
pub fn language_code(raw: &str) -> bool {
    (2..=16).contains(&raw.len()) && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

settings! {
    AutoArchiveInterval = "tabs.autoArchiveInterval", Kind::Pattern(auto_archive_interval), SettingValue::Text(AutoArchiveInterval::Day.key().into());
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

    pub fn validate(self, value: &SettingValue) -> Result<Option<String>, SettingError> {
        let serialized = match value {
            SettingValue::Unset => return Ok(None),
            SettingValue::Bool(flag) => flag.to_string(),
            SettingValue::Number(number) => {
                if !number.is_finite() {
                    return Err(SettingError::InvalidNumber);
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
            None => Err(SettingError::InvalidValue),
        }
    }
}

#[must_use]
pub fn clamp_number(number: f64, min: f64, max: f64, step: f64) -> f64 {
    let clamped = number.clamp(min, max);
    if step > 0.0 {
        let steps = ((clamped - min) / step).round();
        (min + steps * step).clamp(min, max)
    } else {
        clamped
    }
}

#[must_use]
pub fn format_number(number: f64) -> String {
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
    #[must_use]
    pub fn from_pairs<K, V>(pairs: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let mut settings = Self::default();
        for (key, raw) in pairs {
            settings.insert_loaded(key.as_ref(), raw.as_ref());
        }
        settings
    }

    pub fn insert_loaded(&mut self, key: &str, raw: &str) -> bool {
        if let Some(setting_key) = SettingKey::from_key(key)
            && let Some(value) = setting_key.parse(raw)
        {
            self.values.insert(setting_key, value);
            return true;
        }
        false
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

    pub fn set(
        &mut self,
        key: SettingKey,
        value: &SettingValue,
    ) -> Result<Option<String>, SettingError> {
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

#[cfg(test)]
mod tests;
