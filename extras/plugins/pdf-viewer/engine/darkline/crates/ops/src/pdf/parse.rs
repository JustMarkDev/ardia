//! A small parser for the pieces hayro keeps to itself: trailers, cross-reference sections and
//! the chain of incremental updates (for appending another one and for deciding when to compact).

use super::obj::{Dict, Obj, Ref};

pub struct P<'a> {
    pub b: &'a [u8],
    pub i: usize,
}

fn ws(c: u8) -> bool {
    matches!(c, b' ' | b'\n' | b'\r' | b'\t' | b'\x0c' | 0)
}

fn delim(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

impl<'a> P<'a> {
    /// At `i`, or at the end past it (`startxref`, `/Prev` or `/XRefStm` past the end of the file
    /// sliced past it).
    pub fn new(b: &'a [u8], i: usize) -> Self {
        P { b, i: i.min(b.len()) }
    }
    pub fn skip_ws(&mut self) {
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if ws(c) {
                self.i += 1;
            } else if c == b'%' {
                while self.i < self.b.len() && !matches!(self.b[self.i], b'\n' | b'\r') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }
    pub fn peek_word(&self, w: &[u8]) -> bool {
        self.b[self.i.min(self.b.len())..].starts_with(w)
    }
    fn token(&mut self) -> &'a [u8] {
        let s = self.i;
        while self.i < self.b.len() && !ws(self.b[self.i]) && !delim(self.b[self.i]) {
            self.i += 1;
        }
        &self.b[s..self.i]
    }
    pub fn uint(&mut self) -> Option<u64> {
        self.skip_ws();
        let t = self.token();
        std::str::from_utf8(t).ok()?.parse().ok()
    }
    /// One object (no streams); references come back as `Ref`s of source `src`.
    pub fn obj(&mut self, src: u16, depth: usize) -> Option<Obj> {
        if depth > 64 {
            return None;
        }
        self.skip_ws();
        let c = *self.b.get(self.i)?;
        match c {
            b'/' => {
                self.i += 1;
                let t = self.token();
                let mut n = Vec::with_capacity(t.len());
                let mut k = 0;
                while k < t.len() {
                    if t[k] == b'#'
                        && k + 2 < t.len()
                        && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&t[k + 1..k + 3]).unwrap_or(""), 16)
                    {
                        n.push(v);
                        k += 3;
                        continue;
                    }
                    n.push(t[k]);
                    k += 1;
                }
                Some(Obj::Name(n))
            }
            b'<' if self.b.get(self.i + 1) == Some(&b'<') => {
                self.i += 2;
                let mut d = Dict::new();
                loop {
                    self.skip_ws();
                    if self.peek_word(b">>") {
                        self.i += 2;
                        return Some(Obj::Dict(d));
                    }
                    let Obj::Name(k) = self.obj(src, depth + 1)? else { return None };
                    let v = self.obj(src, depth + 1)?;
                    d.0.push((k, v));
                }
            }
            b'<' => {
                self.i += 1;
                let mut hex = Vec::new();
                while self.i < self.b.len() && self.b[self.i] != b'>' {
                    if self.b[self.i].is_ascii_hexdigit() {
                        hex.push(self.b[self.i]);
                    }
                    self.i += 1;
                }
                self.i += 1;
                if hex.len() % 2 == 1 {
                    hex.push(b'0');
                }
                Some(Obj::Str(hex.chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap_or("0"), 16).unwrap_or(0)).collect()))
            }
            b'(' => {
                self.i += 1;
                let mut s = Vec::new();
                let mut level = 1;
                while self.i < self.b.len() {
                    let c = self.b[self.i];
                    self.i += 1;
                    match c {
                        b'\\' => {
                            let e = *self.b.get(self.i)?;
                            self.i += 1;
                            match e {
                                b'n' => s.push(b'\n'),
                                b'r' => s.push(b'\r'),
                                b't' => s.push(b'\t'),
                                b'b' => s.push(8),
                                b'f' => s.push(12),
                                b'0'..=b'7' => {
                                    let mut v = (e - b'0') as u32;
                                    for _ in 0..2 {
                                        match self.b.get(self.i) {
                                            Some(&d @ b'0'..=b'7') => {
                                                v = v * 8 + (d - b'0') as u32;
                                                self.i += 1;
                                            }
                                            _ => break,
                                        }
                                    }
                                    s.push(v as u8);
                                }
                                b'\r' => {
                                    if self.b.get(self.i) == Some(&b'\n') {
                                        self.i += 1;
                                    }
                                }
                                b'\n' => {}
                                other => s.push(other),
                            }
                        }
                        b'(' => {
                            level += 1;
                            s.push(c);
                        }
                        b')' => {
                            level -= 1;
                            if level == 0 {
                                break;
                            }
                            s.push(c);
                        }
                        _ => s.push(c),
                    }
                }
                Some(Obj::Str(s))
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                loop {
                    self.skip_ws();
                    if self.peek_word(b"]") {
                        self.i += 1;
                        return Some(Obj::Array(a));
                    }
                    a.push(self.obj(src, depth + 1)?);
                }
            }
            _ => {
                let t = self.token();
                if t.is_empty() {
                    return None;
                }
                match t {
                    b"true" => return Some(Obj::Bool(true)),
                    b"false" => return Some(Obj::Bool(false)),
                    b"null" => return Some(Obj::Null),
                    _ => {}
                }
                let s = std::str::from_utf8(t).ok()?;
                if let Ok(n) = s.parse::<i64>() {
                    // `N G R`?
                    let save = self.i;
                    if n >= 0 {
                        self.skip_ws();
                        let g = self.token();
                        if let Ok(g) = std::str::from_utf8(g).unwrap_or("").parse::<u16>() {
                            self.skip_ws();
                            if self.peek_word(b"R") && self.b.get(self.i + 1).is_none_or(|&c| ws(c) || delim(c)) {
                                self.i += 1;
                                return Some(Obj::Ref(Ref { src, num: n as u32, gn: g }));
                            }
                        }
                    }
                    self.i = save;
                    return Some(Obj::Int(n));
                }
                s.parse::<f64>().ok().map(Obj::Real)
            }
        }
    }
}

/// The last `startxref` offset.
pub fn startxref(b: &[u8]) -> Option<u64> {
    let tail = &b[b.len().saturating_sub(4096)..];
    let pos = tail.windows(9).rposition(|w| w == b"startxref")?;
    P::new(tail, pos + 9).uint().filter(|&o| (o as usize) < b.len())
}

/// One cross-reference section: its trailer dictionary and its in-use entries
/// (object number, generation, offset); compressed entries count with offset 0.
pub struct Section {
    pub trailer: Dict,
    pub entries: Vec<(u32, u16, u64)>,
    pub stream: bool,
}

/// Parse the section at `off`. `decode` decodes a cross-reference stream (filters applied).
pub fn section(b: &[u8], off: u64, decode: &dyn Fn(u32, u16) -> Option<Vec<u8>>) -> Option<Section> {
    let mut p = P::new(b, off as usize);
    p.skip_ws();
    if p.peek_word(b"xref") {
        p.i += 4;
        let mut entries = Vec::new();
        loop {
            p.skip_ws();
            if p.peek_word(b"trailer") {
                p.i += 7;
                let Obj::Dict(trailer) = p.obj(0, 0)? else { return None };
                return Some(Section { trailer, entries, stream: false });
            }
            let start = p.uint()? as u32;
            let count = p.uint()? as u32;
            for k in 0..count {
                let o = p.uint()?;
                let g = p.uint()? as u16;
                p.skip_ws();
                let kind = *p.b.get(p.i)?;
                p.i += 1;
                if kind == b'n' && o > 0 {
                    entries.push((start.checked_add(k)?, g, o));
                }
            }
        }
    }
    // A cross-reference stream: `N G obj << ... >> stream`.
    let num = p.uint()? as u32;
    let gn = p.uint()? as u16;
    p.skip_ws();
    if !p.peek_word(b"obj") {
        return None;
    }
    p.i += 3;
    let Obj::Dict(trailer) = p.obj(0, 0)? else { return None };
    if trailer.name(b"Type") != Some(b"XRef") {
        return None;
    }
    let data = decode(num, gn)?;
    let w: Vec<usize> = trailer.get(b"W")?.as_array()?.iter().filter_map(|x| x.as_f64()).map(|v| v as usize).collect();
    // Widths that don't add up in a usize: no row length to read by.
    let row = w.iter().try_fold(0usize, |a, &x| a.checked_add(x))?;
    if w.len() < 3 || row == 0 {
        return None;
    }
    let size = trailer.get(b"Size").and_then(|s| s.as_f64()).unwrap_or(0.0) as u32;
    let index: Vec<u32> = match trailer.get(b"Index").and_then(|i| i.as_array()) {
        Some(a) => a.iter().filter_map(|x| x.as_f64()).map(|v| v as u32).collect(),
        None => vec![0, size],
    };
    let field = |r: &[u8], i: usize| -> u64 {
        let s: usize = w[..i].iter().sum();
        r[s..s + w[i]].iter().fold(0u64, |a, &c| a << 8 | c as u64)
    };
    let mut entries = Vec::new();
    let mut rows = data.chunks_exact(row);
    for pair in index.chunks(2) {
        let [start, count] = pair else { break };
        for k in 0..*count {
            let Some(r) = rows.next() else { break };
            let t = if w[0] == 0 { 1 } else { field(r, 0) };
            let num = start.checked_add(k)?;
            match t {
                1 => entries.push((num, field(r, 2) as u16, field(r, 1))),
                2 => entries.push((num, 0, 0)),
                _ => {}
            }
        }
    }
    Some(Section { trailer, entries, stream: true })
}

/// The chain of sections from the last one back through `/Prev` (newest first).
pub fn chain(b: &[u8], decode: &dyn Fn(u32, u16) -> Option<Vec<u8>>) -> Vec<Section> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut next = startxref(b);
    while let Some(off) = next {
        if !seen.insert(off) || out.len() > 1000 {
            break;
        }
        let Some(s) = section(b, off, decode) else { break };
        // A hybrid file's classic trailer points at a stream with more entries.
        if let Some(x) = s.trailer.get(b"XRefStm").and_then(|x| x.as_f64())
            && let Some(mut xs) = section(b, x as u64, decode)
        {
            xs.trailer = Dict::new();
            let mut s = s;
            s.entries.extend(xs.entries);
            next = s.trailer.get(b"Prev").and_then(|p| p.as_f64()).map(|p| p as u64);
            out.push(s);
            continue;
        }
        next = s.trailer.get(b"Prev").and_then(|p| p.as_f64()).map(|p| p as u64);
        out.push(s);
    }
    out
}

/// Bytes taken by object versions a later update replaced, and the number of update sections.
pub fn dead_bytes(b: &[u8], sections: &[Section]) -> (u64, usize) {
    let mut offsets: Vec<u64> = sections.iter().flat_map(|s| s.entries.iter().map(|e| e.2)).filter(|&o| o > 0).collect();
    offsets.push(b.len() as u64);
    offsets.sort_unstable();
    offsets.dedup();
    let size_at = |o: u64| -> u64 {
        match offsets.binary_search(&o) {
            Ok(i) if i + 1 < offsets.len() => offsets[i + 1] - o,
            _ => 0,
        }
    };
    let mut newest = std::collections::HashSet::new();
    let mut dead = 0;
    for s in sections {
        for &(num, _, off) in &s.entries {
            if !newest.insert(num) && off > 0 {
                dead += size_at(off);
            }
        }
    }
    (dead, sections.len())
}
