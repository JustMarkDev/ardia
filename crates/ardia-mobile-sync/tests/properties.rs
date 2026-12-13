#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use ardia_mobile_sync::companion::CompanionState;
use ardia_mobile_sync::keys::{SyncKeys, entropy_of, phrase_of};
use ardia_mobile_sync::vault::Vault;
use ardia_mobile_sync::{
    CachedSnapshot, CancelToken, EngineOptions, Limits, LocalFile, LocalStore, MemoryFolder,
    MemoryStore, SyncEngine, SyncFolder,
};
use ardia_sync_merge::scope::parse_sync_file;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::sync::Arc;

const ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaab";

fn keys(seed: u8) -> SyncKeys {
    SyncKeys::from_entropy(&[seed; 32]).unwrap()
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i32>().prop_map(|n| json!(n)),
        (-1.0e15f64..1.0e15).prop_map(|n| json!(n)),
        ".{0,12}".prop_map(Value::String),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map("[a-z:]{0,8}", inner, 0..6)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    #[test]
    fn sealing_round_trips_and_pads_to_kibibytes(payload in prop::collection::vec(any::<u8>(), 0..5000), seed in any::<u8>()) {
        let keys = keys(seed);
        let tag = keys.scope_tag("app");
        let sealed = keys.seal(&payload, &tag, ID).unwrap();
        prop_assert_eq!(&sealed[..4], b"NNS1");
        prop_assert_eq!((sealed.len() - 4 - 12 - 16) % 1024, 0);
        let opened = keys.open(&sealed, &tag, ID).unwrap();
        prop_assert_eq!(opened.as_slice(), payload.as_slice());
    }

    #[test]
    fn any_single_bit_flip_is_refused(payload in ".{0,200}", at in any::<prop::sample::Index>(), bit in 0u8..8) {
        let keys = keys(3);
        let mut sealed = keys.seal(payload.as_bytes(), "local", "state").unwrap();
        let i = at.index(sealed.len());
        sealed[i] ^= 1 << bit;
        prop_assert!(keys.open(&sealed, "local", "state").is_err());
    }

    #[test]
    fn arbitrary_bytes_never_open_or_panic(bytes in prop::collection::vec(any::<u8>(), 0..3000)) {
        let keys = keys(4);
        prop_assert!(keys.open(&bytes, "local", "state").is_err());
        let mut framed = b"NNS1".to_vec();
        framed.extend_from_slice(&bytes);
        prop_assert!(keys.open(&framed, "local", "state").is_err());
    }

    #[test]
    fn phrases_round_trip(entropy in prop::array::uniform32(any::<u8>())) {
        let phrase = phrase_of(&entropy).unwrap();
        prop_assert_eq!(phrase.split(' ').count(), 24);
        let back = entropy_of(&phrase).unwrap();
        prop_assert_eq!(back.as_slice(), entropy.as_slice());
        let shouted = entropy_of(&phrase.to_uppercase()).unwrap();
        prop_assert_eq!(shouted.as_slice(), entropy.as_slice());
    }

    #[test]
    fn passwords_round_trip(password in "[^\u{feff}].{0,63}|", origin in "https://[a-z]{1,10}\\.example", user in ".{0,20}") {
        let keys = keys(5);
        let sealed = keys.seal_password(&password, &origin, &user).unwrap();
        prop_assert_eq!(&keys.seal_password(&password, &origin, &user).unwrap(), &sealed);
        let opened = keys.open_password(&sealed, &origin, &user).unwrap();
        prop_assert_eq!(opened.as_str(), password.as_str());
    }

    #[test]
    fn saved_state_never_panics_and_round_trips_once_accepted(value in json_value(), extra in json_value()) {
        let _ = CompanionState::from_value(&value, "devaaaaaaaaaaaaaaaaaaaaaaa");
        let mut shaped = json!({ "v": 1, "device": "devaaaaaaaaaaaaaaaaaaaaaaa", "scopes": {}, "zz_future": extra });
        if let (Some(target), Some(fields)) = (shaped.as_object_mut(), value.as_object()) {
            for (k, v) in fields {
                if !["v", "device"].contains(&k.as_str()) {
                    target.insert(k.clone(), v.clone());
                }
            }
        }
        if let Ok(state) = CompanionState::from_value(&shaped, "devaaaaaaaaaaaaaaaaaaaaaaa") {
            let saved = state.to_value();
            let again = CompanionState::from_value(&saved, "devaaaaaaaaaaaaaaaaaaaaaaa").unwrap().to_value();
            prop_assert_eq!(ardia_sync_merge::canonical(&saved), ardia_sync_merge::canonical(&again));
        }
    }

    #[test]
    fn sync_file_parsing_never_panics(value in json_value(), text in ".{0,64}") {
        let _ = parse_sync_file(&value.to_string());
        let _ = parse_sync_file(&text);
    }

    #[test]
    fn a_folder_of_garbage_reads_as_damaged_never_panics(files in prop::collection::vec((prop::collection::vec(any::<u8>(), 0..2048), any::<bool>()), 0..12)) {
        let keys = keys(6);
        let folder = MemoryFolder::new();
        let dir = format!("{}/{}", keys.chain_tag(), keys.scope_tag("app"));
        for (i, (bytes, downloaded)) in files.iter().enumerate() {
            folder.put(&format!("{dir}/g{:a>25}.nns", char::from(b'b' + u8::try_from(i).unwrap())), bytes, 0, *downloaded);
        }
        let cancel = CancelToken::new();
        let listing = Vault { folder: &folder, keys: &keys, cancel: &cancel, limits: Limits::default(), now: 0 }.read("app", &[]).unwrap().listing;
        prop_assert!(listing.files.is_empty());
        prop_assert_eq!(listing.damaged.len() + listing.pending.len(), files.len());
    }
}

#[test]
fn a_corrupt_snapshot_or_journal_is_reported_never_trusted() {
    let entropy = [9u8; 32];
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    let store = Arc::new(MemoryStore::new());
    let folder: Arc<dyn SyncFolder> = Arc::new(MemoryFolder::new());
    let device = "corpusaaaaaaaaaaaaaaaaaaaa";
    let sealed = |payload: &[u8], id: &str| keys.seal(payload, "local", id).unwrap();
    let corpus: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"NNS1".to_vec(),
        sealed(b"{}", "state"),
        sealed(b"[1,2]", "snapshot"),
        sealed(b"{\"devices\":7}", "snapshot"),
        sealed(b"\xff\xfe\x00", "snapshot"),
        sealed(
            b"{\"entries\":[{\"scope\":\"app\",\"seq\":1,\"batch\":\"x\"}]}",
            "snapshot",
        ),
    ];
    SyncEngine::prepare_fresh(store.as_ref(), device, &[]).unwrap();
    let engine = SyncEngine::new(
        device,
        &entropy,
        Arc::clone(&folder),
        "file:///sync/",
        Arc::clone(&store) as Arc<dyn LocalStore>,
        EngineOptions::default(),
    )
    .unwrap();
    for bytes in &corpus {
        store.put_raw(LocalFile::Snapshot.name(), bytes);
        assert_eq!(engine.cached_snapshot(), CachedSnapshot::Unreadable);
    }
    drop(engine);
    for bytes in &corpus[..3] {
        store.put_raw(LocalFile::Journal.name(), bytes);
        let mut engine = SyncEngine::new(
            device,
            &entropy,
            Arc::clone(&folder),
            "file:///sync/",
            Arc::clone(&store) as Arc<dyn LocalStore>,
            EngineOptions::default(),
        )
        .unwrap();
        let local = ardia_mobile_sync::LocalBrowsing {
            device_name: "iPhone".into(),
            ..Default::default()
        };
        let _ = engine.cycle(&local, false, None);
        drop(engine);
        let _ = store.as_ref().remove(LocalFile::State);
        SyncEngine::prepare_fresh(store.as_ref(), device, &[]).unwrap();
    }
}
