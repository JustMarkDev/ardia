mod app_route;

pub use app_route::{AppRoute, app_url_route};

use crate::go_link::is_go_link;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use std::collections::HashSet;
use std::sync::OnceLock;

const TLD_SOURCE: &str = include_str!("../../../packages/core/src/tlds.ts");

const KNOWN_SCHEMES: [&str; 28] = [
    "http",
    "https",
    "file",
    "about",
    "data",
    "blob",
    "mailto",
    "tel",
    "sms",
    "facetime",
    "ftp",
    "view-source",
    "ardia",
    "chrome",
    "chrome-extension",
    "devtools",
    "x-apple.systempreferences",
    "itms-apps",
    "slack",
    "zoommtg",
    "vscode",
    "cursor",
    "notion",
    "figma",
    "spotify",
    "linear",
    "obsidian",
    "raycast",
];
const NON_SEARCH_SCHEMES: [&str; 3] = ["javascript", "vbscript", "edge"];
const LOCAL_TLDS: [&str; 6] = ["meta", "local", "localhost", "test", "internal", "lan"];
const LOCAL_SUFFIXES: [&str; 6] = [
    ".local",
    ".localhost",
    ".test",
    ".internal",
    ".lan",
    ".home.arpa",
];
const WIKI_SITES: [&str; 11] = [
    "wikipedia",
    "wiktionary",
    "wikimedia",
    "wikiquote",
    "wikibooks",
    "wikisource",
    "wikinews",
    "wikiversity",
    "wikivoyage",
    "wikidata",
    "mediawiki",
];
const PASSTHROUGH: [&str; 7] = [
    "about:",
    "data:",
    "mailto:",
    "tel:",
    "sms:",
    "facetime:",
    "view-source:",
];
const WEBMAIL_DOMAINS: [&str; 47] = [
    "gmail.com",
    "googlemail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "outlook.com",
    "hotmail.com",
    "hotmail.co.uk",
    "live.com",
    "msn.com",
    "yahoo.com",
    "yahoo.co.uk",
    "yahoo.co.jp",
    "ymail.com",
    "rocketmail.com",
    "proton.me",
    "protonmail.com",
    "protonmail.ch",
    "pm.me",
    "aol.com",
    "fastmail.com",
    "hey.com",
    "zoho.com",
    "zohomail.com",
    "gmx.com",
    "gmx.net",
    "gmx.de",
    "web.de",
    "mail.com",
    "yandex.com",
    "yandex.ru",
    "mail.ru",
    "qq.com",
    "163.com",
    "126.com",
    "naver.com",
    "tutanota.com",
    "tuta.com",
    "tuta.io",
    "duck.com",
    "comcast.net",
    "verizon.net",
    "att.net",
    "sbcglobal.net",
    "btinternet.com",
    "posteo.de",
    "mailbox.org",
];
const EMAIL_LOCAL_SYMBOLS: &str = "!$%&'*+-=^_`{|}~.";
const HIDDEN_CHARS: [(char, char); 12] = [
    ('\u{ad}', '\u{ad}'),
    ('\u{34f}', '\u{34f}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{180e}', '\u{180e}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{fff9}', '\u{fffb}'),
    ('\u{e0000}', '\u{e007f}'),
    ('\u{e0100}', '\u{e01ef}'),
];
pub const APP_SCHEME: &str = "ardia";

const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

fn tlds() -> &'static HashSet<&'static str> {
    static TLDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    TLDS.get_or_init(|| {
        let body = TLD_SOURCE
            .split_once('`')
            .map_or(TLD_SOURCE, |(_, rest)| rest);
        body.split('`')
            .next()
            .unwrap_or(body)
            .split_whitespace()
            .collect()
    })
}

fn known_tld(tld: &str) -> bool {
    LOCAL_TLDS.contains(&tld) || tlds().contains(tld)
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, tail) = text.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

fn starts_with_ci(text: &str, prefix: &str) -> bool {
    strip_prefix_ci(text, prefix).is_some()
}

pub(crate) fn web_tail(url: &str) -> Option<&str> {
    strip_prefix_ci(url, "https://").or_else(|| strip_prefix_ci(url, "http://"))
}

pub(crate) fn split_authority(rest: &str) -> (&str, &str) {
    rest.find(['/', '?', '#'])
        .and_then(|at| rest.split_at_checked(at))
        .unwrap_or((rest, ""))
}

pub(crate) fn web_origin(url: &str) -> Option<(&str, &str)> {
    let (_, tail) = split_authority(web_tail(url)?);
    url.split_at_checked(url.len() - tail.len())
}

pub fn scheme_of(input: &str) -> Option<&str> {
    let (scheme, _) = input.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)))
        .then_some(scheme)
}

fn is_known_scheme(scheme: &str) -> bool {
    KNOWN_SCHEMES.iter().any(|s| s.eq_ignore_ascii_case(scheme))
}

pub fn has_known_scheme(input: &str) -> bool {
    let Some(scheme) = scheme_of(input) else {
        return false;
    };
    input
        .strip_prefix(scheme)
        .is_some_and(|rest| rest.starts_with("://"))
        || is_known_scheme(scheme)
        || NON_SEARCH_SCHEMES
            .iter()
            .any(|s| s.eq_ignore_ascii_case(scheme))
}

pub fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

fn is_local_host(host: &str) -> bool {
    host == "localhost"
        || !host.contains('.')
        || host.starts_with('[')
        || is_ipv4(host)
        || LOCAL_SUFFIXES.iter().any(|s| host.ends_with(s))
}

fn is_label(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('-')
        && !part.ends_with('-')
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c >= '\u{a1}')
}

fn is_tld(part: &str) -> bool {
    (is_label(part) && !part.starts_with(|c: char| c.is_ascii_digit()))
        || (starts_with_ci(part, "xn--")
            && part.len() > 4
            && part
                .get(4..)
                .is_some_and(|tail| tail.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')))
}

fn is_host_name(name: &str) -> bool {
    if name.eq_ignore_ascii_case("localhost") || is_ipv4(name) {
        return true;
    }
    if let Some(inner) = name
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return inner
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
            && !inner.is_empty();
    }
    let labels: Vec<&str> = name.split('.').collect();
    match labels.as_slice() {
        [only] => is_label(only),
        [rest @ .., last] => rest.iter().all(|l| is_label(l)) && is_tld(last),
        [] => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HostMatch<'a> {
    authority: &'a str,
    name: &'a str,
    port: &'a str,
}

fn match_host(input: &str) -> Option<HostMatch<'_>> {
    let (authority, _) = split_authority(input);
    let (bare, port) = authority
        .rsplit_once(':')
        .filter(|(_, digits)| {
            (1..=5).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
        })
        .and_then(|(bare, _)| authority.split_at_checked(bare.len()))
        .unwrap_or((authority, ""));
    let name = bare.strip_suffix('.').unwrap_or(bare);
    is_host_name(name).then_some(HostMatch {
        authority,
        name,
        port,
    })
}

fn has_query_key(rest: &str) -> bool {
    let stop = rest
        .find(|c: char| c.is_whitespace() || c == '?' || c == '#')
        .unwrap_or(rest.len());
    let Some(query) = rest.get(stop..).and_then(|tail| tail.strip_prefix('?')) else {
        return false;
    };
    let query = query
        .split(|c: char| c.is_whitespace() || c == '#')
        .next()
        .unwrap_or("");
    query
        .split('&')
        .any(|piece| piece.find('=').is_some_and(|at| at > 0))
}

struct Spaced {
    escaped: String,
    certain: bool,
}

fn spaced_address(input: &str) -> Option<Spaced> {
    if !input.contains(' ') || input.chars().any(|c| c.is_whitespace() && c != ' ') {
        return None;
    }
    let end = input.find(['/', '?', '#'])?;
    if end == 0 || input.get(..end)?.contains(' ') || input.get(end..)?.starts_with("/ ") {
        return None;
    }
    let host = match_host(input)?;
    let name = host.name.to_ascii_lowercase();
    if KNOWN_SCHEMES.contains(&name.as_str()) || name == "javascript" {
        return None;
    }
    let port: u32 = host.port.get(1..).and_then(|p| p.parse().ok()).unwrap_or(0);
    if !host.port.is_empty() && !(1..=65535).contains(&port) {
        return None;
    }
    let dotted = name.contains('.') && !name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let ip = name.starts_with('[') || is_ipv4(&name);
    let local = name == "localhost"
        || ip
        || (!host.port.is_empty()
            && !(dotted && !is_local_host(&name) && (port == 80 || port == 443)));
    if !dotted && !local {
        return None;
    }
    let rest = input.strip_prefix(host.authority)?;
    let wiki = name.strip_suffix(".org").is_some_and(|site| {
        WIKI_SITES
            .iter()
            .any(|w| site == *w || site.ends_with(&format!(".{w}")))
    }) && rest
        .strip_prefix("/wiki/")
        .and_then(|r| r.chars().next())
        .is_some_and(|c| !c.is_whitespace() && !"/?#".contains(c));
    Some(Spaced {
        escaped: input.replace(' ', "%20"),
        certain: local || wiki || has_query_key(rest),
    })
}

pub(crate) fn trim_typed(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

fn fixup(raw: &str) -> Option<String> {
    let trimmed = trim_typed(raw);
    let spaced = spaced_address(trimmed);
    let input = match &spaced {
        Some(s) if s.certain => s.escaped.as_str(),
        _ => trimmed,
    };
    if input.is_empty() {
        return None;
    }
    if input.chars().any(char::is_whitespace) {
        let schemed = scheme_of(input)
            .and_then(|s| input.strip_prefix(s))
            .is_some_and(|tail| tail.starts_with("://"));
        let rooted = input
            .strip_prefix('/')
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| !c.is_whitespace() && c != '/');
        if !schemed && !rooted {
            return None;
        }
    }
    if PASSTHROUGH.iter().any(|p| starts_with_ci(input, p)) {
        return Some(input.to_owned());
    }
    let scheme = scheme_of(input).map(str::to_ascii_lowercase);
    if let Some(scheme) = &scheme {
        let rest = input.split_once(':')?.1;
        if is_known_scheme(scheme)
            && (rest.starts_with("//") || !rest.starts_with(|c: char| c.is_ascii_digit()))
        {
            return Some(format!(
                "{scheme}:{}",
                rest.split(char::is_whitespace)
                    .collect::<Vec<_>>()
                    .join("%20")
            ));
        }
        if !is_known_scheme(scheme) && rest.starts_with("//") {
            return Some(input.to_owned());
        }
    }
    if input.starts_with('/') && !input.starts_with("//") {
        return Some(format!(
            "file://{}",
            input
                .split(char::is_whitespace)
                .collect::<Vec<_>>()
                .join("%20")
        ));
    }
    if !input.contains(['.', ':', '/', '?', '#', '[']) {
        return input
            .eq_ignore_ascii_case("localhost")
            .then(|| format!("http://{input}"));
    }
    let host = match_host(input)?;
    let name = host.name.to_lowercase();
    let numeric = name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if numeric && !name.contains('.') {
        return None;
    }
    let dotted = name.contains('.') && !numeric && !name.starts_with('[');
    let tld = if dotted { name.rsplit('.').next()? } else { "" };
    let rest = input.strip_prefix(host.authority)?;
    let special = name == "localhost" || name.starts_with('[') || numeric;
    let proto = if is_local_host(&name) {
        "http"
    } else {
        "https"
    };
    if special || (dotted && (known_tld(tld) || tld.starts_with("xn--"))) {
        return Some(format!("{proto}://{input}"));
    }
    if host.port.is_empty() && !rest.contains(['/', '?', '#']) {
        return None;
    }
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let path = rest.get(..path_end)?;
    let query = rest
        .get(path_end..)?
        .split('#')
        .next()
        .filter(|q| q.starts_with('?'))
        .unwrap_or("");
    let fragment = rest.find('#').and_then(|at| rest.get(at..)).unwrap_or("");
    let parts = usize::from(!host.port.is_empty())
        + usize::from(!path.is_empty())
        + usize::from(query.len() > 1)
        + usize::from(fragment.len() > 1);
    (!host.port.is_empty() || path.ends_with('/') || parts > 1 || is_go_link(&name, path))
        .then(|| format!("{proto}://{input}"))
}

pub fn is_javascript_url(url: &str) -> bool {
    let cleaned: String = url
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let mut bare = cleaned.as_str();
    loop {
        bare = bare.trim_start_matches(|c: char| c <= ' ');
        let Some(inner) = strip_prefix_ci(bare, "view-source:") else {
            return starts_with_ci(bare, "javascript:");
        };
        bare = inner;
    }
}

fn strip_javascript_scheme(text: &str) -> (&str, bool) {
    let mut out = text;
    let mut stripped_any = false;
    loop {
        let stripped = out.trim_start_matches(|c: char| c <= ' ' || c == '\u{7f}');
        if let Some(tail) = strip_prefix_ci(stripped, "javascript:") {
            out = tail;
            stripped_any = true;
        } else {
            return (out, stripped_any);
        }
    }
}

pub fn without_javascript_scheme(text: &str) -> &str {
    strip_javascript_scheme(text).0
}

pub fn fixup_url(raw: &str) -> Option<String> {
    fixup(raw)
        .filter(|url| !is_javascript_url(url))
        .map(|url| crate::new_tab::app_new_tab_address(to_app_url(&url)))
}

pub fn preserve_chrome_scheme(input: &str, url: String) -> String {
    let trimmed = trim_typed(input);
    let chrome_page = starts_with_ci(trimmed, "chrome:") || about_page(trimmed).is_some();
    if chrome_page && !crate::new_tab::is_new_tab_address(&url) {
        to_engine_url(&url)
    } else {
        url
    }
}

pub fn spaced_address_guess(raw: &str) -> Option<String> {
    spaced_address(trim_typed(raw))
        .filter(|s| !s.certain)
        .and_then(|s| fixup_url(&s.escaped))
}

pub fn encode_uri_component(text: &str) -> String {
    utf8_percent_encode(text, URI_COMPONENT).to_string()
}

pub fn search_url_for(template: &str, query: &str) -> String {
    let q = encode_uri_component(query.trim());
    if template.contains("%s") {
        template.replace("%s", &q)
    } else {
        format!("{template}{q}")
    }
}

fn is_hidden_char(c: char) -> bool {
    c.is_control()
        || c.is_whitespace()
        || HIDDEN_CHARS
            .iter()
            .any(|(first, last)| (*first..=*last).contains(&c))
}

fn is_email_local_part(local: &str) -> bool {
    !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || EMAIL_LOCAL_SYMBOLS.contains(c)
                || (c >= '\u{a1}' && !is_hidden_char(c))
        })
}

fn is_webmail_domain(domain: &str) -> bool {
    WEBMAIL_DOMAINS
        .iter()
        .any(|webmail| webmail.eq_ignore_ascii_case(domain))
}

fn is_email_domain_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '.' || (c >= '\u{a1}' && !is_hidden_char(c))
}

fn is_public_tld(tld: &str) -> bool {
    if tlds().contains(tld) {
        return true;
    }
    let (unicode, decoded) = idna::domain_to_unicode(tld);
    decoded.is_ok() && tlds().contains(unicode.as_str())
}

fn canonical_email_host(domain: &str) -> Option<String> {
    if domain.is_empty() || domain.len() > 253 || !domain.chars().all(is_email_domain_char) {
        return None;
    }
    let parsed = url::Url::parse(&format!("https://{domain}")).ok()?;
    let Some(url::Host::Domain(host)) = parsed.host() else {
        return None;
    };
    let (_, tld) = host.rsplit_once('.')?;
    (host.len() <= 253
        && host.split('.').all(|label| label.len() <= 63)
        && is_host_name(host)
        && is_public_tld(tld)
        && !is_local_host(host)
        && !is_webmail_domain(host))
    .then(|| host.to_owned())
}

pub fn email_domain_url(raw: &str) -> Option<String> {
    let trimmed = trim_typed(raw);
    let address = trimmed
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(trimmed);
    let (local, domain) = address.split_once('@')?;
    if domain.contains('@') || !is_email_local_part(local) {
        return None;
    }
    canonical_email_host(domain).map(|host| format!("https://{host}"))
}

fn address_url(input: &str) -> Option<String> {
    fixup_url(input).or_else(|| email_domain_url(input))
}

pub fn resolve_input(raw: &str, search_template: &str) -> String {
    let input = trim_typed(raw);
    if input.is_empty() {
        return String::new();
    }
    if let Some(query) = input.strip_prefix('?') {
        return if query.is_empty() {
            String::new()
        } else {
            search_url_for(search_template, query)
        };
    }
    address_url(input).unwrap_or_else(|| search_url_for(search_template, input))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputKind {
    Url(String),
    Search(String),
}

pub fn classify(raw: &str) -> InputKind {
    let input = trim_typed(raw);
    match input.strip_prefix('?') {
        Some(query) => InputKind::Search(query.trim().to_owned()),
        None => {
            address_url(input).map_or_else(|| InputKind::Search(input.to_owned()), InputKind::Url)
        }
    }
}

fn split_app<'a>(url: &'a str, scheme: &str) -> Option<(&'a str, String, &'a str)> {
    let (view_source, rest) =
        strip_prefix_ci(url, "view-source:").map_or(("", url), |rest| ("view-source:", rest));
    let after = strip_prefix_ci(rest, scheme)?.strip_prefix(':')?;
    let (host, tail) = split_authority(after.strip_prefix("//").unwrap_or(after));
    Some((view_source, host.to_lowercase(), tail))
}

pub fn to_app_url(url: &str) -> String {
    match split_webui(url) {
        Some((view_source, host, rest)) => format!("{view_source}{APP_SCHEME}://{host}{rest}"),
        None => url.to_owned(),
    }
}

fn split_webui(url: &str) -> Option<(&str, String, &str)> {
    if let Some(app) = split_app(url, APP_SCHEME).or_else(|| split_app(url, "chrome")) {
        return (!app.1.is_empty()).then_some(app);
    }
    let (host, tail) = about_page(url)?;
    Some(("", host.to_ascii_lowercase(), tail))
}

pub fn about_page(url: &str) -> Option<(&str, &str)> {
    let page = strip_prefix_ci(url, "about:")?;
    let name_end = page
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(page.len());
    let (name, rest) = page.split_at_checked(name_end)?;
    let blank = name.eq_ignore_ascii_case("blank") || name.eq_ignore_ascii_case("srcdoc");
    if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) || blank {
        return None;
    }
    Some((name, rest))
}

pub fn to_engine_url(url: &str) -> String {
    match split_app(url, APP_SCHEME) {
        Some((view_source, host, rest)) if !host.is_empty() => {
            format!("{view_source}chrome://{host}{rest}")
        }
        _ => match about_page(url) {
            Some((name, tail)) => format!("chrome://{}{tail}", name.to_ascii_lowercase()),
            None => url.to_owned(),
        },
    }
}

pub fn app_url_origin(url: &str) -> Option<String> {
    let (view_source, host, _) = split_webui(url)?;
    Some(format!("{view_source}{APP_SCHEME}://{host}"))
}

pub fn host_of(url: &str) -> String {
    let Some(scheme) = scheme_of(url.trim()) else {
        return String::new();
    };
    let Some(rest) = url
        .trim()
        .strip_prefix(scheme)
        .and_then(|rest| rest.strip_prefix("://"))
    else {
        return String::new();
    };
    let (authority, _) = split_authority(rest);
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if authority.starts_with('[') {
        authority.split_inclusive(']').next().unwrap_or(authority)
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let host = host.to_lowercase();
    host.strip_prefix("www.").map(str::to_owned).unwrap_or(host)
}

pub fn display_host(host: &str) -> String {
    crate::host_idn::display_host(host)
}

fn app_url_for_display(url: &str) -> Option<String> {
    let (view_source, host, tail) = split_webui(url)?;
    let tail = if tail == "/" || tail.starts_with("/?") || tail.starts_with("/#") {
        tail.strip_prefix('/')?
    } else {
        tail
    };
    Some(format!("{view_source}{APP_SCHEME}://{host}{tail}"))
}

pub fn url_for_display(url: &str) -> String {
    if let Some(app) = app_url_for_display(url) {
        return app;
    }
    let rest = scheme_of(url)
        .and_then(|scheme| url.strip_prefix(scheme))
        .and_then(|tail| tail.strip_prefix("://"))
        .map_or(url, |after| {
            let (authority, _) = split_authority(after);
            authority
                .rfind('@')
                .and_then(|at| after.get(at + 1..))
                .unwrap_or(after)
        });
    let (host, tail) = rest
        .find(['/', '?', '#', ':'])
        .and_then(|at| rest.split_at_checked(at))
        .unwrap_or((rest, ""));
    let shown = format!("{}{tail}", display_host(host));
    strip_prefix_ci(&shown, "www.")
        .map(str::to_owned)
        .unwrap_or(shown)
}

pub fn strip_trailing_path_slash(url: &str) -> &str {
    url.strip_suffix('/')
        .filter(|rest| !rest.contains(['?', '#']))
        .unwrap_or(url)
}

pub fn display_url(url: &str) -> String {
    let mut shown = url_for_display(url);
    shown.truncate(strip_trailing_path_slash(&shown).len());
    shown
}

pub fn breadcrumb_host(url: &str) -> String {
    if let Some(app) = app_url_origin(url) {
        return app;
    }
    match url::Url::parse(url) {
        Ok(parsed) => {
            let host = display_host(parsed.host_str().unwrap_or(""));
            let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
            match parsed.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            }
        }
        Err(_) => url.to_owned(),
    }
}

const TRACKING_PARAMS: [&str; 52] = [
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "gad_source",
    "gad_campaignid",
    "_ga",
    "_gl",
    "srsltid",
    "fbclid",
    "igshid",
    "msclkid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "yclid",
    "ysclid",
    "rdt_cid",
    "epik",
    "mc_cid",
    "mc_eid",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "__hsfp",
    "hsctatracking",
    "mkt_tok",
    "elqtrackid",
    "elqtrack",
    "vero_id",
    "vero_conv",
    "_kx",
    "__s",
    "oly_anon_id",
    "oly_enc_id",
    "_openstat",
    "wickedid",
    "rb_clickid",
    "s_cid",
    "irclickid",
    "cjevent",
    "sscid",
    "zanpid",
    "ranmid",
    "raneaid",
    "ransiteid",
    "trk_contact",
    "trk_msg",
    "trk_module",
    "trk_sid",
];
const TRACKING_PREFIXES: [&str; 7] = ["utm_", "pk_", "mtm_", "piwik_", "matomo_", "hsa_", "stm_"];
const AMAZON: [&str; 10] = [
    "amazon.com",
    "amazon.co.uk",
    "amazon.de",
    "amazon.fr",
    "amazon.it",
    "amazon.es",
    "amazon.ca",
    "amazon.co.jp",
    "amazon.in",
    "amazon.com.au",
];
const SITE_TRACKERS: [(&[&str], &[&str], &[&str]); 11] = [
    (
        &["youtube.com", "youtu.be", "music.youtube.com"],
        &["si", "pp", "feature"],
        &[],
    ),
    (&["open.spotify.com"], &["si", "nd", "context"], &[]),
    (&["instagram.com"], &["igsh", "img_index"], &[]),
    (
        &["x.com", "twitter.com"],
        &["s", "t", "ref_src", "ref_url"],
        &[],
    ),
    (&["threads.net", "threads.com"], &["xmt", "slof"], &[]),
    (
        &["tiktok.com"],
        &[
            "is_from_webapp",
            "sender_device",
            "sender_web_id",
            "_r",
            "_t",
        ],
        &[],
    ),
    (
        &["linkedin.com"],
        &[
            "trk",
            "trackingid",
            "lipi",
            "midtoken",
            "midsig",
            "trkemail",
            "eid",
        ],
        &[],
    ),
    (
        &["reddit.com"],
        &["share_id", "ref_source", "ref_campaign"],
        &[],
    ),
    (&["medium.com"], &["source"], &[]),
    (
        &["facebook.com"],
        &["mibextid", "sfnsn", "rdid", "share_url"],
        &[],
    ),
    (
        &AMAZON,
        &[
            "_encoding",
            "psc",
            "ref",
            "ref_",
            "tag",
            "linkcode",
            "linkid",
            "camp",
            "creative",
            "creativeasin",
            "content-id",
            "crid",
            "sprefix",
            "qid",
            "sr",
            "dib",
            "dib_tag",
        ],
        &["pd_rd_", "pf_rd_"],
    ),
];

fn tracks(name: &str, host: &str) -> bool {
    let key = percent_encoding::percent_decode_str(&name.replace('+', " "))
        .decode_utf8_lossy()
        .to_lowercase();
    if TRACKING_PARAMS.contains(&key.as_str())
        || TRACKING_PREFIXES.iter().any(|p| key.starts_with(p))
    {
        return true;
    }
    let host = host.strip_prefix("www.").unwrap_or(host);
    SITE_TRACKERS.iter().any(|(hosts, params, prefixes)| {
        hosts
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
            && (params.contains(&key.as_str()) || prefixes.iter().any(|p| key.starts_with(p)))
    })
}

pub fn clean_url(url: &str) -> String {
    let Some((base, rest)) = url.split_once('?').filter(|(base, _)| !base.contains('#')) else {
        return url.to_owned();
    };
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return url.to_owned();
    }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    let (params, fragment) = rest
        .find('#')
        .and_then(|at| rest.split_at_checked(at))
        .unwrap_or((rest, ""));
    let pairs: Vec<&str> = params.split('&').collect();
    let kept: Vec<&str> = pairs
        .iter()
        .copied()
        .filter(|pair| !pair.is_empty() && !tracks(pair.split('=').next().unwrap_or(""), &host))
        .collect();
    if kept.len() == pairs.len() {
        return url.to_owned();
    }
    let query = if kept.is_empty() {
        String::new()
    } else {
        format!("?{}", kept.join("&"))
    };
    format!("{base}{query}{fragment}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteAction {
    Go(String),
    Search(String),
}

pub fn classify_paste(text: &str) -> Option<PasteAction> {
    let (after_javascript, javascript) = strip_javascript_scheme(trim_typed(text));
    let trimmed = after_javascript.trim();
    if trimmed.is_empty() {
        return None;
    }
    let spaced_ok = !trimmed.chars().any(char::is_whitespace)
        || spaced_address(trimmed).is_some_and(|s| s.certain);
    let url = if !spaced_ok {
        None
    } else if javascript {
        fixup_url(trimmed)
    } else {
        address_url(trimmed)
    };
    match url {
        Some(url) if !starts_with_ci(&url, "about:") && !starts_with_ci(&url, "data:") => {
            Some(PasteAction::Go(clean_url(&url)))
        }
        _ => Some(PasteAction::Search(
            trimmed
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(2000)
                .collect(),
        )),
    }
}

pub(crate) fn address_key(u: &str) -> String {
    url::Url::parse(u.trim())
        .map(|p| p.to_string())
        .unwrap_or_else(|_| u.trim().to_owned())
}

pub fn same_address(a: &str, b: &str) -> bool {
    address_key(a) == address_key(b)
}

pub fn same_page(a: &str, b: &str) -> bool {
    let a = a.split_once('#').map_or(a, |(page, _)| page);
    let b = b.split_once('#').map_or(b, |(page, _)| page);
    a == b || app_url_for_display(a).is_some_and(|a| app_url_for_display(b) == Some(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const GOOGLE: &str = "https://www.google.com/search?q=%s";

    #[test]
    fn hosts_and_tlds_become_https_urls() {
        assert_eq!(fixup_url("github.com"), Some("https://github.com".into()));
        assert_eq!(
            fixup_url("github.com/ardia"),
            Some("https://github.com/ardia".into())
        );
        assert_eq!(
            fixup_url("news.ycombinator.com/item?id=1"),
            Some("https://news.ycombinator.com/item?id=1".into())
        );
        assert_eq!(
            fixup_url("xn--80ak6aa92e.com"),
            Some("https://xn--80ak6aa92e.com".into())
        );
        assert_eq!(fixup_url("example.notatld"), None);
        assert_eq!(
            fixup_url("example.notatld/path/"),
            Some("https://example.notatld/path/".into())
        );
    }

    #[test]
    fn local_addresses_ports_and_ips_use_http() {
        assert_eq!(fixup_url("localhost"), Some("http://localhost".into()));
        assert_eq!(
            fixup_url("localhost:3000"),
            Some("http://localhost:3000".into())
        );
        assert_eq!(fixup_url("192.168.1.1"), Some("http://192.168.1.1".into()));
        assert_eq!(fixup_url("[::1]:8080"), Some("http://[::1]:8080".into()));
        assert_eq!(fixup_url("router.lan"), Some("http://router.lan".into()));
        assert_eq!(fixup_url("devbox:8080"), Some("http://devbox:8080".into()));
        assert_eq!(fixup_url("1234"), None);
        assert_eq!(fixup_url("1.2.3.4.5"), None);
    }

    #[test]
    fn schemes_files_and_internal_pages() {
        assert_eq!(
            fixup_url("https://Example.com/A B"),
            Some("https://Example.com/A%20B".into())
        );
        assert_eq!(fixup_url("HTTP://x.org"), Some("http://x.org".into()));
        assert_eq!(
            fixup_url("/Users/me/My File.pdf"),
            Some("file:///Users/me/My%20File.pdf".into())
        );
        assert_eq!(fixup_url("about:blank"), Some("about:blank".into()));
        assert_eq!(fixup_url("about:settings"), Some("ardia://settings".into()));
        assert_eq!(fixup_url("ABOUT:BLANK#x"), Some("ABOUT:BLANK#x".into()));
        assert_eq!(
            fixup_url("ardia://settings/tabs"),
            Some("ardia://settings/tabs".into())
        );
        assert_eq!(
            fixup_url("chrome://extensions"),
            Some("ardia://extensions".into())
        );
        assert_eq!(
            fixup_url("mailto:me@example.com"),
            Some("mailto:me@example.com".into())
        );
        assert_eq!(fixup_url("javascript:alert(1)"), None);
        assert_eq!(fixup_url("  javascript:alert(1)"), None);
        assert_eq!(
            fixup_url("custom-app://do/thing"),
            Some("custom-app://do/thing".into())
        );
        assert_eq!(to_app_url("about:version"), "ardia://version");
        assert_eq!(to_engine_url("ardia://flags"), "chrome://flags");
    }

    #[test]
    fn chromium_page_aliases_round_trip_for_navigation_and_display() {
        for tail in [
            "settings",
            "settings/cookies",
            "flags",
            "extensions",
            "extensions/shortcuts",
            "gpu",
            "version",
            "crashes",
            "net-internals#dns",
            "inspect",
            "components",
            "policy",
            "dino",
            "settings/content?search=cookie#item",
        ] {
            let chrome = format!("chrome://{tail}");
            let ardia = format!("ardia://{tail}");
            for input in [&chrome, &ardia] {
                let fixed = fixup_url(input).unwrap();
                assert_eq!(fixed, ardia);
                assert_eq!(preserve_chrome_scheme(input, fixed.clone()), *input);
                assert_eq!(to_engine_url(&fixed), chrome);
                assert_eq!(url_for_display(input), ardia);
                assert!(same_page(&chrome, &ardia));
            }
        }
        for host in ["flags", "version", "settings", "settings/appearance"] {
            let about = format!("about:{host}");
            let chrome = format!("chrome://{host}");
            let fixed = fixup_url(&about).unwrap();
            assert_eq!(to_engine_url(&about), chrome);
            assert_eq!(to_engine_url(&fixed), chrome);
            assert_eq!(preserve_chrome_scheme(&about, fixed), chrome);
        }
        assert_eq!(
            preserve_chrome_scheme(
                "ABOUT:SETTINGS/appearance",
                fixup_url("ABOUT:SETTINGS/appearance").unwrap()
            ),
            "chrome://settings/appearance"
        );
        for input in [
            "view-source:chrome://version/",
            "view-source:ardia://version",
        ] {
            assert_eq!(url_for_display(input), "view-source:ardia://version");
            assert_eq!(breadcrumb_host(input), "view-source:ardia://version");
            assert!(same_page(input, "view-source:ardia://version#here"));
        }
        assert_eq!(
            to_engine_url(&fixup_url("view-source:chrome://version").unwrap()),
            "view-source:chrome://version"
        );
        assert!(same_page("chrome://flags/#experiments", "ardia://flags"));
        assert!(!same_page("chrome://settings/cookies", "ardia://settings"));
        assert!(!same_page(
            "chrome://version",
            "view-source:ardia://version"
        ));
        assert!(!same_page("https://version/", "http://version/"));
        for input in [
            "about:blank",
            "about:blank/",
            "about:blank/#foo",
            "ABOUT:BLANK/#foo",
            "about:srcdoc",
            "about:srcdoc/",
            "about:srcdoc/#foo",
            "about:srcdoc#here",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html",
            "devtools://devtools/bundled/inspector.html",
        ] {
            assert_eq!(fixup_url(input).as_deref(), Some(input));
            assert_eq!(to_app_url(input), input);
            assert_eq!(to_engine_url(input), input);
            assert_eq!(preserve_chrome_scheme(input, input.into()), input);
        }
    }

    #[test]
    fn plain_words_and_sentences_search() {
        assert_eq!(fixup_url("rust borrow checker"), None);
        assert_eq!(fixup_url("weather"), None);
        assert_eq!(
            resolve_input("rust lang", GOOGLE),
            "https://www.google.com/search?q=rust%20lang"
        );
        assert_eq!(
            resolve_input("?github.com", GOOGLE),
            "https://www.google.com/search?q=github.com"
        );
        assert_eq!(resolve_input("?", GOOGLE), "");
        assert_eq!(resolve_input("   ", GOOGLE), "");
        assert_eq!(
            classify("github.com"),
            InputKind::Url("https://github.com".into())
        );
        assert_eq!(
            classify("c++ & rust"),
            InputKind::Search("c++ & rust".into())
        );
    }

    #[test]
    fn go_links_open_over_http_while_other_one_word_paths_search() {
        for (typed, url) in [
            ("go/server", "http://go/server"),
            ("GO/Server", "http://GO/Server"),
            ("go/a/b", "http://go/a/b"),
            ("go/team-2026_roadmap", "http://go/team-2026_roadmap"),
            ("  go/server  ", "http://go/server"),
            ("go/", "http://go/"),
            ("go/server?x=1", "http://go/server?x=1"),
        ] {
            assert_eq!(fixup_url(typed).as_deref(), Some(url), "{typed}");
            assert_eq!(classify(typed), InputKind::Url(url.into()), "{typed}");
            assert_eq!(resolve_input(typed, GOOGLE), url, "{typed}");
        }
        for typed in [
            "foo/bar",
            "wiki/Setup",
            "tcp/ip",
            "24/7",
            "gopher/x",
            "go",
            "go//x",
            "go/my link",
        ] {
            assert_eq!(fixup_url(typed), None, "{typed}");
            assert!(
                matches!(classify(typed), InputKind::Search(_)),
                "{typed} stays a search"
            );
        }
    }

    #[test]
    fn spaced_addresses_need_certainty() {
        assert_eq!(
            fixup_url("en.wikipedia.org/wiki/New York"),
            Some("https://en.wikipedia.org/wiki/New%20York".into())
        );
        assert_eq!(
            fixup_url("example.com/search?q=a b"),
            Some("https://example.com/search?q=a%20b".into())
        );
        assert_eq!(fixup_url("example.com/some page"), None);
        assert_eq!(
            spaced_address_guess("example.com/some page"),
            Some("https://example.com/some%20page".into())
        );
        assert_eq!(
            fixup_url("localhost:3000/a b"),
            Some("http://localhost:3000/a%20b".into())
        );
    }

    #[test]
    fn search_templates_encode_like_encode_uri_component() {
        assert_eq!(
            search_url_for(GOOGLE, " a&b=c/ü "),
            "https://www.google.com/search?q=a%26b%3Dc%2F%C3%BC"
        );
        assert_eq!(
            search_url_for("https://x.example/?q=", "it's (ok)!"),
            "https://x.example/?q=it's%20(ok)!"
        );
        assert!(
            has_known_scheme("javascript:x")
                && has_known_scheme("foo://bar")
                && !has_known_scheme("foo:bar")
        );
    }

    #[test]
    fn app_routes_and_display_forms() {
        assert_eq!(
            app_url_route("ardia://history"),
            Some(AppRoute::Page("history"))
        );
        assert_eq!(
            app_url_route("ardia://plugin/reading/progress"),
            Some(AppRoute::Page("plugin"))
        );
        assert_eq!(
            app_url_route("ardia://settings/appearance?x=1"),
            Some(AppRoute::Settings(Some("appearance".into())))
        );
        assert_eq!(app_url_route("ardia://newtab"), Some(AppRoute::NewTab));
        for typed in [
            "chrome://newtab",
            "chrome://newtab/",
            "CHROME://NEWTAB",
            "chrome-native://newtab/",
            "ardia://newtab/",
        ] {
            let url = fixup_url(typed).expect("a URL");
            assert_eq!(url, crate::new_tab::NEW_TAB_ADDRESS, "{typed}");
            assert_eq!(
                preserve_chrome_scheme(typed, url.clone()),
                crate::new_tab::NEW_TAB_ADDRESS,
                "{typed}"
            );
            assert_eq!(app_url_route(&url), Some(AppRoute::NewTab), "{typed}");
        }
        assert_eq!(
            fixup_url("chrome://newtab-page/").as_deref(),
            Some("ardia://newtab-page/")
        );
        for routed in [
            "chrome://newtab/",
            "chrome-native://newtab/",
            "ARDIA://NEWTAB/",
        ] {
            assert_eq!(app_url_route(routed), Some(AppRoute::NewTab), "{routed}");
        }
        assert_eq!(
            app_url_route("ardia://gpu"),
            Some(AppRoute::Engine("chrome://gpu".into()))
        );
        assert_eq!(app_url_route("https://x.com"), None);
        assert_eq!(
            app_url_origin("chrome://settings/x"),
            Some("ardia://settings".into())
        );
        assert_eq!(
            host_of("https://user@WWW.Example.com:8080/x"),
            "example.com"
        );
        assert_eq!(display_url("https://www.example.com/"), "example.com");
        assert_eq!(
            url_for_display("https://user:pw@www.example.com/a?b"),
            "example.com/a?b"
        );
        assert_eq!(display_url("ardia://settings/"), "ardia://settings");
        assert_eq!(breadcrumb_host("https://www.github.com/x"), "github.com");
        assert_eq!(breadcrumb_host("http://localhost:3000/"), "localhost:3000");
    }

    #[test]
    fn display_url_trims_only_a_final_path_slash() {
        for (url, expected) in [
            ("https://a.example/", "a.example"),
            ("https://a.example/x/", "a.example/x"),
            ("https://a.example/x//", "a.example/x/"),
            ("https://a.example/?q=/", "a.example/?q=/"),
            ("https://a.example/x?q=/", "a.example/x?q=/"),
            ("https://a.example/x?q=", "a.example/x?q="),
            ("https://a.example/x#/foo/", "a.example/x#/foo/"),
        ] {
            assert_eq!(display_url(url), expected, "{url}");
        }
    }

    #[test]
    fn display_host_decodes_single_script_punycode_only() {
        assert_eq!(display_host("xn--mnchen-3ya.de"), "münchen.de");
        assert_eq!(display_host("xn--80ak6aa92e.com"), "xn--80ak6aa92e.com");
        assert_eq!(display_host("xn--80ak6aa92e.ru"), "аррӏе.ru");
        assert_eq!(display_host("example.com"), "example.com");
        assert_eq!(display_host("xn--ab$.com"), "xn--ab$.com");
        assert_eq!(display_host("xn--mxa1ak.com"), "xn--mxa1ak.com");
        assert_eq!(display_host("xn--mxapd.com"), "xn--mxapd.com");
        assert_eq!(display_host("xn--gogle-0ta.com"), "xn--gogle-0ta.com");
        assert_eq!(display_host("xn--80ak6aa92e.."), "xn--80ak6aa92e..");
    }

    #[test]
    fn tracking_parameters_are_stripped_from_pastes() {
        assert_eq!(
            clean_url("https://x.com/a?utm_source=a&id=3&fbclid=9#top"),
            "https://x.com/a?id=3#top"
        );
        assert_eq!(
            clean_url("https://www.youtube.com/watch?v=1&si=abc"),
            "https://www.youtube.com/watch?v=1"
        );
        assert_eq!(
            clean_url("https://shop.example/?si=keep"),
            "https://shop.example/?si=keep"
        );
        assert_eq!(clean_url("ftp://x/?utm_source=1"), "ftp://x/?utm_source=1");
        assert_eq!(
            clean_url("https://www.amazon.de/dp/1?pd_rd_w=x&th=1"),
            "https://www.amazon.de/dp/1?th=1"
        );
        assert_eq!(
            classify_paste(" https://a.com/?utm_medium=x "),
            Some(PasteAction::Go("https://a.com/".into()))
        );
        assert_eq!(
            classify_paste("javascript:javascript:evil.com"),
            Some(PasteAction::Go("https://evil.com".into()))
        );
        assert_eq!(
            classify_paste("two\n words"),
            Some(PasteAction::Search("two words".into()))
        );
        assert_eq!(classify_paste("   "), None);
    }

    #[test]
    fn nested_view_source_javascript_pastes_never_navigate() {
        let nested = "view-source:view-source:javascript:alert(1)";
        assert_eq!(
            classify_paste(nested),
            Some(PasteAction::Search(nested.into()))
        );
    }

    #[test]
    fn custom_domain_emails_open_their_bare_domain() {
        for (email, site) in [
            ("haroon@jamil.no", "https://jamil.no"),
            ("  Haroon@Jamil.NO  ", "https://jamil.no"),
            ("ops@mail.acme.io", "https://mail.acme.io"),
            ("first.last+tag@jamil.no", "https://jamil.no"),
            ("<haroon@jamil.no>", "https://jamil.no"),
            ("haroon@münchen.de", "https://xn--mnchen-3ya.de"),
            ("haroon@MÜNCHEN.DE", "https://xn--mnchen-3ya.de"),
            ("haroon@xn--mnchen-3ya.de", "https://xn--mnchen-3ya.de"),
            ("haroon@ｊａｍｉｌ.no", "https://jamil.no"),
            ("haroon@jamil\u{3002}no", "https://jamil.no"),
            ("ivan@пример.рф", "https://xn--e1afmkfd.xn--p1ai"),
            (
                "ivan@xn--e1afmkfd.xn--p1ai",
                "https://xn--e1afmkfd.xn--p1ai",
            ),
            ("josé@jamil.no", "https://jamil.no"),
            ("paypal.com@evil.com", "https://evil.com"),
        ] {
            assert_eq!(email_domain_url(email).as_deref(), Some(site), "{email}");
            assert_eq!(fixup_url(email), None, "{email}");
            assert_eq!(resolve_input(email, GOOGLE), site, "{email}");
            assert_eq!(classify(email), InputKind::Url(site.into()), "{email}");
            assert_eq!(
                classify_paste(email),
                Some(PasteAction::Go(site.into())),
                "{email}"
            );
            assert!(!email_domain_url(email).unwrap().contains('@'));
        }
        assert_eq!(display_url("https://xn--mnchen-3ya.de"), "münchen.de");
        assert_eq!(display_url("https://xn--e1afmkfd.xn--p1ai"), "пример.рф");
    }

    #[test]
    fn pasted_javascript_emails_stay_searches() {
        for pasted in [
            "javascript:haroon@jamil.no",
            " JavaScript:haroon@jamil.no ",
            "javascript:javascript:haroon@jamil.no",
            "\u{7f}javascript:haroon@jamil.no",
            "\u{7f} \u{1}javascript:haroon@jamil.no",
            "\u{1}javascript:\u{7f}javascript:haroon@jamil.no",
        ] {
            assert_eq!(
                classify_paste(pasted),
                Some(PasteAction::Search(
                    without_javascript_scheme(pasted.trim()).trim().into()
                )),
                "{pasted}"
            );
            assert_eq!(classify(pasted), InputKind::Search(pasted.trim().into()));
            assert_eq!(
                resolve_input(pasted, GOOGLE),
                search_url_for(GOOGLE, pasted)
            );
        }
        assert_eq!(
            classify_paste("javascript:javascript:evil.com"),
            Some(PasteAction::Go("https://evil.com".into()))
        );
    }

    #[test]
    fn webmail_emails_stay_searches() {
        for email in [
            "haroon@gmail.com",
            "Haroon@GMAIL.com",
            "foo@icloud.com",
            "a@proton.me",
            "a@outlook.com",
            "a@hotmail.com",
            "a@yahoo.co.uk",
            "a@pm.me",
            "a@fastmail.com",
            "a@hey.com",
            "a@qq.com",
            "a@mailbox.org",
            "haroon@ｇｍａｉｌ.com",
            "haroon@GMAIL\u{3002}com",
            "haroon@ＧＭＡＩＬ．ＣＯＭ",
        ] {
            assert_eq!(email_domain_url(email), None, "{email}");
            assert_eq!(
                resolve_input(email, GOOGLE),
                search_url_for(GOOGLE, email),
                "{email}"
            );
            assert_eq!(classify(email), InputKind::Search(email.into()), "{email}");
            assert_eq!(
                classify_paste(email),
                Some(PasteAction::Search(email.into())),
                "{email}"
            );
        }
        assert_eq!(
            email_domain_url("a@mail.gmail.com").as_deref(),
            Some("https://mail.gmail.com")
        );
    }

    #[test]
    fn malformed_or_dangerous_email_shapes_never_become_email_sites() {
        for input in [
            "https://paypal.com@evil.com",
            "http://user@host.com",
            "https://user@host.com",
            "mailto:haroon@jamil.no",
            "javascript:haroon@jamil.no",
            "evil.com/x@victim.com",
            "user:pass@jamil.no",
            "foo@bar.com:8080",
            "foo@bar.com/path",
            "haroon@jamil.no/path",
            "haroon@jamil.no?x=1",
            "haroon@jamil.no#top",
            "haroon@jamil.no.",
            "haroon@jamil..no",
            "haroon@-jamil.no",
            "haroon@jamil.notatld",
            "haroon@localhost",
            "haroon@127.0.0.1",
            "haroon@[::1]",
            "haroon@foo.local",
            "haroon@foo.internal",
            "haroon@foo.lan",
            "haroon@foo.test",
            "haroon@foo.localhost",
            "haroon@router.home.arpa",
            "haroon@jamil",
            "@jamil.no",
            "haroon@",
            "haroon@@jamil.no",
            "a@b@jamil.no",
            ".haroon@jamil.no",
            "haroon.@jamil.no",
            "har..oon@jamil.no",
            "\"haroon\"@jamil.no",
            "har oon@jamil.no",
            "haroon @jamil.no",
            "haroon@jam il.no",
            "haroon@jamil.no extra",
            "har\u{202e}oon@jamil.no",
            "haroon@jam\u{200b}il.no",
            "haroon\u{0}@jamil.no",
            "<haroon@jamil.no",
            "haroon@jamil.no>",
            "<<haroon@jamil.no>>",
            "har<oon@jamil.no",
            "haroon@jamil.no\\x",
            "haroon@example.xn--a",
            "haroon@example.xn--zzzz",
            "haroon@xn--a.no",
            "haroon@jamil%2eno",
            "haroon@jamil_x.no",
            "haroon@jamil\u{ff0f}x.no",
            "haroon@jamil\u{ff1a}80.no",
            "har\u{61c}oon@jamil.no",
            "har\u{34f}oon@jamil.no",
            "haroon@jam\u{61c}il.no",
            "haroon@jam\u{34f}il.no",
            "har\u{fe0f}oon@jamil.no",
            "haroon@jam\u{fe0f}il.no",
            "har\u{fe00}oon@jamil.no",
            "haroon@jamil.no\u{fe0e}",
            "har\u{e0100}oon@jamil.no",
            "haroon@jam\u{e01ef}il.no",
            "har\u{e0041}oon@jamil.no",
            "haroon@jam\u{e0041}il.no",
        ] {
            assert_eq!(email_domain_url(input), None, "{input:?}");
            let resolved = resolve_input(input, GOOGLE);
            assert!(
                !resolved.starts_with("https://jamil.no")
                    && !resolved.starts_with("https://victim.com"),
                "{input:?} -> {resolved}"
            );
        }
        assert_eq!(
            email_domain_url(&format!("{}@jamil.no", "a".repeat(65))),
            None
        );
        assert_eq!(
            email_domain_url(&format!("a@{}.no", "b.".repeat(130))),
            None
        );
        assert_eq!(email_domain_url(&format!("a@{}.com", "b".repeat(64))), None);
        assert_eq!(
            email_domain_url(&format!("a@mail.{}.com", "b".repeat(64))),
            None
        );
        assert_eq!(email_domain_url(&format!("a@{}.de", "ü".repeat(60))), None);
        let longest = "b".repeat(63);
        assert_eq!(
            email_domain_url(&format!("a@{longest}.com")),
            Some(format!("https://{longest}.com"))
        );
    }

    proptest! {
        #[test]
        fn email_sites_are_bare_https_hosts(input in "\\PC{0,40}") {
            if let Some(url) = email_domain_url(&input) {
                let host = url.strip_prefix("https://").expect("https");
                prop_assert!(!host.contains(['@', ':', '/', '?', '#', '[', ']']), "{}", url);
                prop_assert!(!host.chars().any(is_hidden_char), "{}", url);
                prop_assert!(!is_webmail_domain(host));
                prop_assert!(!is_local_host(host));
            }
        }

        #[test]
        fn fixup_never_panics_and_never_returns_javascript(input in "\\PC{0,40}") {
            if let Some(url) = fixup_url(&input) {
                prop_assert!(!is_javascript_url(&url));
            }
            let _ = classify_paste(&input);
            let _ = display_url(&input);
            let _ = host_of(&input);
            let _ = clean_url(&input);
        }

        #[test]
        fn resolved_input_is_a_url_or_a_search(input in "[a-z .:/?#0-9]{1,30}") {
            let resolved = resolve_input(&input, GOOGLE);
            prop_assert!(resolved.is_empty() || resolved.contains("://") || resolved.starts_with("about:") || resolved.contains(':'));
        }
    }
}
