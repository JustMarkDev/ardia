//! Page ranges as people and agents type them: `1-5,9`, `3-`, `-2`, `last`, `all`.
//! 1-based in text, 0-based in the result, in the order given, without duplicates.

use crate::error::{Error, ErrorKind, Result};

pub fn parse_page_range(spec: &str, page_count: usize) -> Result<Vec<usize>> {
    let bad = |m: String| Error::new(ErrorKind::InvalidArgument, m);
    let spec = spec.trim();
    if spec.is_empty() || spec.eq_ignore_ascii_case("all") {
        return Ok((0..page_count).collect());
    }
    let num = |s: &str| -> Result<usize> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("last") {
            return if page_count > 0 { Ok(page_count) } else { Err(bad("the document has no pages".into())) };
        }
        let n: usize = s.parse().map_err(|_| bad(format!("`{s}` is not a page number")))?;
        if n == 0 || n > page_count {
            return Err(Error::new(ErrorKind::PageOutOfRange, format!("page {n} is out of range 1-{page_count}")));
        }
        Ok(n)
    };
    let mut out = Vec::new();
    let mut seen = vec![false; page_count];
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = match part.split_once('-') {
            None => {
                let n = num(part)?;
                (n, n)
            }
            Some((a, b)) => {
                let a = if a.trim().is_empty() { 1 } else { num(a)? };
                let b = if b.trim().is_empty() { page_count } else { num(b)? };
                (a, b)
            }
        };
        let range: Box<dyn Iterator<Item = usize>> = if a <= b { Box::new(a..=b) } else { Box::new((b..=a).rev()) };
        for n in range {
            if !seen[n - 1] {
                seen[n - 1] = true;
                out.push(n - 1);
            }
        }
    }
    if out.is_empty() {
        return Err(bad(format!("`{spec}` selects no pages")));
    }
    Ok(out)
}
