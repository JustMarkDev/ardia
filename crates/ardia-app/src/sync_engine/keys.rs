pub use ardia_sync::keys::*;
#[cfg(any(windows, test))]
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;
#[cfg(target_os = "macos")]
pub struct KeychainKeyStore {
    service: String,
}

#[cfg(target_os = "macos")]
impl KeychainKeyStore {
    pub fn new(service: &str) -> Self {
        KeychainKeyStore {
            service: service.to_owned(),
        }
    }
}

#[cfg(target_os = "macos")]
impl KeyStore for KeychainKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        use security_framework::passwords::{PasswordOptions, generic_password};
        let options = PasswordOptions::new_generic_password(&self.service, account);
        generic_password(options).ok().map(Zeroizing::new)
    }

    fn load_checked(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        use security_framework::passwords::{PasswordOptions, generic_password};
        const ITEM_NOT_FOUND: i32 = -25300;
        let options = PasswordOptions::new_generic_password(&self.service, account);
        match generic_password(options) {
            Ok(found) => Ok(Some(Zeroizing::new(found))),
            Err(problem) if problem.code() == ITEM_NOT_FOUND => Ok(None),
            Err(problem) => Err(problem.to_string()),
        }
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        use security_framework::access_control::{ProtectionMode, SecAccessControl};
        use security_framework::passwords::{PasswordOptions, set_generic_password_options};
        let options = |protected: bool| {
            let mut options = PasswordOptions::new_generic_password(&self.service, account);
            options.set_label(&self.service);
            options.set_access_synchronized(Some(false));
            if protected
                && let Ok(control) = SecAccessControl::create_with_protection(
                    Some(ProtectionMode::AccessibleAfterFirstUnlockThisDeviceOnly),
                    0,
                )
            {
                options.set_access_control(control);
            }
            options
        };
        set_generic_password_options(secret, options(true)).is_ok()
            || set_generic_password_options(secret, options(false)).is_ok()
    }

    fn delete(&self, account: &str) {
        use security_framework::passwords::{PasswordOptions, delete_generic_password_options};
        let options = PasswordOptions::new_generic_password(&self.service, account);
        let _ = delete_generic_password_options(options);
    }
}

#[cfg(target_os = "linux")]
pub struct SecretServiceKeyStore;

#[cfg(target_os = "linux")]
impl KeyStore for SecretServiceKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        self.lookup(account)
            .inspect_err(|problem| log::warn!("[sync] the sync key couldn't be read: {problem}"))
            .ok()
            .flatten()
    }

    fn load_checked(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        self.lookup(account)
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        use crate::os_secrets::secret_service::{SYNC_KEY, store};
        if !plain_account(account) {
            return false;
        }
        store(&SYNC_KEY, account, hex_encode(secret).as_bytes())
            .inspect_err(|failure| log::warn!("[sync] the sync key couldn't be saved: {failure}"))
            .is_ok()
    }

    fn delete(&self, account: &str) {
        use crate::os_secrets::secret_service::{SYNC_KEY, clear};
        if plain_account(account)
            && let Err(failure) = clear(&SYNC_KEY, account)
        {
            log::warn!("[sync] the sync key couldn't be removed: {failure}");
        }
    }
}

#[cfg(any(windows, test))]
static SEALED_KEY_FILES: Mutex<()> = Mutex::new(());

#[cfg(any(windows, test))]
pub struct SealedKeyStore {
    folder: crate::os_secrets::sealed_folder::SealedFolder,
}

#[cfg(any(windows, test))]
impl SealedKeyStore {
    pub fn new(
        data_dir: &Path,
        test_instance: bool,
        sealer: Box<dyn crate::os_secrets::sealed_folder::Sealer>,
    ) -> Self {
        SealedKeyStore {
            folder: crate::os_secrets::sealed_folder::SealedFolder::new(
                data_dir,
                crate::os_secrets::sealed_folder::SYNC_KEYS,
                test_instance,
                sealer,
            ),
        }
    }
}

#[cfg(any(windows, test))]
impl KeyStore for SealedKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        self.lookup(account)
            .inspect_err(|problem| log::warn!("[sync] the sync key couldn't be read: {problem}"))
            .ok()
            .flatten()
    }

    fn load_checked(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        self.lookup(account)
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        if !plain_account(account) {
            return false;
        }
        let _serialized = SEALED_KEY_FILES.lock();
        self.folder
            .save(account, secret)
            .inspect_err(|problem| log::warn!("[sync] the sync key couldn't be saved: {problem}"))
            .is_ok()
    }

    fn delete(&self, account: &str) {
        if !plain_account(account) {
            return;
        }
        let _serialized = SEALED_KEY_FILES.lock();
        for removed in [
            self.folder.delete(account),
            self.folder.delete_earlier(account),
        ] {
            if let Err(problem) = removed {
                log::warn!("[sync] the sync key couldn't be removed: {problem}");
            }
        }
    }
}

#[cfg(any(target_os = "linux", windows, test))]
trait SecureKeyStore: KeyStore {
    fn lookup(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String>;
}

#[cfg(target_os = "linux")]
impl SecureKeyStore for SecretServiceKeyStore {
    fn lookup(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        use crate::os_secrets::secret_service::{SYNC_KEY, lookup};
        if !plain_account(account) {
            return Err("invalid sync key account".into());
        }
        lookup(&SYNC_KEY, account)
            .map_err(|problem| problem.to_string())?
            .map(|stored| {
                hex_decode(&stored).ok_or_else(|| "invalid key in the system keyring".into())
            })
            .transpose()
    }
}

#[cfg(any(windows, test))]
impl SecureKeyStore for SealedKeyStore {
    fn lookup(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        if !plain_account(account) {
            return Err("invalid sync key account".into());
        }
        let _serialized = SEALED_KEY_FILES.lock();
        if let Some(found) = self.folder.load(account)? {
            return Ok(Some(found));
        }
        let Some(earlier) = self.folder.load_earlier(account)? else {
            return Ok(None);
        };
        let adopted = self.folder.save(account, &earlier).is_ok()
            && self
                .folder
                .load(account)
                .ok()
                .flatten()
                .is_some_and(|stored| stored.as_slice() == earlier.as_slice());
        if !adopted {
            log::warn!("[sync] the sync key couldn't move to its new file name yet");
        }
        Ok(Some(earlier))
    }
}

#[cfg(any(target_os = "linux", windows, test))]
struct AdoptingKeyStore {
    secure: Box<dyn SecureKeyStore>,
    legacy: FileKeyStore,
}

#[cfg(any(target_os = "linux", windows, test))]
impl AdoptingKeyStore {
    fn new(secure: Box<dyn SecureKeyStore>, legacy_directory: &Path) -> Self {
        AdoptingKeyStore {
            secure,
            legacy: FileKeyStore::new(legacy_directory),
        }
    }
}

#[cfg(any(target_os = "linux", windows, test))]
impl KeyStore for AdoptingKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        self.load_checked(account)
            .inspect_err(|problem| log::warn!("[sync] the sync key couldn't be read: {problem}"))
            .ok()
            .flatten()
    }

    fn load_checked(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        if let Some(found) = self.secure.lookup(account)? {
            if self
                .legacy
                .load(account)
                .is_some_and(|legacy| legacy.as_slice() == found.as_slice())
            {
                self.legacy.delete(account);
            }
            return Ok(Some(found));
        }
        let Some(legacy) = self.legacy.load_checked(account)? else {
            return Ok(None);
        };
        let adopted = self.secure.save(&legacy, account)
            && self
                .secure
                .load(account)
                .is_some_and(|stored| stored.as_slice() == legacy.as_slice());
        if adopted {
            self.legacy.delete(account);
        } else {
            log::warn!("[sync] the sync key couldn't move into the system's secret store yet");
        }
        Ok(Some(legacy))
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        let saved = self.secure.save(secret, account);
        if saved {
            self.legacy.delete(account);
        }
        saved
    }

    fn delete(&self, account: &str) {
        self.secure.delete(account);
        self.legacy.delete(account);
    }
}

pub fn uses_keychain(data_dir: &Path, scratch: bool) -> bool {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    let default = crate::cli::default_data_dir(home.as_deref(), &|name| std::env::var(name).ok());
    !scratch && data_dir == default
}

pub fn store_for(data_dir: &Path, scratch: bool) -> Box<dyn KeyStore> {
    #[cfg(target_os = "macos")]
    if uses_keychain(data_dir, scratch) {
        return Box::new(KeychainKeyStore::new(KEYCHAIN_SERVICE));
    }
    #[cfg(target_os = "linux")]
    if uses_keychain(data_dir, scratch) {
        return Box::new(AdoptingKeyStore::new(
            Box::new(SecretServiceKeyStore),
            data_dir,
        ));
    }
    #[cfg(windows)]
    return Box::new(AdoptingKeyStore::new(
        Box::new(SealedKeyStore::new(
            data_dir,
            !uses_keychain(data_dir, scratch),
            Box::new(crate::os_secrets::dpapi::Dpapi),
        )),
        data_dir,
    ));
    #[cfg(not(windows))]
    Box::new(FileKeyStore::new(data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os_secrets::sealed_folder::{MixingSealer, Sealer};
    use ardia_state::sync_engine::sync_core::SyncKeys;

    #[test]
    fn test_instances_keep_the_key_in_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileKeyStore::new(dir.path());
        assert!(store.save(&[7u8; 32], "DEVICE1"));
        assert!(store.save(&[8u8; 32], "DEVICE1"));
        assert_eq!(store.load("DEVICE1").unwrap().as_slice(), &[8u8; 32]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("sync-key-DEVICE1"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["sync-key-DEVICE1"]);
        assert!(!store.save(&[1], "../escape"));
        store.delete("DEVICE1");
        assert!(store.load("DEVICE1").is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "@mantrakp04 until 2027-02-28: opt-in, it touches the login keychain under a test service name, #4901"]
    fn the_keychain_store_round_trips_under_a_test_service() {
        let store = KeychainKeyStore::new("Ardia Sync Key Test w9");
        assert!(store.save(&[3u8; 32], "TESTACCOUNT"));
        assert_eq!(store.load("TESTACCOUNT").unwrap().as_slice(), &[3u8; 32]);
        store.delete("TESTACCOUNT");
        assert!(store.load("TESTACCOUNT").is_none());
    }

    #[test]
    fn only_the_real_data_folder_uses_the_keychain() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!uses_keychain(dir.path(), false));
        assert!(!uses_keychain(dir.path(), true));
    }

    #[test]
    fn sync_keys_are_hex_in_the_keyring_and_sealed_on_windows() {
        assert_eq!(hex_encode(&[0, 0xab, 0x7f]).as_str(), "00ab7f");
        assert_eq!(hex_decode(b"00AB7f").unwrap().as_slice(), &[0, 0xab, 0x7f]);
        assert!(hex_decode(b"0").is_none());
        assert!(hex_decode(b"zz").is_none());
        assert!(plain_account("DEVICE_1-a"));
        assert!(!plain_account("../x"));
        assert!(!plain_account(""));
        let dir = tempfile::tempdir().unwrap();
        let store = SealedKeyStore::new(
            dir.path(),
            false,
            Box::new(crate::os_secrets::sealed_folder::MixingSealer),
        );
        assert!(store.load("DEVICE1").is_none());
        assert!(store.save(&[9u8; 32], "DEVICE1"));
        assert_eq!(store.load("DEVICE1").unwrap().as_slice(), &[9u8; 32]);
        assert!(
            dir.path()
                .join("Sync/sync-key-x44455649434531.dpapi")
                .is_file()
        );
        let scratch = SealedKeyStore::new(
            dir.path(),
            true,
            Box::new(crate::os_secrets::sealed_folder::MixingSealer),
        );
        assert!(scratch.load("DEVICE1").is_none());
        assert!(!store.save(&[1], "../escape"));
        store.delete("DEVICE1");
        assert!(store.load("DEVICE1").is_none());
    }

    struct Refusing {
        read_fails: bool,
    }

    impl SecureKeyStore for Refusing {
        fn lookup(&self, _account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
            if self.read_fails {
                return Err("temporarily locked".into());
            }
            Ok(None)
        }
    }

    impl KeyStore for Refusing {
        fn load(&self, _account: &str) -> Option<Zeroizing<Vec<u8>>> {
            None
        }

        fn save(&self, _secret: &[u8], _account: &str) -> bool {
            assert!(
                !self.read_fails,
                "migration wrote after a failed secure read"
            );
            false
        }

        fn delete(&self, _account: &str) {}
    }

    #[test]
    fn an_earlier_plaintext_key_moves_into_the_secure_store_only_once_it_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = FileKeyStore::new(dir.path());
        assert!(legacy.save(&[4u8; 32], "DEVICE3"));
        let sealed = || {
            Box::new(SealedKeyStore::new(
                dir.path(),
                false,
                Box::new(crate::os_secrets::sealed_folder::MixingSealer),
            ))
        };
        let refusing = AdoptingKeyStore::new(Box::new(Refusing { read_fails: false }), dir.path());
        assert_eq!(refusing.load("DEVICE3").unwrap().as_slice(), &[4u8; 32]);
        assert!(dir.path().join("sync-key-DEVICE3").is_file());
        let adopting = AdoptingKeyStore::new(sealed(), dir.path());
        assert_eq!(adopting.load("DEVICE3").unwrap().as_slice(), &[4u8; 32]);
        assert!(!dir.path().join("sync-key-DEVICE3").exists());
        assert_eq!(sealed().load("DEVICE3").unwrap().as_slice(), &[4u8; 32]);
        assert!(legacy.save(&[4u8; 32], "DEVICE3"));
        assert_eq!(adopting.load("DEVICE3").unwrap().as_slice(), &[4u8; 32]);
        assert!(!dir.path().join("sync-key-DEVICE3").exists());
        assert!(legacy.save(&[5u8; 32], "DEVICE3"));
        assert!(adopting.save(&[6u8; 32], "DEVICE3"));
        assert!(!dir.path().join("sync-key-DEVICE3").exists());
        assert_eq!(adopting.load("DEVICE3").unwrap().as_slice(), &[6u8; 32]);
        assert!(legacy.save(&[7u8; 32], "DEVICE3"));
        adopting.delete("DEVICE3");
        assert!(adopting.load("DEVICE3").is_none());
        assert!(!dir.path().join("sync-key-DEVICE3").exists());
    }

    #[test]
    fn a_failed_secure_read_never_migrates_an_older_plaintext_key() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = FileKeyStore::new(dir.path());
        assert!(legacy.save(&[4u8; 32], "DEVICE3"));
        let adopting = AdoptingKeyStore::new(Box::new(Refusing { read_fails: true }), dir.path());
        assert!(adopting.load("DEVICE3").is_none());
        assert_eq!(legacy.load("DEVICE3").unwrap().as_slice(), &[4u8; 32]);
    }

    #[test]
    fn a_relay_device_key_is_made_only_when_none_is_stored() {
        use crate::sync_engine::relay::{Relay, RelayError};
        let dir = tempfile::tempdir().unwrap();
        let unreadable = AdoptingKeyStore::new(Box::new(Refusing { read_fails: true }), dir.path());
        assert!(matches!(
            Relay::load_or_create_device_key(&unreadable, "DEVICE1"),
            Err(RelayError::Credentials)
        ));
        let files = FileKeyStore::new(dir.path());
        assert!(files.save(&[7u8; 5], "relay-ed25519-DEVICE2"));
        assert!(matches!(
            Relay::load_or_create_device_key(&files, "DEVICE2"),
            Err(RelayError::Credentials)
        ));
        assert_eq!(
            files.load("relay-ed25519-DEVICE2").unwrap().as_slice(),
            &[7u8; 5]
        );
        let made = Relay::load_or_create_device_key(&files, "DEVICE3").unwrap();
        let kept = Relay::load_or_create_device_key(&files, "DEVICE3").unwrap();
        assert_eq!(made.to_bytes(), kept.to_bytes());
        assert!(Relay::device_key_gone(&files, "DEVICE3"));
        assert!(files.load("relay-ed25519-DEVICE3").is_none());
    }

    fn earlier_app_key(dir: &Path, account: &str, secret: &[u8], test_instance: bool) -> PathBuf {
        let purpose = format!(
            "ardia-sync-key/v1{}/{account}",
            if test_instance { "/test-instance" } else { "" }
        );
        let path = dir.join("Sync").join(format!("sync-key-{account}.dpapi"));
        std::fs::create_dir_all(dir.join("Sync")).unwrap();
        std::fs::write(&path, MixingSealer.seal(secret, &purpose).unwrap()).unwrap();
        path
    }

    fn sealed_store(dir: &Path, test_instance: bool) -> SealedKeyStore {
        SealedKeyStore::new(
            dir,
            test_instance,
            Box::new(crate::os_secrets::sealed_folder::MixingSealer),
        )
    }

    const NEW_NAME: &str = "Sync/sync-key-x444556494345.dpapi";
    const EARLIER_NAME: &str = "Sync/sync-key-DEVICE.dpapi";

    #[test]
    fn earlier_windows_key_unlocks_sync_and_moves_to_the_new_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let earlier = earlier_app_key(dir.path(), "DEVICE", &[3u8; 32], false);
        assert!(earlier.ends_with(EARLIER_NAME));
        let store = AdoptingKeyStore::new(Box::new(sealed_store(dir.path(), false)), dir.path());
        assert_eq!(store.load("DEVICE").unwrap().as_slice(), &[3u8; 32]);
        assert!(dir.path().join(NEW_NAME).is_file());
        assert!(earlier.is_file());
        std::fs::remove_file(&earlier).unwrap();
        assert_eq!(store.load("DEVICE").unwrap().as_slice(), &[3u8; 32]);
    }

    #[test]
    fn earlier_windows_key_is_read_only_under_a_name_the_earlier_app_could_write() {
        let dir = tempfile::tempdir().unwrap();
        let store = sealed_store(dir.path(), false);
        let longest = "p".repeat(64);
        for account in ["xylophone", "a_b-9", longest.as_str()] {
            earlier_app_key(dir.path(), account, &[2u8; 32], false);
            assert_eq!(store.load(account).unwrap().as_slice(), &[2u8; 32]);
        }
        let too_long = "p".repeat(65);
        for account in [too_long.as_str(), "x4431", "X4431", "h4431"] {
            earlier_app_key(dir.path(), account, &[2u8; 32], false);
            assert!(store.load(account).is_none(), "{account}");
        }
    }

    #[test]
    fn earlier_windows_key_never_replaces_the_key_in_the_new_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let earlier = earlier_app_key(dir.path(), "DEVICE", &[3u8; 32], false);
        assert!(sealed_store(dir.path(), false).save(&[4u8; 32], "DEVICE"));
        let before = std::fs::read(&earlier).unwrap();
        let store = AdoptingKeyStore::new(Box::new(sealed_store(dir.path(), false)), dir.path());
        assert_eq!(store.load("DEVICE").unwrap().as_slice(), &[4u8; 32]);
        assert_eq!(std::fs::read(&earlier).unwrap(), before);
    }

    #[test]
    fn earlier_windows_key_is_never_moved_after_a_failed_read_of_the_new_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let earlier = earlier_app_key(dir.path(), "DEVICE", &[3u8; 32], false);
        let unreadable = dir.path().join(NEW_NAME);
        std::fs::write(&unreadable, [0u8; 8]).unwrap();
        let store = AdoptingKeyStore::new(Box::new(sealed_store(dir.path(), false)), dir.path());
        assert!(store.load("DEVICE").is_none());
        assert_eq!(std::fs::read(&unreadable).unwrap(), [0u8; 8]);
        assert!(earlier.is_file());
    }

    #[test]
    fn earlier_windows_key_of_the_real_instance_is_never_read_by_a_scratch_folder() {
        let dir = tempfile::tempdir().unwrap();
        earlier_app_key(dir.path(), "DEVICE", &[3u8; 32], false);
        let scratch = AdoptingKeyStore::new(Box::new(sealed_store(dir.path(), true)), dir.path());
        assert!(scratch.load("DEVICE").is_none());
        assert!(!dir.path().join(NEW_NAME).exists());
        earlier_app_key(dir.path(), "OTHER", &[5u8; 32], true);
        assert_eq!(scratch.load("OTHER").unwrap().as_slice(), &[5u8; 32]);
    }

    #[test]
    fn earlier_windows_key_goes_away_with_the_new_one_when_sync_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let earlier = earlier_app_key(dir.path(), "DEVICE", &[3u8; 32], false);
        let store = AdoptingKeyStore::new(Box::new(sealed_store(dir.path(), false)), dir.path());
        assert!(store.load("DEVICE").is_some());
        store.delete("DEVICE");
        assert!(!earlier.exists());
        assert!(!dir.path().join(NEW_NAME).exists());
        assert!(store.load("DEVICE").is_none());
    }

    #[test]
    fn earlier_windows_key_delete_leaves_another_accounts_new_file_name_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = sealed_store(dir.path(), false);
        assert!(store.save(&[6u8; 32], "DEVICE"));
        store.delete("x444556494345");
        assert_eq!(store.load("DEVICE").unwrap().as_slice(), &[6u8; 32]);
    }

    struct HeldSealer {
        sealing: std::sync::mpsc::Sender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl Sealer for HeldSealer {
        fn seal(&self, plain: &[u8], entropy: &str) -> Result<Vec<u8>, String> {
            self.sealing.send(()).unwrap();
            self.release.lock().recv().unwrap();
            MixingSealer.seal(plain, entropy)
        }

        fn open(&self, sealed: &[u8], entropy: &str) -> Option<Zeroizing<Vec<u8>>> {
            MixingSealer.open(sealed, entropy)
        }
    }

    #[test]
    fn forgetting_the_key_while_the_earlier_one_moves_leaves_no_key_behind() {
        let dir = tempfile::tempdir().unwrap();
        earlier_app_key(dir.path(), "DEVICE", &[3u8; 32], false);
        let (sealing, sealing_seen) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let moving = SealedKeyStore::new(
            dir.path(),
            false,
            Box::new(HeldSealer {
                sealing,
                release: Mutex::new(released),
            }),
        );
        let forgetting = sealed_store(dir.path(), false);
        let (forgotten_sender, forgotten) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let mover = scope.spawn(|| moving.load("DEVICE"));
            sealing_seen.recv().unwrap();
            let forgetter = scope.spawn(|| {
                forgetting.delete("DEVICE");
                forgotten_sender.send(()).unwrap();
            });
            let _ = forgotten.recv_timeout(std::time::Duration::from_millis(300));
            release.send(()).unwrap();
            assert_eq!(mover.join().unwrap().unwrap().as_slice(), &[3u8; 32]);
            forgetter.join().unwrap();
        });
        assert!(!dir.path().join(NEW_NAME).exists());
        assert!(!dir.path().join(EARLIER_NAME).exists());
        assert!(forgetting.load("DEVICE").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_key_store_seals_with_dpapi() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_for(dir.path(), true);
        assert!(store.save(&[5u8; 32], "DEVICE2"));
        assert_eq!(store.load("DEVICE2").unwrap().as_slice(), &[5u8; 32]);
        let sealed = std::fs::read(dir.path().join("Sync/sync-key-x44455649434532.dpapi")).unwrap();
        assert!(!sealed.windows(32).any(|w| w == [5u8; 32]));
        assert!(
            crate::os_secrets::dpapi::unprotect(
                &sealed,
                Some(b"ardia-sync-key/v1/test-instance/DEVICE2")
            )
            .is_some()
        );
        store.delete("DEVICE2");
        assert!(store.load("DEVICE2").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn earlier_windows_key_opens_with_the_real_dpapi() {
        let dir = tempfile::tempdir().unwrap();
        let sealed = crate::os_secrets::dpapi::protect(
            &[8u8; 32],
            Some(b"ardia-sync-key/v1/test-instance/DEVICE6"),
            "Ardia sync key",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("Sync")).unwrap();
        std::fs::write(dir.path().join("Sync/sync-key-DEVICE6.dpapi"), sealed).unwrap();
        let store = store_for(dir.path(), true);
        assert_eq!(store.load("DEVICE6").unwrap().as_slice(), &[8u8; 32]);
        assert!(
            dir.path()
                .join("Sync/sync-key-x44455649434536.dpapi")
                .is_file()
        );
        store.delete("DEVICE6");
        assert!(!dir.path().join("Sync/sync-key-DEVICE6.dpapi").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_key_store_keeps_the_web_ui_item_in_the_secret_service() {
        use crate::os_secrets::secret_service::{SYNC_KEY, lookup};
        let account = format!("TEST{}", uuid::Uuid::new_v4().simple());
        let store = SecretServiceKeyStore;
        assert!(store.load(&account).is_none());
        assert!(store.save(&[0xa5u8; 32], &account));
        assert_eq!(store.load(&account).unwrap().as_slice(), &[0xa5u8; 32]);
        assert_eq!(
            lookup(&SYNC_KEY, &account).unwrap().unwrap().as_slice(),
            "a5".repeat(32).as_bytes()
        );
        store.delete(&account);
        assert!(store.load(&account).is_none());
    }

    #[test]
    fn key_state_hands_out_words_and_keys() {
        let state = KeyState::default();
        assert!(state.keys().is_none());
        state.set(Some(&[0u8; 32]));
        let words = state.words().unwrap();
        assert_eq!(words.len(), 24);
        assert_eq!(words[0], "abandon");
        assert_eq!(words[23], "art");
        state.set(Some(&[1u8; 3]));
        assert!(state.keys().is_none());
    }

    fn record_of(magic: [u8; 4], key: [u8; 32]) -> Vec<u8> {
        [&magic[..], &key[..]].concat()
    }

    #[test]
    fn a_relay_owner_keeps_its_phrase_and_derives_the_root_for_data() {
        let entropy = [3u8; 32];
        let owner = phrase_secret(&entropy, true).encode();
        assert_eq!(owner.as_slice(), record_of(*b"RCV2", entropy).as_slice());
        let state = KeyState::default();
        state.set(Some(&owner));
        let root = SyncKeys::derive_relay_sync_root(&entropy);
        assert_eq!(*state.relay_sync_root().unwrap(), *root);
        assert_ne!(*state.relay_sync_root().unwrap(), entropy);
        assert_eq!(
            state.keys().unwrap().chain_tag(),
            SyncKeys::from_relay_sync_root(&root).chain_tag()
        );
        assert_ne!(
            state.keys().unwrap().chain_tag(),
            SyncKeys::new(&entropy).chain_tag()
        );
        assert_eq!(state.words().unwrap().len(), 24);
        assert!(state.phrase_availability().is_available());
    }

    #[test]
    fn a_paired_device_holds_only_the_root_and_never_the_recovery_secret() {
        let entropy = [3u8; 32];
        let root = SyncKeys::derive_relay_sync_root(&entropy);
        let paired = KeySecret::RelayPaired(Zeroizing::new(*root)).encode();
        assert_eq!(paired.as_slice(), record_of(*b"CDK2", *root).as_slice());
        assert!(!paired.windows(32).any(|window| window == entropy));
        let state = KeyState::default();
        state.set(Some(&paired));
        assert!(state.words().is_none());
        assert!(!state.phrase_availability().is_available());
        assert_eq!(*state.relay_sync_root().unwrap(), *root);
        assert_eq!(
            state.keys().unwrap().chain_tag(),
            SyncKeys::for_relay(&entropy).chain_tag()
        );
        assert_ne!(
            *SyncKeys::derive_recovery_seed(&*root),
            *SyncKeys::derive_recovery_seed(&entropy)
        );
    }

    #[test]
    fn relay_sync_refuses_earlier_secrets_and_folders_keep_the_raw_phrase() {
        let entropy = [5u8; 32];
        let owner = record_of(*b"RCV2", entropy);
        let paired = record_of(*b"CDK2", entropy);
        let earlier_paired = record_of(*b"CDK1", entropy);
        assert!(is_valid_key_secret(&owner, true));
        assert!(is_valid_key_secret(&paired, true));
        assert!(!is_valid_key_secret(&entropy, true));
        assert!(!is_valid_key_secret(&earlier_paired, true));
        assert!(is_valid_key_secret(&entropy, false));
        assert!(!is_valid_key_secret(&owner, false));
        assert!(!is_valid_key_secret(&paired, false));
        assert!(!is_valid_key_secret(&earlier_paired, false));
        assert!(is_superseded_relay_secret(&entropy));
        assert!(is_superseded_relay_secret(&earlier_paired));
        assert!(!is_superseded_relay_secret(&owner));
        assert!(!is_superseded_relay_secret(&paired));
        assert!(!is_superseded_relay_secret(&[5u8; 31]));
        assert!(decode_sync_keys(&earlier_paired, true).is_none());
        assert!(decode_sync_keys(&entropy, true).is_none());
        assert_eq!(
            decode_sync_keys(&entropy, false).unwrap().chain_tag(),
            SyncKeys::new(&entropy).chain_tag()
        );
        assert_eq!(phrase_secret(&entropy, false).encode().as_slice(), &entropy);
        let state = KeyState::default();
        state.set(Some(&earlier_paired));
        assert!(state.keys().is_none());
        assert!(state.relay_sync_root().is_none());
        state.set(Some(&entropy));
        assert!(state.relay_sync_root().is_none());
        assert!(state.words().is_some());
        assert!(state.phrase_availability().is_available());
    }

    #[test]
    fn a_key_file_over_its_cap_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileKeyStore::new(dir.path());
        crate::sparse_files::grow(
            &std::fs::File::create(dir.path().join("sync-key-device")).unwrap(),
            1 << 40,
        )
        .unwrap();
        assert!(store.load("device").is_none());
        std::fs::write(dir.path().join("sync-key-device"), [7u8; 32]).unwrap();
        assert_eq!(store.load("device").unwrap().as_slice(), &[7u8; 32]);
    }
}
