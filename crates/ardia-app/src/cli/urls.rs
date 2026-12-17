use std::path::Path;

fn looks_like_url(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    ["http://", "https://", "file://", "about:", "ardia://"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn percent_encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
            )
        {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn windows_drive_file_url(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return None;
    }
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let rest = &raw[3..];
    let trailing = rest.ends_with('\\') || rest.ends_with('/');
    let mut url = format!("file:///{drive}:");
    for segment in rest.split(['\\', '/']) {
        if !segment.is_empty() {
            url.push('/');
            url.push_str(&percent_encode_path_segment(segment));
        }
    }
    if trailing || url.ends_with(':') {
        url.push('/');
    }
    url::Url::parse(&url).ok().map(String::from)
}

fn windows_unc_parts(rest: &str) -> Option<String> {
    let mut parts = rest.split(['\\', '/']);
    let host = parts.next()?;
    if host.is_empty() || host == "." || host == "?" {
        return None;
    }
    let trailing = rest.ends_with('\\') || rest.ends_with('/');
    let mut url = format!("file://{host}");
    let mut has_path = false;
    for segment in parts {
        if !segment.is_empty() {
            has_path = true;
            url.push('/');
            url.push_str(&percent_encode_path_segment(segment));
        }
    }
    if !has_path {
        return None;
    }
    if trailing {
        url.push('/');
    }
    url::Url::parse(&url).ok().map(String::from)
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
    let rest = raw.strip_prefix(r"\\")?;
    windows_unc_parts(rest)
}

fn local_path_to_file_url(raw: &str) -> Option<String> {
    if let Some(url) = windows_drive_file_url(raw) {
        return Some(url);
    }
    if let Some(url) = windows_unc_file_url(raw) {
        return Some(url);
    }
    if raw.starts_with('/') && !raw.starts_with("//") {
        return url::Url::from_file_path(Path::new(raw))
            .ok()
            .map(String::from);
    }
    None
}

pub(super) fn open_url_arg(arg: &str) -> Option<String> {
    if looks_like_url(arg) {
        return Some(arg.to_owned());
    }
    local_path_to_file_url(arg)
}
