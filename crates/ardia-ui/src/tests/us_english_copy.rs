use std::path::{Path, PathBuf};

const UK_SPELLINGS: [&str; 28] = [
    "colour",
    "colours",
    "coloured",
    "colourful",
    "behaviour",
    "behaviours",
    "centre",
    "centres",
    "centred",
    "favourite",
    "favourites",
    "personalise",
    "personalised",
    "personalising",
    "personalisation",
    "organise",
    "organised",
    "organising",
    "organisation",
    "cancelled",
    "cancelling",
    "licence",
    "catalogue",
    "neighbour",
    "neighbours",
    "neighbouring",
    "analysing",
    "analysed",
];

const WIRE_VALUES: [(&str, &str); 2] = [
    ("onboarding/plugins_step.rs", "Cancelled"),
    ("settings/extras.rs", "Cancelled"),
];

const SEARCH_SYNONYMS: &str = ".keys(";

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the source folder reads") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            if !path.ends_with("tests") {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("tests.rs") {
            out.push(path);
        }
    }
}

const TEST_GATE: &str = "#[cfg(test)]";

fn block_comment_end(bytes: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i + 1 < bytes.len() {
        match (bytes[i], bytes[i + 1]) {
            (b'/', b'*') => {
                depth += 1;
                i += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    bytes.len()
}

fn test_item_depth(depth: usize, byte: u8) -> Option<usize> {
    match byte {
        b'(' | b'[' | b'{' => Some(depth + 1),
        b')' | b']' => Some(depth.saturating_sub(1)),
        b'}' if depth <= 1 => None,
        b'}' => Some(depth - 1),
        b';' if depth == 0 => None,
        _ => Some(depth),
    }
}

fn string_literals(source: &str) -> Vec<(usize, String)> {
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let mut test_item: Option<usize> = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = source[i..].find('\n').map_or(bytes.len(), |end| i + end);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = block_comment_end(bytes, i),
            b'#' if test_item.is_none() && source[i..].starts_with(TEST_GATE) => {
                test_item = Some(0);
                i += TEST_GATE.len();
            }
            b'\'' => {
                i += match (bytes.get(i + 1), bytes.get(i + 2)) {
                    (Some(b'\\'), _) => source[i + 2..].find('\'').map_or(1, |end| end + 3),
                    (Some(_), Some(b'\'')) => 3,
                    _ => 1,
                };
            }
            b'r' if (bytes.get(i + 1) == Some(&b'#') || bytes.get(i + 1) == Some(&b'"'))
                && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) =>
            {
                let hashes = bytes[i + 1..].iter().take_while(|b| **b == b'#').count();
                let open = i + 1 + hashes;
                if bytes.get(open) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                let close = format!("\"{}", "#".repeat(hashes));
                let end = source[open + 1..]
                    .find(&close)
                    .map_or(bytes.len(), |end| open + 1 + end);
                if test_item.is_none() {
                    found.push((i, source[open + 1..end].to_owned()));
                }
                i = end + close.len();
            }
            b'"' => {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] != b'"' {
                    j += if bytes[j] == b'\\' { 2 } else { 1 };
                }
                if test_item.is_none() {
                    found.push((i, source[i + 1..j.min(bytes.len())].to_owned()));
                }
                i = j + 1;
            }
            byte => {
                test_item = test_item.and_then(|depth| test_item_depth(depth, byte));
                i += 1;
            }
        }
    }
    found
}

fn is_copy(literal: &str) -> bool {
    literal.chars().any(char::is_whitespace) || literal.chars().any(char::is_uppercase)
}

fn uk_words(literal: &str) -> Vec<String> {
    literal
        .split(|c: char| !c.is_ascii_alphabetic())
        .map(str::to_ascii_lowercase)
        .filter(|word| UK_SPELLINGS.contains(&word.as_str()))
        .collect()
}

fn misspelled(relative: &str, source: &str) -> Vec<String> {
    string_literals(source)
        .into_iter()
        .filter(|(at, literal)| {
            is_copy(literal)
                && !source[..*at].trim_end().ends_with(SEARCH_SYNONYMS)
                && !WIRE_VALUES.contains(&(relative, literal.as_str()))
        })
        .flat_map(|(at, literal)| {
            let line = source[..at].matches('\n').count() + 1;
            uk_words(&literal)
                .into_iter()
                .map(move |word| format!("{relative}:{line}: {word:?}"))
        })
        .collect()
}

#[test]
fn shipped_copy_uses_us_english() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    assert!(files.len() > 100, "only {} source files", files.len());
    let found: Vec<String> = files
        .iter()
        .flat_map(|file| {
            let relative = file
                .strip_prefix(&root)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            let source = std::fs::read_to_string(file).expect("a source file reads");
            misspelled(&relative, &source)
        })
        .collect();
    assert!(
        found.is_empty(),
        "use US English in shipped copy (color, canceled, personalize, center):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_us_english_guard_reads_copy_and_skips_keys_synonyms_and_tests() {
    let source = concat!(
        "fn a() -> &'static str { \"Cancelled\" }\n",
        "fn b() { t(\"We personalise ads\"); }\n",
        "fn c() { let s = '\"'; label(\"the coloured box\"); }\n",
        "fn d() { key(\"centred\"); }\n",
        "fn e() { row().keys(\"colour color\"); }\n",
        "#[cfg(test)]\n",
        "mod tests { fn f() { assert!(true, \"the colour\"); } }\n",
    );
    assert_eq!(
        misspelled("a.rs", source),
        vec![
            "a.rs:1: \"cancelled\"",
            "a.rs:2: \"personalise\"",
            "a.rs:3: \"coloured\"",
        ]
    );
    assert!(misspelled("onboarding/plugins_step.rs", "x(\"Cancelled\")").is_empty());
}

fn json_strings(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => out.push(text.clone()),
        serde_json::Value::Array(items) => items.iter().for_each(|item| json_strings(item, out)),
        serde_json::Value::Object(fields) => fields.iter().for_each(|(key, item)| {
            out.push(key.clone());
            json_strings(item, out);
        }),
        _ => {}
    }
}

#[test]
fn shipped_json_copy_uses_us_english() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let found: Vec<String> = ["settings/whats_sent.json", "i18n/zh_hans.json"]
        .iter()
        .flat_map(|relative| {
            let text = std::fs::read_to_string(root.join(relative)).expect("a copy file reads");
            let value: serde_json::Value =
                serde_json::from_str(&text).expect("the copy file parses");
            let mut strings = Vec::new();
            json_strings(&value, &mut strings);
            strings
                .into_iter()
                .flat_map(|text| {
                    let mut words = uk_words(&text);
                    words.extend(
                        text.split(|c: char| !c.is_ascii_alphabetic())
                            .filter(|word| word.eq_ignore_ascii_case("grey"))
                            .map(str::to_owned),
                    );
                    words
                })
                .map(move |word| format!("{relative}: {word:?}"))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        found.is_empty(),
        "use US English in shipped copy files:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_gray_group_color_reads_gray() {
    assert_eq!(
        crate::popovers::menu_items::color_name(ardia_state::groups::GroupColor::Grey),
        "Gray"
    );
}

#[test]
fn the_us_english_guard_skips_test_items_and_block_comments_but_reads_what_follows() {
    let source = concat!(
        "#[cfg(test)]\n",
        "fn helper() -> [&'static str; 1] { [\"the colour\"] }\n",
        "fn a() -> &'static str { \"Favourite\" }\n",
        "#[cfg(test)]\n",
        "const FIXTURE: [&str; 1] = [\"the centre\"];\n",
        "/* \"the colour\" /* \"the centre\" */ \"the behaviour\" */ fn b() {}\n",
        "fn c() { label(\"the colour\"); }\n",
        "#[cfg(test)]\n",
        "mod tests { fn f() { assert!(true, \"{ the colour\"); } }\n",
        "fn d() { label(\"Organise\"); }\n",
    );
    assert_eq!(
        misspelled("a.rs", source),
        vec![
            "a.rs:3: \"favourite\"",
            "a.rs:7: \"colour\"",
            "a.rs:10: \"organise\"",
        ]
    );
}
