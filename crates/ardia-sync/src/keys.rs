use std::io::Write;
use std::path::{Path, PathBuf};

use ardia_state::sync_engine::sync_core::SyncKeys;
use parking_lot::Mutex;
use zeroize::Zeroizing;

pub const KEYCHAIN_SERVICE: &str = "Ardia Sync Key";
pub const ENTROPY_BYTES: usize = 32;
pub const RELAY_OWNER_RECORD_MAGIC: &[u8; 4] = b"RCV2";
pub const RELAY_PAIRED_RECORD_MAGIC: &[u8; 4] = b"CDK2";
pub const SUPERSEDED_PAIRED_RECORD_MAGIC: &[u8; 4] = b"CDK1";
pub const MAX_KEY_FILE: u64 = 64 * 1024;

pub enum KeySecret {
    Folder(Zeroizing<[u8; ENTROPY_BYTES]>),
    RelayOwner(Zeroizing<[u8; ENTROPY_BYTES]>),
    RelayPaired(Zeroizing<[u8; ENTROPY_BYTES]>),
}

fn fixed(bytes: &[u8]) -> Option<Zeroizing<[u8; ENTROPY_BYTES]>> {
    <[u8; ENTROPY_BYTES]>::try_from(bytes)
        .ok()
        .map(Zeroizing::new)
}

fn record(magic: [u8; 4], key: &[u8; ENTROPY_BYTES]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(magic.len() + ENTROPY_BYTES));
    out.extend_from_slice(&magic);
    out.extend_from_slice(key);
    out
}

impl KeySecret {
    pub fn parse(bytes: &[u8]) -> Option<KeySecret> {
        if let Some(entropy) = fixed(bytes) {
            return Some(KeySecret::Folder(entropy));
        }
        let (magic, key) = bytes.split_at_checked(RELAY_OWNER_RECORD_MAGIC.len())?;
        let key = fixed(key)?;
        match magic {
            m if m == RELAY_OWNER_RECORD_MAGIC => Some(KeySecret::RelayOwner(key)),
            m if m == RELAY_PAIRED_RECORD_MAGIC => Some(KeySecret::RelayPaired(key)),
            _ => None,
        }
    }

    pub fn parse_for(bytes: &[u8], relay: bool) -> Option<KeySecret> {
        KeySecret::parse(bytes).filter(|secret| secret.is_relay() == relay)
    }

    pub fn is_relay(&self) -> bool {
        !matches!(self, KeySecret::Folder(_))
    }

    pub fn encode(&self) -> Zeroizing<Vec<u8>> {
        match self {
            KeySecret::Folder(entropy) => Zeroizing::new(entropy.to_vec()),
            KeySecret::RelayOwner(entropy) => record(*RELAY_OWNER_RECORD_MAGIC, entropy),
            KeySecret::RelayPaired(root) => record(*RELAY_PAIRED_RECORD_MAGIC, root),
        }
    }

    pub fn recovery_entropy(&self) -> Option<&[u8; ENTROPY_BYTES]> {
        match self {
            KeySecret::Folder(entropy) | KeySecret::RelayOwner(entropy) => Some(&**entropy),
            KeySecret::RelayPaired(_) => None,
        }
    }

    pub fn relay_sync_root(&self) -> Option<Zeroizing<[u8; ENTROPY_BYTES]>> {
        match self {
            KeySecret::Folder(_) => None,
            KeySecret::RelayOwner(entropy) => Some(SyncKeys::derive_relay_sync_root(&entropy[..])),
            KeySecret::RelayPaired(root) => Some(Zeroizing::new(**root)),
        }
    }

    pub fn sync_keys(&self) -> SyncKeys {
        match self {
            KeySecret::Folder(entropy) => SyncKeys::new(&entropy[..]),
            KeySecret::RelayOwner(entropy) => SyncKeys::for_relay(&entropy[..]),
            KeySecret::RelayPaired(root) => SyncKeys::from_relay_sync_root(root),
        }
    }
}

pub fn phrase_secret(entropy: &[u8; ENTROPY_BYTES], relay: bool) -> KeySecret {
    let held = Zeroizing::new(*entropy);
    if relay {
        KeySecret::RelayOwner(held)
    } else {
        KeySecret::Folder(held)
    }
}

pub fn decode_sync_keys(bytes: &[u8], relay: bool) -> Option<std::sync::Arc<SyncKeys>> {
    KeySecret::parse_for(bytes, relay).map(|secret| std::sync::Arc::new(secret.sync_keys()))
}

pub fn is_valid_key_secret(bytes: &[u8], relay: bool) -> bool {
    KeySecret::parse_for(bytes, relay).is_some()
}

pub fn is_superseded_relay_secret(bytes: &[u8]) -> bool {
    bytes.len() == ENTROPY_BYTES
        || (bytes.len() == SUPERSEDED_PAIRED_RECORD_MAGIC.len() + ENTROPY_BYTES
            && bytes.starts_with(SUPERSEDED_PAIRED_RECORD_MAGIC))
}

pub fn plain_account(account: &str) -> bool {
    !account.is_empty()
        && account.len() <= 128
        && account
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn hex_encode(bytes: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(bytes.len() * 2));
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
}

pub fn hex_decode(text: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if !text.len().is_multiple_of(2) || text.len() > 2 * MAX_KEY_FILE as usize {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Zeroizing::new(Vec::with_capacity(text.len() / 2));
    for [high, low] in text.as_chunks::<2>().0 {
        out.push(digit(*high)? << 4 | digit(*low)?);
    }
    Some(out)
}

pub trait KeyStore: Send + Sync {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>>;
    fn load_checked(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        Ok(self.load(account))
    }
    fn save(&self, secret: &[u8], account: &str) -> bool;
    fn delete(&self, account: &str);
}

pub struct FileKeyStore {
    directory: PathBuf,
}

impl FileKeyStore {
    pub fn new(directory: &Path) -> Self {
        FileKeyStore {
            directory: directory.to_path_buf(),
        }
    }

    fn path(&self, account: &str) -> Option<PathBuf> {
        plain_account(account).then(|| self.directory.join(format!("sync-key-{account}")))
    }
}

impl KeyStore for FileKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        crate::store::durable::read_capped(&self.path(account)?, MAX_KEY_FILE)
            .ok()
            .flatten()
            .map(Zeroizing::new)
    }

    fn load_checked(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let path = self
            .path(account)
            .ok_or_else(|| "invalid sync key account".to_owned())?;
        crate::store::durable::read_capped(&path, MAX_KEY_FILE)
            .map(|found| found.map(Zeroizing::new))
            .map_err(|problem| problem.to_string())
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        let Some(target) = self.path(account) else {
            return false;
        };
        if std::fs::create_dir_all(&self.directory).is_err() {
            return false;
        }
        let staging = self
            .directory
            .join(format!(".sync-key-{}", uuid::Uuid::new_v4()));
        let written = (|| -> std::io::Result<()> {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options
                    .mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            }
            let mut file = options.open(&staging)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(secret)?;
            file.sync_all()?;
            std::fs::rename(&staging, &target)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&staging);
            return false;
        }
        true
    }

    fn delete(&self, account: &str) {
        if let Some(path) = self.path(account) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[derive(Default)]
struct Held {
    entropy: Option<Zeroizing<[u8; ENTROPY_BYTES]>>,
    relay_sync_root: Option<Zeroizing<[u8; ENTROPY_BYTES]>>,
    keys: Option<std::sync::Arc<SyncKeys>>,
    local_unreadable: bool,
}

#[derive(Default)]
pub struct KeyState {
    held: Mutex<Held>,
}

impl KeyState {
    pub fn set(&self, secret: Option<&[u8]>) {
        let mut held = self.held.lock();
        held.local_unreadable = false;
        let Some(parsed) = secret.and_then(KeySecret::parse) else {
            held.entropy = None;
            held.relay_sync_root = None;
            held.keys = None;
            return;
        };
        held.keys = Some(std::sync::Arc::new(parsed.sync_keys()));
        held.relay_sync_root = parsed.relay_sync_root();
        held.entropy = parsed
            .recovery_entropy()
            .map(|entropy| Zeroizing::new(*entropy));
    }

    pub fn relay_sync_root(&self) -> Option<Zeroizing<[u8; ENTROPY_BYTES]>> {
        self.held
            .lock()
            .relay_sync_root
            .as_ref()
            .map(|root| Zeroizing::new(**root))
    }

    pub fn keys(&self) -> Option<std::sync::Arc<SyncKeys>> {
        self.held.lock().keys.clone()
    }

    pub fn phrase_availability(&self) -> ardia_state::sync_api::PhraseAvailability {
        let held = self.held.lock();
        if held.relay_sync_root.is_some() && held.entropy.is_none() {
            ardia_state::sync_api::PhraseAvailability::PairedWithoutPhrase
        } else {
            ardia_state::sync_api::PhraseAvailability::Available
        }
    }

    pub fn words(&self) -> Option<Vec<String>> {
        let held = self.held.lock();
        let entropy = held.entropy.as_ref()?;
        Some(
            ardia_state::sync_engine::sync_core::phrase::words(entropy)
                .iter()
                .map(|w| (*w).to_owned())
                .collect(),
        )
    }

    pub fn mark_local_unreadable(&self) {
        self.held.lock().local_unreadable = true;
    }

    pub fn local_unreadable(&self) -> bool {
        self.held.lock().local_unreadable
    }
}
