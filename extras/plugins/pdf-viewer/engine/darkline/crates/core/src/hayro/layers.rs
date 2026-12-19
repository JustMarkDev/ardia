//! `/OCProperties`: a document's optional content (layers), read once when it opens.
//!
//! Only a catalog that names at least one OCG builds anything: a document without
//! `/OCProperties` returns from the first dictionary lookup, and no page, stream or string is
//! read for it.

use crate::hayro::strings::decode_text_string;
use crate::layers::{LayerBaseState, LayerCatalog, LayerId, LayerInfo, LayerListMode, LayerTreeNode};
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::object::dict::keys::{
    AS, BASE_STATE, D, EXPORT_STATE, INTENT, OCGS, OCPROPERTIES, OFF, ON, ORDER, PRINT, PRINT_STATE, USAGE, VIEW, VIEW_STATE,
};
use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfString};
use std::collections::HashSet;
use std::sync::Arc;

/// `/Order` nesting walked at most this deep (a cycle of arrays stops).
const MAX_ORDER_DEPTH: usize = 32;
/// Rows and groups `/Order` may produce, in all (a hostile file stops here).
const MAX_ORDER_NODES: usize = 10_000;

/// The document's layers, or none when it declares no OCG. The fast check is the catalog's own
/// `/OCProperties` lookup: everything below it runs only for a document that has one.
pub(crate) fn parse_layers(pdf: &Pdf) -> Option<Arc<LayerCatalog>> {
    let xref = pdf.xref();
    let catalog = xref.get::<Dict<'_>>(xref.root_id())?;
    let properties = catalog.get::<Dict<'_>>(OCPROPERTIES)?;
    let ocgs = properties.get::<Array<'_>>(OCGS)?;
    ocgs.raw_iter().next()?;
    // `/D` is one configuration dictionary; some writers put the default one first in an array.
    let config = properties.get::<Dict<'_>>(D).or_else(|| properties.get::<Array<'_>>(D).and_then(|configs| configs.iter::<Dict<'_>>().next()));

    let base_state = config
        .as_ref()
        .and_then(|c| c.get::<Name<'_>>(BASE_STATE))
        .map_or(LayerBaseState::On, |name| match name.as_ref() {
            b"OFF" => LayerBaseState::Off,
            b"Unchanged" => LayerBaseState::Unchanged,
            _ => LayerBaseState::On,
        });
    let list_mode = config
        .as_ref()
        .and_then(|c| c.get::<Name<'_>>(b"ListMode"))
        .map_or(LayerListMode::AllPages, |name| match name.as_ref() {
            b"VisiblePages" => LayerListMode::VisiblePages,
            _ => LayerListMode::AllPages,
        });
    let locked: HashSet<LayerId> = config
        .as_ref()
        .and_then(|c| c.get::<Array<'_>>(b"Locked"))
        .map(|list| list.raw_iter().filter_map(|item| item.as_obj_ref()).map(|r| LayerId::from(ObjectIdentifier::from(r))).collect())
        .unwrap_or_default();

    let mut groups: Vec<LayerInfo> = Vec::new();
    let mut seen: HashSet<LayerId> = HashSet::new();
    for item in ocgs.raw_iter() {
        let Some(reference) = item.as_obj_ref() else { continue };
        let id = LayerId::from(ObjectIdentifier::from(reference));
        if !seen.insert(id) {
            continue;
        }
        if let Some(info) = group_info(pdf, id, &locked) {
            groups.push(info);
        }
    }

    // The default state: `Off` starts every group off; `/ON` and `/OFF` then say otherwise, and
    // the `/View` usage applications last (ISO 32000-2 8.11.4.3).
    let mut inactive: HashSet<LayerId> = HashSet::new();
    if base_state == LayerBaseState::Off {
        inactive.extend(groups.iter().map(|g| g.id));
    }
    if let Some(config) = &config {
        apply_state_list(config, ON, &mut inactive, true);
        apply_state_list(config, OFF, &mut inactive, false);
        apply_view_usage(config, &mut inactive);
    }

    // `/Order`: absent lists every OCG flat in `/OCGs` order; present and empty lists nothing.
    let mut nodes = 0usize;
    let order = match config.as_ref().and_then(|c| c.get::<Array<'_>>(ORDER)) {
        Some(order) => parse_level(&order, 0, &mut nodes),
        None => groups.iter().map(|g| LayerTreeNode::Group { id: g.id, children: Vec::new() }).collect(),
    };
    // A group `/Order` names but `/OCGs` doesn't still needs its name and usage, to be shown.
    let mut ordered = Vec::new();
    collect_ids(&order, &mut ordered);
    for id in ordered {
        if seen.insert(id)
            && let Some(info) = group_info(pdf, id, &locked)
        {
            groups.push(info);
        }
    }

    let rb_groups = rb_groups(config.as_ref(), &seen);
    for (index, group) in rb_groups.iter().enumerate() {
        for id in group {
            if let Some(info) = groups.iter_mut().find(|g| g.id == *id)
                && !info.radio_groups.contains(&index)
            {
                info.radio_groups.push(index);
            }
        }
    }
    inactive.retain(|id| seen.contains(id));
    for group in &mut groups {
        group.default_visible = !inactive.contains(&group.id);
    }

    Some(Arc::new(LayerCatalog { groups, order, rb_groups, base_state, list_mode, default_inactive: inactive }))
}

/// One group's name, intents, usage and lock.
fn group_info(pdf: &Pdf, id: LayerId, locked: &HashSet<LayerId>) -> Option<LayerInfo> {
    let dict = pdf.xref().get::<Dict<'_>>(id.to_object_id())?;
    let name = dict.get::<PdfString<'_>>(b"Name").map(|s| decode_text_string(s.as_bytes())).unwrap_or_default();
    let intent = match dict.get::<Object<'_>>(INTENT) {
        Some(Object::Name(n)) => vec![n.as_str().to_string()],
        Some(Object::Array(names)) => names.iter::<Name<'_>>().map(|n| n.as_str().to_string()).collect(),
        _ => vec!["View".to_string()],
    };
    Some(LayerInfo {
        id,
        name,
        default_visible: true,
        locked: locked.contains(&id),
        intent,
        radio_groups: Vec::new(),
        usage_view: usage_state(&dict, VIEW, VIEW_STATE),
        usage_print: usage_state(&dict, PRINT, PRINT_STATE),
        usage_export: usage_state(&dict, b"Export", EXPORT_STATE),
    })
}

/// A group's `/Usage /<section> /<state>`: `Some(true)` for `/ON`, `Some(false)` for `/OFF`.
fn usage_state(dict: &Dict<'_>, section: &[u8], state: &[u8]) -> Option<bool> {
    match dict.get::<Dict<'_>>(USAGE)?.get::<Dict<'_>>(section)?.get::<Name<'_>>(state)?.as_ref() {
        b"ON" => Some(true),
        b"OFF" => Some(false),
        _ => None,
    }
}

/// `/ON` (turn on) or `/OFF` (turn off) each of the OCGs a key lists.
fn apply_state_list(config: &Dict<'_>, key: &[u8], inactive: &mut HashSet<LayerId>, on: bool) {
    let Some(list) = config.get::<Array<'_>>(key) else { return };
    for item in list.raw_iter() {
        let Some(reference) = item.as_obj_ref() else { continue };
        let id = LayerId::from(ObjectIdentifier::from(reference));
        if on {
            inactive.remove(&id);
        } else {
            inactive.insert(id);
        }
    }
}

/// The `/View` usage applications (`/AS`): for each OCG they name, `/Usage /View /ViewState`
/// decides whether it is shown.
fn apply_view_usage(config: &Dict<'_>, inactive: &mut HashSet<LayerId>) {
    let Some(applications) = config.get::<Array<'_>>(AS) else { return };
    for application in applications.iter::<Dict<'_>>() {
        if application.get::<Name<'_>>(b"Event").is_none_or(|event| event.as_ref() != b"View") {
            continue;
        }
        let mentions_view = match application.get::<Object<'_>>(b"Category") {
            Some(Object::Array(categories)) => categories.iter::<Name<'_>>().any(|category| category.as_ref() == b"View"),
            Some(Object::Name(category)) => category.as_ref() == b"View",
            _ => false,
        };
        if !mentions_view {
            continue;
        }
        let Some(ocgs) = application.get::<Array<'_>>(OCGS) else { continue };
        // Read as `Object` so non-dictionary entries still advance in lockstep with `raw_iter`.
        let mut resolved = ocgs.flex_iter();
        for item in ocgs.raw_iter() {
            let ocg = resolved.next::<Object<'_>>();
            let Some(reference) = item.as_obj_ref() else { continue };
            let Some(Object::Dict(ocg)) = ocg else { continue };
            let id = LayerId::from(ObjectIdentifier::from(reference));
            match usage_state(&ocg, VIEW, VIEW_STATE) {
                Some(true) => {
                    inactive.remove(&id);
                }
                Some(false) => {
                    inactive.insert(id);
                }
                None => {}
            }
        }
    }
}

/// `/RBGroups`: each inner array's known OCG references, deduplicated within the group.
fn rb_groups(config: Option<&Dict<'_>>, known: &HashSet<LayerId>) -> Vec<Vec<LayerId>> {
    let Some(list) = config.and_then(|c| c.get::<Array<'_>>(b"RBGroups")) else { return Vec::new() };
    let mut out = Vec::new();
    let mut resolved = list.flex_iter();
    for item in list.raw_iter() {
        let group = match (item, resolved.next::<Object<'_>>()) {
            (MaybeRef::NotRef(Object::Array(group)), _) => Some(group),
            (_, Some(Object::Array(group))) => Some(group),
            _ => None,
        };
        let Some(group) = group else { continue };
        let mut ids = Vec::new();
        let mut within = HashSet::new();
        for member in group.raw_iter() {
            let Some(reference) = member.as_obj_ref() else { continue };
            let id = LayerId::from(ObjectIdentifier::from(reference));
            if known.contains(&id) && within.insert(id) {
                ids.push(id);
            }
        }
        if !ids.is_empty() {
            out.push(ids);
        }
    }
    out
}

/// One `/Order` item as written, with what it resolves to: a reference is an OCG, while a
/// sub-array or string may itself be indirect.
type Item<'a> = (MaybeRef<Object<'a>>, Option<Object<'a>>);

fn items_of<'a>(array: &Array<'a>) -> Vec<Item<'a>> {
    let raw = array.raw_iter();
    let mut flex = array.flex_iter();
    let mut out = Vec::new();
    for item in raw {
        out.push((item, flex.next::<Object<'a>>()));
        if out.len() > MAX_ORDER_NODES {
            break;
        }
    }
    out
}

fn parse_level(array: &Array<'_>, depth: usize, nodes: &mut usize) -> Vec<LayerTreeNode> {
    if depth > MAX_ORDER_DEPTH {
        return Vec::new();
    }
    let items = items_of(array);
    parse_items(&items, depth, nodes, 0)
}

fn parse_items(items: &[Item<'_>], depth: usize, nodes: &mut usize, start: usize) -> Vec<LayerTreeNode> {
    let mut out = Vec::new();
    if depth > MAX_ORDER_DEPTH {
        return out;
    }
    let mut i = start;
    while i < items.len() {
        if *nodes >= MAX_ORDER_NODES {
            break;
        }
        // A reference may name an OCG, or (written indirectly) a sub-array or a label.
        if matches!(&items[i].0, MaybeRef::Ref(_))
            && let Some(Object::Array(sub)) = &items[i].1
        {
            let sub = sub.clone();
            out.extend(sub_array_nodes(&sub, depth, nodes));
            i += 1;
            continue;
        }
        if matches!(&items[i].0, MaybeRef::Ref(_) | MaybeRef::NotRef(Object::String(_)))
            && matches!(&items[i].1, Some(Object::String(_)))
        {
            let Some(title) = string_at(items, i) else { i += 1; continue };
            *nodes += 1;
            if let Some(sub) = array_after(items, i) {
                let children = parse_level(&sub, depth + 1, nodes);
                out.push(LayerTreeNode::Label { title, children });
                i += 2;
            } else {
                out.push(LayerTreeNode::Label { title, children: Vec::new() });
                i += 1;
            }
            continue;
        }
        match &items[i].0 {
            MaybeRef::Ref(reference) => {
                let id = LayerId::from(ObjectIdentifier::from(*reference));
                *nodes += 1;
                // An OCG followed by a sub-array is that group's children (ISO 32000-2 8.11.4.3).
                if let Some(sub) = array_after(items, i) {
                    let children = sub_array_nodes(&sub, depth + 1, nodes);
                    out.push(LayerTreeNode::Group { id, children });
                    i += 2;
                } else {
                    out.push(LayerTreeNode::Group { id, children: Vec::new() });
                    i += 1;
                }
            }
            MaybeRef::NotRef(Object::Array(sub)) => {
                out.extend(sub_array_nodes(sub, depth, nodes));
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// A sub-array's nodes: a label when it starts with a string, else its items as siblings.
fn sub_array_nodes(sub: &Array<'_>, depth: usize, nodes: &mut usize) -> Vec<LayerTreeNode> {
    let sub_items = items_of(sub);
    if let Some(title) = string_at(&sub_items, 0) {
        *nodes += 1;
        let children = parse_items(&sub_items, depth + 1, nodes, 1);
        vec![LayerTreeNode::Label { title, children }]
    } else {
        parse_items(&sub_items, depth + 1, nodes, 0)
    }
}

/// The item at `index + 1`, when it is (or resolves to) an array.
fn array_after<'a>(items: &[Item<'a>], index: usize) -> Option<Array<'a>> {
    match items.get(index + 1)?.1.as_ref()? {
        Object::Array(sub) => Some(sub.clone()),
        _ => None,
    }
}

/// The item at `index` as a PDF text string.
fn string_at(items: &[Item<'_>], index: usize) -> Option<String> {
    let string = match &items.get(index)?.0 {
        MaybeRef::NotRef(Object::String(string)) => Some(string),
        _ => match &items.get(index)?.1 {
            Some(Object::String(string)) => Some(string),
            _ => None,
        },
    }?;
    Some(decode_text_string(string.as_bytes()))
}

/// Every group id a tree names, depth first.
fn collect_ids(nodes: &[LayerTreeNode], out: &mut Vec<LayerId>) {
    for node in nodes {
        match node {
            LayerTreeNode::Group { id, children } => {
                out.push(*id);
                collect_ids(children, out);
            }
            LayerTreeNode::Label { children, .. } => collect_ids(children, out),
        }
    }
}