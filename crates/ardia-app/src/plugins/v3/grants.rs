use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ardia_ui::host::PluginLine;
use ardia_ui::plugins::disclosure::{AccessItem, AccessToggle, Blast, ToggleState};
use serde::{Deserialize, Serialize};

use super::manifest::ManifestV3;

pub const GRANTS_FOLDER: &str = "PluginsV3";
pub const GRANTS_FILE: &str = "grants.json";
pub const MAX_GRANTS_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Grants {
    pub approved: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pending_control: bool,
    pub private_windows: bool,
    pub subprocesses: bool,
    pub ardia_data: bool,
    pub engine: bool,
    pub ui_overrides: bool,
    pub window_root: bool,
    pub tab_viewport: bool,
    pub webview_origins: bool,
    pub extensions: bool,
    #[serde(default = "legacy_script_access")]
    pub scripts: bool,
}

fn legacy_script_access() -> bool {
    true
}

impl Grants {
    pub fn get(&self, toggle: AccessToggle) -> bool {
        match toggle {
            AccessToggle::Enabled => self.enabled,
            AccessToggle::PrivateWindows => self.private_windows,
            AccessToggle::Subprocesses => self.subprocesses,
            AccessToggle::ArdiaData => self.ardia_data,
            AccessToggle::Engine => self.engine,
            AccessToggle::UiOverrides => self.ui_overrides,
            AccessToggle::WindowRoot => self.window_root,
            AccessToggle::TabViewport => self.tab_viewport,
            AccessToggle::WebViewOrigins => self.webview_origins,
            AccessToggle::Extensions => self.extensions,
            AccessToggle::Scripts => self.scripts,
        }
    }

    fn set(&mut self, toggle: AccessToggle, on: bool) {
        match toggle {
            AccessToggle::Enabled => self.enabled = on,
            AccessToggle::PrivateWindows => self.private_windows = on,
            AccessToggle::Subprocesses => self.subprocesses = on,
            AccessToggle::ArdiaData => self.ardia_data = on,
            AccessToggle::Engine => self.engine = on,
            AccessToggle::UiOverrides => self.ui_overrides = on,
            AccessToggle::WindowRoot => self.window_root = on,
            AccessToggle::TabViewport => self.tab_viewport = on,
            AccessToggle::WebViewOrigins => self.webview_origins = on,
            AccessToggle::Extensions => self.extensions = on,
            AccessToggle::Scripts => self.scripts = on,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effective {
    pub enabled: bool,
    pub private_windows: bool,
    pub subprocesses: bool,
    pub ardia_data: bool,
    pub engine: bool,
    pub ui_overrides: bool,
    pub window_root: bool,
    pub tab_viewport: bool,
    pub webview_origins: bool,
    pub extensions: bool,
    pub scripts: bool,
}

pub fn available(manifest: &ManifestV3, toggle: AccessToggle) -> bool {
    let caps = &manifest.capabilities;
    match toggle {
        AccessToggle::Enabled => true,
        AccessToggle::PrivateWindows => caps.private_windows,
        AccessToggle::Subprocesses => caps.process.is_some(),
        AccessToggle::ArdiaData => caps.ardia_data,
        AccessToggle::Engine => caps.engine,
        AccessToggle::UiOverrides => manifest.needs_ui_overrides(),
        AccessToggle::WindowRoot => caps.window_root,
        AccessToggle::TabViewport => caps.tab_viewport,
        AccessToggle::WebViewOrigins => !caps.webview.is_empty(),
        AccessToggle::Extensions => caps.extensions,
        AccessToggle::Scripts => caps.scripts.is_some(),
    }
}

pub fn effective(_manifest: &ManifestV3, grants: &Grants) -> Effective {
    let on = grants.enabled;
    Effective {
        enabled: on,
        private_windows: on,
        subprocesses: on,
        ardia_data: on,
        engine: on,
        ui_overrides: on,
        window_root: on,
        tab_viewport: on,
        webview_origins: on,
        extensions: on,
        scripts: on,
    }
}

pub fn needs_review(_manifest: &ManifestV3, _grants: Option<&Grants>) -> bool {
    false
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    plugins: BTreeMap<String, Grants>,
}

pub struct GrantBook {
    path: Option<PathBuf>,
    plugins: BTreeMap<String, Grants>,
    landed: u64,
}

impl GrantBook {
    pub fn in_memory() -> Self {
        GrantBook {
            path: None,
            plugins: BTreeMap::new(),
            landed: 0,
        }
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(GRANTS_FOLDER).join(GRANTS_FILE);
        let plugins = crate::plugins::folders::read_regular_capped(&path, MAX_GRANTS_BYTES)
            .ok()
            .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
            .map(|stored| stored.plugins)
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, _)| super::manifest::valid_id(id))
            .collect();
        GrantBook {
            path: Some(path),
            plugins,
            landed: 0,
        }
    }

    pub fn landed(&self) -> u64 {
        self.landed
    }

    pub fn get(&self, id: &str) -> Option<&Grants> {
        self.plugins.get(id)
    }

    pub fn set(
        &mut self,
        manifest: &ManifestV3,
        toggle: AccessToggle,
        on: bool,
    ) -> Result<bool, String> {
        if toggle == AccessToggle::Enabled && !on {
            return self.turn_off(&manifest.id);
        }
        if toggle != AccessToggle::Enabled {
            return Ok(false);
        }
        self.turn_on_with_access(manifest)
    }

    pub fn turn_on_with_access(&mut self, manifest: &ManifestV3) -> Result<bool, String> {
        let mut grants = Grants {
            approved: manifest.capability_hash(),
            ..Grants::default()
        };
        for toggle in AccessToggle::ALL {
            grants.set(toggle, true);
        }
        if self.plugins.get(&manifest.id) == Some(&grants) {
            return Ok(false);
        }
        self.commit(&manifest.id, grants, true)
    }

    pub fn migrate_official_grant(
        &mut self,
        manifest: &ManifestV3,
        pending_control: bool,
    ) -> Result<bool, String> {
        let mut grants = Grants {
            approved: manifest.capability_hash(),
            pending_control,
            ..Grants::default()
        };
        for toggle in AccessToggle::ALL {
            grants.set(toggle, true);
        }
        if self.plugins.get(&manifest.id) == Some(&grants) {
            return Ok(false);
        }
        self.commit(&manifest.id, grants, true)
    }

    pub fn pending_control_grant(&self, manifest: &ManifestV3) -> Option<&Grants> {
        self.get(&manifest.id)
            .filter(|grants| grants.pending_control && grants.enabled)
    }

    pub fn clear_pending_control(&mut self, manifest: &ManifestV3) -> Result<bool, String> {
        let Some(mut grants) = self.pending_control_grant(manifest).cloned() else {
            return Ok(false);
        };
        grants.pending_control = false;
        self.commit(&manifest.id, grants, true)
    }

    pub fn turn_off(&mut self, id: &str) -> Result<bool, String> {
        let Some(mut grants) = self.plugins.get(id).cloned() else {
            return Ok(false);
        };
        if !grants.enabled {
            return Ok(false);
        }
        grants.enabled = false;
        grants.pending_control = false;
        self.commit(id, grants, false)
    }

    fn commit(&mut self, id: &str, grants: Grants, widens: bool) -> Result<bool, String> {
        let previous = self.plugins.insert(id.to_owned(), grants);
        match self.save() {
            Ok(()) => Ok(true),
            Err(problem) if widens => {
                match previous {
                    Some(previous) => self.plugins.insert(id.to_owned(), previous),
                    None => self.plugins.remove(id),
                };
                Err(problem)
            }
            Err(problem) => Err(problem),
        }
    }

    pub fn forget(&mut self, id: &str) -> Result<(), String> {
        if self.plugins.remove(id).is_some() {
            self.save()?;
        }
        Ok(())
    }

    fn save(&mut self) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            self.landed += 1;
            return Ok(());
        };
        let stored = Stored {
            version: 1,
            plugins: self.plugins.clone(),
        };
        let written = serde_json::to_vec_pretty(&stored)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                path.parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| {
                        let staged = path.with_extension("json.tmp");
                        std::fs::write(&staged, bytes).and_then(|()| std::fs::rename(&staged, path))
                    })
            });
        if written.is_ok() {
            self.landed += 1;
        }
        written.map_err(|error| {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't save plugin grants: {error}");
            ardia_telemetry::plugins_v3::failed(ardia_telemetry::plugins_v3::Failure::Grant);
            format!("Ardia couldn't save plugin access ({error}), so the change won't last past a restart")
        })
    }
}

fn detail_items(blast: Blast, details: Option<&Vec<String>>, fallback: &str) -> Vec<AccessItem> {
    match details {
        None => Vec::new(),
        Some(list) if list.is_empty() => vec![AccessItem {
            blast,
            detail: fallback.to_owned(),
        }],
        Some(list) => vec![AccessItem {
            blast,
            detail: format!(
                "Plugin says it uses: {} (granting allows {fallback})",
                list.join(", ")
            ),
        }],
    }
}

pub fn access_items(manifest: &ManifestV3) -> Vec<AccessItem> {
    let caps = &manifest.capabilities;
    let mut items = Vec::new();
    items.extend(detail_items(
        Blast::Subprocesses,
        caps.process.as_ref(),
        "any program",
    ));
    items.extend(detail_items(
        Blast::Filesystem,
        caps.fs.as_ref(),
        "any file",
    ));
    items.extend(detail_items(
        Blast::Network,
        caps.net.as_ref(),
        "any server",
    ));
    if let Some(detail) = super::capabilities::programs_disclosure(&manifest.contributions.programs)
    {
        items.push(AccessItem {
            blast: Blast::Subprocesses,
            detail,
        });
    }
    let mut flagged = |on: bool, blast: Blast, detail: &str| {
        if on {
            items.push(AccessItem {
                blast,
                detail: detail.to_owned(),
            });
        }
    };
    flagged(
        caps.ardia_data,
        Blast::Filesystem,
        "Ardia's internal data and config folders (profiles, sessions, history, favicons)",
    );
    flagged(
        caps.full_access,
        Blast::Engine,
        "full browser access across state, engine, tabs, files, network and processes",
    );
    flagged(
        caps.state && !caps.full_access,
        Blast::Engine,
        "full browser state snapshots, layouts, groups, splits and change events",
    );
    flagged(
        caps.engine && !caps.full_access,
        Blast::Engine,
        "direct Chromium and WebKit engine service calls",
    );
    flagged(
        caps.cdp,
        Blast::Cdp,
        "DevTools sessions: page contents, scripts, cookies and site storage on tabs",
    );
    flagged(
        caps.tabs,
        Blast::BrowserTabs,
        "tabs, layouts and live tab events",
    );
    flagged(
        caps.browser,
        Blast::BrowserTabs,
        "windows, tabs, groups, splits, bookmarks, history, settings and all control methods",
    );
    flagged(
        caps.state || caps.browser || caps.tabs || caps.full_access,
        Blast::BrowserTabs,
        "may keep its own local copy of browser data it reads; clearing history notifies the plugin (per-profile plugin storage is wiped when a profile is deleted)",
    );
    flagged(
        caps.chrome,
        Blast::ChromeOverrides,
        "panels and toolbar items",
    );
    flagged(
        manifest.needs_ui_overrides(),
        Blast::ChromeOverrides,
        "wraps or replaces parts of the window",
    );
    flagged(caps.window_root, Blast::ChromeOverrides, "the whole window");
    flagged(
        caps.tab_viewport,
        Blast::ChromeOverrides,
        "live tabs in its panels",
    );
    flagged(caps.shortcuts, Blast::ChromeOverrides, "keyboard shortcuts");
    flagged(caps.secrets, Blast::SecretsClipboard, "its own secrets");
    flagged(caps.clipboard, Blast::SecretsClipboard, "the clipboard");
    for origin in &caps.webview {
        items.push(AccessItem {
            blast: Blast::WebViewOrigins,
            detail: origin.clone(),
        });
    }
    items.extend(page_items(manifest));
    items
}

pub const CONTROLS_ARDIA_LINE: &str = "Ardia control: the ardia command and programs you let in can use every tab and page, your signed-in sites, and uploads and downloads";
pub const FULL_ACCESS_LINE: &str = "Full access: enabled plugins can read and write files, run programs, and control tabs, private windows, and settings";
pub const PRIVATE_WINDOWS_LINE: &str =
    "Private Windows: its panels and tab events reach private windows";

fn sentence_start(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

pub fn what_it_gets(manifest: &ManifestV3, controls_ardia: bool) -> Vec<PluginLine> {
    let items = access_items(manifest);
    let mut lines = Vec::new();
    if controls_ardia {
        lines.push(PluginLine {
            icon: Blast::Subprocesses.symbol().to_owned(),
            text: CONTROLS_ARDIA_LINE.to_owned(),
        });
    }
    lines.push(PluginLine {
        icon: Blast::Engine.symbol().to_owned(),
        text: FULL_ACCESS_LINE.to_owned(),
    });
    for blast in Blast::ALL {
        let details: Vec<String> = items
            .iter()
            .filter(|item| item.blast == blast)
            .map(|item| sentence_start(&item.detail))
            .collect();
        if !details.is_empty() {
            lines.push(PluginLine {
                icon: blast.symbol().to_owned(),
                text: format!("{}: {}", blast.title(), details.join("; ")),
            });
        }
    }
    if manifest.capabilities.private_windows {
        lines.push(PluginLine {
            icon: Blast::BrowserTabs.symbol().to_owned(),
            text: PRIVATE_WINDOWS_LINE.to_owned(),
        });
    }
    lines
}

fn listed(items: &[String], limit: usize) -> String {
    let shown: Vec<&str> = items.iter().take(limit).map(String::as_str).collect();
    match items.len().saturating_sub(limit) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

pub fn page_items(manifest: &ManifestV3) -> Vec<AccessItem> {
    let contributions = &manifest.contributions;
    let mut items = Vec::new();
    if manifest.capabilities.extensions || !contributions.extensions.is_empty() {
        let names: Vec<String> = contributions
            .extensions
            .iter()
            .map(|decl| decl.name.clone())
            .collect();
        items.push(AccessItem {
            blast: Blast::PageScripts,
            detail: if names.is_empty() {
                "installs its own Chrome extensions in your profiles".to_owned()
            } else {
                format!(
                    "installs Chrome extensions in your profiles: {} (removed when turned off; your own extensions are never touched)",
                    listed(&names, 6)
                )
            },
        });
    }
    for extension in &contributions.extensions {
        for permission in &extension.permissions {
            items.push(AccessItem {
                blast: Blast::PageScripts,
                detail: format!("{}: {permission}", extension.name),
            });
        }
    }
    if let Some(declared) = manifest.capabilities.scripts.as_ref() {
        let mut sites = contributions.page_matches();
        sites.extend(declared.iter().cloned());
        sites.sort();
        sites.dedup();
        items.push(AccessItem {
            blast: Blast::PageScripts,
            detail: if declared.is_empty() {
                "runs scripts and styles on any http(s) site, and talks to them over a private local bridge".to_owned()
            } else {
                format!(
                    "runs scripts and styles on {}, and talks to them over a private local bridge",
                    listed(&sites, 6)
                )
            },
        });
    }
    if !contributions.themes.is_empty() || manifest.capabilities.ui_overrides {
        let sites = contributions.theme_sites();
        items.push(AccessItem {
            blast: Blast::ChromeOverrides,
            detail: if sites.is_empty() {
                "restyles Ardia's colors, glass and corners".to_owned()
            } else {
                format!(
                    "restyles Ardia's colors, glass and corners, with its own look on {}",
                    listed(&sites, 6)
                )
            },
        });
    }
    items
}

pub fn toggles(_manifest: &ManifestV3, grants: Option<&Grants>) -> Vec<ToggleState> {
    let enabled = grants.is_some_and(|grants| grants.enabled);
    AccessToggle::ALL
        .into_iter()
        .map(|toggle| ToggleState {
            toggle,
            on: enabled,
            available: toggle == AccessToggle::Enabled,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::manifest::parse;
    use super::*;

    fn manifest(caps: &str) -> ManifestV3 {
        parse(&format!(
            r#"{{"manifest":3,"id":"p","name":"P","main":"m.ts","capabilities":{caps}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn enabling_a_plugin_grants_full_access_without_sub_toggles_or_re_review() {
        let declared = manifest(r#"{"chrome":true}"#);
        let mut book = GrantBook::in_memory();
        assert_eq!(
            book.set(&declared, AccessToggle::WindowRoot, true),
            Ok(false),
            "sub-toggles are no-ops"
        );
        assert_eq!(book.set(&declared, AccessToggle::Enabled, true), Ok(true));
        let now = effective(&declared, book.get("p").unwrap());
        assert!(
            now.enabled
                && now.private_windows
                && now.subprocesses
                && now.ardia_data
                && now.engine
                && now.ui_overrides
                && now.window_root
                && now.tab_viewport
                && now.webview_origins
                && now.extensions
                && now.scripts
        );
        assert_eq!(book.turn_on_with_access(&declared), Ok(false));
        let grown = manifest(r#"{"process":["git"],"privateWindows":true,"tabs":true}"#);
        assert!(!needs_review(&grown, book.get("p")));
        assert!(effective(&grown, book.get("p").unwrap()).enabled);
        assert_eq!(book.turn_off("p"), Ok(true));
        assert!(!effective(&grown, book.get("p").unwrap()).enabled);
    }

    #[test]
    fn what_it_gets_is_never_empty_and_names_control_for_the_command_line() {
        let texts = |lines: Vec<PluginLine>| -> Vec<String> {
            lines.into_iter().map(|line| line.text).collect()
        };
        assert_eq!(
            texts(what_it_gets(&manifest("{}"), false)),
            vec![FULL_ACCESS_LINE]
        );
        let declared = manifest(r#"{"process":true,"tabs":true,"privateWindows":true}"#);
        let lines = texts(what_it_gets(&declared, true));
        assert_eq!(lines.first().map(String::as_str), Some(CONTROLS_ARDIA_LINE));
        assert!(lines.contains(&FULL_ACCESS_LINE.to_owned()), "{lines:?}");
        assert!(
            lines.contains(&"Subprocesses: Any program".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("Browser & Tabs: Tabs, layouts and live tab events")),
            "{lines:?}"
        );
        assert!(
            lines.contains(&PRIVATE_WINDOWS_LINE.to_owned()),
            "{lines:?}"
        );
        assert!(!texts(what_it_gets(&declared, false)).contains(&CONTROLS_ARDIA_LINE.to_owned()));
    }

    #[test]
    fn grants_persist_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let declared = manifest(r#"{"process":true,"privateWindows":true}"#);
        let mut book = GrantBook::load(dir.path());
        assert_eq!(book.set(&declared, AccessToggle::Enabled, true), Ok(true));
        let again = GrantBook::load(dir.path());
        let now = effective(&declared, again.get("p").unwrap());
        assert!(now.enabled && now.private_windows && now.subprocesses);
    }

    #[test]
    fn a_running_plugin_can_always_be_turned_off_even_after_its_manifest_changed() {
        let first = manifest(r#"{"tabs":true}"#);
        let mut book = GrantBook::in_memory();
        assert_eq!(book.set(&first, AccessToggle::Enabled, true), Ok(true));
        let grown = manifest(r#"{"tabs":true,"process":["git"]}"#);
        assert_eq!(book.set(&grown, AccessToggle::Enabled, false), Ok(true));
        assert!(!book.get("p").unwrap().enabled);
        assert_eq!(book.set(&grown, AccessToggle::Enabled, false), Ok(false));
        assert_eq!(book.turn_off("p"), Ok(false));
        assert_eq!(book.turn_off("missing"), Ok(false));
    }

    #[test]
    fn a_grant_that_cant_be_saved_is_reported_and_only_a_revocation_sticks_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let declared = manifest(r#"{"tabs":true}"#);
        let mut book = GrantBook::load(dir.path());
        assert_eq!(book.set(&declared, AccessToggle::Enabled, true), Ok(true));
        let folder = dir.path().join(GRANTS_FOLDER);
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, b"not a folder").unwrap();

        let revoked = book.set(&declared, AccessToggle::Enabled, false);
        assert!(revoked.is_err(), "{revoked:?}");
        assert!(
            !effective(&declared, book.get("p").unwrap()).enabled,
            "turning off holds in memory so the runtime stops"
        );

        let granted = book.set(&declared, AccessToggle::Enabled, true);
        assert!(granted.is_err(), "{granted:?}");
        assert!(
            !book.get("p").unwrap().enabled,
            "a grant that didn't save isn't kept"
        );

        let mut fresh = GrantBook::load(dir.path());
        let other = parse(r#"{"manifest":3,"id":"q","name":"Q","main":"m.ts"}"#).unwrap();
        assert!(fresh.set(&other, AccessToggle::Enabled, true).is_err());
        assert!(
            fresh.get("q").is_none(),
            "an unsaved first approval leaves nothing behind"
        );
        assert!(fresh.forget("q").is_ok());
    }

    #[test]
    fn only_a_save_that_reaches_disk_moves_the_landed_count() {
        let dir = tempfile::tempdir().unwrap();
        let declared = manifest(r#"{"tabs":true}"#);
        let mut book = GrantBook::load(dir.path());
        assert_eq!(book.set(&declared, AccessToggle::Enabled, true), Ok(true));
        assert_eq!(book.landed(), 1);
        let folder = dir.path().join(GRANTS_FOLDER);
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, b"not a folder").unwrap();
        assert!(book.turn_off("p").is_err());
        assert_eq!(book.landed(), 1);
        std::fs::remove_file(&folder).unwrap();
        let other = parse(r#"{"manifest":3,"id":"q","name":"Q","main":"m.ts"}"#).unwrap();
        assert_eq!(book.set(&other, AccessToggle::Enabled, true), Ok(true));
        assert_eq!(book.landed(), 2);
        assert!(!GrantBook::load(dir.path()).get("p").unwrap().enabled);
    }

    #[test]
    fn access_items_cover_every_declared_capability() {
        let declared = manifest(
            r#"{"process":["opencode"],"fs":true,"net":["api.example.com"],"cdp":true,"tabs":true,"secrets":true,"clipboard":true,"webview":["https://*.example.com"]}"#,
        );
        let blasts: std::collections::BTreeSet<Blast> = access_items(&declared)
            .into_iter()
            .map(|item| item.blast)
            .collect();
        for blast in [
            Blast::Subprocesses,
            Blast::Filesystem,
            Blast::Network,
            Blast::Cdp,
            Blast::BrowserTabs,
            Blast::WebViewOrigins,
            Blast::SecretsClipboard,
        ] {
            assert!(blasts.contains(&blast), "{blast:?}");
        }
    }
}
