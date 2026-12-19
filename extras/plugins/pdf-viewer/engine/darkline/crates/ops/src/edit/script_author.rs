//! Authoring a document's JavaScript: named document scripts (`/Names /JavaScript`), page open
//! and close scripts (`/AA /O`, `/AA /C`), a field's or button's scripts (`/AA` and `/A`) and the
//! form's calculation order (`/AcroForm /CO`). Nothing here runs a script.
//!
//! A script is stored as a JavaScript action with its source as a text string: ASCII stays bytes,
//! anything else is UTF-16BE with a BOM, and the reader decodes both the same way
//! (`decode_js_bytes`), so a non-ASCII script round-trips exactly. Name-tree entries are sorted by
//! key bytes (ISO 32000-1 7.9.6) and only the `JavaScript` child of `/Catalog /Names` is touched:
//! `/Dests`, `/EmbeddedFiles` and the rest stay as they were.

use super::forms;
use super::{EditDoc, catalog_of, put_sub, sub_dict};
use crate::pdf::names;
use crate::pdf::obj::{Dict, Obj, Ref};
use crate::util::{decode_text_raw, encode_text, invalid};
use reader_core::Result;
use std::str::FromStr;

/// A page's additional-action trigger: open (`/O`) or close (`/C`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageScriptEvent {
    Open,
    Close,
}

impl PageScriptEvent {
    /// The `/AA` key a page carries this trigger under.
    pub fn key(self) -> &'static [u8] {
        match self {
            PageScriptEvent::Open => b"O",
            PageScriptEvent::Close => b"C",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            PageScriptEvent::Open => "open",
            PageScriptEvent::Close => "close",
        }
    }
}

impl FromStr for PageScriptEvent {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "open" | "o" => Ok(PageScriptEvent::Open),
            "close" | "c" => Ok(PageScriptEvent::Close),
            other => Err(format!("no page script event {other:?}: open or close")),
        }
    }
}

/// A field's or widget's additional-action trigger. The field-level ones are `/K`, `/F`, `/V`
/// and `/C`; the rest live on the widget, and `Action` is the widget's `/A`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldScriptEvent {
    Keystroke,
    Format,
    Validate,
    Calculate,
    MouseUp,
    MouseDown,
    Enter,
    Exit,
    Focus,
    Blur,
    Action,
}

impl FieldScriptEvent {
    /// The `/AA` key this event is written under (unused for `Action`, which is `/A`).
    pub fn key(self) -> &'static [u8] {
        match self {
            FieldScriptEvent::Keystroke => b"K",
            FieldScriptEvent::Format => b"F",
            FieldScriptEvent::Validate => b"V",
            FieldScriptEvent::Calculate => b"C",
            FieldScriptEvent::MouseUp => b"U",
            FieldScriptEvent::MouseDown => b"D",
            FieldScriptEvent::Enter => b"E",
            FieldScriptEvent::Exit => b"X",
            FieldScriptEvent::Focus => b"Fo",
            FieldScriptEvent::Blur => b"Bl",
            FieldScriptEvent::Action => b"A",
        }
    }

    /// Whether the trigger belongs on the field's own dictionary (rather than each widget's).
    pub fn is_field_level(self) -> bool {
        matches!(self, FieldScriptEvent::Keystroke | FieldScriptEvent::Format | FieldScriptEvent::Validate | FieldScriptEvent::Calculate)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FieldScriptEvent::Keystroke => "keystroke",
            FieldScriptEvent::Format => "format",
            FieldScriptEvent::Validate => "validate",
            FieldScriptEvent::Calculate => "calculate",
            FieldScriptEvent::MouseUp => "mouse_up",
            FieldScriptEvent::MouseDown => "mouse_down",
            FieldScriptEvent::Enter => "enter",
            FieldScriptEvent::Exit => "exit",
            FieldScriptEvent::Focus => "focus",
            FieldScriptEvent::Blur => "blur",
            FieldScriptEvent::Action => "action",
        }
    }
}

impl FromStr for FieldScriptEvent {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "keystroke" | "k" => Ok(FieldScriptEvent::Keystroke),
            "format" | "f" => Ok(FieldScriptEvent::Format),
            "validate" | "v" => Ok(FieldScriptEvent::Validate),
            "calculate" | "c" => Ok(FieldScriptEvent::Calculate),
            "mouse-up" | "mouse_up" | "mouseup" | "u" => Ok(FieldScriptEvent::MouseUp),
            "mouse-down" | "mouse_down" | "mousedown" | "d" => Ok(FieldScriptEvent::MouseDown),
            "enter" | "e" => Ok(FieldScriptEvent::Enter),
            "exit" | "x" => Ok(FieldScriptEvent::Exit),
            "focus" | "fo" => Ok(FieldScriptEvent::Focus),
            "blur" | "bl" => Ok(FieldScriptEvent::Blur),
            "action" | "a" => Ok(FieldScriptEvent::Action),
            other => Err(format!("no field script event {other:?}: keystroke, format, validate, calculate, mouse-up, mouse-down, enter, exit, focus, blur or action")),
        }
    }
}

/// An indirect JavaScript action holding `code` as a text string.
pub fn js_action(d: &mut EditDoc, code: &str) -> Ref {
    let mut action = Dict::new();
    action.set("Type", Obj::name(b"Action"));
    action.set("S", Obj::name(b"JavaScript"));
    action.set("JS", Obj::Str(encode_text(code)));
    d.add(Obj::Dict(action))
}

/// The `(key, value)` entries of `/Catalog /Names /JavaScript`, through an edit's overlay so an
/// existing multi-node tree is read whole. Keys stay as stored (a caller compares decoded text).
fn doc_script_entries(d: &EditDoc, cat: &Dict) -> Vec<(Vec<u8>, Obj)> {
    let Some(tree) = d.dget(cat, b"Names").and_then(|n| n.as_dict().cloned()).and_then(|n| n.get(b"JavaScript").cloned()) else { return Vec::new() };
    names::walk_edit(d, &tree)
}

/// Write the `/JavaScript` child of `/Catalog /Names` as one sorted leaf, leaving the other
/// children alone; no entries removes the child (and `/Names` when nothing else is left).
fn put_doc_script_entries(d: &mut EditDoc, cat: &mut Dict, mut entries: Vec<(Vec<u8>, Obj)>) {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let (names_ref, mut names) = sub_dict(d, cat, b"Names");
    if entries.is_empty() {
        names.remove(b"JavaScript");
        if names.0.is_empty() {
            cat.remove(b"Names");
        } else {
            put_sub(d, cat, b"Names", names_ref, names);
        }
        return;
    }
    let pairs: Vec<Obj> = entries.into_iter().flat_map(|(k, v)| [Obj::Str(k), v]).collect();
    let mut leaf = Dict::new();
    leaf.set("Names", Obj::Array(pairs));
    names.set("JavaScript", Obj::Dict(leaf));
    put_sub(d, cat, b"Names", names_ref, names);
}

/// Add or replace the document script called `name`.
pub fn set_doc_script(d: &mut EditDoc, name: &str, code: &str) -> Result<()> {
    if name.is_empty() {
        return Err(invalid("a document script needs a name"));
    }
    if code.is_empty() {
        return Err(invalid("a document script needs code"));
    }
    let (root, mut cat) = catalog_of(d)?;
    let mut entries = doc_script_entries(d, &cat);
    let key = encode_text(name);
    // Replace an entry by its decoded name (its stored encoding may differ) and don't keep a
    // second entry with the same key.
    entries.retain(|(k, _)| k != &key && decode_text_raw(k) != name);
    let action = js_action(d, code);
    entries.push((key, Obj::Ref(action)));
    put_doc_script_entries(d, &mut cat, entries);
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Remove the document script called `name`; an unknown name is an error, not a no-op.
pub fn remove_doc_script(d: &mut EditDoc, name: &str) -> Result<bool> {
    let (root, mut cat) = catalog_of(d)?;
    let mut entries = doc_script_entries(d, &cat);
    let before = entries.len();
    entries.retain(|(k, _)| decode_text_raw(k) != name);
    if entries.len() == before {
        return Err(invalid(format!("no document script named {name:?}")));
    }
    put_doc_script_entries(d, &mut cat, entries);
    d.set(root, Obj::Dict(cat));
    Ok(true)
}

/// Set (`Some`) or remove (`None`) a page's open or close script, keeping its other `/AA` entry.
pub fn set_page_script(d: &mut EditDoc, page: usize, event: PageScriptEvent, code: Option<&str>) -> Result<()> {
    if code.is_some_and(str::is_empty) {
        return Err(invalid("a page script needs code (pass None to remove it)"));
    }
    if page >= d.page_count() {
        return Err(invalid(format!("page {} isn't in the document ({} pages)", page + 1, d.page_count())));
    }
    d.relax(page);
    let pr = d.page(page)?;
    let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
    set_aa_entry(d, &mut pd, event.key(), code);
    d.set(pr, Obj::Dict(pd));
    Ok(())
}

/// Set (`Some`) or remove (`None`) a field's or button's script. Field-level events (`/K`,
/// `/F`, `/V`, `/C`) go on the field dictionary; a widget's `/AA` entry or its `/A` goes on
/// every widget the field has.
pub fn set_field_script(d: &mut EditDoc, field_name: &str, event: FieldScriptEvent, code: Option<&str>) -> Result<()> {
    if code.is_some_and(str::is_empty) {
        return Err(invalid("a field script needs code (pass None to remove it)"));
    }
    let all = forms::fields(d);
    let f = all.iter().find(|f| f.name == field_name).ok_or_else(|| invalid(format!("no form field named {field_name:?}")))?;
    if event.is_field_level() {
        let mut fd = d.get_dict(f.field).ok_or_else(|| invalid("field object missing"))?;
        set_aa_entry(d, &mut fd, event.key(), code);
        d.set(f.field, Obj::Dict(fd));
        return Ok(());
    }
    if f.widgets.is_empty() {
        return Err(invalid(format!("{field_name} has no widget to carry the script")));
    }
    for w in &f.widgets {
        let mut wd = d.get_dict(w.annot).ok_or_else(|| invalid("widget object missing"))?;
        if event == FieldScriptEvent::Action {
            match code {
                Some(code) => wd.set("A", Obj::Ref(js_action(d, code))),
                None => {
                    wd.remove(b"A");
                }
            }
        } else {
            set_aa_entry(d, &mut wd, event.key(), code);
        }
        d.set(w.annot, Obj::Dict(wd));
    }
    Ok(())
}

/// Set the form's calculation order (`/AcroForm /CO`) to these field names, deduplicated in the
/// order given; an empty list removes it. Each name must be a field of the document.
pub fn set_calculation_order(d: &mut EditDoc, field_names: &[String]) -> Result<()> {
    let all = forms::fields(d);
    let mut seen = std::collections::HashSet::new();
    let mut refs = Vec::new();
    for name in field_names {
        let f = all.iter().find(|f| &f.name == name).ok_or_else(|| invalid(format!("no form field named {name:?}")))?;
        if seen.insert(f.field) {
            refs.push(Obj::Ref(f.field));
        }
    }
    let (root, mut cat) = catalog_of(d)?;
    let Some(af_obj) = cat.get(b"AcroForm").cloned() else {
        // No form means no fields, so a non-empty list failed above; clearing nothing is a no-op.
        return Ok(());
    };
    let af_ref = match &af_obj {
        Obj::Ref(r) => Some(*r),
        _ => None,
    };
    let mut af = d.resolve(&af_obj).as_dict().cloned().unwrap_or_default();
    if refs.is_empty() {
        af.remove(b"CO");
    } else {
        af.set("CO", Obj::Array(refs));
    }
    match af_ref {
        Some(r) => d.set(r, Obj::Dict(af)),
        None => cat.set("AcroForm", Obj::Dict(af)),
    }
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Set (`Some`) or remove (`None`) one `/AA` key on `owner`, keeping the dictionary's other
/// entries and its indirect identity; an empty `/AA` goes.
fn set_aa_entry(d: &mut EditDoc, owner: &mut Dict, key: &[u8], code: Option<&str>) {
    let (aa_ref, mut aa) = sub_dict(d, owner, b"AA");
    match code {
        Some(code) => {
            aa.set(key, Obj::Ref(js_action(d, code)));
            put_sub(d, owner, b"AA", aa_ref, aa);
        }
        None => {
            if aa.remove(key).is_none() {
                return;
            }
            if aa.0.is_empty() {
                owner.remove(b"AA");
            } else {
                put_sub(d, owner, b"AA", aa_ref, aa);
            }
        }
    }
}
