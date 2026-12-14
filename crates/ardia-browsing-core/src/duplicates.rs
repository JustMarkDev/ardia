use std::collections::{HashMap, HashSet};

#[must_use]
pub fn same_page_key(url: &str) -> &str {
    let page = match url.split_once('#') {
        Some((_, fragment)) if fragment.starts_with('/') || fragment.starts_with("!/") => url,
        Some((page, _)) => page,
        None => url,
    };
    page.strip_suffix('/').unwrap_or(page)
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
    let mut pages: HashMap<&str, SamePage<'a>> = HashMap::new();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tab<'a>(id: &'a str, url: &'a str, last_active: i64) -> DuplicateCandidate<'a> {
        DuplicateCandidate {
            id,
            url,
            last_active,
            held: false,
        }
    }

    #[test]
    fn page_keys_ignore_the_fragment_and_a_trailing_slash() {
        assert_eq!(same_page_key("https://a.test/x/#top"), "https://a.test/x");
        assert_eq!(same_page_key("https://a.test/"), "https://a.test");
        assert_eq!(
            same_page_key("https://a.test/x?y=1"),
            "https://a.test/x?y=1"
        );
        assert_eq!(
            same_page_key("https://a.test/#/inbox"),
            "https://a.test/#/inbox"
        );
        assert_ne!(
            same_page_key("https://a.test/#!/a"),
            same_page_key("https://a.test/#!/b")
        );
    }

    #[test]
    fn the_selected_copy_stays_and_others_close_in_order() {
        let tabs = [
            tab("a", "https://a.test/", 5),
            tab("b", "https://b.test/", 9),
            tab("c", "https://a.test/#2", 1),
            tab("d", "https://a.test", 3),
        ];
        assert_eq!(duplicate_ids(&tabs, Some("c")), vec!["a", "d"]);
        assert_eq!(duplicate_ids(&tabs, Some("b")), vec!["c", "d"]);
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
