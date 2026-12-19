pub fn without_empty_fragment(rest: &str) -> &str {
    rest.strip_suffix('#')
        .filter(|page| !page.contains('#'))
        .unwrap_or(rest)
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn nonempty_fragments_survive() {
    let bytes = [b'#', kani::any::<u8>(), kani::any::<u8>()];
    kani::assume(bytes[1].is_ascii() && bytes[2].is_ascii());
    check_fragment(bytes);
}

#[cfg(any(kani, test))]
fn check_fragment(bytes: [u8; 3]) {
    let rest = std::str::from_utf8(&bytes).unwrap_or_default();
    assert_eq!(rest.len(), 3);
    assert_eq!(without_empty_fragment(rest), rest);
}

#[test]
fn every_two_byte_ascii_fragment_survives() {
    for a in 0..128 {
        for b in 0..128 {
            check_fragment([b'#', a, b]);
        }
    }
}
