use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::scope::{LogFile, ScopeState};
use ardia_telemetry::Consent;
use parking_lot::Mutex;
use serde_json::Value;

use super::outside::EngineOutside;
use super::store::{
    CommitError, Effect, Entry, Head, HeadId, OpenError, Owed, Scopes, StoreHandle, Txn, new_sgen,
};

pub const SCOPE_GEN: &str = "scopeGen";
const DOC_IDLE_MS: i64 = 5 * 60_000;
pub const STALE_COMMITS: &str = "sync_stale_commits";

pub fn sgen_of(state: &ScopeState) -> Option<&str> {
    state.other.get(SCOPE_GEN).and_then(Value::as_str)
}

pub fn ensure_sgen(state: &mut ScopeState) -> String {
    if let Some(known) = sgen_of(state) {
        return known.to_owned();
    }
    let fresh = new_sgen();
    state
        .other
        .insert(SCOPE_GEN.to_owned(), Value::String(fresh.clone()));
    fresh
}

pub fn lasting(doc: &SyncDoc) -> SyncDoc {
    SyncDoc {
        last_synced_at: None,
        clock: None,
        ..doc.clone()
    }
}

fn doc_changed_lastingly(meta: &SyncDoc, head: &Head) -> bool {
    let clock_unsaved =
        meta.clock != head.doc.clock && meta.clock.as_deref() != head.clock.as_deref();
    lasting(meta) != lasting(&head.doc) || clock_unsaved
}

pub enum Live<'a> {
    None,
    Named(&'a str),
    State(&'a str, &'a mut ScopeState),
}

impl Live<'_> {
    fn name(&self) -> Option<&str> {
        match self {
            Live::None => None,
            Live::Named(name) | Live::State(name, _) => Some(name),
        }
    }
}

#[derive(Default)]
pub struct Step {
    pub outgoing: Option<Vec<LogFile>>,
    pub applying: Vec<Value>,
    pub touched: Option<(HashSet<String>, HashSet<String>)>,
    pub deltas: Vec<String>,
    pub effects: Vec<Effect>,
    pub clock: Option<String>,
    pub keep_doc_out: bool,
    pub doc_edit: Option<DocEdit>,
}

pub type DocOp = Arc<dyn Fn(&mut SyncDoc) -> bool + Send + Sync>;

pub struct DocEdit(pub DocOp);

impl DocEdit {
    pub fn onto(&self, doc: &SyncDoc) -> Option<SyncDoc> {
        let mut edited = doc.clone();
        (self.0)(&mut edited).then_some(edited)
    }

    fn apply_live(&self, doc: &mut SyncDoc) {
        let _ = (self.0)(doc);
    }
}

fn no_longer_applies() -> CommitError {
    CommitError::Invalid("the sync setting no longer applies to what's saved".into())
}

pub struct Writer {
    store: Option<StoreHandle>,
    problem: Option<OpenError>,
    at: HeadId,
    outside: Arc<EngineOutside>,
    mark_due: Option<String>,
    acks_due: Vec<String>,
    doc_saved_at: i64,
    broken: Option<CommitError>,
    consent: Mutex<Option<Consent>>,
    deferred: Option<Deferred>,
    based_on: Based,
    #[cfg(test)]
    pub wrote_ahead: Option<Box<dyn FnMut() + Send>>,
}

#[derive(Clone, Default)]
pub struct Based {
    pub setup: Option<super::store::SetupId>,
    pub doc: Arc<SyncDoc>,
}

impl Based {
    fn of(head: &Head) -> Based {
        Based {
            setup: head.setup.clone(),
            doc: head.doc.clone(),
        }
    }
}

struct Deferred {
    data_dir: std::path::PathBuf,
    fs: Arc<dyn super::store::Durable>,
    live_baseline: SyncDoc,
}

fn now_ms() -> i64 {
    ardia_state::store::now_ms()
}

impl Writer {
    pub fn new(
        opened: Result<StoreHandle, OpenError>,
        outside: Arc<EngineOutside>,
        legacy: Option<(std::path::PathBuf, Arc<dyn super::store::Durable>, SyncDoc)>,
    ) -> Writer {
        let (store, problem) = match opened {
            Ok(store) => (Some(store), None),
            Err(problem) => {
                log::warn!("[sync] {problem}");
                (None, Some(problem))
            }
        };
        let (at, based_on) = store
            .as_ref()
            .map(|s| {
                let store = s.lock();
                (store.head().id, Based::of(store.head()))
            })
            .unwrap_or_default();
        Writer {
            store,
            problem,
            at,
            outside,
            mark_due: None,
            acks_due: Vec::new(),
            doc_saved_at: now_ms(),
            broken: None,
            consent: Mutex::new(None),
            deferred: legacy.map(|(data_dir, fs, live_baseline)| Deferred {
                data_dir,
                fs,
                live_baseline,
            }),
            based_on,
            #[cfg(test)]
            wrote_ahead: None,
        }
    }

    pub fn deferred(&self) -> bool {
        self.deferred.is_some()
    }

    pub fn deferred_baseline(&self) -> Option<&SyncDoc> {
        self.deferred
            .as_ref()
            .map(|deferred| &deferred.live_baseline)
    }

    pub fn migrated(&mut self) {
        self.deferred = None;
    }

    fn save_deferred(
        &mut self,
        doc: &Mutex<SyncDoc>,
        edit: Option<&DocEdit>,
    ) -> Result<HeadId, CommitError> {
        let Some(handle) = self.store.clone() else {
            return Ok(self.at);
        };
        let Some(deferred) = self.deferred.as_mut() else {
            return Ok(self.at);
        };
        let Some(edit) = edit else {
            let meta = doc.lock().clone();
            if lasting(&meta) == lasting(&deferred.live_baseline) {
                return Ok(self.at);
            }
            return self.write_deferred(&handle, meta);
        };
        let held = handle.lock();
        match super::store::migrate::still_deferred(deferred.fs.as_ref(), &deferred.data_dir) {
            Ok(true) => {}
            Ok(false) => {
                drop(held);
                return Err(self.failed(CommitError::Stale));
            }
            Err(problem) => {
                drop(held);
                return Err(self.failed(CommitError::Io(format!(
                    "sync.json couldn't be checked: {problem}"
                ))));
            }
        }
        let saved_doc =
            super::store::migrate::waiting_legacy_doc(deferred.fs.as_ref(), &deferred.data_dir)
                .map_err(CommitError::Io)?;
        let Some(meta) = edit.onto(&saved_doc) else {
            return Err(no_longer_applies());
        };
        let outcome = if lasting(&meta) == lasting(&saved_doc) {
            Ok(())
        } else {
            super::store::migrate::patch_legacy_doc(
                deferred.fs.as_ref(),
                &deferred.data_dir,
                &saved_doc,
                &meta,
            )
            .map_err(CommitError::Io)
        };
        if outcome.is_ok() {
            edit.apply_live(&mut deferred.live_baseline);
            edit.apply_live(&mut doc.lock());
        }
        drop(held);
        outcome
            .map(|()| self.at)
            .map_err(|problem| self.failed(problem))
    }

    fn write_deferred(
        &mut self,
        handle: &StoreHandle,
        meta: SyncDoc,
    ) -> Result<HeadId, CommitError> {
        let Some(deferred) = self.deferred.as_mut() else {
            return Ok(self.at);
        };
        let held = handle.lock();
        match super::store::migrate::still_deferred(deferred.fs.as_ref(), &deferred.data_dir) {
            Ok(true) => {}
            Ok(false) => {
                drop(held);
                return Err(self.failed(CommitError::Stale));
            }
            Err(problem) => {
                drop(held);
                return Err(self.failed(CommitError::Io(format!(
                    "sync.json couldn't be checked: {problem}"
                ))));
            }
        }
        let outcome = super::store::migrate::patch_legacy_doc(
            deferred.fs.as_ref(),
            &deferred.data_dir,
            &deferred.live_baseline,
            &meta,
        )
        .map(|()| {
            deferred.live_baseline = meta;
            self.at
        })
        .map_err(CommitError::Io);
        drop(held);
        outcome.map_err(|problem| self.failed(problem))
    }

    pub fn based_on(&self) -> &Based {
        &self.based_on
    }

    pub fn handle(&self) -> Option<&StoreHandle> {
        self.store.as_ref()
    }

    pub fn outside(&self) -> &Arc<EngineOutside> {
        &self.outside
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.as_ref().map(ToString::to_string)
    }

    pub fn at(&self) -> HeadId {
        self.at
    }

    pub fn initialized(&self) -> bool {
        self.store.as_ref().is_some_and(|s| s.lock().initialized())
    }

    pub fn head(&self) -> Option<Head> {
        self.store.as_ref().map(|s| s.lock().head().clone())
    }

    pub fn adopt_head(&mut self) -> Option<Head> {
        let head = self.head()?;
        self.at = head.id;
        self.based_on = Based::of(&head);
        self.doc_saved_at = now_ms();
        Some(head)
    }

    pub fn owe_mark(&mut self, mark: String) {
        self.mark_due = Some(mark);
    }

    pub fn mark_due(&self) -> Option<&str> {
        self.mark_due.as_deref()
    }

    pub fn owe_acks(&mut self, profiles: Vec<String>) {
        for profile in profiles {
            if !self.acks_due.contains(&profile) {
                self.acks_due.push(profile);
            }
        }
    }

    pub fn acks_due(&self) -> &[String] {
        &self.acks_due
    }

    pub fn take_broken(&mut self) -> Option<CommitError> {
        self.broken.take()
    }

    pub fn consent_from(&self, consent: Option<Consent>) {
        *self.consent.lock() = consent;
    }

    pub fn count(&self, name: &'static str) {
        ardia_telemetry::counts::add_for(self.consent.lock().as_ref(), name, 1);
    }

    pub fn refused(&mut self, problem: CommitError) -> CommitError {
        self.failed(problem)
    }

    fn failed(&mut self, problem: CommitError) -> CommitError {
        if problem == CommitError::Stale {
            ardia_telemetry::counts::add_for(self.consent.lock().as_ref(), STALE_COMMITS, 1);
        }
        if self.broken.is_none() || problem == CommitError::Stale {
            self.broken = Some(problem.clone());
        }
        problem
    }

    pub fn needs_reset(&self, scope: &str, state: &ScopeState) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let store = store.lock();
        sgen_of(state)
            .is_none_or(|sgen| store.head().sgens.get(scope).map(String::as_str) != Some(sgen))
    }

    pub fn commit(
        &mut self,
        doc: &Mutex<SyncDoc>,
        scopes: &mut Scopes,
        live: Live<'_>,
        step: Step,
    ) -> Result<HeadId, CommitError> {
        let Some(handle) = self.store.clone() else {
            let problem = self
                .problem()
                .unwrap_or_else(|| "sync's state isn't open".into());
            return Err(self.failed(CommitError::Io(problem)));
        };
        let doc_edit = step.doc_edit;
        if self.deferred.is_some() {
            let entries = step.outgoing.is_some()
                || !step.applying.is_empty()
                || (!step.deltas.is_empty() && !scopes.is_empty());
            if entries {
                return Err(self.failed(CommitError::Locked));
            }
            return self.save_deferred(doc, doc_edit.as_ref());
        }
        let mut store = handle.lock();
        if let Some(live_name) = live.name()
            && let Some((records, base)) = &step.touched
        {
            store.owe(live_name, records.iter().cloned(), base.iter().cloned());
        }
        if store.head().id != self.at {
            drop(store);
            return Err(self.failed(CommitError::Stale));
        }
        let doc_only = doc_edit.is_some();
        let meta = match &doc_edit {
            Some(edit) => match edit.onto(&store.head().doc) {
                Some(meta) => meta,
                None => {
                    drop(store);
                    return Err(no_longer_applies());
                }
            },
            None => doc.lock().clone(),
        };
        #[cfg(test)]
        let ahead = !step.applying.is_empty();
        let live_name = live.name().map(str::to_owned);
        let mut live = live;
        let (txn, mark_sent, acked, doc_in) = {
            let head = store.head();
            let mut entries = Vec::new();
            let mut reset: BTreeSet<String> = BTreeSet::new();
            let mut each_state = |visit: &mut dyn FnMut(&str, &mut ScopeState)| {
                for (name, state) in scopes.iter_mut() {
                    visit(name, state);
                }
                if let Live::State(name, state) = &mut live {
                    visit(name, state);
                }
            };
            each_state(&mut |name, state| {
                if doc_only {
                    return;
                }
                let sgen = ensure_sgen(state);
                if head.sgens.get(name) != Some(&sgen) {
                    entries.push(Entry::reset(name, &sgen, state));
                    reset.insert(name.to_owned());
                }
            });
            for name in head.sgens.keys() {
                if doc_only {
                    break;
                }
                if !scopes.contains_key(name) && live_name.as_deref() != Some(name.as_str()) {
                    entries.push(Entry::Drop {
                        scope: name.clone(),
                    });
                }
            }
            let mut owed: Vec<Owed> = Vec::new();
            let mut sgen_now: HashMap<String, String> = HashMap::new();
            let mut deltas: Vec<Entry> = Vec::new();
            {
                let wanted: HashSet<&str> = step.deltas.iter().map(String::as_str).collect();
                let mut visit = |name: &str, state: &mut ScopeState| {
                    if doc_only {
                        return;
                    }
                    let sgen = ensure_sgen(state);
                    sgen_now.insert(name.to_owned(), sgen.clone());
                    if !wanted.contains(name) {
                        return;
                    }
                    let token = store.owed(name);
                    if reset.contains(name) {
                        owed.push(token);
                        return;
                    }
                    let unchanged = token.records.is_empty()
                        && token.base.is_empty()
                        && head
                            .scopes
                            .get(name)
                            .is_some_and(|known| known.same_rest(state));
                    if unchanged {
                        return;
                    }
                    deltas.push(Entry::delta(name, &sgen, state, &token));
                    owed.push(token);
                };
                for (name, state) in scopes.iter_mut() {
                    visit(name, state);
                }
                if let Live::State(name, state) = &mut live {
                    visit(name, state);
                }
            }
            entries.extend(deltas);
            if let Some(name) = live_name.as_deref().filter(|_| !doc_only) {
                let sgen = sgen_now
                    .get(name)
                    .cloned()
                    .or_else(|| head.sgens.get(name).cloned());
                if let Some(sgen) = sgen {
                    if let Some(files) = step.outgoing {
                        let already_saved = head.scopes.get(name).is_some_and(|known| {
                            known.journal.as_deref() == Some(files.as_slice())
                                && files.iter().all(|file| file.seq <= known.seq)
                        });
                        if !already_saved {
                            entries.push(Entry::Outgoing {
                                scope: name.to_owned(),
                                sgen: sgen.clone(),
                                files,
                            });
                        }
                    }
                    for chunk in step.applying {
                        entries.push(Entry::Applying {
                            scope: name.to_owned(),
                            sgen: sgen.clone(),
                            chunk,
                        });
                    }
                }
            }
            let lasting_changed = doc_changed_lastingly(&meta, head);
            let any_change = meta != *head.doc;
            let idle_over = now_ms() - self.doc_saved_at >= DOC_IDLE_MS;
            let doc_in = !step.keep_doc_out
                && (lasting_changed
                    || (any_change && (doc_only || !entries.is_empty() || idle_over)));
            let committed = if doc_in { &meta } else { &*head.doc };
            let mut effects = Vec::new();
            let mark_sent = self.mark_due.clone().filter(|mark| {
                super::session_marks::session_mark(committed) == Some(mark.as_str())
            });
            if let Some(mark) = &mark_sent {
                effects.push(Effect::StoreMark { mark: mark.clone() });
            }
            let acked: Vec<String> = self
                .acks_due
                .iter()
                .filter(|id| !committed.profiles.contains_key(*id))
                .cloned()
                .collect();
            if !acked.is_empty() {
                effects.push(Effect::ForgetRetired {
                    profiles: acked.clone(),
                });
            }
            effects.extend(step.effects);
            let clock = step.clock.filter(|clock| {
                !entries.is_empty() && head.clock.as_deref() != Some(clock.as_str())
            });
            let txn = Txn {
                setup: head.setup.clone(),
                doc: doc_in.then(|| meta.clone()),
                entries,
                effects,
                owed,
                clock,
            };
            (txn, mark_sent, acked, doc_in)
        };
        let landed = match store.commit(self.at, txn) {
            Err(CommitError::Unsynced(problem)) => {
                let moved = store.head().id;
                Err((moved, CommitError::Unsynced(problem)))
            }
            Err(problem) if store.head().id != self.at => {
                self.at = store.head().id;
                self.based_on = Based::of(store.head());
                Err((self.at, problem))
            }
            other => other.map_err(|problem| (self.at, problem)),
        };
        let unsynced = match &landed {
            Err((moved, CommitError::Unsynced(_))) => Some(*moved),
            _ => None,
        };
        match landed.or_else(|failure| unsynced.ok_or(failure)) {
            Ok(id) => {
                self.at = id;
                if doc_in {
                    self.doc_saved_at = now_ms();
                }
                if mark_sent.is_some() {
                    self.mark_due = None;
                }
                self.acks_due.retain(|id| !acked.contains(id));
                store.run_effects(self.outside.as_ref(), false);
                let head = store.head();
                self.based_on = Based::of(head);
                let mut working = doc.lock();
                if let Some(edit) = &doc_edit {
                    edit.apply_live(&mut working);
                }
                super::session_marks::rebase_recorded(&mut working, |name| {
                    let in_working =
                        scopes.contains_key(name) || live_name.as_deref() == Some(name);
                    (in_working || head.scopes.contains_key(name))
                        .then(|| head.scopes.get(name).and_then(|s| s.rebase_id.clone()))
                });
                drop(working);
                drop(store);
                #[cfg(test)]
                if ahead && let Some(hook) = self.wrote_ahead.as_mut() {
                    hook();
                }
                match unsynced {
                    Some(_) => Err(self.failed(CommitError::Unsynced(
                        "the step was written but the disk didn't confirm it yet".into(),
                    ))),
                    None => Ok(id),
                }
            }
            Err((_, problem)) => {
                drop(store);
                Err(self.failed(problem))
            }
        }
    }

    pub fn regenerated(
        &mut self,
        made: Result<HeadId, CommitError>,
    ) -> Result<HeadId, CommitError> {
        let moved = match &made {
            Ok(id) => Some(*id),
            Err(CommitError::Unsynced(_)) => self.head().map(|head| head.id),
            Err(_) => None,
        };
        if let Some(id) = moved {
            self.at = id;
            self.doc_saved_at = now_ms();
            if let Some(store) = &self.store {
                let mut store = store.lock();
                store.run_effects(self.outside.as_ref(), false);
                self.based_on = Based::of(store.head());
            }
        }
        made.map_err(|problem| self.failed(problem))
    }

    pub fn with_store<R>(
        &mut self,
        work: impl FnOnce(&mut super::store::SyncStore, HeadId) -> Result<R, CommitError>,
    ) -> Result<R, CommitError> {
        let Some(handle) = self.store.clone() else {
            let problem = self
                .problem()
                .unwrap_or_else(|| "sync's state isn't open".into());
            return Err(self.failed(CommitError::Io(problem)));
        };
        let out = work(&mut handle.lock(), self.at);
        out.map_err(|problem| self.failed(problem))
    }

    pub fn compact_if_due(&mut self) {
        let Some(handle) = self.store.clone() else {
            return;
        };
        let mut store = handle.lock();
        if store.head().locked || !store.compaction_due(now_ms()) || store.head().id != self.at {
            return;
        }
        match store.compact(self.at) {
            Ok(id) => self.at = id,
            Err(CommitError::Unsynced(problem)) => {
                self.at = store.head().id;
                self.based_on = Based::of(store.head());
                log::warn!("[sync] sync's compacted state isn't confirmed on disk yet: {problem}");
            }
            Err(problem) => log::warn!("[sync] couldn't compact sync's state: {problem}"),
        }
    }

    pub fn run_launch_effects(&mut self) {
        if let Some(store) = &self.store {
            store.lock().run_effects(self.outside.as_ref(), true);
        }
    }

    pub fn owe(&self, scope: &str, touched: (HashSet<String>, HashSet<String>)) {
        if let Some(store) = &self.store {
            let (records, base) = touched;
            store.lock().owe(scope, records, base);
        }
    }

    pub fn close(&mut self) {
        if let Some(store) = &self.store {
            store.lock().close();
        }
    }
}

pub const LEGACY_MARKERS: [&str; 2] = ["legacyInput", "legacyStopped"];

pub fn carry_legacy_markers(from: &SyncDoc, into: &mut SyncDoc) {
    for key in LEGACY_MARKERS {
        if let Some(value) = from.extra.get(key) {
            into.extra.insert(key.to_owned(), value.clone());
        }
    }
}

fn merge_map<V: Clone + PartialEq>(
    base: &ardia_state::sync_engine::IndexMap<String, V>,
    mine: &ardia_state::sync_engine::IndexMap<String, V>,
    theirs: &mut ardia_state::sync_engine::IndexMap<String, V>,
) {
    for (key, value) in mine {
        if base.get(key) != Some(value) {
            theirs.insert(key.clone(), value.clone());
        }
    }
    for key in base.keys() {
        if !mine.contains_key(key) {
            theirs.shift_remove(key);
        }
    }
}

fn merge_fields(
    base: &serde_json::Map<String, Value>,
    mine: &serde_json::Map<String, Value>,
    theirs: &mut serde_json::Map<String, Value>,
) {
    for (key, value) in mine {
        if base.get(key) != Some(value) {
            theirs.insert(key.clone(), value.clone());
        }
    }
    for key in base.keys() {
        if !mine.contains_key(key) {
            theirs.shift_remove(key);
        }
    }
}

fn merge_links(base: &SyncDoc, mine: &SyncDoc, out: &mut SyncDoc) {
    for (id, link) in &mine.profiles {
        match (base.profiles.get(id), out.profiles.get_mut(id)) {
            (None, None) => {
                out.profiles.insert(id.clone(), link.clone());
            }
            (Some(was), Some(now)) if now.sync_id == was.sync_id && link.sync_id == was.sync_id => {
                if link.enabled != was.enabled {
                    now.enabled = link.enabled;
                }
                merge_fields(&was.extra, &link.extra, &mut now.extra);
            }
            _ => {}
        }
    }
    for (id, was) in &base.profiles {
        if !mine.profiles.contains_key(id)
            && out
                .profiles
                .get(id)
                .is_some_and(|now| now.sync_id == was.sync_id)
        {
            out.profiles.shift_remove(id);
        }
    }
}

pub fn replay_edits(base: &SyncDoc, mine: &SyncDoc, theirs: &SyncDoc) -> SyncDoc {
    let mut out = theirs.clone();
    merge_map(&base.types, &mine.types, &mut out.types);
    merge_links(base, mine, &mut out);
    merge_fields(&base.extra, &mine.extra, &mut out.extra);
    if mine.folder != base.folder {
        out.folder = mine.folder.clone();
    }
    out
}

pub fn head_or_legacy_doc(data_dir: &std::path::Path) -> (SyncDoc, Option<String>) {
    match super::store::migrate::current_doc(&super::store::RealFs, data_dir) {
        Ok(doc) => (doc.unwrap_or_default(), None),
        Err(problem) => {
            log::warn!("[sync] {problem}");
            (SyncDoc::default(), Some(problem.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head_with_clocks(doc_clock: Option<&str>, head_clock: Option<&str>) -> Head {
        let doc = SyncDoc {
            enabled: true,
            clock: doc_clock.map(str::to_owned),
            ..SyncDoc::default()
        };
        Head {
            doc: Arc::new(doc),
            clock: head_clock.map(str::to_owned),
            ..Head::default()
        }
    }

    #[test]
    fn clock_already_saved_in_head_does_not_trigger_lasting_doc_frame() {
        let head = head_with_clocks(Some("t1-DEV1"), Some("t2-DEV1"));
        let mut meta = (*head.doc).clone();
        meta.clock = Some("t2-DEV1".into());
        meta.last_synced_at = Some(12345);
        assert!(!doc_changed_lastingly(&meta, &head));
    }

    #[test]
    fn unsaved_clock_ahead_of_head_still_triggers_lasting_doc_frame() {
        let head = head_with_clocks(Some("t1-DEV1"), Some("t2-DEV1"));
        let mut meta = (*head.doc).clone();
        meta.clock = Some("t3-DEV1".into());
        assert!(doc_changed_lastingly(&meta, &head));
    }

    #[test]
    fn non_clock_doc_change_still_triggers_lasting_doc_frame() {
        let head = head_with_clocks(Some("t1-DEV1"), Some("t2-DEV1"));
        let mut meta = (*head.doc).clone();
        meta.clock = Some("t2-DEV1".into());
        meta.folder = Some("/sync/folder".into());
        assert!(doc_changed_lastingly(&meta, &head));
    }

    #[test]
    fn concurrent_profile_removal_and_retirement_respect_replacement_links() {
        use crate::session_marks::retire_deleted_profile;
        use ardia_state::sync::ProfileLink;
        let mut base = SyncDoc::default();
        base.profiles.insert(
            "p".into(),
            ProfileLink {
                sync_id: "first".into(),
                enabled: true,
                extra: Default::default(),
            },
        );
        for mine in 0..3 {
            for theirs in 0..3 {
                let mut local = base.clone();
                let mut remote = base.clone();
                if mine == 1 {
                    assert!(retire_deleted_profile(&mut local, "p"));
                    assert!(!retire_deleted_profile(&mut local, "p"));
                } else if mine == 2 {
                    local.profiles.clear();
                }
                if theirs == 1 {
                    remote.profiles.clear();
                } else if theirs == 2 {
                    remote.profiles["p"].sync_id = "new".into();
                }
                let result = replay_edits(&base, &local, &remote);
                let expected = if theirs == 0 { &local } else { &remote };
                assert_eq!(&result, expected);
                assert_eq!(replay_edits(&base, &local, &result), result);
            }
        }
    }
}
