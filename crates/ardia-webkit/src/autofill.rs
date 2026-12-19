use super::dropdown::Row;
use crate::platform::locale;
use serde_json::{Map, Value, json};
pub const MAX_STRIKES: u32 = 3;
pub const MANAGE_ROW: &str = "manage";
pub const INSECURE_NOTICE: &str = "Automatic payment methods filling is disabled because this form does not use a secure connection.";
pub const MENU_DOTS: &str = "\u{202A}•\u{2060}\u{2006}\u{2060}•\u{2060}\u{2006}\u{2060}";
pub const ADDRESS_KEYS: [&str; 9] = [
    "name",
    "organization",
    "street",
    "city",
    "state",
    "postalCode",
    "country",
    "phone",
    "email",
];
pub const FIRST_PROMPT_ID: i64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Address,
    Card,
}

impl Kind {
    pub fn parse(text: &str) -> Option<Kind> {
        match text {
            "address" => Some(Kind::Address),
            "card" => Some(Kind::Card),
            _ => None,
        }
    }
}

pub fn text(entry: &Value, key: &str) -> String {
    entry
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub fn street_lines(entry: &Value) -> Vec<String> {
    text(entry, "street")
        .split('\n')
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

pub fn address_value(entry: &Value, kind_type: &str, country: &dyn Fn(&str) -> String) -> String {
    let full = text(entry, "name");
    let names: Vec<&str> = full.split(' ').filter(|n| !n.is_empty()).collect();
    let lines = street_lines(entry);
    match kind_type {
        "name" => full,
        "given-name" => names.first().map(|n| (*n).to_owned()).unwrap_or_default(),
        "family-name" => {
            if names.len() > 1 {
                names.last().map(|n| (*n).to_owned()).unwrap_or_default()
            } else {
                String::new()
            }
        }
        "additional-name" => {
            if names.len() > 2 {
                names[1..names.len() - 1].join(" ")
            } else {
                String::new()
            }
        }
        "organization" => text(entry, "organization"),
        "street-address" | "address-line1" => lines.first().cloned().unwrap_or_default(),
        "address-line2" => lines.get(1).cloned().unwrap_or_default(),
        "address-line3" => {
            if lines.len() > 2 {
                lines[2..].join(", ")
            } else {
                String::new()
            }
        }
        "address-level2" => text(entry, "city"),
        "address-level1" => text(entry, "state"),
        "postal-code" => text(entry, "postalCode"),
        "country" => country(&text(entry, "country")),
        "email" => text(entry, "email"),
        other if other.starts_with("tel") => text(entry, "phone"),
        _ => String::new(),
    }
}

pub fn compact_phone(phone: &str) -> String {
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    if phone.trim().starts_with('+') {
        format!("+{digits}")
    } else {
        digits
    }
}

pub fn display_phone(phone: &str) -> String {
    let mut digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 11 && digits.starts_with('1') {
        digits.remove(0);
    }
    if digits.len() != 10 {
        return phone.to_owned();
    }
    format!("+1 {}-{}-{}", &digits[..3], &digits[3..6], &digits[6..])
}

pub fn address_row(
    id: &str,
    entry: &Value,
    kind_type: &str,
    country: &dyn Fn(&str) -> String,
) -> Option<Row> {
    let raw = address_value(entry, kind_type, country);
    if raw.is_empty() {
        return None;
    }
    let tel = kind_type.starts_with("tel");
    let title = if tel {
        compact_phone(&raw)
    } else {
        raw.clone()
    };
    let lines = street_lines(entry);
    let first = lines.first().cloned().unwrap_or_default();
    let candidates = match kind_type {
        "email" => vec![text(entry, "phone"), text(entry, "name"), first],
        _ if tel => vec![text(entry, "email"), text(entry, "name"), first],
        "street-address" | "address-line1" => vec![
            lines.get(1).cloned().unwrap_or_default(),
            text(entry, "name"),
            text(entry, "city"),
        ],
        _ => vec![first, text(entry, "city"), text(entry, "name")],
    };
    let detail = candidates
        .into_iter()
        .find(|c| !c.is_empty() && *c != raw)
        .unwrap_or_default();
    Some(Row::new(id, &title, &detail, "mappin.and.ellipse"))
}

pub fn network_name(network: &str) -> &'static str {
    match network {
        "visa" => "Visa",
        "mastercard" => "Mastercard",
        "amex" => "American Express",
        "discover" => "Discover",
        "diners" => "Diners Club",
        "jcb" => "JCB",
        "unionpay" => "UnionPay",
        _ => "Card",
    }
}

pub fn card_label(network: &str, last4: &str) -> String {
    format!("{}  {MENU_DOTS}{last4}\u{202C}", network_name(network))
}

pub fn expiry_label(month: i64, year: i64) -> String {
    if month > 0 && year > 0 {
        format!("{:02}/{:02}", month, year % 100)
    } else {
        String::new()
    }
}

pub fn card_row(id: &str, entry: &Value, kind_type: &str) -> Option<Row> {
    let label = card_label(&text(entry, "network"), &text(entry, "last4"));
    let expiry = expiry_label(
        entry.get("expMonth").and_then(Value::as_i64).unwrap_or(0),
        entry.get("expYear").and_then(Value::as_i64).unwrap_or(0),
    );
    let card = if expiry.is_empty() {
        label
    } else {
        format!("{label} • {expiry}")
    };
    if matches!(kind_type, "cc-name" | "cc-given-name" | "cc-family-name") {
        let name = text(entry, "name");
        if name.is_empty() {
            return None;
        }
        let parts: Vec<&str> = name.split(' ').filter(|p| !p.is_empty()).collect();
        let title = match kind_type {
            "cc-given-name" => parts.first().copied().unwrap_or(&name).to_owned(),
            "cc-family-name" => parts.last().copied().unwrap_or(&name).to_owned(),
            _ => name.clone(),
        };
        return Some(Row::new(id, &title, &card, "creditcard"));
    }
    if kind_type == "cc-csc" {
        return None;
    }
    if kind_type.starts_with("cc-exp") && !expiry.is_empty() {
        return Some(Row::new(id, &expiry, &card, "creditcard"));
    }
    Some(Row::new(id, &card, "", "creditcard"))
}

pub fn matches_typed(title: &str, typed: &str) -> bool {
    if typed.is_empty() {
        return true;
    }
    let title = title.to_lowercase();
    title.starts_with(typed) || title.split([' ', ',']).any(|part| part.starts_with(typed))
}

pub fn rows_for(
    entries: &[Value],
    kind: Kind,
    kind_type: &str,
    typed: &str,
    country: &dyn Fn(&str) -> String,
) -> Vec<Row> {
    let typed = typed.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let rows: Vec<Row> = entries
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id")?.as_str()?;
            if id == MANAGE_ROW {
                return None;
            }
            let row = match kind {
                Kind::Address => address_row(id, entry, kind_type, country),
                Kind::Card => card_row(id, entry, kind_type),
            }?;
            (matches_typed(&row.title, &typed)
                && seen.insert(format!("{}\n{}", row.title, row.detail)))
            .then_some(row)
        })
        .collect();
    if rows.is_empty() {
        return rows;
    }
    let manage = match kind {
        Kind::Address => "Manage Addresses…",
        Kind::Card => "Manage Payment Methods…",
    };
    let mut rows = rows;
    rows.push(Row::new(MANAGE_ROW, manage, "", "gearshape"));
    rows
}

pub fn network_of(number: &str) -> &'static str {
    let prefix = |n: usize| -> u32 { number.get(..n).and_then(|p| p.parse().ok()).unwrap_or(0) };
    if number.starts_with('4') {
        "visa"
    } else if (51..=55).contains(&prefix(2)) || (2221..=2720).contains(&prefix(4)) {
        "mastercard"
    } else if [34, 37].contains(&prefix(2)) {
        "amex"
    } else if prefix(4) == 6011 || prefix(2) == 65 || (644..=649).contains(&prefix(3)) {
        "discover"
    } else if (300..=305).contains(&prefix(3)) || [36, 38, 39].contains(&prefix(2)) {
        "diners"
    } else if (3528..=3589).contains(&prefix(4)) {
        "jcb"
    } else if prefix(2) == 62 {
        "unionpay"
    } else {
        "card"
    }
}

pub fn luhn(number: &str) -> bool {
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    if digits.len() != number.chars().count() || !(12..=19).contains(&digits.len()) {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| {
            let doubled = if i % 2 == 1 { d * 2 } else { *d };
            if doubled > 9 { doubled - 9 } else { doubled }
        })
        .sum();
    sum.is_multiple_of(10)
}

pub fn importable_card(
    card: &Value,
    this_year: i64,
    this_month: i64,
) -> Option<(String, String, i64, i64)> {
    if card.get("filled").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let number = card.get("number")?.as_str()?;
    if !luhn(number) {
        return None;
    }
    let month = card.get("expMonth").and_then(Value::as_i64).unwrap_or(0);
    let year = card.get("expYear").and_then(Value::as_i64).unwrap_or(0);
    let future = year > this_year || (year == this_year && month >= this_month);
    if !(1..=12).contains(&month) || !future || year >= this_year + 25 {
        return None;
    }
    let name: String = card
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    Some((number.to_owned(), name, month, year))
}

pub fn importable_address(
    raw: &Value,
    region: &dyn Fn(&str, &str) -> Option<String>,
) -> Option<Map<String, Value>> {
    let mut address = Map::new();
    for key in ADDRESS_KEYS {
        let value = text(raw, key);
        if !value.is_empty() {
            address.insert(key.into(), Value::String(value.chars().take(300).collect()));
        }
    }
    let shown = raw
        .get("countryText")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let given = address
        .get("country")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let code = region(&given, shown).unwrap_or_else(|| "US".into());
    address.insert("country".into(), Value::String(code.clone()));
    if !address.contains_key("street") || !address.contains_key("city") {
        return None;
    }
    if code == "US" {
        let zip = address.get("postalCode").and_then(Value::as_str)?;
        let digits: Vec<char> = zip.chars().collect();
        let five = digits.len() == 5 && digits.iter().all(char::is_ascii_digit);
        let nine = (digits.len() == 9 || (digits.len() == 10 && digits[5] == '-'))
            && digits
                .iter()
                .enumerate()
                .all(|(i, c)| c.is_ascii_digit() || (i == 5 && *c == '-'));
        if !address.contains_key("state") || !(five || nine) {
            return None;
        }
    }
    if let Some(email) = address.get("email").and_then(Value::as_str) {
        let parts: Vec<&str> = email.split('@').collect();
        let ok = parts.len() == 2
            && !parts[0].is_empty()
            && !email.contains(char::is_whitespace)
            && parts[1].split('.').filter(|p| !p.is_empty()).count() >= 2
            && !parts[1].starts_with('.')
            && !parts[1].ends_with('.');
        if !ok {
            return None;
        }
    }
    if let Some(phone) = address.get("phone").and_then(Value::as_str)
        && phone.chars().filter(char::is_ascii_digit).count() < 7
    {
        return None;
    }
    Some(address)
}

pub fn folded(value: &str) -> String {
    value
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn same_value(key: &str, a: &str, b: &str) -> bool {
    let digits = |s: &str| -> String { s.chars().filter(char::is_ascii_digit).collect() };
    match key {
        "phone" => {
            let (a, b) = (digits(a), digits(b));
            let tail = |s: &str| {
                s.chars()
                    .skip(s.chars().count().saturating_sub(10))
                    .collect::<String>()
            };
            a.ends_with(&tail(&b)) || b.ends_with(&tail(&a))
        }
        "postalCode" => {
            let clean = |s: &str| -> String {
                s.chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect::<String>()
                    .to_lowercase()
                    .chars()
                    .take(5)
                    .collect()
            };
            clean(a) == clean(b)
        }
        _ => folded(a) == folded(b),
    }
}

pub fn same_street(a: &str, b: &str) -> bool {
    let left: Vec<String> = a.split('\n').map(folded).collect();
    let right: Vec<String> = b.split('\n').map(folded).collect();
    let shorter = left.len().min(right.len());
    shorter > 0 && left[..shorter] == right[..shorter]
}

pub fn same_state(a: &str, b: &str) -> bool {
    let short = [a, b].into_iter().find(|s| s.chars().count() == 2);
    let long = [a, b].into_iter().find(|s| s.chars().count() > 2);
    let (Some(short), Some(long)) = (short, long) else {
        return false;
    };
    let initials: String = long
        .to_lowercase()
        .split(' ')
        .filter_map(|w| w.chars().next())
        .collect();
    initials == short.to_lowercase() || long.to_lowercase().starts_with(&short.to_lowercase())
}

fn place_line(address: &Map<String, Value>) -> String {
    let get = |k: &str| address.get(k).and_then(Value::as_str).map(str::to_owned);
    let region = [get("state"), get("postalCode")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    [get("city"), (!region.is_empty()).then_some(region)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn summary(address: &Map<String, Value>, country: &dyn Fn(&str) -> String) -> Vec<String> {
    let get = |k: &str| address.get(k).and_then(Value::as_str).map(str::to_owned);
    let mut lines = Vec::new();
    lines.extend(get("name"));
    lines.extend(get("organization"));
    lines.extend(
        get("street")
            .unwrap_or_default()
            .split('\n')
            .filter(|l| !l.is_empty())
            .map(str::to_owned),
    );
    let place = place_line(address);
    if !place.is_empty() {
        lines.push(place);
    }
    if let Some(code) = get("country") {
        lines.push(country(&code));
    }
    lines.extend(get("email"));
    if let Some(phone) = get("phone") {
        lines.push(display_phone(&phone));
    }
    lines
}

pub fn address_block(address: &Map<String, Value>, country: &dyn Fn(&str) -> String) -> String {
    let get = |k: &str| address.get(k).and_then(Value::as_str).map(str::to_owned);
    let mut lines = Vec::new();
    lines.extend(get("organization"));
    lines.extend(
        get("street")
            .unwrap_or_default()
            .split('\n')
            .filter(|l| !l.is_empty())
            .map(str::to_owned),
    );
    let place = place_line(address);
    if !place.is_empty() {
        lines.push(place);
    }
    if let Some(code) = get("country") {
        lines.push(country(&code));
    }
    lines.join("\n")
}

pub fn country(code: &str) -> String {
    locale::country_name(code)
}

pub fn region(value: &str, shown: &str) -> Option<String> {
    locale::region_code(value, shown).or_else(locale::current_region)
}

pub fn now_year_month() -> (i64, i64) {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64 / 86_400)
        .unwrap_or(0);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month)
}

pub fn address_offer(
    saved: &[Value],
    address: &Map<String, Value>,
) -> Option<(&'static str, Value, Value)> {
    let get = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned);
    let existing: Vec<(String, Map<String, Value>)> = saved
        .iter()
        .map(|entry| {
            let mut fields = Map::new();
            for key in ADDRESS_KEYS {
                let value = text(entry, key);
                if !value.is_empty() {
                    fields.insert(key.into(), Value::String(value));
                }
            }
            (text(entry, "id"), fields)
        })
        .collect();
    let mergeable = existing.iter().find(|(_, old)| {
        ["street", "city", "postalCode"].iter().all(|key| {
            match (get(old, key), get(address, key)) {
                (Some(a), Some(b)) => {
                    if *key == "street" {
                        same_street(&a, &b)
                    } else {
                        same_value(key, &a, &b)
                    }
                }
                (None, None) => true,
                _ => *key == "postalCode",
            }
        }) && ["name", "organization", "email", "phone", "state", "country"]
            .iter()
            .all(|key| match (get(old, key), get(address, key)) {
                (Some(a), Some(b)) => {
                    same_value(key, &a, &b) || (*key == "state" && same_state(&a, &b))
                }
                _ => true,
            })
    });
    let Some((id, old)) = mergeable else {
        let payload = json!({
            "kind": "saveAddress",
            "title": "Save address?",
            "message": "",
            "accept": "Save",
            "decline": "No thanks",
            "footer": "",
            "lines": summary(address, &country),
        });
        return Some(("address", payload, Value::Object(address.clone())));
    };
    let mut merged = old.clone();
    for key in ADDRESS_KEYS {
        let longer_street = key == "street"
            && get(address, key).map_or(0, |s| s.chars().count())
                > get(&merged, key).map_or(0, |s| s.chars().count());
        if (merged.get(key).is_none() || longer_street)
            && let Some(value) = address.get(key)
        {
            merged.insert(key.into(), value.clone());
        }
    }
    let groups: [(&str, &[&str]); 4] = [
        ("name", &["name"]),
        (
            "address",
            &[
                "organization",
                "street",
                "city",
                "state",
                "postalCode",
                "country",
            ],
        ),
        ("email", &["email"]),
        ("phone", &["phone"]),
    ];
    let changed: Vec<(&str, &[&str])> = groups
        .iter()
        .filter(|(_, keys)| keys.iter().any(|k| merged.get(*k) != old.get(*k)))
        .copied()
        .collect();
    if changed.is_empty() {
        return None;
    }
    let show = |fields: &Map<String, Value>, field: &str, keys: &[&str]| -> String {
        match field {
            "address" => address_block(fields, &country),
            "phone" => get(fields, "phone")
                .map(|p| display_phone(&p))
                .unwrap_or_default(),
            _ => get(fields, keys[0]).unwrap_or_default(),
        }
    };
    let changes: Vec<Value> = changed
        .iter()
        .map(|(field, keys)| json!({ "field": field, "to": show(&merged, field, keys), "from": show(old, field, keys) }))
        .collect();
    let adds_only = changes
        .iter()
        .all(|c| c["from"].as_str().unwrap_or_default().is_empty());
    let has_address = changed.iter().any(|(field, _)| *field == "address");
    let mut parts = Vec::new();
    parts.extend(get(old, "name"));
    if !has_address {
        parts.extend(get(old, "street").and_then(|s| s.split('\n').next().map(str::to_owned)));
    }
    let payload = json!({
        "kind": "updateAddress",
        "title": "Update address?",
        "message": parts.join(", "),
        "accept": "Update",
        "decline": "No thanks",
        "footer": "",
        "lines": [],
        "changes": changes,
        "newLabel": if adds_only { "" } else { "New" },
        "oldLabel": if adds_only { "" } else { "Old" },
    });
    let mut fields = merged;
    fields.insert("id".into(), Value::String(id.clone()));
    Some(("addressUpdate", payload, Value::Object(fields)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(code: &str) -> String {
        code.to_owned()
    }

    #[test]
    fn address_rows_pick_the_old_details() {
        let entry = json!({ "id": "a1", "name": "Ann Lee Smith", "street": "1 Main St\nApt 2", "city": "Oslo", "phone": "+1 (555) 123-4567", "email": "a@b.co" });
        assert_eq!(address_value(&entry, "given-name", &plain), "Ann");
        assert_eq!(address_value(&entry, "family-name", &plain), "Smith");
        assert_eq!(address_value(&entry, "additional-name", &plain), "Lee");
        assert_eq!(address_value(&entry, "address-line2", &plain), "Apt 2");
        let row = address_row("a1", &entry, "tel", &plain).unwrap();
        assert_eq!(row.title, "+15551234567");
        assert_eq!(row.detail, "a@b.co");
        let rows = rows_for(&[entry], Kind::Address, "street-address", "", &plain);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].detail, "Apt 2");
        assert_eq!(rows[1].title, "Manage Addresses…");
    }

    #[test]
    fn cards_follow_the_old_labels_and_checks() {
        let entry = json!({ "id": "c", "network": "visa", "last4": "4242", "expMonth": 3, "expYear": 2031, "name": "Ann Smith" });
        let row = card_row("c", &entry, "cc-number").unwrap();
        assert!(row.title.starts_with("Visa  "));
        assert!(row.title.contains("4242"));
        assert!(row.title.ends_with("03/31"));
        assert_eq!(card_row("c", &entry, "cc-exp").unwrap().title, "03/31");
        assert_eq!(
            card_row("c", &entry, "cc-family-name").unwrap().title,
            "Smith"
        );
        assert!(card_row("c", &entry, "cc-csc").is_none());
        assert!(luhn("4242424242424242"));
        assert!(!luhn("4242424242424241"));
        assert_eq!(network_of("5555555555554444"), "mastercard");
        assert_eq!(network_of("378282246310005"), "amex");
        let card = json!({ "number": "4242424242424242", "expMonth": 12, "expYear": 2030 });
        assert!(importable_card(&card, 2026, 11).is_some());
        assert!(
            importable_card(
                &json!({ "number": "4242424242424242", "expMonth": 1, "expYear": 2026 }),
                2026,
                11
            )
            .is_none()
        );
    }

    #[test]
    fn addresses_validate_and_merge_like_the_old_app() {
        let region =
            |v: &str, _: &str| -> Option<String> { (v.len() == 2).then(|| v.to_uppercase()) };
        let raw = json!({ "street": "1 Main St", "city": "Austin", "state": "TX", "postalCode": "78701", "country": "us", "email": "a@b.co" });
        let address = importable_address(&raw, &region).unwrap();
        assert_eq!(address["country"], "US");
        assert!(importable_address(&json!({ "street": "1", "city": "x", "country": "US", "state": "TX", "postalCode": "1" }), &region).is_none());
        let (kind, payload, _) = address_offer(&[], &address).unwrap();
        assert_eq!(kind, "address");
        assert_eq!(payload["title"], "Save address?");
        let saved = vec![
            json!({ "id": "s1", "street": "1 Main St", "city": "Austin", "state": "TX", "postalCode": "78701", "country": "US" }),
        ];
        let (kind, payload, fields) = address_offer(&saved, &address).unwrap();
        assert_eq!(kind, "addressUpdate");
        assert_eq!(payload["changes"][0]["field"], "email");
        assert_eq!(payload["newLabel"], "");
        assert_eq!(fields["id"], "s1");
        assert!(same_state("NY", "New York"));
        assert!(same_value("phone", "+1 555 123 4567", "5551234567"));
        assert_eq!(display_phone("5551234567"), "+1 555-123-4567");
    }

    #[test]
    fn dates_are_civil() {
        let (year, month) = now_year_month();
        assert!(year >= 2024);
        assert!((1..=12).contains(&month));
    }
}
