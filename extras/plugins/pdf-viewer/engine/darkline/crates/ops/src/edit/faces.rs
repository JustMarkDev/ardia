//! The document's own fonts as one set, for the characters an edit needs that a run's font lacks.
//! A subset (`ABCDEF+LiberationSans`) holds only the glyphs its own text used, but a face is
//! usually embedded as many subsets across a document (the Arm manual has 6,713 font objects, 345
//! of them LiberationSans), which between them have far more: an edit sets what its run's font
//! lacks in a sibling subset of the same face (the same name, subtype and code width) before any
//! standard font.
//!
//! The index comes from the font dictionaries in the pages' resources and their forms' (never
//! their content). An edit's own look ([`Search::Full`]) goes only as far as it must: the edited
//! page's fonts, then the pages in order from where the last look stopped, until every character
//! has a font or there are no more pages, opening a face's fonts only when that face is asked for.
//! The app builds it ahead instead, on a worker, when Edit text starts ([`prepare`]: the entry on
//! disk read, every page's fonts noted, those of the faces on the page opened or checked), and what
//! it shows while typing looks only at what's in memory ([`Search::Indexed`]), so nothing waits on
//! it: the index is held only for a step at a time, and read from and written to disk let go.
//!
//! It's kept per document (shared by its copies) and, with a cache folder set
//! ([`set_font_cache_dir`]), on disk across sessions under a cheap key of the file
//! ([`reader_core::store::quick_file_key`]: its size, time and first and last MiB). Two files can
//! share a key, so an entry is only a hint: a font it names is opened before it's used, and if it
//! isn't of the face or doesn't set what the entry says, the entry is dropped and the index built
//! again.

use super::text::{Face, face_key};
use crate::pdf::{EditDoc, Obj, Ref};
use hayro_font::FontCache;
use reader_core::store::Store;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

const FORMAT: &str = "reader-edit-fonts/2";

/// Entries unused for 30 days go; the folder stays under 20 MB (the Arm manual's, its 17,150
/// pages looked through, is 281 KB).
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_BYTES: u64 = 20 << 20;

static STORE: Mutex<Option<Store>> = Mutex::new(None);

/// Keep documents' font indexes in `dir` across sessions (the app's private cache folder), or
/// nowhere (`None`, the default: in memory only).
pub fn set_font_cache_dir(dir: Option<PathBuf>) {
    *STORE.lock().unwrap_or_else(|e| e.into_inner()) = dir.map(|d| Store::new(d, FORMAT, MAX_BYTES, Some(MAX_AGE)));
}

/// How far a look for a character in the document's other subsets goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search {
    /// As far as it must: pages' resources read, fonts opened.
    Full,
    /// Only what's in memory and checked ([`prepare`]): nothing read, from the document or disk.
    Indexed,
}

/// What's known so far: how far through the pages the search got, and per face (its key: name,
/// subtype, code width) its font objects in the order found, with the characters each sets once
/// it's been opened.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Found {
    next: usize,
    faces: BTreeMap<String, Vec<Member>>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Member {
    num: u32,
    gn: u16,
    chars: Option<String>,
}

/// A document's index (see the module's notes).
#[derive(Default)]
pub struct Index {
    loaded: bool,
    key: Option<String>,
    found: Found,
    seen: HashSet<(u32, u16)>,
    /// Forms whose resources have been looked through.
    forms: HashSet<(u32, u16)>,
    /// Fonts whose characters came from disk and haven't been checked against the font yet.
    hints: HashSet<(u32, u16)>,
    dirty: bool,
    /// Pages [`prepare`] has done, or is doing; and those it has done.
    prepared: HashSet<usize>,
    ready: HashSet<usize>,
    /// Counts what changes what an indexed look finds (a [`prepare`] done, the index dropped).
    generation: u64,
}

fn lock(d: &EditDoc) -> MutexGuard<'_, Index> {
    d.faces.lock().unwrap_or_else(|e| e.into_inner())
}

/// The entry on disk for this document, once (only a document read from one file has one): read,
/// keyed and parsed with the index let go, then put in.
fn load(d: &EditDoc) {
    if lock(d).loaded {
        return;
    }
    let store = STORE.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|_| d.source_count() == 1);
    let read = store.map(|store| {
        let src = d.source(0);
        let modified = src.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
        let key = store.key(&[&reader_core::store::quick_file_key((*src.bytes).as_ref(), modified)]);
        let found = store.get(&key).and_then(|s| serde_json::from_str::<Found>(&s).ok()).filter(|f| f.next <= d.page_count());
        (key, found)
    });
    let mut idx = lock(d);
    if std::mem::replace(&mut idx.loaded, true) {
        return;
    }
    let Some((key, found)) = read else { return };
    if let Some(found) = found {
        for m in found.faces.values().flatten() {
            idx.seen.insert((m.num, m.gn));
            if m.chars.is_some() {
                idx.hints.insert((m.num, m.gn));
            }
        }
        idx.found = found;
    }
    idx.key = Some(key);
}

/// What's new written to disk, with the index let go.
fn save(d: &EditDoc) {
    let (key, found) = {
        let mut idx = lock(d);
        if !std::mem::take(&mut idx.dirty) {
            return;
        }
        let Some(key) = idx.key.clone() else { return };
        (key, idx.found.clone())
    };
    let Some(store) = STORE.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    if let Ok(json) = serde_json::to_string(&found) {
        store.put(&key, &json);
    }
}

impl Index {
    /// Start over (what was on disk didn't match the document).
    fn reset(&mut self) {
        (self.found, self.seen, self.forms, self.hints, self.prepared, self.ready) = Default::default();
        self.dirty = true;
        self.generation += 1;
    }

    /// Note page `page`'s fonts under their faces ([`note_page`]).
    fn discover(&mut self, d: &EditDoc, page: usize) {
        self.dirty |= note_page(d, page, &mut self.seen, &mut self.forms, &mut self.found.faces);
    }

    /// The next page's fonts noted, if there's a page left.
    fn discover_next(&mut self, d: &EditDoc) -> bool {
        if self.found.next >= d.page_count() {
            return false;
        }
        let p = self.found.next;
        self.discover(d, p);
        self.found.next += 1;
        self.dirty = true;
        true
    }

    fn member(&self, face: &str, i: usize) -> Option<Member> {
        self.found.faces.get(face).and_then(|v| v.get(i)).cloned()
    }

    /// Record what member `i` of `face` sets (as opened from the font itself).
    fn set_chars(&mut self, face: &str, i: usize, chars: &str) {
        if let Some(x) = self.found.faces.get_mut(face).and_then(|v| v.get_mut(i)) {
            self.hints.remove(&(x.num, x.gn));
            x.chars = Some(chars.to_string());
            self.dirty = true;
        }
    }
}

/// Note page `page`'s fonts not `seen` under their `faces`, and those of the forms it draws (a
/// figure's fonts are often only there): their dictionaries only. Whether there were any.
fn note_page(d: &EditDoc, page: usize, seen: &mut HashSet<(u32, u16)>, forms: &mut HashSet<(u32, u16)>, faces: &mut BTreeMap<String, Vec<Member>>) -> bool {
    let Ok(pid) = d.page(page) else { return false };
    let Some(res) = d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()) else { return false };
    let mut new = false;
    let mut todo = vec![res];
    while let Some(res) = todo.pop() {
        for (_, v) in d.dget(&res, b"Font").and_then(|f| f.as_dict().cloned()).unwrap_or_default().iter() {
            let Some(r) = v.as_ref().filter(|r| r.src == 0) else { continue };
            if !seen.insert((r.num, r.gn)) {
                continue;
            }
            let Some(dict) = d.get_dict(r) else { continue };
            faces.entry(face_key(&dict)).or_default().push(Member { num: r.num, gn: r.gn, chars: None });
            new = true;
        }
        for (_, v) in d.dget(&res, b"XObject").and_then(|f| f.as_dict().cloned()).unwrap_or_default().iter() {
            let Some(r) = v.as_ref().filter(|r| r.src == 0) else { continue };
            if !forms.insert((r.num, r.gn)) {
                continue;
            }
            let Some(x) = d.get_dict(r).filter(|x| x.name(b"Subtype") == Some(b"Form")) else { continue };
            todo.extend(d.dget(&x, b"Resources").and_then(|o| o.as_dict().cloned()));
        }
    }
    new
}

/// The pages from where the search stopped noted, with the index let go (taking it back for each
/// of thousands of pages starves a look waiting for it: a lock lets its holder take it again first),
/// then put in at once.
fn discover_rest(d: &EditDoc) {
    let (from, mut seen, mut forms) = {
        let idx = lock(d);
        (idx.found.next, idx.seen.clone(), idx.forms.clone())
    };
    let mut faces = BTreeMap::new();
    for p in from..d.page_count() {
        note_page(d, p, &mut seen, &mut forms, &mut faces);
    }
    let mut idx = lock(d);
    for (face, members) in faces {
        for m in members {
            if idx.seen.insert((m.num, m.gn)) {
                idx.found.faces.entry(face.clone()).or_default().push(m);
            }
        }
    }
    idx.forms.extend(forms);
    idx.found.next = idx.found.next.max(d.page_count());
    idx.dirty = true;
}

/// The characters font `r` sets, sorted, if it's a font of `face`.
fn chars_of(d: &EditDoc, face: &str, r: Ref) -> Option<String> {
    d.get_dict(r).filter(|x| face_key(x) == face)?;
    let cache = FontCache::new();
    let f = Face::load(d, &cache, &Obj::Ref(r));
    let mut c: Vec<char> = f.inverse().keys().copied().collect();
    c.sort_unstable();
    Some(c.into_iter().collect())
}

/// For each of `need` it can, a font of the document of face `face` (not `own`, the run's own)
/// that sets it, looking as far as `search` allows (see the module's notes).
pub(crate) fn siblings(d: &EditDoc, page: usize, face: &str, own: Option<Ref>, need: &[char], search: Search) -> HashMap<char, Ref> {
    let mut out = HashMap::new();
    if need.is_empty() {
        return out;
    }
    if search == Search::Full {
        load(d);
    }
    let mut idx = lock(d);
    if search == Search::Full {
        idx.discover(d, page);
    }
    let mut left: Vec<char> = need.to_vec();
    let mut i = 0;
    loop {
        while !left.is_empty() {
            let Some(m) = idx.member(face, i) else { break };
            let r = Ref { src: 0, num: m.num, gn: m.gn };
            let hint = idx.hints.contains(&(m.num, m.gn));
            let chars = match m.chars {
                _ if Some(r) == own => None,
                Some(c) if !hint => Some(c),
                // From disk and not checked yet: an indexed look leaves it (the worker checks those
                // it needs).
                Some(_) if search == Search::Indexed => None,
                // From disk, and of no use here: not opened.
                Some(c) if !left.iter().any(|ch| c.contains(*ch)) => Some(c),
                // From disk, and to be used: checked against the font first.
                Some(c) => match chars_of(d, face, r) {
                    Some(fresh) if fresh == c => {
                        idx.set_chars(face, i, &fresh);
                        Some(fresh)
                    }
                    _ => {
                        idx.reset();
                        if search == Search::Full {
                            idx.discover(d, page);
                        }
                        (i, out, left) = (0, HashMap::new(), need.to_vec());
                        continue;
                    }
                },
                None if search == Search::Indexed => None,
                None => {
                    let c = chars_of(d, face, r).unwrap_or_default();
                    idx.set_chars(face, i, &c);
                    Some(c)
                }
            };
            if let Some(chars) = chars {
                left.retain(|ch| {
                    let has = chars.contains(*ch);
                    if has {
                        out.insert(*ch, r);
                    }
                    !has
                });
            }
            i += 1;
        }
        if left.is_empty() || search == Search::Indexed {
            break;
        }
        // On through the pages until the face has another font, or there are no more.
        let before = idx.found.faces.get(face).map_or(0, Vec::len);
        while idx.found.faces.get(face).map_or(0, Vec::len) == before && idx.discover_next(d) {}
        if idx.found.faces.get(face).map_or(0, Vec::len) == before {
            break;
        }
    }
    drop(idx);
    // An indexed look writes nothing either: what's new is the worker's to write.
    if search == Search::Full {
        save(d);
    }
    out
}

/// The faces of page `page`'s own fonts (those its text can be edited in).
fn page_faces(d: &EditDoc, page: usize) -> Vec<String> {
    let Ok(pid) = d.page(page) else { return vec![] };
    let res = d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let fonts = d.dget(&res, b"Font").and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    let mut out: Vec<String> = fonts.iter().filter_map(|(_, v)| d.resolve(v).as_dict().map(face_key)).collect();
    out.sort();
    out.dedup();
    out
}

/// Build the index ahead, for text edits on page `page`: the entry on disk read, every page's
/// fonts noted, and the fonts of the faces of the page's fonts opened, or (remembered from disk)
/// checked, each that sets a character none before it does: an indexed look then finds all the
/// face has. For a worker: the index is held one page or one font at a time, so a look made
/// meanwhile waits for no more than that and finds what's done so far. Nothing to do for a page
/// done (or being done) already.
pub fn prepare(d: &EditDoc, page: usize) {
    if !lock(d).prepared.insert(page) {
        return;
    }
    load(d);
    lock(d).discover(d, page);
    discover_rest(d);
    let faces = page_faces(d, page);
    // Again from the start if the index is dropped meanwhile (a look found a remembered font that
    // didn't match).
    'again: for _ in 0..2 {
        let generation = lock(d).generation;
        for face in &faces {
            let mut covered: HashSet<char> = HashSet::new();
            let mut i = 0;
            loop {
                // (Each lock let go before the next: the guard of a `while let` lives through its body.)
                let Some(m) = lock(d).member(face, i) else { break };
                let hint = lock(d).hints.contains(&(m.num, m.gn));
                i += 1;
                let check = match &m.chars {
                    None => false,
                    Some(c) if !hint => {
                        covered.extend(c.chars());
                        continue;
                    }
                    // Remembered, and setting nothing the fonts before it don't: left unchecked
                    // (an indexed look doesn't use it; a full one checks it first).
                    Some(c) if c.chars().all(|ch| covered.contains(&ch)) => continue,
                    Some(_) => true,
                };
                let fresh = chars_of(d, face, Ref { src: 0, num: m.num, gn: m.gn });
                let mut idx = lock(d);
                if idx.generation != generation {
                    drop(idx);
                    prepare_from_scratch(d, page);
                    continue 'again;
                }
                match fresh {
                    Some(c) if !check || m.chars.as_deref() == Some(c.as_str()) => {
                        covered.extend(c.chars());
                        idx.set_chars(face, i - 1, &c);
                    }
                    None if !check => idx.set_chars(face, i - 1, ""),
                    // Not of the face, or not setting what the entry says: dropped.
                    _ => {
                        idx.reset();
                        drop(idx);
                        prepare_from_scratch(d, page);
                        continue 'again;
                    }
                }
            }
        }
        break;
    }
    {
        let mut idx = lock(d);
        idx.ready.insert(page);
        idx.generation += 1;
    }
    save(d);
}

/// After the index was dropped: the pages' fonts noted again.
fn prepare_from_scratch(d: &EditDoc, page: usize) {
    lock(d).prepared.insert(page);
    lock(d).discover(d, page);
    discover_rest(d);
}

/// Whether [`prepare`] is done for page `page`, and the font chain has its bundled faces (the
/// browser's arrive after its first page): until both are, an indexed look may find less than it
/// will.
pub fn ready(d: &EditDoc, page: usize) -> bool {
    lock(d).ready.contains(&page) && super::chain::bundled_ready()
}

/// Counts what changes what an indexed look ([`Search::Indexed`]) finds, the bundled faces'
/// arriving included: a look made again once it changes may find more.
pub fn generation(d: &EditDoc) -> u64 {
    lock(d).generation + u64::from(super::chain::bundled_ready())
}
