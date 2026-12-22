use std::collections::BTreeSet;
use std::path::Path;

use ardia_state::ProfileId;
use ardia_state::persistence::session::LoadOptions;
use ardia_state::settings::{PeekModifier, RETIRED_SETTING_KEYS, Settings, SplitLinkModifier};
use ardia_state::shortcuts::{Platform, Shortcut, default_sources};
use serde_json::{Map, Value};

use crate::plugins::defaults::{CONFIG_FILE, CONFIG_SETTING_KEYS, same_value};
use excluded::EXCLUDED;

mod excluded;

const MAX_PROVIDERS: usize = 32;
const MAX_PROVIDER_ROWS: usize = 200;
const QUERY_SLOT: &str = "{query}";
const PROVIDER_ENTRY_KEYS: &[&str] = &["keyword", "title", "global", "rows", "url", "suggest"];
const ROW_KEYS: &[&str] = &["title", "url", "subtitle", "icon"];

pub const DESCRIBED: &[(&str, &str)] = &[
    ("warnBeforeQuitting", "must be true or false"),
    ("warnBeforeClosingWindow", "must be true or false"),
    ("restoreSession", "must be true or false"),
    ("restoreTabsUnloaded", "must be true or false"),
    ("separateDownloadFolders", "must be true or false"),
    ("searchEngine", "must be a string"),
    ("searchSuggestions", "must be true or false"),
    ("commandBarHistory", "must be true or false"),
    ("commandBarSwitchToTab", "must be true or false"),
    ("showSelectionSearch", "must be true or false"),
    ("blockNotificationRequests", "must be true or false"),
    ("tabLayout", "must be sidebar or top"),
    ("autoHideTabs", "must be true or false"),
    ("sidebarSide", "must be left or right"),
    ("hideToolbarWhileScrolling", "must be true or false"),
    ("newTabPosition", "must be top, bottom or nextToCurrent"),
    ("newTabButtonPosition", "must be top or bottom"),
    ("tabStripMode", "must be classic, simple or genius"),
    ("containerIndicator", "must be tint, lines or glossy"),
    ("showTabMenuButton", "must be true or false"),
    ("appLinksFirst", "must be true or false"),
    ("newTabOpens", "must be page or commandBar"),
    ("warnBeforeClosingLastTab", "must be true or false"),
    (
        "afterClosingTab",
        "must be previouslyActive, tabAbove or tabBelow",
    ),
    ("tabSwitcherOrder", "must be recent or inOrder"),
    ("tabSwitcherProfiles", "must be current or all"),
    ("tabSwitcherView", "must be thumbnails, compactList or none"),
    ("undoReopensClosedTab", "must be true or false"),
    ("warnBeforeMovingTabsToProfile", "must be true or false"),
    ("shareTabsAcrossWindows", "must be true or false"),
    ("tabReorderHaptics", "must be true or false"),
    ("swipeBetweenTabs", "must be true or false"),
    ("extendWebsiteColor", "must be true or false"),
    ("cmdClickCreatesTabGroup", "must be true or false"),
    ("optShiftClickOpensInGroup", "must be true or false"),
    ("peekModifier", "must be alt, shift or off"),
    ("peekLinksToOtherSites", "must be true or false"),
    ("newTabLinksOpenIn", "must be tab, peek or littleArdia"),
    (
        "switchToExistingTab",
        "must be off, sameWindow or everywhere",
    ),
    ("popupsOpenAsTabs", "must be true or false"),
    ("peekButtons", "must be top, left or right"),
    ("splitLinkModifier", "must be altShift or alt"),
    ("autoGroupMeetingTabs", "must be true or false"),
    (
        "cleanUpInactiveTabsAfterMinutes",
        "must be a number above 0 or null",
    ),
    ("suggestCleanUp", "must be true or false"),
    ("mutedSites", "must be a list of strings"),
    ("showUnreadCounts", "must be true or false"),
    ("showTopAppBadges", "must be true or false"),
    ("showTabHoverMenu", "must be true or false"),
    ("showFullUrlInTabHoverMenu", "must be true or false"),
    ("closedTopAppTiles", "must be true or false"),
    ("topAppFolders", "must be true or false"),
    ("unreadHiddenSites", "must be a list of strings"),
    ("neverTranslateSites", "must be an object"),
    ("developerModeSites", "must be an object"),
    ("pinnedTabsReopenAtPinnedUrl", "must be true or false"),
    ("autoPictureInPicture", "must be true or false"),
    ("pipCaptionSize", "must be a whole number from 75 to 140"),
    ("pipCaptionOpacity", "must be a whole number from 0 to 100"),
    ("pipCaptionWeight", "must be regular, medium, or bold"),
    ("pipCaptionPosition", "must be top or bottom"),
    ("pipCaptionLines", "must be 1, 2, or 3"),
    ("playingNowAcrossProfiles", "must be true or false"),
    ("sidebarMediaControls", "must be true or false"),
    ("commandScrollZoom", "must be true or false"),
    (
        "defaultPageZoom",
        "must be 0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75 or 2",
    ),
    ("blockAutoplayEverywhere", "must be true or false"),
    ("videoUpscaling", "must be true or false"),
    ("sidebarWidth", "must be a number above 0"),
    ("showSidebarButton", "must be true or false"),
    ("showClearButton", "must be true or false"),
    ("tidyTabs", "must be true or false"),
    ("balancedTopApps", "must be true or false"),
    ("selectedTabGlow", "must be full, soft or off"),
    (
        "interfaceScale",
        "must be 0.8, 0.85, 0.9, 0.95, 1, 1.05, 1.1, 1.15, 1.2, 1.25, 1.3, 1.35, 1.4, 1.45 or 1.5",
    ),
    ("language", "must be system, en or zh-Hans"),
    (
        "sidebarTextSize",
        "must be default, large, larger or a whole number of points from 11 to 20",
    ),
    ("sidebarTextContrast", "must be auto, standard or high"),
    ("selectedTopApp", "must be ring, fill or outline"),
    ("elementOutlines", "must be true or false"),
    ("interfaceStyle", "must be glass or classic"),
    ("windowButtons", "must be native, trafficLights or hidden"),
    ("glassTintWithTheme", "must be true or false"),
    ("glassTintAmount", "must be a number from 0 to 1"),
    ("appIconTintWithTheme", "must be true or false"),
    ("fadeUnloadedTabs", "must be true or false"),
    ("strikeSleepingTabs", "must be true or false"),
    ("warnBeforeClosingTabGroup", "must be true or false"),
    ("batterySaverWhen", "must be lowBattery, unplugged or never"),
    ("memorySaver", "must be true or false"),
    ("memorySaverMode", "must be moderate, balanced or maximum"),
    ("sleepUnusedTabsAfter", "must be never, 1h, 4h, 12h or 24h"),
    ("busyTabWarnings", "must be true or false"),
    ("loadProfilesWhenOpened", "must be true or false"),
    ("unloadProfilesAfter", "must be never, 5m, 15m, 1h or 2h"),
    ("keepActiveSites", "must be a list of strings"),
    ("extensionSidePanelWidth", "must be a number above 0"),
    ("showFullUrl", "must be true or false"),
    ("showBookmarks", "must be true or false"),
    ("bookmarksBar", "must be always, newTab or never"),
    ("bookmarksImportDismissed", "must be true or false"),
    ("copyUrlHintsShown", "must be a whole number"),
    ("appearance", "must be auto, light or dark"),
    ("adaptiveDarkMode", "must be true or false"),
    ("adaptiveDarkModeSites", "must be an object"),
    ("pageScrollBars", "must be system or thin"),
    ("addressBar", "must be toolbar or sidebar"),
    ("compactToolbar", "must be true or false"),
    ("addressBarButtons", "must be hover or always"),
    (
        "addressBarAction",
        "must be copyLink, bookmark, share or findOnPage",
    ),
    ("borderlessMode", "must be true or false"),
    ("tabCornerRadius", "must be a number from 0 to 20 or null"),
    ("minimalismMode", "must be true or false"),
    ("minimalismPinnedIcons", "must be letters or logos"),
    ("pageFrame", "must be a number from 0 to 12"),
    ("pageFrameZeroInFullScreen", "must be true or false"),
    ("pageFrameZeroWhenTabsHidden", "must be true or false"),
    ("dragWindowFromAnySite", "must be true or false"),
    ("slidingTabHighlight", "must be true or false"),
    (
        "commandBarPlacement",
        "must be field, centred or centredOnClick",
    ),
    ("newTabCommandBar", "must be expanded or compact"),
    ("commandBarShowPinned", "must be true, false or null"),
    ("spacesFollowAppearance", "must be true or false"),
    ("adaptTextToColor", "must be true or false"),
    ("showProfileDots", "must be true or false"),
    ("mouseButtonsSwitchProfiles", "must be true or false"),
    ("shortcuts", "must be an object"),
    ("mouseShortcuts", "must be an object"),
    ("mouseGestures", "must be true or false"),
    ("middleClickAutoscroll", "must be true or false"),
    ("openLinksInLittleArdia", "must be true or false"),
    ("openLinksInApps", "must be true or false"),
    ("littleArdiaOpensNewTabLinks", "must be true or false"),
    ("littleArdiaShortcutFromAnyApp", "must be true or false"),
    ("littleArdiaSize", "must be a list of 2 numbers above 0"),
    ("omniboxProviders", "must be a list of strings"),
    ("launchActions", "must be a list of strings"),
    ("commandBarStart", "must be an object"),
    ("pressMotion", "must be still or bounce"),
    ("folderStyle", "must be profile or neutral"),
    ("liveFolderIcon", "must be folder or service"),
    (
        "readerTextSize",
        "must be small, medium, large, larger or largest",
    ),
    ("readerFont", "must be serif or sans"),
];

#[derive(Debug, Default, PartialEq)]
pub struct ConfigSettings {
    pub values: Vec<(String, Value)>,
    pub problems: Vec<String>,
}

fn listed(words: &[String]) -> String {
    match words.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
    }
}

fn described(key: &str) -> &'static str {
    DESCRIBED
        .iter()
        .find(|(k, _)| *k == key)
        .map_or("has the wrong shape", |(_, d)| d)
}

pub fn read(
    doc: &Map<String, Value>,
    settings: &Settings,
    profiles: &[ProfileId],
) -> ConfigSettings {
    let Some(given) = doc.get("settings") else {
        return ConfigSettings::default();
    };
    let Some(given) = given.as_object() else {
        return ConfigSettings {
            values: Vec::new(),
            problems: vec![format!("{CONFIG_FILE}: settings must be an object")],
        };
    };
    checked(CONFIG_FILE, given, settings, profiles)
}

pub fn checked(
    label: &str,
    given: &Map<String, Value>,
    settings: &Settings,
    profiles: &[ProfileId],
) -> ConfigSettings {
    let mut out = ConfigSettings::default();
    for (key, value) in given {
        if EXCLUDED.contains(&key.as_str()) {
            out.problems
                .push(format!("{label}: {key} can't be set from a file"));
            continue;
        }
        if RETIRED_SETTING_KEYS.contains(&key.as_str()) {
            continue;
        }
        if !CONFIG_SETTING_KEYS.contains(&key.as_str()) {
            out.problems.push(format!("{label}: {key} isn't a setting"));
            continue;
        }
        if key == "shortcuts" {
            let current = serde_json::to_value(&settings.shortcuts)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            let (overrides, problems) = config_shortcuts(label, value, &current, profiles);
            out.problems.extend(problems);
            out.values.push((key.clone(), Value::Object(overrides)));
            continue;
        }
        if key == "omniboxProviders" {
            let (entries, problems) = provider_entries(value, "omniboxProviders");
            out.problems
                .extend(problems.into_iter().map(|p| format!("{label}: {p}")));
            out.values.push((key.clone(), Value::Array(entries)));
            continue;
        }
        let mut probe = settings.clone();
        if probe.set(key, value).is_err() {
            out.problems
                .push(format!("{label}: {key} {}", described(key)));
            continue;
        }
        if key == "launchActions"
            && let Some(entries) = value.as_array()
        {
            let bad: Vec<String> = entries
                .iter()
                .filter_map(Value::as_str)
                .filter_map(launch_action_problem)
                .collect();
            if !bad.is_empty() {
                out.problems
                    .push(format!("{label}: launchActions: {}", bad.join("; ")));
                continue;
            }
        }
        if key == "searchEngine" {
            let engines: Vec<String> = ardia_state::omnibox::engines::all_engines(
                &settings.custom_search_engines,
                &settings.extension_search_engines,
                &settings.custom_search_url,
            )
            .into_iter()
            .map(|e| e.id)
            .collect();
            if !value
                .as_str()
                .is_some_and(|v| engines.iter().any(|e| e == v))
            {
                out.problems.push(format!(
                    "{label}: searchEngine must name an existing engine ({})",
                    listed(&engines)
                ));
                continue;
            }
        }
        out.values.push((key.clone(), value.clone()));
    }
    keep_link_keys_apart(&mut out, settings);
    out
}

fn keep_link_keys_apart(out: &mut ConfigSettings, settings: &Settings) {
    let given = |key: &str| {
        out.values
            .iter()
            .find_map(|(k, v)| (k == key).then_some(v == "alt"))
    };
    let (peek, split) = (given("peekModifier"), given("splitLinkModifier"));
    if (peek.is_none() && split.is_none())
        || !peek.unwrap_or(settings.peek_modifier == PeekModifier::Alt)
        || !split.unwrap_or(settings.split_link_modifier == SplitLinkModifier::Alt)
    {
        return;
    }
    out.problems.push(format!(
        "{CONFIG_FILE}: peekModifier and splitLinkModifier can't both be alt; Peek keeps alt and split view uses altShift"
    ));
    out.values
        .retain(|(k, _)| k != "peekModifier" && k != "splitLinkModifier");
    out.values.push(("peekModifier".into(), "alt".into()));
    out.values
        .push(("splitLinkModifier".into(), "altShift".into()));
}

pub fn changed(values: &[(String, Value)], settings: &Settings) -> Vec<(String, Value)> {
    values
        .iter()
        .filter(|(key, value)| settings.get(key).is_none_or(|now| !same_value(value, &now)))
        .cloned()
        .collect()
}

pub(crate) fn launch_action_problem(entry: &str) -> Option<String> {
    if let Some(problem) = ardia_state::commands::refusal_of(entry) {
        return Some(problem);
    }
    let (command, arg) = match entry.split_once(':') {
        Some((command, arg)) => (command, Some(arg)),
        None => (entry, None),
    };
    let Some(found) = crate::control_methods::catalog_command(command) else {
        return Some(format!("{command} isn't a command"));
    };
    if crate::control_methods::decision(found) != crate::control_methods::Decision::Run {
        return Some(format!("{command} can't run from launchActions"));
    }
    let variants: Vec<&str> = found.spec().variants.iter().map(|v| v.arg).collect();
    match arg {
        Some(arg) if !variants.contains(&arg) => Some(if variants.is_empty() {
            format!("{command} takes no argument")
        } else {
            format!("{command} takes one of: {}", variants.join(", "))
        }),
        _ => None,
    }
}

fn modifier_glyph(word: &str) -> Option<&'static str> {
    Some(match word {
        "cmd" | "command" => "⌘",
        "opt" | "option" | "alt" => "⌥",
        "ctrl" | "control" => "⌃",
        "shift" => "⇧",
        "fn" => "🌐",
        _ => return None,
    })
}

fn key_glyph(word: &str) -> Option<String> {
    let lower = word.to_lowercase();
    let named = match lower.as_str() {
        "space" => "Space",
        "tab" => "⇥",
        "return" => "↩",
        "escape" => "⎋",
        "delete" => "⌫",
        "up" => "↑",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "home" => "↖",
        "end" => "↘",
        "pageup" => "⇞",
        "pagedown" => "⇟",
        _ => {
            let digits = lower.strip_prefix('f')?;
            let function = !digits.is_empty()
                && digits.len() <= 2
                && digits.chars().all(|c| c.is_ascii_digit());
            return function.then(|| lower.to_uppercase());
        }
    };
    Some(named.to_owned())
}

fn word_glyphs(text: &str) -> Option<String> {
    let (words, key) = text.rsplit_once('+')?;
    if key.is_empty() {
        return None;
    }
    let mut glyphs = String::new();
    for word in words.split('+') {
        glyphs.push_str(modifier_glyph(&word.to_lowercase())?);
    }
    glyphs.push_str(&key_glyph(key).unwrap_or_else(|| key.to_owned()));
    Some(glyphs)
}

pub fn parse_config_shortcut(text: &str) -> Option<Shortcut> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let glyphs = word_glyphs(trimmed)
        .or_else(|| key_glyph(trimmed))
        .unwrap_or_else(|| trimmed.to_owned());
    let chars: Vec<char> = glyphs.chars().collect();
    let modifiers = ['⌘', '⌥', '⌃', '⇧', '🌐'];
    let mut at = 0;
    while at + 1 < chars.len() && modifiers.contains(&chars[at]) {
        at += 1;
    }
    let name: String = chars[at..].iter().collect();
    if let Some(digits) = name.strip_prefix('F')
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
        && !digits.parse::<u8>().is_ok_and(|n| (1..=20).contains(&n))
    {
        return None;
    }
    if name.chars().count() == 1 && modifiers.contains(&name.chars().next()?) {
        return None;
    }
    Shortcut::parse_glyphs(&glyphs)
}

fn per_profile(id: &str) -> Option<(&str, &str)> {
    let (command, profile) = id.split_once(':')?;
    let named = matches!(command, "switchProfile" | "newLittleArdia")
        && (1..=64).contains(&profile.len())
        && profile
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    named.then_some((command, profile))
}

type Overrides = Map<String, Value>;

pub fn config_shortcuts(
    file: &str,
    given: &Value,
    current: &Overrides,
    profiles: &[ProfileId],
) -> (Overrides, Vec<String>) {
    let Some(given) = given.as_object() else {
        return (
            current.clone(),
            vec![format!(
                "{file}: shortcuts must be an object of command id to shortcut"
            )],
        );
    };
    let platform = Platform::current();
    let statics = default_sources(platform, &[]);
    let known = default_sources(platform, profiles);
    let mut overrides = current.clone();
    let mut problems = Vec::new();
    for (id, value) in given {
        let defaults: Option<Vec<Shortcut>> = statics
            .iter()
            .find(|s| s.id == *id)
            .map(|s| s.keys.clone())
            .or_else(|| {
                per_profile(id).map(|_| {
                    known
                        .iter()
                        .find(|s| s.id == *id)
                        .map(|s| s.keys.clone())
                        .unwrap_or_default()
                })
            });
        let Some(defaults) = defaults else {
            problems.push(
                if let Some(problem) = ardia_state::commands::refusal_of(id) {
                    format!("{file}: shortcuts.{problem}")
                } else if id.starts_with("system:") {
                    format!("{file}: shortcuts.{id} can't be rebound")
                } else {
                    format!("{file}: shortcuts.{id} isn't a command")
                },
            );
            continue;
        };
        let Some(text) = value.as_str() else {
            problems.push(format!(
                "{file}: shortcuts.{id} must be a string like \"cmd+shift+t\", \"⇧⌘T\" or \"\""
            ));
            continue;
        };
        if text.trim().is_empty() {
            overrides.insert(id.clone(), Value::Array(vec![Value::String(String::new())]));
            continue;
        }
        let Some(shortcut) = parse_config_shortcut(text) else {
            problems.push(format!(
                "{file}: shortcuts.{id} \"{text}\" isn't a shortcut (try \"cmd+shift+t\" or \"⇧⌘T\")"
            ));
            continue;
        };
        if defaults.contains(&shortcut) {
            overrides.remove(id);
        } else {
            overrides.insert(
                id.clone(),
                Value::Array(
                    shortcut
                        .to_stored()
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ),
            );
        }
    }
    (overrides, problems)
}

fn keyword_ok(value: &str) -> bool {
    (1..=32).contains(&value.chars().count())
        && !value
            .chars()
            .any(|c| c.is_whitespace() || "/?#:@.!".contains(c))
}

fn template_ok(template: &str) -> bool {
    template.contains(QUERY_SLOT)
        && ardia_state::omnibox::providers::provider_url(Some(&template.replace(QUERY_SLOT, "q")))
            .is_some()
}

fn remote_endpoint(template: &str) -> bool {
    if !template_ok(template) {
        return false;
    }
    let sample = template.replace(QUERY_SLOT, "q").to_lowercase();
    if sample.starts_with("https://") {
        return true;
    }
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|host| {
        sample
            .strip_prefix("http://")
            .and_then(|rest| rest.strip_prefix(host))
            .is_some_and(|rest| {
                let rest = rest.strip_prefix(':').map_or(rest, |port| {
                    port.trim_start_matches(|c: char| c.is_ascii_digit())
                });
                rest.starts_with('/') || rest.starts_with('?')
            })
    })
}

fn checked_rows(rows: &Value, at: &str, problems: &mut Vec<String>) -> Option<Vec<Value>> {
    let Some(rows) = rows.as_array() else {
        problems.push(format!("{at}.rows must be a list of {{ title, url }} rows"));
        return None;
    };
    if rows.len() > MAX_PROVIDER_ROWS {
        problems.push(format!(
            "{at}.rows has more than {MAX_PROVIDER_ROWS} rows; the rest are skipped"
        ));
    }
    let mut kept = Vec::new();
    for (index, row) in rows.iter().take(MAX_PROVIDER_ROWS).enumerate() {
        let here = format!("{at}.rows[{index}]");
        let Some(fields) = row.as_object() else {
            problems.push(format!("{here} must be an object with title and url"));
            continue;
        };
        let unknown: Vec<&str> = fields
            .keys()
            .map(String::as_str)
            .filter(|k| !ROW_KEYS.contains(k))
            .collect();
        if !unknown.is_empty() {
            problems.push(format!(
                "{here}: {} isn't a row field (title, url, subtitle, icon)",
                unknown.join(", ")
            ));
            continue;
        }
        let text = |k: &str| fields.get(k).and_then(Value::as_str);
        if text("title").is_none_or(|t| t.trim().is_empty()) {
            problems.push(format!("{here}.title must be a string"));
            continue;
        }
        if ardia_state::omnibox::providers::provider_url(text("url")).is_none() {
            problems.push(format!("{here}.url must be an http or https URL"));
            continue;
        }
        if fields.get("subtitle").is_some_and(|s| !s.is_string()) {
            problems.push(format!("{here}.subtitle must be a string"));
            continue;
        }
        if fields.get("icon").is_some_and(|i| {
            !i.is_null() && ardia_state::omnibox::providers::provider_icon(i.as_str()).is_none()
        }) {
            problems.push(format!(
                "{here}.icon must be an https URL or a small data:image"
            ));
            continue;
        }
        kept.push(row.clone());
    }
    Some(kept)
}

fn checked_entry(value: &Value, at: &str) -> (Option<Value>, Vec<String>) {
    let mut problems = Vec::new();
    let fail = |problems: Vec<String>, problem: String| {
        let mut problems = problems;
        problems.push(format!("{at}{problem}"));
        (None, problems)
    };
    let Some(fields) = value.as_object() else {
        return fail(problems, " must be an object".into());
    };
    let unknown: Vec<&str> = fields
        .keys()
        .map(String::as_str)
        .filter(|k| !PROVIDER_ENTRY_KEYS.contains(k))
        .collect();
    if !unknown.is_empty() {
        return fail(
            problems,
            format!(
                ": {} isn't a provider field ({})",
                unknown.join(", "),
                PROVIDER_ENTRY_KEYS.join(", ")
            ),
        );
    }
    let keyword = fields.get("keyword");
    if keyword.is_some_and(|k| !k.as_str().is_some_and(keyword_ok)) {
        return fail(
            problems,
            ".keyword must be 1 to 32 characters without spaces or / ? # : @ . !".into(),
        );
    }
    let limit = ardia_state::omnibox::providers::PROVIDER_TITLE_LIMIT;
    if fields.get("title").is_some_and(|t| {
        !t.as_str()
            .is_some_and(|t| !t.trim().is_empty() && t.chars().count() <= limit)
    }) {
        return fail(
            problems,
            format!(".title must be a string of 1 to {limit} characters"),
        );
    }
    let global = fields.get("global");
    if global.is_some_and(|g| !g.is_boolean()) {
        return fail(problems, ".global must be true or false".into());
    }
    let is_global = global == Some(&Value::Bool(true));
    if is_global && keyword.is_some() {
        return fail(
            problems,
            ": a provider with a keyword shows only in its keyword mode; drop global or the keyword"
                .into(),
        );
    }
    let url = fields.get("url");
    if url.is_some_and(|u| !u.as_str().is_some_and(template_ok)) {
        return fail(
            problems,
            format!(".url must be an http or https URL containing {QUERY_SLOT}"),
        );
    }
    if url.is_some() && keyword.is_none() {
        return fail(
            problems,
            ".url needs a keyword: it turns what you type after the keyword into a link".into(),
        );
    }
    let suggest = fields.get("suggest");
    if suggest.is_some_and(|s| !s.as_str().is_some_and(remote_endpoint)) {
        return fail(
            problems,
            format!(".suggest must be an https URL containing {QUERY_SLOT}"),
        );
    }
    if suggest.is_some() && keyword.is_none() && !is_global {
        return fail(
            problems,
            ".suggest without a keyword needs global: true, since it sends everything you type to that server".into(),
        );
    }
    let rows = match fields.get("rows") {
        None => None,
        Some(rows) => match checked_rows(rows, at, &mut problems) {
            None => return (None, problems),
            Some(rows) => Some(rows),
        },
    };
    if rows.is_none() && url.is_none() && suggest.is_none() {
        return fail(problems, " needs rows, url or suggest".into());
    }
    if rows.as_ref().is_some_and(Vec::is_empty) && url.is_none() && suggest.is_none() {
        return (None, problems);
    }
    let mut entry = fields.clone();
    if let Some(rows) = rows {
        entry.insert("rows".into(), Value::Array(rows));
    }
    (Some(Value::Object(entry)), problems)
}

pub fn provider_entries(value: &Value, name: &str) -> (Vec<Value>, Vec<String>) {
    let Some(list) = value.as_array() else {
        return (
            Vec::new(),
            vec![format!("{name} must be a list of providers")],
        );
    };
    let mut entries = Vec::new();
    let mut problems = Vec::new();
    let mut keywords: BTreeSet<String> = BTreeSet::new();
    for (index, item) in list.iter().enumerate() {
        let at = format!("{name}[{index}]");
        if entries.len() >= MAX_PROVIDERS {
            problems.push(format!("{at}: at most {MAX_PROVIDERS} providers"));
            continue;
        }
        let (entry, found) = checked_entry(item, &at);
        problems.extend(found);
        let Some(entry) = entry else {
            continue;
        };
        let keyword = entry
            .get("keyword")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        if let Some(keyword) = &keyword {
            if keywords.contains(keyword) {
                problems.push(format!(
                    "{at}.keyword “{keyword}” is already used by another provider"
                ));
                continue;
            }
            keywords.insert(keyword.clone());
        }
        entries.push(entry);
    }
    (entries, problems)
}

impl crate::coordinator::AppCoordinator {
    pub(crate) fn apply_config_settings(&self, values: &[(String, Value)]) {
        let settings = self.store().snapshot().settings.clone();
        let patch = changed(values, &settings);
        if patch.is_empty() {
            return;
        }
        ardia_telemetry::counts::count("config_settings_applies");
        let launch_actions = patch.iter().any(|(key, _)| key == "launchActions");
        if let Err(error) = self.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch(patch),
            from_sync: false,
        }) {
            log::warn!("[config] config.json's settings weren't applied: {error}");
        }
        if launch_actions {
            self.check_approval_notices(true);
        }
    }
}

pub fn launch_load_options(config_dir: &Path) -> LoadOptions {
    let settings = crate::plugins::folders::config_file_settings(config_dir);
    let flag = |key: &str| settings.get(key).and_then(Value::as_bool);
    LoadOptions {
        restore_session: flag("restoreSession"),
        restore_tabs_unloaded: flag("restoreTabsUnloaded"),
        ..LoadOptions::default()
    }
}

#[cfg(test)]
mod tests;
