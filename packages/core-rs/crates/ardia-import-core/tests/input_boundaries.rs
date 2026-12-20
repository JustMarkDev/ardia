use ardia_import_core::{chromium_bookmarks, netscape_bookmarks, ImportError, ProfileFile};

#[test]
fn damaged_bookmark_exports_preserve_import_contracts() {
    for n in 0..12_000u32 {
        let bytes = n.to_le_bytes();
        let mut json = br#"{"roots":{"bookmark_bar":{"children":[{"name":""#.to_vec();
        json.extend_from_slice(&bytes);
        json.extend_from_slice(b"\xff\"}]}}}");
        assert_eq!(
            chromium_bookmarks(ProfileFile::Bytes(&json), ProfileFile::Missing),
            Err(ImportError::Unreadable)
        );

        let mut html = b"<DL><DT><A HREF='https://example.org/'>".to_vec();
        html.extend_from_slice(&bytes);
        html.extend_from_slice(b"\xff&#xD800;&amp;\0</A><DT><A HREF=\"");
        html.extend_from_slice(&bytes);
        let tree = netscape_bookmarks(ProfileFile::Bytes(&html)).unwrap();
        assert!((1..=2).contains(&tree.link_count()));
    }
    let empty = ProfileFile::Bytes(b"");
    assert_eq!(
        chromium_bookmarks(empty, ProfileFile::Missing),
        Err(ImportError::Unreadable)
    );
    assert_eq!(netscape_bookmarks(empty), Err(ImportError::Unreadable));
}
