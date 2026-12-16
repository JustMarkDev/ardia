const HANDED_OFF_SCHEMES: [&str; 3] = ["mailto", "https", "http"];

fn external_link(link: &str) -> Option<url::Url> {
    let parsed = url::Url::parse(link.trim()).ok()?;
    let handed_off = HANDED_OFF_SCHEMES.contains(&parsed.scheme());
    let addressed = parsed.scheme() == "mailto" || parsed.host_str().is_some_and(|h| !h.is_empty());
    (handed_off && addressed).then_some(parsed)
}

#[cfg(not(target_os = "macos"))]
pub fn open_link(link: &str, background: bool) {
    if !background
        && !external_link(link)
            .is_some_and(|url| super::os::open(std::path::Path::new(url.as_str())))
    {
        log::info!("the desktop couldn't open an external link");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hands_web_and_mail_links_to_the_desktop() {
        for link in [
            "mailto:?subject=Ardia&body=https%3A%2F%2Fardia.dev",
            "https://ardia.dev/download",
            " http://example.com/ ",
        ] {
            assert!(super::external_link(link).is_some(), "{link}");
        }
    }

    #[test]
    fn refuses_links_a_desktop_opener_would_run_or_read_locally() {
        for link in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "x-apple.systempreferences:com.apple.preferences.AppleIDPrefPane",
            "--help",
            "https://",
            "data:text/html,hi",
            "",
        ] {
            assert!(super::external_link(link).is_none(), "{link}");
        }
    }

    #[test]
    fn hands_off_the_normalized_link_so_spaces_never_reach_the_opener() {
        let parsed = super::external_link("  https://ardia.dev/a b ").map(|u| u.to_string());
        assert_eq!(parsed.as_deref(), Some("https://ardia.dev/a%20b"));
    }
}
