use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::ids::ProfileId;
use crate::new_tab_home::home_url;
use crate::settings::{NewTabOpens, Settings};
use crate::state::BrowserState;
use crate::windows::WindowKind;

pub const LIST_WAIT: Duration = Duration::from_secs(3);
pub const MAX_WAITERS: usize = 32;
const MAX_PAGE_PATH: usize = 1024;
const EXTENSION_SCHEME: &str = "chrome-extension://";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewTabCandidate {
    pub id: String,
    pub enabled: bool,
    pub new_tab_page: Option<String>,
    pub new_tab_rank: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewTabVia {
    Address,
    Override,
}

impl NewTabVia {
    pub const fn count_field(self) -> &'static str {
        match self {
            NewTabVia::Address => "new_tab_extension_addresses",
            NewTabVia::Override => "new_tab_extension_overrides",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewTabChoice {
    pub url: Option<String>,
    pub via: Option<NewTabVia>,
    pub waits: bool,
}

impl NewTabChoice {
    const NONE: NewTabChoice = NewTabChoice {
        url: None,
        via: None,
        waits: false,
    };

    pub fn without_extensions(settings: &Settings) -> NewTabChoice {
        new_tab_choice(settings, None, &HashMap::new())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTabPlace {
    pub profile: ProfileId,
    pub private: bool,
}

pub fn new_tab_place(
    state: &BrowserState,
    window: Option<&str>,
    profile: Option<&ProfileId>,
) -> Option<NewTabPlace> {
    let shown = window.and_then(|id| state.window(id));
    let own = profile.or(shown.map(|w| &w.profile_id))?;
    Some(NewTabPlace {
        profile: own.clone(),
        private: shown.is_some_and(|w| w.kind == WindowKind::Incognito) || own.is_incognito(),
    })
}

pub fn is_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

pub fn extension_address_id(url: &str) -> Option<&str> {
    let rest = url.strip_prefix(EXTENSION_SCHEME)?;
    let id = rest.get(..32)?;
    let after = &rest[32..];
    (is_extension_id(id) && (after.is_empty() || after.starts_with(['/', '?', '#']))).then_some(id)
}

fn unsafe_path_character(c: char) -> bool {
    c == '\\'
        || c.is_whitespace()
        || c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}')
}

fn starts_with_scheme(path: &str) -> bool {
    let mut chars = path.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}

pub fn same_page_address(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return !a.is_empty();
    }
    let canonical = |text: &str| url::Url::parse(text).ok().map(String::from);
    matches!((canonical(a), canonical(b)), (Some(a), Some(b)) if a == b)
}

pub fn extension_new_tab_page(ext: &NewTabCandidate) -> Option<String> {
    let path = ext.new_tab_page.as_deref()?;
    if !ext.enabled || !is_extension_id(&ext.id) {
        return None;
    }
    let relative = path.trim_start_matches('/');
    if relative.is_empty()
        || relative.encode_utf16().count() > MAX_PAGE_PATH
        || relative.chars().any(unsafe_path_character)
        || starts_with_scheme(relative)
    {
        return None;
    }
    let file = relative.split(['?', '#']).next().unwrap_or_default();
    if file.is_empty()
        || file
            .split('/')
            .any(|part| part == ".." || part == "." || part.is_empty())
    {
        return None;
    }
    Some(format!("{EXTENSION_SCHEME}{}/{relative}", ext.id))
}

fn rank_of(ext: &NewTabCandidate) -> f64 {
    ext.new_tab_rank
        .filter(|rank| rank.is_finite())
        .unwrap_or(-1.0)
}

pub fn chrome_new_tab_override(list: &[NewTabCandidate]) -> Option<String> {
    let mut best: Option<(String, f64)> = None;
    for ext in list {
        if let Some(url) = extension_new_tab_page(ext)
            && best.as_ref().is_none_or(|(_, rank)| rank_of(ext) < *rank)
        {
            best = Some((url, rank_of(ext)));
        }
    }
    best.map(|(url, _)| url)
}

pub type NewTabLists = HashMap<ProfileId, Vec<NewTabCandidate>>;

pub fn new_tab_choice(
    settings: &Settings,
    place: Option<&NewTabPlace>,
    lists: &NewTabLists,
) -> NewTabChoice {
    let custom = home_url(settings);
    let extension_id = custom.as_deref().and_then(extension_address_id);
    if let Some(custom) = &custom
        && extension_id.is_none()
    {
        return NewTabChoice {
            url: Some(custom.clone()),
            via: None,
            waits: false,
        };
    }
    if custom.is_none() && settings.new_tab_opens() != NewTabOpens::Page {
        return NewTabChoice::NONE;
    }
    let Some(place) = place.filter(|place| !place.private) else {
        return NewTabChoice::NONE;
    };
    let Some(list) = lists.get(&place.profile) else {
        return NewTabChoice {
            url: None,
            via: None,
            waits: true,
        };
    };
    if let Some(id) = extension_id {
        return if list.iter().any(|ext| ext.id == id && ext.enabled) {
            NewTabChoice {
                url: custom,
                via: Some(NewTabVia::Address),
                waits: false,
            }
        } else {
            NewTabChoice::NONE
        };
    }
    match chrome_new_tab_override(list) {
        Some(url) => NewTabChoice {
            url: Some(url),
            via: Some(NewTabVia::Override),
            waits: false,
        },
        None => NewTabChoice::NONE,
    }
}

pub fn manifest_new_tab_page(manifest: &Value) -> Option<String> {
    manifest
        .get("chrome_url_overrides")
        .and_then(|overrides| overrides.get("newtab"))
        .and_then(Value::as_str)
        .filter(|page| !page.is_empty())
        .map(str::to_owned)
}

pub fn new_tab_override_ranks(preferences: &Value) -> HashMap<String, f64> {
    let entries = preferences
        .get("extensions")
        .and_then(|extensions| extensions.get("chrome_url_overrides"))
        .and_then(|overrides| overrides.get("newtab"))
        .and_then(Value::as_array);
    let mut ranks = HashMap::new();
    let mut rank = 0.0;
    for entry in entries.into_iter().flatten() {
        let Some(address) = entry.get("entry").and_then(Value::as_str) else {
            continue;
        };
        let Some(host) = url::Url::parse(address)
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
        else {
            continue;
        };
        if !is_extension_id(&host) || ranks.contains_key(&host) {
            continue;
        }
        ranks.insert(host, rank);
        rank += 1.0;
    }
    ranks
}

struct Waiter<T> {
    profile: ProfileId,
    at: Instant,
    done: T,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ListWait<T> {
    Ready(T),
    Waiting { evicted: Option<T> },
    Refused(T),
}

pub struct NewTabExtensions<T> {
    lists: NewTabLists,
    waiters: VecDeque<Waiter<T>>,
}

impl<T> Default for NewTabExtensions<T> {
    fn default() -> Self {
        NewTabExtensions {
            lists: HashMap::new(),
            waiters: VecDeque::new(),
        }
    }
}

impl<T> NewTabExtensions<T> {
    pub fn lists(&self) -> &NewTabLists {
        &self.lists
    }

    pub fn knows(&self, profile: &ProfileId) -> bool {
        self.lists.contains_key(profile)
    }

    pub fn forget_list(&mut self, profile: &ProfileId) {
        self.lists.remove(profile);
    }

    pub fn choice(&self, settings: &Settings, place: Option<&NewTabPlace>) -> NewTabChoice {
        new_tab_choice(settings, place, &self.lists)
    }

    pub fn set_list(
        &mut self,
        profile: ProfileId,
        list: Vec<NewTabCandidate>,
        now: Instant,
    ) -> (Vec<T>, Vec<T>) {
        let mut due = Vec::new();
        let mut expired = Vec::new();
        for waiter in self.take_waiters(&profile) {
            if now.saturating_duration_since(waiter.at) <= LIST_WAIT {
                due.push(waiter.done);
            } else {
                expired.push(waiter.done);
            }
        }
        self.lists.insert(profile, list);
        (due, expired)
    }

    pub fn when_listed(
        &mut self,
        place: Option<&NewTabPlace>,
        done: T,
        now: Instant,
    ) -> ListWait<T> {
        let Some(place) = place.filter(|place| !place.private) else {
            return ListWait::Refused(done);
        };
        if self.knows(&place.profile) {
            return ListWait::Ready(done);
        }
        self.waiters.push_back(Waiter {
            profile: place.profile.clone(),
            at: now,
            done,
        });
        let evicted = if self.waiters.len() > MAX_WAITERS {
            self.waiters.pop_front().map(|waiter| waiter.done)
        } else {
            None
        };
        ListWait::Waiting { evicted }
    }

    pub fn cancel_waiter(&mut self, matches: impl Fn(&T) -> bool) -> bool {
        let before = self.waiters.len();
        self.waiters.retain(|waiter| !matches(&waiter.done));
        self.waiters.len() != before
    }

    pub fn waiting(&self) -> usize {
        self.waiters.len()
    }

    pub fn has_waiter(&self, profile: &ProfileId) -> bool {
        self.waiters.iter().any(|waiter| &waiter.profile == profile)
    }

    pub fn drain_expired(&mut self, now: Instant) -> Vec<T> {
        let mut expired = Vec::new();
        let mut active = VecDeque::with_capacity(self.waiters.len());
        for waiter in self.waiters.drain(..) {
            if now.saturating_duration_since(waiter.at) <= LIST_WAIT {
                active.push_back(waiter);
            } else {
                expired.push(waiter.done);
            }
        }
        self.waiters = active;
        expired
    }

    pub fn drain_waiters(&mut self) -> Vec<T> {
        self.waiters.drain(..).map(|waiter| waiter.done).collect()
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.waiters
            .iter()
            .map(|waiter| waiter.at + LIST_WAIT)
            .min()
    }

    fn take_waiters(&mut self, profile: &ProfileId) -> Vec<Waiter<T>> {
        let (taken, waiting) = self
            .waiters
            .drain(..)
            .partition(|waiter| &waiter.profile == profile);
        self.waiters = VecDeque::from(waiting);
        taken
    }

    pub fn forget_profile(&mut self, profile: &ProfileId) -> Vec<T> {
        self.lists.remove(profile);
        self.take_waiters(profile)
            .into_iter()
            .map(|waiter| waiter.done)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn same_page_address_compares_canonical_urls() {
        let page = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/newtab.html";
        for same in [
            page,
            "  chrome-extension://abcdefghijklmnopabcdefghijklmnop/newtab.html  ",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/./newtab.html",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/x/../newtab.html",
            "CHROME-EXTENSION://abcdefghijklmnopabcdefghijklmnop/newtab.html",
        ] {
            assert!(super::same_page_address(same, page), "{same}");
        }
        for other in [
            "",
            "newtab.html",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/other.html",
            "chrome-extension://bbcdefghijklmnopabcdefghijklmnop/newtab.html",
        ] {
            assert!(!super::same_page_address(other, page), "{other}");
        }
        assert!(!super::same_page_address("", ""));
    }

    use super::*;
    use crate::settings::{SettingsMeta, SettingsPatch};
    use serde_json::json;

    const CADRAN: &str = "aeblfdkhhhdcdjpifhhbdiojplfjncoa";
    const SPEED_DIAL: &str = "imfeikbeimbfpmgfkkmjekabdehiiajc";

    fn extension(id: &str, page: Option<&str>) -> NewTabCandidate {
        NewTabCandidate {
            id: id.to_owned(),
            enabled: true,
            new_tab_page: page.map(str::to_owned),
            new_tab_rank: None,
        }
    }

    fn ranked(id: &str, page: &str, rank: f64) -> NewTabCandidate {
        NewTabCandidate {
            new_tab_rank: Some(rank),
            ..extension(id, Some(page))
        }
    }

    fn settings(patch: SettingsPatch) -> Settings {
        let mut settings = Settings::default();
        settings.apply(&mut SettingsMeta::default(), &patch, false, false);
        settings
    }

    fn place(private: bool) -> NewTabPlace {
        NewTabPlace {
            profile: ProfileId::default_profile(),
            private,
        }
    }

    fn lists(list: Vec<NewTabCandidate>) -> NewTabLists {
        HashMap::from([(ProfileId::default_profile(), list)])
    }

    fn page(id: &str, path: &str) -> String {
        format!("chrome-extension://{id}/{path}")
    }

    #[test]
    fn the_override_path_stays_inside_its_extension() {
        assert_eq!(
            extension_new_tab_page(&extension(CADRAN, Some("/app/app.html"))),
            Some(page(CADRAN, "app/app.html"))
        );
        assert_eq!(
            extension_new_tab_page(&extension(CADRAN, Some("index.html#home"))),
            Some(page(CADRAN, "index.html#home"))
        );
        assert_eq!(
            extension_new_tab_page(&extension(CADRAN, Some("dial.html?x=../y"))),
            Some(page(CADRAN, "dial.html?x=../y"))
        );
        let long = "a".repeat(2000);
        let refused = [
            "../other/page.html",
            "app/../../page.html",
            "./page.html",
            "app//page.html",
            "app/.",
            "",
            "/",
            "///",
            "?q",
            "#top",
            "https://evil.example/",
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,hi",
            "file:///etc/passwd",
            "chrome://settings",
            "chrome-extension://imfeikbeimbfpmgfkkmjekabdehiiajc/dial.html",
            "a+b.c-d:x",
            "a b.html",
            "a\\b.html",
            "a\nb.html",
            "a\tb.html",
            "a\rb.html",
            "a\u{0}b.html",
            "a\u{7f}b.html",
            "a\u{85}b.html",
            "a\u{9f}b.html",
            "a\u{a0}b.html",
            "a\u{2028}b.html",
            "a\u{2029}b.html",
            "a\u{feff}b.html",
            "a\u{3000}b.html",
            long.as_str(),
        ];
        for value in refused {
            assert_eq!(
                extension_new_tab_page(&extension(CADRAN, Some(value))),
                None,
                "{value:?}"
            );
        }
        let at_limit = "a".repeat(1024);
        assert!(extension_new_tab_page(&extension(CADRAN, Some(&at_limit))).is_some());
        let wide = "é".repeat(1025);
        assert_eq!(
            extension_new_tab_page(&extension(CADRAN, Some(&wide))),
            None
        );
    }

    #[test]
    fn hostile_manifest_values_open_nothing_outside_the_extension() {
        let hostile = [
            "//evil.example/x.html",
            "\\\\evil.example\\x.html",
            "%2e%2e/x.html",
            "..%2fx.html",
            "\u{202e}lmth.x",
            "x.html\u{0}.png",
            "  dial.html",
            "dial.html ",
            "vbscript:msgbox",
            "blob:https://a.example/x",
            "about:blank",
            "ardia://settings",
            "\u{1f600}.html",
            "<script>alert(1)</script>",
            "'\"><img src=x>",
        ];
        let prefix = format!("chrome-extension://{CADRAN}/");
        for value in hostile {
            if let Some(url) = extension_new_tab_page(&extension(CADRAN, Some(value))) {
                assert!(url.starts_with(&prefix), "{value:?} -> {url}");
                let parsed = url::Url::parse(&url).expect("parses");
                assert_eq!(parsed.host_str(), Some(CADRAN), "{value:?} -> {url}");
                assert!(!url.chars().any(char::is_whitespace), "{value:?}");
                assert!(!url.contains('\\'), "{value:?}");
            }
        }
        for id in [
            "short",
            "aeblfdkhhhdcdjpifhhbdiojplfjncoa/x",
            "AEBLFDKHHHDCDJPIFHHBDIOJPLFJNCOA",
            "aeblfdkhhhdcdjpifhhbdiojplfjncoz",
            "",
            "../../../../etc",
        ] {
            assert_eq!(
                extension_new_tab_page(&extension(id, Some("dial.html"))),
                None,
                "{id:?}"
            );
        }
    }

    #[test]
    fn a_disabled_extension_or_one_without_an_override_opens_nothing() {
        let off = NewTabCandidate {
            enabled: false,
            ..extension(SPEED_DIAL, Some("dial.html"))
        };
        assert_eq!(extension_new_tab_page(&off), None);
        assert_eq!(
            chrome_new_tab_override(&[extension(CADRAN, None), off]),
            None
        );
        let choice = new_tab_choice(
            &Settings::default(),
            Some(&place(false)),
            &lists(vec![
                extension(CADRAN, None),
                NewTabCandidate {
                    enabled: false,
                    ..extension(SPEED_DIAL, Some("dial.html"))
                },
            ]),
        );
        assert_eq!(choice, NewTabChoice::default());
    }

    #[test]
    fn chromium_order_wins_and_an_entry_missing_from_preferences_is_newest() {
        let list = [
            ranked(CADRAN, "cadran.html", 1.0),
            ranked(SPEED_DIAL, "dial.html", 0.0),
        ];
        assert_eq!(
            chrome_new_tab_override(&list),
            Some(page(SPEED_DIAL, "dial.html"))
        );
        let fresh = [
            ranked(CADRAN, "cadran.html", 0.0),
            extension(SPEED_DIAL, Some("dial.html")),
        ];
        assert_eq!(
            chrome_new_tab_override(&fresh),
            Some(page(SPEED_DIAL, "dial.html"))
        );
        let unranked_first = [
            extension(CADRAN, Some("cadran.html")),
            ranked(SPEED_DIAL, "dial.html", 0.0),
        ];
        assert_eq!(
            chrome_new_tab_override(&unranked_first),
            Some(page(CADRAN, "cadran.html"))
        );
        let tied = [
            extension(CADRAN, Some("cadran.html")),
            extension(SPEED_DIAL, Some("dial.html")),
        ];
        assert_eq!(
            chrome_new_tab_override(&tied),
            Some(page(CADRAN, "cadran.html"))
        );
        let not_finite = [
            ranked(CADRAN, "cadran.html", 0.0),
            ranked(SPEED_DIAL, "dial.html", f64::NAN),
        ];
        assert_eq!(
            chrome_new_tab_override(&not_finite),
            Some(page(SPEED_DIAL, "dial.html"))
        );
        let refused_first = [
            ranked(CADRAN, "../x.html", 0.0),
            ranked(SPEED_DIAL, "dial.html", 1.0),
        ];
        assert_eq!(
            chrome_new_tab_override(&refused_first),
            Some(page(SPEED_DIAL, "dial.html"))
        );
    }

    #[test]
    fn preferences_rank_each_extension_by_its_first_entry() {
        let prefs = json!({"extensions": {"chrome_url_overrides": {"newtab": [
            {"entry": format!("chrome-extension://{SPEED_DIAL}/dial.html"), "active": true},
            {"entry": "https://evil.example/"},
            {"entry": 7},
            "loose",
            {"entry": format!("chrome-extension://{}/x.html", CADRAN.to_uppercase())},
            {"entry": format!("chrome-extension://{SPEED_DIAL}/again.html")},
        ]}}});
        let ranks = new_tab_override_ranks(&prefs);
        assert_eq!(ranks.get(SPEED_DIAL), Some(&0.0));
        assert_eq!(ranks.get(CADRAN), Some(&1.0));
        assert_eq!(ranks.len(), 2);
        assert!(new_tab_override_ranks(&json!({})).is_empty());
        assert!(
            new_tab_override_ranks(
                &json!({"extensions": {"chrome_url_overrides": {"newtab": {}}}})
            )
            .is_empty()
        );
    }

    #[test]
    fn the_manifest_override_is_a_non_empty_string() {
        assert_eq!(
            manifest_new_tab_page(&json!({"chrome_url_overrides": {"newtab": "dial.html"}})),
            Some("dial.html".to_owned())
        );
        for manifest in [
            json!({}),
            json!({"chrome_url_overrides": {"newtab": ""}}),
            json!({"chrome_url_overrides": {"newtab": 3}}),
            json!({"chrome_url_overrides": "dial.html"}),
            json!({"chrome_url_overrides": {"history": "h.html"}}),
        ] {
            assert_eq!(manifest_new_tab_page(&manifest), None, "{manifest}");
        }
    }

    #[test]
    fn a_custom_web_address_wins_and_command_bar_mode_keeps_the_bar() {
        let listed = lists(vec![extension(SPEED_DIAL, Some("dial.html"))]);
        let web = settings(SettingsPatch::new().set("newTabUrl", "example.com"));
        assert_eq!(
            new_tab_choice(&web, Some(&place(false)), &listed),
            NewTabChoice {
                url: Some("https://example.com".to_owned()),
                via: None,
                waits: false
            }
        );
        assert_eq!(
            new_tab_choice(&web, Some(&place(true)), &listed)
                .url
                .as_deref(),
            Some("https://example.com"),
            "a web address still opens in private windows"
        );
        assert_eq!(
            new_tab_choice(&web, None, &HashMap::new()).url.as_deref(),
            Some("https://example.com")
        );
        let bar = settings(SettingsPatch::new().set("newTabOpens", "commandBar"));
        assert_eq!(
            new_tab_choice(&bar, Some(&place(false)), &listed),
            NewTabChoice::default()
        );
        let minimal = settings(SettingsPatch::new().set("minimalismMode", true));
        assert_eq!(
            new_tab_choice(&minimal, Some(&place(false)), &listed),
            NewTabChoice::default()
        );
    }

    #[test]
    fn an_installed_extensions_override_opens_but_never_in_a_private_window() {
        let listed = lists(vec![extension(SPEED_DIAL, Some("dial.html"))]);
        assert_eq!(
            new_tab_choice(&Settings::default(), Some(&place(false)), &listed),
            NewTabChoice {
                url: Some(page(SPEED_DIAL, "dial.html")),
                via: Some(NewTabVia::Override),
                waits: false
            }
        );
        assert_eq!(
            new_tab_choice(&Settings::default(), Some(&place(true)), &listed),
            NewTabChoice::default()
        );
        assert_eq!(
            new_tab_choice(&Settings::default(), None, &listed),
            NewTabChoice::default()
        );
    }

    #[test]
    fn a_custom_extension_address_opens_only_while_that_extension_is_enabled() {
        let url = page(CADRAN, "app/app.html");
        let custom = settings(SettingsPatch::new().set("newTabUrl", url.as_str()));
        let upper = settings(SettingsPatch::new().set(
            "newTabUrl",
            url.replace("chrome-extension", "CHROME-EXTENSION").as_str(),
        ));
        for custom in [&custom, &upper] {
            assert_eq!(
                new_tab_choice(
                    custom,
                    Some(&place(false)),
                    &lists(vec![extension(CADRAN, None)])
                ),
                NewTabChoice {
                    url: Some(url.clone()),
                    via: Some(NewTabVia::Address),
                    waits: false
                }
            );
        }
        let disabled = NewTabCandidate {
            enabled: false,
            ..extension(CADRAN, None)
        };
        assert_eq!(
            new_tab_choice(&custom, Some(&place(false)), &lists(vec![disabled])),
            NewTabChoice::default(),
            "disabled"
        );
        assert_eq!(
            new_tab_choice(
                &custom,
                Some(&place(false)),
                &lists(vec![extension(SPEED_DIAL, Some("dial.html"))])
            ),
            NewTabChoice::default(),
            "uninstalled: its address falls back to the New Tab page, not to another extension's page"
        );
        assert_eq!(
            new_tab_choice(
                &custom,
                Some(&place(true)),
                &lists(vec![extension(CADRAN, None)])
            ),
            NewTabChoice::default(),
            "private"
        );
        assert_eq!(
            NewTabChoice::without_extensions(&custom),
            NewTabChoice::default()
        );
        for malformed in [
            "chrome-extension://short/app.html",
            "chrome-extension://zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz/app.html",
            "chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoax/app.html",
            "chrome-extension://",
        ] {
            let set = settings(SettingsPatch::new().set("newTabUrl", malformed));
            assert_eq!(
                new_tab_choice(
                    &set,
                    Some(&place(false)),
                    &lists(vec![extension(CADRAN, None)])
                ),
                NewTabChoice::default(),
                "{malformed}"
            );
        }
    }

    #[test]
    fn an_unknown_list_waits_and_a_known_empty_list_does_not() {
        let waiting = NewTabChoice {
            url: None,
            via: None,
            waits: true,
        };
        assert_eq!(
            new_tab_choice(&Settings::default(), Some(&place(false)), &HashMap::new()),
            waiting
        );
        let custom =
            settings(SettingsPatch::new().set("newTabUrl", page(CADRAN, "a.html").as_str()));
        assert_eq!(
            new_tab_choice(&custom, Some(&place(false)), &HashMap::new()),
            waiting
        );
        assert_eq!(
            new_tab_choice(
                &Settings::default(),
                Some(&place(false)),
                &lists(Vec::new())
            ),
            NewTabChoice::default()
        );
        assert_eq!(
            new_tab_choice(&Settings::default(), Some(&place(true)), &HashMap::new()),
            NewTabChoice::default()
        );
    }

    #[test]
    fn a_list_that_arrives_in_time_runs_its_waiters_and_a_late_one_drops_them() {
        let mut book: NewTabExtensions<u32> = NewTabExtensions::default();
        let now = Instant::now();
        let waiting = ListWait::Waiting { evicted: None };
        let home = place(false);
        let work = NewTabPlace {
            profile: ProfileId::new("work"),
            private: false,
        };
        assert_eq!(book.when_listed(Some(&home), 1, now), waiting);
        assert_eq!(book.when_listed(Some(&work), 2, now), waiting);
        let later = now + Duration::from_secs(1);
        assert_eq!(book.when_listed(Some(&home), 3, later), waiting);
        assert_eq!(
            book.when_listed(Some(&place(true)), 4, later),
            ListWait::Refused(4)
        );
        assert_eq!(book.waiting(), 3, "a private window never waits");
        let (ran, expired) = book.set_list(
            ProfileId::default_profile(),
            vec![extension(SPEED_DIAL, Some("dial.html"))],
            now + LIST_WAIT + Duration::from_millis(1),
        );
        assert_eq!(ran, vec![3], "the first waiter is older than 3 s");
        assert_eq!(expired, vec![1]);
        assert_eq!(book.waiting(), 1, "work still waits");
        assert_eq!(
            book.when_listed(Some(&home), 5, later),
            ListWait::Ready(5),
            "a known list answers at once"
        );
        assert_eq!(
            book.choice(&Settings::default(), Some(&home)).url,
            Some(page(SPEED_DIAL, "dial.html"))
        );
        assert_eq!(
            book.set_list(ProfileId::new("work"), Vec::new(), now + LIST_WAIT),
            (vec![2], Vec::new())
        );
        assert_eq!(book.waiting(), 0);
    }

    #[test]
    fn waiters_are_kept_by_age_up_to_32() {
        let mut book: NewTabExtensions<usize> = NewTabExtensions::default();
        let now = Instant::now();
        for n in 0usize..40 {
            assert_eq!(
                book.when_listed(Some(&place(false)), n, now),
                ListWait::Waiting {
                    evicted: n.checked_sub(MAX_WAITERS)
                }
            );
        }
        assert_eq!(book.waiting(), MAX_WAITERS);
        let (ran, expired) = book.set_list(ProfileId::default_profile(), Vec::new(), now);
        assert_eq!(ran, (8..40).collect::<Vec<_>>());
        assert!(expired.is_empty());
    }

    #[test]
    fn overridable_tabs_are_cancelled_one_by_one_and_capped() {
        let mut book = NewTabExtensions::default();
        let now = Instant::now();
        let home = place(false);
        book.when_listed(Some(&home), 1, now);
        book.when_listed(Some(&home), 2, now);
        assert!(book.cancel_waiter(|tab| *tab == 1));
        assert!(!book.cancel_waiter(|tab| *tab == 1));
        assert_eq!(book.waiting(), 1);
        for n in 10..50 {
            book.when_listed(Some(&home), n, now);
        }
        assert!(!book.cancel_waiter(|tab| *tab == 2));
        assert!(book.cancel_waiter(|tab| *tab == 18));
        book.when_listed(Some(&home), 18, now);
        for n in 50..63 {
            book.when_listed(Some(&home), n, now);
        }
        let forgotten = book.forget_profile(&home.profile);
        assert!(forgotten.contains(&49));
        assert!(
            forgotten.contains(&18),
            "watching again makes it the newest"
        );
        assert!(!book.has_waiter(&home.profile));
    }

    #[test]
    fn the_place_follows_the_window_unless_a_profile_is_given() {
        let state = BrowserState::default();
        assert_eq!(new_tab_place(&state, Some("missing"), None), None);
        let given = ProfileId::new("work");
        assert_eq!(
            new_tab_place(&state, Some("missing"), Some(&given)),
            Some(NewTabPlace {
                profile: given,
                private: false
            })
        );
        let private = ProfileId::incognito(
            &crate::ids::WindowId::new("w1"),
            &ProfileId::default_profile(),
        );
        assert!(new_tab_place(&state, None, Some(&private)).is_some_and(|p| p.private));
    }
}
