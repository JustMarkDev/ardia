use ardia_sync_core::{Error, SyncKeys, LOCAL_SCOPE_TAG};

const ENTROPY: [u8; 32] = [7; 32];

#[test]
fn material_keys_read_and_write_the_same_files_as_the_full_keys() {
    let full = SyncKeys::new(&ENTROPY);
    let material = SyncKeys::from_material(&full.material());
    assert_eq!(material.chain_tag(), full.chain_tag());
    assert_eq!(material.scope_tag("p:one"), full.scope_tag("p:one"));
    let sealed = full.seal(b"state", LOCAL_SCOPE_TAG, "file").unwrap();
    assert_eq!(
        material.open(&sealed, LOCAL_SCOPE_TAG, "file").unwrap().as_slice(),
        b"state"
    );
    let resealed = material.seal(b"state", LOCAL_SCOPE_TAG, "file").unwrap();
    assert_eq!(
        full.open(&resealed, LOCAL_SCOPE_TAG, "file").unwrap().as_slice(),
        b"state"
    );
}

#[test]
fn material_keys_cannot_open_or_seal_passwords() {
    let full = SyncKeys::new(&ENTROPY);
    let material = SyncKeys::from_material(&full.material());
    let sealed = full.seal_password("hunter2", "https://example.com", "luke").unwrap();
    assert!(full.opens_passwords());
    assert!(!material.opens_passwords());
    assert!(matches!(
        material.open_password(&sealed, "https://example.com", "luke"),
        Err(Error::Authentication)
    ));
    assert!(matches!(
        material.seal_password("hunter2", "https://example.com", "luke"),
        Err(Error::Authentication)
    ));
}
