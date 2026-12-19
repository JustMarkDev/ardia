use crate::image::{Theme, write_atomic};
use crate::rpc::{self, Params, RpcError, RpcResult, corners_json, round};
use crate::tiles::{DocView, JobSpec, thumbnail};
use crate::{DocState, Engine, check_page};
use reader_core::layers::{LayerId, LayerToggleResult, LayerTreeNode};
use reader_core::outline::{GenerateFrom, LinkTarget, OutlineItem};
use reader_core::{CancelToken, Document, ErrorKind};
use reader_ops::inspect::Inspector;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub fn pages_json(doc: &Document) -> Vec<Value> {
    let sizes = doc.page_sizes();
    let inspector = Inspector::from_document(doc);
    let labels = inspector
        .as_ref()
        .map(|i| i.page_labels().1)
        .unwrap_or_default();
    sizes
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let rotation = inspector.as_ref().and_then(|insp| insp.page_facts(i).ok()).map_or(0, |f| f.rotation);
            let label = labels.get(i).map(|l| l.label.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| (i + 1).to_string());
            json!({ "index": i, "width": round(s.w), "height": round(s.h), "rotation": rotation, "label": label })
        })
        .collect()
}

fn open_error(e: reader_core::Error, password: Option<&str>) -> RpcError {
    if e.kind == ErrorKind::Encrypted {
        return match password {
            Some(p) if !p.is_empty() => RpcError::new(rpc::INVALID_PASSWORD, "INVALID_PASSWORD"),
            _ => RpcError::new(rpc::PASSWORD_REQUIRED, "PASSWORD_REQUIRED"),
        };
    }
    RpcError::from(e)
}

pub fn open_state(
    id: String,
    path: PathBuf,
    password: Option<String>,
    revision: u64,
) -> Result<DocState, RpcError> {
    let doc = Document::open_with_password(&path, password.as_deref())
        .map_err(|e| open_error(e, password.as_deref()))?;
    Ok(DocState {
        id,
        path,
        password,
        base: doc.clone(),
        view: doc,
        edit: None,
        revision,
        saved_mark: 0,
        find: None,
        layers: Vec::new(),
        done: Vec::new(),
        undone: Vec::new(),
    })
}

pub fn open(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let path = PathBuf::from(p.str("path")?);
    let path = std::fs::canonicalize(&path).map_err(|e| {
        RpcError::io(std::io::Error::new(
            e.kind(),
            format!("{}: {e}", path.display()),
        ))
    })?;
    let password = p.opt_str("password").map(str::to_string);
    let state = open_state(engine.new_id(), path, password, 0)?;
    let doc = state.view.clone();
    let info = doc.info();
    let layout = info.page_layout.clone();
    let cover_alone = matches!(layout.as_deref(), Some("TwoPageRight" | "TwoColumnRight"));
    let rtl = info.direction.as_deref() == Some("R2L");
    let repairs: Vec<String> = doc.repairs().iter().map(|r| format!("{r:?}")).collect();
    let has_outline = !doc.outline().is_empty();
    let has_layers = doc
        .layer_snapshot()
        .is_some_and(|snap| !snap.catalog.groups.is_empty());
    let attachments = Inspector::from_document(&doc).map_or(0, |i| i.attachments().len());
    let path_str = state.path.to_string_lossy().into_owned();
    let id = engine.insert(state);
    Ok(json!({
        "docId": id,
        "path": path_str,
        "title": info.title,
        "author": info.author,
        "subject": info.subject,
        "creator": info.creator,
        "producer": info.producer,
        "pdfVersion": info.pdf_version,
        "pageCount": doc.page_count(),
        "encrypted": info.encrypted || doc.is_encrypted(),
        "hasForm": info.has_form,
        "hasForms": info.has_form,
        "hasOutline": has_outline,
        "hasLayers": has_layers,
        "attachments": attachments,
        "coverAlone": cover_alone,
        "rightToLeft": rtl,
        "pageLayout": layout,
        "pages": pages_json(&doc),
        "repairs": repairs,
        "canUndo": false,
        "canRedo": false,
        "dirty": false,
        "revision": 0,
    }))
}

pub fn close(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let id = p.str("docId")?;
    let Some(shared) = engine.remove(id) else {
        return Err(RpcError::new(
            rpc::UNKNOWN_DOCUMENT,
            format!("no open document `{id}`"),
        ));
    };
    let st = shared.lock().unwrap();
    if let Some(c) = &st.find {
        c.cancel();
    }
    engine.tiler.forget(id, &[st.view.id(), st.base.id()]);
    drop(st);
    let prefix = format!("{id}-");
    if let Ok(entries) = std::fs::read_dir(&engine.cache_dir) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(json!({ "ok": true }))
}

pub fn render_tiles(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (id, doc, revision) = engine.view(p)?;
    let generation = p.get("generation").and_then(Value::as_u64).unwrap_or(0);
    let jobs = p
        .first(&["jobs", "tiles"])
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::params("`jobs` must be an array"))?;
    let theme = p.opt_str("theme");
    let mut specs = Vec::with_capacity(jobs.len());
    for j in jobs {
        let jp = Params(j);
        let page = jp.usize("page")?;
        check_page(&doc, page)?;
        let scale = match (jp.opt_f64("scale"), jp.opt_f64("scaleQ")) {
            (Some(scale), _) => scale,
            (None, Some(q)) => q / 256.0,
            (None, None) => return Err(RpcError::params("`scale` or `scaleQ` must be a number")),
        };
        specs.push(JobSpec {
            page,
            scale: scale as f32,
            col: jp.opt_usize("col").unwrap_or(0) as u32,
            row: jp.opt_usize("row").unwrap_or(0) as u32,
            preview: jp.bool("preview"),
            theme: Theme::parse(jp.opt_str("theme").or(theme)).map_err(RpcError::params)?,
            key: jp.opt_str("key").map(str::to_string),
        });
    }
    let queued = engine
        .tiler
        .submit(
            DocView {
                doc_id: &id,
                doc: &doc,
                revision,
            },
            generation,
            specs,
        )
        .map_err(RpcError::params)?;
    Ok(json!({ "queued": queued }))
}

pub fn render_thumbnail(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (id, doc, revision) = engine.view(p)?;
    let page = p.usize("page")?;
    check_page(&doc, page)?;
    let max_px = p
        .first(&["maxPx", "width"])
        .and_then(Value::as_u64)
        .unwrap_or(256)
        .clamp(16, 4096) as u32;
    let theme = Theme::parse(p.opt_str("theme")).map_err(RpcError::params)?;
    thumbnail(
        &engine.tiler,
        DocView {
            doc_id: &id,
            doc: &doc,
            revision,
        },
        page,
        max_px,
        theme,
    )
}

fn outline_json(items: &[OutlineItem]) -> Vec<Value> {
    items
        .iter()
        .map(|it| {
            let (page, top) = match (&it.page, &it.action) {
                (Some(p), _) => (Some(*p), it.top),
                (None, Some(LinkTarget::Page { page, top })) => (Some(*page), *top),
                _ => (None, None),
            };
            json!({ "title": it.title, "page": page, "top": top, "open": it.open, "children": outline_json(&it.children) })
        })
        .collect()
}

pub fn outline(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    if p.bool("generate") {
        let generated = doc.generate_outline(GenerateFrom::Auto, &CancelToken::new())?;
        return Ok(
            json!({ "items": outline_json(&generated.items), "generated": true, "source": format!("{:?}", generated.source).to_lowercase() }),
        );
    }
    Ok(json!({ "items": outline_json(&doc.outline()), "generated": false }))
}

pub fn links(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let page = p.usize("page")?;
    check_page(&doc, page)?;
    let links: Vec<Value> = doc
        .links(page)
        .iter()
        .map(|l| match &l.target {
            LinkTarget::Page { page, top } => json!({ "rect": corners_json(l.rect), "kind": "page", "page": page, "top": top }),
            LinkTarget::Uri(uri) => json!({ "rect": corners_json(l.rect), "kind": "uri", "uri": uri }),
            other => json!({ "rect": corners_json(l.rect), "kind": "other", "action": action_name(other) }),
        })
        .collect();
    Ok(json!({ "links": links }))
}

fn action_name(t: &LinkTarget) -> &'static str {
    match t {
        LinkTarget::Page { .. } => "page",
        LinkTarget::Uri(_) => "uri",
        LinkTarget::GoToR { .. } => "remote",
        LinkTarget::Named(_) => "named",
        LinkTarget::Media(_) => "media",
        LinkTarget::SetOcgState(_) => "layers",
        LinkTarget::JavaScript(_) => "javascript",
        LinkTarget::SubmitForm { .. } => "submit",
        LinkTarget::Launch { .. } => "launch",
        _ => "other",
    }
}

pub fn annots(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let pages: Vec<usize> = match p.opt_usize("page") {
        Some(page) => {
            check_page(&doc, page)?;
            vec![page]
        }
        None => (0..doc.page_count()).collect(),
    };
    let mut out = Vec::new();
    for page in pages {
        for a in doc.annots(page).iter() {
            let mut v = json!({
                "id": format!("{page}:{}", a.index),
                "index": a.index,
                "page": page,
                "subtype": a.subtype,
                "kind": a.subtype.to_lowercase(),
                "rect": corners_json(a.rect),
                "contents": a.contents.clone().unwrap_or_default(),
                "author": a.author.clone().unwrap_or_default(),
            });
            if let Some(c) = a.color {
                v["color"] = json!([round(c[0]), round(c[1]), round(c[2]), 1.0]);
            }
            if !a.lines.is_empty() {
                v["lines"] = Value::Array(a.lines.iter().map(|r| corners_json(*r)).collect());
            }
            out.push(v);
        }
    }
    Ok(json!({ "annots": out }))
}

fn walk_order(
    nodes: &[LayerTreeNode],
    depth: usize,
    out: &mut HashMap<LayerId, usize>,
    order: &mut Vec<LayerId>,
) {
    for n in nodes {
        match n {
            LayerTreeNode::Group { id, children } => {
                if let std::collections::hash_map::Entry::Vacant(slot) = out.entry(*id) {
                    slot.insert(depth);
                    order.push(*id);
                }
                walk_order(children, depth + 1, out, order);
            }
            LayerTreeNode::Label { children, .. } => walk_order(children, depth + 1, out, order),
        }
    }
}

pub fn layers(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let Some(snap) = doc.layer_snapshot() else {
        return Ok(json!({ "layers": [], "layerGen": doc.layer_generation() }));
    };
    let mut depths = HashMap::new();
    let mut order = Vec::new();
    walk_order(&snap.catalog.order, 0, &mut depths, &mut order);
    for g in &snap.catalog.groups {
        if let std::collections::hash_map::Entry::Vacant(slot) = depths.entry(g.id) {
            slot.insert(0);
            order.push(g.id);
        }
    }
    let names: HashMap<LayerId, (&str, bool)> = snap
        .catalog
        .groups
        .iter()
        .map(|g| (g.id, (g.name.as_str(), g.locked)))
        .collect();
    let layers: Vec<Value> = order
        .iter()
        .filter_map(|id| {
            let (name, locked) = names.get(id)?;
            Some(json!({ "id": id.to_u64(), "name": name, "visible": snap.is_visible(*id), "depth": depths.get(id).copied().unwrap_or(0), "locked": locked }))
        })
        .collect();
    Ok(json!({ "layers": layers, "layerGen": snap.generation }))
}

pub fn set_layer(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    let raw = p
        .get("id")
        .and_then(rpc::index_of)
        .ok_or_else(|| RpcError::params("`id` must be a layer id"))?;
    let id = LayerId::new((raw >> 16) as u32, (raw & 0xffff) as u16);
    let visible = p
        .get("visible")
        .and_then(Value::as_bool)
        .ok_or_else(|| RpcError::params("`visible` must be a boolean"))?;
    let mut st = shared.lock().unwrap();
    let result = st.view.set_layer_visible(id, visible);
    if matches!(
        result,
        LayerToggleResult::Changed { .. } | LayerToggleResult::Unchanged
    ) {
        st.layers.retain(|(other, _)| *other != id);
        st.layers.push((id, visible));
    }
    match result {
        LayerToggleResult::Changed { generation } => {
            Ok(json!({ "layerGen": generation, "changed": true }))
        }
        LayerToggleResult::Unchanged => {
            Ok(json!({ "layerGen": st.view.layer_generation(), "changed": false }))
        }
        LayerToggleResult::Locked => Err(RpcError::new(rpc::UNSUPPORTED, "the layer is locked")),
        LayerToggleResult::NotFound => Err(RpcError::params(format!("no layer {raw}"))),
    }
}

fn inspector(doc: &Document) -> Result<Inspector, RpcError> {
    Inspector::from_document(doc)
        .ok_or_else(|| RpcError::new(rpc::UNSUPPORTED, "the document can't be inspected"))
}

pub fn attachments(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let list: Vec<Value> = inspector(&doc)?
        .attachments()
        .into_iter()
        .map(|a| json!({ "index": a.index.saturating_sub(1), "name": a.filename, "mime": a.mime, "size": a.size.unwrap_or(0), "description": a.description }))
        .collect();
    Ok(json!({ "attachments": list }))
}

pub fn save_attachment(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let inspect = inspector(&doc)?;
    let index = match (p.get("index").and_then(rpc::index_of), p.opt_str("name")) {
        (Some(index), _) => index as usize,
        (None, Some(name)) => inspect
            .attachments()
            .into_iter()
            .find(|a| a.filename == name)
            .map(|a| a.index.saturating_sub(1))
            .ok_or_else(|| RpcError::params(format!("no attachment named `{name}`")))?,
        (None, None) => return Err(RpcError::params("`index` or `name` is required")),
    };
    let dest = PathBuf::from(
        p.first(&["destPath", "path"])
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::params("`destPath` must be a string"))?,
    );
    let bytes = inspect.attachment_bytes(index + 1)?;
    write_atomic(&dest, &bytes)?;
    Ok(json!({ "ok": true, "path": dest.to_string_lossy(), "bytes": bytes.len() }))
}

fn value_string(v: &Option<Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| x.to_string())
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(other) => other.to_string(),
    }
}

pub fn forms(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let form = inspector(&doc)?.form();
    let mut fields = Vec::new();
    for f in &form.fields {
        let value = value_string(&f.value);
        let options: Vec<String> = if f.choices.is_empty() {
            f.options.clone()
        } else {
            f.choices.iter().map(|c| c.display.clone()).collect()
        };
        for w in &f.widgets {
            let Some(page) = w.page else { continue };
            let mut v = json!({
                "name": f.name,
                "page": page.saturating_sub(1),
                "kind": f.kind,
                "rect": corners_json(w.rect),
                "value": value,
                "readOnly": f.read_only || w.read_only,
                "required": f.required,
            });
            if !options.is_empty() {
                v["options"] = json!(options);
            }
            if let Some(on) = &w.on_state {
                v["onState"] = json!(on);
            }
            if let Some(label) = &f.label {
                v["label"] = json!(label);
            }
            fields.push(v);
        }
    }
    Ok(json!({ "fields": fields, "xfa": form.xfa }))
}
