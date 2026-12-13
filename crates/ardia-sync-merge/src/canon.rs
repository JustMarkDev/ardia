use serde_json::{Map, Value};
use std::cmp::Ordering;

pub fn utf16_order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

pub fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

pub fn js_json(value: &Value) -> String {
    let mut out = String::new();
    write_js(value, &mut out);
    out
}

const EXACT_INTEGER: u64 = 1 << 53;

fn write_number(n: &serde_json::Number, out: &mut String) {
    if let Some(i) = n.as_i64().filter(|i| i.unsigned_abs() <= EXACT_INTEGER) {
        out.push_str(&i.to_string());
        return;
    }
    match n.as_f64() {
        Some(f) if f.is_finite() => write_js_float(f, out),
        _ => out.push_str("null"),
    }
}

fn scientific(text: &str) -> (String, i32) {
    let (mantissa, exponent) = text.split_once('e').unwrap_or((text, "0"));
    (
        mantissa.chars().filter(char::is_ascii_digit).collect(),
        exponent.parse().unwrap_or(0),
    )
}

fn ecma_digits(f: f64) -> (String, i32) {
    let (digits, exponent) = scientific(&format!("{f:e}"));
    let (prefix, last) = digits.split_at(digits.len() - 1);
    let last = last.as_bytes()[0] - b'0';
    if last.is_multiple_of(2) {
        return (digits, exponent);
    }
    let (exact, exact_exponent) = scientific(&format!("{f:.800e}"));
    if exact_exponent != exponent {
        return (digits, exponent);
    }
    let exact = exact.trim_end_matches('0');
    for even in [last - 1, last + 1].into_iter().filter(|d| *d <= 9) {
        let candidate = format!("{prefix}{even}");
        let midpoint = format!("{prefix}{}5", last.min(even));
        let reads_back = format!("0.{candidate}e{}", exponent + 1).parse::<f64>() == Ok(f);
        if exact == midpoint && reads_back {
            return (candidate.trim_end_matches('0').to_owned(), exponent);
        }
    }
    (digits, exponent)
}

fn write_js_float(f: f64, out: &mut String) {
    if f == 0.0 {
        out.push('0');
        return;
    }
    if f < 0.0 {
        out.push('-');
    }
    let (digits, exponent) = ecma_digits(f.abs());
    let k = digits.len() as i32;
    let n = exponent + 1;
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        let (whole, fraction) = digits.split_at(n as usize);
        out.push_str(whole);
        out.push('.');
        out.push_str(fraction);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(&digits);
    } else {
        let (lead, rest) = digits.split_at(1);
        out.push_str(lead);
        if !rest.is_empty() {
            out.push('.');
            out.push_str(rest);
        }
        out.push('e');
        out.push(if n > 0 { '+' } else { '-' });
        out.push_str(&(n - 1).unsigned_abs().to_string());
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned()));
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| utf16_order(a, b));
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_canonical(&map[key.as_str()], out);
            }
            out.push('}');
        }
        Value::Array(list) => write_list(list, out, write_canonical),
        other => write_scalar(other, out),
    }
}

fn write_list(list: &[Value], out: &mut String, item: fn(&Value, &mut String)) {
    out.push('[');
    for (i, entry) in list.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        item(entry, out);
    }
    out.push(']');
}

fn write_scalar(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(n, out),
        Value::String(s) => write_string(s, out),
        Value::Array(list) => write_list(list, out, write_js),
        Value::Object(map) => write_object(map, out),
    }
}

fn write_object(map: &Map<String, Value>, out: &mut String) {
    out.push('{');
    for (i, (key, entry)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_string(key, out);
        out.push(':');
        write_js(entry, out);
    }
    out.push('}');
}

fn write_js(value: &Value, out: &mut String) {
    write_scalar(value, out);
}

pub fn utf16_len(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_sorts_keys_like_the_old_merge() {
        let value =
            json!({"b": 1, "a": {"z": [3, {"y": true, "x": null}], "c": "é"}, "10": 2, "2": 1.5});
        assert_eq!(
            canonical(&value),
            r#"{"10":2,"2":1.5,"a":{"c":"é","z":[3,{"x":null,"y":true}]},"b":1}"#
        );
        assert_eq!(canonical(&json!(1e21)), "1e+21");
        assert_eq!(canonical(&json!(2.0)), "2");
        assert_eq!(canonical(&json!(1.0e-7)), "1e-7");
        assert_eq!(js_json(&json!({"b": 1, "a": 2})), r#"{"b":1,"a":2}"#);
        assert_eq!(utf16_order("\u{FFFF}", "\u{10000}"), Ordering::Greater);
    }

    #[test]
    fn numbers_print_like_json_stringify() {
        for (value, js) in [
            (json!(-0.0), "0"),
            (json!(0.0), "0"),
            (json!(1e-6), "0.000001"),
            (json!(1.5e-6), "0.0000015"),
            (json!(1e-7), "1e-7"),
            (json!(-1.5e-9), "-1.5e-9"),
            (json!(0.1), "0.1"),
            (json!(123.456), "123.456"),
            (json!(1.2345678901234568e20), "123456789012345680000"),
            (json!(1e21), "1e+21"),
            (json!(2f64.powi(-25)), "2.9802322387695312e-8"),
            (json!(-(2f64.powi(-25))), "-2.9802322387695312e-8"),
            (json!(1.5e300), "1.5e+300"),
            (json!(-42), "-42"),
            (json!(9_007_199_254_740_993u64), "9007199254740992"),
            (json!(u64::MAX), "18446744073709552000"),
        ] {
            assert_eq!(canonical(&value), js, "{value:?}");
            assert_eq!(js_json(&value), js, "{value:?}");
        }
    }
}
