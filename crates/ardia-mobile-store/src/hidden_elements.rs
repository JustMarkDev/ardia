use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use ardia_browsing_core::adaptive_dark::normalize_site;

use crate::error::{StoreError, StoreResult};

pub const LONGEST_SELECTOR: usize = 512;
pub const MOST_SELECTORS_PER_HOST: u32 = 100;
pub const MOST_HIDDEN_ELEMENTS: u32 = 5000;
const REFUSED_SELECTOR_CHARACTERS: &[char] = &['{', '}', ';', '<', '\\', '`', '@'];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HiddenElement {
    pub host: String,
    pub selector: String,
    pub added_ms: i64,
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<HiddenElement> {
    Ok(HiddenElement {
        host: row.get(0)?,
        selector: row.get(1)?,
        added_ms: row.get(2)?,
    })
}

pub fn clean_host(host: &str) -> StoreResult<String> {
    normalize_site(host.trim()).ok_or(StoreError::Invalid("host"))
}

fn balanced(selector: &str) -> bool {
    let mut open: Vec<char> = Vec::new();
    let mut quote: Option<char> = None;
    for c in selector.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => open.push(c),
            (None, ')') if open.pop() != Some('(') => return false,
            (None, ']') if open.pop() != Some('[') => return false,
            _ => {}
        }
    }
    quote.is_none() && open.is_empty()
}

fn trim_css_whitespace(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\x0c', '\r'])
}

pub fn clean_selector(selector: &str) -> StoreResult<String> {
    let selector = trim_css_whitespace(selector);
    let refused = selector.is_empty()
        || selector.len() > LONGEST_SELECTOR
        || !selector.chars().all(|c| c == ' ' || c.is_ascii_graphic())
        || selector.contains(REFUSED_SELECTOR_CHARACTERS)
        || selector.contains("/*")
        || selector.contains("*/")
        || !balanced(selector);
    if refused {
        Err(StoreError::Invalid("selector"))
    } else {
        Ok(selector.to_owned())
    }
}

pub fn add(
    tx: &Transaction<'_>,
    host: &str,
    selector: &str,
    now: i64,
) -> StoreResult<HiddenElement> {
    let host = clean_host(host)?;
    let selector = clean_selector(selector)?;
    let kept: Option<i64> = tx
        .query_row(
            "SELECT added_ms FROM hidden_elements WHERE host = ?1 AND selector = ?2",
            params![host, selector],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(added_ms) = kept {
        return Ok(HiddenElement {
            host,
            selector,
            added_ms,
        });
    }
    let element = HiddenElement {
        host,
        selector,
        added_ms: now,
    };
    let (for_host, total): (u32, u32) = tx.query_row(
        "SELECT (SELECT count(*) FROM hidden_elements WHERE host = ?1), \
         (SELECT count(*) FROM hidden_elements)",
        params![element.host],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if for_host >= MOST_SELECTORS_PER_HOST {
        return Err(StoreError::TooLarge {
            field: "hidden elements",
            limit: u64::from(MOST_SELECTORS_PER_HOST),
        });
    }
    if total >= MOST_HIDDEN_ELEMENTS {
        return Err(StoreError::TooLarge {
            field: "hidden elements",
            limit: u64::from(MOST_HIDDEN_ELEMENTS),
        });
    }
    tx.prepare_cached(
        "INSERT INTO hidden_elements (host, selector, added_ms) VALUES (?1, ?2, ?3)",
    )?
    .execute(params![element.host, element.selector, element.added_ms])?;
    Ok(element)
}

pub fn list(conn: &Connection, host: &str) -> StoreResult<Vec<HiddenElement>> {
    let host = clean_host(host)?;
    let mut statement = conn.prepare_cached(
        "SELECT host, selector, added_ms FROM hidden_elements WHERE host = ?1 \
         ORDER BY added_ms, selector LIMIT ?2",
    )?;
    let rows = statement.query_map(params![host, MOST_SELECTORS_PER_HOST], from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn hosts(conn: &Connection) -> StoreResult<Vec<String>> {
    let mut statement =
        conn.prepare_cached("SELECT DISTINCT host FROM hidden_elements ORDER BY host LIMIT ?1")?;
    let rows = statement.query_map(params![MOST_HIDDEN_ELEMENTS], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn remove(tx: &Transaction<'_>, host: &str, selector: &str) -> StoreResult<bool> {
    let changed = tx
        .prepare_cached("DELETE FROM hidden_elements WHERE host = ?1 AND selector = ?2")?
        .execute(params![clean_host(host)?, trim_css_whitespace(selector)])?;
    Ok(changed > 0)
}

pub fn clear_host(tx: &Transaction<'_>, host: &str) -> StoreResult<u64> {
    let changed = tx
        .prepare_cached("DELETE FROM hidden_elements WHERE host = ?1")?
        .execute(params![clean_host(host)?])?;
    Ok(u64::try_from(changed).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_that_could_break_out_of_a_rule_are_refused() {
        for good in [
            ".ad-banner",
            "div > aside.promo",
            "a[href*=\"sponsored\"]",
            "#sidebar :is(.x, .y)",
            "li:nth-child(2n+1)",
        ] {
            assert_eq!(clean_selector(good).as_deref(), Ok(good), "{good}");
        }
        for bad in [
            "",
            "   ",
            ".a { color: red }",
            ".a; .b",
            "</style><script>",
            ".a\\7b",
            "@import url(x)",
            ".a /* x */",
            "a[href=\"x]",
            "div:not(.a",
            ".a)",
            ".a\u{0}",
            ".caf\u{e9}",
            "`x`",
        ] {
            assert!(clean_selector(bad).is_err(), "{bad:?}");
        }
        assert!(clean_selector(&"a".repeat(LONGEST_SELECTOR + 1)).is_err());
        assert_eq!(clean_selector("  .x  ").as_deref(), Ok(".x"));
        assert_eq!(clean_selector("\t\n\x0c\r .x \r\n").as_deref(), Ok(".x"));
        assert!(clean_selector("\u{a0}.x").is_err());
        assert!(clean_selector(".x\u{a0}").is_err());
        assert!(clean_selector("\u{2003}.x").is_err());
    }

    #[test]
    fn hosts_are_normalized_like_adaptive_dark_sites() {
        assert_eq!(
            clean_host(" News.Example.COM ").as_deref(),
            Ok("news.example.com")
        );
        assert!(clean_host("bad host").is_err());
        assert!(clean_host("").is_err());
    }
}
