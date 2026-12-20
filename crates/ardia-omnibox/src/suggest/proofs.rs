use super::{folder_end, path_start};

fn url_text<const N: usize>(bytes: &[u8; N]) -> &str {
    for byte in bytes {
        kani::assume(matches!(byte, b'a' | b'/' | b'?'));
    }
    std::str::from_utf8(bytes).unwrap_or_default()
}

#[kani::proof]
#[kani::unwind(5)]
fn folder_cut_stays_inside_the_path() {
    let display_bytes: [u8; 4] = kani::any();
    let path_bytes: [u8; 3] = kani::any();
    let display = url_text(&display_bytes);
    let path = url_text(&path_bytes);
    if let Some(cut) = folder_end(display, path, "") {
        let start = path_start(display).unwrap();
        assert!(start <= cut && cut < display.len());
        assert_eq!(display.as_bytes()[cut], b'/');
        assert!(!display.as_bytes()[..=cut].contains(&b'?'));
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn path_start_is_a_slash_before_any_query() {
    let bytes: [u8; 3] = kani::any();
    let display = url_text(&bytes);
    match path_start(display) {
        Some(at) => {
            assert_eq!(display.as_bytes()[at], b'/');
            assert!(
                !display.as_bytes()[..at]
                    .iter()
                    .any(|b| matches!(b, b'/' | b'?'))
            );
        }
        None => assert!(!display.split('?').next().unwrap().contains('/')),
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn top_two_equal_full_stable_sort() {
    let scores: [u8; 3] = kani::any();
    let mut all = [(scores[0], 0u8), (scores[1], 1), (scores[2], 2)];
    let mut top = super::Top::new(2);
    for key in all {
        top.push(key, key.1);
    }
    for (a, b) in [(0, 1), (1, 2), (0, 1)] {
        if all[a] > all[b] {
            all.swap(a, b);
        }
    }
    let kept = top.finish();
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0], all[0].1);
    assert_eq!(kept[1], all[1].1);
}

#[kani::proof]
#[kani::unwind(5)]
fn prefix_refinement_keeps_every_substring_hit() {
    let query: [u8; 3] = kani::any();
    let page: [u8; 4] = kani::any();
    let prefix = &query[..2];
    let hit = page[..3] == query || page[1..] == query;
    let prior = page[..2] == *prefix || page[1..3] == *prefix || page[2..] == *prefix;
    let refine = super::session::extends(prefix, &query);
    assert_eq!(hit, (!refine || prior) && hit);
    assert!(!super::session::extends(&query[..1], &query));
}

#[kani::proof]
#[kani::unwind(5)]
fn bounded_lru_invalidates_each_generation() {
    let mut cache = super::session::Lru::<u8, u8, 2>::default();
    cache.generation = kani::any();
    for key in 0..3 {
        if kani::any() {
            let old = cache.generation;
            cache.invalidate();
            assert_ne!(old, cache.generation);
            assert!(cache.entries.is_empty());
        }
        cache.insert(key, key);
        assert!(cache.entries.len() <= 2);
        if cache.entries.len() == 2 && kani::any() {
            assert!(cache.promote(0).is_some());
        }
    }
    cache.invalidate();
    assert!(cache.entries.is_empty());
}

#[kani::proof]
fn ranking_age_never_wraps() {
    let now: i64 = kani::any();
    let last: i64 = kani::any();
    let age = super::visit_age_ms(now, last);
    let exact = i128::from(now) - i128::from(last);
    assert_eq!(i128::from(age), exact.clamp(0, i128::from(i64::MAX)));
}
