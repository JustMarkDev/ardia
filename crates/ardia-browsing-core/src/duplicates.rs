use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageKey<'a> {
    document: (&'a str, &'a str),
    fragment: (&'a str, &'a str),
}

impl<'a> PageKey<'a> {
    #[must_use]
    pub fn parts(self) -> [&'a str; 4] {
        let (path, query) = self.document;
        let (route, route_query) = self.fragment;
        [path, query, route, route_query]
    }
}

fn path_and_query(part: &str) -> (&str, &str) {
    let (path, query) = part
        .find('?')
        .and_then(|at| part.split_at_checked(at))
        .unwrap_or((part, ""));
    (path.strip_suffix('/').unwrap_or(path), query)
}

#[must_use]
pub fn same_page_key(url: &str) -> PageKey<'_> {
    let (document, fragment) = url.split_once('#').unwrap_or((url, ""));
    PageKey {
        document: path_and_query(document),
        fragment: path_and_query(fragment),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateCandidate<'a> {
    pub id: &'a str,
    pub url: &'a str,
    pub last_active: i64,
    pub held: bool,
}

#[derive(Default)]
struct SamePage<'a> {
    held: bool,
    closable: Vec<DuplicateCandidate<'a>>,
}

impl<'a> SamePage<'a> {
    fn kept(&self, selected: Option<&str>) -> Option<&'a str> {
        if let Some(chosen) = selected.and_then(|s| self.closable.iter().find(|c| c.id == s)) {
            return Some(chosen.id);
        }
        if self.held {
            return None;
        }
        self.closable
            .iter()
            .fold(None::<&DuplicateCandidate<'a>>, |best, tab| match best {
                Some(best) if tab.last_active <= best.last_active => Some(best),
                _ => Some(tab),
            })
            .map(|tab| tab.id)
    }
}

#[must_use]
pub fn duplicate_ids<'a>(
    candidates: &[DuplicateCandidate<'a>],
    selected: Option<&str>,
) -> Vec<&'a str> {
    let mut pages: HashMap<PageKey<'_>, SamePage<'a>> = HashMap::new();
    for tab in candidates.iter().filter(|tab| !tab.url.is_empty()) {
        let page = pages.entry(same_page_key(tab.url)).or_default();
        if tab.held {
            page.held = true;
        } else {
            page.closable.push(*tab);
        }
    }
    let mut closing: HashSet<&str> = HashSet::new();
    for page in pages.values() {
        if page.closable.len() + usize::from(page.held) < 2 {
            continue;
        }
        let kept = page.kept(selected);
        closing.extend(
            page.closable
                .iter()
                .map(|tab| tab.id)
                .filter(|id| Some(*id) != kept),
        );
    }
    candidates
        .iter()
        .map(|tab| tab.id)
        .filter(|id| closing.contains(id))
        .collect()
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(7)]
fn page_keys_preserve_the_query() {
    let bytes: [u8; 4] = kani::any();
    for byte in bytes {
        kani::assume(matches!(byte, b'a' | b'/' | b'?'));
    }
    if let Ok(text) = std::str::from_utf8(&bytes) {
        let (path, query) = path_and_query(text);
        assert!(!path.contains('?'));
        assert!(query.is_empty() || query.starts_with('?'));
        assert!(text.ends_with(query));
        assert!(matches!(text.len() - path.len() - query.len(), 0 | 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_page_keys_only_ignore_the_trailing_path_slash() {
        for n in 0..12_000u32 {
            let bytes = n.to_le_bytes();
            let fragment = String::from_utf8_lossy(&bytes);
            let url = format!("https://例え.test/{n}");
            let tail = format!("?k={n}#\0{fragment}");
            let plain = format!("{url}{tail}");
            let slashed = format!("{url}/{tail}");
            assert_eq!(same_page_key(&plain), same_page_key(&slashed));
            assert_ne!(same_page_key(&plain), same_page_key(&url));
        }
    }

    fn tab<'a>(id: &'a str, url: &'a str, last_active: i64) -> DuplicateCandidate<'a> {
        DuplicateCandidate {
            id,
            url,
            last_active,
            held: false,
        }
    }

    #[test]
    fn page_keys_keep_the_fragment_and_ignore_a_trailing_slash() {
        assert_eq!(
            same_page_key("https://a.test/x/#top"),
            same_page_key("https://a.test/x#top")
        );
        assert_eq!(
            same_page_key("https://a.test/"),
            same_page_key("https://a.test")
        );
        assert_eq!(
            same_page_key("https://a.test/#"),
            same_page_key("https://a.test")
        );
        assert_ne!(
            same_page_key("https://a.test/x?y=1"),
            same_page_key("https://a.test/x?y=2")
        );
        assert_eq!(
            same_page_key("https://a.test/#/inbox/"),
            same_page_key("https://a.test#/inbox")
        );
        assert_ne!(
            same_page_key("https://a.test/#!/a"),
            same_page_key("https://a.test/#!/b")
        );
        assert_ne!(
            same_page_key("https://mail.test/mail/u/0/#inbox"),
            same_page_key("https://mail.test/mail/u/0/#spam")
        );
        assert_ne!(
            same_page_key("https://a.test/x#top"),
            same_page_key("https://a.test/x")
        );
    }

    #[test]
    fn only_trailing_path_slashes_make_duplicates() {
        let tabs = [
            tab("slash", "https://a.test/x?q=/", 1),
            tab("empty", "https://a.test/x?q=", 2),
            tab("route-slash", "https://a.test/#/search?q=/", 3),
            tab("route-empty", "https://a.test/#/search?q=", 4),
            tab("path", "https://a.test/x", 5),
            tab("path-copy", "https://a.test/x/", 1),
            tab("query", "https://a.test/x?q=1", 6),
            tab("query-copy", "https://a.test/x/?q=1", 1),
            tab("route-copy", "https://a.test/#/search/?q=/", 0),
        ];
        assert_eq!(
            duplicate_ids(&tabs, None),
            vec!["path-copy", "query-copy", "route-copy"]
        );
    }

    #[test]
    fn the_selected_copy_stays_and_others_close_in_order() {
        let tabs = [
            tab("a", "https://a.test/", 5),
            tab("b", "https://b.test/", 9),
            tab("c", "https://a.test", 1),
            tab("d", "https://a.test/#", 3),
        ];
        assert_eq!(duplicate_ids(&tabs, Some("c")), vec!["a", "d"]);
        assert_eq!(duplicate_ids(&tabs, Some("b")), vec!["c", "d"]);
    }

    #[test]
    fn tabs_on_different_screens_of_one_web_app_are_not_duplicates() {
        let tabs = [
            tab("inbox", "https://mail.test/mail/u/0/#inbox", 9),
            tab("spam", "https://mail.test/mail/u/0/#spam", 5),
            tab("mail", "https://mail.test/mail/u/0/#inbox/FMfcgz", 4),
            tab("copy", "https://mail.test/mail/u/0/#inbox", 2),
            tab("wiki", "https://wiki.test/Cat#History", 3),
            tab("top", "https://wiki.test/Cat", 1),
        ];
        assert_eq!(duplicate_ids(&tabs, Some("inbox")), vec!["copy"]);
        assert_eq!(duplicate_ids(&tabs[..3], Some("inbox")), Vec::<&str>::new());
    }

    #[test]
    fn the_most_recent_copy_stays_and_the_first_wins_a_tie() {
        let tabs = [
            tab("a", "https://a.test/", 4),
            tab("b", "https://a.test/", 4),
            tab("c", "https://a.test/", 2),
        ];
        assert_eq!(duplicate_ids(&tabs, None), vec!["b", "c"]);
    }

    #[test]
    fn a_held_copy_keeps_the_page_and_every_loose_copy_closes() {
        let tabs = [
            DuplicateCandidate {
                held: true,
                ..tab("a", "https://a.test/", 1)
            },
            tab("b", "https://a.test/", 9),
            tab("c", "https://c.test/", 2),
            tab("e", "", 2),
            tab("f", "", 3),
        ];
        assert_eq!(duplicate_ids(&tabs, None), vec!["b"]);
        assert_eq!(duplicate_ids(&tabs[..1], None), Vec::<&str>::new());
    }
}
