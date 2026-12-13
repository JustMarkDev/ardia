use crate::closed::ParkedPins;
use crate::ids::ProfileId;
use crate::model::Millis;
use crate::persistence::documents::{MAX_PIN_BACKUPS, PINS_BACKUP, PINS_BACKUP_VERSION, PinBackup};
use crate::persistence::{DataDir, JsonProblem, Limits, PersistError, version_field, versioned};
use crate::state::{BrowserState, ProfileMap};
use crate::windows::WindowKind;
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub type PinCensus = IndexMap<ProfileId, HashSet<String>>;

static BESIDE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PinBackupStats {
    pub backups: u64,
    pub pins_backed_up: u64,
    pub failures: u64,
    pub beside: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PinBackupOutcome {
    #[default]
    None,
    BackedUp {
        pins: u64,
        beside: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum BackupTarget {
    PrimaryCreate,
    PrimaryExisting,
    BesideNew,
    BesideCreated(String),
}

impl BackupTarget {
    fn is_beside(&self) -> bool {
        matches!(
            self,
            BackupTarget::BesideNew | BackupTarget::BesideCreated(_)
        )
    }
}

struct Cover {
    at: Millis,
    base: Vec<Value>,
    document: BackupTarget,
    dropped: IndexMap<ProfileId, u64>,
    landed: HashSet<ProfileId>,
}

pub struct PinGuard {
    pub(crate) saved_revision: Option<u64>,
    census_saved: PinCensus,
    pins_saved: IndexMap<String, ParkedPins>,
    cover: Option<Cover>,
}

pub fn pin_census(state: &BrowserState) -> PinCensus {
    let mut census: PinCensus = IndexMap::new();
    let mut add = |profile: &ProfileId, key: String| {
        if profile.is_incognito() {
            return;
        }
        census.entry(profile.clone()).or_default().insert(key);
    };
    for w in state.windows.values() {
        if w.kind != WindowKind::Main {
            continue;
        }
        for id in &w.tab_ids {
            if let Some(tab) = state.tabs.get(id)
                && tab.pin.is_some()
            {
                add(&tab.profile_id, format!("t:{}", tab.pin_key()));
            }
        }
    }
    for g in state.groups.values() {
        if !g.pinned
            || !state
                .windows
                .get(&g.window_id)
                .is_some_and(|w| w.kind == WindowKind::Main)
        {
            continue;
        }
        add(&g.profile_id, format!("g:{}", g.pin_key()));
        for id in &g.tab_ids {
            if let Some(tab) = state.tabs.get(id) {
                add(&tab.profile_id, format!("t:{}", tab.pin_key()));
            }
        }
    }
    for (profile, park) in &state.persisted.parked_pins {
        for tab in &park.tabs {
            add(profile, format!("t:{}", tab.id));
        }
        for group in &park.groups {
            add(profile, format!("g:{}", group.id));
        }
    }
    census
}

pub fn dropped_pins(
    before: &PinCensus,
    after: &PinCensus,
    profiles: &ProfileMap,
) -> IndexMap<ProfileId, u64> {
    let mut dropped = IndexMap::new();
    for (profile, keys) in before {
        if !profiles.contains_key(profile) {
            continue;
        }
        let now = after.get(profile);
        let gone = keys
            .iter()
            .filter(|key| now.is_none_or(|set| !set.contains(*key)))
            .count() as u64;
        if gone > 0 {
            dropped.insert(profile.clone(), gone);
        }
    }
    dropped
}

mod snapshot;
pub use snapshot::pins_of;

fn positive_finite(value: &Value) -> bool {
    value.as_f64().is_some_and(|n| n.is_finite() && n > 0.0)
}

fn opt_str(obj: &serde_json::Map<String, Value>, key: &str) -> bool {
    obj.get(key).is_none_or(|v| v.is_null() || v.is_string())
}

fn opt_bool(obj: &serde_json::Map<String, Value>, key: &str) -> bool {
    obj.get(key).is_none_or(|v| v.is_null() || v.is_boolean())
}

fn strict_pin_valid(value: &Value) -> bool {
    if value.is_null() {
        return true;
    }
    let Some(obj) = value.as_object() else {
        return false;
    };
    match obj.get("as").and_then(Value::as_str) {
        Some("row") => true,
        Some("tile") => match obj.get("folder") {
            None | Some(Value::Null) => true,
            Some(Value::Object(folder)) => {
                folder.get("id").is_some_and(Value::is_string)
                    && folder.get("name").is_some_and(Value::is_string)
                    && folder
                        .get("renamedAt")
                        .is_none_or(|v| v.is_null() || v.as_i64().is_some())
            }
            Some(_) => false,
        },
        _ => false,
    }
}

fn strict_parked_tab_valid(raw_tab: &Value) -> bool {
    let Some(obj) = raw_tab.as_object() else {
        return false;
    };
    if !obj.get("id").is_some_and(Value::is_string)
        || !obj.get("url").is_some_and(Value::is_string)
        || !obj.get("profileId").is_some_and(Value::is_string)
    {
        return false;
    }
    for key in [
        "title",
        "favicon",
        "customTitle",
        "customIcon",
        "pinnedUrl",
        "tileLetters",
        "groupId",
        "restoreFrom",
    ] {
        if !opt_str(obj, key) {
            return false;
        }
    }
    if !opt_bool(obj, "muted") || !opt_bool(obj, "reopenAtPinnedUrl") {
        return false;
    }
    if !obj
        .get("zoom")
        .is_none_or(|v| v.is_null() || positive_finite(v))
    {
        return false;
    }
    if !obj.get("pin").is_none_or(strict_pin_valid) {
        return false;
    }
    if !obj.get("engine").is_none_or(|v| {
        v.is_null() || serde_json::from_value::<crate::model::PageEngine>(v.clone()).is_ok()
    }) {
        return false;
    }
    if !obj
        .get("lastActiveAt")
        .is_none_or(|v| v.is_null() || v.as_i64().is_some())
    {
        return false;
    }
    true
}

fn strict_parked_group_valid(raw_group: &Value) -> bool {
    let Some(obj) = raw_group.as_object() else {
        return false;
    };
    if !obj.get("id").is_some_and(Value::is_string) {
        return false;
    }
    for key in ["name", "icon", "parentId"] {
        if !opt_str(obj, key) {
            return false;
        }
    }
    if !opt_bool(obj, "collapsed") {
        return false;
    }
    if !obj.get("color").is_none_or(|v| {
        v.is_null() || serde_json::from_value::<crate::groups::GroupColor>(v.clone()).is_ok()
    }) {
        return false;
    }
    true
}

fn strict_split_valid(raw_split: &Value) -> bool {
    let Some(obj) = raw_split.as_object() else {
        return false;
    };
    if !matches!(
        obj.get("orientation").and_then(Value::as_str),
        Some("horizontal" | "vertical")
    ) {
        return false;
    }
    let Some(slots) = obj.get("slots").and_then(Value::as_array) else {
        return false;
    };
    if slots.is_empty() {
        return false;
    }
    let mut panes = 0usize;
    for slot in slots {
        let Some(slot_obj) = slot.as_object() else {
            return false;
        };
        if !slot_obj.get("size").is_some_and(positive_finite) {
            return false;
        }
        if let Some(tab_id) = slot_obj.get("tabId") {
            if tab_id.as_str().is_none_or(str::is_empty) {
                return false;
            }
            if slot_obj.get("stack").is_some_and(|v| !v.is_null())
                || slot_obj.get("stackSizes").is_some_and(|v| !v.is_null())
            {
                return false;
            }
            panes += 1;
        } else if let Some(stack) = slot_obj.get("stack").and_then(Value::as_array) {
            if stack.len() != 2
                || !stack
                    .iter()
                    .all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            {
                return false;
            }
            if let Some(sizes) = slot_obj.get("stackSizes")
                && !sizes.is_null()
            {
                let Some(sizes) = sizes.as_array() else {
                    return false;
                };
                if sizes.len() != 2 || !sizes.iter().all(positive_finite) {
                    return false;
                }
            }
            panes += 2;
        } else {
            return false;
        }
    }
    panes >= 2
}

fn strict_parse_backups(rows: &[Value]) -> Option<Vec<Value>> {
    for row in rows {
        let obj = row.as_object()?;
        obj.get("at")?.as_i64()?;
        let raw_dropped = obj.get("dropped")?.as_object()?;
        if !raw_dropped.values().all(|v| v.as_u64().is_some()) {
            return None;
        }
        let raw_pins = obj.get("pins")?.as_object()?;
        let parsed = PinBackup::deserialize(row).ok()?;
        if parsed.dropped.len() != raw_dropped.len() || parsed.pins.len() != raw_pins.len() {
            return None;
        }
        for (key, raw_park) in raw_pins {
            let park_obj = raw_park.as_object()?;
            let raw_tabs = park_obj.get("tabs")?.as_array()?;
            let raw_groups = park_obj.get("groups")?.as_array()?;
            let parsed_park = parsed.pins.get(key)?;
            if parsed_park.tabs.len() != raw_tabs.len()
                || parsed_park.groups.len() != raw_groups.len()
                || !raw_tabs.iter().all(strict_parked_tab_valid)
                || !raw_groups.iter().all(strict_parked_group_valid)
            {
                return None;
            }
            if let Some(raw_splits) = park_obj.get("splits")
                && !raw_splits.is_null()
            {
                let raw_splits = raw_splits.as_array()?;
                let parsed_len = parsed_park.splits.as_ref().map_or(0, Vec::len);
                if parsed_len != raw_splits.len() || !raw_splits.iter().all(strict_split_valid) {
                    return None;
                }
            }
        }
    }
    Some(rows.to_vec())
}

fn read_backup_target(dir: &DataDir) -> (Vec<Value>, BackupTarget) {
    match dir.read_json(PINS_BACKUP, Limits::DOCUMENT) {
        Ok(None) => (Vec::new(), BackupTarget::PrimaryCreate),
        Ok(Some(Value::Object(doc)))
            if version_field(doc.get("version"))
                .is_some_and(|version| version <= PINS_BACKUP_VERSION) =>
        {
            match doc
                .get("backups")
                .and_then(Value::as_array)
                .and_then(|rows| strict_parse_backups(rows))
            {
                Some(base) => (base, BackupTarget::PrimaryExisting),
                None => (Vec::new(), BackupTarget::BesideNew),
            }
        }
        _ => (Vec::new(), BackupTarget::BesideNew),
    }
}

fn create_beside(dir: &DataDir, now: Millis, bytes: &[u8]) -> Result<String, PersistError> {
    for _ in 0..64 {
        let seq = BESIDE_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        let name = format!("pins-backup-{now}-{seq}.json");
        if dir.create_new(&name, bytes)? {
            return Ok(name);
        }
    }
    Err(PersistError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free pin backup name",
    )))
}

fn serialize_bounded(mut backups: Vec<Value>, max_bytes: usize) -> Result<Vec<u8>, PersistError> {
    let limits = Limits {
        max_bytes,
        max_depth: Limits::DOCUMENT.max_depth,
    };
    loop {
        let payload = versioned(
            serde_json::json!({ "backups": &backups }),
            "version",
            PINS_BACKUP_VERSION,
        );
        let bytes =
            serde_json::to_vec(&payload).map_err(|_| PersistError::Json(JsonProblem::Invalid))?;
        match crate::persistence::guard::parse(&bytes, limits) {
            Ok(_) => return Ok(bytes),
            Err(JsonProblem::TooLarge) if backups.len() > 1 => {
                backups.remove(0);
            }
            Err(problem) => return Err(PersistError::Json(problem)),
        }
    }
}

impl PinGuard {
    pub fn new(initial: Arc<BrowserState>) -> Self {
        let census_saved = pin_census(&initial);
        let profiles = census_saved.keys().cloned().collect::<Vec<_>>();
        PinGuard {
            saved_revision: None,
            census_saved,
            pins_saved: pins_of(&initial, &profiles),
            cover: None,
        }
    }

    pub fn prepare(
        &mut self,
        dir: &DataDir,
        next: &Arc<BrowserState>,
        now: Millis,
    ) -> Result<PinBackupOutcome, PersistError> {
        self.prepare_with_limit(dir, next, now, Limits::DOCUMENT.max_bytes)
    }

    fn prepare_with_limit(
        &mut self,
        dir: &DataDir,
        next: &Arc<BrowserState>,
        now: Millis,
        max_bytes: usize,
    ) -> Result<PinBackupOutcome, PersistError> {
        if self.census_saved.is_empty() {
            return Ok(PinBackupOutcome::None);
        }
        let dropped = dropped_pins(&self.census_saved, &pin_census(next), &next.profiles);
        if let Some(cover) = &mut self.cover {
            cover
                .dropped
                .retain(|profile, _| next.profiles.contains_key(profile));
            cover
                .landed
                .retain(|profile| next.profiles.contains_key(profile));
        }
        let missing: Vec<(ProfileId, u64)> = dropped
            .iter()
            .filter(|(profile, _)| {
                self.cover
                    .as_ref()
                    .is_none_or(|cover| !cover.landed.contains(*profile))
            })
            .map(|(profile, count)| (profile.clone(), *count))
            .collect();
        if missing.is_empty() {
            return Ok(PinBackupOutcome::None);
        }
        let cover = self.cover.get_or_insert_with(|| {
            let (base, document) = read_backup_target(dir);
            Cover {
                at: now,
                base,
                document,
                dropped: IndexMap::new(),
                landed: HashSet::new(),
            }
        });
        for (profile, count) in &missing {
            cover.dropped.insert(profile.clone(), *count);
        }
        let entry = PinBackup {
            at: cover.at,
            dropped: cover
                .dropped
                .iter()
                .map(|(p, n)| (p.as_str().to_owned(), *n))
                .collect(),
            pins: cover
                .dropped
                .keys()
                .filter_map(|profile| self.pins_saved.get_key_value(profile.as_str()))
                .map(|(profile, pins)| (profile.clone(), pins.clone()))
                .collect(),
        };
        let entry_value =
            serde_json::to_value(&entry).map_err(|_| PersistError::Json(JsonProblem::Invalid))?;
        let mut backups = cover.base.clone();
        backups.push(entry_value);
        let over = backups.len().saturating_sub(MAX_PIN_BACKUPS);
        backups.drain(..over);
        let bytes = serialize_bounded(backups, max_bytes)?;
        match &cover.document {
            BackupTarget::PrimaryCreate => {
                if dir.create_new(PINS_BACKUP, &bytes)? {
                    cover.document = BackupTarget::PrimaryExisting;
                } else {
                    let beside_name = create_beside(dir, now, &bytes)?;
                    cover.base.clear();
                    cover.document = BackupTarget::BesideCreated(beside_name);
                }
            }
            BackupTarget::PrimaryExisting => {
                dir.write_atomic(PINS_BACKUP, &bytes)?;
            }
            BackupTarget::BesideNew => {
                let beside_name = create_beside(dir, now, &bytes)?;
                cover.document = BackupTarget::BesideCreated(beside_name);
            }
            BackupTarget::BesideCreated(name) => {
                dir.write_atomic(name, &bytes)?;
            }
        }
        let mut fresh_pins = 0u64;
        for (profile, count) in missing {
            if cover.landed.insert(profile) {
                fresh_pins = fresh_pins.saturating_add(count);
            }
        }
        Ok(PinBackupOutcome::BackedUp {
            pins: fresh_pins,
            beside: cover.document.is_beside(),
        })
    }

    pub fn commit(&mut self, next: Arc<BrowserState>) {
        *self = Self::new(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{Action, NewTab, PageUpdate};
    use crate::ids::IdGen;
    use crate::model::TabPin;
    use crate::persistence::documents::load_pin_backups;
    use crate::persistence::session::{LoadOptions, SessionData};

    fn base_state() -> (
        BrowserState,
        IdGen,
        crate::ids::WindowId,
        ProfileId,
        ProfileId,
    ) {
        let now = 1_795_000_000_000;
        let ids = IdGen::with_launch("pg");
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), now);
        let (state, out) = state
            .reduce(
                Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://a.example/".into()),
                    frame: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let win = out.window.unwrap();
        let default_profile = state.windows[&win].profile_id.clone();
        let t_a = state.windows[&win].tab_ids[0].clone();
        let (state, _) = state
            .reduce(
                Action::SetPin {
                    tab: t_a,
                    pin: Some(TabPin::TILE),
                },
                now,
                &ids,
            )
            .unwrap();
        let (state, out) = state
            .reduce(
                Action::CreateProfile {
                    name: "Work".into(),
                    color: None,
                    icon: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let work = out.profile.unwrap();
        let (state, _) = state
            .reduce(
                Action::NewTab {
                    window: win.clone(),
                    tab: NewTab {
                        url: Some("https://b.work/".into()),
                        profile: Some(work.clone()),
                        background: true,
                        pin: Some(TabPin::Row),
                        ..Default::default()
                    },
                },
                now,
                &ids,
            )
            .unwrap();
        (state, ids, win, default_profile, work)
    }

    #[test]
    fn pin_guard_releases_cleared_history() {
        let (state, ids, _, profile, _) = base_state();
        let store = crate::BrowserStore::in_memory_with_clock(state, ids, || 42);
        let visit = Action::RecordVisit {
            profile: profile.clone(),
            url: "https://example.test/".into(),
            title: "Example".into(),
            favicon: None,
        };
        store.dispatch(visit.clone()).unwrap();
        let history = || Arc::downgrade(store.snapshot().history_of(&profile).unwrap());
        let initial = history();
        let mut guard = PinGuard::new(store.snapshot());
        store.dispatch(visit).unwrap();
        let retained_at_start = initial.strong_count();
        guard.commit(store.snapshot());
        let saved = history();
        store
            .dispatch(Action::ClearHistory {
                profile,
                since: None,
                until: Millis::MAX,
            })
            .unwrap();
        assert_eq!([retained_at_start, saved.strong_count()], [0, 0]);
    }

    #[test]
    fn retry_after_session_failure_never_repeats_or_piles_up_backup_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let (initial, ids, win, default_profile, work) = base_state();
        let now = 1_795_000_001_000;
        let mut guard = PinGuard::new(Arc::new(initial.clone()));

        let pin_a = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let (after_a, _) = initial
            .reduce(
                Action::SetPin {
                    tab: pin_a,
                    pin: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let after_a = Arc::new(after_a);
        assert_eq!(
            guard.prepare(&dir, &after_a, now).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: false
            }
        );
        assert_eq!(
            guard.prepare(&dir, &after_a, now + 500).unwrap(),
            PinBackupOutcome::None,
            "retrying the same unsaved state does not write a second backup"
        );
        assert_eq!(load_pin_backups(&dir).len(), 1);

        let pin_b = after_a.windows[&win]
            .tab_ids
            .iter()
            .find(|t| after_a.tabs[*t].profile_id == work && after_a.tabs[*t].is_pinned())
            .unwrap()
            .clone();
        let (after_b, _) = after_a
            .reduce(
                Action::SetPin {
                    tab: pin_b,
                    pin: None,
                },
                now + 1000,
                &ids,
            )
            .unwrap();
        let after_b = Arc::new(after_b);
        assert_eq!(
            guard.prepare(&dir, &after_b, now + 1000).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: false
            }
        );
        let backups = load_pin_backups(&dir);
        assert_eq!(
            backups.len(),
            1,
            "one combined backup entry covers both profiles of the same unsaved baseline"
        );
        assert_eq!(backups[0].dropped.get(default_profile.as_str()), Some(&1));
        assert_eq!(backups[0].dropped.get(work.as_str()), Some(&1));
        assert!(backups[0].pins.contains_key(default_profile.as_str()));
        assert!(backups[0].pins.contains_key(work.as_str()));

        guard.commit(after_b);
    }

    #[test]
    fn deleting_profile_while_backup_waits_omits_it_from_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let (initial, ids, win, _default_profile, work) = base_state();
        let now = 1_795_000_002_000;
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let pin_b = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| initial.tabs[*t].profile_id == work && initial.tabs[*t].is_pinned())
            .unwrap()
            .clone();
        let (after_drop, _) = initial
            .reduce(
                Action::SetPin {
                    tab: pin_b,
                    pin: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let (after_delete, _) = after_drop
            .reduce(Action::DeleteProfile { profile: work }, now + 100, &ids)
            .unwrap();
        assert_eq!(
            guard
                .prepare(&dir, &Arc::new(after_delete), now + 100)
                .unwrap(),
            PinBackupOutcome::None
        );
        assert!(load_pin_backups(&dir).is_empty());
    }

    #[test]
    fn partially_damaged_archive_is_preserved_byte_for_byte_and_new_backup_goes_beside() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let damaged =
            br#"{"version":1,"backups":[{"at":1,"dropped":{"default":1},"pins":"damaged"}]}"#;
        dir.write_atomic(PINS_BACKUP, damaged).unwrap();
        let (initial, ids, win, default_profile, _work) = base_state();
        let now = 1_795_000_003_000;
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let pin_a = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let (after_a, _) = initial
            .reduce(
                Action::SetPin {
                    tab: pin_a,
                    pin: None,
                },
                now,
                &ids,
            )
            .unwrap();
        assert_eq!(
            guard.prepare(&dir, &Arc::new(after_a), now).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: true
            }
        );
        assert_eq!(
            std::fs::read(tmp.path().join(PINS_BACKUP)).unwrap(),
            damaged,
            "a partially damaged pins-backup.json must remain byte-for-byte untouched"
        );
        assert_eq!(dir.list("pins-backup-").len(), 1);
    }

    #[test]
    fn oversized_backup_fails_instead_of_writing_an_unreadable_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let (initial, ids, win, default_profile, _work) = base_state();
        let now = 1_795_000_004_000;
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let pin_a = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let (after_a, _) = initial
            .reduce(
                Action::SetPin {
                    tab: pin_a,
                    pin: None,
                },
                now,
                &ids,
            )
            .unwrap();
        let result = guard.prepare_with_limit(&dir, &Arc::new(after_a), now, 32);
        assert!(matches!(
            result,
            Err(PersistError::Json(JsonProblem::TooLarge))
        ));
        assert!(!dir.exists(PINS_BACKUP));
    }

    #[test]
    fn away_from_home_pin_backs_up_at_its_pinned_home_url() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let (initial, ids, win, default_profile, _work) = base_state();
        let now = 1_795_000_005_000;
        let pin_a = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let (state, _) = initial
            .reduce(
                Action::RecordVisit {
                    profile: default_profile.clone(),
                    url: "https://a.example/".into(),
                    title: "Home Title".into(),
                    favicon: Some("home-icon".into()),
                },
                now,
                &ids,
            )
            .unwrap();
        let (state, _) = state
            .reduce(
                Action::UpdatePage {
                    tab: pin_a.clone(),
                    update: PageUpdate {
                        url: Some("https://a.example/wandered".into()),
                        title: Some("Wandered".into()),
                        loading: Some(false),
                        ..PageUpdate::default()
                    },
                },
                now,
                &ids,
            )
            .unwrap();
        let mut guard = PinGuard::new(Arc::new(state.clone()));
        let (state, _) = state
            .reduce(
                Action::ClearHistory {
                    profile: default_profile.clone(),
                    since: None,
                    until: now,
                },
                now,
                &ids,
            )
            .unwrap();
        let (dropped, _) = state
            .reduce(
                Action::SetPin {
                    tab: pin_a,
                    pin: None,
                },
                now + 10,
                &ids,
            )
            .unwrap();
        guard.prepare(&dir, &Arc::new(dropped), now + 10).unwrap();
        let backups = load_pin_backups(&dir);
        let backed = &backups[0].pins[default_profile.as_str()].tabs[0];
        assert_eq!(backed.snapshot.url, "https://a.example/");
        assert_eq!(backed.snapshot.title, "Home Title");
        assert_eq!(backed.snapshot.favicon.as_deref(), Some("home-icon"));
        assert!(backed.restore_from.is_none());
    }

    #[test]
    fn retry_refreshes_dropped_count_when_more_pins_drop_before_backup_lands() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let (initial, ids, win, default_profile, _work) = base_state();
        let now = 1_795_000_006_000;
        let (initial, out) = initial
            .reduce(
                Action::NewTab {
                    window: win.clone(),
                    tab: NewTab {
                        url: Some("https://second.example/".into()),
                        profile: Some(default_profile.clone()),
                        background: true,
                        pin: Some(TabPin::Row),
                        ..Default::default()
                    },
                },
                now,
                &ids,
            )
            .unwrap();
        let second_pin = out.tab.unwrap();
        let first_pin = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                **t != second_pin
                    && initial.tabs[*t].profile_id == default_profile
                    && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let (drop_one, _) = initial
            .reduce(
                Action::SetPin {
                    tab: first_pin,
                    pin: None,
                },
                now + 1,
                &ids,
            )
            .unwrap();
        assert!(
            guard
                .prepare_with_limit(&dir, &Arc::new(drop_one.clone()), now + 1, 16)
                .is_err()
        );
        let (drop_two, _) = drop_one
            .reduce(
                Action::SetPin {
                    tab: second_pin,
                    pin: None,
                },
                now + 2,
                &ids,
            )
            .unwrap();
        assert_eq!(
            guard.prepare(&dir, &Arc::new(drop_two), now + 2).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 2,
                beside: false
            }
        );
        let backups = load_pin_backups(&dir);
        assert_eq!(backups[0].dropped.get(default_profile.as_str()), Some(&2));
    }

    #[cfg(unix)]
    #[test]
    fn beside_backup_never_clobbers_a_dangling_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        dir.write_atomic(PINS_BACKUP, b"{ corrupt").unwrap();
        let now = 1_795_000_007_000;
        let start = BESIDE_COUNTER.load(Ordering::Relaxed) + 1;
        let mut blocked = Vec::new();
        for seq in start..start + 16 {
            let name = format!("pins-backup-{now}-{seq}.json");
            std::os::unix::fs::symlink(
                tmp.path().join("does-not-exist.json"),
                tmp.path().join(&name),
            )
            .unwrap();
            blocked.push(name);
        }
        let (initial, ids, win, default_profile, _work) = base_state();
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let pin_a = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let (after_a, _) = initial
            .reduce(
                Action::SetPin {
                    tab: pin_a,
                    pin: None,
                },
                now,
                &ids,
            )
            .unwrap();
        assert_eq!(
            guard.prepare(&dir, &Arc::new(after_a), now).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: true
            }
        );
        for name in &blocked {
            assert!(
                std::fs::symlink_metadata(tmp.path().join(name))
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "the pre-existing dangling symlink {name} was never overwritten"
            );
        }
        assert!(
            !tmp.path().join("does-not-exist.json").exists(),
            "the symlink target was never created"
        );
    }

    #[test]
    fn partially_damaged_splits_in_archive_are_preserved_byte_for_byte() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let damaged = br#"{"version":1,"backups":[{"at":1,"dropped":{"default":1},"pins":{"default":{"tabs":[],"groups":[],"splits":["bad-split"]}}}]}"#;
        dir.write_atomic(PINS_BACKUP, damaged).unwrap();
        let (initial, ids, win, default_profile, _work) = base_state();
        let now = 1_795_000_008_000;
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let pin_a = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let (after_a, _) = initial
            .reduce(
                Action::SetPin {
                    tab: pin_a,
                    pin: None,
                },
                now,
                &ids,
            )
            .unwrap();
        assert_eq!(
            guard.prepare(&dir, &Arc::new(after_a), now).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: true
            }
        );
        assert_eq!(
            std::fs::read(tmp.path().join(PINS_BACKUP)).unwrap(),
            damaged
        );
        assert_eq!(dir.list("pins-backup-").len(), 1);
    }

    #[test]
    fn partially_damaged_stack_sizes_in_archive_are_preserved_byte_for_byte() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let damaged = br#"{"version":1,"backups":[{"at":1,"dropped":{"default":1},"pins":{"default":{"tabs":[],"groups":[],"splits":[{"orientation":"horizontal","slots":[{"size":0.5,"stack":["a","b"],"stackSizes":[0.8,"bad"]},{"size":0.5,"tabId":"c"}]}]}}}]}"#;
        dir.write_atomic(PINS_BACKUP, damaged).unwrap();
        let (initial, ids, win, default_profile, _work) = base_state();
        let now = 1_795_000_009_000;
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let pin_a = initial.windows[&win]
            .tab_ids
            .iter()
            .find(|t| {
                initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
            })
            .unwrap()
            .clone();
        let (after_a, _) = initial
            .reduce(
                Action::SetPin {
                    tab: pin_a,
                    pin: None,
                },
                now,
                &ids,
            )
            .unwrap();
        assert_eq!(
            guard.prepare(&dir, &Arc::new(after_a), now).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: true
            }
        );
        assert_eq!(
            std::fs::read(tmp.path().join(PINS_BACKUP)).unwrap(),
            damaged
        );
        assert_eq!(dir.list("pins-backup-").len(), 1);
    }

    #[test]
    fn damaged_nested_tab_and_group_fields_stay_untouched_and_beside_backups_load() {
        let cases: &[&[u8]] = &[
            br#"{"version":1,"backups":[{"at":1,"dropped":{"default":1},"pins":{"default":{"tabs":[{"id":"p1","url":"https://a.example/","profileId":"default","groupId":123}],"groups":[]}}}]}"#,
            br#"{"version":1,"backups":[{"at":1,"dropped":{"default":1},"pins":{"default":{"tabs":[],"groups":[{"id":"g1","name":"Work","parentId":456}]}}}]}"#,
            br#"{"version":1,"backups":[{"at":1,"dropped":{"default":1},"pins":{"default":{"tabs":[{"id":"p1","url":"https://a.example/","profileId":"default","pin":{"as":"invalid"}}],"groups":[]}}}]}"#,
            br#"{"version":1,"backups":[{"at":1,"dropped":{"default":1},"pins":{"default":{"tabs":[],"groups":[{"id":"g1","name":"Work","color":"neon"}]}}}]}"#,
        ];
        for (i, damaged) in cases.iter().enumerate() {
            let tmp = tempfile::tempdir().unwrap();
            let dir = DataDir::new(tmp.path());
            dir.write_atomic(PINS_BACKUP, damaged).unwrap();
            let (initial, ids, win, default_profile, _work) = base_state();
            let now = 1_795_000_010_000 + (i as i64) * 1000;
            let mut guard = PinGuard::new(Arc::new(initial.clone()));
            let pin_a = initial.windows[&win]
                .tab_ids
                .iter()
                .find(|t| {
                    initial.tabs[*t].profile_id == default_profile && initial.tabs[*t].is_pinned()
                })
                .unwrap()
                .clone();
            let (after_a, _) = initial
                .reduce(
                    Action::SetPin {
                        tab: pin_a,
                        pin: None,
                    },
                    now,
                    &ids,
                )
                .unwrap();
            assert_eq!(
                guard.prepare(&dir, &Arc::new(after_a), now).unwrap(),
                PinBackupOutcome::BackedUp {
                    pins: 1,
                    beside: true
                },
                "case {i}"
            );
            assert_eq!(
                std::fs::read(tmp.path().join(PINS_BACKUP)).unwrap(),
                *damaged,
                "case {i}"
            );
            assert_eq!(dir.list("pins-backup-").len(), 1, "case {i}");
            let loaded = load_pin_backups(&dir);
            assert!(
                loaded.iter().any(|entry| entry.at == now),
                "case {i}: load_pin_backups returns beside-written entry"
            );
        }
    }

    #[test]
    fn valid_stacked_split_backup_appends_to_primary_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let (mut initial, ids, win, default_profile, _work) = base_state();
        let now = 1_795_000_020_000;
        let (s0, out_a) = initial
            .reduce(
                Action::NewTab {
                    window: win.clone(),
                    tab: NewTab {
                        url: Some("https://a.example/".into()),
                        profile: Some(default_profile.clone()),
                        pin: Some(crate::model::TabPin::Row),
                        background: true,
                        ..NewTab::default()
                    },
                },
                now,
                &ids,
            )
            .unwrap();
        let row_a = out_a.tab.unwrap();
        let (s1, out_b) = s0
            .reduce(
                Action::NewTab {
                    window: win.clone(),
                    tab: NewTab {
                        url: Some("https://b.example/".into()),
                        profile: Some(default_profile.clone()),
                        pin: Some(crate::model::TabPin::Row),
                        background: true,
                        ..NewTab::default()
                    },
                },
                now,
                &ids,
            )
            .unwrap();
        let row_b = out_b.tab.unwrap();
        let (s2, out_c) = s1
            .reduce(
                Action::NewTab {
                    window: win.clone(),
                    tab: NewTab {
                        url: Some("https://c.example/".into()),
                        profile: Some(default_profile.clone()),
                        pin: Some(crate::model::TabPin::Row),
                        background: true,
                        ..NewTab::default()
                    },
                },
                now,
                &ids,
            )
            .unwrap();
        let row_c = out_c.tab.unwrap();
        initial = s2;
        let stacked = crate::splits::SplitView::new(
            crate::ids::SplitId::new("sp-stack"),
            win,
            crate::model::Orientation::Horizontal,
            vec![
                crate::splits::SplitSlot::Stack {
                    size: 0.5,
                    stack: [row_a.clone(), row_b.clone()],
                    stack_sizes: [0.4, 0.6],
                },
                crate::splits::SplitSlot::Pane {
                    size: 0.5,
                    tab_id: row_c,
                },
            ],
        );
        Arc::make_mut(&mut initial.splits).insert(stacked.id.clone(), Arc::new(stacked));
        let mut guard = PinGuard::new(Arc::new(initial.clone()));
        let (after_a, _) = initial
            .reduce(
                Action::SetPin {
                    tab: row_a,
                    pin: None,
                },
                now + 10,
                &ids,
            )
            .unwrap();
        let after_a = Arc::new(after_a);
        assert_eq!(
            guard.prepare(&dir, &after_a, now + 10).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: false
            }
        );
        guard.commit(Arc::clone(&after_a));
        let (after_b, _) = after_a
            .reduce(
                Action::SetPin {
                    tab: row_b,
                    pin: None,
                },
                now + 20,
                &ids,
            )
            .unwrap();
        assert_eq!(
            guard.prepare(&dir, &Arc::new(after_b), now + 20).unwrap(),
            PinBackupOutcome::BackedUp {
                pins: 1,
                beside: false
            }
        );
        assert!(dir.list("pins-backup-").is_empty());
        let backups = load_pin_backups(&dir);
        assert_eq!(backups.len(), 2);
        assert_eq!(
            backups[0].pins[default_profile.as_str()]
                .splits
                .as_ref()
                .map(Vec::len),
            Some(1)
        );
    }
}
