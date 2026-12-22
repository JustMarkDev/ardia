use std::sync::Arc;

use ardia_mobile_store::{SettingKey, SettingValue, now_ms};

use crate::core::{Core, Inner};
use crate::error::CoreResult;

pub use ardia_browsing_core::exit_clear::ExitClearAttempt;

#[uniffi::remote(Record)]
pub struct ExitClearAttempt {
    pub visit: u64,
    pub number: u64,
}

impl Inner {
    fn clear_on_exit_flag(&self, key: SettingKey) -> bool {
        self.store.setting(key) == SettingValue::Bool(true)
    }

    pub(crate) fn mark_uncleared(&self, uncleared: bool) -> CoreResult<()> {
        Ok(self.store.set_setting(
            SettingKey::ClearDataOnExitPending,
            &SettingValue::Bool(uncleared),
        )?)
    }
}

#[derive(uniffi::Object)]
pub struct ClearOnExit {
    inner: Arc<Inner>,
}

#[uniffi::export]
impl Core {
    #[must_use]
    pub fn clear_on_exit(&self) -> Arc<ClearOnExit> {
        Arc::new(ClearOnExit {
            inner: Arc::clone(&self.inner),
        })
    }
}

#[uniffi::export]
impl ClearOnExit {
    pub fn became_active(&self) -> CoreResult<()> {
        self.inner.exit_clear.lock().returned();
        if self.inner.clear_on_exit_flag(SettingKey::ClearDataOnExit) {
            self.inner.mark_uncleared(true)?;
        }
        Ok(())
    }

    #[must_use]
    pub fn begin_leaving(&self) -> Option<ExitClearAttempt> {
        let enabled = self.inner.clear_on_exit_flag(SettingKey::ClearDataOnExit);
        self.inner.exit_clear.lock().begin_leaving(enabled)
    }

    #[must_use]
    pub fn begin_launch(&self) -> Option<ExitClearAttempt> {
        let enabled = self.inner.clear_on_exit_flag(SettingKey::ClearDataOnExit);
        let pending = self
            .inner
            .clear_on_exit_flag(SettingKey::ClearDataOnExitPending);
        self.inner.exit_clear.lock().begin_launch(enabled, pending)
    }

    #[must_use]
    pub fn is_current(&self, attempt: ExitClearAttempt) -> bool {
        self.inner.exit_clear.lock().is_current(attempt)
    }

    pub async fn forget_session(&self, attempt: ExitClearAttempt) -> CoreResult<bool> {
        let inner = Arc::clone(&self.inner);
        self.inner
            .worker
            .run(move || {
                if !inner.exit_clear.lock().is_current(attempt) {
                    return Ok(false);
                }
                inner.store.forget_session(now_ms())?;
                Ok(true)
            })
            .await
    }

    pub fn finish(&self, attempt: ExitClearAttempt, everything_gone: bool) -> CoreResult<bool> {
        let rules = self.inner.exit_clear.lock();
        if !rules.settles(attempt, everything_gone) {
            return Ok(false);
        }
        self.inner.mark_uncleared(false)?;
        Ok(true)
    }
}
