use serde::Serialize;
use serde::ser::SerializeStruct;
use serde_json::{Map, Value};

use super::contributions;
use super::manifest::{MAX_DETAIL_BYTES, MAX_DETAILS, clean_text};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Capability {
    Tabs = 0,
    Browser = 1,
    State = 2,
    Engine = 3,
    ArdiaData = 4,
    FullAccess = 5,
    Cdp = 6,
    Secrets = 7,
    Clipboard = 8,
    Worker = 9,
    Shortcuts = 10,
    Chrome = 11,
    UiOverrides = 12,
    WindowRoot = 13,
    TabViewport = 14,
    PrivateWindows = 15,
    Extensions = 16,
    Programs = 17,
}

const CAPABILITY_TABLE: [(Capability, &str); 18] = [
    (Capability::Tabs, "tabs"),
    (Capability::Browser, "browser"),
    (Capability::State, "state"),
    (Capability::Engine, "engine"),
    (Capability::ArdiaData, "ardiaData"),
    (Capability::FullAccess, "fullAccess"),
    (Capability::Cdp, "cdp"),
    (Capability::Secrets, "secrets"),
    (Capability::Clipboard, "clipboard"),
    (Capability::Worker, "worker"),
    (Capability::Shortcuts, "shortcuts"),
    (Capability::Chrome, "chrome"),
    (Capability::UiOverrides, "uiOverrides"),
    (Capability::WindowRoot, "windowRoot"),
    (Capability::TabViewport, "tabViewport"),
    (Capability::PrivateWindows, "privateWindows"),
    (Capability::Extensions, "extensions"),
    (Capability::Programs, "programs"),
];

impl Capability {
    pub const ALL: [Capability; 18] = [
        Capability::Tabs,
        Capability::Browser,
        Capability::State,
        Capability::Engine,
        Capability::ArdiaData,
        Capability::FullAccess,
        Capability::Cdp,
        Capability::Secrets,
        Capability::Clipboard,
        Capability::Worker,
        Capability::Shortcuts,
        Capability::Chrome,
        Capability::UiOverrides,
        Capability::WindowRoot,
        Capability::TabViewport,
        Capability::PrivateWindows,
        Capability::Extensions,
        Capability::Programs,
    ];

    pub const fn key(self) -> &'static str {
        CAPABILITY_TABLE[self as usize].1
    }

    pub fn from_key(key: &str) -> Option<Self> {
        CAPABILITY_TABLE
            .iter()
            .find(|(_, name)| *name == key)
            .map(|(cap, _)| *cap)
    }

    const fn bit(self) -> u32 {
        1u32 << (self as u8)
    }

    const fn implied_by_full_access(self) -> bool {
        matches!(
            self,
            Capability::Tabs
                | Capability::Browser
                | Capability::State
                | Capability::Engine
                | Capability::ArdiaData
                | Capability::Cdp
                | Capability::Secrets
                | Capability::Clipboard
                | Capability::Worker
                | Capability::Shortcuts
                | Capability::Chrome
                | Capability::UiOverrides
                | Capability::WindowRoot
                | Capability::TabViewport
        )
    }

    const fn omit_when_false(self) -> bool {
        matches!(
            self,
            Capability::State
                | Capability::Engine
                | Capability::ArdiaData
                | Capability::FullAccess
                | Capability::Extensions
                | Capability::Programs
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CapabilitySet(u32);

impl CapabilitySet {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub const fn contains(self, capability: Capability) -> bool {
        (self.0 & capability.bit()) != 0
    }

    pub const fn insert(&mut self, capability: Capability) -> bool {
        let bit = capability.bit();
        let added = (self.0 & bit) == 0;
        self.0 |= bit;
        added
    }

    pub const fn remove(&mut self, capability: Capability) -> bool {
        let bit = capability.bit();
        let removed = (self.0 & bit) != 0;
        self.0 &= !bit;
        removed
    }

    pub const fn without(mut self, capability: Capability) -> Self {
        self.0 &= !capability.bit();
        self
    }

    pub fn iter(self) -> impl Iterator<Item = Capability> {
        Capability::ALL
            .into_iter()
            .filter(move |&cap| self.contains(cap))
    }
}

impl FromIterator<Capability> for CapabilitySet {
    fn from_iter<T: IntoIterator<Item = Capability>>(iter: T) -> Self {
        let mut set = Self::empty();
        for capability in iter {
            set.insert(capability);
        }
        set
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub process: Option<Vec<String>>,
    pub fs: Option<Vec<String>>,
    pub net: Option<Vec<String>>,
    pub webview: Vec<String>,
    pub scripts: Option<Vec<String>>,
    pub(super) flags: CapabilitySet,
}

impl Capabilities {
    pub const fn has(&self, capability: Capability) -> bool {
        self.flags.contains(capability)
    }

    pub const fn grant(&mut self, capability: Capability) {
        self.flags.insert(capability);
    }

    pub const fn revoke(&mut self, capability: Capability) {
        self.flags.remove(capability);
    }

    pub const fn flags(&self) -> CapabilitySet {
        self.flags
    }
}

impl Serialize for Capabilities {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        const BEFORE_WEBVIEW: [Capability; 15] = [
            Capability::Tabs,
            Capability::Browser,
            Capability::State,
            Capability::Engine,
            Capability::ArdiaData,
            Capability::FullAccess,
            Capability::Cdp,
            Capability::Secrets,
            Capability::Clipboard,
            Capability::Worker,
            Capability::Shortcuts,
            Capability::Chrome,
            Capability::UiOverrides,
            Capability::WindowRoot,
            Capability::TabViewport,
        ];
        let flag_fields = Capability::ALL
            .into_iter()
            .filter(|&cap| !cap.omit_when_false() || self.has(cap))
            .count();
        let len = 4 + usize::from(self.scripts.is_some()) + flag_fields;
        let mut state = serializer.serialize_struct("Capabilities", len)?;
        state.serialize_field("process", &self.process)?;
        state.serialize_field("fs", &self.fs)?;
        state.serialize_field("net", &self.net)?;
        for cap in BEFORE_WEBVIEW {
            let on = self.has(cap);
            if on || !cap.omit_when_false() {
                state.serialize_field(cap.key(), &on)?;
            }
        }
        state.serialize_field("webview", &self.webview)?;
        state.serialize_field(
            Capability::PrivateWindows.key(),
            &self.has(Capability::PrivateWindows),
        )?;
        if self.has(Capability::Extensions) {
            state.serialize_field(Capability::Extensions.key(), &true)?;
        }
        if let Some(scripts) = &self.scripts {
            state.serialize_field("scripts", scripts)?;
        }
        if self.has(Capability::Programs) {
            state.serialize_field(Capability::Programs.key(), &true)?;
        }
        state.end()
    }
}

fn details(value: &Value, key: &str, problems: &mut Vec<String>) -> Option<Vec<String>> {
    match value {
        Value::Bool(false) | Value::Null => None,
        Value::Bool(true) => Some(Vec::new()),
        Value::Array(items) => {
            if items.len() > MAX_DETAILS {
                problems.push(format!(
                    "capabilities.{key} lists at most {MAX_DETAILS} items"
                ));
                return None;
            }
            let mut found = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(text) if !text.is_empty() && clean_text(text, MAX_DETAIL_BYTES) => {
                        found.push(text.to_owned())
                    }
                    _ => {
                        problems.push(format!(
                            "capabilities.{key} items must be short text with no control characters"
                        ));
                        return None;
                    }
                }
            }
            Some(found)
        }
        _ => {
            problems.push(format!(
                "capabilities.{key} must be true, false or a list of what it uses"
            ));
            None
        }
    }
}

fn flag(caps: &Map<String, Value>, key: &str, problems: &mut Vec<String>) -> bool {
    match caps.get(key) {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => {
            problems.push(format!("capabilities.{key} must be true or false"));
            false
        }
    }
}

pub(super) fn read_capabilities(value: Option<&Value>, problems: &mut Vec<String>) -> Capabilities {
    let Some(value) = value else {
        return Capabilities::default();
    };
    let Some(caps) = value.as_object() else {
        problems.push("capabilities must be an object".into());
        return Capabilities::default();
    };
    const EXTRA_KNOWN: &[&str] = &[
        "process", "fs", "net", "storage", "theme", "webview", "scripts",
    ];
    for key in caps.keys() {
        if !EXTRA_KNOWN.contains(&key.as_str()) && Capability::from_key(key).is_none() {
            problems.push(format!(
                "capabilities.{key} is not a capability Ardia knows"
            ));
        }
    }
    let webview = match caps.get("webview") {
        None => Vec::new(),
        Some(value) => details(value, "webview", problems)
            .unwrap_or_default()
            .into_iter()
            .filter(|origin| {
                let valid = ardia_ui::shell_widgets::valid_origin_pattern(origin);
                if !valid {
                    problems.push(format!(
                        "capabilities.webview: {origin:?} must be an http(s) origin like https://example.com or https://*.example.com"
                    ));
                }
                valid
            })
            .collect(),
    };
    let full_access = flag(caps, Capability::FullAccess.key(), problems);
    let mut process = caps
        .get("process")
        .and_then(|value| details(value, "process", problems));
    let mut fs = caps
        .get("fs")
        .and_then(|value| details(value, "fs", problems));
    let mut net = caps
        .get("net")
        .and_then(|value| details(value, "net", problems));
    if full_access {
        if process.is_none() {
            process = Some(Vec::new());
        }
        if fs.is_none() {
            fs = Some(Vec::new());
        }
        if net.is_none() {
            net = Some(Vec::new());
        }
    }
    let mut flags = CapabilitySet::empty();
    if full_access {
        flags.insert(Capability::FullAccess);
    }
    for cap in Capability::ALL {
        if cap == Capability::FullAccess {
            continue;
        }
        let on = (full_access && cap.implied_by_full_access()) || flag(caps, cap.key(), problems);
        if on {
            flags.insert(cap);
        }
    }
    let scripts = caps
        .get("scripts")
        .and_then(|value| details(value, "scripts", problems))
        .map(|patterns| {
            patterns
                .into_iter()
                .filter(|pattern| {
                    let valid = contributions::valid_match(pattern);
                    if !valid {
                        problems.push(format!(
                            "capabilities.scripts: {pattern:?} must be an http(s) match pattern like https://*.example.com/*"
                        ));
                    }
                    valid
                })
                .collect()
        });
    Capabilities {
        process,
        fs,
        net,
        webview,
        scripts,
        flags,
    }
}

const PROGRAMS_DISCLOSURE: &str =
    "so terminals, scripts and agents can run it even while Ardia is closed";

pub fn programs_disclosure(programs: &[super::program_decls::ProgramDecl]) -> Option<String> {
    let names: Vec<&str> = programs
        .iter()
        .map(|program| program.name.as_str())
        .collect();
    match names.as_slice() {
        [] => None,
        [one] => Some(format!(
            "Puts the {one} command on your PATH {PROGRAMS_DISCLOSURE}"
        )),
        many => Some(format!(
            "Puts the {} commands on your PATH {PROGRAMS_DISCLOSURE}",
            many.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn capability_keys_round_trip_for_every_variant() {
        for cap in Capability::ALL {
            assert_eq!(Capability::from_key(cap.key()), Some(cap));
        }
        assert_eq!(Capability::from_key("unknown"), None);
    }

    #[test]
    fn capability_set_tracks_insert_remove_without_and_iteration() {
        let mut set = CapabilitySet::empty();
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
        assert!(set.insert(Capability::Chrome));
        assert!(!set.insert(Capability::Chrome));
        assert!(set.insert(Capability::Tabs));
        assert_eq!(set.len(), 2);
        assert!(set.contains(Capability::Tabs));
        assert!(set.contains(Capability::Chrome));
        assert_eq!(
            set.iter().collect::<Vec<_>>(),
            vec![Capability::Tabs, Capability::Chrome]
        );
        let pruned = set.without(Capability::Tabs);
        assert_eq!(pruned.iter().collect::<Vec<_>>(), vec![Capability::Chrome]);
        assert!(set.remove(Capability::Chrome));
        assert!(!set.remove(Capability::Chrome));
        assert_eq!(set.len(), 1);
        let collected: CapabilitySet = [Capability::Programs, Capability::Cdp]
            .into_iter()
            .collect();
        assert_eq!(
            collected.iter().collect::<Vec<_>>(),
            vec![Capability::Cdp, Capability::Programs]
        );
    }

    #[test]
    fn capabilities_serialize_with_exact_legacy_json_field_order_and_omissions() {
        let default_json = serde_json::to_string(&Capabilities::default()).unwrap();
        assert_eq!(
            default_json,
            r#"{"process":null,"fs":null,"net":null,"tabs":false,"browser":false,"cdp":false,"secrets":false,"clipboard":false,"worker":false,"shortcuts":false,"chrome":false,"uiOverrides":false,"windowRoot":false,"tabViewport":false,"webview":[],"privateWindows":false}"#
        );

        let mut all = Capabilities {
            process: Some(vec!["git".into()]),
            fs: Some(vec!["~/notes".into()]),
            net: Some(vec!["api.example.com".into()]),
            webview: vec!["https://example.com".into()],
            scripts: Some(vec!["https://example.com/*".into()]),
            flags: Capability::ALL.into_iter().collect(),
        };
        let all_json = serde_json::to_string(&all).unwrap();
        assert_eq!(
            all_json,
            r#"{"process":["git"],"fs":["~/notes"],"net":["api.example.com"],"tabs":true,"browser":true,"state":true,"engine":true,"ardiaData":true,"fullAccess":true,"cdp":true,"secrets":true,"clipboard":true,"worker":true,"shortcuts":true,"chrome":true,"uiOverrides":true,"windowRoot":true,"tabViewport":true,"webview":["https://example.com"],"privateWindows":true,"extensions":true,"scripts":["https://example.com/*"],"programs":true}"#
        );

        all.revoke(Capability::Programs);
        assert!(!all.has(Capability::Programs));
        assert!(!serde_json::to_string(&all).unwrap().contains("programs"));
        all.grant(Capability::Programs);
        assert!(all.has(Capability::Programs));
        assert_eq!(all.flags().len(), Capability::ALL.len());
    }

    #[test]
    fn read_capabilities_expands_full_access_and_preserves_opt_ins() {
        let mut problems = Vec::new();
        let parsed = read_capabilities(Some(&json!({ "fullAccess": true })), &mut problems);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(parsed.process, Some(Vec::new()));
        assert_eq!(parsed.fs, Some(Vec::new()));
        assert_eq!(parsed.net, Some(Vec::new()));
        assert!(parsed.has(Capability::FullAccess));
        for cap in Capability::ALL {
            if cap == Capability::FullAccess || cap.implied_by_full_access() {
                assert!(parsed.has(cap), "{cap:?} should be enabled by fullAccess");
            } else {
                assert!(
                    !parsed.has(cap),
                    "{cap:?} should not be enabled by fullAccess"
                );
            }
        }
    }
}
