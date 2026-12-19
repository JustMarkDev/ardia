//! Links to the web and to e-mail addresses: what may open, and how one is named in a pill or a
//! consent dialog. Pure string work, shared by the desktop and the phones' C interface
//! (`crates/ffi`), so every app allows and names a link the same way. Opening one stays the
//! platform's own work.

/// The schemes opened.
const SCHEMES: [&str; 3] = ["http://", "https://", "mailto:"];

/// Whether `uri` is a link this app opens: no control, space or format characters (bidi overrides
/// and zero-width characters reorder or hide what the pill shows), and a mail link only with a
/// subject, body and addressees (never a header that attaches a file).
pub fn allowed(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    // A raw '\' ends the host for every browser (WHATWG treats it as '/'), so a URI carrying one
    // can open a different host than the pill shows; refuse it (writers encode it as %5C).
    let backslash_ok = lower.starts_with("mailto:") || !uri.contains('\\');
    uri.len() <= 8192
        && !uri.chars().any(|c| c.is_control() || c.is_whitespace() || format_char(c))
        && SCHEMES.iter().any(|s| lower.starts_with(s) && lower.len() > s.len())
        && backslash_ok
        && (!lower.starts_with("mailto:") || mail_headers_ok(uri))
}

fn mail_headers_ok(uri: &str) -> bool {
    let Some((_, query)) = uri.split_once('?') else { return true };
    query.split('&').all(|h| {
        let key = decode(h.split('=').next().unwrap_or("")).to_ascii_lowercase();
        matches!(key.as_str(), "subject" | "body" | "cc" | "bcc" | "to" | "")
    })
}

/// Percent-decoded, for reading a mail header's name.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%' && i + 2 < b.len()).then(|| std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        if let Some(v) = hex {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Unicode's format characters (category Cf): bidi controls, zero-width characters, tags.
fn format_char(c: char) -> bool {
    matches!(c as u32,
        0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// How a link is shown in full, for a consent dialog: a web link's host as the system will
/// resolve it (punycode for letters outside ASCII), with any user name before it reduced to
/// `…@` (it can push the host out of sight), and control and format characters written as
/// `\u{…}`. Never truncated: a script's link can carry the form's own text in its query or
/// fragment, and the pill's 120 characters would cut that off.
pub fn display_full(uri: &str) -> String {
    let (head, rest) = shown_parts(uri);
    head + &rest
}

/// How a link is shown (the hover pill), at most about 120 characters: [`display_full`], cut to
/// fit with `…` where it must be.
pub fn display(uri: &str) -> String {
    let (head, rest) = shown_parts(uri);
    let room = 120usize.saturating_sub(head.chars().count()).max(1);
    let rest: String = if rest.chars().count() > room { rest.chars().take(room - 1).chain(['\u{2026}']).collect() } else { rest };
    head + &rest
}

/// A link's shown authority, then everything after it: what `display` cuts and `display_full`
/// keeps whole.
fn shown_parts(uri: &str) -> (String, String) {
    let lower = uri.to_ascii_lowercase();
    let scheme = ["https://", "http://"].into_iter().find(|s| lower.starts_with(s));
    match scheme {
        Some(s) => {
            let after = &uri[s.len()..];
            // A raw '\' ends the authority for a browser too (it reads it as '/'), so it ends it here.
            let end = after.find(['/', '?', '#', '\\']).unwrap_or(after.len());
            let (authority, path) = after.split_at(end);
            let (user, hostport) = match authority.rsplit_once('@') {
                Some((_, h)) => ("\u{2026}@", h),
                None => ("", authority),
            };
            let host: Vec<String> = hostport.to_lowercase().split('.').map(|l| if l.is_ascii() { l.to_string() } else { punycode(l).map(|p| format!("xn--{p}")).unwrap_or_else(|| l.to_string()) }).collect();
            (format!("{}{user}{}", &uri[..s.len()], escape(&host.join("."))), escape(path))
        }
        None => (String::new(), escape(uri)),
    }
}

/// The host a media consent dialog shows, in full: the host of a remote clip's URL, never the
/// raw string and never the pill's 120-character truncation (a 40-character IDN host is what a truncated pill
/// would hide). `None` for anything that isn't a web link this app asks about:
///
/// * not `http://` or `https://` (no `mailto:`, `file:`, `data:` or a relative string);
/// * any control, space or format character (bidi overrides reorder a dialog's words);
/// * userinfo (`@` before the first `/`): a media URL has no legitimate credentials, and `…@`
///   still hides which side of the `@` is the host;
/// * an empty host, an empty or non-numeric port, or a bad bracketed IPv6 literal.
///
/// The host is punycoded per label exactly as [`display`] does it, so a look-alike shows its
/// `xn--` form, and lowercased; a non-default port is kept (`:8443`), the scheme's own is not.
pub fn display_host(uri: &str) -> Option<String> {
    if uri.len() > 8192 || uri.chars().any(|c| c.is_control() || c.is_whitespace() || format_char(c)) {
        return None;
    }
    let lower = uri.to_ascii_lowercase();
    let (scheme, default_port) = if lower.starts_with("https://") {
        ("https://", 443u32)
    } else if lower.starts_with("http://") {
        ("http://", 80)
    } else {
        return None;
    };
    let rest = &uri[scheme.len()..];
    // A raw '\' ends the authority for a browser too (it reads it as '/'), so it ends it here.
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    // A bracketed IPv6 literal keeps its brackets; anything else splits at its one colon.
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (inside, after) = inner.split_once(']')?;
        if inside.is_empty() || !inside.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') {
            return None;
        }
        (format!("[{inside}]"), after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    if host.is_empty() {
        return None;
    }
    let port = match port {
        Some("") => return None,
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            // A port past 65535 is not a port; one the scheme already implies is not shown.
            match p.parse::<u32>().ok().filter(|n| (1..=65535).contains(n)) {
                Some(n) if n == default_port => None,
                Some(n) => Some(n),
                None => return None,
            }
        }
        None => None,
    };
    // ASCII letters only, as the DNS is case-insensitive and a dialog shows one spelling: a
    // non-ASCII label is left as it is and punycoded below.
    let host = host.to_ascii_lowercase();
    let labels: Vec<String> = host.split('.').map(|l| if l.is_ascii() { l.to_string() } else { punycode(l).map(|p| format!("xn--{p}")).unwrap_or_else(|| l.to_string()) }).collect();
    if labels.iter().any(String::is_empty) {
        return None;
    }
    let host = labels.join(".");
    Some(match port {
        Some(p) => format!("{host}:{p}"),
        None => host,
    })
}

/// The host a script's consent dialog names, in the form the resolver sees it: a web link's host
/// with every label outside ASCII in its `xn--` form (`host:port` as the link writes it), or a
/// mail link's address with its domain punycoded; empty for anything else. Never a raw non-ASCII
/// host label, which a homograph could pass off as another site.
pub fn display_host_of(uri: &str) -> String {
    let lower = uri.to_ascii_lowercase();
    if let Some(scheme) = ["https://", "http://"].into_iter().find(|s| lower.starts_with(s)) {
        let rest = &uri[scheme.len()..];
        let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
        // A user name before the '@' isn't the host; the part after the last one is, as `display`
        // shows it.
        let authority = &rest[..end];
        let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        return bound_host(&escape(&ascii_host(hostport)));
    }
    if lower.starts_with("mailto:") {
        // Only the domain is a host: the local part stays as written (and '/' would end the address).
        let rest = &uri["mailto:".len()..];
        let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
        let address = &rest[..end];
        let ascii = match address.rsplit_once('@') {
            Some((local, domain)) => format!("{local}@{}", ascii_host(domain)),
            None => ascii_host(address),
        };
        return bound_host(&escape(&ascii));
    }
    String::new()
}

/// A host shown in a pill or a consent dialog, at most 120 characters: a hostile script or PDF
/// cannot make one unbounded.
const MAX_HOST: usize = 120;

fn bound_host(host: &str) -> String {
    if host.chars().count() <= MAX_HOST {
        return host.to_string();
    }
    host.chars().take(MAX_HOST - 1).chain(['\u{2026}']).collect()
}

/// Why a form-submit destination is refused, and the host to name when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitUrlError {
    /// Plain http:// is refused without confirmation (never sent unencrypted).
    Unencrypted { host: String },
    /// Loopback, private, link-local, CGNAT, ULA, .local, .localhost, .internal, or IPv4-mapped private IPv6.
    PrivateAddress { host: String },
    /// Any scheme other than https:// / http://, malformed URL, userinfo, or raw backslash.
    UnsupportedScheme,
}

/// Whether a form may be submitted to url: only a valid public https:// address, with no user
/// name, raw backslash, control or space character, and no local or private host. Returns the
/// host to show, exactly as display_host_of names it.
pub fn check_submit_url(url: &str) -> Result<String, SubmitUrlError> {
    if url.len() > 8192 || url.chars().any(|c| c.is_control() || c.is_whitespace() || format_char(c)) || url.contains('\\') {
        return Err(SubmitUrlError::UnsupportedScheme);
    }
    let lower = url.to_ascii_lowercase();
    let (scheme, default_port) = if lower.starts_with("https://") {
        ("https://", 443u32)
    } else if lower.starts_with("http://") {
        ("http://", 80)
    } else {
        return Err(SubmitUrlError::UnsupportedScheme);
    };
    let rest = &url[scheme.len()..];
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains('@') {
        return Err(SubmitUrlError::UnsupportedScheme);
    }
    // A bracketed IPv6 literal keeps its brackets; anything else has at most one colon.
    let (raw_host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (inside, after) = inner.split_once(']').ok_or(SubmitUrlError::UnsupportedScheme)?;
        if inside.is_empty() {
            return Err(SubmitUrlError::UnsupportedScheme);
        }
        (format!("[{inside}]"), after.strip_prefix(':'))
    } else {
        if authority.matches(':').count() > 1 {
            return Err(SubmitUrlError::UnsupportedScheme);
        }
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    let host = public_host(&raw_host, port, default_port)?;
    if scheme == "http://" {
        return Err(SubmitUrlError::Unencrypted { host });
    }
    Ok(host)
}

/// A host that isn't local or private, with its port when it isn't the scheme's own.
fn public_host(raw: &str, port: Option<&str>, default_port: u32) -> Result<String, SubmitUrlError> {
    // A trailing dot is the same host to a resolver; it never reaches a dialog.
    let host = raw.trim_end_matches('.');
    if host.is_empty() {
        return Err(SubmitUrlError::UnsupportedScheme);
    }
    let port = match port {
        Some("") => return Err(SubmitUrlError::UnsupportedScheme),
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(SubmitUrlError::UnsupportedScheme);
            }
            match p.parse::<u32>().ok().filter(|n| (1..=65535).contains(n)) {
                Some(n) if n == default_port => None,
                Some(n) => Some(n),
                None => return Err(SubmitUrlError::UnsupportedScheme),
            }
        }
        None => None,
    };
    let shown = |host: &str| {
        let s = match port {
            Some(p) => format!("{host}:{p}"),
            None => host.to_string(),
        };
        bound_host(&s)
    };
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        let ip: std::net::Ipv6Addr = inner.parse().map_err(|_| SubmitUrlError::UnsupportedScheme)?;
        let text = ip.to_string().to_ascii_lowercase();
        if is_blocked_ip(std::net::IpAddr::V6(ip)) {
            return Err(SubmitUrlError::PrivateAddress { host: shown(&format!("[{text}]")) });
        }
        return Ok(shown(&format!("[{text}]")));
    }
    if let Some(ip) = parse_ipv4_loose(host) {
        if is_blocked_ip(std::net::IpAddr::V4(ip)) {
            return Err(SubmitUrlError::PrivateAddress { host: shown(&ip.to_string()) });
        }
        return Ok(shown(&ip.to_string()));
    }
    let labels: Vec<String> = host
        .split('.')
        .map(|label| {
            if label.is_empty() {
                return Err(SubmitUrlError::UnsupportedScheme);
            }
            if label.is_ascii() {
                if !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                    return Err(SubmitUrlError::UnsupportedScheme);
                }
                Ok(label.to_ascii_lowercase())
            } else {
                let ascii = ascii_label(label);
                if ascii.is_empty() || !ascii.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                    return Err(SubmitUrlError::UnsupportedScheme);
                }
                Ok(ascii)
            }
        })
        .collect::<Result<_, _>>()?;
    let host = labels.join(".");
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || [".local", ".localhost", ".internal", ".home.arpa"].iter().any(|suffix| lower.ends_with(suffix)) {
        return Err(SubmitUrlError::PrivateAddress { host: shown(&host) });
    }
    Ok(shown(&host))
}

/// Whether ip is local, private, link-local, CGNAT, multicast, reserved or documented: an address
/// a form must never be submitted to.
pub fn is_blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => blocked_v4(ip),
        std::net::IpAddr::V6(ip) => {
            if ip.is_unspecified() || ip.is_loopback() {
                return true;
            }
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return blocked_v4(mapped);
            }
            let segments = ip.segments();
            // IPv4-compatible ::/96: the last 32 bits are an IPv4 address.
            if segments[..6] == [0, 0, 0, 0, 0, 0] {
                let v4 = std::net::Ipv4Addr::new((segments[6] >> 8) as u8, segments[6] as u8, (segments[7] >> 8) as u8, segments[7] as u8);
                if blocked_v4(v4) {
                    return true;
                }
            }
            // Unique-local (fc00::/7), link-local (fe80::/10), multicast (ff00::/8), documentation
            // (2001:db8::/32).
            (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xff00) == 0xff00
                || (segments[0] == 0x2001 && segments[1] == 0x0db8)
        }
    }
}

/// Parse IPv4 literals including WHATWG/POSIX shorthand, decimal integer, octal and hex forms
/// (`127.1`, `2130706433`, `0x7f000001`, `0177.0.0.1`), so none can slip past the private-IP gate
/// as an ordinary hostname (including in the browser build where resolved IPs cannot be inspected).
fn parse_ipv4_loose(host: &str) -> Option<std::net::Ipv4Addr> {
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        return Some(ip);
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    // Only numeric-looking final labels can be WHATWG IPv4 addresses.
    let last = *parts.last()?;
    parse_ipv4_number(last)?;
    let mut nums = Vec::with_capacity(parts.len());
    for part in &parts {
        nums.push(parse_ipv4_number(part)?);
    }
    for &n in &nums[..nums.len() - 1] {
        if n > 255 {
            return None;
        }
    }
    let tail = *nums.last()?;
    let shift = 8 * (5 - nums.len() as u32);
    if shift < 32 && tail >= (1u64 << shift) {
        return None;
    }
    if shift == 32 && tail > u32::MAX as u64 {
        return None;
    }
    let mut ipv4 = tail as u32;
    for (i, &n) in nums[..nums.len() - 1].iter().enumerate() {
        ipv4 |= (n as u32) << (24 - 8 * i);
    }
    Some(std::net::Ipv4Addr::from(ipv4))
}

fn parse_ipv4_number(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    let (radix, digits) = if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        (16, hex)
    } else if part.starts_with('0') && part.len() > 1 {
        (8, &part[1..])
    } else {
        (10, part)
    };
    if digits.is_empty() {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

fn blocked_v4(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a == 0                                   // 0.0.0.0/8, unspecified
        || a == 10                            // 10.0.0.0/8
        || (a == 100 && b & 0xc0 == 64)       // 100.64.0.0/10, CGNAT
        || a == 127                           // 127.0.0.0/8, loopback
        || (a == 169 && b == 254)             // 169.254.0.0/16, link-local
        || (a == 172 && (b & 0xf0) == 16)     // 172.16.0.0/12
        || (a == 192 && b == 0 && c == 0)     // 192.0.0.0/24
        || (a == 192 && b == 0 && c == 2)     // 192.0.2.0/24, documentation
        || (a == 192 && b == 168)             // 192.168.0.0/16
        || (a == 198 && (b & 0xfe) == 18)     // 198.18.0.0/15
        || (a == 198 && b == 51 && c == 100)  // 198.51.100.0/24, documentation
        || (a == 203 && b == 0 && c == 113)   // 203.0.113.0/24, documentation
        || (a & 0xf0) == 224                  // 224.0.0.0/4, multicast
        || (a & 0xf0) == 240                  // 240.0.0.0/4, reserved and broadcast
}

/// A shown link's host (`display`'s), or the address of a mail link.
pub fn host_of(shown: &str) -> String {
    let rest = shown.split_once("://").map_or(shown, |(_, r)| r);
    let rest = rest.strip_prefix("mailto:").unwrap_or(rest);
    // A raw '\' ends the authority for a browser too (it reads it as '/'), so it ends it here.
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let host = &rest[..end];
    // A web link's user name (`…@`) isn't its host; a mail address is shown whole.
    if shown.contains("://") { host.rsplit('@').next().unwrap_or(host).to_string() } else { host.to_string() }
}

/// `host[:port]` with every DNS label in its ASCII form and ASCII letters lowered; a bracketed
/// IPv6 literal is kept as written.
fn ascii_host(hostport: &str) -> String {
    if let Some(rest) = hostport.strip_prefix('[') {
        return match rest.split_once(']') {
            Some((inside, after)) => format!("[{}]{}", inside.to_ascii_lowercase(), after),
            None => hostport.to_string(),
        };
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (hostport, None),
    };
    let labels: Vec<String> = host.split('.').map(ascii_label).collect();
    match port {
        Some(p) => format!("{}:{p}", labels.join(".")),
        None => labels.join("."),
    }
}

/// One DNS label in its ASCII form: a non-ASCII one becomes `xn--…`; one that can't be encoded
/// becomes empty rather than shown raw, so a look-alike never reaches a dialog as itself.
fn ascii_label(label: &str) -> String {
    // DNS is case-insensitive: one spelling, lower case, before the label is encoded.
    let label = label.to_lowercase();
    if label.is_ascii() {
        return label;
    }
    match punycode(&label) {
        Some(p) if p.is_ascii() => format!("xn--{p}"),
        _ => String::new(),
    }
}

fn escape(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || format_char(c) { format!("\\u{{{:X}}}", c as u32) } else { c.to_string() }).collect()
}

/// RFC 3492 punycode of one label, without its `xn--`.
fn punycode(label: &str) -> Option<String> {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    fn digit(d: u32) -> char {
        (if d < 26 { b'a' + d as u8 } else { b'0' + (d - 26) as u8 }) as char
    }
    fn adapt(delta: u32, points: u32, first: bool) -> u32 {
        let mut delta = if first { delta / 700 } else { delta / 2 };
        delta += delta / points;
        let mut k = 0;
        while delta > ((BASE - TMIN) * TMAX) / 2 {
            delta /= BASE - TMIN;
            k += BASE;
        }
        k + (BASE - TMIN + 1) * delta / (delta + 38)
    }
    let cps: Vec<u32> = label.chars().map(|c| c as u32).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let b = out.len() as u32;
    let mut h = b;
    if b > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias) = (128u32, 0u32, 72u32);
    while (h as usize) < cps.len() {
        let m = *cps.iter().filter(|&&c| c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(h + 1)?)?;
        n = m;
        for &c in &cps {
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias { TMIN } else if k >= bias + TMAX { TMAX } else { k - bias };
                    if q < t {
                        break;
                    }
                    out.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                out.push(digit(q));
                bias = adapt(delta, h + 1, h == b);
                delta = 0;
                h += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A consent dialog shows the whole address, not the pill's 120 characters: a script's link
    /// can carry a form's text past that cut; the user name is still reduced so the host shows.
    #[test]
    fn a_consent_dialog_shows_the_whole_address() {
        let long = format!("https://bank.example/log?email={}&note={}#secret=my_password", "a".repeat(200), "b".repeat(200));
        let shown = display_full(&long);
        assert_eq!(shown, long, "nothing is cut");
        assert!(display(&long).chars().count() <= 120, "the pill still fits");
        assert_eq!(display_full("https://user:pw@bank.example/x?q=1"), "https://…@bank.example/x?q=1");
        assert_eq!(display_full("https://bank.example/\u{202E}fdp"), "https://bank.example/\\u{202E}fdp");
        assert_eq!(display_full("https://b\u{00fc}cher.example/a"), "https://xn--bcher-kva.example/a");
    }
    /// A raw '\' ends the authority for a browser, and the host a dialog names is always ASCII:
    /// the two guards against a link that resolves somewhere else than it reads.
    #[test]
    fn links_never_cross_a_host_boundary_or_show_a_look_alike() {
        assert!(!allowed("https://attacker.example\\@bank.example/"));
        assert!(!allowed("http://a.example\\b"));
        assert!(allowed("https://example.com/%5C"));
        assert!(allowed("mailto:user@example.com"));

        assert_eq!(display_host_of("https://\u{0430}pple.com/"), "xn--pple-43d.com");
        assert_eq!(display_host_of("https://b\u{00fc}cher.example/a"), "xn--bcher-kva.example");
        assert_eq!(display_host_of("https://example.org:8443/a"), "example.org:8443");
        assert_eq!(display_host_of("mailto:user@b\u{00fc}cher.example?subject=x"), "user@xn--bcher-kva.example");
        assert_eq!(display_host_of("https://bank.example\\@evil.example/"), "bank.example");
        assert_eq!(display_host_of("file:///etc/passwd"), "");
        assert_eq!(display("https://bank.example\\@evil.example/"), "https://bank.example\\@evil.example/");
    }

    /// A form submits only to a public https address; every local, private, unencrypted or
    /// non-web destination is refused with the reason a pill names.
    #[test]
    fn form_submits_go_only_to_a_public_https_host() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

        assert_eq!(check_submit_url("https://forms.example.org/submit"), Ok("forms.example.org".into()));
        assert_eq!(check_submit_url("HTTPS://Forms.Example.ORG:8443/a"), Ok("forms.example.org:8443".into()));
        assert_eq!(check_submit_url("https://bücher.example/a"), Ok("xn--bcher-kva.example".into()));
        assert_eq!(check_submit_url("https://example.org./a"), Ok("example.org".into()));

        assert_eq!(
            check_submit_url("http://example.org/submit"),
            Err(SubmitUrlError::Unencrypted { host: "example.org".into() })
        );
        for no in ["mailto:a@example.org", "file:///etc/passwd", "javascript:alert(1)", "data:text/plain,x", "ftp://example.org", "//example.org", "https://"] {
            assert_eq!(check_submit_url(no), Err(SubmitUrlError::UnsupportedScheme), "{no:?}");
        }
        for no in [
            "https://user@example.org/",
            "https://user:secret@example.org/",
            "https://attacker.example\\@bank.example/",
            "https://example.org/a b",
            "https://exa\u{0}mple.org/",
            "https://example.org:port/",
            "https://example.org:70000/",
            "https://exa..mple.org/",
        ] {
            assert_eq!(check_submit_url(no), Err(SubmitUrlError::UnsupportedScheme), "{no:?}");
        }

        let private = |host: &str| Err(SubmitUrlError::PrivateAddress { host: host.into() });
        for (url, host) in [
            ("https://127.0.0.1/", "127.0.0.1"),
            ("https://10.1.2.3/", "10.1.2.3"),
            ("https://100.64.0.1/", "100.64.0.1"),
            ("https://169.254.169.254/latest/meta-data", "169.254.169.254"),
            ("https://172.16.0.1/", "172.16.0.1"),
            ("https://172.31.255.255/", "172.31.255.255"),
            ("https://192.0.0.1/", "192.0.0.1"),
            ("https://192.0.2.1/", "192.0.2.1"),
            ("https://192.168.1.1/", "192.168.1.1"),
            ("https://198.18.0.1/", "198.18.0.1"),
            ("https://198.51.100.1/", "198.51.100.1"),
            ("https://203.0.113.1/", "203.0.113.1"),
            ("https://224.0.0.1/", "224.0.0.1"),
            ("https://240.0.0.1/", "240.0.0.1"),
            ("https://0.0.0.0/", "0.0.0.0"),
            ("https://[::1]/", "[::1]"),
            ("https://[::]/", "[::]"),
            ("https://[fc00::1]/", "[fc00::1]"),
            ("https://[fd12:3456::1]/", "[fd12:3456::1]"),
            ("https://[fe80::1]/", "[fe80::1]"),
            ("https://[ff02::1]/", "[ff02::1]"),
            ("https://[2001:db8::1]/", "[2001:db8::1]"),
            ("https://[::ffff:127.0.0.1]/", "[::ffff:127.0.0.1]"),
            ("https://[::ffff:192.168.1.1]/", "[::ffff:192.168.1.1]"),
            ("https://[::10.0.0.1]/", "[::a00:1]"),
            ("https://localhost/", "localhost"),
            ("https://LOCALHOST./", "localhost"),
            ("https://printer.local/", "printer.local"),
            ("https://app.localhost/", "app.localhost"),
            ("https://intranet.internal/", "intranet.internal"),
            ("https://nas.home.arpa/", "nas.home.arpa"),
            ("https://127.1/", "127.0.0.1"),
            ("https://2130706433/", "127.0.0.1"),
            ("https://0x7f000001/", "127.0.0.1"),
            ("https://0177.0.0.1/", "127.0.0.1"),
        ] {
            assert_eq!(check_submit_url(url), private(host), "{url}");
        }
        assert_eq!(check_submit_url("http://192.168.1.1/"), private("192.168.1.1"));

        for (ip, blocked) in [
            (IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), false),
            (IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), false),
            (IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), true),
            (IpAddr::V4(Ipv4Addr::new(100, 127, 255, 255)), true),
            (IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1)), false),
            (IpAddr::V6(Ipv6Addr::LOCALHOST), true),
            (IpAddr::V6(Ipv6Addr::UNSPECIFIED), true),
            (IpAddr::V6("::ffff:8.8.8.8".parse().unwrap()), false),
            (IpAddr::V6("::ffff:10.0.0.1".parse().unwrap()), true),
            (IpAddr::V6("::8.8.8.8".parse().unwrap()), false),
            (IpAddr::V6("::10.0.0.1".parse().unwrap()), true),
            (IpAddr::V6("2001:db8::1".parse().unwrap()), true),
            (IpAddr::V6("2606:4700:4700::1111".parse().unwrap()), false),
        ] {
            assert_eq!(is_blocked_ip(ip), blocked, "{ip}");
        }
    }

    /// A hostile document cannot make a displayed host unbounded.
    #[test]
    fn a_displayed_host_is_bounded() {
        let uri = format!("https://{}/", "a".repeat(300));
        let host = display_host_of(&uri);
        assert_eq!(host.chars().count(), 120);
        assert!(host.ends_with('\u{2026}'));
        assert_eq!(display_host_of("mailto:x@example.org"), "x@example.org");
        let long_submit = format!("https://{}.example/", "a".repeat(160));
        let shown = check_submit_url(&long_submit).unwrap();
        assert_eq!(shown.chars().count(), MAX_HOST);
        assert!(shown.ends_with('\u{2026}'));
    }
}
