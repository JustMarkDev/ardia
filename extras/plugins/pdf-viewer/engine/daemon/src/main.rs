mod edit;
mod export;
mod image;
mod info;
mod rpc;
mod text;
mod tiles;

use reader_core::{CancelToken, Document};
use reader_ops::edit::EditDoc;
use rpc::{Out, Params, RpcError, RpcResult};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub const VERSION: &str = "1.0.0";

pub struct DocState {
    pub id: String,
    pub path: PathBuf,
    pub password: Option<String>,
    pub base: Document,
    pub view: Document,
    pub edit: Option<EditDoc>,
    pub revision: u64,
    pub saved_mark: u64,
    pub find: Option<CancelToken>,
    pub layers: Vec<(reader_core::layers::LayerId, bool)>,
    pub done: Vec<Vec<usize>>,
    pub undone: Vec<Vec<usize>>,
}

impl DocState {
    pub fn dirty(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| e.state_mark() != self.saved_mark)
    }

    pub fn restore_layers(&self) {
        for (id, visible) in &self.layers {
            let _ = self.view.set_layer_visible(*id, *visible);
        }
    }

    pub fn status(&self) -> Value {
        json!({
            "docId": self.id,
            "dirty": self.dirty(),
            "canUndo": self.edit.as_ref().is_some_and(EditDoc::can_undo),
            "canRedo": self.edit.as_ref().is_some_and(EditDoc::can_redo),
            "revision": self.revision,
            "pageCount": self.view.page_count(),
            "pages": info::pages_json(&self.view),
        })
    }
}

pub type Shared = Arc<Mutex<DocState>>;
pub type Docs = Arc<Mutex<HashMap<String, Shared>>>;

pub struct Engine {
    pub out: Out,
    pub cache_dir: PathBuf,
    pub tiler: Arc<tiles::Tiler>,
    docs: Docs,
    next: AtomicU64,
    nonce: String,
    pub ocr: OnceLock<Result<reader_core::OcrEngine, String>>,
}

impl Engine {
    pub fn new(out: Out, cache_dir: PathBuf) -> Arc<Engine> {
        let docs: Docs = Arc::new(Mutex::new(HashMap::new()));
        let tiler = tiles::Tiler::start(out.clone(), cache_dir.clone(), docs.clone());
        Arc::new(Engine {
            out,
            cache_dir,
            tiler,
            docs,
            next: AtomicU64::new(1),
            nonce: nonce(),
            ocr: OnceLock::new(),
        })
    }

    pub fn holds(&self, id: &str, shared: &Shared) -> bool {
        self.docs
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|held| Arc::ptr_eq(held, shared))
    }

    pub fn doc(&self, params: &Params<'_>) -> Result<Shared, RpcError> {
        let id = params.str("docId")?;
        self.docs
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| RpcError::new(rpc::UNKNOWN_DOCUMENT, format!("no open document `{id}`")))
    }

    pub fn view(&self, params: &Params<'_>) -> Result<(String, Document, u64), RpcError> {
        let shared = self.doc(params)?;
        let st = shared.lock().unwrap();
        Ok((st.id.clone(), st.view.clone(), st.revision))
    }

    pub fn insert(&self, state: DocState) -> String {
        let id = state.id.clone();
        self.docs
            .lock()
            .unwrap()
            .insert(id.clone(), Arc::new(Mutex::new(state)));
        id
    }

    pub fn new_id(&self) -> String {
        format!(
            "d{}{}",
            self.nonce,
            self.next.fetch_add(1, Ordering::Relaxed)
        )
    }

    pub fn remove(&self, id: &str) -> Option<Shared> {
        self.docs.lock().unwrap().remove(id)
    }

    pub fn ocr_engine(&self) -> Result<&reader_core::OcrEngine, RpcError> {
        self.ocr
            .get_or_init(|| {
                reader_core::OcrEngine::platform_default(None, Vec::new(), false)
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| RpcError::new(rpc::UNSUPPORTED, format!("no OCR engine: {e}")))
    }
}

pub fn check_page(doc: &Document, page: usize) -> Result<(), RpcError> {
    if page >= doc.page_count() {
        return Err(RpcError::new(
            rpc::PAGE_OUT_OF_RANGE,
            format!(
                "page {page} is out of range (the document has {} pages)",
                doc.page_count()
            ),
        ));
    }
    Ok(())
}

fn nonce() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mixed = (t as u64) ^ ((std::process::id() as u64) << 32) ^ (t >> 64) as u64;
    format!("{:x}", mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 24)
}

fn cache_dir_from_args() -> Result<PathBuf, String> {
    let mut args = std::env::args().skip(1);
    let mut dir = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cache-dir" => {
                dir = Some(PathBuf::from(
                    args.next().ok_or("--cache-dir needs a path")?,
                ))
            }
            "--version" | "-V" => {
                println!("ardia-darkline {VERSION}");
                std::process::exit(0);
            }
            "--help" | "-h" => {
                println!(
                    "ardia-darkline {VERSION}\nUsage: ardia-darkline [--cache-dir <path>]\nSpeaks newline-delimited JSON-RPC on stdin/stdout."
                );
                std::process::exit(0);
            }
            other => match other.strip_prefix("--cache-dir=") {
                Some(p) => dir = Some(PathBuf::from(p)),
                None => return Err(format!("unknown argument `{other}`")),
            },
        }
    }
    let dir = dir.unwrap_or_else(|| {
        std::env::temp_dir().join(format!("ardia-darkline-{}", std::process::id()))
    });
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

fn is_slow(method: &str) -> bool {
    matches!(
        method,
        "renderThumbnail"
            | "flow"
            | "export"
            | "ocrPage"
            | "save"
            | "saveAttachment"
            | "outline"
            | "annots"
    )
}

fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> RpcResult {
    let p = Params(params);
    match method {
        "ping" => Ok(json!({ "ok": true, "version": VERSION, "engine": "darkline-ardia" })),
        "open" => info::open(engine, &p),
        "close" => info::close(engine, &p),
        "renderTiles" => info::render_tiles(engine, &p),
        "renderThumbnail" => info::render_thumbnail(engine, &p),
        "textPage" => text::text_page(engine, &p),
        "selectText" => text::select_text(engine, &p),
        "find" => text::find(engine, &p),
        "cancelFind" => text::cancel_find(engine, &p),
        "outline" => info::outline(engine, &p),
        "links" => info::links(engine, &p),
        "annots" => info::annots(engine, &p),
        "layers" => info::layers(engine, &p),
        "setLayer" => info::set_layer(engine, &p),
        "attachments" => info::attachments(engine, &p),
        "saveAttachment" => info::save_attachment(engine, &p),
        "forms" => info::forms(engine, &p),
        "flow" => export::flow(engine, &p),
        "edit" => edit::edit(engine, &p),
        "undo" => edit::undo(engine, &p),
        "redo" => edit::redo(engine, &p),
        "save" => edit::save(engine, &p),
        "ocrPage" => export::ocr_page(engine, &p),
        "export" => export::export(engine, &p),
        _ => Err(RpcError::new(
            rpc::METHOD_NOT_FOUND,
            format!("unknown method `{method}`"),
        )),
    }
}

fn guarded(engine: &Arc<Engine>, method: &str, params: &Value) -> RpcResult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        call(engine, method, params)
    })) {
        Ok(r) => r,
        Err(_) => Err(RpcError::new(
            rpc::ENGINE_ERROR,
            format!("`{method}` failed: an engine bug"),
        )),
    }
}

fn main() {
    let cache_dir = match cache_dir_from_args() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("ardia-darkline: {e}");
            std::process::exit(2);
        }
    };
    let out = Out::new();
    let engine = Engine::new(out.clone(), cache_dir);
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                out.reply(
                    &Value::Null,
                    Err(RpcError::new(
                        rpc::PARSE_ERROR,
                        format!("invalid JSON: {e}"),
                    )),
                );
                continue;
            }
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = req
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            out.reply(&id, Err(RpcError::params("`method` must be a string")));
            continue;
        };
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
        if is_slow(&method) {
            let engine = engine.clone();
            let out = out.clone();
            std::thread::spawn(move || out.reply(&id, guarded(&engine, &method, &params)));
        } else {
            out.reply(&id, guarded(&engine, &method, &params));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_page_pdf() -> Vec<u8> {
        let content = "BT /F1 24 Tf 72 700 Td (Darkline) Tj ET\n";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes(),
        );
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn opened(name: &str) -> (Arc<Engine>, String, Shared, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("ardia-darkline-unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pdf = dir.join("one.pdf");
        std::fs::write(&pdf, one_page_pdf()).unwrap();
        let engine = Engine::new(Out::new(), dir.clone());
        let params = json!({ "path": pdf });
        let id = info::open(&engine, &Params(&params)).unwrap()["docId"]
            .as_str()
            .unwrap()
            .to_string();
        let shared = engine.doc(&Params(&json!({ "docId": id }))).unwrap();
        (engine, id, shared, dir)
    }

    #[test]
    fn ocr_embeds_only_into_the_revision_it_read() {
        let (engine, id, shared, dir) = opened("ocr-revision");
        assert!(export::unchanged(&engine, &id, &shared, 0).is_ok());
        shared.lock().unwrap().revision += 1;
        let Err(moved) = export::unchanged(&engine, &id, &shared, 0) else {
            panic!("a moved revision must not embed");
        };
        assert_eq!(moved.code, 1005);
        assert_eq!(moved.message, "Document changed during OCR");
        assert!(export::unchanged(&engine, &id, &shared, 1).is_ok());
        engine.remove(&id);
        let Err(closed) = export::unchanged(&engine, &id, &shared, 1) else {
            panic!("a closed document must not embed");
        };
        assert_eq!(closed.code, 1005);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tiles_publish_only_while_their_document_is_open() {
        let (engine, id, _shared, dir) = opened("publish-open");
        let path = dir.join(format!("{id}-r0-l0-p0-s256-pv-light.bmp"));
        let mut announced = 0;
        assert!(
            engine
                .tiler
                .publish(&id, &path, b"BM", || announced += 1)
                .unwrap()
        );
        assert!(path.exists());
        assert!(!path.with_extension("tmp").exists());
        engine.remove(&id);
        std::fs::remove_file(&path).unwrap();
        assert!(
            !engine
                .tiler
                .publish(&id, &path, b"BM", || announced += 1)
                .unwrap()
        );
        assert_eq!(announced, 1);
        assert!(!path.exists());
        assert!(!path.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
