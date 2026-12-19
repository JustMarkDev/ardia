use crate::rpc::{Params, RpcError, RpcResult, rect_json};
use crate::{Engine, check_page};
use reader_core::{
    CancelToken, FindEvent, FindRequest, Granularity, Point, Query, SearchOptions, Selection,
    TextPage, TextSource,
};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn source_name(s: TextSource) -> &'static str {
    match s {
        TextSource::Pdf => "pdf",
        TextSource::Ocr => "ocr",
        TextSource::Mixed => "mixed",
    }
}

pub fn text_page(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let page = p.usize("page")?;
    check_page(&doc, page)?;
    let tp = doc.text_page(page)?;
    let chars: Vec<Value> = tp
        .chars
        .iter()
        .map(|c| json!({ "ch": c.c.to_string(), "rect": rect_json(c.quad.bbox()) }))
        .collect();
    let words: Vec<Value> = tp.words.iter().map(|w| json!({ "text": tp.text_range(w.chars.clone()), "rect": rect_json(w.bbox), "start": w.chars.start, "end": w.chars.end })).collect();
    let lines: Vec<Value> = tp.lines.iter().map(|l| json!({ "text": tp.text_range(l.chars.clone()), "rect": rect_json(l.bbox), "start": l.chars.start, "end": l.chars.end, "rtl": l.rtl })).collect();
    Ok(
        json!({ "page": page, "width": tp.size.w, "height": tp.size.h, "source": source_name(tp.source), "text": tp.text(), "chars": chars, "words": words, "lines": lines }),
    )
}

fn granularity(s: Option<&str>) -> Result<Granularity, RpcError> {
    match s.unwrap_or("char") {
        "char" => Ok(Granularity::Char),
        "word" => Ok(Granularity::Word),
        "line" => Ok(Granularity::Line),
        other => Err(RpcError::params(format!(
            "unknown granularity `{other}` (char, word or line)"
        ))),
    }
}

fn caret(tp: &TextPage, pt: [f64; 2]) -> usize {
    tp.caret_at(Point::new(pt[0] as f32, pt[1] as f32))
}

pub fn select_text(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let (_, doc, _) = engine.view(p)?;
    let page = p.opt_usize("page");
    let start_page = p
        .opt_usize("startPage")
        .or(page)
        .ok_or_else(|| RpcError::params("`startPage` must be a non-negative integer"))?;
    let end_page = p.opt_usize("endPage").or(page).unwrap_or(start_page);
    check_page(&doc, start_page)?;
    check_page(&doc, end_page)?;
    let g = granularity(p.opt_str("granularity"))?;
    let start_tp = doc.text_page(start_page)?;
    let end_tp = doc.text_page(end_page)?;
    let start_key = if p.get("startPt").is_some() {
        "startPt"
    } else {
        "from"
    };
    let end_key = if p.get("endPt").is_some() {
        "endPt"
    } else {
        "to"
    };
    let mut sel = Selection::start(&start_tp, caret(&start_tp, p.point(start_key)?), g);
    sel.extend(&end_tp, caret(&end_tp, p.point(end_key)?));
    let text = doc.selection_text(&sel)?;
    let markdown = if text.trim().is_empty() {
        String::new()
    } else {
        reader_export::selection_markdown(&doc, &sel, &CancelToken::new())
            .unwrap_or_else(|_| text.clone())
    };
    let (a, b) = sel.range();
    let mut rects = Map::new();
    for page in a.page..=b.page.min(doc.page_count().saturating_sub(1)) {
        let tp = doc.text_page(page)?;
        if let Some(r) = sel.page_range(page, tp.chars.len()) {
            let list: Vec<Value> = tp.range_rects(r).into_iter().map(rect_json).collect();
            if !list.is_empty() {
                rects.insert(page.to_string(), Value::Array(list));
            }
        }
    }
    let first = rects
        .get(&start_page.to_string())
        .cloned()
        .unwrap_or_else(|| json!([]));
    Ok(
        json!({ "text": text, "markdown": markdown, "page": start_page, "rects": first, "rectsByPage": rects, "start": { "page": a.page, "index": a.index }, "end": { "page": b.page, "index": b.index } }),
    )
}

pub fn cancel_find(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    if let Some(c) = shared.lock().unwrap().find.take() {
        c.cancel();
    }
    Ok(json!({ "ok": true }))
}

fn snippet(tp: &TextPage, start: usize, end: usize) -> String {
    let n = tp.chars.len();
    let a = start.saturating_sub(40).min(n);
    let b = (end + 40).min(n);
    let s = tp.text_range(a..b).replace(['\n', '\r', '\t'], " ");
    let mut s = s.trim().to_string();
    if a > 0 {
        s.insert(0, '…');
    }
    if b < n {
        s.push('…');
    }
    s
}

pub fn find(engine: &Arc<Engine>, p: &Params<'_>) -> RpcResult {
    let shared = engine.doc(p)?;
    let search_id = p
        .get("searchId")
        .filter(|v| v.is_i64() || v.is_u64() || v.is_string())
        .cloned()
        .ok_or_else(|| RpcError::params("`searchId` must be an integer or a string"))?;
    let query_text = p.str("query")?.to_string();
    let opts = SearchOptions {
        case_sensitive: p.bool("caseSensitive"),
        whole_word: p.bool("wholeWord"),
        ignore_diacritics: p.bool("ignoreDiacritics"),
        regex: p.bool("regex"),
    };
    let cancel = CancelToken::new();
    let (doc_id, doc) = {
        let mut st = shared.lock().unwrap();
        if let Some(c) = st.find.replace(cancel.clone()) {
            c.cancel();
        }
        (st.id.clone(), st.view.clone())
    };
    let total = doc.page_count();
    let start = p
        .opt_usize("startPage")
        .unwrap_or(0)
        .min(total.saturating_sub(1));
    let out = engine.out.clone();
    if query_text.trim().is_empty() {
        out.event("findProgress", json!({ "docId": doc_id, "searchId": search_id, "page": -1, "matches": [], "scanned": total, "total": total, "done": true }));
        return Ok(json!({ "searchId": search_id }));
    }
    let reply_id = search_id.clone();
    let query = Query::new(&query_text, opts).map_err(|e| RpcError::params(e.to_string()))?;
    std::thread::Builder::new()
        .name("find".into())
        .spawn(move || {
            let req = FindRequest { start, max_matches: 20_000, ..FindRequest::new(query) };
            let mut scanned = 0usize;
            let mut index = 0usize;
            let mut last_progress = Instant::now();
            let emit = |page: i64, matches: Vec<Value>, scanned: usize, done: bool| {
                out.event("findProgress", json!({ "docId": doc_id, "searchId": search_id, "page": page, "matches": matches, "scanned": scanned, "total": total, "done": done }));
            };
            let result = doc.find(&req, &cancel, |e| {
                if cancel.is_cancelled() {
                    return false;
                }
                match e {
                    FindEvent::Progress(pr) => {
                        scanned = pr.pages_searched;
                        if last_progress.elapsed() > Duration::from_millis(100) {
                            last_progress = Instant::now();
                            emit(-1, Vec::new(), scanned, false);
                        }
                    }
                    FindEvent::Page(pm) => {
                        let hits = doc.resolve_matches(pm.page, &pm.matches).unwrap_or_default();
                        let tp = doc.text_page(pm.page).ok();
                        let matches: Vec<Value> = hits
                            .iter()
                            .map(|h| {
                                let m = json!({
                                    "page": pm.page,
                                    "index": index,
                                    "snippet": tp.as_deref().map(|tp| snippet(tp, h.start, h.end)).unwrap_or_default(),
                                    "rects": h.rects.iter().map(|r| rect_json(*r)).collect::<Vec<_>>(),
                                    "start": h.start,
                                    "end": h.end,
                                });
                                index += 1;
                                m
                            })
                            .collect();
                        emit(pm.page as i64, matches, scanned, false);
                    }
                }
                true
            });
            if cancel.is_cancelled() {
                return;
            }
            match result {
                Ok(summary) => emit(-1, Vec::new(), summary.progress.pages_searched.max(scanned), true),
                Err(e) => {
                    eprintln!("ardia-darkline: find failed: {e}");
                    emit(-1, Vec::new(), scanned, true);
                }
            }
        })
        .map_err(RpcError::io)?;
    Ok(json!({ "searchId": reply_id }))
}
