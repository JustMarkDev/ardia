use super::*;
use crate::os_secrets::sealed_folder::{MixingSealer, Sealer};
use crate::platform::sync_key_adoption::{AdoptingKeyStore, SecureKeyStore};
use parking_lot::Mutex;
use zeroize::Zeroizing;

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
