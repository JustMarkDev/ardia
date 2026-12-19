use crate::info::open_state;
use crate::rpc::{self, Params, RpcError, RpcResult};
use crate::{DocState, Engine};
use reader_ops::edit::annots::{LineEnding, Markup, Shape};
use reader_ops::edit::forms::{Kind, Value as FieldValue};
use reader_ops::edit::{AssembleOptions, EditDoc, Op, SaveMode, SaveOptions};
use reader_ops::inspect::Inspector;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

enum Touched {
    Pages(Vec<usize>),
    All,
}

struct Built {
    op: Op,
    touched: Touched,
    adds_to: Option<usize>,
    annot_id: Option<String>,
}

impl Built {
    fn on(op: Op, page: usize) -> Self {
        Self {
            op,
            touched: Touched::Pages(vec![page]),
            adds_to: None,
            annot_id: None,
        }
    }

    fn adding(op: Op, page: usize) -> Self {
        Self {
            adds_to: Some(page),
            ..Self::on(op, page)
        }
    }
}

fn edit_doc(st: &mut DocState) -> Result<&mut EditDoc, RpcError> {
    if st.edit.is_none() {
        let pdf = st
            .base
            .engine_file()
            .ok_or_else(|| RpcError::new(rpc::UNSUPPORTED, "this document can't be edited"))?;
        let doc = reader_ops::edit::open_engine(pdf, st.password.as_deref(), Some(&st.path))?;
        st.edit = Some(doc);
    }
    Ok(st.edit.as_mut().expect("edit session"))
}

fn refresh(engine: &Engine, st: &mut DocState) -> Result<(), RpcError> {
    let old = st.view.id();
    let edit = st.edit.as_ref().expect("edit session");
    st.view = if edit.has_overlay() {
        st.base.with_overlay(edit.overlay()?)?
    } else {
        st.base.clone()
    };
    st.restore_layers();
    st.revision += 1;
    if let Some(c) = st.find.take() {
        c.cancel();
    }
    if old != st.base.id() {
        engine.tiler.forget_doc(old);
    }
    Ok(())
}

fn all_pages(st: &DocState) -> Vec<usize> {
    (0..st.view.page_count()).collect()
}

fn resolve(st: &DocState, touched: Touched) -> Vec<usize> {
    match touched {
        Touched::Pages(mut pages) => {
            let count = st.view.page_count();
            pages.retain(|&page| page < count);
            pages.sort_unstable();
            pages.dedup();
            pages
        }
        Touched::All => all_pages(st),
    }
}

fn result(st: &DocState, changed: &[usize], annot_id: Option<String>) -> Value {
    let mut out = st.status();
    out["changed"] = json!(changed);
    out["annotId"] = json!(annot_id);
    out
}

fn markup(p: &Params<'_>, shape: Shape, default_color: [f64; 3], default_opacity: f64) -> Markup {
    Markup {
        shape,
        color: p.color("color").unwrap_or(default_color),
        opacity: p
            .opt_f64("opacity")
            .unwrap_or(default_opacity)
            .clamp(0.05, 1.0),
        width: p.opt_f64("width").unwrap_or(1.5).clamp(0.1, 100.0),
        contents: p.opt_str("contents").map(str::to_string),
        author: p.opt_str("author").map(str::to_string),
        ..Markup::default()
    }
}

fn add_markup(page: usize, m: Markup) -> Op {
    let (id, date) = reader_ops::edit::annots::stamp();
    Op::AddMarkup {
        page,
        markup: m,
        id,
        date,
    }
}

fn field_value(kind: &Kind, value: &str) -> FieldValue {
    match kind {
        Kind::Check | Kind::Radio => {
            FieldValue::On((!value.is_empty() && value != "Off").then(|| value.to_string()))
        }
        Kind::Combo { .. } | Kind::List { .. } => FieldValue::Choice(if value.is_empty() {
            Vec::new()
        } else {
            vec![value.to_string()]
        }),
        _ => FieldValue::Text(value.to_string()),
    }
}

fn annot_index(p: &Params<'_>) -> Option<usize> {
    if let Some(index) = p.get("index").and_then(rpc::index_of) {
        return Some(index as usize);
    }
    let id = p.get("id")?;
    if let Some(text) = id.as_str()
        && let Some((_, index)) = text.split_once(':')
    {
        return index.trim().parse().ok();
    }
    rpc::index_of(id).map(|index| index as usize)
}

fn text_of<'a>(p: &Params<'a>) -> Option<&'a str> {
    p.opt_str("contents").or_else(|| p.opt_str("text"))
}

fn size_param(p: &Params<'_>) -> (Option<f64>, Option<f64>) {
    let size = p.get("size");
    let from_size = |key: &str, at: usize| {
        size.and_then(|v| {
            v.get(key)
                .and_then(Value::as_f64)
                .or_else(|| v.get(at).and_then(Value::as_f64))
        })
    };
    (
        p.opt_f64("width").or_else(|| from_size("w", 0)),
        p.opt_f64("height").or_else(|| from_size("h", 1)),
    )
}

fn field_pages(st: &DocState, name: &str) -> Touched {
    let pages: Vec<usize> = Inspector::from_document(&st.view)
        .map(|i| {
            i.form()
                .fields
                .iter()
                .filter(|f| f.name == name)
                .flat_map(|f| f.widgets.iter().filter_map(|w| w.page))
                .map(|page| page.saturating_sub(1))
                .collect()
        })
        .unwrap_or_default();
    if pages.is_empty() {
        Touched::All
    } else {
        Touched::Pages(pages)
    }
}

fn signature_strokes(p: &Params<'_>, rect: [f64; 4]) -> Result<Vec<Vec<[f32; 2]>>, RpcError> {
    let strokes = p.strokes("strokes")?;
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    let normalized = strokes
        .iter()
        .flatten()
        .all(|q| (0.0..=1.0001).contains(&q[0]) && (0.0..=1.0001).contains(&q[1]))
        && w > 2.0
        && h > 2.0;
    let (sx, sy) = if normalized { (w, h) } else { (1.0, 1.0) };
    Ok(strokes
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.into_iter()
                .map(|q| [(q[0] * sx) as f32, (q[1] * sy) as f32])
                .collect()
        })
        .collect())
}

fn edit_note(
    st: &mut DocState,
    p: &Params<'_>,
    page: usize,
    index: usize,
) -> Result<Built, RpcError> {
    let edit = edit_doc(st)?;
    let annot = reader_ops::edit::annots::at(edit, page, index)
        .ok_or_else(|| RpcError::params(format!("page {page} has no annotation {index}")))?;
    let mut m = reader_ops::edit::annots::list(edit, page)?
        .into_iter()
        .find(|a| a.annot == annot)
        .and_then(|a| a.markup)
        .ok_or_else(|| RpcError::new(rpc::UNSUPPORTED, "that annotation can't be edited"))?;
    if let Some(text) = text_of(p) {
        m.contents = Some(text.to_string());
    }
    if let Some(color) = p.color("color") {
        m.color = color;
    }
    let (_, date) = reader_ops::edit::annots::stamp();
    Ok(Built {
        annot_id: Some(format!("{page}:{index}")),
        ..Built::on(
            Op::EditMarkup {
                page,
                annot,
                markup: m,
                date,
            },
            page,
        )
    })
}

fn build_op(st: &mut DocState, op: &Value) -> Result<Built, RpcError> {
    let p = Params(op);
    let kind = p.str("type")?;
    let page_count = st.view.page_count();
    let page = || -> Result<usize, RpcError> {
        let page = p.usize("page")?;
        if page >= page_count {
            return Err(RpcError::new(
                rpc::PAGE_OUT_OF_RANGE,
                format!("page {page} is out of range (the document has {page_count} pages)"),
            ));
        }
        Ok(page)
    };
    Ok(match kind {
        "highlight" => Built::adding(
            add_markup(
                page()?,
                markup(
                    &p,
                    Shape::Highlight(p.rects("rects")?),
                    [1.0, 0.85, 0.0],
                    0.45,
                ),
            ),
            page()?,
        ),
        "underline" => Built::adding(
            add_markup(
                page()?,
                markup(
                    &p,
                    Shape::Underline(p.rects("rects")?),
                    [0.1, 0.45, 0.95],
                    1.0,
                ),
            ),
            page()?,
        ),
        "strikeout" => Built::adding(
            add_markup(
                page()?,
                markup(
                    &p,
                    Shape::StrikeOut(p.rects("rects")?),
                    [0.9, 0.15, 0.15],
                    1.0,
                ),
            ),
            page()?,
        ),
        "squiggly" => Built::adding(
            add_markup(
                page()?,
                markup(
                    &p,
                    Shape::Squiggly(p.rects("rects")?),
                    [0.9, 0.15, 0.15],
                    1.0,
                ),
            ),
            page()?,
        ),
        "note" => {
            let page = page()?;
            if let Some(index) = annot_index(&p) {
                return edit_note(st, &p, page, index);
            }
            let at = match p.get("rect") {
                Some(_) => {
                    let r = p.rect("rect")?;
                    [r[0], r[1]]
                }
                None => p.point("at")?,
            };
            let mut m = markup(&p, Shape::Note(at), [1.0, 0.8, 0.2], 1.0);
            m.contents = Some(
                text_of(&p)
                    .ok_or_else(|| RpcError::params("`contents` must be a string"))?
                    .to_string(),
            );
            Built::adding(add_markup(page, m), page)
        }
        "freetext" => {
            let shape = Shape::FreeText {
                rect: p.rect("rect")?,
                size: p
                    .first(&["fontSize", "size"])
                    .and_then(Value::as_f64)
                    .unwrap_or(12.0)
                    .clamp(2.0, 400.0),
                align: None,
                border_color: None,
                fill_color: None,
                font: None,
            };
            let mut m = markup(&p, shape, [0.0, 0.0, 0.0], 1.0);
            m.contents = Some(
                text_of(&p)
                    .ok_or_else(|| RpcError::params("`text` must be a string"))?
                    .to_string(),
            );
            let page = page()?;
            Built::adding(add_markup(page, m), page)
        }
        "ink" => {
            let strokes = p.strokes("strokes")?;
            if strokes.iter().all(Vec::is_empty) {
                return Err(RpcError::params("`strokes` is empty"));
            }
            let mut m = markup(&p, Shape::Ink(strokes), [0.1, 0.1, 0.1], 1.0);
            m.width = p.opt_f64("width").unwrap_or(2.0).clamp(0.1, 100.0);
            let page = page()?;
            Built::adding(add_markup(page, m), page)
        }
        "shape" => {
            let shape = match p.str("kind")? {
                "rect" => Shape::Square(p.rect("rect")?),
                "circle" => Shape::Circle(p.rect("rect")?),
                "arrow" => Shape::Arrow(p.point("start")?, p.point("end")?),
                "line" => Shape::Line {
                    from: p.point("start")?,
                    to: p.point("end")?,
                    start_end: LineEnding::None,
                    end_end: LineEnding::None,
                },
                other => {
                    return Err(RpcError::params(format!(
                        "unknown shape `{other}` (rect, circle, arrow or line)"
                    )));
                }
            };
            let page = page()?;
            Built::adding(
                add_markup(page, markup(&p, shape, [0.9, 0.15, 0.15], 1.0)),
                page,
            )
        }
        "redact" => {
            let page = page()?;
            let areas = vec![(page, p.rects("rects")?)];
            let edit = edit_doc(st)?;
            let images = reader_ops::edit::redact::images_under(edit, &areas).unwrap_or_default();
            Built::on(
                Op::Redact {
                    areas,
                    images,
                    fill: Some(p.color("color").unwrap_or([0.0, 0.0, 0.0])),
                    terms: Vec::new(),
                    remove_hidden: false,
                },
                page,
            )
        }
        "signature" => {
            let page = page()?;
            let rect = p.rect("rect")?;
            let strokes = match p.get("strokes") {
                Some(_) => signature_strokes(&p, rect)?,
                None => Vec::new(),
            };
            let color = p.color("color").unwrap_or([0.05, 0.1, 0.35]);
            if strokes.is_empty() {
                let text = p
                    .opt_str("text")
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .ok_or_else(|| RpcError::params("a signature needs `strokes` or `text`"))?;
                let shape = Shape::FreeText {
                    rect,
                    size: ((rect[3] - rect[1]) * 0.6).clamp(6.0, 96.0),
                    align: None,
                    border_color: None,
                    fill_color: None,
                    font: None,
                };
                let mut m = markup(&p, shape, color, 1.0);
                m.color = color;
                m.contents = Some(text.to_string());
                return Ok(Built::adding(add_markup(page, m), page));
            }
            let sig = reader_ops::edit::sign::drawn(
                &strokes,
                p.opt_f64("width").unwrap_or(2.0).clamp(0.1, 50.0) as f32,
                color.map(|c| c as f32),
            )?;
            let (id, date) = reader_ops::edit::annots::stamp();
            Built::adding(
                Op::AddSignature {
                    page,
                    rect,
                    sig,
                    id,
                    date,
                },
                page,
            )
        }
        "setField" => {
            let name = p
                .first(&["name", "id"])
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::params("`name` must be a string"))?
                .to_string();
            let value = p
                .get("value")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Bool(true) => "On".to_string(),
                    Value::Bool(false) => String::new(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            let touched = field_pages(st, &name);
            let edit = edit_doc(st)?;
            let field = reader_ops::edit::forms::fields(edit)
                .into_iter()
                .find(|f| f.name == name)
                .ok_or_else(|| RpcError::params(format!("no form field `{name}`")))?;
            Built {
                op: Op::SetFields {
                    values: vec![(field.field, field_value(&field.kind, &value))],
                },
                touched,
                adds_to: None,
                annot_id: None,
            }
        }
        "rotatePages" => {
            let pages = p.usize_list("pages")?.unwrap_or_default();
            if pages.is_empty() || pages.iter().any(|&x| x >= page_count) {
                return Err(RpcError::params("`pages` must name pages of the document"));
            }
            let delta = p
                .first(&["delta", "degrees"])
                .and_then(Value::as_i64)
                .ok_or_else(|| RpcError::params("`delta` must be an integer"))?;
            if delta % 90 != 0 {
                return Err(RpcError::params("`delta` must be a multiple of 90"));
            }
            Built {
                touched: Touched::Pages(pages.clone()),
                op: Op::Rotate {
                    pages,
                    degrees: delta as i32,
                    absolute: false,
                },
                adds_to: None,
                annot_id: None,
            }
        }
        "deletePages" => {
            let pages = p.usize_list("pages")?.unwrap_or_default();
            let edit = edit_doc(st)?;
            let picks: Vec<_> = edit
                .picks()
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !pages.contains(i))
                .map(|(_, pick)| pick)
                .collect();
            if picks.is_empty() {
                return Err(RpcError::params("can't delete every page"));
            }
            Built {
                op: Op::SetPages {
                    picks,
                    options: AssembleOptions::default(),
                },
                touched: Touched::All,
                adds_to: None,
                annot_id: None,
            }
        }
        "reorderPages" => {
            let order = p.usize_list("order")?.unwrap_or_default();
            let edit = edit_doc(st)?;
            let current = edit.picks();
            if order.is_empty() || order.iter().any(|&i| i >= current.len()) {
                return Err(RpcError::params("`order` must list pages of the document"));
            }
            Built {
                op: Op::SetPages {
                    picks: order.iter().map(|&i| current[i]).collect(),
                    options: AssembleOptions::default(),
                },
                touched: Touched::All,
                adds_to: None,
                annot_id: None,
            }
        }
        "insertBlank" => {
            let after = p
                .first(&["afterPage", "after"])
                .and_then(Value::as_i64)
                .ok_or_else(|| RpcError::params("`afterPage` must be an integer"))?;
            if after < -1 || after >= page_count as i64 {
                return Err(RpcError::params(
                    "`afterPage` must be -1 or a page of the document",
                ));
            }
            let like = st.view.page_size(after.max(0) as usize).ok();
            let (width, height) = size_param(&p);
            let w = width.or(like.map(|s| s.w as f64)).unwrap_or(612.0);
            let h = height.or(like.map(|s| s.h as f64)).unwrap_or(792.0);
            Built {
                op: Op::InsertBlank {
                    at: (after + 1) as usize,
                    count: 1,
                    size: [w.clamp(3.0, 14400.0), h.clamp(3.0, 14400.0)],
                },
                touched: Touched::All,
                adds_to: None,
                annot_id: None,
            }
        }
        "deleteAnnot" => {
            let page = page()?;
            let index = annot_index(&p)
                .ok_or_else(|| RpcError::params("`index` must be an annotation index"))?;
            let edit = edit_doc(st)?;
            let annot = reader_ops::edit::annots::at(edit, page, index).ok_or_else(|| {
                RpcError::params(format!("page {page} has no annotation {index}"))
            })?;
            Built::on(
                Op::DeleteAnnots {
                    items: vec![(page, annot)],
                },
                page,
            )
        }
        other => return Err(RpcError::params(format!("unknown edit `{other}`"))),
    })
}

fn op_value(p: &Params<'_>) -> Result<Value, RpcError> {
    match p.get("op") {
        Some(op @ Value::Object(_)) => Ok(op.clone()),
        Some(Value::String(kind)) => {
            let mut flat = p.0.clone();
            if let Some(map) = flat.as_object_mut() {
                map.remove("op");
                map.remove("docId");
                map.insert("type".into(), json!(kind));
            }
            Ok(flat)
        }
        _ => Err(RpcError::params("`op` is required")),
    }
}

pub fn edit(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    let op = op_value(p)?;
    let mut st = shared.lock().unwrap();
    let built = build_op(&mut st, &op)?;
    let before = match built.adds_to {
        Some(page) => Some(reader_ops::edit::annots::refs(edit_doc(&mut st)?, page)),
        None => None,
    };
    edit_doc(&mut st)?.apply(built.op)?;
    let annot_id = match (built.adds_to, before) {
        (Some(page), Some(before)) => st.edit.as_ref().and_then(|edit| {
            reader_ops::edit::annots::refs(edit, page)
                .into_iter()
                .find(|r| !before.contains(r))
                .and_then(|r| reader_ops::edit::annots::place(edit, page, r))
                .map(|index| format!("{page}:{index}"))
        }),
        _ => built.annot_id,
    };
    refresh(engine, &mut st)?;
    let changed = resolve(&st, built.touched);
    st.done.push(changed.clone());
    st.undone.clear();
    Ok(result(&st, &changed, annot_id))
}

pub fn apply_op(
    engine: &Engine,
    st: &mut DocState,
    op: Op,
    pages: Vec<usize>,
) -> Result<(), RpcError> {
    edit_doc(st)?.apply(op)?;
    refresh(engine, st)?;
    st.done.push(pages);
    st.undone.clear();
    Ok(())
}

pub fn undo(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    let mut st = shared.lock().unwrap();
    let mut changed = Vec::new();
    if st.edit.as_ref().is_some_and(EditDoc::can_undo) {
        st.edit.as_mut().expect("edit session").undo()?;
        refresh(engine, &mut st)?;
        let pages = st.done.pop().unwrap_or_else(|| all_pages(&st));
        changed = resolve(&st, Touched::Pages(pages.clone()));
        st.undone.push(pages);
    }
    Ok(result(&st, &changed, None))
}

pub fn redo(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    let mut st = shared.lock().unwrap();
    let mut changed = Vec::new();
    if st.edit.as_ref().is_some_and(EditDoc::can_redo) {
        st.edit.as_mut().expect("edit session").redo()?;
        refresh(engine, &mut st)?;
        let pages = st.undone.pop().unwrap_or_else(|| all_pages(&st));
        changed = resolve(&st, Touched::Pages(pages.clone()));
        st.done.push(pages);
    }
    Ok(result(&st, &changed, None))
}

pub fn save(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    let mut st = shared.lock().unwrap();
    let dest = match p.opt_str("path") {
        Some(path) => {
            let path = PathBuf::from(path);
            match (
                path.parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .map(std::fs::canonicalize),
                path.file_name(),
            ) {
                (Some(Ok(dir)), Some(name)) => dir.join(name),
                _ => path,
            }
        }
        None => st.path.clone(),
    };
    let in_place = dest == st.path;
    let options = SaveOptions {
        mode: if p.bool("rewrite") {
            SaveMode::Rewrite
        } else {
            SaveMode::Auto
        },
        new_file: !in_place,
        ..SaveOptions::default()
    };
    if p.bool("copy") && !in_place {
        let report = edit_doc(&mut st)?.save(&dest, false, &options)?;
        let status = st.status();
        return Ok(
            json!({ "path": dest.to_string_lossy(), "bytes": report.bytes, "copy": true, "dirty": st.dirty(), "canUndo": status["canUndo"], "canRedo": status["canRedo"], "revision": st.revision, "mode": report.mode, "status": status }),
        );
    }
    let password = st.password.clone();
    let edit = edit_doc(&mut st)?;
    let report = edit.save(&dest, in_place, &options)?;
    let revision = st.revision + 1;
    let old_ids = [st.view.id(), st.base.id()];
    let layers = std::mem::take(&mut st.layers);
    let mut fresh = open_state(st.id.clone(), dest.clone(), password, revision)?;
    fresh.layers = layers;
    fresh.restore_layers();
    if let Some(c) = st.find.take() {
        c.cancel();
    }
    *st = fresh;
    for id in old_ids {
        engine.tiler.forget_doc(id);
    }
    let status = st.status();
    Ok(
        json!({ "path": dest.to_string_lossy(), "bytes": report.bytes, "copy": false, "dirty": false, "canUndo": status["canUndo"], "canRedo": status["canRedo"], "revision": st.revision, "mode": report.mode, "status": status }),
    )
}
