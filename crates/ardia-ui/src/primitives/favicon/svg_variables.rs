use std::collections::HashSet;
use std::ops::Range;

use usvg::roxmltree::{Document, Node, ParsingOptions};

const STYLE_ATTRIBUTES: [&str; 18] = [
    "color",
    "display",
    "fill",
    "fill-opacity",
    "fill-rule",
    "opacity",
    "stop-color",
    "stop-opacity",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "style",
    "visibility",
];

pub(super) fn parse(text: &str) -> Option<Document<'_>> {
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: super::MAX_SVG_NODES,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(text, options).ok()
}

pub(super) fn resolve_fallbacks(document: &Document) -> Option<String> {
    let text = document.input_text();
    if !text
        .as_bytes()
        .windows(4)
        .any(|word| word.eq_ignore_ascii_case(b"var("))
    {
        return None;
    }
    let declared = declared_variables(document);
    let mut replaced = String::with_capacity(text.len());
    let mut copied = 0;
    for range in document.descendants().flat_map(styled_ranges) {
        let value = &text[range.clone()];
        if !value.contains('(') {
            continue;
        }
        if let Some(resolved) = replace_variables(value, &declared) {
            replaced.push_str(&text[copied..range.start]);
            replaced.push_str(&resolved);
            copied = range.end;
        }
    }
    if copied == 0 {
        return None;
    }
    replaced.push_str(&text[copied..]);
    Some(replaced)
}

fn styled_ranges(node: Node) -> impl Iterator<Item = Range<usize>> {
    node.attributes()
        .filter(|attribute| STYLE_ATTRIBUTES.contains(&attribute.name()))
        .map(|attribute| attribute.range_value())
        .chain(stylesheet_range(node))
}

fn stylesheet_range(node: Node) -> Option<Range<usize>> {
    let style = node.parent_element()?;
    if !node.is_text() || !style.has_tag_name("style") {
        return None;
    }
    let start = node.range().start;
    let end = match node.next_sibling() {
        Some(next) => next.range().start,
        None => start + node.document().input_text()[start..style.range().end].rfind("</")?,
    };
    Some(start..end)
}

fn is_css_name_char(c: char) -> bool {
    !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
}

const CSS_WHITESPACE: [char; 5] = [' ', '\t', '\n', '\r', '\x0c'];

fn split_css_name(text: &str) -> (&str, &str) {
    text.split_at(
        text.find(|c: char| !is_css_name_char(c))
            .unwrap_or(text.len()),
    )
}

fn declared_variables(document: &Document) -> HashSet<String> {
    let mut declared = HashSet::new();
    for node in document.descendants() {
        if let Some(css) = node.attribute("style") {
            note_declarations(css, &mut declared);
        }
        if node.has_tag_name("style") {
            for child in node.children().filter(Node::is_text) {
                note_declarations(child.text().unwrap_or_default(), &mut declared);
            }
        }
    }
    declared
}

fn note_declarations(css: &str, declared: &mut HashSet<String>) {
    let css = without_comments(css);
    for declaration in css.split([';', '{', '}']) {
        if let Some((name, _)) = declaration.split_once(':') {
            let name = name.trim_matches(CSS_WHITESPACE);
            if name.starts_with("--") {
                declared.insert(name.to_owned());
            }
        }
    }
}

fn without_comments(css: &str) -> String {
    let mut kept = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, comment)) = rest.split_once("/*") {
        kept.push_str(before);
        rest = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    kept.push_str(rest);
    kept
}

fn variable_fallback<'a>(arguments: &'a str, declared: &HashSet<String>) -> Option<&'a str> {
    let (name, after) = split_css_name(arguments.trim_start_matches(CSS_WHITESPACE));
    if !name.starts_with("--") || declared.contains(name) {
        return None;
    }
    let fallback = after.trim_start_matches(CSS_WHITESPACE).strip_prefix(',')?;
    Some(fallback.trim_start_matches(CSS_WHITESPACE))
}

fn next_parenthesis(value: &str) -> Option<usize> {
    let mut chars = value.char_indices();
    let mut quote = None;
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            _ if quote == Some(c) => quote = None,
            _ if quote.is_some() => {}
            '"' | '\'' => quote = Some(c),
            '/' if chars.as_str().starts_with('*') => {
                chars.next();
                while let Some((_, c)) = chars.next() {
                    if c == '*' && chars.as_str().starts_with('/') {
                        chars.next();
                        break;
                    }
                }
            }
            '(' | ')' => return Some(at),
            _ => {}
        }
    }
    None
}

fn replace_variables(value: &str, declared: &HashSet<String>) -> Option<String> {
    let mut replaced = String::with_capacity(value.len());
    let mut opened_by_variable = Vec::new();
    let mut changed = false;
    let mut rest = value;
    while let Some(at) = next_parenthesis(rest) {
        let (before, bracket) = rest.split_at(at);
        if let Some(after) = bracket.strip_prefix(')') {
            rest = after;
            replaced.push_str(before);
            if opened_by_variable.pop() != Some(true) {
                replaced.push(')');
            }
            continue;
        }
        rest = &bracket[1..];
        let fallback = before
            .len()
            .checked_sub(3)
            .and_then(|at| before.split_at_checked(at))
            .filter(|(_, function)| function.eq_ignore_ascii_case("var"))
            .map(|(head, _)| head)
            .filter(|head| !head.ends_with(is_css_name_char))
            .and_then(|head| variable_fallback(rest, declared).map(|value| (head, value)));
        opened_by_variable.push(fallback.is_some());
        if let Some((head, fallback)) = fallback {
            changed = true;
            replaced.push_str(head);
            rest = fallback;
        } else {
            replaced.push_str(before);
            replaced.push('(');
        }
    }
    replaced.push_str(rest);
    (changed && !opened_by_variable.contains(&true)).then_some(replaced)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(text: &str) -> String {
        resolve_fallbacks(&parse(text).unwrap()).unwrap_or_else(|| text.to_owned())
    }

    #[test]
    fn css_variables_without_a_usable_fallback_leave_the_svg_as_written() {
        for body in [
            "<path fill='#f00'/>",
            "<path fill='var(--a)'/>",
            "<path fill='var(--a, #f00'/><path fill='#00f)'/>",
            "<path fill='myvar(--a, #f00)'/>",
            "<path fill='var(a, #f00)'/>",
        ] {
            let svg = format!("<svg>{body}</svg>");
            assert_eq!(resolved(&svg), svg);
        }
        assert_eq!(
            resolved("<svg><path fill='var(--a, #f00)' stroke='var(--b, #0f0'/></svg>"),
            "<svg><path fill='#f00' stroke='var(--b, #0f0'/></svg>"
        );
        let broken = "<svg><path fill='var(--a, #f00)'>";
        assert!(parse(broken).is_none());
    }

    #[test]
    fn only_styles_are_rewritten() {
        for body in [
            "<path class='var(--a,red)' id='var(--a,red)'/>",
            "<title>]var(--a,])></title>",
            "<style>.a{fill:var(--a,red<!-- ) -->}</style>",
            "<style>/* var(--a,red) */ [id='var(--a,red)'] {fill:blue}</style>",
            "<style><g id='var(--a,red)'/></style>",
        ] {
            let svg = format!("<svg>{body}</svg>");
            assert_eq!(resolved(&svg), svg);
        }
        assert_eq!(
            resolved("<svg><style id='>'> <![CDATA[.a>b{fill:var(--a,red)}]]></style></svg>"),
            "<svg><style id='>'> <![CDATA[.a>b{fill:red}]]></style></svg>"
        );
        let nested = "<svg><style>a{}<g fill='var(--a,red)'/></style><style/></svg>";
        assert_eq!(
            resolved(nested),
            "<svg><style>a{}<g fill='red'/></style><style/></svg>"
        );
    }

    #[test]
    fn nonbreaking_spaces_are_part_of_css_variable_names() {
        let svg = "<svg style='--a\u{a0}:blue' fill='var(--a,red)' stroke='var(--a\u{a0},green)'/>";
        assert_eq!(resolved(svg), svg.replace("var(--a,red)", "red"));
    }

    #[test]
    fn a_variable_the_svg_sets_itself_keeps_its_var() {
        let filled = "<path fill='var(--a, red)'/>";
        for style in [
            "<style>:root{--a : blue}</style>",
            "<style>:root{--a/**/:blue}</style>",
            "<style>:root{--a&#58;blue}</style>",
            "<style>:root{color:red;--a:blue}</style>",
            "<g style='--a:blue'/>",
        ] {
            let svg = format!("<svg>{style}{filled}</svg>");
            assert_eq!(resolved(&svg), svg);
        }
        for unset in [
            "<style>/* --a: blue */</style>",
            "<!--a: demo-->",
            "<style>.b--a:hover{color:red}</style>",
        ] {
            assert_eq!(
                resolved(&format!("<svg>{unset}{filled}</svg>")),
                format!("<svg>{unset}<path fill='red'/></svg>")
            );
        }
    }

    #[test]
    fn deeply_nested_css_variables_resolve_without_recursing() {
        let depth = super::super::MAX_DATA_URI / 10;
        let filled = |value: &str| format!("<svg><path fill='{value}'/></svg>");
        let nested = format!("{}#f00{}", "var(--a,".repeat(depth), ")".repeat(depth));
        assert!(resolved(&filled(&nested)) == filled("#f00"));
        let unclosed = filled(&"var(--a,".repeat(depth));
        assert!(resolved(&unclosed) == unclosed);
    }
}
