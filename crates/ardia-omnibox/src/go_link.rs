const HOST: &str = "go";

pub(crate) fn is_go_link(name: &str, path: &str) -> bool {
    name == HOST
        && path
            .strip_prefix('/')
            .is_some_and(|slug| !slug.is_empty() && !slug.starts_with('/'))
}

#[cfg(kani)]
mod proofs {
    #[kani::proof]
    #[kani::unwind(5)]
    fn a_go_link_is_the_host_go_and_a_slug_that_is_not_empty_or_a_second_slash() {
        let bytes: [u8; 3] = kani::any();
        for byte in &bytes {
            kani::assume(matches!(byte, b'g' | b'o' | b'/' | b' '));
        }
        let len: usize = kani::any();
        kani::assume(len <= bytes.len());
        let path = std::str::from_utf8(&bytes[..len]).unwrap();
        let slugged = len >= 2 && bytes[0] == b'/' && bytes[1] != b'/';
        assert_eq!(super::is_go_link("go", path), slugged);
        assert!(!super::is_go_link("og", path));
        assert!(!super::is_go_link("", path));
    }
}

#[cfg(test)]
mod tests {
    use crate::url::fixup_url;

    fn words(alphabet: &[char], longest: usize) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut layer = vec![String::new()];
        for _ in 0..longest {
            layer = layer
                .iter()
                .flat_map(|word| alphabet.iter().map(move |letter| format!("{word}{letter}")))
                .collect();
            all.extend(layer.iter().cloned());
        }
        all
    }

    #[test]
    fn every_go_slug_without_a_space_or_leading_slash_opens_over_http() {
        let alphabet = ['g', 'O', 'x', '-', '_', '.', ':', '?', '#', '/', ' ', '8'];
        for host in ["go", "GO", "Go"] {
            for slug in words(&alphabet, 4) {
                let typed = format!("{host}/{slug}");
                let kept = slug.trim_end();
                let url = fixup_url(&typed);
                if kept.contains(' ') {
                    assert_eq!(url, None, "{typed:?}");
                } else if !kept.starts_with('/') {
                    assert_eq!(url, Some(format!("http://{host}/{kept}")), "{typed:?}");
                }
            }
        }
    }

    #[test]
    fn a_second_slash_or_another_one_word_host_stays_a_search() {
        for slug in words(&['g', 'o', 'x', '-', '_', '.'], 3) {
            if slug.is_empty() {
                continue;
            }
            assert_eq!(fixup_url(&format!("go//{slug}")), None, "go//{slug}");
            for host in words(&['g', 'o', 'x'], 3) {
                if !host.is_empty() && host != "go" {
                    assert_eq!(fixup_url(&format!("{host}/{slug}")), None, "{host}/{slug}");
                }
            }
        }
    }
}
