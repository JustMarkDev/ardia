use ardia_omnibox::url::{display_host, is_ipv4};

pub const MAX_LINK_TEXT: usize = 2048;
const MAX_LINK_UNWRAPS: usize = 3;
const URI_RESERVED: &[u8] = b";/?:@&=+$,#";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkCondition {
    Any,
    Site(String),
    Pattern(String),
    Contains(String),
    Equals(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchSpec {
    all: bool,
    schemes: Vec<&'static str>,
    host: String,
    sub: bool,
    port: Option<String>,
    file: bool,
    path: String,
}

#[must_use]
pub fn site_host(input: &str) -> Option<String> {
    let typed = input.trim().to_lowercase();
    if typed.is_empty() {
        return None;
    }
    let text = if typed.contains("://") {
        url::Url::parse(&typed).ok()?.host_str()?.to_owned()
    } else {
        typed.split(['/', '?', '#']).next().unwrap_or("").to_owned()
    };
    let text = text
        .strip_prefix("*.")
        .unwrap_or(&text)
        .trim_end_matches('.');
    if text.is_empty() || text.contains(['*', '%', ' ', '@', ':']) {
        return None;
    }
    let host = url::Url::parse(&format!("http://{text}/"))
        .ok()?
        .host_str()?
        .to_owned();
    Some(host)
}

fn is_scheme_text(scheme: &str) -> bool {
    scheme
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

fn link_text(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    let rest = match lower.split_once("://") {
        Some((scheme, rest))
            if is_scheme_text(scheme) && lower.starts_with(|c: char| c.is_ascii_alphabetic()) =>
        {
            rest.to_owned()
        }
        _ => lower.clone(),
    };
    rest.strip_prefix("www.").map(str::to_owned).unwrap_or(rest)
}

fn page_of(url: &url::Url) -> String {
    let host = url.host_str().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    let port = url.port().map_or_else(String::new, |p| format!(":{p}"));
    format!("{host}{port}{}", url.path())
        .to_lowercase()
        .trim_end_matches('/')
        .to_owned()
}

fn web_address(text: &str) -> Option<url::Url> {
    url::Url::parse(text).ok().filter(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
    })
}

fn exact_address(text: &str) -> Option<String> {
    let raw = text.trim();
    if raw.contains(['?', '#']) {
        return None;
    }
    let schemed = raw
        .split_once("://")
        .is_some_and(|(scheme, _)| is_scheme_text(scheme));
    let url = web_address(&if schemed {
        raw.to_owned()
    } else {
        format!("http://{raw}")
    })?;
    (url.username().is_empty() && url.password().is_none()).then(|| page_of(&url))
}

#[must_use]
pub fn link_text_problem(equals: bool, text: &str) -> Option<&'static str> {
    let t = link_text(text);
    if t.chars()
        .all(|c| c.is_whitespace() || "/?#.:;,&=".contains(c))
    {
        return Some("it matches every link; pick Any link for that");
    }
    if text.len() > MAX_LINK_TEXT {
        return Some("keep it under 2048 characters");
    }
    if equals && exact_address(text).is_none() {
        return Some(
            "type a web address like example.com/docs, without ? or # (http and https only)",
        );
    }
    None
}

#[must_use]
pub fn glob_matches(glob: &str, text: &str) -> bool {
    let mut pieces = glob.split('*');
    let first = pieces.next().unwrap_or_default();
    let Some(last) = pieces.next_back() else {
        return glob == text;
    };
    if text.len() < first.len().saturating_add(last.len())
        || !text.starts_with(first)
        || !text.ends_with(last)
    {
        return false;
    }
    let Some(mut rest) = text.get(first.len()..text.len().saturating_sub(last.len())) else {
        return false;
    };
    for piece in pieces.filter(|piece| !piece.is_empty()) {
        let Some(at) = rest.find(piece) else {
            return false;
        };
        rest = rest
            .get(at.saturating_add(piece.len())..)
            .unwrap_or_default();
    }
    true
}

fn split_before(text: &str, at: usize) -> Option<(&str, &str)> {
    text.split_at_checked(at)
}

pub fn parse_match_pattern(pattern: &str) -> Result<MatchSpec, &'static str> {
    if pattern == "<all_urls>" {
        return Ok(MatchSpec {
            all: true,
            schemes: vec!["http", "https", "file", "ftp"],
            host: String::new(),
            sub: true,
            port: None,
            file: false,
            path: "/*".into(),
        });
    }
    if pattern.contains('\0') {
        return Err("contains a null character");
    }
    let (scheme, rest) = pattern
        .split_once("://")
        .ok_or("a match pattern is <all_urls> or scheme://host/path")?;
    let schemes = match scheme {
        "*" => vec!["http", "https"],
        "http" => vec!["http"],
        "https" => vec!["https"],
        "file" => vec!["file"],
        "ftp" => vec!["ftp"],
        _ => return Err("match patterns only match *, http, https, file, ftp URLs"),
    };
    if rest.is_empty() {
        return Err("the host is empty");
    }
    if scheme == "file" {
        let (host, path) = rest
            .find('/')
            .and_then(|slash| split_before(rest, slash))
            .ok_or("add a path, like file:///*")?;
        if !host.is_empty() && host != "localhost" {
            return Err("file patterns have no host (file:///path)");
        }
        return Ok(MatchSpec {
            all: false,
            schemes,
            host: String::new(),
            sub: false,
            port: None,
            file: true,
            path: path.to_owned(),
        });
    }
    let (host_and_port, path) = rest
        .find('/')
        .and_then(|end| split_before(rest, end))
        .ok_or("add a path, like /*")?;
    if host_and_port.is_empty() {
        return Err("the host is empty");
    }
    let colon = if host_and_port.starts_with('[') {
        host_and_port.find(']').and_then(|bracket| {
            host_and_port
                .get(bracket..)
                .and_then(|tail| tail.find(':'))
                .map(|c| bracket + c)
        })
    } else {
        host_and_port.find(':')
    };
    let (mut host, port) = match colon.and_then(|c| split_before(host_and_port, c)) {
        Some((host, port)) => (host, port.strip_prefix(':')),
        None => (host_and_port, None),
    };
    let port = match port {
        None | Some("*") => None,
        Some(_) if scheme == "*" => return Err("a pattern with scheme * can't name a port"),
        Some(p) if !p.bytes().all(|b| b.is_ascii_digit()) || p.is_empty() => {
            return Err("the port is a number or *");
        }
        Some(p) if p.len() > 1 && p.starts_with('0') => {
            return Err("write the port without leading zeros");
        }
        Some(p) if p.parse::<u32>().map_or(true, |n| n > 65535) => {
            return Err("the port must be 0 to 65535");
        }
        Some(p) => Some(p.to_owned()),
    };
    if host.is_empty() {
        return Err("the host is empty");
    }
    let mut sub = false;
    if host == "*" {
        sub = true;
        host = "";
    } else if let Some(rest) = host.strip_prefix("*.") {
        if rest.is_empty() {
            return Err("the host is empty");
        }
        sub = true;
        host = rest;
    }
    if host.contains('*') {
        return Err("* only works as the whole host or a *. prefix");
    }
    if host.contains('%') {
        return Err("hosts can't have %");
    }
    let host = if host.is_empty() {
        String::new()
    } else {
        let canonical = url::Host::parse(host)
            .map_err(|_| "the host has characters a hostname can't have")?
            .to_string();
        if canonical.trim_end_matches('.').is_empty() {
            return Err("the host is empty");
        }
        canonical
    };
    Ok(MatchSpec {
        all: false,
        schemes,
        host,
        sub,
        port,
        file: false,
        path: path.to_owned(),
    })
}

fn is_ip(host: &str) -> bool {
    host.starts_with('[') || is_ipv4(host)
}

fn path_and_query(url: &url::Url) -> String {
    format!(
        "{}{}",
        url.path(),
        url.query().map_or_else(String::new, |q| format!("?{q}"))
    )
}

#[must_use]
pub fn matches_url(spec: &MatchSpec, href: &str) -> bool {
    let Ok(url) = url::Url::parse(href) else {
        return false;
    };
    if !spec.schemes.contains(&url.scheme()) {
        return false;
    }
    if spec.all {
        return true;
    }
    if !spec.file {
        let host = url
            .host_str()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_lowercase();
        let pattern = spec.host.trim_end_matches('.');
        let host_ok = host == pattern
            || (spec.sub && pattern.is_empty())
            || (spec.sub
                && !is_ip(&host)
                && host.len() > pattern.len() + 1
                && host.ends_with(&format!(".{pattern}")));
        if !host_ok {
            return false;
        }
    }
    if let Some(port) = &spec.port
        && url
            .port_or_known_default()
            .map(|p| p.to_string())
            .as_deref()
            != Some(port.as_str())
    {
        return false;
    }
    let path = path_and_query(&url);
    if spec.path == format!("{path}/*") {
        return true;
    }
    let decoded = decode_uri(&path).unwrap_or_else(|| path.clone());
    glob_matches(&spec.path, &path) || glob_matches(&spec.path, &decoded)
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

fn hex_byte(bytes: &[u8], at: usize) -> Option<u8> {
    if bytes.get(at) != Some(&b'%') {
        return None;
    }
    let high = hex_digit(*bytes.get(at + 1)?)?;
    let low = hex_digit(*bytes.get(at + 2)?)?;
    Some(high * 16 + low)
}

#[cfg(kani)]
pub fn hex_byte_for_proof(bytes: &[u8], at: usize) -> Option<u8> {
    hex_byte(bytes, at)
}

#[must_use]
pub fn decode_uri(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte != b'%' {
            out.push(byte);
            at += 1;
            continue;
        }
        let lead = hex_byte(bytes, at)?;
        if lead < 0x80 {
            if URI_RESERVED.contains(&lead) {
                out.extend_from_slice(bytes.get(at..at + 3)?);
            } else {
                out.push(lead);
            }
            at += 3;
            continue;
        }
        let width = match lead {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => return None,
        };
        let mut sequence = vec![lead];
        for k in 1..width {
            let next = hex_byte(bytes, at + 3 * k)?;
            if next & 0xC0 != 0x80 {
                return None;
            }
            sequence.push(next);
        }
        out.extend_from_slice(std::str::from_utf8(&sequence).ok()?.as_bytes());
        at += 3 * width;
    }
    String::from_utf8(out).ok()
}

#[must_use]
pub fn is_wildcard_pattern(pattern: &str) -> bool {
    pattern != "<all_urls>" && !pattern.contains("://")
}

#[must_use]
pub fn pattern_problem(pattern: &str) -> Option<&'static str> {
    let text = pattern.trim();
    if text.is_empty() {
        return Some("type one, like *github* or https://*.example.com/docs/*");
    }
    if is_wildcard_pattern(text) {
        return text
            .contains(char::is_whitespace)
            .then_some("a pattern can't have spaces");
    }
    parse_match_pattern(text).err()
}

fn wildcard_matches(pattern: &str, href: &str) -> bool {
    let Ok(url) = url::Url::parse(href) else {
        return false;
    };
    let Some(host) = url.host_str().filter(|h| !h.is_empty()) else {
        return false;
    };
    let lower = pattern.to_lowercase();
    let glob = if lower.contains('*') {
        lower
    } else {
        format!("*{lower}*")
    };
    let rest = if glob.contains('/') {
        path_and_query(&url).to_lowercase()
    } else {
        String::new()
    };
    let shown = display_host(host);
    [host.to_owned(), shown]
        .iter()
        .any(|h| glob_matches(&glob, &format!("{h}{rest}")))
}

fn is_google_host(host: &str) -> bool {
    let bare = host.strip_prefix("www.").unwrap_or(host);
    let Some(rest) = bare.strip_prefix("google.") else {
        return false;
    };
    let lower_letters = |part: &str, sizes: std::ops::RangeInclusive<usize>| {
        sizes.contains(&part.len()) && part.bytes().all(|c| c.is_ascii_lowercase())
    };
    let mut parts = rest.split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(a), None, None) => lower_letters(a, 2..=3),
        (Some(a), Some(b), None) => lower_letters(a, 2..=3) && lower_letters(b, 2..=2),
        _ => false,
    }
}

fn wrapper_params(host: &str, path: &str) -> Option<&'static [&'static str]> {
    if is_google_host(host) && path == "/url" {
        return Some(&["q", "url"]);
    }
    if host == "slack-redir.net" && path == "/link" {
        return Some(&["url"]);
    }
    if host.ends_with(".safelinks.protection.outlook.com") && (path.is_empty() || path == "/") {
        return Some(&["url"]);
    }
    if matches!(
        host,
        "l.facebook.com" | "lm.facebook.com" | "l.messenger.com"
    ) && path == "/l.php"
    {
        return Some(&["u"]);
    }
    if matches!(host, "l.instagram.com" | "l.threads.com") && (path.is_empty() || path == "/") {
        return Some(&["u"]);
    }
    if matches!(host, "youtube.com" | "www.youtube.com" | "m.youtube.com") && path == "/redirect" {
        return Some(&["q"]);
    }
    if host == "out.reddit.com" && path.starts_with('/') {
        return Some(&["url"]);
    }
    if matches!(host, "linkedin.com" | "www.linkedin.com")
        && matches!(path, "/redir/redirect" | "/redir/redirect/")
    {
        return Some(&["url"]);
    }
    if host == "steamcommunity.com" && matches!(path, "/linkfilter" | "/linkfilter/") {
        return Some(&["url", "u"]);
    }
    if matches!(host, "away.vk.com" | "vk.com") && path == "/away.php" {
        return Some(&["to"]);
    }
    if host == "t.umblr.com" && path == "/redirect" {
        return Some(&["z"]);
    }
    None
}

fn unwrap_once(href: &str) -> Option<String> {
    let url = web_address(href)?;
    let host = url.host_str()?.to_lowercase();
    let params = wrapper_params(&host, url.path())?;
    for name in params {
        for (key, value) in url.query_pairs() {
            if key != *name {
                continue;
            }
            let candidate = value.trim();
            if web_address(candidate).is_some() {
                return Some(candidate.to_owned());
            }
        }
    }
    None
}

#[must_use]
pub fn link_destination(href: &str) -> String {
    let mut current = href.to_owned();
    for _ in 0..MAX_LINK_UNWRAPS {
        let Some(next) = unwrap_once(&current) else {
            break;
        };
        current = next;
    }
    current
}

fn decode_percent_all(text: &str) -> Option<String> {
    if !text.contains('%') {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&raw) = bytes.get(at) {
        if let Some(byte) = hex_byte(bytes, at) {
            out.push(byte);
            at += 3;
        } else {
            out.push(raw);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

impl LinkCondition {
    fn matches_one(&self, href: &str) -> bool {
        match self {
            LinkCondition::Any => true,
            LinkCondition::Contains(text) => {
                let needle = link_text(text);
                let hay = link_text(href);
                hay.contains(&needle)
                    || decode_percent_all(&hay)
                        .is_some_and(|decoded| decoded.to_lowercase().contains(&needle))
            }
            LinkCondition::Equals(text) => {
                web_address(href).is_some_and(|u| Some(page_of(&u)) == exact_address(text))
            }
            LinkCondition::Pattern(pattern) => {
                let pattern = pattern.trim();
                if is_wildcard_pattern(pattern) {
                    wildcard_matches(pattern, href)
                } else {
                    parse_match_pattern(pattern).is_ok_and(|spec| matches_url(&spec, href))
                }
            }
            LinkCondition::Site(host) => parse_match_pattern(&format!("*://*.{host}/*"))
                .is_ok_and(|spec| matches_url(&spec, href)),
        }
    }

    #[must_use]
    pub fn matches(&self, href: &str) -> bool {
        if self.matches_one(href) {
            return true;
        }
        let destination = link_destination(href);
        destination != href && self.matches_one(&destination)
    }

    #[must_use]
    pub fn problem(&self) -> Option<&'static str> {
        match self {
            LinkCondition::Any => None,
            LinkCondition::Site(host) => (site_host(host).as_deref() != Some(host.as_str()))
                .then_some("type a site like example.com"),
            LinkCondition::Pattern(pattern) => pattern_problem(pattern),
            LinkCondition::Contains(text) => link_text_problem(false, text),
            LinkCondition::Equals(text) => link_text_problem(true, text),
        }
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.problem().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_rules_take_subdomains_but_not_lookalikes() {
        let site = LinkCondition::Site("github.com".into());
        assert!(
            site.matches("https://github.com/x")
                && site.matches("http://gist.github.com/")
                && !site.matches("https://evilgithub.com/")
                && !site.matches("ftp://github.com/")
        );
        assert_eq!(
            site_host("https://WWW.GitHub.com/path"),
            Some("www.github.com".into())
        );
        assert_eq!(site_host("*.example.com/x"), Some("example.com".into()));
        assert_eq!(site_host("bad host"), None);
        assert_eq!(site_host(""), None);
    }

    #[test]
    fn decoding_keeps_reserved_escapes_like_decode_uri() {
        assert_eq!(decode_uri("/a%2Fb").as_deref(), Some("/a%2Fb"));
        assert_eq!(decode_uri("/caf%C3%A9%20x").as_deref(), Some("/café x"));
        assert_eq!(decode_uri("/%3F%23%26").as_deref(), Some("/%3F%23%26"));
        assert_eq!(decode_uri("/bad%E0%A4%A"), None);
        assert_eq!(decode_uri("/lone%C3"), None);
        assert_eq!(decode_uri("/surrogate%ED%A0%80"), None);
        assert_eq!(decode_uri("/%zz"), None);
        let spec = parse_match_pattern("https://example.com/a/b").unwrap();
        assert!(!matches_url(&spec, "https://example.com/a%2Fb"));
        let spaced = parse_match_pattern("https://example.com/a b").unwrap();
        assert!(matches_url(&spaced, "https://example.com/a%20b"));
    }

    #[test]
    fn match_patterns_follow_userscript_rules() {
        assert!(parse_match_pattern("<all_urls>").is_ok());
        assert!(parse_match_pattern("*://*/*").is_ok());
        assert_eq!(
            parse_match_pattern("https://*.ex*ample.com/*"),
            Err("* only works as the whole host or a *. prefix")
        );
        assert_eq!(
            parse_match_pattern("*://x.com:80/*"),
            Err("a pattern with scheme * can't name a port")
        );
        assert_eq!(
            parse_match_pattern("https://x.com:080/*"),
            Err("write the port without leading zeros")
        );
        assert_eq!(
            parse_match_pattern("chrome://x/*"),
            Err("match patterns only match *, http, https, file, ftp URLs")
        );
        assert_eq!(
            parse_match_pattern("https://x.com"),
            Err("add a path, like /*")
        );
        assert_eq!(parse_match_pattern("https:///x"), Err("the host is empty"));
        let ipv6 = parse_match_pattern("http://[::1]:8080/*").unwrap();
        assert!(matches_url(&ipv6, "http://[::1]:8080/a"));
        assert!(!matches_url(&ipv6, "http://[::1]:9090/a"));
        let spec = parse_match_pattern("https://x.com:8443/a/*").unwrap();
        assert!(matches_url(&spec, "https://x.com:8443/a/b?c"));
        assert!(!matches_url(&spec, "https://x.com/a/b"));
        let file = parse_match_pattern("file:///Users/*").unwrap();
        assert!(matches_url(&file, "file:///Users/me/a.txt"));
        assert!(
            glob_matches("*a*b", "xxaxxb") && !glob_matches("a*", "ba") && glob_matches("*", "")
        );
        assert!(glob_matches("a**b", "a*b") && !glob_matches("ab", "abc"));
        assert!(glob_matches("ab", "ab") && glob_matches("a*a", "aa") && !glob_matches("a*a", "a"));
        assert!(glob_matches("*b*b*", "bxb") && !glob_matches("*b*b*", "bx"));
        assert!(glob_matches("caf\u{e9}*", "caf\u{e9}s") && !glob_matches("*\u{e9}", "e"));
        assert_eq!(
            pattern_problem("git hub"),
            Some("a pattern can't have spaces")
        );
        assert_eq!(
            pattern_problem(" "),
            Some("type one, like *github* or https://*.example.com/docs/*")
        );
    }

    #[test]
    fn wrapped_links_and_percent_encoded_contains_match_destination_rules() {
        let site = LinkCondition::Site("company.atlassian.net".into());
        assert!(site.matches(
            "https://slack-redir.net/link?url=https%3A%2F%2Fcompany.atlassian.net%2Fwiki%2Fspaces"
        ));
        assert!(site.matches(
            "https://nam12.safelinks.protection.outlook.com/?url=https%3A%2F%2Fcompany.atlassian.net%2Fbrowse%2FENG-1&data=1"
        ));
        assert!(site.matches(
            "https://www.google.com/url?q=https%3A%2F%2Fcompany.atlassian.net%2Fwiki&sa=D"
        ));
        assert!(
            site.matches(
                "https://www.google.co.uk/url?q=https%3A%2F%2Fcompany.atlassian.net%2Fwiki"
            )
        );
        assert!(!site.matches("https://www.google.com/url?q=javascript:alert(1)"));
        let pattern = LinkCondition::Pattern("*atlassian*".into());
        assert!(pattern.matches(
            "https://slack-redir.net/link?url=https%3A%2F%2Fcompany.atlassian.net%2Fwiki"
        ));
        let contains = LinkCondition::Contains("company.atlassian.net/wiki".into());
        assert!(contains.matches(
            "https://id.atlassian.com/login/authorize?continue=https%3A%2F%2Fcompany.atlassian.net%2Fwiki%2Fspaces"
        ));
        assert!(contains.matches(
            "https://id.atlassian.com/login/authorize?continue=https%3A%2F%2Fcompany.atlassian.net%2F%57iki%2Fspaces"
        ));
    }

    #[test]
    fn long_wildcards_against_long_links_run_in_linear_time() {
        let pattern = format!("*/*{}b", "a".repeat(16000));
        let href = format!("https://x.example/{}", "a".repeat(32000));
        assert!(!LinkCondition::Pattern(pattern.clone()).matches(&href));
        assert!(!glob_matches(
            &pattern,
            &format!("x.example/{}", "a".repeat(32000))
        ));
        let unanchored = format!("*{}b*", "a".repeat(16000));
        assert!(!glob_matches(&unanchored, &"a".repeat(32000)));
        assert!(glob_matches(
            &unanchored,
            &format!("{}b", "a".repeat(32000))
        ));
    }

    #[test]
    fn exact_pages_ignore_scheme_www_and_trailing_slash() {
        let equals = LinkCondition::Equals("news.ycombinator.com/item".into());
        assert!(equals.matches("https://news.ycombinator.com/item/?id=1"));
        assert!(equals.matches("http://www.news.ycombinator.com/item"));
        assert!(!equals.matches("https://news.ycombinator.com/items"));
        assert!(
            LinkCondition::Equals("a.com/x?y".into())
                .problem()
                .is_some()
        );
        assert!(LinkCondition::Contains("/".into()).problem().is_some());
        assert!(LinkCondition::Site("Bad Host".into()).problem().is_some());
        assert!(LinkCondition::Site("github.com".into()).is_valid());
        assert!(LinkCondition::Any.is_valid());
    }
}
