//! Owned PDF objects for writing: small values (dictionaries, arrays, numbers) are held in
//! memory; stream data stays in the source file until it is written.

use hayro_interpret::hayro_syntax::object::{MaybeRef, Object};
use std::io::Write;

/// An object reference: an object of a source document (`src` is its index), or a new object
/// made by an edit (`src == NEW`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Ref {
    pub src: u16,
    pub num: u32,
    pub gn: u16,
}

impl Ref {
    pub const NEW: u16 = u16::MAX;
    pub fn new_obj(num: u32) -> Ref {
        Ref { src: Ref::NEW, num, gn: 0 }
    }
    pub fn is_new(&self) -> bool {
        self.src == Ref::NEW
    }
}

/// Serialisable for the recovery journal (an outline entry keeps a destination as stored).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(#[serde(with = "crate::util::b64")] Vec<u8>),
    Str(#[serde(with = "crate::util::b64")] Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Stream(Box<StreamObj>),
    Ref(Ref),
}

/// A dictionary, keys in the order they were read or set.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Dict(pub Vec<(Vec<u8>, Obj)>);

/// Where a stream's bytes are: still in a source (raw, as stored, decrypted), or in memory.
/// Either way they are encoded as the dictionary's `/Filter` says.
#[derive(Clone, Debug)]
pub enum Data {
    Source { src: u16, num: u32, gn: u16 },
    /// In memory, shared: a snapshot of the edits (`State`) or a preview clones the refcount,
    /// not the megabytes of an image or a stream. Its bytes are `Arc<[u8]>`, not a `Vec`.
    Bytes(std::sync::Arc<[u8]>),
    /// A slice of a shared buffer (a spill file of recompressed images, memory-mapped).
    Shared { bytes: std::sync::Arc<crate::util::Bytes>, off: usize, len: usize },
}

/// As a journal keeps it: a shared buffer's slice is written out as bytes.
impl serde::Serialize for Data {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Data::Source { src, num, gn } => DataRepr::Source { src: *src, num: *num, gn: *gn },
            Data::Bytes(b) => DataRepr::Bytes(b.as_ref().to_vec()),
            Data::Shared { bytes, off, len } => DataRepr::Bytes(bytes.as_ref().as_ref().get(*off..off + len).unwrap_or_default().to_vec()),
        }
        .serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for Data {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(match DataRepr::deserialize(d)? {
            DataRepr::Source { src, num, gn } => Data::Source { src, num, gn },
            DataRepr::Bytes(b) => Data::Bytes(b.into()),
        })
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
enum DataRepr {
    Source { src: u16, num: u32, gn: u16 },
    Bytes(#[serde(with = "crate::util::b64")] Vec<u8>),
}

impl PartialEq for Data {
    fn eq(&self, o: &Data) -> bool {
        match (self, o) {
            (Data::Source { src: a, num: b, gn: c }, Data::Source { src: x, num: y, gn: z }) => a == x && b == y && c == z,
            (Data::Bytes(a), Data::Bytes(b)) => a == b,
            (Data::Shared { bytes: a, off: b, len: c }, Data::Shared { bytes: x, off: y, len: z }) => std::sync::Arc::ptr_eq(a, x) && b == y && c == z,
            _ => false,
        }
    }
}

impl std::fmt::Debug for crate::util::Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bytes({})", self.as_ref().len())
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StreamObj {
    pub dict: Dict,
    pub data: Data,
}

impl Dict {
    pub fn new() -> Self {
        Dict(Vec::new())
    }
    pub fn get(&self, k: &[u8]) -> Option<&Obj> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, k: &[u8]) -> Option<&mut Obj> {
        self.0.iter_mut().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn set(&mut self, k: impl AsRef<[u8]>, v: impl Into<Obj>) {
        let k = k.as_ref();
        let v = v.into();
        match self.0.iter_mut().find(|(key, _)| key == k) {
            Some(slot) => slot.1 = v,
            None => self.0.push((k.to_vec(), v)),
        }
    }
    pub fn remove(&mut self, k: &[u8]) -> Option<Obj> {
        let i = self.0.iter().position(|(key, _)| key == k)?;
        Some(self.0.remove(i).1)
    }
    pub fn has(&self, k: &[u8]) -> bool {
        self.get(k).is_some()
    }
    pub fn name(&self, k: &[u8]) -> Option<&[u8]> {
        match self.get(k) {
            Some(Obj::Name(n)) => Some(n),
            _ => None,
        }
    }
    pub fn is_type(&self, t: &[u8]) -> bool {
        self.name(b"Type") == Some(t)
    }
    pub fn iter(&self) -> impl Iterator<Item = &(Vec<u8>, Obj)> {
        self.0.iter()
    }
}

impl Obj {
    pub fn name(s: &[u8]) -> Obj {
        Obj::Name(s.to_vec())
    }
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) => Some(d),
            Obj::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&Vec<Obj>> {
        match self {
            Obj::Array(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_ref(&self) -> Option<Ref> {
        match self {
            Obj::Ref(r) => Some(*r),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Obj::Int(i) => Some(*i as f64),
            Obj::Real(r) => Some(*r),
            _ => None,
        }
    }
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }
    /// Every reference inside (not following them).
    pub fn refs(&self, out: &mut Vec<Ref>) {
        match self {
            Obj::Ref(r) => out.push(*r),
            Obj::Array(a) => a.iter().for_each(|x| x.refs(out)),
            Obj::Dict(d) => d.0.iter().for_each(|(_, v)| v.refs(out)),
            Obj::Stream(s) => s.dict.0.iter().for_each(|(_, v)| v.refs(out)),
            _ => {}
        }
    }
}

impl From<Dict> for Obj {
    fn from(d: Dict) -> Obj {
        Obj::Dict(d)
    }
}
impl From<i64> for Obj {
    fn from(v: i64) -> Obj {
        Obj::Int(v)
    }
}
impl From<i32> for Obj {
    fn from(v: i32) -> Obj {
        Obj::Int(v as i64)
    }
}
impl From<usize> for Obj {
    fn from(v: usize) -> Obj {
        Obj::Int(v as i64)
    }
}
impl From<f64> for Obj {
    fn from(v: f64) -> Obj {
        if v.fract() == 0.0 && v.abs() < 1e15 { Obj::Int(v as i64) } else { Obj::Real(v) }
    }
}
impl From<bool> for Obj {
    fn from(v: bool) -> Obj {
        Obj::Bool(v)
    }
}
impl From<Ref> for Obj {
    fn from(r: Ref) -> Obj {
        Obj::Ref(r)
    }
}
impl From<Vec<Obj>> for Obj {
    fn from(v: Vec<Obj>) -> Obj {
        Obj::Array(v)
    }
}

/// Convert a parsed object of source `src`; references stay references, stream data stays put.
pub fn from_hayro(o: &Object<'_>, src: u16) -> Obj {
    match o {
        Object::Null(_) => Obj::Null,
        Object::Boolean(b) => Obj::Bool(*b),
        Object::Number(n) => {
            let (f, i) = (n.as_f64(), n.as_i64());
            if i as f64 == f { Obj::Int(i) } else { Obj::Real(f) }
        }
        Object::String(s) => Obj::Str(s.to_vec()),
        Object::Name(n) => Obj::Name(n.to_vec()),
        Object::Array(a) => Obj::Array(a.raw_iter().map(|m| maybe(&m, src)).collect()),
        Object::Dict(d) => Obj::Dict(dict_from_hayro(d, src)),
        Object::Stream(s) => {
            let id = s.obj_id();
            Obj::Stream(Box::new(StreamObj { dict: dict_from_hayro(s.dict(), src), data: Data::Source { src, num: id.obj_number, gn: id.gen_number as u16 } }))
        }
    }
}

pub fn dict_from_hayro(d: &hayro_interpret::hayro_syntax::object::Dict<'_>, src: u16) -> Dict {
    Dict(d.entries().map(|(k, v)| (k.to_vec(), maybe(&v, src))).collect())
}

pub(crate) fn maybe(m: &MaybeRef<Object<'_>>, src: u16) -> Obj {
    match m {
        MaybeRef::Ref(r) => Obj::Ref(Ref { src, num: r.obj_number, gn: r.gen_number.clamp(0, u16::MAX as i32) as u16 }),
        MaybeRef::NotRef(o) => from_hayro(o, src),
    }
}

// ---- Serialisation ----

fn is_delim(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

pub fn write_name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    for &c in n {
        if c <= b' ' || c >= 0x7F || is_delim(c) || c == b'#' {
            let _ = write!(out, "#{c:02X}");
        } else {
            out.push(c);
        }
    }
}

pub fn write_string(out: &mut Vec<u8>, s: &[u8]) {
    let binary = s.iter().filter(|&&c| !(0x20..0x7F).contains(&c) && !matches!(c, b'\n' | b'\r' | b'\t')).count();
    if binary * 4 > s.len() {
        out.push(b'<');
        for &c in s {
            let _ = write!(out, "{c:02X}");
        }
        out.push(b'>');
        return;
    }
    out.push(b'(');
    for &c in s {
        match c {
            b'(' | b')' | b'\\' => {
                out.push(b'\\');
                out.push(c);
            }
            b'\r' => out.extend_from_slice(b"\\r"),
            0x20..=0x7E | b'\n' | b'\t' => out.push(c),
            _ => {
                let _ = write!(out, "\\{c:03o}");
            }
        }
    }
    out.push(b')');
}

pub fn write_real(out: &mut Vec<u8>, v: f64) {
    if !v.is_finite() {
        out.push(b'0');
        return;
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        let _ = write!(out, "{}", v as i64);
        return;
    }
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    out.extend_from_slice(if s == "-0" || s.is_empty() { b"0" } else { s.as_bytes() });
}

/// How references are written: a number and generation, or `None` for a reference that goes
/// nowhere (a left-out page): it is written as null, or left out of arrays and dictionaries.
pub trait RefMap {
    fn map(&mut self, r: Ref) -> Option<(u32, u16)>;
    /// Encrypt a string of the object being written (the writer sets this up).
    fn string(&mut self, s: &[u8]) -> Option<Vec<u8>> {
        let _ = s;
        None
    }
}

fn dropped(o: &Obj, m: &mut dyn RefMap) -> bool {
    matches!(o, Obj::Ref(r) if m.map(*r).is_none())
}

pub fn write_obj(out: &mut Vec<u8>, o: &Obj, m: &mut dyn RefMap) {
    match o {
        Obj::Null => out.extend_from_slice(b"null"),
        Obj::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Obj::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Obj::Real(r) => write_real(out, *r),
        Obj::Name(n) => write_name(out, n),
        Obj::Str(s) => match m.string(s) {
            Some(enc) => write_string(out, &enc),
            None => write_string(out, s),
        },
        Obj::Array(a) => {
            out.push(b'[');
            let mut first = true;
            for x in a {
                if dropped(x, m) {
                    continue;
                }
                if !first {
                    out.push(b' ');
                }
                first = false;
                write_obj(out, x, m);
            }
            out.push(b']');
        }
        Obj::Dict(d) => write_dict(out, d, m, &[]),
        Obj::Stream(s) => write_dict(out, &s.dict, m, &[]),
        Obj::Ref(r) => match m.map(*r) {
            Some((n, g)) => {
                let _ = write!(out, "{n} {g} R");
            }
            None => out.extend_from_slice(b"null"),
        },
    }
}

/// A dictionary, leaving out `skip` keys and entries whose reference goes nowhere.
pub fn write_dict(out: &mut Vec<u8>, d: &Dict, m: &mut dyn RefMap, skip: &[&[u8]]) {
    out.extend_from_slice(b"<<");
    for (k, v) in &d.0 {
        if skip.contains(&k.as_slice()) || dropped(v, m) {
            continue;
        }
        write_name(out, k);
        if !matches!(v, Obj::Name(_) | Obj::Array(_) | Obj::Dict(_) | Obj::Str(_)) {
            out.push(b' ');
        }
        write_obj(out, v, m);
    }
    out.extend_from_slice(b">>");
}

/// Write with references as they are (for content streams and tests).
pub struct Identity;
impl RefMap for Identity {
    fn map(&mut self, r: Ref) -> Option<(u32, u16)> {
        Some((r.num, r.gn))
    }
}
