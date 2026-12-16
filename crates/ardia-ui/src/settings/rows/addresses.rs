pub fn keep_active_site_of(typed: &str) -> String {
    let text = typed.trim();
    let (scheme, rest) = match text.find("://") {
        Some(at)
            if at > 0
                && text[..at]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                && text[..1].chars().all(|c| c.is_ascii_alphabetic()) =>
        {
            (text[..at + 3].to_lowercase(), &text[at + 3..])
        }
        _ => (String::new(), text),
    };
    let split = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(split);
    let tail = if tail == "/" { "" } else { tail };
    format!("{scheme}{}{tail}", host.to_lowercase())
}

pub fn keep_active_site_valid(site: &str) -> bool {
    if site.is_empty() || site.chars().any(char::is_whitespace) {
        return false;
    }
    let host = site.split("://").last().unwrap_or(site);
    let host = host.split(['/', '?', '#', ':']).next().unwrap_or("");
    let host = host.trim_start_matches("[*.]").trim_start_matches("*.");
    !host.is_empty()
        && (host.contains('.') || host == "localhost")
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c) || !c.is_ascii())
}

pub fn custom_new_tab_url(typed: &str) -> Option<String> {
    ardia_state::new_tab_home::home_address(typed)
}
