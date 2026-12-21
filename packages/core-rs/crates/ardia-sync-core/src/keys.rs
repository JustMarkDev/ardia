use ardia_crypto::{Backend, Crypto, Wiping, KEY_BYTES};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use std::marker::PhantomData;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::base32::base32_encode;
use crate::Error;

pub const MAGIC: &[u8; 4] = b"NNS1";
pub const SALT: &[u8] = b"netnyahoo-sync/v1";
pub const PADDING: usize = 1024;
pub const PASSWORD_PADDING: usize = 32;
pub const PASSWORD_VERSION: u8 = 1;
pub const NONCE_BYTES: usize = ardia_crypto::NONCE_BYTES;
pub const TAG_BYTES: usize = ardia_crypto::TAG_BYTES;
pub const LOCAL_SCOPE_TAG: &str = "local";
pub const MATERIAL_BYTES: usize = 2 * KEY_BYTES;

const LENGTH_BYTES: usize = 4;

const BYTE_ORDER_MARK: &str = "\u{feff}";

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct SyncKeysWith<C: Crypto> {
    file_key: [u8; KEY_BYTES],
    name_key: [u8; KEY_BYTES],
    passwords: Option<PasswordKeys>,
    #[zeroize(skip)]
    chain_tag: String,
    #[zeroize(skip)]
    crypto: PhantomData<fn() -> C>,
}

#[derive(Zeroize, ZeroizeOnDrop)]
struct PasswordKeys {
    key: [u8; KEY_BYTES],
    nonce_key: [u8; KEY_BYTES],
}

pub type SyncKeys = SyncKeysWith<Backend>;

fn derive<C: Crypto>(entropy: &[u8], info: &str) -> [u8; KEY_BYTES] {
    let mut key = [0u8; KEY_BYTES];
    C::hkdf_sha256(entropy, SALT, info.as_bytes(), &mut key).expect("32 bytes is a valid HKDF-SHA256 length");
    key
}

fn length_prefix(length: usize) -> Result<[u8; LENGTH_BYTES], Error> {
    u32::try_from(length).map(u32::to_be_bytes).map_err(|_| Error::Format)
}

fn framed(payload: &[u8], block: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    let header = length_prefix(payload.len())?;
    let length = LENGTH_BYTES + payload.len();
    let padded = length + (block - length % block) % block;
    let mut plain = Zeroizing::new(Vec::with_capacity(padded));
    plain.extend_from_slice(&header);
    plain.extend_from_slice(payload);
    plain.resize(padded, 0);
    Ok(plain)
}

fn unframed(plain: &[u8]) -> Result<&[u8], Error> {
    if plain.len() < LENGTH_BYTES {
        return Err(Error::Format);
    }
    let length = u32::from_be_bytes([plain[0], plain[1], plain[2], plain[3]]) as usize;
    if length > plain.len() - LENGTH_BYTES {
        return Err(Error::Format);
    }
    Ok(&plain[LENGTH_BYTES..LENGTH_BYTES + length])
}

fn split_box(body: &[u8]) -> ([u8; NONCE_BYTES], &[u8]) {
    let mut nonce = [0u8; NONCE_BYTES];
    nonce.copy_from_slice(&body[..NONCE_BYTES]);
    (nonce, &body[NONCE_BYTES..])
}

pub fn new_file_id() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    Backend::fill_random(&mut bytes).map_err(|_| Error::Random)?;
    Ok(base32_encode(&bytes))
}

impl<C: Crypto> SyncKeysWith<C> {
    pub fn new(entropy: &[u8]) -> Self {
        let name_key = derive::<C>(entropy, "name-key");
        let chain_tag = Self::tag_with(&name_key, "chain");
        SyncKeysWith {
            file_key: derive::<C>(entropy, "file-key"),
            name_key,
            passwords: Some(PasswordKeys {
                key: derive::<C>(entropy, "password-key"),
                nonce_key: derive::<C>(entropy, "password-nonce-key"),
            }),
            chain_tag,
            crypto: PhantomData,
        }
    }

    #[must_use]
    pub fn from_material(material: &[u8; MATERIAL_BYTES]) -> Self {
        let mut file_key = [0u8; KEY_BYTES];
        let mut name_key = [0u8; KEY_BYTES];
        file_key.copy_from_slice(&material[..KEY_BYTES]);
        name_key.copy_from_slice(&material[KEY_BYTES..]);
        let chain_tag = Self::tag_with(&name_key, "chain");
        SyncKeysWith {
            file_key,
            name_key,
            passwords: None,
            chain_tag,
            crypto: PhantomData,
        }
    }

    #[must_use]
    pub fn material(&self) -> Zeroizing<[u8; MATERIAL_BYTES]> {
        let mut material = Zeroizing::new([0u8; MATERIAL_BYTES]);
        material[..KEY_BYTES].copy_from_slice(&self.file_key);
        material[KEY_BYTES..].copy_from_slice(&self.name_key);
        material
    }

    #[must_use]
    pub fn opens_passwords(&self) -> bool {
        self.passwords.is_some()
    }

    fn tag_with(name_key: &[u8; KEY_BYTES], label: &str) -> String {
        base32_encode(&C::hmac_sha256(name_key, &[label.as_bytes()])[..16])
    }

    pub fn chain_tag(&self) -> &str {
        &self.chain_tag
    }

    pub fn tag(&self, label: &str) -> String {
        Self::tag_with(&self.name_key, label)
    }

    pub fn scope_tag(&self, scope: &str) -> String {
        self.tag(&format!("scope/{scope}"))
    }

    pub fn associated_data(&self, scope_tag: &str, file_id: &str) -> Vec<u8> {
        let mut aad = Vec::with_capacity(MAGIC.len() + self.chain_tag.len() + scope_tag.len() + file_id.len() + 2);
        aad.extend_from_slice(MAGIC);
        aad.extend_from_slice(self.chain_tag.as_bytes());
        aad.push(b'/');
        aad.extend_from_slice(scope_tag.as_bytes());
        aad.push(b'/');
        aad.extend_from_slice(file_id.as_bytes());
        aad
    }

    pub fn seal(&self, payload: &[u8], scope_tag: &str, file_id: &str) -> Result<Vec<u8>, Error> {
        let mut nonce = [0u8; NONCE_BYTES];
        C::fill_random(&mut nonce).map_err(|_| Error::Random)?;
        let header = length_prefix(payload.len())?;
        let length = LENGTH_BYTES.checked_add(payload.len()).ok_or(Error::Format)?;
        let padded = length
            .checked_add((PADDING - length % PADDING) % PADDING)
            .ok_or(Error::Format)?;
        let start = MAGIC.len() + NONCE_BYTES;
        let body_end = start.checked_add(padded).ok_or(Error::Format)?;
        let total = body_end.checked_add(TAG_BYTES).ok_or(Error::Format)?;
        let mut raw = Vec::new();
        raw.try_reserve_exact(total).map_err(|_| Error::Format)?;
        let mut file = Zeroizing::new(raw);
        file.extend_from_slice(MAGIC);
        file.extend_from_slice(&nonce);
        file.extend_from_slice(&header);
        file.extend_from_slice(payload);
        file.resize(body_end, 0);
        C::aes256gcm_seal_in_place(
            &self.file_key,
            &nonce,
            &self.associated_data(scope_tag, file_id),
            &mut file,
            start,
        )
        .map_err(|_| Error::Format)?;
        Ok(std::mem::take(&mut *file))
    }

    pub fn open(&self, file: &[u8], scope_tag: &str, file_id: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
        if file.len() < MAGIC.len() + NONCE_BYTES + TAG_BYTES + LENGTH_BYTES || &file[..MAGIC.len()] != MAGIC {
            return Err(Error::Format);
        }
        let (nonce, sealed) = split_box(&file[MAGIC.len()..]);
        let mut plain = Wiping(sealed.to_vec());
        C::aes256gcm_open_in_place(
            &self.file_key,
            &nonce,
            &self.associated_data(scope_tag, file_id),
            &mut plain.0,
        )
        .map_err(|_| Error::Authentication)?;
        Ok(Zeroizing::new(unframed(&plain.0)?.to_vec()))
    }

    pub fn seal_local(&self, payload: &[u8], file_id: &str) -> Result<Vec<u8>, Error> {
        self.seal(payload, LOCAL_SCOPE_TAG, file_id)
    }

    pub fn open_local(&self, file: &[u8], file_id: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
        self.open(file, LOCAL_SCOPE_TAG, file_id)
    }

    pub fn password_associated_data(origin: &str, username: &str) -> Result<Vec<u8>, Error> {
        let header = length_prefix(origin.len())?;
        let mut aad = Vec::with_capacity(MAGIC.len() + 9 + LENGTH_BYTES + origin.len() + username.len());
        aad.extend_from_slice(MAGIC);
        aad.extend_from_slice(b"password/");
        aad.extend_from_slice(&header);
        aad.extend_from_slice(origin.as_bytes());
        aad.extend_from_slice(username.as_bytes());
        Ok(aad)
    }

    pub fn seal_password(&self, password: &str, origin: &str, username: &str) -> Result<String, Error> {
        let keys = self.passwords.as_ref().ok_or(Error::Authentication)?;
        let plain = framed(password.as_bytes(), PASSWORD_PADDING)?;
        let aad = Self::password_associated_data(origin, username)?;
        let aad_length = length_prefix(aad.len())?;
        let synthetic = C::hmac_sha256(&keys.nonce_key, &[&aad_length, &aad, &plain]);
        let mut nonce = [0u8; NONCE_BYTES];
        nonce.copy_from_slice(&synthetic[..NONCE_BYTES]);
        let sealed = C::aes256gcm_seal(&keys.key, &nonce, &aad, &plain).map_err(|_| Error::Format)?;
        let mut data = Zeroizing::new(Vec::with_capacity(1 + NONCE_BYTES + sealed.len()));
        data.push(PASSWORD_VERSION);
        data.extend_from_slice(&nonce);
        data.extend_from_slice(&sealed);
        Ok(BASE64.encode(data.as_slice()))
    }

    pub fn open_password(&self, sealed: &str, origin: &str, username: &str) -> Result<Zeroizing<String>, Error> {
        let keys = self.passwords.as_ref().ok_or(Error::Authentication)?;
        let data = Zeroizing::new(crate::foundation_base64::decode(sealed).ok_or(Error::Format)?);
        if data.len() < 1 + NONCE_BYTES + TAG_BYTES + LENGTH_BYTES || data[0] != PASSWORD_VERSION {
            return Err(Error::Format);
        }
        let (nonce, body) = split_box(&data[1..]);
        let aad = Self::password_associated_data(origin, username)?;
        let plain = C::aes256gcm_open(&keys.key, &nonce, &aad, body).map_err(|_| Error::Authentication)?;
        let password = std::str::from_utf8(unframed(&plain)?).map_err(|_| Error::Format)?;
        Ok(Zeroizing::new(
            password.strip_prefix(BYTE_ORDER_MARK).unwrap_or(password).to_owned(),
        ))
    }
}

#[cfg(kani)]
#[path = "proofs/keys.rs"]
mod proofs;
