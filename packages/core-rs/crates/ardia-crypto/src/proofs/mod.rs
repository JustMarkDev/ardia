use super::*;

pub struct Envelope<const FAIL_RANDOM: bool = false, const FAIL_AEAD: bool = false>;

impl<const FAIL_RANDOM: bool, const FAIL_AEAD: bool> Crypto for Envelope<FAIL_RANDOM, FAIL_AEAD> {
    fn sha256(_: &[u8]) -> [u8; DIGEST_BYTES] {
        unreachable!()
    }

    fn hmac_sha256(_: &[u8], _: &[&[u8]]) -> [u8; DIGEST_BYTES] {
        [7; DIGEST_BYTES]
    }

    fn hkdf_sha256(_: &[u8], _: &[u8], _: &[u8], out: &mut [u8]) -> Result<(), CryptoError> {
        assert_eq!(out.len(), KEY_BYTES);
        out.fill(1);
        Ok(())
    }

    fn aes256gcm_seal(
        _: &[u8; KEY_BYTES],
        _: &[u8; NONCE_BYTES],
        _: &[u8],
        plain: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        if FAIL_AEAD {
            return Err(CryptoError::Length);
        }
        let mut sealed = plain.to_vec();
        sealed.extend_from_slice(&[3; TAG_BYTES]);
        Ok(sealed)
    }

    fn aes256gcm_open(
        _: &[u8; KEY_BYTES],
        _: &[u8; NONCE_BYTES],
        _: &[u8],
        sealed: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        if FAIL_AEAD {
            return Err(CryptoError::Authentication);
        }
        let end = sealed.len().checked_sub(TAG_BYTES).ok_or(CryptoError::Authentication)?;
        Ok(Zeroizing::new(sealed[..end].to_vec()))
    }

    fn fill_random(out: &mut [u8]) -> Result<(), CryptoError> {
        if FAIL_RANDOM {
            return Err(CryptoError::Random);
        }
        out.fill(5);
        Ok(())
    }

    #[cfg(feature = "ed25519")]
    fn ed25519_verify(_: &[u8; 32], _: &[u8], _: &[u8; 64]) -> bool {
        unreachable!()
    }
}

pub fn barrier<T: ?Sized>(_: &T) {}

mod buffers;
