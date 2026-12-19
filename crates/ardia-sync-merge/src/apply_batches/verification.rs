use super::*;

#[cfg(kani)]
#[kani::proof]
fn chunks_require_a_valid_count() {
    let count = kani::any::<u8>();
    let n = Value::from(count);
    let index = kani::any::<u8>();
    let i = Value::from(index);
    assert_eq!(chunk_position(Some(&n), Some(&i)).is_some(), index < count);
}

#[test]
fn partial_chunks_never_replace_a_complete_batch() {
    use serde_json::json;
    let live = HashSet::from(["s".to_owned()]);
    let chunk = |key: &str| json!({"id":1,"at":0,"l":"l","p":"","k":{(key):[null,"1"]}});
    for n in [
        None,
        Some(json!(0)),
        Some(json!(-1)),
        Some(json!("2")),
        Some(json!(2)),
    ] {
        for i in [None, Some(0), Some(1), Some(2)] {
            if n.is_none() && i.is_none() {
                continue;
            }
            let mut scopes = IndexMap::new();
            let mut assembly = Assembly::default();
            let mut part = chunk("new");
            if let Some(n) = &n {
                part["n"] = n.clone();
            }
            if let Some(i) = i {
                part["i"] = json!(i);
            }
            for entry in [chunk("old"), part.clone(), part] {
                replay_applying(&mut scopes, &json!({"s":[entry]}), &live, &mut assembly);
            }
            assert!(
                scopes["s"].applying.as_ref().unwrap()[0]
                    .k
                    .contains_key("old")
            );
        }
    }
}

#[test]
fn only_complete_live_scopes_land_in_index_order() {
    use serde_json::json;
    for count in 0..=u8::MAX {
        for index in 0..=u8::MAX {
            assert_eq!(
                chunk_position(Some(&count.into()), Some(&index.into())).is_some(),
                index < count
            );
        }
    }
    for code in 0..8 {
        let mut scopes = IndexMap::new();
        let mut assembly = Assembly::default();
        let live = HashSet::from(["s".to_owned()]);
        let mut seen = [false; 2];
        for step in 0..3 {
            let i = (code >> step) & 1;
            seen[i] = true;
            let key = ["a", "b"][i];
            let chunk = json!({"id":1,"at":0,"l":"l","p":"","n":2,"i":i,"k":{(key):[null,"1"]}});
            replay_applying(
                &mut scopes,
                &json!({"s":[chunk],"other":[chunk]}),
                &live,
                &mut assembly,
            );
            assert!(!scopes.contains_key("other"));
            assert_eq!(scopes.contains_key("s"), seen == [true, true]);
            if let Some(state) = scopes.get("s") {
                let list = state.applying.as_ref().unwrap();
                assert_eq!(list.len(), 1);
                assert!(list[0].k.keys().map(String::as_str).eq(["a", "b"]));
            }
        }
    }
}
