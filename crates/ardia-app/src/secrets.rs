use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;

use crate::platform::account_secrets as keychain;

pub const KEYCHAIN_SERVICE: &str = "Ardia Connected Accounts";
pub const ISOLATED_FILE: &str = "Connected Accounts.json";
const MAX_ISOLATED_BYTES: u64 = 16 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretRead {
    Found(String),
    Missing,
    Error,
}

pub struct SecretStore {
    isolated: Option<PathBuf>,
    lock: Mutex<()>,
}

impl SecretStore {
    pub fn keychain() -> SecretStore {
        SecretStore {
            isolated: None,
            lock: Mutex::new(()),
        }
    }

    pub fn isolated(dir: PathBuf) -> SecretStore {
        SecretStore {
            isolated: Some(dir.join(ISOLATED_FILE)),
            lock: Mutex::new(()),
        }
    }

    pub fn for_instance(data_dir: Option<&std::path::Path>, scratch: bool) -> SecretStore {
        match (data_dir, scratch) {
            (Some(dir), true) => SecretStore::isolated(dir.to_path_buf()),
            (Some(_), false) => SecretStore::keychain(),
            (None, _) => SecretStore::for_launch(),
        }
    }

    pub fn for_launch() -> SecretStore {
        match std::env::var_os(crate::cli::DATA_DIR_ENV).filter(|d| !d.is_empty()) {
            Some(dir) => SecretStore::isolated(PathBuf::from(dir)),
            None => SecretStore::keychain(),
        }
    }

    fn load(&self, path: &Path) -> Option<BTreeMap<String, String>> {
        let recovered = crate::state_files::read_recovering(
            path,
            MAX_ISOLATED_BYTES,
            crate::state_files::string_map,
            crate::state_files::Restore::NowUnderCallersLock,
        )
        .ok()?;
        match recovered.bytes {
            Some(bytes) => serde_json::from_slice(&bytes).ok(),
            None if recovered.primary_broken => None,
            None => Some(BTreeMap::new()),
        }
    }

    fn strict_kind(&self) -> ardia_profile::strict::Blocking {
        if self.isolated.is_some() {
            ardia_profile::strict::Blocking::File
        } else {
            ardia_profile::strict::Blocking::Keychain
        }
    }

    fn save(&self, path: &Path, all: &BTreeMap<String, String>) -> bool {
        let Ok(json) = serde_json::to_vec_pretty(all) else {
            return false;
        };
        ardia_fs::durable::replace(
            path,
            &json,
            ardia_fs::durable::Options::keeping_backup(crate::state_files::string_map).private(),
        )
        .is_ok()
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn read(&self, account: &str) -> SecretRead {
        let _guard = ardia_profile::strict::lock(|| self.lock.lock());
        ardia_profile::strict::blocking(self.strict_kind());
        match &self.isolated {
            Some(path) => match self.load(path) {
                Some(all) => match all.get(account).filter(|s| !s.is_empty()) {
                    Some(value) => SecretRead::Found(value.clone()),
                    None => SecretRead::Missing,
                },
                None => SecretRead::Error,
            },
            None => keychain::read(account),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn get(&self, account: &str) -> Option<String> {
        match self.read(account) {
            SecretRead::Found(value) => Some(value),
            SecretRead::Missing | SecretRead::Error => None,
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn set(&self, account: &str, secret: &str) -> bool {
        let _guard = ardia_profile::strict::lock(|| self.lock.lock());
        ardia_profile::strict::blocking(self.strict_kind());
        match &self.isolated {
            Some(path) => {
                let Some(mut all) = self.load(path) else {
                    return false;
                };
                all.insert(account.to_owned(), secret.to_owned());
                self.save(path, &all)
            }
            None => keychain::set(account, secret),
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn delete(&self, account: &str) -> bool {
        let _guard = ardia_profile::strict::lock(|| self.lock.lock());
        ardia_profile::strict::blocking(self.strict_kind());
        match &self.isolated {
            Some(path) => {
                let Some(mut all) = self.load(path) else {
                    return false;
                };
                all.remove(account);
                self.save(path, &all)
            }
            None => keychain::delete(account),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scratch_instance_never_reaches_the_real_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = SecretStore::for_instance(Some(dir.path()), true);
        assert_eq!(
            store.isolated.as_deref(),
            Some(dir.path().join(ISOLATED_FILE).as_path())
        );
        assert!(store.set("github", "scratch-token"));
        assert!(dir.path().join(ISOLATED_FILE).is_file());
        assert_eq!(
            SecretStore::for_instance(Some(dir.path()), false).isolated,
            None
        );
    }

    #[test]
    fn isolated_store_round_trips_without_touching_the_keychain() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = SecretStore::isolated(dir.path().to_path_buf());
        assert_eq!(store.get("github"), None);
        assert!(store.set("github", "tok"));
        assert_eq!(store.get("github").as_deref(), Some("tok"));
        assert!(dir.path().join(ISOLATED_FILE).exists());
        assert!(store.delete("github"));
        assert_eq!(store.get("github"), None);
    }

    #[test]
    fn a_torn_isolated_store_keeps_every_secret_from_its_last_good_copy() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = SecretStore::isolated(dir.path().to_path_buf());
        assert!(store.set("github", "tok"));
        assert!(store.set("gitlab", "lab"));
        std::fs::write(dir.path().join(ISOLATED_FILE), b"{\"github\": \"to").expect("tear");
        assert_eq!(store.get("github").as_deref(), Some("tok"));
        assert!(store.set("linear", "lin"));
        assert_eq!(store.get("github").as_deref(), Some("tok"));
        assert_eq!(store.get("linear").as_deref(), Some("lin"));
    }

    #[test]
    fn a_torn_isolated_store_without_a_good_copy_refuses_writes_instead_of_wiping_it() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join(ISOLATED_FILE), b"{\"github\": \"to").expect("tear");
        let store = SecretStore::isolated(dir.path().to_path_buf());
        assert_eq!(store.read("github"), SecretRead::Error);
        assert!(!store.set("linear", "lin"));
    }
}
