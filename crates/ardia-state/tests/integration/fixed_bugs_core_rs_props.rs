use ardia_import_core::{
    Limits, ProfileFile, chromium_bookmarks_with, from_webkit, netscape_bookmarks_with,
};
use ardia_shell_migration::credentials::{
    Assembled, CHUNK_BYTES, account_in, assemble, chunk_count, chunk_shaped, generation_of,
    rnw_layout,
};
use ardia_sync_core::phrase::{ENTROPY_BYTES, entropy, phrase, words};
use ardia_sync_core::vault::{Name, classify, file_name};
use ardia_sync_core::{SyncKeys, base32_encode, is_tag};
use ardia_update_core::{
    Channel, Version, check_offer, is_valid_windows_published_under, is_valid_windows_version,
};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn sync_core_seal_open_roundtrips_and_rejects_any_single_bit_flip_or_wrong_aad(
        key_bytes in prop::array::uniform32(any::<u8>()),
        payload in proptest::collection::vec(any::<u8>(), 0..512),
        scope_name in "[a-z0-9_-]{1,16}",
        file_id in "[A-Z2-7]{10,26}",
        flip_idx in 0usize..1024,
        flip_bit in 0u8..8,
    ) {
        let keys = SyncKeys::new(&key_bytes);
        let scope_tag = keys.scope_tag(&scope_name);
        prop_assert!(is_tag(&scope_tag));
        let sealed = keys.seal(&payload, &scope_tag, &file_id).expect("seal");
        let opened = keys.open(&sealed, &scope_tag, &file_id).expect("open");
        prop_assert_eq!(opened.as_slice(), payload.as_slice());

        let mut tampered = sealed.clone();
        let pos = flip_idx % tampered.len();
        tampered[pos] ^= 1u8 << flip_bit;
        prop_assert!(
            keys.open(&tampered, &scope_tag, &file_id).is_err(),
            "tampered byte at {} (bit {}) opened successfully",
            pos,
            flip_bit
        );

        let other_scope = keys.scope_tag(&format!("{scope_name}-other"));
        let other_file = format!("{file_id}X");
        prop_assert!(keys.open(&sealed, &other_scope, &file_id).is_err());
        prop_assert!(keys.open(&sealed, &scope_tag, &other_file).is_err());
    }

    #[test]
    fn sync_core_password_sealing_roundtrips_and_binds_origin_and_username(
        key_bytes in prop::array::uniform32(any::<u8>()),
        password in "[a-zA-Z0-9!@#$%^&*()-_+=]{0,64}",
        origin in "https://[a-z]{3,10}\\.example",
        username in "[a-z0-9._-]{1,20}",
    ) {
        let keys = SyncKeys::new(&key_bytes);
        let sealed = keys.seal_password(&password, &origin, &username).expect("seal password");
        let opened = keys.open_password(&sealed, &origin, &username).expect("open password");
        prop_assert_eq!(opened.as_str(), password.as_str());
        let other_origin = format!("{origin}/x");
        let other_user = format!("{username}2");
        prop_assert!(keys.open_password(&sealed, &other_origin, &username).is_err());
        prop_assert!(keys.open_password(&sealed, &origin, &other_user).is_err());
    }

    #[test]
    fn sync_core_recovery_phrase_roundtrips_and_rejects_corrupted_words(
        raw in prop::array::uniform32(any::<u8>()),
        swap_word in 0usize..24,
    ) {
        let raw_arr: [u8; ENTROPY_BYTES] = raw;
        let text = phrase(&raw_arr);
        let recovered = entropy(&text).expect("valid phrase");
        prop_assert_eq!(*recovered, raw_arr);

        let mut list: Vec<String> = words(&raw_arr).iter().map(|w| (*w).to_owned()).collect();
        let idx = swap_word % list.len();
        list[idx] = "notavalidwordlistentryxyz".into();
        let bad_phrase = list.join(" ");
        prop_assert!(entropy(&bad_phrase).is_err());
    }

    #[test]
    fn sync_core_vault_classification_matches_file_names(
        bytes in prop::array::uniform16(any::<u8>()),
    ) {
        let id = base32_encode(&bytes);
        let name = file_name(&id);
        prop_assert_eq!(classify(&name), Name::File(id));
    }

    #[test]
    fn import_core_chromium_and_netscape_parsers_never_panic_on_adversarial_inputs(
        raw in proptest::collection::vec(any::<u8>(), 0..512),
        depth in 1usize..120,
        webkit_str in "[0-9a-zA-Z-]{0,24}",
    ) {
        let _ = from_webkit(&webkit_str);
        let limits = Limits::default();
        let _ = chromium_bookmarks_with(ProfileFile::Bytes(&raw), ProfileFile::Missing, &limits);
        let _ = netscape_bookmarks_with(ProfileFile::Bytes(&raw), &limits);

        let mut nested_html = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p>");
        for i in 0..depth {
            nested_html.push_str(&format!("<DT><H3>F{i}</H3><DL><p>"));
        }
        nested_html.push_str("<DT><A HREF=\"https://safe.example/\">Safe</A>");
        for _ in 0..depth {
            nested_html.push_str("</DL><p>");
        }
        nested_html.push_str("</DL><p>");
        let parsed = netscape_bookmarks_with(ProfileFile::Bytes(nested_html.as_bytes()), &limits);
        prop_assert!(parsed.is_ok());
        let root = parsed.unwrap();
        fn max_depth(node: &ardia_import_core::BookmarkNode) -> usize {
            node.children
                .as_ref()
                .map_or(0, |cs| cs.iter().map(|c| 1 + max_depth(c)).max().unwrap_or(0))
        }
        prop_assert!(max_depth(&root) <= ardia_import_core::MAX_FOLDER_DEPTH + 1);
        let json_bytes = root.to_json();
        let mut de = serde_json::Deserializer::from_slice(&json_bytes);
        de.disable_recursion_limit();
        let val = serde::Deserialize::deserialize(&mut de);
        prop_assert!(val.is_ok(), "invalid JSON from to_json: {:?}", val.err());
        let _: serde_json::Value = val.unwrap();
    }

    #[test]
    fn update_core_version_ordering_and_channel_offer_invariants(
        maj1 in 0u32..5,
        min1 in 0u32..10,
        pat1 in 0u32..20,
        maj2 in 0u32..5,
        min2 in 0u32..10,
        pat2 in 0u32..20,
        win_url in "https://[a-z]{3,10}\\.example/[a-z0-9/_-]{0,20}",
    ) {
        let v1 = format!("{maj1}.{min1}.{pat1}");
        let v2 = format!("{maj2}.{min2}.{pat2}");
        let p1 = Version::parse(&v1).expect("v1");
        let p2 = Version::parse(&v2).expect("v2");
        prop_assert_eq!(p1.channel(), Channel::Stable);
        prop_assert_eq!(p2.channel(), Channel::Stable);
        let offer = check_offer(&v2, &v1, Channel::Stable);
        prop_assert_eq!(offer.is_ok(), p2 > p1, "v2={} v1={}", v2, v1);
        let _ = is_valid_windows_version(&v1);
        let _ = is_valid_windows_published_under(&win_url);
    }

    #[test]
    fn shell_migration_credential_chunk_naming_and_generation_roundtrip(
        account in "[a-zA-Z0-9._-]{1,20}",
        generation in 0usize..=2,
        extra_chunks in 0usize..4,
        tail_len in 1usize..64,
        fill in any::<u8>(),
    ) {
        let prefix = "Ardia:";
        let total_len = extra_chunks * CHUNK_BYTES + tail_len;
        let secret: Vec<u8> = (0..total_len)
            .map(|i| fill.wrapping_add((i % 251) as u8))
            .collect();
        let expected_chunks = extra_chunks + 1;
        let stored = rnw_layout(prefix, &account, &secret, generation);
        prop_assert_eq!(stored.len(), expected_chunks);
        let base = stored.last().unwrap();
        prop_assert_eq!(account_in(prefix, &base.target), Some(account.as_str()));
        prop_assert_eq!(generation_of(base.comment.as_deref()), generation);
        prop_assert_eq!(chunk_count(base.comment.as_deref()), expected_chunks);
        for chunk in &stored[..stored.len() - 1] {
            prop_assert!(chunk_shaped(&chunk.target));
        }
        let recovered = assemble(prefix, stored);
        prop_assert_eq!(recovered.len(), 1);
        match &recovered[0] {
            Assembled::Secret {
                account: got_account,
                secret: got_secret,
            } => {
                prop_assert_eq!(got_account.as_str(), account.as_str());
                prop_assert_eq!(got_secret.as_slice(), secret.as_slice());
            }
            _ => prop_assert!(false, "expected assembled secret"),
        }
    }
}
