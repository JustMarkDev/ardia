use std::sync::atomic::Ordering;

use ardia_state::live::LiveSourceId;

use super::{LiveHub, source_slot};

impl LiveHub {
    pub(super) fn disconnect(&self, source: LiveSourceId) {
        let disconnect_seq = if source == LiveSourceId::Github {
            self.begin_github_connect()
        } else {
            self.begin_account_write(source)
        };
        let async_disconnect = self.main.lock().is_some();
        if async_disconnect && let Some(live) = self.me.upgrade() {
            let token = crate::counted::token();
            if let Err(problem) =
                crate::counted::thread_under("live-disconnect", token, move || {
                    live.disconnect_at(source, disconnect_seq);
                })
            {
                log::warn!(
                    "couldn't disconnect {} in the background: {problem}",
                    source.key()
                );
            }
        } else {
            self.disconnect_at(source, disconnect_seq);
        }
    }

    fn disconnect_at(&self, source: LiveSourceId, disconnect_seq: u64) -> bool {
        if source == LiveSourceId::Github {
            self.disconnect_github_at(disconnect_seq)
        } else {
            self.disconnect_account_at(source, disconnect_seq)
        }
    }

    pub(crate) fn begin_account_write(&self, source: LiveSourceId) -> u64 {
        self.account_seqs[source_slot(source)].fetch_add(1, Ordering::AcqRel) + 1
    }

    pub(super) fn disconnect_account_at(&self, source: LiveSourceId, disconnect_seq: u64) -> bool {
        let _writing = self.account_writes.lock();
        if self.account_seqs[source_slot(source)].load(Ordering::Acquire) != disconnect_seq {
            return false;
        }
        if !self.secrets.delete(&self.endpoints.account(source)) {
            return false;
        }
        self.update(true, |s| s.set_account(source, None));
        true
    }

    pub(crate) fn store_account_secret(&self, source: LiveSourceId, secret: &str) -> bool {
        let _writing = self.account_writes.lock();
        self.begin_account_write(source);
        self.secrets.set(&self.endpoints.account(source), secret)
    }

    pub(super) fn disconnect_github_at(&self, disconnect_seq: u64) -> bool {
        let disconnected = {
            let mut auth = self.github_auth.lock();
            if auth.last_connect_seq() > disconnect_seq {
                return false;
            }
            if self
                .secrets
                .delete(&self.endpoints.account(LiveSourceId::Github))
            {
                let next_gen = auth.bump_generation();
                self.github_paused_until.store(0, Ordering::Release);
                self.set_account_state(LiveSourceId::Github, None, Some(next_gen));
                true
            } else {
                false
            }
        };
        if disconnected {
            self.changed(true);
        }
        disconnected
    }
}
