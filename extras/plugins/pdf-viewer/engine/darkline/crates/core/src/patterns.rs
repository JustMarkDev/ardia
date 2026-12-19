//! Kinds of text found by what they are rather than what they say: email addresses, phone
//! numbers, IBANs, card numbers, dates and web addresses. Each is a regular expression over a
//! page's search text (lower-cased, whitespace runs as one space, dashes folded: `search.rs`) for
//! candidates, then a check of each (a checksum where the kind has one), so a match can be acted on
//! without being looked at. A candidate may run on past what it is (a phone number followed by a
//! year), so a check gives the longest valid part from its start, ending where a group does.

/// A kind of text [`crate::Query::pattern`] finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pattern {
    Email,
    Phone,
    /// An international bank account number, its check digits right (ISO 13616's mod 97).
    Iban,
    /// A payment card number, its check digit right (Luhn).
    Card,
    /// A day: numeric (2024-01-15, 15.01.2024, 1/15/24) or written (15 January 2024, Jan 15, 2024).
    Date,
    /// A web address starting http://, https://, ftp:// or www.
    Url,
}

const MONTHS: &str = r"(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)";

impl Pattern {
    pub const ALL: [Pattern; 6] = [Pattern::Email, Pattern::Phone, Pattern::Iban, Pattern::Card, Pattern::Date, Pattern::Url];

    pub fn name(self) -> &'static str {
        match self {
            Pattern::Email => "email",
            Pattern::Phone => "phone",
            Pattern::Iban => "iban",
            Pattern::Card => "card",
            Pattern::Date => "date",
            Pattern::Url => "url",
        }
    }

    pub fn parse(s: &str) -> Option<Pattern> {
        Pattern::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(s.trim()))
    }

    /// The candidates' regular expression (over lower-cased text).
    pub(crate) fn regex(self) -> String {
        match self {
            Pattern::Email => r"[a-z0-9][a-z0-9._%+\-]*@[a-z0-9](?:[a-z0-9\-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9\-]*[a-z0-9])?)+".into(),
            // At most 24 characters: a phone number written out, not a table's row of numbers.
            Pattern::Phone => r"\+?\(?\d[\d().\- ]{4,22}\d".into(),
            Pattern::Iban => r"[a-z]{2}\d{2}(?: ?[a-z0-9]){11,40}".into(),
            Pattern::Card => r"\d(?:[ \-]?\d){12,18}".into(),
            Pattern::Date => format!(r"\d{{1,4}}[./\-]\d{{1,2}}[./\-]\d{{1,4}}|\d{{1,2}}(?:st|nd|rd|th)?\.?[ \-](?:of )?{MONTHS}\.?,?[ \-]\d{{4}}|{MONTHS}\.?[ \-]\d{{1,2}}(?:st|nd|rd|th)?,?[ \-]\d{{4}}"),
            Pattern::Url => r#"(?:https?://|ftp://|www\.)[^\s<>"'\x60]+"#.into(),
        }
    }

    /// Whether a match may start right after `before` and end right before `after` (the
    /// characters around it): not inside a word, an email address's name, or a longer number (a
    /// phone number's digits inside an IBAN, a date inside a phone number), whose last character
    /// and the separator after it are `before`, whose separator and next character `after`.
    pub(crate) fn bounded(self, before: [Option<char>; 2], after: [Option<char>; 2]) -> bool {
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let seps = match self {
            Pattern::Phone | Pattern::Card => " -.",
            Pattern::Date => "-./",
            _ => "",
        };
        let number = |sep: Option<char>, digit: Option<char>| sep.is_some_and(|s| seps.contains(s)) && digit.is_some_and(|d| d.is_ascii_digit());
        let name = self == Pattern::Email && before[1].is_some_and(|c| "._%+-".contains(c));
        !word(before[1]) && !word(after[0]) && !name && !number(before[1], before[0]) && !number(after[0], after[1])
    }

    /// How much of candidate `s` (from its start) is one, in bytes.
    pub(crate) fn check(self, s: &str) -> Option<usize> {
        match self {
            Pattern::Email => email(s).then_some(s.len()),
            Pattern::Phone => longest(s, phone),
            Pattern::Iban => longest(s, iban),
            Pattern::Card => longest(s, card),
            Pattern::Date => date(s).then_some(s.len()),
            Pattern::Url => url(s),
        }
    }
}

/// The longest part of `s` from its start, ending before a separator (or at its end), that `ok`.
fn longest(s: &str, ok: fn(&str) -> bool) -> Option<usize> {
    let b = s.as_bytes();
    (1..=b.len()).rev().filter(|&e| b[e - 1].is_ascii_alphanumeric() && (e == b.len() || !b[e].is_ascii_alphanumeric())).find(|&e| ok(&s[..e]))
}

fn digits(s: &str) -> Vec<u32> {
    s.chars().filter_map(|c| c.to_digit(10)).collect()
}

fn email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else { return false };
    let tld = domain.rsplit('.').next().unwrap_or("");
    s.len() <= 254 && !local.contains("..") && !local.ends_with('.') && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic())
}

/// Phone numbers have no checksum and many local forms; these are the written forms that rarely
/// mean anything else: international (+44 20 7946 0958, +4915123456789), with an area code in
/// parentheses ((555) 123-4567), a national number with its leading 0 (020 7946 0958,
/// 01.23.45.67.89), or North American 555-123-4567. Not dates, grouped thousands (1 000 000) or
/// bare runs of digits, which are as often an invoice's number.
fn phone(s: &str) -> bool {
    let n = digits(s).len();
    let groups: Vec<&str> = s.split(|c: char| !c.is_ascii_digit()).filter(|g| !g.is_empty()).collect();
    let open = s.matches('(').count();
    if open > 1 || open != s.matches(')').count() || s.ends_with(')') || s.contains("  ") || s.contains("--") || s.contains("..") {
        return false;
    }
    if let (Some(a), Some(b)) = (s.find('('), s.find(')'))
        && (b < a || !(1..=5).contains(&s[a + 1..b].len()) || !s[a + 1..b].bytes().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    if s.starts_with('+') {
        return (8..=15).contains(&n) && (groups.len() > 1 || n >= 10);
    }
    if groups.len() < 2 || date(s) {
        return false;
    }
    if open == 1 {
        return (9..=12).contains(&n);
    }
    // Thousands, as numbers are grouped: 1 000 000, 12.500.000.
    if groups[0].len() <= 3 && groups[1..].iter().all(|g| g.len() == 3) {
        return false;
    }
    let nanp = matches!(groups.iter().map(|g| g.len()).collect::<Vec<_>>()[..], [3, 3, 4] | [1, 3, 3, 4]) && (groups.len() == 3 || groups[0] == "1");
    nanp || (s.starts_with('0') && (8..=12).contains(&n) && groups.iter().all(|g| g.len() >= 2))
}

fn iban(s: &str) -> bool {
    let compact: String = s.chars().filter(|c| *c != ' ').collect();
    // Written in groups of four, the last one shorter.
    let parts: Vec<&str> = s.split(' ').collect();
    if parts.len() > 1 && parts[..parts.len() - 1].iter().any(|p| p.len() != 4) {
        return false;
    }
    if !(15..=34).contains(&compact.len()) || !compact.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    let (head, rest) = compact.split_at(4);
    let mut r = 0u32;
    for c in rest.chars().chain(head.chars()) {
        let v = c.to_digit(36).unwrap_or(0);
        r = if v >= 10 { (r * 100 + v) % 97 } else { (r * 10 + v) % 97 };
    }
    r == 1
}

fn card(s: &str) -> bool {
    let d = digits(s);
    let seps: Vec<char> = s.chars().filter(|c| !c.is_ascii_digit()).collect();
    if !(13..=19).contains(&d.len()) || !(2..=6).contains(&d[0]) || d.iter().all(|x| *x == d[0]) || seps.windows(2).any(|w| w[0] != w[1]) {
        return false;
    }
    let sum: u32 = d.iter().rev().enumerate().map(|(i, &x)| if i % 2 == 1 { if x * 2 > 9 { x * 2 - 9 } else { x * 2 } } else { x }).sum();
    sum.is_multiple_of(10)
}

fn real_day(y: Option<u32>, m: u32, d: u32) -> bool {
    let leap = y.is_none_or(|y| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400)));
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    (1..=12).contains(&m) && d >= 1 && d <= days[m as usize - 1]
}

fn date(s: &str) -> bool {
    let num = |t: &str| t.parse::<u32>().ok();
    let parts: Vec<&str> = s.split(['.', '/', '-']).collect();
    if parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        let sep = s.as_bytes()[parts[0].len()];
        if s.as_bytes()[parts[0].len() + 1 + parts[1].len()] != sep {
            return false;
        }
        let (a, b, c) = (num(parts[0]).unwrap_or(0), num(parts[1]).unwrap_or(0), num(parts[2]).unwrap_or(0));
        // Year first: 2024-01-15, 2024/1/15.
        if parts[0].len() == 4 {
            return parts[2].len() <= 2 && (1000..3000).contains(&a) && real_day(Some(a), b, c);
        }
        let year = match parts[2].len() {
            4 if (1000..3000).contains(&c) => Some(c),
            2 => None,
            _ => return false,
        };
        if parts[0].len() > 2 {
            return false;
        }
        // Day first everywhere; month first too with slashes and dashes (the US's 1/15/24).
        return real_day(year, b, a) || (sep != b'.' && real_day(year, a, b));
    }
    // Written: "15th of January 2024", "jan. 15, 2024".
    let words: Vec<&str> = s.split([' ', '-', ',', '.']).filter(|w| !w.is_empty() && *w != "of").collect();
    let [x, y, year] = words[..] else { return false };
    let Some(year) = num(year) else { return false };
    let day = |w: &str| num(w.trim_end_matches(|c: char| c.is_ascii_alphabetic()));
    let month = |w: &str| ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| w.starts_with(m)).map(|i| i as u32 + 1);
    match (day(x), month(y), month(x), day(y)) {
        (Some(d), Some(m), _, _) | (_, _, Some(m), Some(d)) => real_day(Some(year), m, d),
        _ => false,
    }
}

/// A web address without the punctuation that ends the sentence around it, if its host is a
/// name with a top-level domain, localhost, or an IPv4 address.
fn url(s: &str) -> Option<usize> {
    let mut end = s.len();
    loop {
        let t = &s[..end];
        let last = t.chars().next_back()?;
        let unbalanced = |o: char, c: char| last == c && t.matches(o).count() < t.matches(c).count();
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"') || unbalanced('(', ')') || unbalanced('[', ']') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    let t = &s[..end];
    let rest = t.split_once("://").map_or(t, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    let labels: Vec<&str> = host.split('.').collect();
    let ipv4 = labels.len() == 4 && labels.iter().all(|l| l.parse::<u8>().is_ok());
    let named = labels.len() >= 2 && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-')) && labels.last().is_some_and(|t| t.len() >= 2 && t.chars().all(|c| c.is_alphabetic()));
    (host == "localhost" || ipv4 || named).then_some(end)
}
