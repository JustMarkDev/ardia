use crate::error::{PhraseProblem, SyncError};
use ardia_sync_core::phrase::{self, ENTROPY_BYTES};
use zeroize::Zeroizing;

pub use ardia_sync_core::{LOCAL_SCOPE_TAG, TAG_LENGTH, is_tag};

pub type Entropy = Zeroizing<[u8; ENTROPY_BYTES]>;

pub fn generate_entropy() -> Result<Entropy, SyncError> {
    Ok(phrase::generate_entropy()?)
}

pub fn phrase_of(entropy: &[u8]) -> Result<Zeroizing<String>, SyncError> {
    let entropy: &[u8; ENTROPY_BYTES] = entropy.try_into().map_err(|_| SyncError::Keys)?;
    Ok(phrase::phrase(entropy))
}

pub fn entropy_of(text: &str) -> Result<Entropy, PhraseProblem> {
    Ok(phrase::entropy(text)?)
}

pub fn new_device_id() -> Result<String, SyncError> {
    Ok(ardia_sync_core::new_file_id()?)
}

pub struct SyncKeys {
    inner: ardia_sync_core::SyncKeys,
}

impl std::fmt::Debug for SyncKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncKeys")
            .field("chain_tag", &self.inner.chain_tag())
            .finish_non_exhaustive()
    }
}

impl SyncKeys {
    pub fn from_entropy(entropy: &[u8]) -> Result<SyncKeys, SyncError> {
        if entropy.len() != ENTROPY_BYTES {
            return Err(SyncError::Keys);
        }
        Ok(SyncKeys {
            inner: ardia_sync_core::SyncKeys::new(entropy),
        })
    }

    pub fn from_phrase(text: &str) -> Result<SyncKeys, SyncError> {
        let entropy = entropy_of(text)?;
        SyncKeys::from_entropy(entropy.as_slice())
    }

    pub fn chain_tag(&self) -> &str {
        self.inner.chain_tag()
    }

    pub fn scope_tag(&self, scope: &str) -> String {
        self.inner.scope_tag(scope)
    }

    pub fn seal(
        &self,
        payload: &[u8],
        scope_tag: &str,
        file_id: &str,
    ) -> Result<Vec<u8>, SyncError> {
        Ok(self.inner.seal(payload, scope_tag, file_id)?)
    }

    pub fn open(
        &self,
        file: &[u8],
        scope_tag: &str,
        file_id: &str,
    ) -> Result<Zeroizing<Vec<u8>>, SyncError> {
        Ok(self.inner.open(file, scope_tag, file_id)?)
    }

    pub fn seal_password(
        &self,
        password: &str,
        origin: &str,
        username: &str,
    ) -> Result<String, SyncError> {
        Ok(self.inner.seal_password(password, origin, username)?)
    }

    pub fn open_password(
        &self,
        sealed: &str,
        origin: &str,
        username: &str,
    ) -> Result<Zeroizing<String>, SyncError> {
        Ok(self.inner.open_password(sealed, origin, username)?)
    }
}
