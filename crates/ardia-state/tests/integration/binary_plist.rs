use ardia_state::plist::{Plist, parse_binary};

fn bplist(objects: &[Vec<u8>], top: u64, table_at: Option<u64>) -> Vec<u8> {
    let mut bytes = b"bplist00".to_vec();
    let mut offsets = Vec::new();
    for object in objects {
        offsets.push(bytes.len() as u16);
        bytes.extend_from_slice(object);
    }
    let table = bytes.len() as u64;
    for offset in &offsets {
        bytes.extend_from_slice(&offset.to_be_bytes());
    }
    bytes.extend_from_slice(&[0; 6]);
    bytes.push(2);
    bytes.push(1);
    bytes.extend_from_slice(&(objects.len() as u64).to_be_bytes());
    bytes.extend_from_slice(&top.to_be_bytes());
    bytes.extend_from_slice(&table_at.unwrap_or(table).to_be_bytes());
    bytes
}

fn ascii(text: &str) -> Vec<u8> {
    assert!(text.len() < 15);
    let mut out = vec![0x50 | text.len() as u8];
    out.extend_from_slice(text.as_bytes());
    out
}

fn shared_chain(levels: u8, first: u8) -> Vec<Vec<u8>> {
    let mut objects: Vec<Vec<u8>> = (0..levels)
        .map(|level| vec![0xA2, first + level + 1, first + level + 1])
        .collect();
    objects.push(vec![0x09]);
    objects
}

#[test]
fn a_small_plist_sharing_one_child_everywhere_stops_at_the_decode_budget() {
    let bytes = bplist(&shared_chain(22, 0), 0, None);
    assert!(bytes.len() < 200);
    assert!(parse_binary(&bytes).is_none());
    let shallow = bplist(&shared_chain(3, 0), 0, None);
    let Some(Plist::Array(top)) = parse_binary(&shallow) else {
        panic!("a small shared tree still reads");
    };
    assert_eq!(top.len(), 2);
}

#[test]
fn trailer_offsets_near_the_integer_limit_are_refused() {
    let objects = vec![ascii("hi")];
    for table in [u64::MAX, u64::MAX - 1, u64::MAX - 8, u64::MAX / 2] {
        let bytes = bplist(&objects, 0, Some(table));
        let read = std::panic::catch_unwind(|| parse_binary(&bytes));
        assert_eq!(read.ok(), Some(None), "table at {table}");
    }
    let mut huge_top = bplist(&objects, 0, None);
    let at = huge_top.len() - 16;
    huge_top[at..at + 8].copy_from_slice(&u64::MAX.to_be_bytes());
    let read = std::panic::catch_unwind(|| parse_binary(&huge_top));
    assert_eq!(read.ok(), Some(None));
    let fine = bplist(&objects, 0, None);
    assert_eq!(parse_binary(&fine), Some(Plist::String("hi".into())));
}

#[test]
fn the_root_url_reads_without_decoding_the_rest_of_the_tree() {
    let mut objects = vec![
        vec![0xD2, 1, 2, 3, 4],
        ascii("Bomb"),
        ascii("URL"),
        vec![0xA2, 5, 5],
        ascii("https://a.co/"),
    ];
    objects.extend(shared_chain(40, 4).into_iter().skip(1));
    let bytes = bplist(&objects, 0, None);
    assert_eq!(
        ardia_state::plist::root_string(&bytes, "URL").as_deref(),
        Some("https://a.co/")
    );
    assert_eq!(ardia_state::plist::root_string(&bytes, "Bomb"), None);
    assert_eq!(ardia_state::plist::root_string(&bytes, "Missing"), None);
}
