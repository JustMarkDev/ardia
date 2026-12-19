//! Content streams as operations: parse (operands as owned objects, inline images kept as raw
//! bytes) and write back.

use crate::pdf::obj::{Identity, Obj, write_obj};
use crate::pdf::parse::P;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Operation {
    pub operator: String,
    pub operands: Vec<Obj>,
    /// An inline image: everything from `BI` to `EI`, as it was.
    pub inline: Option<Vec<u8>>,
}

impl Operation {
    pub fn new(op: &str, operands: Vec<Obj>) -> Self {
        Operation { operator: op.into(), operands, inline: None }
    }
}

fn ws(c: u8) -> bool {
    matches!(c, b' ' | b'\n' | b'\r' | b'\t' | b'\x0c' | 0)
}

/// Parse a content stream. Malformed parts end the parse (what came before is kept).
pub fn parse(b: &[u8]) -> Vec<Operation> {
    parse_complete(b).0
}

/// [`parse`], and whether it read the stream to its end (only then is writing it back safe).
pub fn parse_complete(b: &[u8]) -> (Vec<Operation>, bool) {
    let (ops, _, complete) = parse_spans(b);
    (ops, complete)
}

/// [`parse_complete`], and where each operation is in the stream (its first operand to its
/// operator's end), for [`splice`].
pub fn parse_spans(b: &[u8]) -> (Vec<Operation>, Vec<Range<usize>>, bool) {
    let mut p = P::new(b, 0);
    let mut ops = Vec::new();
    let mut spans = Vec::new();
    let mut operands = Vec::new();
    let mut start = None;
    loop {
        p.skip_ws();
        if p.i >= b.len() {
            break;
        }
        let c = b[p.i];
        start.get_or_insert(p.i);
        let operand_start = matches!(c, b'/' | b'(' | b'<' | b'[' | b'+' | b'-' | b'.') || c.is_ascii_digit();
        if operand_start {
            match p.obj(0, 0) {
                Some(o) => operands.push(o),
                None => return (ops, spans, false),
            }
            continue;
        }
        let s = p.i;
        while p.i < b.len() && !ws(b[p.i]) && !matches!(b[p.i], b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%') {
            p.i += 1;
        }
        if p.i == s {
            p.i += 1;
            if operands.is_empty() {
                start = None;
            }
            continue;
        }
        let word = String::from_utf8_lossy(&b[s..p.i]).into_owned();
        match word.as_str() {
            "true" => operands.push(Obj::Bool(true)),
            "false" => operands.push(Obj::Bool(false)),
            "null" => operands.push(Obj::Null),
            "BI" => {
                // Up to the EI that follows whitespace and is followed by whitespace or the end.
                let mut j = p.i;
                let end = loop {
                    if j + 2 > b.len() {
                        break b.len();
                    }
                    if &b[j..j + 2] == b"EI" && j > 0 && ws(b[j - 1]) && b.get(j + 2).is_none_or(|&c| ws(c)) {
                        break j + 2;
                    }
                    j += 1;
                };
                ops.push(Operation { operator: "BI".into(), operands: Vec::new(), inline: Some(b[s..end].to_vec()) });
                spans.push(start.take().unwrap_or(s)..end);
                operands.clear();
                p.i = end;
            }
            _ => {
                ops.push(Operation { operator: word, operands: std::mem::take(&mut operands), inline: None });
                spans.push(start.take().unwrap_or(s)..p.i);
            }
        }
    }
    let complete = operands.is_empty();
    (ops, spans, complete)
}

/// Stream `b` (parsed to `spans`) with runs of its operations put in place of: each edit's range
/// of operations by its own, encoded; every other byte as it was. Edits in order, apart.
pub fn splice(b: &[u8], spans: &[Range<usize>], edits: &[(Range<usize>, Vec<Operation>)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() + 256);
    let mut at = 0;
    for (r, ops) in edits {
        let (from, to) = match (spans.get(r.start), r.end.checked_sub(1).and_then(|e| spans.get(e))) {
            (Some(s), Some(e)) if r.start < r.end => (s.start, e.end),
            // No operations replaced: the new ones go before the range's first (or at the end).
            _ => {
                let x = spans.get(r.start).map_or(b.len(), |s| s.start);
                (x, x)
            }
        };
        out.extend_from_slice(&b[at..from]);
        if !ops.is_empty() {
            if out.last().is_some_and(|&c| !ws(c)) {
                out.push(b'\n');
            }
            out.extend(encode(ops));
        }
        at = to;
    }
    out.extend_from_slice(&b[at..]);
    out
}

pub fn encode(ops: &[Operation]) -> Vec<u8> {
    let mut out = Vec::new();
    for op in ops {
        if let Some(raw) = &op.inline {
            out.extend_from_slice(raw);
            out.push(b'\n');
            continue;
        }
        for o in &op.operands {
            write_obj(&mut out, o, &mut Identity);
            out.push(b' ');
        }
        out.extend_from_slice(op.operator.as_bytes());
        out.push(b'\n');
    }
    out
}
