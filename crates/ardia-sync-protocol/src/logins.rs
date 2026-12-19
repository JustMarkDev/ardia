pub const LONGEST_SEALED: usize = 8192;
pub const PASSWORD_PREFIX: &str = "pws:";

#[must_use]
pub fn login_key(origin: &str, username: &str) -> String {
    format!("{PASSWORD_PREFIX}{origin}\n{username}")
}

#[must_use]
pub fn login_origin(realm: &str) -> Option<String> {
    let origin = realm.strip_suffix('/').unwrap_or(realm);
    let rest = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    (!rest.is_empty() && !rest.chars().any(|c| c == '/' || c.is_whitespace()))
        .then(|| origin.to_owned())
}

fn is_base64_body(s: &str) -> bool {
    let trimmed = s.trim_end_matches('=');
    let padding = s.len() - trimmed.len();
    !trimmed.is_empty()
        && padding <= 2
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

#[must_use]
pub fn is_seal(s: &str) -> bool {
    let length = s.encode_utf16().count();
    (4..=LONGEST_SEALED).contains(&length) && length.is_multiple_of(4) && is_base64_body(s)
}

fn host_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    let edge = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_';
    match (bytes.first(), bytes.last()) {
        (Some(first), Some(last)) => {
            bytes.len() <= 63
                && edge(first)
                && edge(last)
                && bytes.iter().all(|b| edge(b) || *b == b'-')
        }
        _ => false,
    }
}

fn dotted_quad(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            (1..=3).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
        })
}

#[must_use]
pub fn fillable_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("https://") else {
        return false;
    };
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (rest, None),
    };
    let host_length = host.encode_utf16().count();
    if !(1..=253).contains(&host_length)
        || host
            .chars()
            .any(|c| matches!(c, '/' | ':' | '@') || c.is_whitespace() || c == '\u{feff}')
    {
        return false;
    }
    if let Some(port) = port {
        let valid = (1..=5).contains(&port.len())
            && port.bytes().all(|b| b.is_ascii_digit())
            && !port.starts_with('0');
        if !valid || !port.parse::<u32>().is_ok_and(|p| p <= 65_535) || port == "443" {
            return false;
        }
    }
    let trimmed = host.strip_suffix('.').unwrap_or(host);
    let labels: Vec<&str> = trimmed.split('.').collect();
    if !labels.iter().all(|l| host_label(l)) {
        return false;
    }
    let last = labels.last().copied().unwrap_or_default();
    let numeric = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
    let hexish = last.strip_prefix("0x").is_some_and(|h| {
        h.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    if numeric || hexish {
        return dotted_quad(host)
            && labels
                .iter()
                .all(|l| l.parse::<u32>().is_ok_and(|n| n <= 255));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_origins_keys_and_seals_validate_strictly() {
        assert_eq!(login_key("https://a.com", "ann"), "pws:https://a.com\nann");
        assert_eq!(login_origin("https://a.com/"), Some("https://a.com".into()));
        assert_eq!(
            login_origin("http://localhost:8080"),
            Some("http://localhost:8080".into())
        );
        assert_eq!(login_origin("https://a.com/path"), None);
        assert_eq!(login_origin("android://x"), None);

        assert!(is_seal("c3RhbGU="));
        assert!(!is_seal("c3RhbGU"));
        assert!(!is_seal("===="));
        assert!(!is_seal("ab=c"));
        assert!(!is_seal(&"a".repeat(LONGEST_SEALED + 4)));

        assert!(fillable_origin("https://example.com"));
        assert!(fillable_origin("https://example.com:8443"));
        assert!(fillable_origin("https://192.168.1.1"));
        assert!(!fillable_origin("http://example.com"));
        assert!(!fillable_origin("https://example.com:443"));
        assert!(!fillable_origin("https://example.com/path"));
        assert!(!fillable_origin("https://999.1.1.1"));
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(7)]
fn short_seals_have_only_terminal_padding() {
    let bytes = kani::any::<[u8; 4]>();
    kani::assume(bytes.is_ascii());
    let s = std::str::from_utf8(&bytes).unwrap();
    let body = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/');
    let [a, b, c, d] = bytes;
    assert_eq!(
        is_seal(s),
        body(a) && body(b) && (body(c) && (body(d) || d == b'=') || c == b'=' && d == b'=')
    );
}

#[test]
fn padding_and_unicode_at_every_seal_position() {
    let alphabet = ["A", "9", "+", "/", "=", "!", "文"];
    for a in alphabet {
        for b in alphabet {
            for c in alphabet {
                for d in alphabet {
                    let s = [a, b, c, d].concat();
                    let body = s.trim_end_matches('=');
                    let valid = body.len() >= 2
                        && body.bytes().all(|b| matches!(b, b'A' | b'9' | b'+' | b'/'));
                    assert_eq!(is_seal(&s), valid, "{s}");
                }
            }
        }
    }
}
