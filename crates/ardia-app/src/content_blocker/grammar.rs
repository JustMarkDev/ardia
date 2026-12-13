use ardia_ui::site::model::{HiddenList, covers_host, parse_hiding_filter};

pub const MAX_HIDING_FILTER: usize = 1024;

pub fn hidden_list(host: String, kept: &[String], session: &[String]) -> HiddenList {
    let elements = kept
        .iter()
        .filter_map(|filter| parse_hiding_filter(filter, false))
        .chain(
            session
                .iter()
                .filter_map(|filter| parse_hiding_filter(filter, true)),
        )
        .filter(|element| covers_host(&element.host, &host))
        .collect();
    HiddenList { host, elements }
}

pub fn hiding_filter(host: &str, selector: &str) -> Option<String> {
    let filter = format!("{host}##{}", selector.trim());
    (filter.len() <= MAX_HIDING_FILTER
        && parse_hiding_filter(&filter, false).is_some()
        && in_picker_grammar(selector.trim()))
    .then_some(filter)
}

fn in_picker_grammar(selector: &str) -> bool {
    let mut chars = selector.chars().peekable();
    let mut plain = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let mut hex = 0;
            while hex < 6 && chars.peek().is_some_and(char::is_ascii_hexdigit) {
                chars.next();
                hex += 1;
            }
            if hex > 0 {
                if chars.peek() == Some(&' ') {
                    chars.next();
                }
            } else if chars
                .next()
                .is_none_or(|c| matches!(c, '\n' | '\r' | '\x0c'))
            {
                return false;
            }
            plain.push('a');
        } else {
            plain.push(c);
        }
    }
    let mut rest = plain.as_str();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else {
                return false;
            };
            let inside = &after[..end];
            let Some((name, value)) = inside.split_once("=\"") else {
                return false;
            };
            let ok_name = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_');
            let ok_value = value
                .strip_suffix('"')
                .is_some_and(|value| !value.contains(['"', '\\']));
            if !ok_name || !ok_value {
                return false;
            }
            rest = &after[end + 1..];
        } else if let Some(after) = rest.strip_prefix(":nth-of-type(") {
            let Some(end) = after.find(')') else {
                return false;
            };
            if end == 0 || !after[..end].chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            rest = &after[end + 1..];
        } else {
            let Some(c) = rest.chars().next() else { break };
            if !(c.is_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '#' | '>' | ' ')
                || u32::from(c) >= 0x80)
            {
                return false;
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    true
}

pub fn savable_picked_selector(selector: &str) -> Option<String> {
    if selector.contains(['\r', '\n', '\x0c']) {
        return None;
    }
    const NAMES: [&str; 6] = [
        "data-testid",
        "data-test-id",
        "data-test",
        "data-qa",
        "data-component",
        "data-module",
    ];
    let mut out = String::with_capacity(selector.len());
    let mut rest = selector;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let matched = NAMES.iter().find_map(|name| {
            let tail = after.strip_prefix(name)?.strip_prefix("=\"")?;
            let end = tail.find(['"', '\\'])?;
            (tail.as_bytes().get(end) == Some(&b'"') && tail[end + 1..].starts_with(']'))
                .then(|| (*name, &tail[..end], &tail[end + 2..]))
        });
        match matched {
            Some((name, value, tail)) => {
                out.push('[');
                out.push_str(name);
                out.push_str("=\"");
                let mut previous = '\0';
                for c in value.chars() {
                    let escaped = matches!(
                        c,
                        '\x01'..='\x1f' | '\x7f' | '\u{85}' | '\u{2028}' | '\u{2029}' | '{' | '}'
                    ) || (c == '*' && previous == '/');
                    if escaped {
                        out.push_str(&format!("\\{:x} ", u32::from(c)));
                    } else {
                        out.push(c);
                    }
                    previous = c;
                }
                out.push_str("\"]");
                rest = tail;
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Some(out)
}
