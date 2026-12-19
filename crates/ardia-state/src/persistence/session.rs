use crate::closed::{ClosedGroup, ClosedLists, ClosedTab, ClosedWindow, ParkedPins};
use crate::groups::{FOLDER_LOOKS, TabGroup, bounded_folder_looks};
use crate::ids::{ContainerId, GroupId, ProfileId, SplitId, TabId, WindowId};
use crate::json::Fields;
use crate::model::Millis;
use crate::persistence::migrations::{
    ROW_KEYS, SESSION_VERSION, WRITTEN_SESSION_VERSION, listed_rows, migrate_session,
};
use crate::persistence::{DataDir, JsonProblem, Limits, PersistError, guard, version_field};
use crate::profiles::Profile;
use crate::settings::{Settings, SettingsMeta, with_retired_defaults};
use crate::splits::SplitView;
use crate::tabs::Tab;
use crate::windows::{BrowserWindow, LEGACY_WINDOW_KEYS};
use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::HashSet;

mod unchanged;

pub const SESSION: &str = "session.json";
const RECOVERY_SESSION: &str = "session-recovery.json";
pub const DAILY_BACKUP: &str = "session-backup-";
pub const MIGRATION_BACKUP: &str = "session-premigration-";
const MAX_BACKUP_SEQ: u64 = 9_999_999_999_999_999;
pub const DAILY_BACKUPS_KEPT: usize = 7;
pub const MIGRATION_BACKUPS_KEPT: usize = 3;
pub const BACKUP_EVERY_MS: Millis = 24 * 60 * 60 * 1000;
const TRANSIENT_KEYS: [&str; 3] = ["launchTab", "launchBackdrop", "linkProfile"];
const KNOWN_KEYS: [&str; 23] = [
    "profiles",
    "profileOrder",
    "orphanedProfileData",
    "settings",
    "settingsMeta",
    "windows",
    "windowOrder",
    "focusedWindowId",
    "lastProfileId",
    "tabs",
    "groups",
    "splits",
    "closedTabs",
    "closedWindows",
    "parkedPins",
    "pinChoices",
    "pinSync",
    "topAppsMerged",
    "closedGroups",
    "deletedGroups",
    "cleanedTabs",
    "version",
    "launchTab",
];

pub fn older_build_document() -> String {
    format!("session-older-build-v{SESSION_VERSION}.json")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionData {
    pub profiles: IndexMap<ProfileId, Profile>,
    pub profile_order: Vec<ProfileId>,
    pub orphaned_profile_data: Vec<String>,
    pub settings: Settings,
    pub settings_meta: SettingsMeta,
    pub windows: IndexMap<WindowId, BrowserWindow>,
    pub window_order: Vec<WindowId>,
    pub focused_window_id: Option<WindowId>,
    pub last_profile_id: Option<ProfileId>,
    pub tabs: IndexMap<TabId, Tab>,
    pub groups: IndexMap<GroupId, TabGroup>,
    pub splits: IndexMap<SplitId, SplitView>,
    pub closed: ClosedLists,
    pub parked_pins: IndexMap<ProfileId, ParkedPins>,
    pub pin_choices: Fields,
    pub pin_sync: Fields,
    pub top_apps_merged: String,
    pub extra: Fields,
    pub row_tables: bool,
    pub windows_against_auto_hide_tabs: usize,
}

impl SessionData {
    pub fn fresh(options: LoadOptions) -> SessionData {
        let mut fields = Fields::new();
        let mut settings_meta = SettingsMeta::default();
        with_retired_defaults(
            &mut fields,
            &mut settings_meta,
            options.retired_defaults_wait_for_sync,
        );
        SessionData {
            settings_meta,
            ..SessionData::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionSource {
    Fresh,
    Primary,
    OlderBuild,
    Backup { name: String, age_days: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadReport {
    pub source: SessionSource,
    pub from_version: Option<u64>,
    pub dropped_rows: usize,
    pub problem: Option<&'static str>,
    pub newer_build: bool,
    pub windows_realigned_to_auto_hide_tabs: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadOptions {
    pub restore_session: Option<bool>,
    pub restore_tabs_unloaded: Option<bool>,
    pub retired_defaults_wait_for_sync: bool,
}

impl LoadOptions {
    fn apply_launch_choice(self, data: &mut SessionData) {
        if let Some(restore) = self.restore_session {
            data.settings.restore_session = restore;
        }
        if let Some(unloaded) = self.restore_tabs_unloaded {
            data.settings.restore_tabs_unloaded = unloaded;
        }
    }
}

fn whole_session(doc: &Map<String, Value>) -> bool {
    let rows_ok = ROW_KEYS
        .iter()
        .all(|k| doc.get(*k).is_none_or(|v| v.is_array() || v.is_object()));
    let lists_ok = ["windowOrder", "profileOrder"]
        .iter()
        .all(|k| doc.get(*k).is_none_or(Value::is_array));
    let objects_ok = ["profiles", "settings", "parkedPins"]
        .iter()
        .all(|k| doc.get(*k).is_none_or(Value::is_object));
    let any = ROW_KEYS
        .iter()
        .chain(
            [
                "windowOrder",
                "profileOrder",
                "profiles",
                "settings",
                "parkedPins",
            ]
            .iter(),
        )
        .any(|k| doc.contains_key(*k));
    any && rows_ok && lists_ok && objects_ok
}

fn upgraded(value: Value) -> Result<(Map<String, Value>, u64), &'static str> {
    let Value::Object(mut doc) = value else {
        return Err("shape");
    };
    let from = version_field(doc.get("version")).ok_or("version")?;
    if from > SESSION_VERSION {
        return Err("newer");
    }
    if !migrate_session(&mut doc, from) {
        return Err("version");
    }
    if !whole_session(&doc) {
        return Err("shape");
    }
    Ok((doc, from))
}

type ReadSession = (Map<String, Value>, u64, Vec<u8>);

pub fn usable_session(bytes: &[u8]) -> Result<u64, &'static str> {
    if bytes.len() > Limits::SESSION.max_bytes {
        return Err("too_large");
    }
    let value = guard::parse(bytes, Limits::SESSION).map_err(JsonProblem::code)?;
    upgraded(value).map(|(_, from)| from)
}

fn read_session(dir: &DataDir, name: &str) -> Result<Option<ReadSession>, &'static str> {
    let bytes = match dir.read(name, Limits::SESSION.max_bytes) {
        Ok(None) => return Ok(None),
        Ok(Some(bytes)) => bytes,
        Err(PersistError::Json(problem)) => return Err(problem.code()),
        Err(_) => return Err("unreadable"),
    };
    let value = guard::parse(&bytes, Limits::SESSION).map_err(JsonProblem::code)?;
    upgraded(value).map(|(doc, from)| Some((doc, from, bytes)))
}

fn rows<T: DeserializeOwned>(
    doc: &mut Map<String, Value>,
    key: &str,
    valid: fn(&Value) -> bool,
    dropped: &mut usize,
) -> Vec<T> {
    let list = match doc.shift_remove(key) {
        Some(Value::Array(list)) => list,
        Some(_) => {
            *dropped += 1;
            return Vec::new();
        }
        None => return Vec::new(),
    };
    let total = list.len();
    let parsed: Vec<T> = list
        .into_iter()
        .filter(valid)
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect();
    *dropped += total - parsed.len();
    parsed
}

fn ids<T: From<String>>(doc: &mut Map<String, Value>, key: &str) -> Vec<T> {
    crate::json::strings(doc.shift_remove(key).as_ref())
        .into_iter()
        .filter(|id| crate::ids::is_own_id(id))
        .map(T::from)
        .collect()
}

fn own_id<T: From<String>>(doc: &mut Map<String, Value>, key: &str) -> Option<T> {
    doc.shift_remove(key).and_then(|v| {
        v.as_str()
            .filter(|id| crate::ids::is_own_id(id))
            .map(|id| T::from(id.to_owned()))
    })
}

fn object(doc: &mut Map<String, Value>, key: &str) -> Fields {
    match doc.shift_remove(key) {
        Some(Value::Object(fields)) => fields,
        _ => Fields::new(),
    }
}

pub fn session_from_doc(mut doc: Map<String, Value>, options: LoadOptions) -> (SessionData, usize) {
    let shape = listed_rows(&mut doc);
    let mut dropped = usize::from(shape.misfiled);
    let saved_settings = matches!(doc.get("settings"), Some(Value::Object(_)));
    let raw_settings = object(&mut doc, "settings");
    let legacy_icons = raw_settings
        .get("profileSwitcherIcons")
        .map(|v| *v == Value::Bool(true));
    let all_windows_hidden = doc
        .get("windows")
        .and_then(Value::as_array)
        .filter(|windows| !windows.is_empty())
        .map(|windows| {
            windows
                .iter()
                .all(|w| w.get("sidebarOpen") == Some(&Value::Bool(false)))
        });
    let mut windows: Vec<BrowserWindow> = rows(
        &mut doc,
        "windows",
        BrowserWindow::row_is_valid,
        &mut dropped,
    );
    let mut settings_fields = raw_settings;
    crate::strip_mode::keep_staged_tab_strip(&mut settings_fields, saved_settings);
    if !settings_fields.contains_key("autoHideTabs")
        && let Some(all_hidden) = all_windows_hidden
    {
        settings_fields.insert("autoHideTabs".into(), all_hidden.into());
    }
    let mut settings_meta = SettingsMeta::from_value(doc.get("settingsMeta"));
    doc.shift_remove("settingsMeta");
    with_retired_defaults(
        &mut settings_fields,
        &mut settings_meta,
        options.retired_defaults_wait_for_sync,
    );
    let settings = Settings::from_value(Some(&Value::Object(settings_fields)));
    let sidebar_against_setting = Value::Bool(settings.auto_hide_tabs);
    let windows_against_auto_hide_tabs = windows
        .iter()
        .filter(|w| {
            w.auto_hide_tabs.is_none()
                && w.extra.get("sidebarOpen") == Some(&sidebar_against_setting)
        })
        .count();
    for w in &mut windows {
        for key in LEGACY_WINDOW_KEYS {
            w.extra.shift_remove(key);
        }
    }
    let profiles_raw = object(&mut doc, "profiles");
    let mut profiles = IndexMap::new();
    for (key, row) in profiles_raw {
        let valid = crate::ids::is_own_id(&key)
            && !ProfileId::new(&key).is_incognito()
            && row
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id == key && crate::ids::is_own_id(id))
            && row.get("name").is_some_and(Value::is_string);
        let cleared = row.get("theme").is_some_and(Value::is_null);
        match serde_json::from_value::<Profile>(row)
            .ok()
            .filter(|_| valid)
        {
            Some(mut profile) => {
                profile.theme_cleared = cleared;
                profiles.insert(
                    ProfileId::new(&key),
                    profile
                        .with_legacy_dots(legacy_icons)
                        .with_own_looks_seeded(),
                );
            }
            None => dropped += 1,
        }
    }
    let owned_container = |profile: &ProfileId, container: &mut Option<ContainerId>| {
        let listed = container.as_ref().is_none_or(|container| {
            profiles
                .get(profile)
                .is_some_and(|owner| owner.container(container).is_some())
        });
        if !listed {
            *container = None;
        }
    };
    let mut tabs: Vec<Tab> = rows(&mut doc, "tabs", Tab::row_is_valid, &mut dropped);
    for tab in &mut tabs {
        owned_container(&tab.profile_id, &mut tab.container_id);
    }
    let groups: Vec<TabGroup> = rows(&mut doc, "groups", TabGroup::row_is_valid, &mut dropped);
    let splits: Vec<SplitView> = rows(&mut doc, "splits", SplitView::row_is_valid, &mut dropped);
    let mut closed = ClosedLists {
        tabs: rows(
            &mut doc,
            "closedTabs",
            ClosedTab::row_is_valid,
            &mut dropped,
        ),
        windows: rows(
            &mut doc,
            "closedWindows",
            ClosedWindow::row_is_valid,
            &mut dropped,
        ),
        groups: rows(
            &mut doc,
            "closedGroups",
            ClosedGroup::row_is_valid,
            &mut dropped,
        ),
        deleted_groups: rows(
            &mut doc,
            "deletedGroups",
            ClosedGroup::row_is_valid,
            &mut dropped,
        ),
        cleaned_tabs: rows(
            &mut doc,
            "cleanedTabs",
            ClosedTab::row_is_valid,
            &mut dropped,
        ),
        private_cleaned: IndexMap::new(),
    };
    let parked_raw = object(&mut doc, "parkedPins");
    let parked_listed = parked_raw.len();
    let mut parked_pins: IndexMap<ProfileId, ParkedPins> = parked_raw
        .into_iter()
        .filter(|(p, park)| crate::ids::is_own_id(p) && ParkedPins::row_is_valid(park))
        .filter_map(|(p, park)| Some((ProfileId::new(p), serde_json::from_value(park).ok()?)))
        .collect();
    for snapshot in closed.snapshots_mut().chain(
        parked_pins
            .values_mut()
            .flat_map(|park| park.tabs.iter_mut().map(|parked| &mut parked.snapshot)),
    ) {
        owned_container(&snapshot.profile_id, &mut snapshot.container_id);
    }
    dropped += parked_listed - parked_pins.len();
    let keyed = |listed: usize, kept: usize, dropped: &mut usize| *dropped += listed - kept;
    let windows_listed = windows.len();
    let windows: IndexMap<WindowId, BrowserWindow> =
        windows.into_iter().map(|w| (w.id.clone(), w)).collect();
    keyed(windows_listed, windows.len(), &mut dropped);
    let tabs_listed = tabs.len();
    let tabs: IndexMap<TabId, Tab> = tabs.into_iter().map(|t| (t.id.clone(), t)).collect();
    keyed(tabs_listed, tabs.len(), &mut dropped);
    let groups_listed = groups.len();
    let groups: IndexMap<GroupId, TabGroup> =
        groups.into_iter().map(|g| (g.id.clone(), g)).collect();
    keyed(groups_listed, groups.len(), &mut dropped);
    let splits_listed = splits.len();
    let splits: IndexMap<SplitId, SplitView> =
        splits.into_iter().map(|v| (v.id.clone(), v)).collect();
    keyed(splits_listed, splits.len(), &mut dropped);
    let data = SessionData {
        profiles,
        profile_order: ids(&mut doc, "profileOrder"),
        orphaned_profile_data: crate::json::strings(
            doc.shift_remove("orphanedProfileData").as_ref(),
        ),
        settings,
        settings_meta,
        windows,
        window_order: ids(&mut doc, "windowOrder"),
        focused_window_id: own_id(&mut doc, "focusedWindowId"),
        last_profile_id: own_id(&mut doc, "lastProfileId"),
        tabs,
        groups,
        splits,
        closed,
        parked_pins,
        pin_choices: object(&mut doc, "pinChoices"),
        pin_sync: object(&mut doc, "pinSync"),
        top_apps_merged: doc
            .shift_remove("topAppsMerged")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        row_tables: shape.tables,
        windows_against_auto_hide_tabs,
        extra: doc
            .into_iter()
            .filter(|(k, _)| {
                !KNOWN_KEYS.contains(&k.as_str()) && !TRANSIENT_KEYS.contains(&k.as_str())
            })
            .filter_map(|(k, v)| match k.as_str() {
                FOLDER_LOOKS => bounded_folder_looks(&v).map(|v| (k, v)),
                _ => Some((k, v)),
            })
            .collect(),
    };
    (data, dropped)
}

#[cfg(test)]
thread_local! {
    static FULL_BACKUP_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn backup_session(dir: &DataDir, name: &str) -> Option<(Map<String, Value>, Millis)> {
    #[cfg(test)]
    FULL_BACKUP_READS.with(|reads| reads.set(reads.get() + 1));
    let value = dir.read_json(name, Limits::SESSION).ok()??;
    let at = value.get("backupAt").and_then(crate::json::as_millis)?;
    let session = value.get("session")?.clone();
    upgraded(session).ok().map(|(doc, _)| (doc, at))
}

#[derive(serde::Deserialize)]
struct BackupStamp {
    #[serde(rename = "backupAt")]
    backup_at: Option<Value>,
}

fn backup_stamp(dir: &DataDir, name: &str) -> Option<Millis> {
    let bytes = dir.read(name, Limits::SESSION.max_bytes).ok()??;
    let stamp: BackupStamp = serde_json::from_slice(&bytes).ok()?;
    stamp.backup_at.as_ref().and_then(crate::json::as_millis)
}

fn recent_backup_age(dir: &DataDir, prefix: &str, now: Millis) -> Option<Millis> {
    let recent = |at: Millis| (now - at).abs() < BACKUP_EVERY_MS;
    let mut candidates: Vec<(Millis, u64, String, bool)> = dir
        .list(prefix)
        .into_iter()
        .filter_map(|name| {
            let seq = backup_seq(prefix, &name)?;
            let (at, read_in_full) = match backup_stamp(dir, &name) {
                Some(at) => (at, false),
                None => (backup_session(dir, &name)?.1, true),
            };
            recent(at).then_some((at, seq, name, read_in_full))
        })
        .collect();
    candidates.sort_by_key(|(at, seq, _, _)| std::cmp::Reverse((*at, *seq)));
    candidates
        .into_iter()
        .find_map(|(at, _, name, read_in_full)| {
            if read_in_full {
                return Some((now - at).abs());
            }
            backup_session(dir, &name)
                .map(|(_, at)| (now - at).abs())
                .filter(|age| *age < BACKUP_EVERY_MS)
        })
}

fn backup_seq(prefix: &str, name: &str) -> Option<u64> {
    let digits = name.strip_prefix(prefix)?.strip_suffix(".json")?;
    let plain = (1..=16).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
    plain.then(|| digits.parse().ok()).flatten()
}

fn plausible(at: Millis, now: Millis) -> bool {
    at <= now.saturating_add(BACKUP_EVERY_MS)
}

struct Backup {
    name: String,
    seq: u64,
    at: Millis,
    doc: Map<String, Value>,
}

fn backups(dir: &DataDir, prefixes: &[&str], now: Millis) -> Vec<Backup> {
    let mut found: Vec<Backup> = prefixes
        .iter()
        .flat_map(|prefix| {
            dir.list(prefix).into_iter().filter_map(move |name| {
                let seq = backup_seq(prefix, &name)?;
                backup_session(dir, &name).map(|(doc, at)| Backup { name, seq, at, doc })
            })
        })
        .collect();
    found.sort_by_key(|b| std::cmp::Reverse((plausible(b.at, now), b.at, b.seq)));
    found
}

enum Found {
    Missing,
    Usable(Map<String, Value>, u64, Vec<u8>),
    Unusable(&'static str),
}

fn find(dir: &DataDir, name: &str) -> Found {
    match read_session(dir, name) {
        Ok(None) => Found::Missing,
        Ok(Some((doc, from, bytes))) => Found::Usable(doc, from, bytes),
        Err(problem) => Found::Unusable(problem),
    }
}

pub struct Loaded<T> {
    pub value: T,
    pub report: LoadReport,
    pub files: SessionFiles,
}

fn original_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim()
        .trim_start_matches('\u{feff}')
        .trim()
        .to_owned()
}

pub fn load<T>(
    dir: &DataDir,
    options: LoadOptions,
    now: Millis,
    hydrate: impl Fn(SessionData) -> (T, usize),
) -> Loaded<T> {
    let mut files = SessionFiles::new(dir.clone(), SESSION.to_owned());
    files.recovery_present = dir.exists(RECOVERY_SESSION);
    let mut report = LoadReport {
        source: SessionSource::Fresh,
        from_version: None,
        dropped_rows: 0,
        problem: None,
        newer_build: false,
        windows_realigned_to_auto_hide_tabs: 0,
    };
    let prepared = |doc: Map<String, Value>| {
        let (mut data, dropped) = session_from_doc(doc, options);
        options.apply_launch_choice(&mut data);
        let realigned = if data.settings.restore_session {
            data.windows_against_auto_hide_tabs
        } else {
            0
        };
        let (value, repaired) = hydrate(data);
        (value, dropped + repaired, realigned)
    };
    let mut candidate = None;
    match find(dir, SESSION) {
        Found::Usable(doc, from, bytes) => {
            candidate = Some((SessionSource::Primary, doc, from, bytes))
        }
        Found::Missing => {}
        Found::Unusable(problem) => {
            files.keep_aside = true;
            if problem == "newer" {
                report.newer_build = true;
                files.target = older_build_document();
                files.keep_aside = false;
                match find(dir, &files.target) {
                    Found::Usable(doc, from, bytes) => {
                        candidate = Some((SessionSource::OlderBuild, doc, from, bytes))
                    }
                    Found::Missing => {}
                    Found::Unusable(problem) => {
                        report.problem = Some(problem);
                        files.keep_aside = true;
                    }
                }
            } else {
                report.problem = Some(problem);
                files.target_unusable = true;
            }
        }
    }
    if let Some((source, doc, from, bytes)) = candidate {
        let (value, lost, realigned) = prepared(doc);
        report.source = source;
        report.from_version = Some(from);
        report.dropped_rows = lost;
        report.windows_realigned_to_auto_hide_tabs = realigned;
        files.keep_aside |= lost > 0;
        if from < WRITTEN_SESSION_VERSION {
            files.premigration = Some(original_text(&bytes)).filter(|t| !t.is_empty());
        }
        return Loaded {
            value,
            report,
            files,
        };
    }
    if report.problem.is_some() || report.newer_build || files.recovery_present {
        let mut partial = None;
        if (files.target_unusable || (!report.newer_build && report.problem.is_none()))
            && let Found::Usable(doc, _, _) = find(dir, RECOVERY_SESSION)
        {
            let (value, lost, realigned) = prepared(doc);
            let source = SessionSource::Backup {
                name: RECOVERY_SESSION.to_owned(),
                age_days: 0,
            };
            if lost == 0 {
                report.source = source;
                report.from_version = Some(SESSION_VERSION);
                report.dropped_rows = 0;
                report.windows_realigned_to_auto_hide_tabs = realigned;
                files.recovering = true;
                return Loaded {
                    value,
                    report,
                    files,
                };
            }
            partial = Some((value, source, lost, realigned));
        }
        if report.problem.is_some() || report.newer_build {
            for backup in backups(dir, &[DAILY_BACKUP, MIGRATION_BACKUP], now) {
                let (value, lost, realigned) = prepared(backup.doc);
                let source = SessionSource::Backup {
                    name: backup.name,
                    age_days: ((now - backup.at) / BACKUP_EVERY_MS).max(0),
                };
                if lost == 0 {
                    partial = Some((value, source, lost, realigned));
                    break;
                }
                if partial.is_none() {
                    partial = Some((value, source, lost, realigned));
                }
            }
        }
        if let Some((value, source, lost, realigned)) = partial {
            files.keep_recovery_aside = lost > 0
                && matches!(&source, SessionSource::Backup { name, .. } if name == RECOVERY_SESSION);
            report.source = source;
            report.from_version = Some(SESSION_VERSION);
            report.dropped_rows = lost;
            report.windows_realigned_to_auto_hide_tabs = realigned;
            files.recovering = true;
            return Loaded {
                value,
                report,
                files,
            };
        }
    }
    let mut data = SessionData::fresh(options);
    options.apply_launch_choice(&mut data);
    let (value, _) = hydrate(data);
    Loaded {
        value,
        report,
        files,
    }
}

#[derive(Clone, Debug)]
pub struct SessionFiles {
    dir: DataDir,
    target: String,
    pub(crate) downloads_aside: bool,
    keep_aside: bool,
    target_unusable: bool,
    recovery_present: bool,
    keep_recovery_aside: bool,
    recovering: bool,
    premigration: Option<String>,
    next_daily_check: Millis,
    written: crate::persistence::written::Written,
}

impl SessionFiles {
    pub fn new(dir: DataDir, target: String) -> Self {
        SessionFiles {
            dir,
            target,
            downloads_aside: false,
            keep_aside: false,
            target_unusable: false,
            recovery_present: false,
            keep_recovery_aside: false,
            recovering: false,
            premigration: None,
            next_daily_check: 0,
            written: Default::default(),
        }
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn dir(&self) -> &DataDir {
        &self.dir
    }

    pub fn keeps_aside(&self) -> bool {
        self.keep_aside
    }

    fn next_seq(&self, prefix: &str, tried: &HashSet<u64>) -> u64 {
        let used: HashSet<u64> = self
            .dir
            .list(prefix)
            .iter()
            .filter_map(|n| backup_seq(prefix, n))
            .chain(tried.iter().copied())
            .collect();
        let after_newest = used.iter().max().map_or(1, |m| m.saturating_add(1));
        if after_newest <= MAX_BACKUP_SEQ {
            return after_newest;
        }
        (1..=MAX_BACKUP_SEQ)
            .find(|seq| !used.contains(seq))
            .unwrap_or(after_newest)
    }

    fn create_backup(
        &self,
        prefix: &str,
        at: Millis,
        session: &str,
    ) -> Result<String, PersistError> {
        let body = format!("{{\"backupAt\":{at},\"session\":{session}}}");
        let mut tried = HashSet::new();
        for _ in 0..5 {
            let seq = self.next_seq(prefix, &tried);
            let name = format!("{prefix}{seq}.json");
            if backup_seq(prefix, &name).is_some() && self.dir.create_new(&name, body.as_bytes())? {
                return Ok(name);
            }
            tried.insert(seq);
        }
        Err(PersistError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "no free backup name",
        )))
    }

    fn prune(&self, prefix: &str, kept: usize, written: &str, now: Millis) {
        if self.recovering {
            return;
        }
        let parsed = backups(&self.dir, &[prefix], now);
        let newest_whole = parsed
            .iter()
            .find(|b| plausible(b.at, now))
            .or_else(|| parsed.first())
            .map(|b| b.name.clone());
        let mut malformed: Vec<(u64, String)> = self
            .dir
            .list(prefix)
            .into_iter()
            .filter(|n| !parsed.iter().any(|b| b.name == *n))
            .filter_map(|n| backup_seq(prefix, &n).map(|seq| (seq, n)))
            .collect();
        malformed.sort_by_key(|(seq, _)| std::cmp::Reverse(*seq));
        let order = parsed
            .into_iter()
            .map(|b| b.name)
            .chain(malformed.into_iter().map(|(_, n)| n));
        for name in order.skip(kept) {
            if name != written && Some(&name) != newest_whole.as_ref() {
                let _ = self.dir.remove(&name);
            }
        }
    }

    fn write_session_with<F, W>(
        &mut self,
        json: &str,
        now: Millis,
        keep_aside: F,
        write_primary: W,
    ) -> Result<(), PersistError>
    where
        F: Fn(&DataDir, &str, Millis) -> Result<Option<String>, PersistError>,
        W: FnOnce(&DataDir, &str, &[u8]) -> Result<(), PersistError>,
    {
        if self.keep_aside {
            match keep_aside(&self.dir, &self.target, now) {
                Ok(_) => {
                    self.keep_aside = false;
                    self.target_unusable = false;
                }
                Err(PersistError::Io(ref e))
                    if self.target_unusable
                        && self.target == SESSION
                        && matches!(
                            e.kind(),
                            std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
                        ) =>
                {
                    self.dir.write_atomic(RECOVERY_SESSION, json.as_bytes())?;
                    self.recovery_present = true;
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(original) = &self.premigration {
            let name = self.create_backup(MIGRATION_BACKUP, now, original)?;
            self.premigration = None;
            self.prune(MIGRATION_BACKUP, MIGRATION_BACKUPS_KEPT, &name, now);
        }
        write_primary(&self.dir, &self.target, json.as_bytes())?;
        self.written.wrote(json.as_bytes());
        if self.target == SESSION && self.recovery_present {
            if self.keep_recovery_aside && keep_aside(&self.dir, RECOVERY_SESSION, now).is_ok() {
                self.keep_recovery_aside = false;
            }
            if !self.keep_recovery_aside && self.dir.remove(RECOVERY_SESSION).is_ok() {
                self.recovery_present = false;
            }
        }
        Ok(())
    }

    pub fn write_daily_backup(&mut self, json: &str, now: Millis) -> Result<(), PersistError> {
        if self.target_unusable {
            return Ok(());
        }
        if self.target == SESSION && now >= self.next_daily_check {
            if let Some(age) = recent_backup_age(&self.dir, DAILY_BACKUP, now) {
                self.next_daily_check = now + BACKUP_EVERY_MS - age;
                self.recovering = false;
                return Ok(());
            }
            let name = self.create_backup(DAILY_BACKUP, now, json)?;
            self.prune(DAILY_BACKUP, DAILY_BACKUPS_KEPT, &name, now);
            self.recovering = false;
            self.next_daily_check = now + BACKUP_EVERY_MS;
        }
        Ok(())
    }

    pub fn save(&mut self, json: &str, now: Millis) -> Result<(), PersistError> {
        self.write_session(json, now)?;
        self.write_daily_backup(json, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: Millis = 1_795_656_501_578;

    fn load_plain(dir: &DataDir) -> (SessionData, LoadReport, SessionFiles) {
        let loaded = load(dir, LoadOptions::default(), NOW, |d| (d, 0));
        (loaded.value, loaded.report, loaded.files)
    }

    fn whole(urls: &[&str]) -> Value {
        let mut doc = sample();
        doc["tabs"] = Value::Array(
            urls.iter()
                .enumerate()
                .map(|(i, url)| json!({"id": format!("t{}", i + 1), "windowId": "w1", "profileId": "default", "url": url}))
                .collect(),
        );
        doc["windows"][0]["tabIds"] =
            Value::Array((1..=urls.len()).map(|i| json!(format!("t{i}"))).collect());
        doc
    }

    fn put_backup(dir: &DataDir, name: &str, at: Millis, session: &Value) {
        dir.write_atomic(
            name,
            format!("{{\"backupAt\":{at},\"session\":{session}}}").as_bytes(),
        )
        .unwrap();
    }

    #[test]
    fn an_unchanged_session_is_not_written_again_until_its_bytes_change() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let path = dir.path().join(SESSION);
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        assert!(files.write_session("{\"a\":1}", NOW).unwrap());
        std::fs::write(&path, b"left alone").unwrap();
        assert!(!files.write_session("{\"a\":1}", NOW).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"left alone");
        assert!(files.write_session("{\"a\":2}", NOW).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\":2}");
        files.premigration = Some("{}".into());
        assert!(
            files.write_session("{\"a\":2}", NOW).unwrap(),
            "a pending migration backup still writes"
        );
        assert!(data_dir.fence().close(std::time::Duration::from_secs(1)));
        assert!(
            files.write_session("{\"a\":2}", NOW).is_err(),
            "a closed folder still refuses the save instead of reporting it written"
        );
        assert!(!files.holds("{\"a\":2}"));
    }

    #[test]
    fn the_windows_smoke_seed_keeps_control_on_and_every_row() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let seed = json!({
            "version": 2,
            "profiles": {"default": {"createdAt": 1, "id": "default", "color": "#007AFF", "icon": null, "name": "Personal"}},
            "profileOrder": ["default"],
            "windows": [{"frame": [80, 80, 1080, 720], "incognito": false, "sidebarOpen": true, "createdAt": 1, "tabIds": [], "id": "smoke-w1", "profileId": "default", "activeTabIds": {}}],
            "windowOrder": ["smoke-w1"],
            "focusedWindowId": "smoke-w1",
            "tabs": [], "groups": [], "splits": [], "closedTabs": [], "closedWindows": [], "closedGroups": [], "cleanedTabs": [],
            "settings": {"onboardingCompleted": true, "warnBeforeClosingWindow": false, "warnBeforeClosingLastTab": false, "warnBeforeQuitting": false, "cliControl": true, "defaultProfileId": "default", "restoreSession": true}
        });
        data_dir
            .write_atomic(SESSION, seed.to_string().as_bytes())
            .unwrap();
        let (data, report, _) = load_plain(&data_dir);
        assert!(data.settings.cli_control, "cliControl was lost: {report:?}");
        assert_eq!(report.dropped_rows, 0, "{report:?}");
    }

    fn sample() -> Value {
        json!({
            "version": 12,
            "profiles": {"default": {"id": "default", "name": "Personal", "color": "plum", "icon": null, "createdAt": 0}},
            "profileOrder": ["default", "__proto__"],
            "settings": {"pageFrame": 4, "futureSetting": 1},
            "settingsMeta": {"chosen": ["pageFrame"], "inferred": []},
            "windows": [{"id": "w1", "kind": "main", "profileId": "default", "tabIds": ["t1"], "activeTabIds": {"default": "t1"}, "frame": [0, 0, 800, 600], "createdAt": 1}],
            "windowOrder": ["w1"],
            "focusedWindowId": "w1",
            "lastProfileId": "default",
            "tabs": [{"id": "t1", "windowId": "w1", "profileId": "default", "url": "https://a.example/", "title": "A", "page": {"kind": "idle"}, "createdAt": 1, "lastActiveAt": 2}, {"id": "bad"}],
            "groups": [], "splits": [], "closedTabs": [], "closedWindows": [], "closedGroups": [], "deletedGroups": [], "cleanedTabs": [],
            "parkedPins": {}, "pinChoices": {}, "pinSync": {}, "topAppsMerged": "", "orphanedProfileData": [],
            "launchTab": {"id": "t1"}, "somethingNew": [1, 2],
            "folderLooks": {
                "f1": {"icon": "symbol:star.fill", "color": "blue", "engine": ""},
                "f2": {"icon": null, "color": "chartreuse"},
                "f5": {"color": "red", "note": "extra"},
                "f3": {"icon": null, "color": null},
                "f4": "not a row"
            }
        })
    }

    #[test]
    fn session_budget_keeps_tabs_when_pinned_icons_would_break_restore() {
        use std::sync::Arc;
        let mut doc = whole(&["https://login.example/", "https://new.example/"]);
        let tab = &mut doc["tabs"][0];
        tab["pin"] = json!({"as":"tile"});
        tab["pinnedUrl"] = json!("https://mail.example/");
        tab["reopenAtPinnedUrl"] = json!(false);
        tab["favicon"] = json!("https://login.example/icon");
        tab["pinnedFavicon"] = json!({"host":"mail.example","icon":"https://cdn.example/mail.ico"});
        doc["padding"] = json!("");
        let (data, _) = session_from_doc(doc.as_object().unwrap().clone(), LoadOptions::default());
        let mut state = crate::BrowserState::from_session(data, NOW);
        let limit = Limits::SESSION.max_bytes;
        let padding = limit + 32 - state.session_json().len();
        Arc::make_mut(&mut state.persisted)
            .extra
            .insert("padding".into(), json!("x".repeat(padding)));
        let saved = state.session_json();
        let dir = tempfile::tempdir().unwrap();
        let dir = DataDir::new(dir.path());
        SessionFiles::new(dir.clone(), SESSION.into())
            .save(&saved, NOW)
            .unwrap();
        let (loaded, report, _) = load_plain(&dir);
        assert_eq!(report.source, SessionSource::Primary, "{report:?}");
        assert!(loaded.tabs.contains_key("t2"));
        assert!(loaded.tabs["t1"].pinned_favicon.is_none());
        assert!(state.tabs["t1"].pinned_favicon.is_some());
        assert_eq!(
            loaded.tabs["t1"].favicon.as_deref(),
            Some("https://login.example/icon")
        );
    }

    #[test]
    fn session_budget_keeps_daily_backup_readable_at_envelope_edge() {
        use std::sync::Arc;
        let mut doc = whole(&["https://login.example/", "https://new.example/"]);
        let tab = &mut doc["tabs"][0];
        tab["pin"] = json!({"as":"tile"});
        tab["pinnedUrl"] = json!("https://mail.example/");
        tab["favicon"] = json!("https://login.example/icon");
        tab["pinnedFavicon"] = json!({"host":"mail.example","icon":"https://cdn.example/mail.ico"});
        doc["padding"] = json!("");
        let (data, _) = session_from_doc(doc.as_object().unwrap().clone(), LoadOptions::default());
        let mut state = crate::BrowserState::from_session(data, NOW);
        let padding = Limits::SESSION.max_bytes - 10 - state.session_json().len();
        Arc::make_mut(&mut state.persisted)
            .extra
            .insert("padding".into(), json!("x".repeat(padding)));
        let saved = state.session_json();
        let dir = tempfile::tempdir().unwrap();
        let dir = DataDir::new(dir.path());
        SessionFiles::new(dir.clone(), SESSION.into())
            .save(&saved, NOW)
            .unwrap();
        let backups = dir.list(DAILY_BACKUP);
        assert_eq!(backups.len(), 1);
        assert!(backup_session(&dir, &backups[0]).is_some());
    }

    #[test]
    fn pinned_favicon_caps_oversized_icons_while_keeping_explicit_clears() {
        use crate::tabs::{MAX_PINNED_FAVICON_BYTES, PinnedFavicon};
        let mut doc = whole(&["https://mail.example/"]);
        let huge = format!(
            "data:image/png;base64,{}",
            "A".repeat(MAX_PINNED_FAVICON_BYTES)
        );
        doc["tabs"][0]["pin"] = json!({"as":"tile"});
        doc["tabs"][0]["pinnedUrl"] = json!("https://mail.example/");
        doc["tabs"][0]["pinnedFavicon"] = json!({"host":"mail.example","icon":huge});
        let (data, _) = session_from_doc(doc.as_object().unwrap().clone(), LoadOptions::default());
        assert!(data.tabs["t1"].pinned_favicon.is_none());

        let mut tab = data.tabs["t1"].clone();
        tab.favicon = Some("https://mail.example/old.ico".into());
        tab.remember_pinned_favicon();
        assert!(tab.pinned_favicon.is_some());
        tab.favicon = Some(huge);
        tab.remember_pinned_favicon();
        assert!(tab.pinned_favicon.is_none());

        doc["tabs"][0]["pinnedFavicon"] = json!({"host":"mail.example","icon":null});
        let (cleared, _) =
            session_from_doc(doc.as_object().unwrap().clone(), LoadOptions::default());
        assert_eq!(
            cleared.tabs["t1"].pinned_favicon.as_deref(),
            Some(&PinnedFavicon {
                host: "mail.example".into(),
                icon: None,
            })
        );
    }

    #[test]
    fn current_sessions_load_with_dropped_rows_counted() {
        let (data, dropped) = session_from_doc(
            sample().as_object().unwrap().clone(),
            LoadOptions::default(),
        );
        assert_eq!(dropped, 1);
        assert_eq!(data.profile_order, vec![ProfileId::new("default")]);
        assert_eq!(data.settings.page_frame(), 4);
        assert_eq!(data.settings.extra.get("futureSetting"), Some(&json!(1)));
        assert_eq!(
            data.extra.keys().collect::<Vec<_>>(),
            vec!["somethingNew", "folderLooks"]
        );
        assert_eq!(
            data.extra["folderLooks"],
            json!({
                "f1": {"icon": "symbol:star.fill", "color": "blue", "engine": ""},
                "f5": {"color": "red"}
            })
        );
        assert_eq!(data.tabs.len(), 1);
        assert!(!data.row_tables);
    }

    #[test]
    fn chromiums_new_tab_address_loads_and_reopens_as_ardias_new_tab_page() {
        use crate::tabs::NEW_TAB_ADDRESS;
        let mut doc = sample();
        doc["tabs"][0]["url"] = json!("chrome://newtab/");
        doc["closedTabs"] = json!([{
            "id": "c1", "windowId": "w1", "index": 1, "closedAt": 3,
            "tab": {"url": "CHROME://NEWTAB?from=restore", "title": "New Tab", "profileId": "default"}
        }]);
        doc["closedWindows"] = json!([{
            "id": "cw1", "closedAt": 2, "window": {"profileId": "default"},
            "tabs": [{"url": "chrome-native://newtab/", "title": "New Tab", "profileId": "default", "active": true}]
        }]);
        let (data, _) = session_from_doc(doc.as_object().unwrap().clone(), LoadOptions::default());
        assert_eq!(data.tabs[&TabId::new("t1")].url, NEW_TAB_ADDRESS);
        assert_eq!(data.closed.tabs[0].tab.url, NEW_TAB_ADDRESS);
        assert_eq!(data.closed.windows[0].tabs[0].snapshot.url, NEW_TAB_ADDRESS);
        let store = crate::BrowserStore::in_memory(
            crate::BrowserState::from_session(data, NOW),
            crate::ids::IdGen::with_launch("ntp"),
        );
        let reopened = store
            .dispatch(crate::actions::Action::ReopenClosed {
                window: Some(WindowId::new("w1")),
            })
            .expect("reopened")
            .tab
            .expect("a tab");
        let state = store.snapshot();
        assert_eq!(state.tab(reopened.as_str()).unwrap().url, NEW_TAB_ADDRESS);
    }

    #[test]
    fn legacy_native_windows_infer_auto_hide_tabs() {
        let mut doc = sample();
        doc["settings"] = json!({});
        doc["windows"][0]["sidebarOpen"] = json!(false);
        doc["windows"][0]["incognito"] = json!(false);
        let (data, _) = session_from_doc(doc.as_object().unwrap().clone(), LoadOptions::default());
        assert!(data.settings.auto_hide_tabs);
        assert!(data.windows["w1"].extra.is_empty());
    }

    #[test]
    fn unreadable_sessions_restore_from_the_newest_backup_and_are_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        data_dir
            .write_atomic(SESSION, b"{\"version\": 11, \"tabs\": ")
            .unwrap();
        data_dir
            .write_atomic(
                "session-backup-1.json",
                format!(
                    "{{\"backupAt\": {}, \"session\": {}}}",
                    NOW - 3 * BACKUP_EVERY_MS,
                    sample()
                )
                .as_bytes(),
            )
            .unwrap();
        let (data, report, mut files) = load_plain(&data_dir);
        assert_eq!(report.problem, Some("invalid"));
        assert_eq!(
            report.source,
            SessionSource::Backup {
                name: "session-backup-1.json".into(),
                age_days: 3
            }
        );
        assert_eq!(data.tabs.len(), 1);
        files.save("{\"version\":11}", NOW).unwrap();
        assert_eq!(data_dir.list("session-unreadable-").len(), 1);
        assert_eq!(data_dir.list(DAILY_BACKUP).len(), 2);
        assert!(!files.recovering);
    }

    #[test]
    fn sessions_from_newer_builds_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        data_dir
            .write_atomic(SESSION, b"{\"version\": 13, \"windows\": []}")
            .unwrap();
        let (_, report, mut files) = load_plain(&data_dir);
        assert!(report.newer_build);
        assert_eq!(report.source, SessionSource::Fresh);
        files.save("{\"version\":11}", NOW).unwrap();
        assert_eq!(
            data_dir.read(SESSION, 1000).unwrap().unwrap(),
            b"{\"version\": 13, \"windows\": []}"
        );
        assert!(data_dir.exists(&older_build_document()));
    }

    #[test]
    fn migrated_sessions_get_a_premigration_backup_before_the_first_write() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let mut old = sample();
        old["version"] = json!(9);
        data_dir
            .write_atomic(SESSION, old.to_string().as_bytes())
            .unwrap();
        let (_, report, mut files) = load_plain(&data_dir);
        assert_eq!(report.from_version, Some(9));
        files.save("{\"version\":11}", NOW).unwrap();
        files.save("{\"version\":11}", NOW + 1).unwrap();
        assert_eq!(
            data_dir.list(MIGRATION_BACKUP),
            vec!["session-premigration-1.json"]
        );
        assert_eq!(data_dir.list(DAILY_BACKUP).len(), 1);
    }

    #[test]
    fn a_restart_just_before_the_daily_backup_still_makes_it_on_time() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let hour = 3_600_000;
        put_backup(
            &data_dir,
            "session-backup-1.json",
            NOW - BACKUP_EVERY_MS + hour,
            &sample(),
        );
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        files.save(&sample().to_string(), NOW).unwrap();
        assert_eq!(data_dir.list(DAILY_BACKUP).len(), 1);
        files.save(&sample().to_string(), NOW + hour + 1).unwrap();
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            2,
            "the backup is due a day after the last one, not a day after the restart"
        );
    }

    #[test]
    fn daily_backups_rotate_and_keep_seven() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        for day in 0..10 {
            files
                .save(&sample().to_string(), NOW + day * BACKUP_EVERY_MS)
                .unwrap();
        }
        let names = data_dir.list(DAILY_BACKUP);
        assert_eq!(names.len(), DAILY_BACKUPS_KEPT);
        assert!(names.contains(&"session-backup-10.json".to_owned()));
        assert!(!names.contains(&"session-backup-1.json".to_owned()));
    }

    #[test]
    fn hostile_session_shapes_are_refused() {
        for doc in [
            json!([]),
            json!({"version": "11"}),
            json!({"version": 1}),
            json!({"version": 11}),
            json!({"version": 11, "windows": "x"}),
            json!({"version": 11, "profileOrder": {}}),
        ] {
            assert!(upgraded(doc.clone()).is_err(), "{doc}");
        }
        assert!(upgraded(json!({"version": 11, "tabs": {}})).is_ok());
    }
    #[test]
    fn a_broken_older_build_session_is_kept_aside_before_it_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let newer = b"{\"version\": 13.0, \"windows\": []}";
        data_dir.write_atomic(SESSION, newer).unwrap();
        data_dir
            .write_atomic(&older_build_document(), b"{\"version\":")
            .unwrap();
        let (_, report, mut files) = load_plain(&data_dir);
        assert!(
            report.newer_build,
            "an integral 13.0 is still a newer build"
        );
        assert_eq!(report.problem, Some("invalid"));
        files.save("{\"version\":11}", NOW).unwrap();
        let asides = data_dir.list("session-older-build-v12-unreadable-");
        assert_eq!(asides.len(), 1);
        assert_eq!(
            data_dir.read(&asides[0], 100).unwrap().unwrap(),
            b"{\"version\":"
        );
        assert_eq!(data_dir.read(SESSION, 100).unwrap().unwrap(), newer);
        assert_eq!(
            data_dir
                .read(&older_build_document(), 100)
                .unwrap()
                .unwrap(),
            b"{\"version\":11}"
        );
    }

    #[test]
    fn an_older_build_session_that_loads_in_part_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        data_dir
            .write_atomic(SESSION, b"{\"version\": 99, \"windows\": []}")
            .unwrap();
        let partial = sample().to_string();
        data_dir
            .write_atomic(&older_build_document(), partial.as_bytes())
            .unwrap();
        let (_, report, mut files) = load_plain(&data_dir);
        assert_eq!(report.source, SessionSource::OlderBuild);
        assert!(report.dropped_rows > 0);
        assert!(files.keeps_aside());
        files.save("{\"version\":11}", NOW).unwrap();
        let asides = data_dir.list("session-older-build-v12-unreadable-");
        assert_eq!(
            data_dir.read(&asides[0], 1 << 20).unwrap().unwrap(),
            partial.as_bytes()
        );
    }

    #[test]
    fn rows_lost_while_loading_keep_the_original_aside() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let mut doc = whole(&["https://a.example/"]);
        doc["tabs"].as_array_mut().unwrap().push(json!({"id": "t1", "windowId": "w1", "profileId": "default", "url": "https://dupe.example/"}));
        doc["tabs"].as_array_mut().unwrap().push(json!({"id": "t9", "windowId": "w-gone", "profileId": "default", "url": "https://orphan.example/"}));
        doc["parkedPins"] = json!({"default": {"tabs": "nope"}});
        doc["closedTabs"] = json!({"not": "a list"});
        data_dir
            .write_atomic(SESSION, doc.to_string().as_bytes())
            .unwrap();
        let loaded = load(&data_dir, LoadOptions::default(), NOW, |d| {
            let orphans = d
                .tabs
                .values()
                .filter(|t| !d.windows.contains_key(&t.window_id))
                .count();
            (d, orphans)
        });
        assert_eq!(loaded.report.dropped_rows, 4);
        assert!(loaded.files.keeps_aside());
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_premigration_backup_is_tried_again_before_the_session_is_replaced() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let mut old = sample();
        old["version"] = json!(9);
        data_dir
            .write_atomic(SESSION, old.to_string().as_bytes())
            .unwrap();
        let (_, _, mut files) = load_plain(&data_dir);
        let mode = |m: u32| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(m)).unwrap()
        };
        mode(0o555);
        let refused = files.save("{\"version\":11}", NOW);
        mode(0o755);
        assert!(refused.is_err());
        assert_eq!(
            data_dir.read(SESSION, 1 << 20).unwrap().unwrap(),
            old.to_string().as_bytes(),
            "the original stays until its backup lands"
        );
        files.save("{\"version\":11}", NOW + 1).unwrap();
        let backups = data_dir.list(MIGRATION_BACKUP);
        assert_eq!(backups.len(), 1);
        let backup = data_dir
            .read_json(&backups[0], Limits::SESSION)
            .unwrap()
            .unwrap();
        assert_eq!(backup["session"]["version"], json!(9));
    }

    #[test]
    fn hostile_backup_names_neither_overflow_nor_win_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let good = whole(&["https://kept.example/"]);
        put_backup(
            &data_dir,
            "session-backup-1.json",
            NOW - 3 * BACKUP_EVERY_MS,
            &good,
        );
        for seq in [
            "18446744073709551615",
            "99999999999999999999999",
            "2",
            "3",
            "4",
            "5",
            "6",
            "7",
        ] {
            data_dir
                .write_atomic(&format!("session-backup-{seq}.json"), b"{broken")
                .unwrap();
        }
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        files
            .save(&whole(&["https://today.example/"]).to_string(), NOW)
            .unwrap();
        let names = data_dir.list(DAILY_BACKUP);
        assert!(
            names.contains(&"session-backup-1.json".to_owned()),
            "the last intact backup survives rotation: {names:?}"
        );
        assert!(
            names.contains(&"session-backup-8.json".to_owned()),
            "{names:?}"
        );
        assert!(
            names.contains(&"session-backup-18446744073709551615.json".to_owned()),
            "names outside the numbering are never ours to delete"
        );
    }

    #[test]
    fn a_backup_at_the_top_of_the_numbering_never_blocks_saves() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        for name in [
            "session-premigration-9999999999999999.json",
            "session-premigration-1.json",
            "session-backup-9999999999999999.json",
        ] {
            put_backup(&data_dir, name, NOW - 3 * BACKUP_EVERY_MS, &sample());
        }
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        files.premigration = Some(sample().to_string());
        files
            .save(&whole(&["https://today.example/"]).to_string(), NOW)
            .unwrap();
        let migration = data_dir.list(MIGRATION_BACKUP);
        assert!(
            migration.contains(&"session-premigration-2.json".to_owned()),
            "{migration:?}"
        );
        assert!(files.premigration.is_none());
        let daily = data_dir.list(DAILY_BACKUP);
        assert!(
            daily.contains(&"session-backup-1.json".to_owned()),
            "{daily:?}"
        );
        files
            .save(&whole(&["https://again.example/"]).to_string(), NOW + 1)
            .unwrap();
    }

    #[test]
    fn a_name_taken_outside_the_numbering_moves_on_to_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        data_dir
            .write_atomic("session-premigration-1.JSON", b"{}")
            .unwrap();
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        files.premigration = Some(sample().to_string());
        files
            .save(&whole(&["https://today.example/"]).to_string(), NOW)
            .unwrap();
        assert!(files.premigration.is_none());
        let written = data_dir
            .list(MIGRATION_BACKUP)
            .into_iter()
            .filter(|n| backup_seq(MIGRATION_BACKUP, n).is_some())
            .count();
        assert_eq!(written, 1);
        let fresh = SessionFiles::new(
            DataDir::new(tempfile::tempdir().unwrap().path()),
            SESSION.to_owned(),
        );
        let tried: HashSet<u64> = [1, 2].into();
        assert_eq!(fresh.next_seq(MIGRATION_BACKUP, &tried), 3);
    }

    #[test]
    fn recovery_prefers_a_complete_backup_over_a_newer_partial_one() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        data_dir
            .write_atomic(SESSION, b"{\"version\": 11, \"tabs\": [")
            .unwrap();
        put_backup(
            &data_dir,
            "session-backup-1.json",
            NOW - 2 * BACKUP_EVERY_MS,
            &whole(&["https://complete.example/"]),
        );
        put_backup(
            &data_dir,
            "session-backup-2.json",
            NOW - BACKUP_EVERY_MS,
            &sample(),
        );
        let (data, report, _) = load_plain(&data_dir);
        assert_eq!(
            report.source,
            SessionSource::Backup {
                name: "session-backup-1.json".into(),
                age_days: 2
            }
        );
        assert_eq!(report.dropped_rows, 0);
        assert_eq!(
            data.tabs.values().next().unwrap().url,
            "https://complete.example/"
        );
    }

    fn big_session(tabs: usize) -> Value {
        let mut doc = sample();
        let first = doc["tabs"][0].clone();
        let mut rows = Vec::with_capacity(tabs);
        let mut ids = Vec::with_capacity(tabs);
        for i in 0..tabs {
            let mut tab = first.clone();
            tab["id"] = json!(format!("t{i}"));
            tab["url"] = json!(format!(
                "https://site{i}.example/a/fairly/long/path?with=query&n={i}"
            ));
            tab["title"] = json!(format!(
                "A page title that is about as long as real ones get, number {i}"
            ));
            ids.push(json!(format!("t{i}")));
            rows.push(tab);
        }
        doc["tabs"] = Value::Array(rows);
        doc["windows"][0]["tabIds"] = Value::Array(ids);
        doc["windows"][0]["activeTabIds"]["default"] = json!("t0");
        doc
    }

    #[test]
    fn the_launch_daily_check_reads_only_backups_that_can_answer_it() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let session = big_session(2000);
        let hour = 3_600_000;
        put_backup(&data_dir, "session-backup-7.json", NOW - 2 * hour, &session);
        for day in 1..DAILY_BACKUPS_KEPT as i64 {
            put_backup(
                &data_dir,
                &format!("session-backup-{}.json", 7 - day),
                NOW - day * BACKUP_EVERY_MS - 2 * hour,
                &session,
            );
        }
        let json = session.to_string();
        let mut spent = Vec::new();
        let mut reads = 0;
        for _ in 0..5 {
            let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
            let before = FULL_BACKUP_READS.with(std::cell::Cell::get);
            let at = std::time::Instant::now();
            files.write_daily_backup(&json, NOW).unwrap();
            spent.push(at.elapsed());
            reads = FULL_BACKUP_READS.with(std::cell::Cell::get) - before;
        }
        spent.sort();
        println!(
            "PERF\tdaily_check\t7 backups of 2000 tabs ({} KB each)\tfull_reads={reads}\tmedian_ms={:.1}",
            json.len() / 1024,
            spent[spent.len() / 2].as_secs_f64() * 1e3
        );
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            DAILY_BACKUPS_KEPT,
            "a backup from two hours ago is recent enough"
        );
        assert_eq!(
            reads, 1,
            "only the newest backup inside the last day is read in full"
        );
    }

    #[test]
    fn a_recent_backup_that_can_t_be_restored_doesn_t_count_as_today_s() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let hour = 3_600_000;
        data_dir
            .write_atomic(
                "session-backup-2.json",
                format!("{{\"backupAt\":{},\"session\":\"cut off\"}}", NOW - hour).as_bytes(),
            )
            .unwrap();
        data_dir
            .write_atomic("session-backup-3.json", b"{\"session\":{}}")
            .unwrap();
        put_backup(
            &data_dir,
            "session-backup-1.json",
            NOW - 2 * BACKUP_EVERY_MS,
            &sample(),
        );
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        files
            .write_daily_backup(&sample().to_string(), NOW)
            .unwrap();
        assert!(
            data_dir.list(DAILY_BACKUP).len() > 3,
            "a damaged or unstamped backup from the last day doesn't stand in for a new one"
        );
    }

    #[test]
    fn the_newest_usable_backup_in_the_last_day_sets_the_next_check() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        let hour = 3_600_000;
        put_backup(
            &data_dir,
            "session-backup-1.json",
            NOW - 5 * hour,
            &sample(),
        );
        data_dir
            .write_atomic(
                "session-backup-2.json",
                format!("{{\"backupAt\":{},\"session\":[]}}", NOW - hour).as_bytes(),
            )
            .unwrap();
        let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
        files
            .write_daily_backup(&sample().to_string(), NOW)
            .unwrap();
        assert_eq!(data_dir.list(DAILY_BACKUP).len(), 2);
        files
            .write_daily_backup(&sample().to_string(), NOW + BACKUP_EVERY_MS - 5 * hour - 1)
            .unwrap();
        assert_eq!(data_dir.list(DAILY_BACKUP).len(), 2, "not due yet");
        files
            .write_daily_backup(&sample().to_string(), NOW + BACKUP_EVERY_MS - 5 * hour)
            .unwrap();
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            3,
            "due a day after the usable backup, not the damaged newer one"
        );
    }

    #[test]
    fn a_recent_backup_the_stamp_read_can_t_settle_still_counts() {
        let hour = 3_600_000;
        let bom = format!(
            "\u{feff}{{\"backupAt\":{},\"session\":{}}}",
            NOW - hour,
            sample()
        );
        let twice = format!(
            "{{\"backupAt\":{},\"backupAt\":{},\"session\":{}}}",
            NOW - 3 * BACKUP_EVERY_MS,
            NOW - hour,
            sample()
        );
        for body in [bom, twice] {
            let dir = tempfile::tempdir().unwrap();
            let data_dir = DataDir::new(dir.path());
            data_dir
                .write_atomic("session-backup-1.json", body.as_bytes())
                .unwrap();
            let mut files = SessionFiles::new(data_dir.clone(), SESSION.to_owned());
            files
                .write_daily_backup(&sample().to_string(), NOW)
                .unwrap();
            assert_eq!(
                data_dir.list(DAILY_BACKUP).len(),
                1,
                "a backup from an hour ago is today's, however its stamp is written"
            );
            assert_eq!(files.next_daily_check, NOW + BACKUP_EVERY_MS - hour);
        }
    }

    #[test]
    fn recovery_save_keeps_existing_backups_then_resumes_pruning_next_day() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        data_dir
            .write_atomic(SESSION, b"{\"version\": 11, \"tabs\": ")
            .unwrap();
        for day in 1..=DAILY_BACKUPS_KEPT {
            put_backup(
                &data_dir,
                &format!("session-backup-{day}.json"),
                NOW - (day as i64 + 1) * BACKUP_EVERY_MS,
                &sample(),
            );
        }
        let (_, report, mut files) = load_plain(&data_dir);
        assert!(
            matches!(report.source, SessionSource::Backup { .. }),
            "unexpected report: {report:?}"
        );
        assert!(files.recovering);

        files
            .save(&whole(&["https://after.test"]).to_string(), NOW)
            .unwrap();
        assert!(!files.recovering);
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            DAILY_BACKUPS_KEPT + 1,
            "first recovery save preserves all pre-recovery daily backups"
        );

        files
            .save(
                &whole(&["https://next-day.test"]).to_string(),
                NOW + BACKUP_EVERY_MS,
            )
            .unwrap();
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            DAILY_BACKUPS_KEPT,
            "subsequent day resumes normal pruning"
        );
    }

    #[test]
    fn recovery_saves_to_backup_without_clobbering_unreadable_session_when_keep_aside_unsupported()
    {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = DataDir::new(dir.path());
        for i in 1..=DAILY_BACKUPS_KEPT {
            let at = NOW - (DAILY_BACKUPS_KEPT - i + 1) as i64 * BACKUP_EVERY_MS;
            let body = format!(
                "{{\"backupAt\":{at},\"session\":{}}}",
                whole(&[&format!("https://day-{i}.test")])
            );
            data_dir
                .write_atomic(&format!("{DAILY_BACKUP}{i}.json"), body.as_bytes())
                .unwrap();
        }
        data_dir
            .write_atomic(SESSION, b"{corrupt original payload")
            .unwrap();
        let (_, _, mut files) = load_plain(&data_dir);
        assert!(files.keep_aside);
        assert!(files.target_unusable);
        assert!(files.recovering);

        let unsupported = |_: &DataDir, _: &str, _: Millis| {
            Err(PersistError::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "atomic publish unsupported",
            )))
        };
        let real_write =
            |dir: &DataDir, target: &str, bytes: &[u8]| dir.write_atomic(target, bytes);
        let first_update = whole(&["https://recovered-1.test"]).to_string();
        files
            .write_session_with(&first_update, NOW, unsupported, real_write)
            .unwrap();
        files.write_daily_backup(&first_update, NOW).unwrap();
        assert!(files.recovering);
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            DAILY_BACKUPS_KEPT,
            "recovery saves write to dedicated recovery file without adding or pruning daily backups"
        );

        let rolled_back_now = NOW - 10 * BACKUP_EVERY_MS;
        let second_update = whole(&["https://recovered-2.test"]).to_string();
        for step in 1..=10 {
            files
                .write_session_with(
                    &second_update,
                    rolled_back_now + step,
                    unsupported,
                    real_write,
                )
                .unwrap();
            files
                .write_daily_backup(&second_update, rolled_back_now + step)
                .unwrap();
        }
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            DAILY_BACKUPS_KEPT,
            "repeated recovery saves update the single recovery file without touching daily backups"
        );
        assert_eq!(
            data_dir.read(SESSION, 64).unwrap().unwrap(),
            b"{corrupt original payload",
            "original unreadable session stays intact on disk"
        );

        let second_launch = load(&data_dir, LoadOptions::default(), rolled_back_now, |d| {
            (d, 0)
        });
        assert_eq!(
            second_launch.report.source,
            SessionSource::Backup {
                name: RECOVERY_SESSION.to_owned(),
                age_days: 0,
            }
        );
        assert!(
            format!("{:?}", second_launch.value).contains("https://recovered-2.test"),
            "relaunch with a rolled-back clock still restores the durable recovery file"
        );
        let mut second_files = second_launch.files;
        let third_update = whole(&["https://recovered-3.test"]).to_string();
        second_files
            .write_session_with(
                &third_update,
                rolled_back_now - BACKUP_EVERY_MS,
                unsupported,
                real_write,
            )
            .unwrap();
        second_files
            .write_daily_backup(&third_update, rolled_back_now - BACKUP_EVERY_MS)
            .unwrap();
        assert_eq!(
            data_dir.list(DAILY_BACKUP).len(),
            DAILY_BACKUPS_KEPT,
            "relaunching in recovery mode never allocates extra daily backups"
        );
        let third_launch = load(&data_dir, LoadOptions::default(), NOW, |d| (d, 0));
        assert!(
            format!("{:?}", third_launch.value).contains("https://recovered-3.test"),
            "subsequent relaunch restores latest recovery save"
        );
        let mut third_files = third_launch.files;
        let transient_fail = |_: &DataDir, _: &str, _: &[u8]| {
            Err(PersistError::Io(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "disk full",
            )))
        };
        assert!(
            third_files
                .write_session_with(
                    &third_update,
                    NOW,
                    |dir, target, at| dir.keep_aside(target, at),
                    transient_fail,
                )
                .is_err()
        );
        assert!(
            data_dir
                .read(RECOVERY_SESSION, Limits::SESSION.max_bytes)
                .unwrap()
                .is_some(),
            "recovery file stays on disk while primary rewrite has not succeeded"
        );
        third_files.save(&third_update, NOW).unwrap();
        assert!(
            data_dir.read(RECOVERY_SESSION, 64).unwrap().is_none(),
            "recovery file is removed once a retry primary write succeeds"
        );

        let missing_primary_dir = tempfile::tempdir().unwrap();
        let missing_primary_data = DataDir::new(missing_primary_dir.path());
        missing_primary_data
            .write_atomic(RECOVERY_SESSION, third_update.as_bytes())
            .unwrap();
        let recovered_missing = load(&missing_primary_data, LoadOptions::default(), NOW, |d| {
            (d, 0)
        });
        assert_eq!(
            recovered_missing.report.source,
            SessionSource::Backup {
                name: RECOVERY_SESSION.to_owned(),
                age_days: 0,
            }
        );
        assert!(
            format!("{:?}", recovered_missing.value).contains("https://recovered-3.test"),
            "removing a corrupt primary before relaunch still restores session-recovery.json"
        );
        let mut recovered_missing_files = recovered_missing.files;
        recovered_missing_files.save(&third_update, NOW).unwrap();
        assert!(
            missing_primary_data
                .read(RECOVERY_SESSION, 64)
                .unwrap()
                .is_none(),
            "saving primary cleans up session-recovery.json after missing-primary recovery"
        );

        let usable_dir = tempfile::tempdir().unwrap();
        let usable_data = DataDir::new(usable_dir.path());
        usable_data
            .write_atomic(
                SESSION,
                whole(&["https://usable.test"]).to_string().as_bytes(),
            )
            .unwrap();
        let loaded = load(&usable_data, LoadOptions::default(), NOW, |d| (d, 1));
        assert!(loaded.files.keep_aside);
        assert!(!loaded.files.target_unusable);
        let mut usable_files = loaded.files;
        assert!(
            usable_files
                .write_session_with(&second_update, NOW, unsupported, real_write)
                .is_err(),
            "usable primary with dropped rows must not silently succeed into a shadowed backup"
        );

        let newer_dir = tempfile::tempdir().unwrap();
        let newer_data = DataDir::new(newer_dir.path());
        let future = json!({ "version": SESSION_VERSION + 1, "tabs": [] });
        newer_data
            .write_atomic(SESSION, future.to_string().as_bytes())
            .unwrap();
        newer_data
            .write_atomic(&older_build_document(), b"{corrupt older sidecar")
            .unwrap();
        let (_, _, mut older_files) = load_plain(&newer_data);
        assert!(older_files.keep_aside);
        assert!(!older_files.target_unusable);
        assert!(
            older_files
                .write_session_with(&second_update, NOW, unsupported, real_write)
                .is_err(),
            "older-build sidecar must not write into or prune newer build daily backups"
        );
        assert!(newer_data.list(DAILY_BACKUP).is_empty());

        let partial_dir = tempfile::tempdir().unwrap();
        let partial_data = DataDir::new(partial_dir.path());
        let original_recovery = whole(&["https://partial-recovery.test"]).to_string();
        partial_data
            .write_atomic(RECOVERY_SESSION, original_recovery.as_bytes())
            .unwrap();
        let partial_loaded = load(&partial_data, LoadOptions::default(), NOW, |d| (d, 1));
        assert!(partial_loaded.files.keep_recovery_aside);
        let mut partial_files = partial_loaded.files;
        partial_files.save(&third_update, NOW).unwrap();
        assert!(!partial_data.exists(RECOVERY_SESSION));
        let aside_recovery: Vec<String> = partial_data
            .list("session-recovery-unreadable-")
            .into_iter()
            .collect();
        assert_eq!(aside_recovery.len(), 1);
        assert_eq!(
            partial_data.read(&aside_recovery[0], 4096).unwrap(),
            Some(original_recovery.into_bytes())
        );
    }
}
