use super::*;

#[kani::proof]
#[kani::unwind(2)]
fn lowercase_ranges() {
    let i: usize = kani::any();
    kani::assume(i < LOWERCASE_LETTERS.len());
    let (first, last) = LOWERCASE_LETTERS[i];
    assert!(first <= last && last <= char::MAX as u32);
    if i > 0 {
        assert!(LOWERCASE_LETTERS[i - 1].1 + 1 < first);
    }
}

#[kani::proof]
#[kani::unwind(12)]
fn ascii_letters() {
    let byte: u8 = kani::any();
    kani::assume(byte.is_ascii());
    assert_eq!(is_lowercase_letter(char::from(byte)), byte.is_ascii_lowercase());
}

#[kani::proof]
#[kani::unwind(12)]
fn word_bits() {
    let stream: [u8; ENTROPY_BYTES + 1] = kani::any();
    let word: usize = kani::any();
    kani::assume(word < WORD_COUNT);
    let mut index = 0;
    for offset in 0..BITS_PER_WORD {
        let at = word * BITS_PER_WORD + offset;
        index = (index << 1) | bit(&stream, at);
    }
    assert!(index < ENGLISH.len());
    let offset: usize = kani::any();
    kani::assume(offset < BITS_PER_WORD);
    let at = word * BITS_PER_WORD + offset;
    let expected = usize::from((stream[at / 8] >> (7 - (at % 8))) & 1);
    assert_eq!((index >> (BITS_PER_WORD - 1 - offset)) & 1, expected);
    assert_eq!(WORD_COUNT * BITS_PER_WORD, stream.len() * 8);
}

#[kani::proof]
#[kani::unwind(14)]
fn wordlist_edges() {
    assert_eq!(index_of("aban"), Some(0));
    assert_eq!(index_of("aba"), None);
    assert_eq!(index_of("zoo"), Some(ENGLISH.len() - 1));
    assert_eq!(index_of("zzzz"), None);
}

fn ascii_lowercase(c: char) -> bool {
    assert!(c.is_ascii());
    c.is_ascii_lowercase()
}

#[kani::proof]
#[kani::stub(is_lowercase_letter, ascii_lowercase)]
#[kani::stub(zeroize::optimization_barrier, ardia_crypto::proofs::barrier)]
#[kani::unwind(3)]
fn normalized_tokens() {
    let words = tokens("A");
    assert_eq!(words.len(), 1);
    assert_eq!(words[0].as_str(), "a");
    std::mem::forget(words);
}

const fn word_prefixes() -> [u32; ENGLISH.len()] {
    let mut prefixes = [0; ENGLISH.len()];
    let mut i = 0;
    while i < ENGLISH.len() {
        let word = ENGLISH[i].as_bytes();
        let mut prefix = [0; PREFIX_LETTERS];
        let mut j = 0;
        while j < word.len() {
            assert!(word[j].is_ascii_lowercase());
            if j < PREFIX_LETTERS {
                prefix[j] = word[j];
            }
            j += 1;
        }
        prefixes[i] = u32::from_be_bytes(prefix);
        i += 1;
    }
    prefixes
}

#[kani::proof]
#[kani::unwind(2)]
fn sorted_unique_prefixes() {
    const PREFIXES: [u32; ENGLISH.len()] = word_prefixes();
    let i: usize = kani::any();
    kani::assume(i < ENGLISH.len());
    assert_ne!(PREFIXES[i], 0);
    if i > 0 {
        assert!(PREFIXES[i - 1] < PREFIXES[i]);
    }
}
