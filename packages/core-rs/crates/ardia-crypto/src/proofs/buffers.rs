use super::*;

const KEY: &[u8; KEY_BYTES] = &[0; KEY_BYTES];
const NONCE: &[u8; NONCE_BYTES] = &[0; NONCE_BYTES];

#[kani::proof]
#[kani::unwind(2)]
fn short_tag_rejected() {
    let bytes: [u8; TAG_BYTES] = kani::any();
    let len: usize = kani::any();
    kani::assume(len < TAG_BYTES);
    let mut buffer = bytes[..len].to_vec();
    assert_eq!(
        RustCrypto::aes256gcm_open_in_place(KEY, NONCE, b"", &mut buffer),
        Err(CryptoError::Authentication)
    );
    assert_eq!(buffer.len(), len);
    let i: usize = kani::any();
    if i < len {
        assert_eq!(buffer[i], bytes[i]);
    }
}

#[kani::proof]
#[kani::stub(zeroize::optimization_barrier, barrier)]
#[kani::unwind(8)]
fn prefix_and_body_round_trip() {
    let bytes: [u8; 6] = kani::any();
    let start = 2;
    let mut buffer = bytes.to_vec();
    Envelope::<false>::aes256gcm_seal_in_place(KEY, NONCE, b"", &mut buffer, start).unwrap();
    assert_eq!(&buffer[..start], &bytes[..start]);
    assert_eq!(buffer.len(), bytes.len() + TAG_BYTES);
    let mut body = buffer[start..].to_vec();
    Envelope::<false>::aes256gcm_open_in_place(KEY, NONCE, b"", &mut body).unwrap();
    assert_eq!(body, bytes[start..]);
}

#[kani::proof]
#[kani::unwind(8)]
fn errors_preserve_buffer() {
    type Failing = Envelope<false, true>;
    let bytes: [u8; 6] = kani::any();
    let start: usize = kani::any();
    kani::assume(start <= bytes.len());
    let mut buffer = bytes.to_vec();
    assert_eq!(
        Failing::aes256gcm_seal_in_place(KEY, NONCE, b"", &mut buffer, start),
        Err(CryptoError::Length)
    );
    assert_eq!(buffer, bytes);
    assert_eq!(
        Failing::aes256gcm_open_in_place(KEY, NONCE, b"", &mut buffer),
        Err(CryptoError::Authentication)
    );
    assert_eq!(buffer, bytes);
}

#[kani::proof]
#[kani::unwind(2)]
fn seal_start_past_end() {
    let bytes: [u8; TAG_BYTES] = kani::any();
    let mut buffer = bytes.to_vec();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    buffer.truncate(len);
    let start: usize = kani::any();
    kani::assume(start > len);
    let result = if kani::any() {
        Envelope::<false>::aes256gcm_seal_in_place(KEY, NONCE, b"", &mut buffer, start)
    } else {
        RustCrypto::aes256gcm_seal_in_place(KEY, NONCE, b"", &mut buffer, start)
    };
    assert_eq!(result, Err(CryptoError::Length));
    assert_eq!(buffer.len(), len);
    let i: usize = kani::any();
    if i < len {
        assert_eq!(buffer[i], bytes[i]);
    }
}

#[kani::proof]
#[kani::unwind(17)]
fn split_tag_preserves_body_and_tag() {
    let mut bytes: [u8; TAG_BYTES + 4] = kani::any();
    let original = bytes;
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    match crate::rustcrypto::split_tag(&mut bytes[..len]) {
        Ok((body, tag)) => {
            assert_eq!(body.len() + TAG_BYTES, len);
            assert_eq!(body, &original[..body.len()]);
            assert_eq!(tag, &original[body.len()..len]);
        }
        Err(error) => {
            assert_eq!(error, CryptoError::Authentication);
            assert!(len < TAG_BYTES);
        }
    }
}
