use super::*;
use ardia_crypto::proofs::Envelope;

#[kani::proof]
#[kani::unwind(2)]
fn prefix_and_padded_lengths() {
    let len: usize = kani::any();
    let Ok(header) = length_prefix(len) else {
        assert!(len > u32::MAX as usize);
        return;
    };
    assert_eq!(u32::from_be_bytes(header) as usize, len);
    let block = if kani::any() { PADDING } else { PASSWORD_PADDING };
    let length = LENGTH_BYTES + len;
    let padded = length + (block - length % block) % block;
    assert_eq!(padded, length.div_ceil(block) * block);
    assert!(MAGIC.len() + NONCE_BYTES + padded + TAG_BYTES <= isize::MAX as usize);
}

#[kani::proof]
#[kani::unwind(9)]
fn arbitrary_frame() {
    let bytes: [u8; 12] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let result = unframed(&bytes[..len]);
    let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
    if len < 4 || size > len - 4 {
        assert_eq!(result, Err(Error::Format));
    } else {
        assert_eq!(result.unwrap(), &bytes[4..][..size]);
    }
}

#[kani::proof]
#[kani::unwind(9)]
fn block_boundary() {
    let bytes: [u8; 5] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let payload = &bytes[..len];
    let plain = framed(payload, 4).unwrap();
    assert_eq!(plain.len(), 4 + len.div_ceil(4) * 4);
    assert_eq!(unframed(&plain).unwrap(), payload);
    assert!(plain[4 + len..].iter().all(|&byte| byte == 0));
    std::mem::forget(plain);
}

fn keys<C: Crypto>() -> SyncKeysWith<C> {
    SyncKeysWith {
        file_key: [0; KEY_BYTES],
        name_key: [0; KEY_BYTES],
        passwords: Some(PasswordKeys {
            key: [0; KEY_BYTES],
            nonce_key: [0; KEY_BYTES],
        }),
        chain_tag: String::from("c"),
        crypto: PhantomData,
    }
}

fn wipe_model(bytes: &mut [u8]) {
    bytes.fill(0);
}

#[kani::proof]
#[kani::stub(ardia_crypto::wipe, wipe_model)]
#[kani::unwind(6)]
fn file_header_errors() {
    let bytes: [u8; 36] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let keys = keys::<Envelope<false, true>>();
    let error = keys.open_local(&bytes[..len], "f").unwrap_err();
    if len == bytes.len() && &bytes[..4] == MAGIC {
        assert_eq!(error, Error::Authentication);
    } else {
        assert_eq!(error, Error::Format);
    }
    std::mem::forget(keys);
}

#[kani::proof]
#[kani::stub(ardia_crypto::wipe, wipe_model)]
#[kani::stub(zeroize::optimization_barrier, ardia_crypto::proofs::barrier)]
#[kani::unwind(8)]
fn open_minimal_file() {
    let keys = keys::<Envelope>();
    let mut file = [0; 39];
    file[..4].copy_from_slice(MAGIC);
    let size = kani::any::<u32>();
    file[16..20].copy_from_slice(&size.to_be_bytes());
    file[20..23].copy_from_slice(&kani::any::<[u8; 3]>());
    let result = keys.open_local(&file, "f");
    if size <= 3 {
        assert_eq!(result.unwrap().as_slice(), &file[20..20 + size as usize]);
    } else {
        assert_eq!(result.unwrap_err(), Error::Format);
    }
    std::mem::forget(keys);
}

#[kani::proof]
#[kani::stub(zeroize::optimization_barrier, ardia_crypto::proofs::barrier)]
#[kani::unwind(6)]
fn file_seal() {
    let keys = keys::<Envelope>();
    let mut bytes = [0; PADDING - 5];
    let pos: usize = kani::any();
    kani::assume(pos < bytes.len());
    bytes[pos] = kani::any();
    let file = keys.seal_local(&bytes, "f").unwrap();
    assert_eq!(file.len(), 16 + PADDING + TAG_BYTES);
    assert_eq!(&file[..4], MAGIC);
    assert_eq!(&file[16..20], &1019u32.to_be_bytes());
    assert_eq!(file[20 + pos], bytes[pos]);
    let i: usize = kani::any();
    kani::assume((4..file.len()).contains(&i));
    match i {
        4..16 => assert_eq!(file[i], 5),
        1039.. => assert_eq!(file[i], if i < 16 + PADDING { 0 } else { 3 }),
        _ => {}
    }
    std::mem::forget(keys);
}

#[kani::proof]
#[kani::unwind(2)]
fn randomness_error() {
    let keys = keys::<Envelope<true>>();
    assert_eq!(keys.seal_local(b"", "f"), Err(Error::Random));
    std::mem::forget(keys);
}

fn decoded_password(text: &str) -> Option<Vec<u8>> {
    let mut bytes = [0u8; 33];
    bytes[0] = text.as_bytes()[0];
    Some(bytes[..text.len() + 31].to_vec())
}

#[kani::proof]
#[kani::stub(crate::foundation_base64::decode, decoded_password)]
#[kani::stub(zeroize::optimization_barrier, ardia_crypto::proofs::barrier)]
#[kani::unwind(35)]
fn password_errors() {
    let keys = keys::<Envelope<false, true>>();
    let input = if kani::any() {
        "\x01"
    } else if kani::any() {
        "\x02x"
    } else {
        "\x01x"
    };
    let error = keys.open_password(input, "o", "u").unwrap_err();
    assert_eq!(
        error,
        if input == "\x01x" {
            Error::Authentication
        } else {
            Error::Format
        }
    );
    std::mem::forget(keys);
}

#[kani::proof]
#[kani::unwind(18)]
fn associated_data_boundaries() {
    let keys = keys::<Envelope>();
    assert_eq!(keys.associated_data("s", "f"), b"NNS1c/s/f");
    let aad = SyncKeysWith::<Envelope>::password_associated_data("é", "u").unwrap();
    assert_eq!(&aad[..13], b"NNS1password/");
    assert_eq!(&aad[13..17], &2u32.to_be_bytes());
    assert_eq!(&aad[17..], "éu".as_bytes());
    std::mem::forget(keys);
}

fn password_body(text: &str) -> Option<Vec<u8>> {
    let mut bytes = [0u8; 37];
    bytes[0] = PASSWORD_VERSION;
    bytes[16] = 4;
    bytes[17..21].copy_from_slice(b"\xef\xbb\xbfX");
    if text.is_empty() {
        bytes[20] = 0xff;
    }
    Some(bytes.to_vec())
}

#[kani::proof]
#[kani::stub(crate::foundation_base64::decode, password_body)]
#[kani::stub(zeroize::optimization_barrier, ardia_crypto::proofs::barrier)]
#[kani::unwind(38)]
fn password_text() {
    let keys = keys::<Envelope>();
    let valid = kani::any();
    let result = keys.open_password(if valid { "x" } else { "" }, "o", "u");
    if valid {
        assert_eq!(result.unwrap().as_str(), "X");
    } else {
        assert_eq!(result.unwrap_err(), Error::Format);
    }
    std::mem::forget(keys);
}

#[kani::proof]
#[kani::unwind(13)]
fn nonce_split() {
    let bytes: [u8; NONCE_BYTES + TAG_BYTES + LENGTH_BYTES] = kani::any();
    let len: usize = kani::any();
    kani::assume((NONCE_BYTES..=bytes.len()).contains(&len));
    let (nonce, sealed) = split_box(&bytes[..len]);
    assert_eq!(nonce, bytes[..NONCE_BYTES]);
    assert_eq!(sealed.len(), len - NONCE_BYTES);
    let i: usize = kani::any();
    if i < sealed.len() {
        assert_eq!(sealed[i], bytes[NONCE_BYTES + i]);
    }
}

#[kani::proof]
#[kani::stub(zeroize::optimization_barrier, ardia_crypto::proofs::barrier)]
#[kani::unwind(33)]
fn password_seal_error() {
    let keys = keys::<Envelope<false, true>>();
    let result = keys.seal_password("abcdefghijklmnopqrstuvwxyz01", "o", "u");
    assert_eq!(result, Err(Error::Format));
    std::mem::forget(keys);
}
