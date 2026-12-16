use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, CycleResult, Durable, ExtractContext, Extraction, Listing, ScopeOptions,
    ScopeState, SyncScopeArgs, Transport, TransportError, start_rebase, sync_scope,
};
use ardia_state::sync_engine::{Clock, IndexMap, IndexSet};
use serde_json::{Value, json};

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(1_000) };
}

fn now() -> i64 {
    NOW.with(Cell::get)
}

struct Entry {
    payload: String,
    hidden_from: HashSet<String>,
}

#[derive(Default)]
struct Folder {
    files: RefCell<IndexMap<String, Entry>>,
    next: Cell<u32>,
}

impl Folder {
    fn last_file(&self) -> String {
        self.files.borrow().keys().last().cloned().unwrap()
    }

    fn hide(&self, id: &str, from: &str, hidden: bool) {
        let mut files = self.files.borrow_mut();
        let entry = files.get_mut(id).unwrap();
        if hidden {
            entry.hidden_from.insert(from.to_owned());
        } else {
            entry.hidden_from.remove(from);
        }
    }
}

struct View<'a> {
    folder: &'a Folder,
    device: &'a str,
}

impl Transport for View<'_> {
    fn write(&self, _scope: &str, payload: &str) -> Result<String, TransportError> {
        self.folder.next.set(self.folder.next.get() + 1);
        let id = format!("f{:04}", self.folder.next.get());
        self.folder.files.borrow_mut().insert(
            id.clone(),
            Entry {
                payload: payload.to_owned(),
                hidden_from: HashSet::new(),
            },
        );
        Ok(id)
    }

    fn read(&self, _scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let mut listing = Listing {
            files: Vec::new(),
            pending: Vec::new(),
            damaged: Vec::new(),
            present: Vec::new(),
        };
        for (id, entry) in self.folder.files.borrow().iter() {
            listing.present.push(id.clone());
            if known.contains(id) {
                continue;
            }
            if entry.hidden_from.contains(self.device) {
                listing.pending.push(id.clone());
            } else {
                listing.files.push((id.clone(), entry.payload.clone()));
            }
        }
        Ok(listing)
    }

    fn remove(&self, _scope: &str, ids: &[String]) -> Result<(), TransportError> {
        let mut files = self.folder.files.borrow_mut();
        for id in ids {
            files.shift_remove(id);
        }
        Ok(())
    }
}

type Data = Rc<RefCell<IndexMap<String, Value>>>;

struct Kv {
    prefix: &'static str,
    data: Data,
    deletes: bool,
    session_backed: bool,
    adopts_on_join: bool,
    ready: Rc<Cell<bool>>,
    keep: Option<fn(&str) -> bool>,
    saw_rebasing: Rc<Cell<bool>>,
}

impl Adapter for Kv {
    fn prefix(&self) -> &str {
        self.prefix
    }

    fn extract(&mut self, _cx: &ExtractContext) -> Option<Extraction> {
        let extraction = Extraction::of(self.data.borrow().clone());
        Some(match self.keep {
            Some(keep) => extraction.keeping_local(keep),
            None => extraction,
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        if !self.ready.get() {
            return false;
        }
        self.saw_rebasing
            .set(self.saw_rebasing.get() || records.rebasing);
        let mut data = self.data.borrow_mut();
        for key in changed {
            match visible.get(key) {
                Some(value) => {
                    data.insert(key.clone(), value.clone());
                }
                None if self.deletes => {
                    data.shift_remove(key);
                }
                None => {}
            }
        }
        true
    }

    fn session_backed(&self) -> bool {
        self.session_backed
    }

    fn adopt_remote_on_join(&self) -> bool {
        self.adopts_on_join
    }
}

struct Device {
    id: &'static str,
    store: Data,
    settings: Data,
    state: ScopeState,
    clock: Clock,
    store_from_session: bool,
    settings_from_session: bool,
    with_settings: bool,
    store_ready: Rc<Cell<bool>>,
    keep: Option<fn(&str) -> bool>,
    saw_rebasing: Rc<Cell<bool>>,
    durable: Rc<RefCell<Vec<Durable>>>,
    writes: Rc<RefCell<Vec<&'static str>>>,
    mark_fails: Rc<Cell<bool>>,
}

impl Device {
    fn new(id: &'static str) -> Device {
        Device {
            id,
            store: Data::default(),
            settings: Data::default(),
            state: ScopeState::default(),
            clock: Clock::with_now(id, None, now),
            store_from_session: false,
            settings_from_session: false,
            with_settings: true,
            store_ready: Rc::new(Cell::new(true)),
            keep: None,
            saw_rebasing: Rc::new(Cell::new(false)),
            durable: Rc::default(),
            writes: Rc::default(),
            mark_fails: Rc::new(Cell::new(false)),
        }
    }

    fn session(id: &'static str) -> Device {
        Device {
            store_from_session: true,
            ..Device::new(id)
        }
    }

    fn set(&self, key: &str, value: &str) {
        self.store.borrow_mut().insert(key.to_owned(), json!(value));
    }

    fn get(&self, key: &str) -> Option<String> {
        self.store
            .borrow()
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    fn setting(&self, key: &str) -> Option<String> {
        self.settings
            .borrow()
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    fn put_setting(&self, key: &str, value: &str) {
        self.settings
            .borrow_mut()
            .insert(key.to_owned(), json!(value));
    }

    fn replace_store(&self, pairs: &[(&str, &str)]) {
        *self.store.borrow_mut() = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), json!(v)))
            .collect();
    }

    fn sorted(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .store
            .borrow()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
            .collect();
        out.sort();
        out
    }

    fn sync(&mut self, folder: &Folder) -> CycleResult {
        self.try_sync(folder).expect("the cycle runs")
    }

    fn options(&self) -> ScopeOptions<'static> {
        let durable = self.durable.clone();
        let marks = self.writes.clone();
        let applying = self.writes.clone();
        let fails = self.mark_fails.clone();
        let mut options = ScopeOptions {
            prune_grace: 0,
            persist: Some(Box::new(|_| Ok(()))),
            before_durable: Some(Box::new(move |d| {
                if fails.get() {
                    return Err(TransportError::Failed("sync.json can't be saved".into()));
                }
                durable.borrow_mut().push(d);
                marks.borrow_mut().push("mark");
                Ok(())
            })),
            persist_applying: Some(Box::new(move |_| {
                applying.borrow_mut().push("applying");
                Ok(())
            })),
            ..ScopeOptions::default()
        };
        options.launch = "test".into();
        options
    }

    fn try_sync(&mut self, folder: &Folder) -> Result<CycleResult, TransportError> {
        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(Kv {
            prefix: "x:",
            data: self.store.clone(),
            deletes: true,
            session_backed: self.store_from_session,
            adopts_on_join: false,
            ready: self.store_ready.clone(),
            keep: self.keep,
            saw_rebasing: self.saw_rebasing.clone(),
        })];
        if self.with_settings {
            adapters.push(Box::new(Kv {
                prefix: "set:",
                data: self.settings.clone(),
                deletes: false,
                session_backed: self.settings_from_session,
                adopts_on_join: !self.settings_from_session,
                ready: Rc::new(Cell::new(true)),
                keep: None,
                saw_rebasing: Rc::new(Cell::new(false)),
            }));
        }
        let view = View {
            folder,
            device: self.id,
        };
        let options = self.options();
        sync_scope(SyncScopeArgs {
            scope: "s",
            state: &mut self.state,
            transport: &view,
            adapters: &mut adapters,
            clock: &mut self.clock,
            device: self.id,
            now: &now,
            options,
        })
    }
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn a_rebase_after_the_local_data_went_back_in_time_publishes_no_deletions_takes_whats_synced_and_still_sends_whats_only_here()
 {
    let folder = Folder::default();
    let mut a = Device::new("a");
    for (k, v) in [
        ("x:1", "one"),
        ("x:2", "two"),
        ("x:3", "three"),
        ("x:5", "five"),
    ] {
        a.set(k, v);
    }
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    assert_eq!(b.sorted().len(), 4);
    a.store.borrow_mut().shift_remove("x:5");
    a.set("x:1", "one, renamed");
    a.sync(&folder);

    b.replace_store(&[("x:1", "one"), ("x:5", "five"), ("x:4", "four")]);
    start_rebase(&mut b.state, None);
    b.sync(&folder);
    assert_eq!(
        b.state.rebase,
        Some(vec!["x:".to_owned()]),
        "the rebase ends for the adapter once it applied"
    );
    assert!(b.saw_rebasing.get(), "the adapter is told it's rebasing");
    let want = pairs(&[
        ("x:1", "one, renamed"),
        ("x:2", "two"),
        ("x:3", "three"),
        ("x:4", "four"),
    ]);
    assert_eq!(
        b.sorted(),
        want,
        "the synced data comes back, a deletion made elsewhere still applies, and what's only here stays"
    );
    a.sync(&folder);
    assert_eq!(
        a.sorted(),
        want,
        "the other device loses nothing and gets the new item"
    );

    b.store.borrow_mut().shift_remove("x:2");
    b.sync(&folder);
    a.sync(&folder);
    assert_eq!(
        a.get("x:2"),
        None,
        "after the rebase a deletion made here goes out as before"
    );
}

#[test]
fn without_a_rebase_the_same_stale_local_data_would_publish_deletions() {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.set("x:2", "two");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    b.replace_store(&[]);
    b.sync(&folder);
    a.sync(&folder);
    assert!(
        a.sorted().is_empty(),
        "a three-way sync reads the missing items as deleted here"
    );
}

#[test]
fn a_rebase_leaves_adapters_that_dont_read_the_session_alone_and_stays_on_for_one_that_couldnt_apply_yet()
 {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.put_setting("set:theme", "dark");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.store_ready.set(false);
    b.sync(&folder);
    b.set("x:9", "nine");
    start_rebase(&mut b.state, None);
    b.sync(&folder);
    assert_eq!(
        b.state.rebase,
        Some(vec![]),
        "the session-backed adapter couldn't apply, so the rebase waits for it"
    );
    b.store_ready.set(true);
    b.sync(&folder);
    assert_eq!(b.state.rebase, Some(vec!["x:".to_owned()]));
    a.sync(&folder);
    assert_eq!(a.get("x:9").as_deref(), Some("nine"));
}

#[test]
fn a_cycle_reports_how_many_session_backed_base_writes_it_made_and_only_those() {
    let folder = Folder::default();
    let mut a = Device::session("a");
    a.set("x:1", "one");
    a.put_setting("set:theme", "dark");
    let first = a.sync(&folder);
    let reported: u64 = a.durable.borrow().iter().map(|d| d.session_writes).sum();
    assert_eq!(
        first.session_base_writes + reported,
        1,
        "x: is session-backed here, set: isn't"
    );
    a.durable.borrow_mut().clear();
    let idle = a.sync(&folder);
    assert_eq!(
        idle.session_base_writes, 0,
        "a cycle that changes nothing reports none"
    );
    let mut b = Device::new("b");
    b.set("x:2", "two");
    b.sync(&folder);
    let pulled = a.sync(&folder);
    let reported: u64 = a.durable.borrow().iter().map(|d| d.session_writes).sum();
    assert_eq!(
        pulled.session_base_writes + reported,
        1,
        "applying a record from another device counts too"
    );
}

#[test]
fn the_session_backed_base_writes_reach_the_hook_before_the_outgoing_batch_is_persisted() {
    let folder = Folder::default();
    let mut a = Device::session("a");
    a.set("x:1", "one");
    let result = a.sync(&folder);
    let durable = a.durable.borrow().clone();
    assert_eq!(
        durable.first().map(|d| d.session_writes),
        Some(1),
        "the publish's base write is reported before its batch is journalled"
    );
    assert_eq!(
        result.session_base_writes, 0,
        "and taken, so it isn't reported twice"
    );
}

#[test]
fn a_rebase_keeps_a_local_value_its_adapter_says_is_newer_than_the_synced_record() {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.set("x:2", "two");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    b.replace_store(&[("x:1", "one, edited here and not sent yet")]);
    b.keep = Some(|key| key == "x:1");
    start_rebase(&mut b.state, None);
    b.sync(&folder);
    a.sync(&folder);
    assert_eq!(
        a.get("x:1").as_deref(),
        Some("one, edited here and not sent yet"),
        "the edit the adapter vouches for goes out"
    );
    assert_eq!(
        a.get("x:2").as_deref(),
        Some("two"),
        "and nothing is deleted"
    );
}

#[test]
fn a_rebase_stays_open_for_a_session_backed_adapter_that_isnt_running_yet() {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.put_setting("set:theme", "light");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.settings_from_session = true;
    b.sync(&folder);
    a.put_setting("set:theme", "dark");
    a.sync(&folder);
    b.sync(&folder);
    assert_eq!(b.setting("set:theme").as_deref(), Some("dark"));
    b.put_setting("set:theme", "light");
    b.with_settings = false;
    start_rebase(&mut b.state, None);
    b.sync(&folder);
    assert_eq!(
        b.state.rebase,
        Some(vec!["x:".to_owned()]),
        "the adapter that ran finished its rebase; settings still has to"
    );
    b.with_settings = true;
    b.sync(&folder);
    a.sync(&folder);
    assert_eq!(
        a.setting("set:theme").as_deref(),
        Some("dark"),
        "the stale setting from the older session isn't published over the newer one"
    );
    assert_eq!(
        b.setting("set:theme").as_deref(),
        Some("dark"),
        "and the device takes the synced value"
    );
}

#[test]
fn a_rebase_publishes_nothing_and_doesnt_finish_while_a_file_from_another_device_is_still_downloading()
 {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    a.set("x:2", "two, newer");
    a.sync(&folder);
    let later = folder.last_file();
    folder.hide(&later, "b", true);
    b.replace_store(&[("x:1", "one"), ("x:2", "two, from an older session")]);
    start_rebase(&mut b.state, None);
    b.sync(&folder);
    b.sync(&folder);
    assert_eq!(
        b.state.rebase,
        Some(vec![]),
        "the rebase waits for the file still downloading"
    );
    a.sync(&folder);
    assert_eq!(
        a.get("x:2").as_deref(),
        Some("two, newer"),
        "the older session's value isn't published while the newer record is on its way"
    );
    folder.hide(&later, "b", false);
    b.sync(&folder);
    assert_eq!(b.state.rebase, Some(vec!["x:".to_owned()]));
    assert_eq!(b.get("x:2").as_deref(), Some("two, newer"));
    a.sync(&folder);
    assert_eq!(a.get("x:2").as_deref(), Some("two, newer"));
}

#[test]
fn while_a_download_holds_a_rebase_back_a_pulled_change_doesnt_overwrite_a_kept_local_value() {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    b.set("x:1", "mine, newer");
    b.keep = Some(|key| key == "x:1");
    start_rebase(&mut b.state, None);
    a.set("x:1", "one, edited on a");
    a.sync(&folder);
    a.set("x:2", "two");
    a.sync(&folder);
    let later = folder.last_file();
    folder.hide(&later, "b", true);
    b.sync(&folder);
    assert_eq!(
        b.get("x:1").as_deref(),
        Some("mine, newer"),
        "the pulled change waits with the rebase"
    );
    folder.hide(&later, "b", false);
    b.sync(&folder);
    a.sync(&folder);
    assert_eq!(
        a.get("x:1").as_deref(),
        Some("mine, newer"),
        "once nothing is held, the kept value goes out"
    );
    assert_eq!(b.get("x:2").as_deref(), Some("two"));
}

#[test]
fn a_rebase_publishes_a_kept_value_even_when_it_equals_the_base_instead_of_applying_the_older_record()
 {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    a.set("x:1", "two");
    a.sync(&folder);
    b.keep = Some(|key| key == "x:1");
    start_rebase(&mut b.state, None);
    b.sync(&folder);
    assert_eq!(
        b.get("x:1").as_deref(),
        Some("one"),
        "the value chosen here, the same as the base, stays"
    );
    a.sync(&folder);
    assert_eq!(
        a.get("x:1").as_deref(),
        Some("one"),
        "and goes out over the older record"
    );
}

#[test]
fn outside_a_rebase_a_value_the_adapter_would_keep_isnt_republished_for_matching_the_base() {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    a.set("x:1", "two");
    a.sync(&folder);
    b.keep = Some(|key| key == "x:1");
    b.sync(&folder);
    assert_eq!(
        b.get("x:1").as_deref(),
        Some("two"),
        "the newer record applies as usual"
    );
    a.sync(&folder);
    assert_eq!(a.get("x:1").as_deref(), Some("two"));
}

#[test]
fn the_rebase_flags_round_trip_with_the_scope() {
    let mut state = ScopeState::default();
    start_rebase(&mut state, Some("rb-1".into()));
    state.rebase.as_mut().unwrap().push("x:".into());
    let back = ScopeState::from_value(&state.to_value()).unwrap();
    assert_eq!(back.rebase, Some(vec!["x:".to_owned()]));
    assert_eq!(back.rebase_id.as_deref(), Some("rb-1"));
    assert_eq!(state.to_value()["rebaseId"], "rb-1");
    let plain = ScopeState::default().to_value();
    assert!(plain.get("rebase").is_none() && plain.get("rebaseId").is_none());
}

fn guarded(writes: &[&str]) -> bool {
    writes
        .iter()
        .enumerate()
        .all(|(i, w)| *w != "applying" || (i > 0 && writes[..i].contains(&"mark")))
}

#[test]
fn every_applying_write_comes_after_the_mark_is_saved() {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    b.writes.borrow_mut().clear();
    a.set("x:2", "two");
    a.sync(&folder);
    b.sync(&folder);
    let writes = b.writes.borrow().clone();
    assert!(
        writes.contains(&"applying"),
        "the pulled change is journalled first"
    );
    assert!(guarded(&writes), "{writes:?}");
}

#[test]
fn a_rebase_with_nothing_to_journal_finishes_while_the_mark_cant_be_saved() {
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    start_rebase(&mut b.state, None);
    b.mark_fails.set(true);
    let result = b.try_sync(&folder);
    assert!(
        result.is_ok(),
        "nothing needs a durable write, so the cycle doesn't fail: {result:?}"
    );
    assert_eq!(
        b.state.rebase,
        Some(vec!["x:".to_owned()]),
        "the adapter's apply wasn't failed for keys that need no batch"
    );
}

#[test]
fn a_raced_batchs_retirement_and_an_owed_one_are_written_after_the_mark() {
    use ardia_state::sync_engine::apply_batches::{
        cancel_if_raced, settle_owed_retirements, write_ahead,
    };
    let folder = Folder::default();
    let mut a = Device::new("a");
    a.set("x:1", "one");
    a.sync(&folder);
    let mut b = Device::session("b");
    b.sync(&folder);
    a.set("x:1", "two");
    a.sync(&folder);
    let view = View {
        folder: &folder,
        device: "b",
    };
    let mut clock = Clock::with_now("b", None, now);
    let mut options = b.options();
    ardia_state::sync_engine::scope::pull(&mut b.state, &view, "s", &mut clock, now(), &options)
        .unwrap();
    let ahead = write_ahead(
        &mut b.state,
        "x:",
        &["x:1".to_owned()],
        now(),
        "test",
        &mut options,
    );
    assert!(ahead.batch.is_some());
    b.writes.borrow_mut().clear();
    let raced: HashSet<String> = std::iter::once("x:1".to_owned()).collect();
    assert!(cancel_if_raced(
        &mut b.state,
        ahead.batch,
        &raced,
        &mut options
    ));
    settle_owed_retirements(&mut b.state, &mut options);
    let writes = b.writes.borrow().clone();
    assert_eq!(writes.first(), Some(&"mark"), "{writes:?}");
    assert!(guarded(&writes), "{writes:?}");
}
