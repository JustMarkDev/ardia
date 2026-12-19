fn percent_encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&byte) {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn encoded_segments(url: &mut String, rest: &str, separators: &[char]) -> bool {
    let mut has_segment = false;
    for segment in rest.split(separators) {
        if !segment.is_empty() {
            has_segment = true;
            url.push('/');
            url.push_str(&percent_encode_path_segment(segment));
        }
    }
    has_segment
}

fn canonical(url: &str) -> Option<String> {
    ::url::Url::parse(url).ok().map(String::from)
}

fn has_drive_prefix(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

fn windows_drive_file_url(raw: &str) -> Option<String> {
    if !has_drive_prefix(raw) {
        return None;
    }
    let bytes = raw.as_bytes();
    let drive = char::from(bytes[0]).to_ascii_uppercase();
    let rest = &raw[3..];
    let trailing = rest.ends_with(['\\', '/']);
    let mut url = format!("file:///{drive}:");
    let has_segment = encoded_segments(&mut url, rest, &['\\', '/']);
    if trailing || !has_segment {
        url.push('/');
    }
    canonical(&url)
}

fn windows_unc_parts(rest: &str) -> Option<String> {
    let mut parts = rest.splitn(2, ['\\', '/']);
    let host = parts.next()?;
    if host.is_empty() || host == "." || host == "?" {
        return None;
    }
    let mut url = format!("file://{host}");
    if !encoded_segments(&mut url, parts.next()?, &['\\', '/']) {
        return None;
    }
    if rest.ends_with(['\\', '/']) {
        url.push('/');
    }
    canonical(&url)
}

fn windows_unc_file_url(raw: &str) -> Option<String> {
    if let Some(unc) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\\?\unc\"))
    {
        return windows_unc_parts(unc);
    }
    if let Some(extended) = raw.strip_prefix(r"\\?\") {
        return windows_drive_file_url(extended);
    }
    windows_unc_parts(raw.strip_prefix(r"\\")?)
}

fn posix_file_url(raw: &str) -> Option<String> {
    if !raw.starts_with('/') || raw.starts_with("//") {
        return None;
    }
    let mut url = String::from("file://");
    encoded_segments(&mut url, raw, &['/']);
    if raw.ends_with('/') {
        url.push('/');
    }
    canonical(&url)
}

pub fn file_url_of_path(raw: &str) -> Option<String> {
    windows_drive_file_url(raw)
        .or_else(|| windows_unc_file_url(raw))
        .or_else(|| posix_file_url(raw))
}

pub fn directory_file_url_of_path(raw: &str) -> Option<String> {
    file_url_of_path(raw).map(|url| if url.ends_with('/') { url } else { url + "/" })
}

pub fn last_path_component(raw: &str) -> &str {
    let separators: &[char] = if has_drive_prefix(raw) || raw.starts_with(r"\\") {
        &['\\', '/']
    } else {
        &['/']
    };
    raw.split(separators)
        .rfind(|part| !part.is_empty())
        .unwrap_or_default()
}

pub fn is_local_file_url(url: &str) -> bool {
    url.get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:///"))
        && url[8..].chars().next().is_some_and(|c| c != '/')
}

fn names_a_host(raw: &str) -> bool {
    raw.strip_prefix(r"\\")
        .is_some_and(|rest| match rest.strip_prefix(r"?\") {
            Some(extended) => windows_drive_file_url(extended).is_none(),
            None => true,
        })
}

pub fn local_file_url_of_path(raw: &str) -> Option<String> {
    if names_a_host(raw) {
        return None;
    }
    file_url_of_path(raw).filter(|url| is_local_file_url(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_paths_become_encoded_file_urls() {
        assert_eq!(
            file_url_of_path("/Users/me/My File#1.html").as_deref(),
            Some("file:///Users/me/My%20File%231.html")
        );
        assert_eq!(
            file_url_of_path("/tmp/a b/c#d.html").as_deref(),
            Some("file:///tmp/a%20b/c%23d.html")
        );
        assert_eq!(
            file_url_of_path("/Users/me/Résumé 日本.pdf").as_deref(),
            Some("file:///Users/me/R%C3%A9sum%C3%A9%20%E6%97%A5%E6%9C%AC.pdf")
        );
        assert_eq!(
            file_url_of_path("/tmp/100%?q.png").as_deref(),
            Some("file:///tmp/100%25%3Fq.png")
        );
        assert_eq!(
            file_url_of_path("/tmp/line\nbreak.txt").as_deref(),
            Some("file:///tmp/line%0Abreak.txt")
        );
        assert_eq!(file_url_of_path("/").as_deref(), Some("file:///"));
        assert_eq!(
            file_url_of_path("/tmp/folder/").as_deref(),
            Some("file:///tmp/folder/")
        );
        assert_eq!(
            file_url_of_path("/tmp/../etc/hosts").as_deref(),
            Some("file:///etc/hosts")
        );
    }

    #[test]
    fn windows_drive_and_unc_paths_become_file_urls() {
        assert_eq!(
            file_url_of_path(r"C:\Users\alice\page.html").as_deref(),
            Some("file:///C:/Users/alice/page.html")
        );
        assert_eq!(
            file_url_of_path(r"c:\Users\alice\My Docs\a#b?c%20.html").as_deref(),
            Some("file:///C:/Users/alice/My%20Docs/a%23b%3Fc%2520.html")
        );
        assert_eq!(
            file_url_of_path("D:/notes/guide.xhtml").as_deref(),
            Some("file:///D:/notes/guide.xhtml")
        );
        assert_eq!(file_url_of_path(r"E:\").as_deref(), Some("file:///E:/"));
        assert_eq!(
            file_url_of_path(r"\\?\C:\Users\alice\index.htm").as_deref(),
            Some("file:///C:/Users/alice/index.htm")
        );
        assert_eq!(
            file_url_of_path(r"\\fileserver\share\My Page.html").as_deref(),
            Some("file://fileserver/share/My%20Page.html")
        );
        assert_eq!(
            file_url_of_path(r"\\?\UNC\fileserver\share\index.html").as_deref(),
            Some("file://fileserver/share/index.html")
        );
    }

    #[test]
    fn directory_paths_become_file_urls_ending_in_one_slash() {
        for (raw, url) in [
            ("/Users/me/My Projects", "file:///Users/me/My%20Projects/"),
            ("/", "file:///"),
            ("/tmp/folder/", "file:///tmp/folder/"),
            ("/tmp/a#b?c%20d", "file:///tmp/a%23b%3Fc%2520d/"),
            (r"C:\Users\me\Projects", "file:///C:/Users/me/Projects/"),
            (r"C:\", "file:///C:/"),
            (r"C:\Users\me\Projects\", "file:///C:/Users/me/Projects/"),
            (r"\\?\C:\Users\me\Projects", "file:///C:/Users/me/Projects/"),
            (r"\\server\share", "file://server/share/"),
            (r"\\server\share\dir", "file://server/share/dir/"),
            (r"\\server\share\dir\", "file://server/share/dir/"),
            (r"\\?\UNC\server\share\dir", "file://server/share/dir/"),
        ] {
            assert_eq!(
                directory_file_url_of_path(raw).as_deref(),
                Some(url),
                "{raw:?}"
            );
        }
        for raw in ["", "relative/dir", "C:", r"\\server", "//double/slash"] {
            assert_eq!(directory_file_url_of_path(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn last_path_component_splits_on_backslashes_only_for_windows_paths() {
        for (raw, name) in [
            (r"/tmp/Team\Links", r"Team\Links"),
            ("/Users/me/Projects/", "Projects"),
            (r"C:\Users\me\Projects", "Projects"),
            (r"C:\Users\me\Projects\", "Projects"),
            ("D:/notes/Projects", "Projects"),
            (r"\\server\share\Projects", "Projects"),
            (r"\\?\C:\Users\me\Projects", "Projects"),
            (r"\\?\UNC\server\share\Projects", "Projects"),
            ("/", ""),
        ] {
            assert_eq!(last_path_component(raw), name, "{raw:?}");
        }
    }

    #[test]
    fn relative_and_hostless_paths_have_no_file_url() {
        for raw in [
            "",
            "relative.html",
            "./a.pdf",
            "//double/slash",
            r"\\",
            r"\\server",
            r"\\server\",
            r"\\.\pipe\x",
            "C:",
            "C:relative",
        ] {
            assert_eq!(file_url_of_path(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn only_hostless_file_urls_count_as_local() {
        assert_eq!(
            local_file_url_of_path(r"C:\a.pdf").as_deref(),
            Some("file:///C:/a.pdf")
        );
        assert_eq!(
            local_file_url_of_path("/a.pdf").as_deref(),
            Some("file:///a.pdf")
        );
        assert_eq!(local_file_url_of_path(r"\\fileserver\share\a.pdf"), None);
        assert_eq!(local_file_url_of_path(r"\\localhost\share\doc.pdf"), None);
        assert_eq!(
            local_file_url_of_path(r"\\?\UNC\localhost\share\doc.pdf"),
            None
        );
        assert_eq!(
            local_file_url_of_path(r"\\?\C:\doc.pdf").as_deref(),
            Some("file:///C:/doc.pdf")
        );
        assert!(is_local_file_url("FILE:///a"));
        assert!(!is_local_file_url("file:////a"));
        assert!(!is_local_file_url("file://host/a"));
        assert!(!is_local_file_url("https://a.test/"));
    }
}
