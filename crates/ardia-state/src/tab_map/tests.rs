use super::*;
use crate::ids::{ProfileId, WindowId};
use indexmap::IndexMap;
use proptest::prelude::*;

type Reference = IndexMap<TabId, Arc<Tab>>;

const KEYS: usize = 150;

fn id(key: usize) -> TabId {
    TabId::new(format!("t{key}"))
}

fn tab(key: usize, version: usize) -> Arc<Tab> {
    let mut tab = Tab::new(
        id(key),
        WindowId::new("w"),
        ProfileId::new("p"),
        format!("https://example.com/{key}"),
        0,
    );
    tab.title = format!("{key}.{version}");
    Arc::new(tab)
}

#[derive(Clone, Debug)]
enum Op {
    Insert(usize),
    Edit(usize),
    ShiftRemove(usize),
    Retain(usize),
    EditEveryThird,
    Extend(Vec<usize>),
    Snapshot,
    Clear,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        8 => (0..KEYS).prop_map(Op::Insert),
        8 => (0..KEYS).prop_map(Op::Edit),
        5 => (0..KEYS).prop_map(Op::ShiftRemove),
        1 => (2..7usize).prop_map(Op::Retain),
        1 => Just(Op::EditEveryThird),
        1 => prop::collection::vec(0..KEYS, 0..40).prop_map(Op::Extend),
        4 => Just(Op::Snapshot),
        1 => Just(Op::Clear),
    ]
}

fn assert_chunks_packed(map: &TabMap) {
    let lens: Vec<usize> = map.chunks.iter().map(|chunk| chunk.len()).collect();
    assert_eq!(lens.iter().sum::<usize>(), map.len());
    if let Some((last, full)) = lens.split_last() {
        assert!(full.iter().all(|len| *len == CHUNK_LEN), "{lens:?}");
        assert!((1..=CHUNK_LEN).contains(last), "{lens:?}");
    }
}

fn assert_same(map: &TabMap, reference: &Reference) {
    assert_chunks_packed(map);
    assert_eq!(map.len(), reference.len());
    assert_eq!(map.is_empty(), reference.is_empty());
    assert!(map.keys().eq(reference.keys()));
    assert!(
        map.iter()
            .zip(reference.iter())
            .all(|((id, tab), (was_id, was))| id == was_id && Arc::ptr_eq(tab, was))
    );
    assert_eq!(map.iter().count(), reference.len());
    assert!(
        map.values()
            .rev()
            .zip(reference.values().rev())
            .all(|(tab, was)| Arc::ptr_eq(tab, was))
    );
    assert!(
        map.iter()
            .rev()
            .map(|(id, _)| id)
            .eq(reference.keys().rev())
    );
    for skip in [
        0,
        1,
        CHUNK_LEN - 1,
        CHUNK_LEN,
        CHUNK_LEN + 1,
        reference.len(),
    ] {
        let mut values = map.values();
        let mut iter = map.iter();
        for _ in 0..skip.min(reference.len()) {
            values.next();
            iter.next_back();
        }
        let left = reference.len() - skip.min(reference.len());
        assert_eq!(values.len(), left);
        assert_eq!(iter.len(), left);
        assert_eq!(values.clone().count(), left);
        assert_eq!(values.rev().count(), left);
    }
    for (index, (key, value)) in reference.iter().enumerate() {
        assert!(Arc::ptr_eq(&map[key], value));
        assert!(Arc::ptr_eq(&map[key.as_str()], value));
        assert!(Arc::ptr_eq(&map[index], value));
        assert_eq!(map.get_index_of(key.as_str()), Some(index));
        assert!(map.contains_key(key));
        let (found, found_key, found_value) = map.get_full(key).expect("present");
        assert!(found == index && found_key == key && Arc::ptr_eq(found_value, value));
        let (found_key, found_value) = map.get_key_value(key).expect("present");
        assert!(found_key == key && Arc::ptr_eq(found_value, value));
        let (found_key, found_value) = map.get_index(index).expect("present");
        assert!(found_key == key && Arc::ptr_eq(found_value, value));
    }
    for key in 0..KEYS {
        assert_eq!(map.contains_key(&id(key)), reference.contains_key(&id(key)));
    }
    assert!(map.get("missing").is_none());
    assert!(map.get_index(reference.len()).is_none());
    assert_eq!(
        map.first().map(|(key, _)| key),
        reference.first().map(|(key, _)| key)
    );
    assert_eq!(
        map.last().map(|(key, _)| key),
        reference.last().map(|(key, _)| key)
    );
}

fn changed_by_lookup(now: &Reference, was: &Reference) -> Vec<TabId> {
    let mut changed: Vec<TabId> = now
        .iter()
        .filter(|(id, tab)| was.get(*id).is_none_or(|before| !Arc::ptr_eq(tab, before)))
        .map(|(id, _)| id.clone())
        .collect();
    changed.extend(was.keys().filter(|id| !now.contains_key(*id)).cloned());
    changed
}

fn apply(op: &Op, map: &mut TabMap, reference: &mut Reference, version: usize) {
    match op {
        Op::Insert(key) => {
            let value = tab(*key, version);
            let (index, old) = map.insert_full(id(*key), Arc::clone(&value));
            let (was_index, was_old) = reference.insert_full(id(*key), value);
            assert_eq!(index, was_index);
            assert_eq!(old.is_some(), was_old.is_some());
        }
        Op::Edit(key) => {
            let edited = map
                .get_mut(&id(*key))
                .map(|tab| Arc::make_mut(tab).title = format!("edited {version}"));
            assert_eq!(edited.is_some(), reference.contains_key(&id(*key)));
            if let Some(tab) = map.get(&id(*key)) {
                reference.insert(id(*key), Arc::clone(tab));
            }
        }
        Op::ShiftRemove(key) => {
            let removed = map.shift_remove(&id(*key));
            let was = reference.shift_remove(&id(*key));
            assert_eq!(removed.is_some(), was.is_some());
            if let (Some(removed), Some(was)) = (removed, was) {
                assert!(Arc::ptr_eq(&removed, &was));
            }
        }
        Op::Retain(every) => {
            let mut seen = Vec::new();
            map.retain(|key, tab| {
                let index = seen.len() + 1;
                if index % 5 == 0 {
                    Arc::make_mut(tab).title = format!("kept {version}");
                }
                let keeps = index % every != 0;
                seen.push((key.clone(), Arc::clone(tab), keeps));
                keeps
            });
            assert!(seen.iter().map(|(key, _, _)| key).eq(reference.keys()));
            *reference = seen
                .into_iter()
                .filter(|(_, _, keeps)| *keeps)
                .map(|(key, tab, _)| (key, tab))
                .collect();
        }
        Op::EditEveryThird => {
            let mut edited = Vec::new();
            for (index, tab) in map.values_mut().enumerate() {
                if index % 3 == 0 {
                    Arc::make_mut(tab).title = format!("every third {version}");
                    edited.push((index, Arc::clone(tab)));
                }
            }
            for (index, (key, tab)) in map.iter_mut().enumerate() {
                assert_eq!(reference.get_index_of(key), Some(index));
                if index % 7 == 0 {
                    Arc::make_mut(tab).title = format!("every seventh {version}");
                    edited.push((index, Arc::clone(tab)));
                }
            }
            for (index, tab) in edited {
                *reference.get_index_mut(index).expect("listed").1 = tab;
            }
        }
        Op::Extend(keys) => {
            let entries: Vec<(TabId, Arc<Tab>)> = keys
                .iter()
                .map(|key| (id(*key), tab(*key, version)))
                .collect();
            map.extend(entries.clone());
            reference.extend(entries);
        }
        Op::Snapshot => {}
        Op::Clear => {
            map.clear();
            reference.clear();
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn tab_map_matches_index_map_and_keeps_earlier_snapshots(
        start in prop::collection::vec(0..KEYS, 0..120),
        ops in prop::collection::vec(op(), 1..60),
    ) {
        let mut reference: Reference = start.iter().map(|key| (id(*key), tab(*key, 0))).collect();
        let mut map: TabMap = reference.iter().map(|(key, tab)| (key.clone(), Arc::clone(tab))).collect();
        assert_same(&map, &reference);
        let mut snapshots = vec![(map.clone(), reference.clone())];
        for (version, op) in ops.iter().enumerate() {
            let was = map.clone();
            let was_reference = reference.clone();
            apply(op, &mut map, &mut reference, version + 1);
            assert_same(&map, &reference);
            assert_same(&was, &was_reference);
            prop_assert_eq!(map.changed_ids(&was), changed_by_lookup(&reference, &was_reference));
            prop_assert_eq!(was.changed_ids(&map), changed_by_lookup(&was_reference, &reference));
            for (snapshot, snapshot_reference) in &snapshots {
                prop_assert_eq!(map.changed_ids(snapshot), changed_by_lookup(&reference, snapshot_reference));
            }
            prop_assert!(map == map.clone());
            if matches!(op, Op::Snapshot) {
                snapshots.push((map.clone(), reference.clone()));
            }
        }
        for (snapshot, reference) in &snapshots {
            assert_same(snapshot, reference);
        }
        prop_assert_eq!(format!("{map:?}"), format!("{reference:?}"));
        prop_assert!(map == reference.iter().map(|(key, tab)| (key.clone(), Arc::new((**tab).clone()))).collect::<TabMap>());
        let owned: Vec<(TabId, Arc<Tab>)> = map.clone().into_iter().collect();
        prop_assert!(owned.iter().map(|(key, _)| key).eq(reference.keys()));
        prop_assert!(map.clone().into_values().zip(reference.values()).all(|(tab, was)| Arc::ptr_eq(&tab, was)));
    }
}

#[test]
fn iterators_hand_over_between_ends_at_every_split() {
    for len in [
        1,
        CHUNK_LEN - 1,
        CHUNK_LEN,
        CHUNK_LEN + 1,
        2 * CHUNK_LEN + 1,
    ] {
        let reference: Reference = (0..len).map(|key| (id(key), tab(key, 0))).collect();
        let map: TabMap = reference
            .iter()
            .map(|(key, tab)| (key.clone(), Arc::clone(tab)))
            .collect();
        for taken in 0..=len {
            let left = len - taken;
            let mut values = map.values();
            let mut iter = map.iter();
            for _ in 0..taken {
                values.next_back();
                iter.next_back();
            }
            let front: Vec<&Arc<Tab>> = values.by_ref().collect();
            assert_eq!(front.len(), left, "len {len} taken {taken}");
            assert!(
                front
                    .iter()
                    .zip(reference.values())
                    .all(|(a, b)| Arc::ptr_eq(a, b))
            );
            assert!(values.next().is_none() && values.next_back().is_none());
            assert!(iter.map(|(key, _)| key).eq(reference.keys().take(left)));
            let mut values = map.values();
            let mut iter = map.iter();
            for _ in 0..taken {
                values.next();
                iter.next();
            }
            let back: Vec<&Arc<Tab>> = values.by_ref().rev().collect();
            assert_eq!(back.len(), left, "len {len} taken {taken}");
            assert!(
                back.iter()
                    .zip(reference.values().rev())
                    .all(|(a, b)| Arc::ptr_eq(a, b))
            );
            assert!(values.next().is_none() && values.next_back().is_none());
            assert!(
                iter.rev()
                    .map(|(key, _)| key)
                    .eq(reference.keys().rev().take(left))
            );
        }
    }
}

#[test]
fn equality_ignores_order_like_index_map() {
    let forward: TabMap = (0..70).map(|key| (id(key), tab(key, 0))).collect();
    let backward: TabMap = forward
        .iter()
        .rev()
        .map(|(key, tab)| (key.clone(), Arc::clone(tab)))
        .collect();
    assert!(forward == backward);
    let mut edited = forward.clone();
    Arc::make_mut(edited.get_mut("t40").expect("t40")).title = "changed".into();
    assert!(forward != edited);
    let mut shorter = forward.clone();
    shorter.shift_remove("t3");
    assert!(forward != shorter);
}

#[test]
fn equality_compares_tab_values_whether_or_not_chunks_are_shared() {
    let mut nan_zoom = Tab::clone(&tab(5, 0));
    nan_zoom.zoom = f64::NAN;
    let nan_zoom = Arc::new(nan_zoom);
    let map: TabMap = (0..40)
        .map(|key| match key {
            5 => (id(key), Arc::clone(&nan_zoom)),
            _ => (id(key), tab(key, 0)),
        })
        .collect();
    let reference: Reference = map
        .iter()
        .map(|(key, tab)| (key.clone(), Arc::clone(tab)))
        .collect();
    let mut detached = map.clone();
    detached.get_mut("t5").expect("t5");
    assert!(!Arc::ptr_eq(&map.chunks[0], &detached.chunks[0]));
    let index_map_says = reference == reference.clone();
    assert!(!index_map_says);
    assert_eq!(map == map.clone(), index_map_says);
    assert_eq!(map == detached, index_map_says);
    let finite: TabMap = (0..40).map(|key| (id(key), tab(key, 0))).collect();
    let mut finite_detached = finite.clone();
    finite_detached.get_mut("t5").expect("t5");
    assert!(finite == finite.clone());
    assert!(finite == finite_detached);
}

#[test]
fn an_extend_that_unwinds_keeps_every_entry_it_accepted() {
    let mut map: TabMap = (0..30).map(|key| (id(key), tab(key, 0))).collect();
    let mut reference: Reference = map
        .iter()
        .map(|(key, tab)| (key.clone(), Arc::clone(tab)))
        .collect();
    let accepted = [
        (id(3), tab(3, 1)),
        (id(40), tab(40, 0)),
        (id(41), tab(41, 0)),
        (id(40), tab(40, 1)),
    ];
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        map.extend(accepted.iter().cloned().chain(std::iter::from_fn(
            || -> Option<(TabId, Arc<Tab>)> { panic!("the entries ran out") },
        )));
    }));
    assert!(unwound.is_err());
    reference.extend(accepted.iter().cloned());
    assert_same(&map, &reference);
    let next = tab(42, 0);
    map.insert(id(42), Arc::clone(&next));
    reference.insert(id(42), next);
    assert_same(&map, &reference);
}

#[test]
fn editing_one_tab_copies_one_chunk_and_shares_the_rest() {
    let was: TabMap = (0..CHUNK_LEN * 10)
        .map(|key| (id(key), tab(key, 0)))
        .collect();
    let mut now = was.clone();
    Arc::make_mut(now.get_mut("t75").expect("t75")).title = "edited".into();
    assert!(now.same_ids(&was));
    let copied = now
        .chunks
        .iter()
        .zip(&was.chunks)
        .filter(|(now, was)| !Arc::ptr_eq(now, was))
        .count();
    assert_eq!(copied, 1);
    assert_eq!(was["t75"].title, "75.0");
    assert_eq!(now["t75"].title, "edited");
    assert_eq!(now.changed_ids(&was), vec![id(75)]);
    now.insert(id(1000), tab(1000, 0));
    assert!(!now.same_ids(&was));
    assert_eq!(now.changed_ids(&was), vec![id(75), id(1000)]);
    now.shift_remove("t3");
    Arc::make_mut(now.get_mut("t300").expect("t300")).title = "edited".into();
    assert_eq!(
        now.changed_ids(&was),
        vec![id(75), id(300), id(1000), id(3)]
    );
    assert_eq!(was.len(), CHUNK_LEN * 10);
}

fn shared_chunks(now: &TabMap, was: &TabMap) -> usize {
    now.chunks
        .iter()
        .zip(&was.chunks)
        .take_while(|(now, was)| Arc::ptr_eq(now, was))
        .count()
}

#[test]
fn opening_and_closing_tabs_keep_the_chunks_before_them_shared() {
    let was: TabMap = (0..CHUNK_LEN * 10 + 5)
        .map(|key| (id(key), tab(key, 0)))
        .collect();
    let mut opened = was.clone();
    opened.insert(id(1000), tab(1000, 0));
    assert_eq!(shared_chunks(&opened, &was), 10);
    let mut closed = was.clone();
    closed.shift_remove("t200");
    assert_eq!(shared_chunks(&closed, &was), 200 / CHUNK_LEN);
    let mut kept = was.clone();
    kept.retain(|id, _| id.as_str() != "t300");
    assert_eq!(shared_chunks(&kept, &was), 300 / CHUNK_LEN);
    let mut untouched = was.clone();
    untouched.retain(|_, _| true);
    assert!(untouched.same_ids(&was));
    assert_eq!(shared_chunks(&untouched, &was), was.chunks.len());
    untouched.extend(std::iter::empty());
    assert!(untouched.same_ids(&was));
}

#[test]
#[should_panic(expected = "TabMap: key not found")]
fn indexing_a_missing_key_panics_like_index_map() {
    let map: TabMap = [(id(1), tab(1, 0))].into();
    let _ = &map["missing"];
}
