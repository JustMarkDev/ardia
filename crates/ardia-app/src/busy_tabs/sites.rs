use std::net::Ipv6Addr;

const NAME_CHARS: usize = 24;

fn web_parts(address: &str) -> Option<(String, String)> {
    let url = url::Url::parse(address).ok()?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = match url.host()? {
        url::Host::Ipv6(ip) => format!("[{ip}]"),
        other => other.to_string().trim_end_matches('.').to_ascii_lowercase(),
    };
    Some((scheme.to_owned(), host))
}

pub fn site_to_keep_active(address: &str) -> Option<String> {
    let (_, host) = web_parts(address)?;
    let site = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    (!site.is_empty()).then_some(site)
}

fn label_chars(label: &str) -> bool {
    !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn rule_matches(rule: &str, page_scheme: &str, page_host: &str) -> bool {
    let rule = rule.trim().to_lowercase();
    let (scheme, rest) = match rule.split_once("://") {
        Some((scheme @ ("http" | "https"), rest)) => (Some(scheme.to_owned()), rest.to_owned()),
        Some(_) => return false,
        None => (None, rule.clone()),
    };
    let rest = rest.strip_suffix('/').unwrap_or(&rest);
    if scheme
        .as_deref()
        .is_some_and(|scheme| scheme != page_scheme)
    {
        return false;
    }
    if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        let shape = !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_hexdigit() || b == b':');
        let canonical = inner
            .parse::<Ipv6Addr>()
            .is_ok_and(|ip| ip.to_string() == inner);
        return shape && canonical && page_host == rest;
    }
    let (exact, rest) = match rest.strip_prefix('.') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let kept = rest.strip_suffix('.').unwrap_or(rest);
    if !kept.split('.').all(label_chars) {
        return false;
    }
    page_host == kept || (!exact && page_host.ends_with(&format!(".{kept}")))
}

pub fn kept_active(address: &str, rules: &[String]) -> bool {
    let Some((scheme, host)) = web_parts(address) else {
        return false;
    };
    rules.iter().any(|rule| rule_matches(rule, &scheme, &host))
}

pub fn toast_name(raw: &str) -> String {
    let mut clean = String::with_capacity(raw.len());
    let mut space = false;
    for c in raw.chars() {
        let blank = c.is_whitespace()
            || c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{00AD}' | '\u{2028}' | '\u{2029}');
        if blank {
            space = true;
            continue;
        }
        if space && !clean.is_empty() {
            clean.push(' ');
        }
        space = false;
        clean.push(c);
    }
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() > NAME_CHARS {
        let cut: String = chars[..NAME_CHARS - 1].iter().collect();
        format!("{}…", cut.trim_end())
    } else {
        clean
    }
}

pub fn warning_title(names: &[String], site: Option<&str>) -> String {
    match names {
        [one] => format!("“{one}” is using a lot of power"),
        many => format!(
            "{} {} tabs are using a lot of power",
            many.len(),
            site.map(toast_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "background".into())
        ),
    }
}
