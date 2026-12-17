use super::*;

pub const ENCRYPTED_KINDS: [&str; 2] = ["passwords", "cookies"];

pub type UnlockedKey = Option<crate::import_readers::chromium_secrets::Key>;

pub fn needs_unlock(plan: &ImportPlan) -> bool {
    plan.kinds
        .iter()
        .any(|k| ENCRYPTED_KINDS.contains(&k.as_str()))
        || (!plan.without_key && wants(plan, "autofill"))
}

pub(super) fn unlock_key(
    plan: &ImportPlan,
) -> Result<crate::import_readers::chromium_secrets::Key, String> {
    crate::import_readers::chromium_secrets::unlock(
        &plan.source_id,
        plan.profiles
            .first()
            .map(|profile| Path::new(&profile.path)),
    )
}

#[derive(Default)]
pub struct UnlockedKeys {
    keys: std::collections::HashMap<String, crate::import_readers::chromium_secrets::Key>,
    generation: u64,
}

impl std::fmt::Debug for UnlockedKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UnlockedKeys")
    }
}

impl AppCoordinator {
    pub(crate) fn take_unlocked_key(&self, browser: &str) -> UnlockedKey {
        self.bridge.lock().unlocked.keys.remove(browser)
    }

    pub(crate) fn forget_unlocked_keys(&self) {
        let mut bridge = self.bridge.lock();
        bridge.unlocked.generation += 1;
        bridge.unlocked.keys.clear();
    }

    pub(crate) fn unlock_browser(
        &self,
        browser: String,
        name: String,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let started = self.bridge.lock().unlocked.generation;
        let me = self.weak();
        let spawned = std::thread::Builder::new()
            .name("ardia-import-unlock".into())
            .spawn(move || {
                let user_data = crate::import::browser_data_dir(&browser);
                let result =
                    crate::import_readers::chromium_secrets::unlock(&browser, user_data.as_deref());
                let outcome = match result {
                    Ok(key) => {
                        if let Some(me) = me.upgrade() {
                            let mut bridge = me.bridge.lock();
                            if bridge.unlocked.generation == started {
                                bridge.unlocked.keys.insert(browser.clone(), key);
                            }
                        }
                        Ok(())
                    }
                    Err(problem) => {
                        log::info!("{browser} didn't unlock: {problem}");
                        Err(platform::unlock_refused(&name))
                    }
                };
                let _ = answer.send(outcome);
            });
        if let Err(problem) = spawned {
            log::warn!("unlocking didn't start: {problem}");
        }
        reply
    }
}
