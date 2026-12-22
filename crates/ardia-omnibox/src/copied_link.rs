use crate::url::clean_url;

const LINE_BREAKS: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];

#[must_use]
pub fn clean_link_title(title: &str, url: &str) -> Option<String> {
    let one_line = title
        .split(LINE_BREAKS)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if one_line.is_empty() {
        return None;
    }
    if one_line == url.trim() {
        return Some(clean_url(url));
    }
    let clean = clean_url(url);
    let label = ["://", "://www."].into_iter().find_map(|start| {
        let (_, shown) = url.trim().split_once(start)?;
        let same = shown.trim_end_matches('/') == one_line.trim_end_matches('/');
        same.then(|| clean.trim().split_once(start))?
    });
    Some(label.map_or_else(|| clean_url(&one_line), |(_, label)| label.to_owned()))
}

#[must_use]
pub fn markdown_link(title: &str, url: &str) -> String {
    let clean = clean_url(url);
    let label = clean_link_title(title, url).unwrap_or_else(|| clean.clone());
    let label = without_entities(&escaped(&label, r"\[]*_`<>~"));
    format!("[{label}]({})", destination(&clean))
}

#[must_use]
pub fn copied_links<'a>(
    links: impl IntoIterator<Item = (&'a str, &'a str)>,
    markdown: bool,
) -> String {
    let lines: Vec<String> = links
        .into_iter()
        .map(|(title, url)| {
            if markdown {
                markdown_link(title, url)
            } else {
                clean_url(url)
            }
        })
        .collect();
    if markdown && lines.len() > 1 {
        format!("- {}", lines.join("\n- "))
    } else {
        lines.join("\n")
    }
}

fn destination(url: &str) -> String {
    let one_line = without_entities(&url.replace('\r', "%0D").replace('\n', "%0A"));
    if one_line.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>')) {
        format!("<{}>", escaped(&one_line, r"<>\"))
    } else {
        escaped(&one_line, r"()\")
    }
}

fn escaped(text: &str, special: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if special.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn without_entities(text: &str) -> String {
    let mut parts = text.split('&');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str(if starts_entity(part) { "&amp;" } else { "&" });
        out.push_str(part);
    }
    out
}

fn starts_entity(after: &str) -> bool {
    after
        .strip_prefix('#')
        .unwrap_or(after)
        .split_once(';')
        .is_some_and(|(name, _)| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_that_is_the_address_without_its_scheme_loses_its_trackers() {
        for (title, url, label) in [
            (
                "menu.example/?utm_source=mail",
                "https://menu.example/?utm_source=mail",
                "menu.example/",
            ),
            (
                "menu.example/a?utm_source=mail",
                "https://www.menu.example/a?utm_source=mail",
                "menu.example/a",
            ),
            (
                "menu.example/a?id=1&fbclid=2",
                "http://menu.example/a?id=1&fbclid=2",
                "menu.example/a?id=1",
            ),
            (
                "menu.example/a",
                "https://menu.example/a/?utm_source=x",
                "menu.example/a",
            ),
            (
                "Menu ?utm_source=mail",
                "https://menu.example/?utm_source=mail",
                "Menu ?utm_source=mail",
            ),
            (
                "other.example",
                "https://menu.example/?utm_source=mail",
                "other.example",
            ),
        ] {
            assert_eq!(
                clean_link_title(title, url).as_deref(),
                Some(label),
                "{title}"
            );
        }
    }
}
