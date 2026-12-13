use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ardia_state::ProfileId;
use ardia_state::actions::Topics;
use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::Clock;

use super::commits::{self, Live, Step};
use super::store::CommitError;
use super::{AFTER_EDIT_MS, Inner, Scopes, SyncEngine, adapters, choices, pin_choices};

impl SyncEngine {
    fn doc_changed(&self) -> bool {
        let saved = self.save_landed();
        self.publish(None);
        if self.enabled() {
            self.schedule(Duration::ZERO);
        }
        saved
    }

    pub(super) fn save_setting_alone(&self, op: &commits::DocOp) -> Result<(), CommitError> {
        for attempt in 0..2 {
            let mut inner = self.inner.lock();
            inner
                .writer
                .consent_from(ardia_telemetry::counts::consent_in_scope());
            let Inner {
                doc,
                scopes,
                writer,
                ..
            } = &mut *inner;
            let step = Step {
                doc_edit: Some(commits::DocEdit(op.clone())),
                ..Step::default()
            };
            match writer.commit(doc, scopes, Live::None, step) {
                Ok(_) | Err(CommitError::Unsynced(_)) => return Ok(()),
                Err(CommitError::Stale) if attempt == 0 => {
                    writer.take_broken();
                    drop(inner);
                    self.reload_from_head();
                }
                Err(problem) => return Err(problem),
            }
        }
        Err(CommitError::Stale)
    }

    fn edit_setting(&self, op: commits::DocOp, ack: Option<choices::ChoiceAck>) -> bool {
        #[cfg(test)]
        let staged = self.hooks.lock().setting_staged.take();
        #[cfg(test)]
        staged.into_iter().for_each(|staged| staged());
        if let Err(problem) = self.save_setting_alone(&op) {
            log::warn!(
                "[sync] the sync setting couldn't be saved, so it wasn't applied: {problem}"
            );
            self.publish(None);
            if let Some(ack) = ack {
                ack.answer(false);
            }
            return false;
        }
        self.publish(None);
        if let Some(ack) = ack {
            ack.answer(true);
        }
        self.doc_changed();
        true
    }

    pub fn edit_doc(&self, edit: impl FnOnce(&mut SyncDoc, &Scopes) -> bool) -> bool {
        self.edit_doc_saved(edit).is_some()
    }

    pub(super) fn edit_doc_saved(
        &self,
        edit: impl FnOnce(&mut SyncDoc, &Scopes) -> bool,
    ) -> Option<bool> {
        let changed = {
            let inner = self.inner.lock();
            let mut doc = inner.doc.lock();
            edit(&mut doc, &inner.scopes)
        };
        changed.then(|| self.doc_changed())
    }

    pub fn set_type_synced(&self, data_type: &str, on: bool) -> bool {
        self.set_type_synced_then(data_type, on, None)
    }

    pub(super) fn set_type_synced_then(
        &self,
        data_type: &str,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) -> bool {
        let named = data_type.to_owned();
        let landed = self.edit_setting(
            Arc::new(move |doc: &mut SyncDoc| {
                doc.types.insert(named.clone(), on);
                true
            }),
            ack,
        );
        if landed && data_type == "settings" && !on {
            self.settle_settings_without_sync();
        }
        landed
    }

    pub fn set_profile_synced(&self, profile: &ProfileId, on: bool) -> bool {
        self.set_profile_synced_then(profile, on, None)
    }

    pub(super) fn set_profile_synced_then(
        &self,
        profile: &ProfileId,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) -> bool {
        let profile = profile.clone();
        self.edit_setting(
            Arc::new(move |doc: &mut SyncDoc| {
                crate::profile_sync::mark_profile_synced(doc, &profile, on)
            }),
            ack,
        )
    }

    pub fn set_open_tabs_synced(&self, profile: &ProfileId, on: bool) -> bool {
        self.set_open_tabs_synced_then(profile, on, None)
    }

    pub(super) fn set_open_tabs_synced_then(
        &self,
        profile: &ProfileId,
        on: bool,
        ack: Option<choices::ChoiceAck>,
    ) -> bool {
        let profile = profile.clone();
        self.edit_setting(
            Arc::new(move |doc: &mut SyncDoc| {
                if !doc.profiles.contains_key(profile.as_str()) {
                    return false;
                }
                crate::profile_sync::mark_open_tabs_synced(doc, &profile, on);
                true
            }),
            ack,
        )
    }

    pub fn note_pin_choices(
        &self,
        prev: &ardia_state::BrowserState,
        next: &ardia_state::BrowserState,
    ) {
        if pin_choices::writing_from_sync() {
            return;
        }
        let marks = pin_choices::choice_marks(prev, next);
        if marks.is_empty() {
            return;
        }
        let (device, saved_clock) = {
            let doc = self.doc.lock();
            (doc.device_id.clone().unwrap_or_default(), doc.clock.clone())
        };
        let stamps: Vec<String> = {
            let mut clock = self.edit_clock.lock();
            #[cfg(test)]
            let hook = self.hooks.lock().edit_clock_held.clone();
            #[cfg(test)]
            hook.into_iter().for_each(|hook| hook());
            if clock.device() != device {
                let mut fresh = Clock::new(&device, saved_clock.as_deref());
                fresh.observe(&clock.last());
                *clock = fresh;
            }
            marks.iter().map(|_| clock.tick()).collect()
        };
        let store = self.host.store().clone();
        let apply = move || {
            let mut stamps = stamps.into_iter();
            let current = store.snapshot();
            if let Some(next) =
                pin_choices::with_marks(&current, &marks, &mut || stamps.next().unwrap_or_default())
            {
                pin_choices::from_sync(|| store.replace(next));
            }
        };
        if self.host.has_main() {
            self.host.post(move |_| apply());
        } else {
            apply();
        }
    }

    pub fn store_edit_topics(&self) -> Topics {
        let edits = Topics::BOOKMARKS | Topics::SETTINGS | Topics::PROFILES | Topics::GROUPS;
        if self.uses_relay() {
            edits | Topics::TABS | Topics::PINS
        } else {
            edits
        }
    }

    pub fn record_open_tab_closes(&self, closes: &[(ProfileId, String)]) {
        if closes.is_empty() || self.quitting.load(Ordering::Acquire) {
            return;
        }
        let recorded = adapters::tabs::record_open_tab_closes(&mut self.doc.lock(), closes);
        if recorded {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }
}
