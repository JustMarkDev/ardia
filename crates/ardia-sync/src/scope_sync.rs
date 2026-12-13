use std::sync::Arc;
use std::sync::atomic::Ordering;

use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::Clock;
use ardia_state::sync_engine::scope::{
    ScopeOptions, SyncScopeArgs, TransportError, compact, sync_scope, take_session_base_writes,
};
use parking_lot::Mutex;
use serde_json::Value;

use super::adapters::{self, CycleContext, CycleView};
use super::commits::{Live, Step, Writer};
use super::vault::Vault;
use super::{APP_SCOPE, Inner, Scopes, SyncEngine, links, note_cycle_work, now_ms, session_marks};

impl SyncEngine {
    pub(super) fn context(
        &self,
        inner: &Inner,
        device: &str,
        view: Option<&Arc<CycleView>>,
    ) -> CycleContext {
        let doc = inner.doc.lock().clone();
        let view = view
            .cloned()
            .unwrap_or_else(|| CycleView::new(&self.host, self.host.state()));
        let state = view.state();
        CycleContext {
            removed_profile_keys: Arc::new(links::removed_record_keys(&doc, &inner.scopes, &state)),
            removed_device_keys: Arc::new(links::removed_device_keys(&doc, &inner.scopes)),
            keys: self.keys.keys(),
            host: self.host.clone(),
            view,
            doc: inner.doc.clone(),
            device_id: device.to_owned(),
            device_name: self.device_name.clone(),
            app_records: Arc::new(
                inner
                    .scopes
                    .get(APP_SCOPE)
                    .map(|s| s.records.clone())
                    .unwrap_or_default(),
            ),
            memory: self.memory.clone(),
            details: self.details.clone(),
        }
    }

    pub(super) fn sync_one(
        &self,
        inner: &mut Inner,
        scope: &str,
        vault: &Vault,
        device: &str,
        adapters: &mut [Box<dyn ardia_state::sync_engine::Adapter>],
        view: Option<&Arc<CycleView>>,
    ) -> Result<u64, TransportError> {
        self.sync_one_with(inner, scope, vault, device, adapters, view)
    }

    pub(super) fn sync_one_with(
        &self,
        inner: &mut Inner,
        scope: &str,
        vault: &dyn ardia_state::sync_engine::Transport,
        device: &str,
        adapters: &mut [Box<dyn ardia_state::sync_engine::Adapter>],
        view: Option<&Arc<CycleView>>,
    ) -> Result<u64, TransportError> {
        let history = scope != APP_SCOPE;
        let quitting = self.quitting.clone();
        let hold = move || quitting.load(Ordering::Acquire);
        let Inner {
            doc,
            scopes,
            writer,
            clock,
            ..
        } = inner;
        let doc: &Mutex<SyncDoc> = doc;
        let clock = clock.get_or_insert_with(|| Clock::new(device, doc.lock().clock.as_deref()));
        let mut state = scopes.shift_remove(scope).unwrap_or_default();
        if writer.needs_reset(scope, &state)
            && let Err(problem) =
                writer.commit(doc, scopes, Live::State(scope, &mut state), Step::default())
        {
            scopes.insert(scope.to_owned(), state);
            return Err(TransportError::Failed(problem.to_string()));
        }
        state.track_touched();
        let expired =
            |key: &str, value: &Value, now: i64| adapters::history::expired(key, value, now);
        let result = {
            let held = std::cell::RefCell::new((&mut *writer, &mut *scopes));
            let scope_name = scope.to_owned();
            let persist = |batches: &[ardia_state::sync_engine::LogFile]| {
                let mut held = held.borrow_mut();
                let (writer, others) = &mut *held;
                let step = Step {
                    outgoing: Some(batches.to_vec()),
                    ..Step::default()
                };
                writer
                    .commit(doc, others, Live::Named(&scope_name), step)
                    .map(|_| ())
                    .map_err(|problem| TransportError::Failed(problem.to_string()))
            };
            let persist_applying = |batch: &ardia_state::sync_engine::apply_batches::ApplyBatch| {
                let mut held = held.borrow_mut();
                let (writer, others) = &mut *held;
                let step = Step {
                    applying: ardia_state::sync_engine::apply_batches::chunks_of(batch),
                    ..Step::default()
                };
                let written = writer
                    .commit(doc, others, Live::Named(&scope_name), step)
                    .map(|_| ())
                    .map_err(|problem| TransportError::Failed(problem.to_string()));
                if let Some(view) = view {
                    view.refresh();
                }
                written
            };
            let before_apply = view.map(|view| {
                Box::new(move || {
                    view.refresh();
                }) as Box<dyn FnMut()>
            });
            let before_durable = |durable: ardia_state::sync_engine::scope::Durable| {
                let mut held = held.borrow_mut();
                session_marks::moved(&mut doc.lock(), held.0, durable.session_writes);
                Ok(())
            };
            let now = || now_ms();
            #[allow(unused_mut)]
            let mut options = ScopeOptions {
                expired: history.then_some(&expired as &dyn Fn(&str, &Value, i64) -> bool),
                persist: Some(Box::new(persist)),
                hold_apply: Some(&hold),
                persist_applying: Some(Box::new(persist_applying)),
                before_apply,
                before_durable: Some(Box::new(before_durable)),
                ..ScopeOptions::default()
            };
            #[cfg(test)]
            {
                let hooks = self.hooks.lock();
                if let Some(launch) = hooks.launch.clone() {
                    options.launch = launch;
                }
                if let Some(monotonic) = hooks.monotonic {
                    options.monotonic = monotonic;
                }
            }
            sync_scope(SyncScopeArgs {
                scope,
                state: &mut state,
                transport: vault,
                adapters,
                clock,
                device,
                now: &now,
                options,
            })
        };
        if let Ok(cycle) = &result {
            note_cycle_work(cycle.snapshot_bytes, cycle.reapplied);
        }
        let session_writes = take_session_base_writes(&mut state);
        session_marks::moved(&mut doc.lock(), writer, session_writes);
        let step = Step {
            touched: Some(state.take_touched()),
            deltas: vec![scope.to_owned()],
            clock: Some(clock.last()),
            ..Step::default()
        };
        if let Err(problem) = writer.commit(doc, scopes, Live::State(scope, &mut state), step) {
            log::warn!("[sync] couldn't save this cycle's changes: {problem}");
        }
        let pending = state.pending;
        scopes.insert(scope.to_owned(), state);
        result.map(|cycle| {
            ardia_telemetry::counts::add("sync_stamps_refused", cycle.stamps_refused);
            ardia_telemetry::counts::add("sync_apply_steps_dropped", cycle.steps_dropped);
            ardia_telemetry::counts::add("sync_applies_waited", cycle.applies_waited);
            pending
        })
    }
}

pub(super) fn reseed_one(
    inner: &mut Inner,
    scope: &str,
    vault: &Vault,
    device: &str,
) -> Result<(), TransportError> {
    let Inner {
        doc,
        scopes,
        writer,
        clock,
        ..
    } = inner;
    let doc: &Mutex<SyncDoc> = doc;
    let clock = clock.get_or_insert_with(|| Clock::new(device, doc.lock().clock.as_deref()));
    let mut state = scopes.shift_remove(scope).unwrap_or_default();
    state.track_touched();
    state.files.clear();
    state.damaged.clear();
    state.pending_since = None;
    state.pending = 0;
    let expired = |key: &str, value: &Value, now: i64| adapters::history::expired(key, value, now);
    let result = {
        let held = std::cell::RefCell::new((&mut *writer, &mut *scopes));
        let scope_name = scope.to_owned();
        let persist = |batches: &[ardia_state::sync_engine::LogFile]| {
            let mut held = held.borrow_mut();
            let (writer, others) = &mut *held;
            let step = Step {
                outgoing: Some(batches.to_vec()),
                ..Step::default()
            };
            writer
                .commit(doc, others, Live::Named(&scope_name), step)
                .map(|_| ())
                .map_err(|problem| TransportError::Failed(problem.to_string()))
        };
        let before_durable = |durable: ardia_state::sync_engine::scope::Durable| {
            let mut held = held.borrow_mut();
            session_marks::moved(&mut doc.lock(), held.0, durable.session_writes);
            Ok(())
        };
        let mut options = ScopeOptions {
            expired: (scope != APP_SCOPE).then_some(&expired as &dyn Fn(&str, &Value, i64) -> bool),
            persist: Some(Box::new(persist)),
            before_durable: Some(Box::new(before_durable)),
            ..ScopeOptions::default()
        };
        compact(
            &mut state,
            vault,
            scope,
            device,
            now_ms(),
            &mut options,
            true,
        )
    };
    let step = Step {
        touched: Some(state.take_touched()),
        deltas: vec![scope.to_owned()],
        clock: Some(clock.last()),
        ..Step::default()
    };
    if let Err(problem) = writer.commit(doc, scopes, Live::State(scope, &mut state), step) {
        log::warn!("[sync] couldn't save the reseeded scope: {problem}");
    }
    scopes.insert(scope.to_owned(), state);
    result.map(|_| ())
}

pub(super) fn note_session_writes(doc: &mut SyncDoc, scopes: &mut Scopes, writer: &mut Writer) {
    let writes: u64 = scopes.values_mut().map(take_session_base_writes).sum();
    session_marks::moved(doc, writer, writes);
}
