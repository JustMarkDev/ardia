#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use ardia_mobile_sync::keys::{SyncKeys, entropy_of, phrase_of};
use ardia_mobile_sync::{PhraseProblem, SyncError};
use common::load;
use serde_json::Value;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn base64(text: &str) -> Vec<u8> {
    ardia_sync_core::foundation_base64::decode(text).unwrap()
}

fn chain(name: &str) -> Value {
    load("crypto.json")["chains"][name].clone()
}

#[test]
fn phrases_and_tags_match() {
    let crypto = load("crypto.json");
    for (name, chain) in crypto["chains"].as_object().unwrap() {
        let entropy = hex(chain["entropy"].as_str().unwrap());
        assert_eq!(
            phrase_of(&entropy).unwrap().as_str(),
            chain["phrase"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            entropy_of(chain["phrase"].as_str().unwrap())
                .unwrap()
                .as_slice(),
            entropy.as_slice(),
            "{name}"
        );
        let keys = SyncKeys::from_phrase(chain["phrase"].as_str().unwrap()).unwrap();
        assert_eq!(
            keys.chain_tag(),
            chain["chainTag"].as_str().unwrap(),
            "{name}"
        );
        for (scope, tag) in chain["scopeTags"].as_object().unwrap() {
            assert_eq!(
                keys.scope_tag(scope),
                tag.as_str().unwrap(),
                "{name} {scope}"
            );
        }
    }
}

#[test]
fn sealed_files_from_node_open_and_rust_seals_reopen() {
    for case in load("crypto.json")["seals"].as_array().unwrap() {
        let keys =
            SyncKeys::from_entropy(&hex(chain(case["entropy"].as_str().unwrap())["entropy"]
                .as_str()
                .unwrap()))
            .unwrap();
        let sealed = base64(case["sealed"].as_str().unwrap());
        let scope_tag = case["scopeTag"].as_str().unwrap();
        let id = case["fileId"].as_str().unwrap();
        let payload = case["payload"].as_str().unwrap().as_bytes();
        assert_eq!(
            keys.open(&sealed, scope_tag, id).unwrap().as_slice(),
            payload
        );
        let mine = keys.seal(payload, scope_tag, id).unwrap();
        assert_eq!(mine.len(), sealed.len(), "padding and framing match");
        assert_eq!(keys.open(&mine, scope_tag, id).unwrap().as_slice(), payload);
        assert!(
            keys.open(&sealed, scope_tag, "bbbbbbbbbbbbbbbbbbbbbbbbbb")
                .is_err(),
            "the file id is bound"
        );
        let mut flipped = sealed.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert!(
            keys.open(&flipped, scope_tag, id).is_err(),
            "the tag is checked"
        );
        assert!(
            keys.open(&sealed[..sealed.len() / 2], scope_tag, id)
                .is_err(),
            "a truncated file is refused"
        );
    }
}

#[test]
fn passwords_seal_deterministically_and_open() {
    for case in load("crypto.json")["passwords"].as_array().unwrap() {
        let keys =
            SyncKeys::from_entropy(&hex(chain(case["entropy"].as_str().unwrap())["entropy"]
                .as_str()
                .unwrap()))
            .unwrap();
        let (password, origin, username) = (
            case["password"].as_str().unwrap(),
            case["origin"].as_str().unwrap(),
            case["username"].as_str().unwrap(),
        );
        assert_eq!(
            keys.seal_password(password, origin, username).unwrap(),
            case["sealed"].as_str().unwrap()
        );
        assert_eq!(
            keys.open_password(case["sealed"].as_str().unwrap(), origin, username)
                .unwrap()
                .as_str(),
            password
        );
        assert!(
            keys.open_password(case["sealed"].as_str().unwrap(), origin, "someone else")
                .is_err()
        );
    }
}

#[test]
fn a_wrong_phrase_opens_nothing_and_says_nothing_secret() {
    let ordinary = chain("ordinary");
    let sparse =
        SyncKeys::from_entropy(&hex(chain("sparse")["entropy"].as_str().unwrap())).unwrap();
    let case = &load("crypto.json")["seals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["entropy"] == "ordinary")
        .cloned()
        .unwrap();
    let error = sparse
        .open(
            &base64(case["sealed"].as_str().unwrap()),
            case["scopeTag"].as_str().unwrap(),
            case["fileId"].as_str().unwrap(),
        )
        .unwrap_err();
    assert_eq!(error, SyncError::Sealed);
    let words: Vec<&str> = ordinary["phrase"].as_str().unwrap().split(' ').collect();
    let mut swapped = words.clone();
    swapped.swap(0, 1);
    let typo = entropy_of(&swapped.join(" "));
    assert!(matches!(
        typo,
        Err(PhraseProblem::Checksum | PhraseProblem::UnknownWord(_))
    ));
    let short = entropy_of(&words[..23].join(" ")).unwrap_err();
    assert_eq!(short, PhraseProblem::WordCount(23));
    let shown = format!("{short} {short:?} {typo:?} {sparse:?}");
    for word in &words {
        assert!(
            !shown.contains(&format!(" {word} ")),
            "errors never repeat phrase words"
        );
    }
    assert!(!shown.contains(ordinary["entropy"].as_str().unwrap()));
}
