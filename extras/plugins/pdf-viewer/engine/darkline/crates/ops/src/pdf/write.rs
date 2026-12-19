//! The sequential writer: objects go out one at a time to a buffered sink; only their offsets
//! stay in memory. Small objects can be packed into compressed object streams at the end
//! (compressed in parallel); the cross-reference section is a table or a stream.

use super::crypt::Encryptor;
use super::obj::{Dict, Identity, Obj, Ref, write_dict};
#[cfg(feature = "threads")]
use rayon::prelude::*;
use std::io::{self, Write};

#[derive(Clone, Copy)]
enum Entry {
    Offset(u64, u16),
    InStream(u32, u32),
}

pub struct PdfWriter<W: Write> {
    out: W,
    pub pos: u64,
    entries: Vec<(u32, Entry)>,
    deferred: Vec<(u32, Vec<u8>)>,
    pub object_streams: bool,
    /// Compression level for object and cross-reference streams.
    pub level: u32,
}

pub fn deflate(data: &[u8], level: u32) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::with_capacity(data.len() / 3 + 64), flate2::Compression::new(level));
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// `<<dict /Length n>>`: the dictionary without its old length, with the new one.
pub fn stream_dict_bytes(d: &Dict, m: &mut dyn super::obj::RefMap, len: usize) -> Vec<u8> {
    let mut b = Vec::with_capacity(128);
    write_dict(&mut b, d, m, &[b"Length"]);
    b.truncate(b.len() - 2);
    let _ = write!(b, "/Length {len}>>");
    b
}

impl<W: Write> PdfWriter<W> {
    /// A writer whose first byte lands at `pos` (0 for a new file, the old length for an update).
    pub fn new(out: W, pos: u64) -> Self {
        PdfWriter { out, pos, entries: Vec::new(), deferred: Vec::new(), object_streams: false, level: 6 }
    }

    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.out.write_all(b)?;
        self.pos += b.len() as u64;
        Ok(())
    }

    pub fn header(&mut self, version: &str) -> io::Result<()> {
        self.put(format!("%PDF-{version}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n").as_bytes())
    }

    /// Append raw bytes that are not an object (an update starts on a fresh line).
    pub fn raw(&mut self, b: &[u8]) -> io::Result<()> {
        self.put(b)
    }

    /// A non-stream object; with object streams on (and `packable`), it is held to be packed.
    pub fn object(&mut self, num: u32, gn: u16, body: Vec<u8>, packable: bool) -> io::Result<()> {
        if self.object_streams && packable && gn == 0 {
            self.deferred.push((num, body));
            return Ok(());
        }
        self.entries.push((num, Entry::Offset(self.pos, gn)));
        self.put(format!("{num} {gn} obj\n").as_bytes())?;
        self.put(&body)?;
        self.put(b"\nendobj\n")
    }

    /// A stream object: its dictionary (with /Length set) and data.
    pub fn stream(&mut self, num: u32, gn: u16, dict: &[u8], data: &[u8]) -> io::Result<()> {
        self.entries.push((num, Entry::Offset(self.pos, gn)));
        self.put(format!("{num} {gn} obj\n").as_bytes())?;
        self.put(dict)?;
        self.put(b"\nstream\n")?;
        self.put(data)?;
        self.put(b"\nendstream\nendobj\n")
    }

    /// Pack held objects into object streams, numbered from `*next`.
    fn pack(&mut self, next: &mut u32, crypt: Option<&Encryptor>) -> io::Result<()> {
        let held = std::mem::take(&mut self.deferred);
        if held.is_empty() {
            return Ok(());
        }
        let level = self.level;
        let groups: Vec<&[(u32, Vec<u8>)]> = held.chunks(200).collect();
        let first = *next;
        *next += groups.len() as u32;
        #[cfg(feature = "threads")]
        let items = groups.par_iter();
        #[cfg(not(feature = "threads"))]
        let items = groups.iter();
        let built: Vec<(u32, Vec<u8>, Vec<u8>)> = items
            .enumerate()
            .map(|(gi, g)| {
                let num = first + gi as u32;
                let mut head = Vec::new();
                let mut body = Vec::new();
                for (n, b) in g.iter() {
                    let _ = write!(head, "{n} {} ", body.len());
                    body.extend_from_slice(b);
                    body.push(b'\n');
                }
                let first_off = head.len();
                head.extend_from_slice(&body);
                let mut data = deflate(&head, level);
                if let Some(c) = crypt {
                    data = c.encrypt(&data);
                }
                let dict = format!("<</Type/ObjStm/N {}/First {first_off}/Filter/FlateDecode/Length {}>>", g.len(), data.len()).into_bytes();
                (num, dict, data)
            })
            .collect();
        for (gi, (num, dict, data)) in built.into_iter().enumerate() {
            for (k, (n, _)) in groups[gi].iter().enumerate() {
                self.entries.push((*n, Entry::InStream(num, k as u32)));
            }
            self.stream(num, 0, &dict, &data)?;
        }
        Ok(())
    }

    /// Finish: pack held objects, write the cross-reference section and trailer. `next` is the
    /// first unused object number; `trailer` holds Root, Info, ID, Encrypt, Prev as needed
    /// (references written as their numbers). Returns the end offset (total bytes written).
    pub fn finish(mut self, mut next: u32, trailer: Dict, xref_stream: bool, crypt: Option<&Encryptor>) -> io::Result<(u64, W)> {
        self.pack(&mut next, crypt)?;
        let xref_stream = xref_stream || self.object_streams;
        let at = self.pos;
        if xref_stream {
            let me = next;
            next += 1;
            self.entries.push((me, Entry::Offset(at, 0)));
            self.entries.sort_by_key(|e| e.0);
            let big = at > u32::MAX as u64;
            let ow = if big { 8 } else { 4 };
            // Index: runs of consecutive numbers (with object 0 when the run starts there).
            let mut index: Vec<(u32, u32)> = Vec::new();
            let mut rows = Vec::with_capacity(self.entries.len() * (3 + ow));
            let full = trailer.get(b"Prev").is_none();
            if full {
                index.push((0, 1));
                rows.extend_from_slice(&[0u8; 1]);
                rows.extend(std::iter::repeat_n(0u8, ow));
                rows.extend_from_slice(&[0xFF, 0xFF]);
            }
            for &(n, e) in &self.entries {
                match index.last_mut() {
                    Some((s, c)) if *s + *c == n => *c += 1,
                    _ => index.push((n, 1)),
                }
                match e {
                    Entry::Offset(o, g) => {
                        rows.push(1);
                        rows.extend_from_slice(&o.to_be_bytes()[8 - ow..]);
                        rows.extend_from_slice(&g.to_be_bytes());
                    }
                    Entry::InStream(s, i) => {
                        rows.push(2);
                        rows.extend_from_slice(&(s as u64).to_be_bytes()[8 - ow..]);
                        rows.extend_from_slice(&(i as u16).to_be_bytes());
                    }
                }
            }
            let data = deflate(&rows, self.level);
            let mut d = trailer;
            d.set("Type", Obj::name(b"XRef"));
            d.set("Size", Obj::Int(next as i64));
            d.set("W", Obj::Array(vec![Obj::Int(1), Obj::Int(ow as i64), Obj::Int(2)]));
            d.set("Index", Obj::Array(index.iter().flat_map(|&(s, c)| [Obj::Int(s as i64), Obj::Int(c as i64)]).collect()));
            d.set("Filter", Obj::name(b"FlateDecode"));
            let dict = stream_dict_bytes(&d, &mut Identity, data.len());
            self.put(format!("{me} 0 obj\n").as_bytes())?;
            self.put(&dict)?;
            self.put(b"\nstream\n")?;
            self.put(&data)?;
            self.put(b"\nendstream\nendobj\n")?;
        } else {
            self.entries.sort_by_key(|e| e.0);
            let full = trailer.get(b"Prev").is_none();
            let mut s = String::from("xref\n");
            let mut runs: Vec<(u32, Vec<(u64, u16)>)> = Vec::new();
            if full {
                runs.push((0, vec![(u64::MAX, 65535)]));
            }
            for &(n, e) in &self.entries {
                let Entry::Offset(o, g) = e else { continue };
                match runs.last_mut() {
                    Some((st, v)) if *st + v.len() as u32 == n => v.push((o, g)),
                    _ => runs.push((n, vec![(o, g)])),
                }
            }
            self.put(s.as_bytes())?;
            s.clear();
            for (st, v) in runs {
                let mut b = format!("{st} {}\n", v.len()).into_bytes();
                for (o, g) in v {
                    if o == u64::MAX {
                        b.extend_from_slice(b"0000000000 65535 f\r\n");
                    } else {
                        let _ = write!(b, "{o:010} {g:05} n\r\n");
                    }
                }
                self.put(&b)?;
            }
            let mut d = trailer;
            d.set("Size", Obj::Int(next as i64));
            let mut b = b"trailer\n".to_vec();
            write_dict(&mut b, &d, &mut Identity, &[]);
            b.push(b'\n');
            self.put(&b)?;
        }
        self.put(format!("startxref\n{at}\n%%EOF\n").as_bytes())?;
        self.out.flush()?;
        Ok((self.pos, self.out))
    }
}

/// A reference written as the number it already has (trailer entries).
pub fn fixed(num: u32, gn: u16) -> Obj {
    Obj::Ref(Ref { src: 0, num, gn })
}
