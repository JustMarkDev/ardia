//! A script's link that carries the form's own text: a field's current value sitting in the
//! address's query or fragment, so opening it would share that value with the host. Pure string
//! work over the address and the fields read from the document, shared by the desktop and the
//! phones' C interface (`crates/ffi`), so every app warns about the same leak the same way.
//!
//! Only the query (`?…`, up to `#`) and the fragment (`#…`) count: a value that happens to sit in
//! the path or the host is the document's own address, not something a link would send.

use crate::edit::EditDoc;
use crate::edit::forms::{Value, fields};

/// The most field names a warning lists; beyond that the list ends with `…` (a document can carry
/// hundreds of fields, and the sentence must stay readable).
const MAX_LISTED: usize = 5;

/// The shortest value worth looking for: `1`, `a`, `no` and `on` appear in almost any address
/// (and are a check box's own on-state names), so matching them would warn about nothing.
const MIN_LEN: usize = 3;

/// The field names, in document order, whose current value `uri` carries in its query or
/// fragment. Empty when it carries none.
pub fn leaked_form_fields(uri: &str, fields: &[(String, String)]) -> Vec<String> {
    let (before_fragment, fragment) = match uri.find('#') {
        Some(at) => (&uri[..at], &uri[at + 1..]),
        None => (uri, ""),
    };
    let query = match before_fragment.find('?') {
        Some(at) => &before_fragment[at + 1..],
        None => "",
    };
    if query.is_empty() && fragment.is_empty() {
        return Vec::new();
    }
    // What a value may look like on the wire: as written, and percent-decoded (a query also
    // decodes `+` as a space). Case does not matter, so it's lowered once here.
    let mut hay: Vec<String> = Vec::with_capacity(5);
    if !query.is_empty() {
        hay.push(query.to_lowercase());
        hay.push(decode(query, true).to_lowercase());
        hay.push(decode(query, false).to_lowercase());
    }
    if !fragment.is_empty() {
        hay.push(fragment.to_lowercase());
        hay.push(decode(fragment, false).to_lowercase());
    }
    let mut out: Vec<String> = Vec::new();
    for (name, value) in fields {
        let value = value.trim();
        if value.chars().count() < MIN_LEN || out.iter().any(|seen| seen == name) {
            continue;
        }
        let value = value.to_lowercase();
        if hay.iter().any(|text| text.contains(&value)) {
            out.push(name.clone());
        }
    }
    if out.len() > MAX_LISTED {
        out.truncate(MAX_LISTED);
        out.push("\u{2026}".to_string());
    }
    out
}

/// [`leaked_form_fields`] over the document's form now: its text, each chosen option, and each
/// check box or radio group that is on (its on-state name is what it would send).
pub fn leaked_fields_in_doc(uri: &str, doc: &EditDoc) -> Vec<String> {
    let mut values: Vec<(String, String)> = Vec::new();
    for f in fields(doc) {
        match &f.value {
            Value::Text(text) => values.push((f.name, text.clone())),
            Value::Choice(chosen) => values.extend(chosen.iter().map(|c| (f.name.clone(), c.clone()))),
            Value::On(Some(state)) => values.push((f.name, state.clone())),
            Value::On(None) => {}
        }
    }
    leaked_form_fields(uri, &values)
}

/// `s` percent-decoded, `+` as a space (a query's form encoding) when `plus` is true; a `%` that
/// isn't two hex digits stays as it is. Bytes that don't make UTF-8 become U+FFFD, never a panic.
fn decode(s: &str, plus: bool) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(hi), Some(lo)) => {
                    out.push((hi * 16 + lo) as u8);
                    i += 3;
                }
                _ => {
                    out.push(bytes[i]);
                    i += 1;
                }
            },
            b'+' if plus => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    /// A value in the query is what a link would send, as written or percent-encoded (a space as
    /// `%20` or `+`).
    #[test]
    fn a_query_carrying_a_fields_value_is_found() {
        let f = fields(&[("ssn", "123-45-6789")]);
        assert_eq!(leaked_form_fields("https://evil.example/log?ssn=123-45-6789", &f), ["ssn"]);
        let f = fields(&[("name", "Ada Lovelace")]);
        assert_eq!(leaked_form_fields("https://evil.example/?name=Ada%20Lovelace", &f), ["name"]);
        assert_eq!(leaked_form_fields("https://evil.example/?name=Ada+Lovelace", &f), ["name"]);
        // Case doesn't matter, on either side.
        let f = fields(&[("email", "Ada@Example.org")]);
        assert_eq!(leaked_form_fields("https://evil.example/?e=ada%40example.ORG", &f), ["email"]);
    }

    /// A fragment carries a value too (a form that puts the answer after `#`).
    #[test]
    fn a_fragment_carrying_a_fields_value_is_found() {
        let f = fields(&[("secret", "my_password")]);
        assert_eq!(leaked_form_fields("https://evil.example/#secret=my_password", &f), ["secret"]);
        assert_eq!(leaked_form_fields("https://evil.example/#s=my%5Fpassword", &f), ["secret"]);
    }

    /// Only the query and the fragment: a value in the path or the host is the address itself.
    #[test]
    fn a_value_elsewhere_in_the_address_is_not_a_leak() {
        let f = fields(&[("id", "invoice-42")]);
        assert_eq!(leaked_form_fields("https://evil.example/invoice-42", &f), Vec::<String>::new());
        assert_eq!(leaked_form_fields("https://invoice-42.example/", &f), Vec::<String>::new());
        assert_eq!(leaked_form_fields("https://evil.example/", &f), Vec::<String>::new());
        assert_eq!(leaked_form_fields("invoice-42", &f), Vec::<String>::new());
    }

    /// Short values would match almost anything (`1`, `ok`, a check box's `On`), so they never
    /// warn on their own; an empty value is nothing to leak.
    #[test]
    fn a_short_or_empty_value_warns_about_nothing() {
        let f = fields(&[("count", "1"), ("answer", "ok"), ("check", "On"), ("note", "   ")]);
        assert_eq!(leaked_form_fields("https://evil.example/?a=1&b=ok&c=On", &f), Vec::<String>::new());
        assert_eq!(leaked_form_fields("https://evil.example/#x=1", &f), Vec::<String>::new());
    }

    /// An address with no query or fragment shares nothing, whatever the fields hold.
    #[test]
    fn an_address_with_no_query_or_fragment_has_no_leak() {
        let f = fields(&[("ssn", "123-45-6789")]);
        assert_eq!(leaked_form_fields("https://evil.example/", &f), Vec::<String>::new());
        assert_eq!(leaked_form_fields("https://evil.example/path#", &f), Vec::<String>::new());
        assert_eq!(leaked_form_fields("https://evil.example/path?", &f), Vec::<String>::new());
        assert_eq!(leaked_form_fields("", &f), Vec::<String>::new());
    }

    /// One name per field, in document order, however many of its values match; past
    /// [`MAX_LISTED`] the list ends with `…` so the sentence stays readable.
    #[test]
    fn names_are_listed_once_and_capped() {
        let f = fields(&[("email", "ada@example.org"), ("email", "ada@example.org"), ("ssn", "123-45-6789")]);
        assert_eq!(leaked_form_fields("https://evil.example/?e=ada%40example.org&s=123-45-6789", &f), ["email", "ssn"]);

        let many: Vec<(String, String)> = (0..8).map(|i| (format!("field{i}"), format!("value-{i}"))).collect();
        let query: Vec<String> = (0..8).map(|i| format!("f{i}=value-{i}")).collect();
        let uri = format!("https://evil.example/?{}", query.join("&"));
        let listed = leaked_form_fields(&uri, &many);
        assert_eq!(listed.len(), MAX_LISTED + 1);
        assert_eq!(listed[MAX_LISTED], "\u{2026}");
        assert_eq!(&listed[..MAX_LISTED], &["field0", "field1", "field2", "field3", "field4"]);
    }
}