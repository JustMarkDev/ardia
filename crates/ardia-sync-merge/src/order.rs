use indexmap::{IndexMap, IndexSet};
use std::collections::HashSet;

const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = 62;

fn digit(c: Option<u8>) -> usize {
    c.and_then(|c| DIGITS.iter().position(|d| *d == c))
        .unwrap_or(0)
}

fn middle_digit(low: usize, high: usize) -> Option<u8> {
    (high > low + 1).then(|| DIGITS[(low + high).div_ceil(2)])
}

fn position_between(a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
    let mut a = a;
    let mut b = b;
    let mut out = Vec::new();
    loop {
        if let Some(bb) = b {
            if a >= bb {
                out.extend_from_slice(a);
                return out;
            }
            let mut n = 0;
            while n < bb.len() && a.get(n).copied().unwrap_or(b'0') == bb[n] {
                n += 1;
            }
            if n > 0 {
                out.extend_from_slice(&bb[..n]);
                a = a.get(n..).unwrap_or(&[]);
                b = Some(&bb[n..]);
                continue;
            }
        }
        let da = digit(a.first().copied());
        let db = b.map_or(BASE, |b| digit(b.first().copied()));
        if let Some(mid) = middle_digit(da, db) {
            out.push(mid);
            return out;
        }
        if let Some(bb) = b
            && bb.len() > 1
        {
            out.extend_from_slice(&bb[..1]);
            return out;
        }
        out.push(DIGITS[da]);
        a = a.get(1..).unwrap_or(&[]);
        b = None;
    }
}

pub fn assign_positions(existing: &[Option<&str>]) -> Vec<String> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![usize::MAX; existing.len()];
    for (i, p) in existing.iter().enumerate() {
        let Some(p) = p.filter(|p| {
            !p.is_empty() && !p.ends_with('0') && p.bytes().all(|b| b.is_ascii_alphanumeric())
        }) else {
            continue;
        };
        let (mut lo, mut hi) = (0, tails.len());
        while lo < hi {
            let mid = (lo + hi) >> 1;
            if existing[tails[mid]].unwrap_or("") < p {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo > 0 {
            previous[i] = tails[lo - 1];
        }
        if lo == tails.len() {
            tails.push(i);
        } else {
            tails[lo] = i;
        }
    }
    let mut keep = HashSet::new();
    let mut at = tails.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        keep.insert(at);
        at = previous[at];
    }
    let mut out: Vec<String> = vec![String::new(); existing.len()];
    for &i in &keep {
        out[i] = existing[i].unwrap_or("").to_owned();
    }
    let mut next_kept: Vec<Option<String>> = vec![None; existing.len()];
    let mut next: Option<String> = None;
    for i in (0..existing.len()).rev() {
        next_kept[i] = next.clone();
        if keep.contains(&i) {
            next = Some(out[i].clone());
        }
    }
    let mut before = String::new();
    for i in 0..existing.len() {
        if keep.contains(&i) {
            before = out[i].clone();
            continue;
        }
        let made = position_between(
            before.as_bytes(),
            next_kept[i].as_deref().map(str::as_bytes),
        );
        out[i] = String::from_utf8(made).unwrap_or_default();
        before = out[i].clone();
    }
    out
}

pub fn group_chain<'a, T>(
    groups: &'a IndexMap<String, T>,
    mut at: Option<&'a str>,
    parent: impl Fn(&T) -> Option<&str>,
    max_depth: usize,
) -> Vec<String> {
    let mut chain = IndexSet::new();
    while let Some(key) = at
        && let Some(group) = groups.get(key)
    {
        let (index, inserted) = chain.insert_full(key);
        if !inserted {
            chain.truncate(index + 1);
            break;
        }
        at = parent(group);
    }
    chain
        .into_iter()
        .rev()
        .take(max_depth.saturating_add(1))
        .map(str::to_owned)
        .collect()
}

fn reaches_root(
    parent_of: &IndexMap<String, String>,
    rooted: &HashSet<String>,
    from: &str,
) -> bool {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut at = from;
    while let Some(parent) = parent_of.get(at) {
        if rooted.contains(at) {
            return true;
        }
        if !seen.insert(at) {
            return false;
        }
        at = parent;
    }
    true
}

pub fn folder_children(
    parent_of: &mut IndexMap<String, String>,
    keys: &[String],
    fallback: &str,
) -> IndexMap<String, Vec<String>> {
    let mut rooted: HashSet<String> = HashSet::new();
    for key in keys {
        let mut path = vec![key.clone()];
        let mut seen: HashSet<String> = HashSet::from([key.clone()]);
        let mut looped = false;
        let mut at = parent_of.get(key).cloned().unwrap_or_default();
        while parent_of.contains_key(&at) && !rooted.contains(&at) {
            if seen.contains(&at) {
                parent_of.insert(key.clone(), fallback.to_owned());
                if !reaches_root(parent_of, &rooted, fallback) {
                    parent_of.shift_remove(fallback);
                }
                looped = true;
                break;
            }
            seen.insert(at.clone());
            path.push(at.clone());
            at = parent_of.get(&at).cloned().unwrap_or_default();
        }
        if looped {
            rooted.insert(key.clone());
        } else {
            rooted.extend(path);
        }
    }
    let mut children: IndexMap<String, Vec<String>> = IndexMap::new();
    for (key, parent) in parent_of.iter() {
        children
            .entry(parent.clone())
            .or_default()
            .push(key.clone());
    }
    children
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assign(list: &[Option<&str>]) -> Vec<String> {
        assign_positions(list)
    }

    #[test]
    fn concurrent_group_moves_keep_consistent_roots_and_descendants() {
        let groups = IndexMap::from([
            ("a".to_owned(), "b"),
            ("b".to_owned(), "a"),
            ("child".to_owned(), "a"),
            ("leaf".to_owned(), "child"),
            ("orphan".to_owned(), "gone"),
            ("self".to_owned(), "self"),
        ]);
        let path = |key, limit| group_chain(&groups, Some(key), |parent| Some(*parent), limit);
        assert_eq!(path("a", 32), ["a"]);
        assert_eq!(path("b", 32), ["b"]);
        assert_eq!(path("child", 32), ["a", "child"]);
        assert_eq!(path("leaf", 32), ["a", "child", "leaf"]);
        assert_eq!(path("leaf", 1), ["a", "child"]);
        assert_eq!(path("orphan", 32), ["orphan"]);
        assert_eq!(path("self", 32), ["self"]);
        assert!(path("gone", 32).is_empty());
    }

    #[test]
    fn positions_keep_the_longest_run_like_order_ts() {
        assert_eq!(assign(&[None, None, None]), vec!["V", "l", "t"]);
        assert_eq!(assign(&[Some("a"), Some("b"), None]), vec!["a", "b", "o"]);
        assert_eq!(
            assign(&[Some("b"), Some("a"), Some("c")]),
            vec!["I", "a", "c"]
        );
        assert_eq!(assign(&[Some("a"), None, Some("b")]), vec!["a", "aV", "b"]);
        assert_eq!(assign(&[Some("V"), Some("V"), None]), vec!["G", "V", "l"]);
        assert_eq!(
            assign(&[Some("z"), Some("z0"), None, Some("zz")]),
            vec!["z", "zV", "zk", "zz"]
        );
    }

    #[test]
    fn long_anchor_position_does_not_exhaust_the_stack() {
        let anchor = "z".repeat(100_000);
        let positions = assign(&[Some(anchor.as_str()), None]);
        assert_eq!(positions[0], anchor);
        assert_eq!(positions[1], format!("{anchor}V"));
    }

    #[test]
    fn positions_outside_base62_get_a_fresh_position() {
        assert_eq!(
            assign(&[Some("#"), Some("a b"), Some("V")]),
            vec!["G", "O", "V"]
        );
        assert_eq!(assign(&[Some("#"), None, Some("$")]), vec!["V", "l", "t"]);
        assert_eq!(assign(&[None, Some("#")]), vec!["V", "l"]);
    }

    #[test]
    fn folder_cycles_break_to_the_fallback() {
        let mut parents: IndexMap<String, String> = [("a", "b"), ("b", "a"), ("c", "bar")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let keys: Vec<String> = ["a", "b", "c"].iter().map(|s| (*s).to_owned()).collect();
        let children = folder_children(&mut parents, &keys, "other");
        assert_eq!(parents["a"], "other");
        assert_eq!(children["other"], vec!["a"]);
        assert_eq!(children["a"], vec!["b"]);
        assert_eq!(children["bar"], vec!["c"]);
    }

    fn acyclic(parents: &IndexMap<String, String>) -> bool {
        parents.keys().all(|key| {
            let mut seen = HashSet::from([key.as_str()]);
            let mut at = key.as_str();
            while let Some(parent) = parents.get(at) {
                if !seen.insert(parent.as_str()) {
                    return false;
                }
                at = parent;
            }
            true
        })
    }

    #[test]
    fn a_cycle_broken_to_a_fallback_inside_it_leaves_no_cycle_behind() {
        for order in [
            ["a", "b", "other"],
            ["other", "a", "b"],
            ["b", "other", "a"],
        ] {
            let mut parents: IndexMap<String, String> = [("a", "b"), ("b", "a"), ("other", "a")]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            let keys: Vec<String> = order.iter().map(|s| (*s).to_owned()).collect();
            let children = folder_children(&mut parents, &keys, "other");
            assert!(acyclic(&parents), "{order:?} left {parents:?}");
            assert!(!parents.contains_key("other"), "{order:?} left {parents:?}");
            let listed: usize = children.values().map(Vec::len).sum();
            assert_eq!(listed, parents.len());
        }
    }
}

#[cfg(kani)]
#[kani::proof]
fn fractional_positions_separate_neighbors() {
    let low = kani::any::<usize>();
    let high = kani::any::<usize>();
    kani::assume(low < high && high <= BASE);
    if let Some(mid) = middle_digit(low, high) {
        assert!(DIGITS[low] < mid && (high == BASE || mid < DIGITS[high]));
    } else {
        assert_eq!(high, low + 1);
    }
}

#[test]
fn positions_are_strict_and_stable() {
    for low in 1..BASE {
        for high in low + 1..=BASE {
            let a = &DIGITS[low..=low];
            let b = DIGITS.get(high).map(std::slice::from_ref);
            let key = position_between(a, b);
            assert!(a < key.as_slice() && b.is_none_or(|b| key.as_slice() < b));
        }
    }
    let anchors = [
        None,
        Some("0"),
        Some("1"),
        Some("01"),
        Some("2"),
        Some("z"),
        Some("文"),
    ];
    for a in anchors {
        for b in anchors {
            for c in anchors {
                let assigned = assign_positions(&[a, b, c]);
                assert!(assigned.windows(2).all(|pair| pair[0] < pair[1]));
                let again = assigned
                    .iter()
                    .map(|s| Some(s.as_str()))
                    .collect::<Vec<_>>();
                assert_eq!(assign_positions(&again), assigned);
            }
        }
    }
}
