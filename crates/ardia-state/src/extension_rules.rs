use std::collections::BTreeSet;

pub const MAX_SITE_LENGTH: usize = 2048;

pub const INVALID_SITE: &str = "Enter a site like example.com or https://*.example.com. A port needs http:// or https:// in front.";

pub const NOT_A_STORE_LINK: &str = "That isn't a link to an extension in the Chrome Web Store.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtensionInstallSource {
    WebStore,
    Unpacked,
    #[default]
    Other,
}

impl ExtensionInstallSource {
    pub fn from_engine_row(row: &serde_json::Value) -> Self {
        let location = row.get("location").and_then(serde_json::Value::as_str);
        match location {
            Some("UNPACKED") => Self::Unpacked,
            Some("FROM_STORE") => Self::WebStore,
            _ if row.get("fromWebStore").and_then(serde_json::Value::as_bool) == Some(true) => {
                Self::WebStore
            }
            None if row
                .get("path")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|path| !path.is_empty()) =>
            {
                Self::Unpacked
            }
            _ => Self::Other,
        }
    }
}

pub fn is_extension_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

pub fn web_store_extension_id(url_or_id: &str) -> Option<String> {
    let text = url_or_id.trim();
    if is_extension_id(text) {
        return Some(text.to_owned());
    }
    let url = url::Url::parse(text).ok()?;
    let host = url.host_str()?;
    let store = host == "chromewebstore.google.com"
        || (host == "chrome.google.com" && url.path().starts_with("/webstore/"));
    if !store {
        return None;
    }
    url.path()
        .split('/')
        .find(|part| is_extension_id(part))
        .map(str::to_owned)
}

pub fn web_store_detail_url(id: &str) -> String {
    format!("https://chromewebstore.google.com/detail/{id}")
}

fn split_scheme(text: &str) -> Option<(&str, &str)> {
    let at = text.find("://")?;
    let scheme = &text[..at];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    let valid = first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    valid.then(|| (scheme, &text[at + 3..]))
}

fn port_of(authority: &str) -> Option<&str> {
    let after = if authority.starts_with('[') {
        authority.find(']').map_or("", |end| &authority[end + 1..])
    } else {
        authority
    };
    after.find(':').map(|colon| &after[colon + 1..])
}

fn is_dotted_quad(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn numeric_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix("0x") {
        return hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    !lower.is_empty() && lower.bytes().all(|b| b.is_ascii_digit())
}

fn valid_port(port: &str) -> bool {
    let digits = !port.is_empty()
        && port.len() <= 5
        && !port.starts_with('0')
        && port.bytes().all(|b| b.is_ascii_digit());
    digits && port.parse::<u32>().is_ok_and(|n| n <= 65535)
}

pub fn extension_site_pattern(typed: &str) -> Option<String> {
    let trimmed = typed.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_SITE_LENGTH
        || trimmed.chars().any(char::is_whitespace)
    {
        return None;
    }
    let (scheme, rest) = match split_scheme(trimmed) {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("*".to_owned(), trimmed),
    };
    if !matches!(scheme.as_str(), "*" | "http" | "https") {
        return None;
    }
    let wildcard = rest.starts_with("*.");
    let rest = if wildcard { &rest[2..] } else { rest };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains(['@', '%', '\\']) {
        return None;
    }
    let port = port_of(authority);
    if let Some(port) = port
        && (scheme == "*" || !valid_port(port))
    {
        return None;
    }
    let raw_host = match port {
        Some(port) => &authority[..authority.len() - port.len() - 1],
        None => authority,
    };
    if !raw_host.starts_with('[') {
        let last = raw_host
            .trim_end_matches('.')
            .rsplit('.')
            .next()
            .unwrap_or_default();
        if numeric_label(last) && !is_dotted_quad(raw_host.trim_end_matches('.')) {
            return None;
        }
    }
    let base = if scheme == "*" { "https" } else { &scheme };
    let parsed = url::Url::parse(&format!("{base}://{raw_host}/")).ok()?;
    let host = match parsed.host()? {
        url::Host::Domain(domain) => domain.to_owned(),
        url::Host::Ipv4(ip) => ip.to_string(),
        url::Host::Ipv6(ip) => format!("[{ip}]"),
    };
    if host.is_empty() {
        return None;
    }
    if !host.starts_with('[')
        && !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return None;
    }
    if wildcard
        && (host.starts_with('[')
            || is_dotted_quad(&host)
            || !host.trim_end_matches('.').contains('.'))
    {
        return None;
    }
    let star = if wildcard { "*." } else { "" };
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("{scheme}://{star}{host}{port}/*"))
}

pub const NOT_ASKED: &str = "This extension doesn't ask for that site";
pub const COVERS_EVERY_SITE: &str = "That covers every site";
pub const NOT_ASKED_WITH_SUBDOMAINS: &str =
    "This extension doesn't ask for that site or any of its subdomains.";
pub const TOO_WIDE: &str = "That name is shared by sites run by others, so its subdomains can't be given together. Enter the full site instead.";

pub fn extension_site_with_subdomains(pattern: &str) -> Option<String> {
    let label = extension_site_label(pattern);
    if label.contains("*.") {
        return None;
    }
    let widened = match label.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://*.{rest}"),
        None => format!("*.{label}"),
    };
    extension_site_pattern(&widened)
}

pub fn subdomain_offer(label: &str) -> String {
    format!(
        "This extension doesn't ask for {label} itself. Allow {label} and all its subdomains? It gets the ones it asks for, now and after it updates."
    )
}

pub fn engine_refusal(problem: &str) -> &str {
    let trimmed = problem.trim();
    trimmed.strip_suffix('.').unwrap_or(trimmed)
}

pub fn extension_site_label(pattern: &str) -> String {
    let without_scheme = pattern.strip_prefix("*://").unwrap_or(pattern);
    without_scheme
        .strip_suffix("/*")
        .unwrap_or(without_scheme)
        .to_owned()
}

pub const PRIVACY_WARNING: &str = "Change your privacy-related settings";

const PERMISSION_WARNINGS: [(&str, &str); 20] = [
    ("bookmarks", "Read and change your bookmarks"),
    ("clipboardRead", "Read data you copy and paste"),
    ("clipboardWrite", "Modify data you copy and paste"),
    (
        "contentSettings",
        "Change your settings that control websites' access to features such as cookies, JavaScript, plugins, geolocation, microphone, camera etc.",
    ),
    ("desktopCapture", "Capture content of your screen"),
    ("downloads", "Manage your downloads"),
    ("downloads.open", "Open downloaded files"),
    ("geolocation", "Detect your physical location"),
    ("management", "Manage your apps, extensions, and themes"),
    (
        "nativeMessaging",
        "Communicate with cooperating native applications",
    ),
    ("notifications", "Display notifications"),
    ("privacy", PRIVACY_WARNING),
    ("readingList", "Read and change entries in the reading list"),
    (
        "sessions",
        "Read your browsing history on all your signed-in devices",
    ),
    ("system.storage", "Identify and eject storage devices"),
    ("tabCapture", "Capture content of your screen"),
    ("tabGroups", "View and manage your tab groups"),
    (
        "topSites",
        "Read a list of your most frequently visited websites",
    ),
    ("ttsEngine", "Read all text spoken using synthesized speech"),
    (
        "webAuthenticationProxy",
        "Read and change all your data on all websites",
    ),
];

fn host_label(pattern: &str) -> Option<String> {
    let at = pattern.find("://")?;
    if at == 0 {
        return None;
    }
    let rest = &pattern[at + 3..];
    let (wild, rest) = match rest.strip_prefix("*.") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() {
        return None;
    }
    Some(if wild {
        format!("all {host} sites")
    } else {
        host.to_owned()
    })
}

fn all_hosts_pattern(pattern: &str) -> bool {
    if pattern == "<all_urls>" {
        return true;
    }
    ["*", "http", "https", "ws", "wss"]
        .iter()
        .any(|scheme| pattern.starts_with(&format!("{scheme}://*/")))
}

pub fn permission_warnings(permissions: &[String], host_permissions: &[String]) -> Vec<String> {
    let perms: BTreeSet<&str> = permissions.iter().map(String::as_str).collect();
    let hosts: Vec<&String> = host_permissions
        .iter()
        .filter(|h| {
            !["chrome:", "chrome-extension:", "about:", "data:"]
                .iter()
                .any(|scheme| h.starts_with(scheme))
        })
        .collect();
    let all_hosts = hosts.iter().any(|h| all_hosts_pattern(h)) || perms.contains("debugger");
    let mut warnings: Vec<String> = Vec::new();
    if all_hosts || perms.contains("proxy") || perms.contains("pageCapture") {
        warnings.push("Read and change all your data on all websites".to_owned());
    } else if !hosts.is_empty() {
        let mut names: Vec<String> = Vec::new();
        for name in hosts.iter().filter_map(|h| host_label(h)) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        match names.as_slice() {
            [] => {}
            [one] => warnings.push(format!("Read and change your data on {one}")),
            [one, two] => warnings.push(format!("Read and change your data on {one} and {two}")),
            [one, two, three] => warnings.push(format!(
                "Read and change your data on {one}, {two}, and {three}"
            )),
            _ => warnings.push("Read and change your data on a number of websites".to_owned()),
        }
    }
    let clipboard = perms.contains("clipboardRead") && perms.contains("clipboardWrite");
    if clipboard {
        warnings.push("Read and modify data you copy and paste".to_owned());
    }
    for (permission, message) in PERMISSION_WARNINGS {
        if clipboard && permission.starts_with("clipboard") {
            continue;
        }
        if perms.contains(permission) {
            warnings.push(message.to_owned());
        }
    }
    if perms.contains("declarativeNetRequest")
        && !all_hosts
        && !perms.contains("declarativeNetRequestWithHostAccess")
    {
        warnings.push("Block content on any page".to_owned());
    }
    let history = perms.contains("history");
    if !history && (perms.contains("tabs") || perms.contains("webNavigation")) && !all_hosts {
        warnings.push("Read your browsing history".to_owned());
    }
    if history {
        warnings
            .push("Read and change your browsing history on all your signed-in devices".to_owned());
    }
    let mut seen = BTreeSet::new();
    warnings.retain(|w| seen.insert(w.clone()));
    warnings
}

pub const BADGE_CHARS: usize = 4;
const BADGE_UNITS: [&str; 4] = ["", "k", "m", "b"];
const BADGE_COUNT_DIGITS: usize = 24;

pub fn badge_text(text: &str) -> String {
    if text.chars().nth(BADGE_CHARS).is_none() {
        return text.to_owned();
    }
    rounded_count(text).unwrap_or_else(|| text.chars().take(BADGE_CHARS).collect())
}

fn rounded_count(text: &str) -> Option<String> {
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let amount = unsigned.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let suffix = &unsigned[amount.len()..];
    let first_unit = BADGE_UNITS
        .iter()
        .position(|unit| unit.eq_ignore_ascii_case(suffix))?;
    let (whole, fraction) = match amount.split_once('.') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (amount, ""),
    };
    let digits = format!("{whole}{fraction}");
    if whole.is_empty()
        || digits.len() > BADGE_COUNT_DIGITS
        || !digits.bytes().all(|digit| digit.is_ascii_digit())
    {
        return None;
    }
    let value: u128 = digits.parse().ok()?;
    let mut one = 10_u128.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    for unit in &BADGE_UNITS[first_unit..] {
        let unit = if suffix.chars().any(|c| c.is_ascii_uppercase()) {
            unit.to_ascii_uppercase()
        } else {
            (*unit).to_owned()
        };
        let tenths = (value * 20 + one) / (one * 2);
        let ones = (value * 2 + one) / (one * 2);
        let amounts = [
            match tenths % 10 {
                0 => (tenths / 10).to_string(),
                tenth => format!("{}.{tenth}", tenths / 10),
            },
            ones.to_string(),
        ];
        for amount in amounts {
            if sign.len() + amount.len() + unit.len() <= BADGE_CHARS {
                return Some(format!("{sign}{amount}{unit}"));
            }
        }
        one = one.checked_mul(1000)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abcdefghijklmnopabcdefghijklmnop";

    #[test]
    fn a_long_badge_count_is_rounded_to_fit_instead_of_cut() {
        for (text, shown) in [
            ("", ""),
            ("3", "3"),
            ("1.2k", "1.2k"),
            ("new", "new"),
            ("123.8k", "124k"),
            ("12.34k", "12k"),
            ("1.234k", "1.2k"),
            ("45.6M", "46M"),
            ("-12.5k", "-13k"),
            ("12345", "12k"),
            ("1000.4", "1000"),
            ("999.9k", "1m"),
            ("999.96K", "1M"),
            ("1.15k", "1.2k"),
            ("1.45K", "1.5K"),
            ("0.0000001k", "0k"),
            ("hello", "hell"),
            ("12345b", "1234"),
            ("12.kk", "12.k"),
            ("1234.", "1234"),
            ("ééééé", "éééé"),
            ("99999999999999999999999999999999999999999", "9999"),
        ] {
            assert_eq!(badge_text(text), shown, "badge {text:?}");
        }
    }

    #[test]
    fn every_badge_count_up_to_a_million_stays_within_half_a_step_and_four_characters() {
        for count in 0..=1_000_000_u32 {
            let shown = badge_text(&count.to_string());
            assert!(shown.len() <= BADGE_CHARS, "{count} shows {shown}");
            let (number, unit) = match shown.strip_suffix(['k', 'm']) {
                Some(number) if shown.ends_with('k') => (number, 1_000.0),
                Some(number) => (number, 1_000_000.0),
                None => (shown.as_str(), 1.0),
            };
            let step = if number.contains('.') || (unit > 1.0 && number.len() == 1) {
                unit / 10.0
            } else {
                unit
            };
            let value: f64 = number.parse().expect("a number");
            assert!(
                (value * unit - f64::from(count)).abs() <= step / 2.0 + 1e-6,
                "{count} shows {shown}"
            );
        }
    }

    #[test]
    fn store_links_and_bare_ids_give_the_extension_id() {
        assert_eq!(web_store_extension_id(ID).as_deref(), Some(ID));
        assert_eq!(
            web_store_extension_id(&format!(
                " https://chromewebstore.google.com/detail/ublock/{ID}?hl=en "
            ))
            .as_deref(),
            Some(ID)
        );
        assert_eq!(
            web_store_extension_id(&format!("https://chrome.google.com/webstore/detail/x/{ID}"))
                .as_deref(),
            Some(ID)
        );
        assert_eq!(
            web_store_extension_id(&format!("https://chrome.google.com/other/{ID}")),
            None
        );
        assert_eq!(
            web_store_extension_id(&format!("https://evil.com/detail/{ID}")),
            None
        );
        assert_eq!(
            web_store_extension_id("ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP"),
            None
        );
        assert_eq!(
            web_store_extension_id("chromewebstore.google.com/detail/x"),
            None
        );
    }

    #[test]
    fn typed_sites_become_match_patterns_like_the_old_app() {
        let cases = [
            ("example.com", Some("*://example.com/*")),
            ("  Example.COM/path?q#h ", Some("*://example.com/*")),
            ("https://*.example.com", Some("https://*.example.com/*")),
            ("http://example.com:8080", Some("http://example.com:8080/*")),
            ("example.com:8080", None),
            ("https://example.com:0", None),
            ("https://example.com:65536", None),
            ("ftp://example.com", None),
            ("*.com", None),
            ("*.1.2.3.4", None),
            ("1.2.3.4", Some("*://1.2.3.4/*")),
            ("1.2.3", None),
            ("user@example.com", None),
            ("exa mple.com", None),
            ("", None),
            ("bücher.de", Some("*://xn--bcher-kva.de/*")),
            ("[::1]", Some("*://[::1]/*")),
        ];
        for (typed, want) in cases {
            assert_eq!(extension_site_pattern(typed).as_deref(), want, "{typed}");
        }
        assert_eq!(extension_site_pattern(&"a".repeat(2049)), None);
    }

    #[test]
    fn site_labels_drop_only_the_any_scheme_and_path() {
        assert_eq!(extension_site_label("*://example.com/*"), "example.com");
        assert_eq!(
            extension_site_label("https://*.example.com/*"),
            "https://*.example.com"
        );
        assert_eq!(extension_site_label("<all_urls>"), "<all_urls>");
    }

    #[test]
    fn a_site_widens_to_its_subdomains_only_when_that_is_a_site_too() {
        let wide = |pattern: &str| extension_site_with_subdomains(pattern);
        assert_eq!(
            wide("*://facebook.com/*").as_deref(),
            Some("*://*.facebook.com/*")
        );
        assert_eq!(
            wide("https://facebook.com/*").as_deref(),
            Some("https://*.facebook.com/*")
        );
        assert_eq!(
            wide("http://example.com:8080/*").as_deref(),
            Some("http://*.example.com:8080/*")
        );
        assert_eq!(wide("*://*.facebook.com/*"), None);
        assert_eq!(wide("*://localhost/*"), None);
        assert_eq!(wide("*://192.168.1.4/*"), None);
        assert_eq!(
            engine_refusal(" This extension doesn't ask for that site. "),
            NOT_ASKED
        );
        assert!(subdomain_offer("facebook.com").starts_with(
            "This extension doesn't ask for facebook.com itself. Allow facebook.com and all its subdomains?"
        ));
    }

    #[test]
    fn permission_warnings_follow_the_old_rules() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            permission_warnings(&s(&["tabs", "storage"]), &s(&["<all_urls>"])),
            vec!["Read and change all your data on all websites"]
        );
        assert_eq!(
            permission_warnings(&s(&["tabs"]), &s(&["https://*.a.com/*", "https://b.com/*"])),
            vec![
                "Read and change your data on all a.com sites and b.com",
                "Read your browsing history"
            ]
        );
        assert_eq!(
            permission_warnings(&s(&["clipboardRead", "clipboardWrite", "history"]), &[]),
            vec![
                "Read and modify data you copy and paste",
                "Read and change your browsing history on all your signed-in devices"
            ]
        );
        assert_eq!(
            permission_warnings(&s(&["declarativeNetRequest"]), &s(&["chrome://x/*"])),
            vec!["Block content on any page"]
        );
        assert_eq!(
            permission_warnings(
                &[],
                &s(&[
                    "https://a.com/*",
                    "https://b.com/*",
                    "https://c.com/*",
                    "https://d.com/*"
                ])
            ),
            vec!["Read and change your data on a number of websites"]
        );
        assert!(permission_warnings(&[], &[]).is_empty());
    }
}
