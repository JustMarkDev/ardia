//! Optional content groups (layers): add, change, remove and order them, and put a page's content
//! or an annotation in one (ISO 32000-1 8.11).
//!
//! A document's layers live in `/Catalog /OCProperties`: `/OCGs` lists every group, and `/D` is
//! the default configuration (`/BaseState`, `/ON`, `/OFF`, `/Locked`, `/Order`). The renderer
//! reads `/OFF` only through `/D`, so every change here writes it: without it a hidden layer is
//! drawn as if it were shown. Content is marked `/OCname BDC ... EMC` with the name in the page's
//! `/Resources /Properties`, where the value must be an indirect reference to the group.

use super::{catalog_of, put_sub, sub_dict};
use crate::pdf::{Dict, EditDoc, Obj, Ref};
use crate::util::{decode_text, encode_text, invalid};
use reader_core::Result;

/// A new layer.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LayerSpec {
    pub name: String,
    /// Shown when the document opens.
    pub visible: bool,
    /// The user can't turn it off.
    pub locked: bool,
    /// `/Usage /Print /PrintState`: shown when printing, or never; `None` leaves it to the viewer.
    pub print: Option<bool>,
    /// `/Usage /Export /ExportState`.
    pub export: Option<bool>,
    /// `View`, `Design` or both.
    pub intent: Vec<String>,
}

impl Default for LayerSpec {
    fn default() -> Self {
        Self { name: String::new(), visible: true, locked: false, print: None, export: None, intent: vec!["View".into()] }
    }
}

/// A change to a layer: `None` leaves a field as it is, and `Some(None)` clears a usage state.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct LayerPatch {
    pub name: Option<String>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub print: Option<Option<bool>>,
    pub export: Option<Option<bool>>,
}

fn ocg_dict(spec: &LayerSpec) -> Dict {
    let mut g = Dict::new();
    g.set("Type", Obj::name(b"OCG"));
    g.set("Name", Obj::Str(encode_text(&spec.name)));
    let intent: Vec<String> = if spec.intent.is_empty() { vec!["View".into()] } else { spec.intent.clone() };
    if intent.len() == 1 {
        g.set("Intent", Obj::name(intent[0].as_bytes()));
    } else {
        g.set("Intent", Obj::Array(intent.iter().map(|i| Obj::name(i.as_bytes())).collect()));
    }
    let mut usage = Dict::new();
    if let Some(p) = spec.print {
        let mut u = Dict::new();
        u.set("PrintState", Obj::name(if p { b"ON" } else { b"OFF" }));
        usage.set("Print", Obj::Dict(u));
    }
    if let Some(e) = spec.export {
        let mut u = Dict::new();
        u.set("ExportState", Obj::name(if e { b"ON" } else { b"OFF" }));
        usage.set("Export", Obj::Dict(u));
    }
    if !usage.0.is_empty() {
        g.set("Usage", Obj::Dict(usage));
    }
    g
}

fn array(d: &EditDoc, dict: &Dict, key: &[u8]) -> Vec<Obj> {
    d.dget(dict, key).and_then(|o| o.as_array().cloned()).unwrap_or_default()
}

fn has(v: &[Obj], r: Ref) -> bool {
    v.iter().any(|o| o.as_ref() == Some(r))
}

fn add(v: &mut Vec<Obj>, r: Ref) {
    if !has(v, r) {
        v.push(Obj::Ref(r));
    }
}

fn remove(v: &mut Vec<Obj>, r: Ref) -> bool {
    let before = v.len();
    v.retain(|o| o.as_ref() != Some(r));
    before != v.len()
}

/// Remove a group from an order array, whose entries may be nested arrays of groups.
fn remove_deep(v: &mut Vec<Obj>, r: Ref) {
    v.retain_mut(|o| match o {
        Obj::Ref(x) => *x != r,
        Obj::Array(inner) => {
            remove_deep(inner, r);
            !inner.is_empty()
        }
        _ => true,
    });
}

fn refs_of(d: &EditDoc, dict: &Dict, key: &[u8]) -> Vec<Ref> {
    array(d, dict, key).iter().filter_map(|o| o.as_ref()).collect()
}

/// The default configuration of a document (made when it has none).
fn config(d: &EditDoc, ocp: &Dict) -> (Option<Ref>, Dict) {
    let (r, mut dd) = sub_dict(d, ocp, b"D");
    if !dd.has(b"BaseState") {
        dd.set("BaseState", Obj::name(b"ON"));
    }
    (r, dd)
}

fn set_visible(d: &EditDoc, dd: &mut Dict, r: Ref, visible: bool) {
    let mut on = array(d, dd, b"ON");
    let mut off = array(d, dd, b"OFF");
    // With BaseState ON everything not in /OFF is shown, so a shown group needs no /ON entry.
    let base_on = dd.name(b"BaseState").is_none_or(|n| n == b"ON");
    if visible {
        remove(&mut off, r);
        if base_on {
            remove(&mut on, r);
        } else {
            add(&mut on, r);
        }
    } else {
        remove(&mut on, r);
        add(&mut off, r);
    }
    dd.set("ON", Obj::Array(on));
    dd.set("OFF", Obj::Array(off));
}

/// The layer named by its object id (`"12 0"`) or its exact name.
pub fn find_layer(d: &EditDoc, id_or_name: &str) -> Result<Ref> {
    let (_, cat) = catalog_of(d)?;
    let ocp = d.dget(&cat, b"OCProperties").and_then(|o| o.as_dict().cloned()).ok_or_else(|| invalid("the document has no layers"))?;
    for o in array(d, &ocp, b"OCGs") {
        let Some(r) = o.as_ref() else { continue };
        if format!("{} {}", r.num, r.gn) == id_or_name {
            return Ok(r);
        }
        if let Some(g) = d.get_dict(r)
            && let Some(Obj::Str(name)) = g.get(b"Name")
            && decode_text(name) == id_or_name
        {
            return Ok(r);
        }
    }
    Err(invalid(format!("no layer `{id_or_name}`: give its id (\"12 0\") or its exact name")))
}

/// Add a layer, shown (or hidden) in the document's default configuration. Returns its object.
pub fn add_layer(d: &mut EditDoc, spec: &LayerSpec) -> Result<Ref> {
    if spec.name.trim().is_empty() {
        return Err(invalid("a layer needs a name"));
    }
    let (root, mut cat) = catalog_of(d)?;
    let (ocp_ref, mut ocp) = sub_dict(d, &cat, b"OCProperties");
    let ocg = d.add(Obj::Dict(ocg_dict(spec)));
    let mut ocgs = array(d, &ocp, b"OCGs");
    add(&mut ocgs, ocg);
    ocp.set("OCGs", Obj::Array(ocgs));
    let (d_ref, mut dd) = config(d, &ocp);
    set_visible(d, &mut dd, ocg, spec.visible);
    if spec.locked {
        let mut locked = array(d, &dd, b"Locked");
        add(&mut locked, ocg);
        dd.set("Locked", Obj::Array(locked));
    }
    let mut order = array(d, &dd, b"Order");
    add(&mut order, ocg);
    dd.set("Order", Obj::Array(order));
    put_sub(d, &mut ocp, b"D", d_ref, dd);
    put_sub(d, &mut cat, b"OCProperties", ocp_ref, ocp);
    d.set(root, Obj::Dict(cat));
    Ok(ocg)
}

fn set_usage(d: &mut EditDoc, g: &mut Dict, key: &[u8], state: Option<bool>) {
    let (u_ref, mut usage) = sub_dict(d, g, b"Usage");
    let (s_ref, mut part) = sub_dict(d, &usage, key);
    let state_key: &[u8] = if key == b"Print" { b"PrintState" } else { b"ExportState" };
    match state {
        Some(v) => part.set(state_key, Obj::name(if v { b"ON" } else { b"OFF" })),
        None => {
            part.remove(state_key);
        }
    }
    if part.0.is_empty() {
        usage.remove(key);
    } else {
        put_sub(d, &mut usage, key, s_ref, part);
    }
    if usage.0.is_empty() {
        g.remove(b"Usage");
    } else {
        put_sub(d, g, b"Usage", u_ref, usage);
    }
}

/// Change a layer's name, visibility, lock or print/export state.
pub fn edit_layer(d: &mut EditDoc, id_or_name: &str, patch: &LayerPatch) -> Result<()> {
    let ocg = find_layer(d, id_or_name)?;
    let (root, mut cat) = catalog_of(d)?;
    let (ocp_ref, mut ocp) = sub_dict(d, &cat, b"OCProperties");
    let (d_ref, mut dd) = config(d, &ocp);
    let mut g = d.get_dict(ocg).ok_or_else(|| invalid("the layer's object is missing"))?;
    if let Some(name) = &patch.name {
        if name.trim().is_empty() {
            return Err(invalid("a layer needs a name"));
        }
        g.set("Name", Obj::Str(encode_text(name)));
    }
    if let Some(v) = patch.print {
        set_usage(d, &mut g, b"Print", v);
    }
    if let Some(v) = patch.export {
        set_usage(d, &mut g, b"Export", v);
    }
    if let Some(visible) = patch.visible {
        set_visible(d, &mut dd, ocg, visible);
    }
    if let Some(locked) = patch.locked {
        let mut locked_list = array(d, &dd, b"Locked");
        if locked {
            add(&mut locked_list, ocg);
        } else {
            remove(&mut locked_list, ocg);
        }
        dd.set("Locked", Obj::Array(locked_list));
    }
    d.set(ocg, Obj::Dict(g));
    put_sub(d, &mut ocp, b"D", d_ref, dd);
    put_sub(d, &mut cat, b"OCProperties", ocp_ref, ocp);
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Remove a layer from the document's lists. Content and annotations still marked with it are
/// drawn as if it were never hidden: their groups are gone from /OCGs, so nothing turns them off.
pub fn delete_layer(d: &mut EditDoc, id_or_name: &str) -> Result<()> {
    let ocg = find_layer(d, id_or_name)?;
    let (root, mut cat) = catalog_of(d)?;
    let (ocp_ref, mut ocp) = sub_dict(d, &cat, b"OCProperties");
    let mut ocgs = array(d, &ocp, b"OCGs");
    if !remove(&mut ocgs, ocg) {
        return Err(invalid(format!("no layer `{id_or_name}`")));
    }
    ocp.set("OCGs", Obj::Array(ocgs));
    let (d_ref, mut dd) = config(d, &ocp);
    for key in [b"ON".as_slice(), b"OFF", b"Locked"] {
        let mut v = array(d, &dd, key);
        remove(&mut v, ocg);
        dd.set(key, Obj::Array(v));
    }
    let mut order = array(d, &dd, b"Order");
    remove_deep(&mut order, ocg);
    dd.set("Order", Obj::Array(order));
    put_sub(d, &mut ocp, b"D", d_ref, dd);
    put_sub(d, &mut cat, b"OCProperties", ocp_ref, ocp);
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Put the layers in this order in the default configuration; layers not named follow in their
/// present order, so none is lost.
pub fn set_order(d: &mut EditDoc, ids: &[String]) -> Result<()> {
    let (root, mut cat) = catalog_of(d)?;
    let (ocp_ref, mut ocp) = sub_dict(d, &cat, b"OCProperties");
    let (d_ref, mut dd) = config(d, &ocp);
    let mut order: Vec<Ref> = Vec::new();
    for id in ids {
        let r = find_layer(d, id)?;
        if !order.contains(&r) {
            order.push(r);
        }
    }
    for r in refs_of(d, &ocp, b"OCGs") {
        if !order.contains(&r) {
            order.push(r);
        }
    }
    dd.set("Order", Obj::Array(order.iter().map(|r| Obj::Ref(*r)).collect()));
    put_sub(d, &mut ocp, b"D", d_ref, dd);
    put_sub(d, &mut cat, b"OCProperties", ocp_ref, ocp);
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Put everything page `page` (0-based) draws in layer `ocg`: its content is marked with the
/// layer and the page's /Resources /Properties gets the name, as an indirect reference (how a
/// renderer finds the group from the marked content).
pub fn assign_content_layer(d: &mut EditDoc, page: usize, ocg: Ref) -> Result<()> {
    let id = d.page(page)?;
    if d.get_dict(ocg).is_none() {
        return Err(invalid("the layer's object is missing"));
    }
    let mut pd = d.get_dict(id).ok_or_else(|| invalid("page object missing"))?;
    let name = super::stamp::add_resource(d, id, &mut pd, b"Properties", "OC", ocg);
    let existing: Vec<Obj> = match pd.get(b"Contents").cloned() {
        Some(r @ Obj::Ref(_)) => match d.resolve(&r) {
            Obj::Array(a) => a,
            _ => vec![r],
        },
        Some(Obj::Array(a)) => a,
        _ => vec![],
    };
    // Two operands: the tag /OC and the name in the page's /Properties (ISO 32000-1 8.11.3.2).
    let begin = super::stamp::new_stream(d, format!("/OC /{name} BDC\n").as_bytes());
    let end = super::stamp::new_stream(d, b"\nEMC\n");
    let mut list = Vec::with_capacity(existing.len() + 2);
    list.push(Obj::Ref(begin));
    list.extend(existing);
    list.push(Obj::Ref(end));
    pd.set("Contents", Obj::Array(list));
    d.set(id, Obj::Dict(pd));
    Ok(())
}

/// Put annotation `annot` on page `page` (0-based) in layer `ocg`, or in none.
pub fn assign_annot_layer(d: &mut EditDoc, page: usize, annot: Ref, ocg: Option<Ref>) -> Result<()> {
    let _ = d.page(page)?;
    if super::annots::place(d, page, annot).is_none() {
        return Err(invalid("that object isn't an annotation of the page"));
    }
    let mut ad = d.get_dict(annot).ok_or_else(|| invalid("the annotation's object is missing"))?;
    match ocg {
        Some(r) => {
            if d.get_dict(r).is_none() {
                return Err(invalid("the layer's object is missing"));
            }
            ad.set("OC", Obj::Ref(r));
        }
        None => {
            ad.remove(b"OC");
        }
    }
    d.set(annot, Obj::Dict(ad));
    Ok(())
}