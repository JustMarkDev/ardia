#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkCopy {
    pub url: String,
    pub removed_tracker: bool,
}

pub fn link_copy(address: &str) -> Option<LinkCopy> {
    if address.is_empty() {
        return None;
    }
    let url = ardia_state::omnibox::url::clean_url(address);
    let removed_tracker = url != address;
    Some(LinkCopy {
        url,
        removed_tracker,
    })
}

pub fn note_copied(copy: &LinkCopy) {
    ardia_telemetry::counts::count("url_copies_from_webkit_menu");
    if copy.removed_tracker {
        ardia_telemetry::counts::count("url_copies_cleaned");
    }
}

pub fn page_menu_link_copy(address: &str) -> Option<String> {
    let copy = link_copy(address)?;
    if copy.removed_tracker {
        ardia_telemetry::counts::count("url_copies_cleaned");
    }
    Some(copy.url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_link_address_removes_trackers_and_says_so() {
        let copy = link_copy("https://shop.example/item?utm_source=news&id=7").expect("copy");
        assert!(!copy.url.contains("utm_source"), "{}", copy.url);
        assert!(copy.url.contains("id=7"));
        assert!(copy.removed_tracker);
        let plain = link_copy("https://shop.example/item?id=7").expect("copy");
        assert_eq!(plain.url, "https://shop.example/item?id=7");
        assert!(!plain.removed_tracker);
        assert_eq!(link_copy(""), None);
    }
}
