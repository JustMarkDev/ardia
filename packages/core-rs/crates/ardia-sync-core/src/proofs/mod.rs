use crate::{base32_encode, is_tag, vault, TAG_LENGTH};

fn decode_digit(byte: u8) -> u8 {
    match byte {
        b'a'..=b'z' => byte - b'a',
        b'2'..=b'7' => byte - b'2' + 26,
        _ => unreachable!(),
    }
}

fn round_trip(bytes: &[u8]) {
    let text = base32_encode(bytes);
    assert_eq!(text.len(), (bytes.len() * 8).div_ceil(5));
    let bit: usize = kani::any();
    if bit < text.len() * 5 {
        let digit = decode_digit(text.as_bytes()[bit / 5]);
        let decoded = (digit >> (4 - bit % 5)) & 1;
        if bit < bytes.len() * 8 {
            assert_eq!(decoded, (bytes[bit / 8] >> (7 - bit % 8)) & 1);
        } else {
            assert_eq!(decoded, 0);
        }
    }
}

fn push_ascii(text: &mut String, digit: char) {
    assert!(digit.is_ascii());
    assert!(text.len() < text.capacity());
    text.push_str(&digit.encode_utf8(&mut [0; 4])[..1]);
}

#[kani::proof]
#[kani::stub(std::string::String::push, push_ascii)]
#[kani::unwind(3)]
fn base32_short() {
    let bytes: [u8; 2] = kani::any();
    round_trip(&[]);
    round_trip(&bytes[..1]);
    round_trip(&bytes);
}

#[kani::proof]
#[kani::stub(std::string::String::push, push_ascii)]
#[kani::unwind(4)]
fn base32_three() {
    round_trip(&kani::any::<[u8; 3]>());
}

#[kani::proof]
#[kani::stub(std::string::String::push, push_ascii)]
#[kani::unwind(5)]
fn base32_four() {
    round_trip(&kani::any::<[u8; 4]>());
}

#[kani::proof]
#[kani::stub(std::string::String::push, push_ascii)]
#[kani::unwind(6)]
fn base32_block() {
    round_trip(&kani::any::<[u8; 5]>());
}

const TAG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaa";

#[kani::proof]
#[kani::unwind(28)]
fn tag_length() {
    assert_eq!(TAG.len(), TAG_LENGTH);
    assert!(is_tag(TAG));
    assert!(!is_tag(&TAG[..25]));
    assert!(!is_tag("aaaaaaaaaaaaaaaaaaaaaaaaaaa"));
}

fn fixture_tag(id: &str) -> bool {
    id == TAG
}

#[kani::proof]
#[kani::stub(crate::base32::is_tag, fixture_tag)]
#[kani::unwind(27)]
fn vault_names() {
    assert_eq!(
        vault::classify("aaaaaaaaaaaaaaaaaaaaaaaaaa.nns"),
        vault::Name::File(TAG.to_owned())
    );
    assert_eq!(
        vault::classify(".aaaaaaaaaaaaaaaaaaaaaaaaaa.nns.icloud"),
        vault::Name::Pending(TAG.to_owned())
    );
    assert_eq!(vault::classify(".abc.nns.icloud"), vault::Name::Other);
    assert_eq!(
        vault::classify("aaaaaaaaaaaaaaaaaaaaaaaaaa.nns.icloud"),
        vault::Name::Other
    );
}
