use super::*;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;

fn digit(byte: u8) -> Option<u32> {
    Some(u32::from(match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    }))
}

#[kani::proof]
#[kani::unwind(65)]
fn alphabet() {
    let byte = kani::any();
    assert_eq!(value(byte), digit(byte));
}

fn one_quad(core: &[u8], out: &mut Vec<u8>) -> Option<()> {
    if core.is_empty() {
        return Some(());
    }
    assert_eq!(core.len(), 4);
    let a = digit(core[0])?;
    let b = digit(core[1])?;
    let c = digit(core[2])?;
    let d = digit(core[3])?;
    out.extend_from_slice(&[
        ((a << 2) | (b >> 4)) as u8,
        ((b << 4) | (c >> 2)) as u8,
        ((c << 6) | d) as u8,
    ]);
    Some(())
}

#[kani::proof]
#[kani::stub(value, digit)]
#[kani::unwind(5)]
fn quad_equivalence() {
    let bytes: [u8; 4] = kani::any();
    let mut actual = Vec::with_capacity(5);
    let mut expected = Vec::with_capacity(5);
    assert_eq!(quads(&[], &mut actual), one_quad(&[], &mut expected));
    assert_eq!(quads(&bytes, &mut actual), one_quad(&bytes, &mut expected));
    assert_eq!(actual, expected);
}

#[kani::proof]
#[kani::stub(value, digit)]
#[kani::stub(quads, one_quad)]
#[kani::unwind(5)]
fn canonical_round_trip() {
    let bytes: [u8; 3] = kani::any();
    assert_eq!(decode(&STANDARD.encode(bytes)).unwrap(), bytes);
}

#[kani::proof]
#[kani::stub(value, digit)]
#[kani::stub(quads, one_quad)]
#[kani::unwind(5)]
fn canonical_double_padding() {
    let bytes: [u8; 1] = kani::any();
    assert_eq!(decode(&STANDARD.encode([])).unwrap(), []);
    assert_eq!(decode(&STANDARD.encode(bytes)).unwrap(), bytes);
}

#[kani::proof]
#[kani::stub(value, digit)]
#[kani::stub(quads, one_quad)]
#[kani::unwind(5)]
fn canonical_single_padding() {
    let bytes: [u8; 2] = kani::any();
    assert_eq!(decode(&STANDARD.encode(bytes)).unwrap(), bytes);
}

#[kani::proof]
#[kani::stub(value, digit)]
#[kani::stub(quads, one_quad)]
#[kani::unwind(5)]
fn arbitrary_quad() {
    let bytes: [u8; 4] = kani::any();
    if let Ok(text) = std::str::from_utf8(&bytes) {
        if let Some(decoded) = decode(text) {
            assert!(decoded.len() <= 3);
        }
    }
}

#[kani::proof]
#[kani::stub(value, digit)]
#[kani::unwind(10)]
fn foundation_padding() {
    assert_eq!(decode("====").unwrap(), [0]);
    assert_eq!(decode("AAAA====").unwrap(), [0; 3]);
    assert_eq!(decode("AA=B=").unwrap(), [0, 1]);
    assert_eq!(decode("AA=B=C"), None);
}

#[kani::proof]
#[kani::stub(value, digit)]
#[kani::stub(quads, one_quad)]
#[kani::unwind(4)]
fn arbitrary_tail() {
    let bytes: [u8; 3] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    if let Ok(text) = std::str::from_utf8(&bytes[..len]) {
        assert_eq!(decode(text), text.is_empty().then(Vec::new));
    }
}
