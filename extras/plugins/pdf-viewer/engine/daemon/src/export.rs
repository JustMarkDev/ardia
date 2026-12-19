use crate::edit::apply_op;
use crate::image::write_atomic;
use crate::rpc::{self, Params, RpcError, RpcResult};
use crate::{DocState, Engine, Shared, check_page};
use reader_core::{CancelToken, Document, OcrParams};
use reader_export::images::{PageImageFormat, bundle_zip, render_page_image};
use reader_export::{Block, Format, Options, Pass, plain};
use reader_ops::edit::Op;
use reader_ops::edit::scan::LayerWord;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, MutexGuard};

fn pages_param(doc: &Document, p: &Params<'_>) -> Result<Vec<usize>, RpcError> {
    match p.usize_list("pages")? {
        Some(pages) if !pages.is_empty() => {
            for &page in &pages {
                check_page(doc, page)?;
            }
            Ok(pages)
        }
        _ => Ok((0..doc.page_count()).collect()),
    }
}

fn block_kind(b: &Block) -> (&'static str, Option<u8>, String) {
    match b {
        Block::Title(t) => ("title", None, plain(t)),
        Block::Heading { level, text } => ("heading", Some(*level), plain(text)),
        Block::Para(t) => ("paragraph", None, plain(t)),
        Block::List { items, ordered } => (
            if *ordered { "orderedList" } else { "list" },
            None,
            items
                .iter()
                .map(|(_, _, t)| plain(t))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Block::Code(lines) => ("code", None, lines.join("\n")),
        Block::Table { rows, .. } => (
            "table",
            None,
            rows.iter()
                .map(|r| r.join("\t"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Block::Figure { alt, .. } => ("figure", None, alt.clone()),
        Block::Caption(t) => ("caption", None, plain(t)),
        Block::Footnote { text, .. } => ("footnote", None, plain(text)),
        Block::Page { .. } => ("page", None, String::new()),
    }
}

pub fn flow(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let pages = pages_param(&doc, p)?;
    let cancel = CancelToken::new();
    let pass = Pass::sample(&doc, &cancel)?;
    let flow = reader_export::flow(&doc, &pages, &pass, &cancel)?;
    let blocks: Vec<Value> = flow
        .blocks
        .iter()
        .filter(|fb| !matches!(fb.block, Block::Page { .. }))
        .map(|fb| {
            let (kind, level, text) = block_kind(&fb.block);
            let page = fb.source.first().map(|s| s.page).or(fb.region.map(|r| r.0)).unwrap_or(0);
            let mut v = json!({ "kind": kind, "page": page, "text": text, "markdown": reader_export::blocks_markdown(std::slice::from_ref(&fb.block)).trim_end() });
            if let Some(level) = level {
                v["level"] = json!(level);
            }
            if let Some((rp, r)) = fb.region {
                v["region"] = json!({ "page": rp, "rect": crate::rpc::rect_json(r) });
            }
            v
        })
        .collect();
    Ok(json!({ "blocks": blocks, "bodySize": flow.body_size, "failedPages": flow.failed_pages }))
}

pub fn unchanged<'a>(
    engine: &Engine,
    id: &str,
    shared: &'a Shared,
    revision: u64,
) -> Result<MutexGuard<'a, DocState>, RpcError> {
    let changed = || RpcError::new(rpc::CANCELLED, "Document changed during OCR");
    if !engine.holds(id, shared) {
        return Err(changed());
    }
    let st = shared.lock().unwrap();
    if st.revision != revision {
        return Err(changed());
    }
    Ok(st)
}

pub fn ocr_page(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    let id = p.str("docId")?;
    let page = p.usize("page")?;
    let (doc, revision) = {
        let st = shared.lock().unwrap();
        (st.view.clone(), st.revision)
    };
    check_page(&doc, page)?;
    let ocr = engine.ocr_engine()?;
    let result = doc.recognize(
        page,
        ocr,
        OcrParams {
            force: true,
            dpi: p.opt_f64("dpi").unwrap_or(300.0).clamp(72.0, 600.0) as f32,
        },
        &CancelToken::new(),
    )?;
    let words: Vec<LayerWord> = result
        .lines
        .iter()
        .flat_map(|l| l.words.iter())
        .map(LayerWord::from)
        .collect();
    let text = result
        .lines
        .iter()
        .map(|l| l.text())
        .collect::<Vec<_>>()
        .join("\n");
    let embedded = p.bool("embed") && !words.is_empty();
    let mut st = if embedded {
        unchanged(engine, id, &shared, revision)?
    } else {
        shared.lock().unwrap()
    };
    if embedded {
        apply_op(
            engine,
            &mut st,
            Op::AddTextLayer {
                page,
                words: words.clone(),
            },
            vec![page],
        )?;
    } else if st.view.id() == doc.id() {
        let _ = st.view.set_ocr(page, (*result).clone());
    }
    let mut out = st.status();
    out["page"] = json!(page);
    out["words"] = json!(words.len());
    out["text"] = json!(text);
    out["engine"] = json!(result.engine);
    out["embedded"] = json!(embedded);
    out["changed"] = json!(if embedded { vec![page] } else { Vec::new() });
    out["annotId"] = Value::Null;
    out["status"] = st.status();
    Ok(out)
}

pub fn export(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let dest = PathBuf::from(
        p.first(&["destPath", "path"])
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::params("`destPath` must be a string"))?,
    );
    let pages = pages_param(&doc, p)?;
    let cancel = CancelToken::new();
    let bytes = match p.str("format")? {
        "png" => {
            let dpi = p.opt_f64("dpi").unwrap_or(150.0).clamp(18.0, 1200.0) as f32;
            let mut images = Vec::with_capacity(pages.len());
            for &page in &pages {
                let (png, _, _) =
                    render_page_image(&doc, page, dpi, None, PageImageFormat::Png, 90, &cancel)?;
                images.push((format!("page-{:04}.png", page + 1), png));
            }
            if images.len() == 1 {
                images.pop().map(|(_, b)| b).unwrap_or_default()
            } else {
                bundle_zip(&images)?
            }
        }
        format => {
            let format = match format {
                "markdown" | "md" => Format::Markdown,
                "text" | "txt" => Format::Text,
                "docx" => Format::Docx,
                "xlsx" => Format::Xlsx,
                other => {
                    return Err(RpcError::params(format!(
                        "unknown format `{other}` (markdown, text, docx, xlsx or png)"
                    )));
                }
            };
            let opts = Options {
                format,
                ..Options::default()
            };
            let mut buf = Vec::new();
            reader_export::export(&doc, &pages, &opts, None, &cancel, &mut buf)?;
            buf
        }
    };
    write_atomic(&dest, &bytes)?;
    Ok(json!({ "path": dest.to_string_lossy(), "bytes": bytes.len() }))
}
