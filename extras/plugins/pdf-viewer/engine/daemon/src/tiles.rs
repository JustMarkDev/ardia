use crate::Docs;
use crate::image::{Theme, encode_bmp, hex, solid};
use crate::rpc::{self, Out, RpcError};
use reader_core::{
    CancelToken, Document, PageRenderer, RenderRequest, TILE, Tile, TileJob, TileKey,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Duration;

const CACHE_BUDGET: usize = 192 << 20;
const MAX_TILE_COLS: f32 = 65535.0;

pub struct JobSpec {
    pub page: usize,
    pub scale: f32,
    pub col: u32,
    pub row: u32,
    pub preview: bool,
    pub theme: Theme,
    pub key: Option<String>,
}

#[derive(Clone)]
struct Want {
    doc_id: String,
    doc: Document,
    key: TileKey,
    name: String,
    client_key: Option<String>,
    path: PathBuf,
    theme: Theme,
    preview: bool,
    pw: u32,
    ph: u32,
    generation: u64,
}

#[derive(Default)]
struct State {
    pending: Vec<Want>,
    generations: HashMap<String, u64>,
    solids: HashMap<String, String>,
    signal: bool,
}

pub struct Tiler {
    renderer: PageRenderer,
    state: Mutex<State>,
    wake: Condvar,
    out: Out,
    cache_dir: PathBuf,
    docs: Docs,
}

pub struct DocView<'a> {
    pub doc_id: &'a str,
    pub doc: &'a Document,
    pub revision: u64,
}

impl Tiler {
    pub fn start(out: Out, cache_dir: PathBuf, docs: Docs) -> Arc<Tiler> {
        let tiler = Arc::new(Tiler {
            renderer: PageRenderer::new(0, CACHE_BUDGET),
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            out,
            cache_dir,
            docs,
        });
        let weak: Weak<Tiler> = Arc::downgrade(&tiler);
        tiler.renderer.set_notify(move || {
            if let Some(t) = weak.upgrade() {
                t.poke();
            }
        });
        let worker = Arc::downgrade(&tiler);
        std::thread::Builder::new()
            .name("tile-dispatch".into())
            .spawn(move || dispatch(worker))
            .expect("spawn tile dispatcher");
        tiler
    }

    fn poke(&self) {
        let mut s = self.state.lock().unwrap();
        s.signal = true;
        self.wake.notify_one();
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    fn tile_name(view: &DocView<'_>, layers: u64, job: &JobSpec, scale_q: u32) -> String {
        let kind = if job.preview {
            "pv".to_string()
        } else {
            format!("x{}-y{}", job.col, job.row)
        };
        format!(
            "{}-r{}-l{}-p{}-s{}-{}-{}",
            view.doc_id,
            view.revision,
            layers,
            job.page,
            scale_q,
            kind,
            job.theme.name()
        )
    }

    pub fn submit(
        &self,
        view: DocView<'_>,
        generation: u64,
        jobs: Vec<JobSpec>,
    ) -> Result<usize, String> {
        let layers = view.doc.layer_generation();
        let mut wants = Vec::new();
        for job in jobs {
            let size = view.doc.page_size(job.page).map_err(|e| e.to_string())?;
            if !(job.scale.is_finite() && job.scale > 0.0) {
                return Err("`scale` must be a positive number".into());
            }
            let scale = if job.preview {
                RenderRequest::fitting_scale(size, job.scale)
            } else {
                job.scale.min(64.0)
            };
            let key = if job.preview {
                TileKey::preview(view.doc.id(), job.page, scale)
            } else {
                TileKey::tile(view.doc.id(), job.page, scale, job.col, job.row)
            }
            .with_layers(layers);
            let (pw, ph) = RenderRequest::full_pixels(size, key.scale());
            if !job.preview {
                let cols = pw.div_ceil(TILE);
                let rows = ph.div_ceil(TILE);
                if cols as f32 > MAX_TILE_COLS {
                    return Err(format!(
                        "page {} is too large at this scale ({cols} x {rows} tiles)",
                        job.page
                    ));
                }
                if job.col >= cols || job.row >= rows {
                    continue;
                }
            }
            let name = Self::tile_name(&view, layers, &job, key.scale_q);
            let path = self.cache_dir.join(format!("{name}.bmp"));
            wants.push(Want {
                doc_id: view.doc_id.to_string(),
                doc: view.doc.clone(),
                key,
                name,
                client_key: job.key,
                path,
                theme: job.theme,
                preview: job.preview,
                pw,
                ph,
                generation,
            });
        }
        let queued = wants.len();
        let mut ready: Vec<(Want, Option<PathBuf>, Option<String>)> = Vec::new();
        let mut s = self.state.lock().unwrap();
        let current = s.generations.get(view.doc_id).copied().unwrap_or(0);
        if generation < current {
            return Ok(0);
        }
        s.generations.insert(view.doc_id.to_string(), generation);
        s.pending
            .retain(|w| w.doc_id != view.doc_id || w.generation >= generation);
        let mut fresh: Vec<Want> = Vec::new();
        for w in wants {
            if let Some(color) = s.solids.get(&w.name) {
                let color = color.clone();
                ready.push((w, None, Some(color)));
                continue;
            }
            if w.path.exists() {
                let path = w.path.clone();
                ready.push((w, Some(path), None));
                continue;
            }
            if let Some(same) = s
                .pending
                .iter_mut()
                .chain(fresh.iter_mut())
                .find(|p| p.name == w.name)
            {
                same.client_key = w.client_key;
                same.generation = same.generation.max(w.generation);
                continue;
            }
            fresh.push(w);
        }
        let rest = std::mem::take(&mut s.pending);
        s.pending = fresh;
        s.pending.extend(rest);
        self.rewant(&s);
        s.signal = true;
        self.wake.notify_one();
        drop(s);
        for (w, path, color) in ready {
            let placed = cached_dims(&w).unwrap_or([0, 0, w.pw, w.ph]);
            self.emit(&w, path, color, placed);
        }
        Ok(queued)
    }

    fn rewant(&self, s: &State) {
        let mut seen = HashSet::new();
        let jobs: Vec<TileJob> = s
            .pending
            .iter()
            .filter(|w| seen.insert(w.key))
            .map(|w| TileJob {
                doc: w.doc.clone(),
                key: w.key,
            })
            .collect();
        self.renderer.want(jobs);
    }

    pub fn forget(&self, doc_id: &str, core_ids: &[u64]) {
        let mut s = self.state.lock().unwrap();
        s.pending.retain(|w| w.doc_id != doc_id);
        let prefix = format!("{doc_id}-");
        s.solids.retain(|k, _| !k.starts_with(&prefix));
        self.rewant(&s);
        drop(s);
        for id in core_ids {
            self.renderer.forget(*id);
        }
    }

    pub fn forget_doc(&self, core_id: u64) {
        self.renderer.forget(core_id);
    }

    pub fn remember_solid(&self, name: &str, color: &str) {
        self.state
            .lock()
            .unwrap()
            .solids
            .insert(name.to_string(), color.to_string());
    }

    fn while_open(&self, doc_id: &str, publish: impl FnOnce()) -> bool {
        let docs = self.docs.lock().unwrap();
        if !docs.contains_key(doc_id) {
            return false;
        }
        publish();
        true
    }

    pub fn publish(
        &self,
        doc_id: &str,
        path: &Path,
        bytes: &[u8],
        announce: impl FnOnce(),
    ) -> std::io::Result<bool> {
        let staged = path.with_extension("tmp");
        let written = std::fs::File::create(&staged).and_then(|mut f| f.write_all(bytes));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&staged);
            return Err(e);
        }
        let mut moved = Ok(());
        let open = self.while_open(doc_id, || {
            moved = std::fs::rename(&staged, path);
            if moved.is_ok() {
                announce();
            }
        });
        if !open || moved.is_err() {
            let _ = std::fs::remove_file(&staged);
        }
        moved.map(|()| open)
    }

    pub fn solid_for(&self, name: &str) -> Option<String> {
        self.state.lock().unwrap().solids.get(name).cloned()
    }

    fn emit(
        &self,
        w: &Want,
        path: Option<PathBuf>,
        solid: Option<String>,
        [x, y, tw, th]: [u32; 4],
    ) {
        let (col, row) = match w.key.kind {
            reader_core::TileKind::Tile { col, row } => (col as u32, row as u32),
            reader_core::TileKind::Preview => (0, 0),
        };
        self.out.event(
            "tile",
            json!({
                "docId": w.doc_id,
                "key": w.client_key.as_deref().unwrap_or(&w.name),
                "page": w.key.page,
                "scaleQ": w.key.scale_q,
                "col": col,
                "row": row,
                "preview": w.preview,
                "theme": w.theme.name(),
                "path": path.map(|p| p.to_string_lossy().into_owned()),
                "solid": solid,
                "x": x,
                "y": y,
                "w": tw,
                "h": th,
                "pw": w.pw,
                "ph": w.ph,
                "generation": w.generation,
            }),
        );
    }

    fn finish(&self, w: &Want, tile: &Tile) {
        let (tw, th) = (tile.bitmap.width, tile.bitmap.height);
        let colour = tile.solid.or_else(|| solid(&tile.bitmap.data));
        if let Some(c) = colour {
            let color = hex(w.theme.apply_one(c));
            self.while_open(&w.doc_id, || {
                self.remember_solid(&w.name, &color);
                self.emit(w, None, Some(color.clone()), [tile.x, tile.y, tw, th]);
            });
            return;
        }
        let mut px = tile.bitmap.data.clone();
        w.theme.apply(&mut px);
        let bmp = encode_bmp(tw, th, &px);
        let announce = || self.emit(w, Some(w.path.clone()), None, [tile.x, tile.y, tw, th]);
        if let Err(e) = self.publish(&w.doc_id, &w.path, &bmp, announce) {
            eprintln!("ardia-darkline: writing tile {}: {e}", w.path.display());
        }
    }
}

fn cached_dims(w: &Want) -> Option<[u32; 4]> {
    match w.key.kind {
        reader_core::TileKind::Preview => Some([0, 0, w.pw, w.ph]),
        reader_core::TileKind::Tile { col, row } => {
            let (x, y) = (col as u32 * TILE, row as u32 * TILE);
            if x >= w.pw || y >= w.ph {
                return None;
            }
            Some([x, y, TILE.min(w.pw - x), TILE.min(w.ph - y)])
        }
    }
}

fn dispatch(weak: Weak<Tiler>) {
    loop {
        let Some(t) = weak.upgrade() else { return };
        let landed = {
            let mut s = t.state.lock().unwrap();
            if !s.signal {
                let (guard, _) = t.wake.wait_timeout(s, Duration::from_millis(120)).unwrap();
                s = guard;
            }
            s.signal = false;
            let mut landed: Vec<(Want, Arc<Tile>)> = Vec::new();
            let mut failed: Vec<String> = Vec::new();
            let mut keep = Vec::with_capacity(s.pending.len());
            for w in s.pending.drain(..) {
                if t.renderer.failed(&w.key) {
                    failed.push(w.name.clone());
                    continue;
                }
                match t.renderer.get(&w.key) {
                    Some(tile) if !tile.provisional() => landed.push((w, tile)),
                    _ => keep.push(w),
                }
            }
            s.pending = keep;
            let stats = t.renderer.stats();
            if !s.pending.is_empty()
                && stats.queued == 0
                && stats.in_flight == 0
                && landed.is_empty()
            {
                t.rewant(&s);
            }
            for name in failed {
                eprintln!("ardia-darkline: tile {name} failed to render");
            }
            landed
        };
        if landed.is_empty() {
            continue;
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8);
        let chunk = landed.len().div_ceil(workers).max(1);
        std::thread::scope(|scope| {
            for part in landed.chunks(chunk) {
                let t = &t;
                scope.spawn(move || {
                    for (w, tile) in part {
                        t.finish(w, tile);
                    }
                });
            }
        });
        let keys: HashSet<TileKey> = landed.iter().map(|(w, _)| w.key).collect();
        drop(landed);
        let still: HashSet<TileKey> = t
            .state
            .lock()
            .unwrap()
            .pending
            .iter()
            .map(|w| w.key)
            .collect();
        for key in keys {
            if !still.contains(&key) {
                let _ = t.renderer.take(&key);
            }
        }
    }
}

pub fn thumbnail(
    tiler: &Tiler,
    view: DocView<'_>,
    page: usize,
    max_px: u32,
    theme: Theme,
) -> Result<Value, crate::rpc::RpcError> {
    let size = view.doc.page_size(page)?;
    let longest = size.w.max(size.h).max(1.0);
    let scale = RenderRequest::fitting_scale(size, max_px.max(16) as f32 / longest);
    let layers = view.doc.layer_generation();
    let name = format!(
        "{}-r{}-l{}-p{}-thumb{}-{}",
        view.doc_id,
        view.revision,
        layers,
        page,
        max_px,
        theme.name()
    );
    let path = tiler.cache_dir().join(format!("{name}.bmp"));
    let (w, h) = RenderRequest::full_pixels(size, scale);
    if let Some(color) = tiler.solid_for(&name) {
        return Ok(json!({ "key": name, "path": Value::Null, "w": w, "h": h, "solid": color }));
    }
    if path.exists() {
        return Ok(
            json!({ "key": name, "path": path.to_string_lossy(), "w": w, "h": h, "solid": Value::Null }),
        );
    }
    let mut bm = view.doc.render(
        &RenderRequest::page(page, scale).threads(2),
        &CancelToken::new(),
    )?;
    if let Some(c) = solid(&bm.data) {
        let color = hex(theme.apply_one(c));
        if !tiler.while_open(view.doc_id, || tiler.remember_solid(&name, &color)) {
            return Err(closed(view.doc_id));
        }
        return Ok(
            json!({ "key": name, "path": Value::Null, "w": bm.width, "h": bm.height, "solid": color }),
        );
    }
    theme.apply(&mut bm.data);
    if !tiler.publish(
        view.doc_id,
        &path,
        &encode_bmp(bm.width, bm.height, &bm.data),
        || {},
    )? {
        return Err(closed(view.doc_id));
    }
    Ok(
        json!({ "key": name, "path": path.to_string_lossy(), "w": bm.width, "h": bm.height, "solid": Value::Null }),
    )
}

fn closed(doc_id: &str) -> RpcError {
    RpcError::new(
        rpc::UNKNOWN_DOCUMENT,
        format!("document `{doc_id}` closed while rendering"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ardia-darkline-unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_closed_document_never_publishes_a_tile() {
        let dir = scratch("closed-publish");
        let docs: Docs = Arc::new(Mutex::new(HashMap::new()));
        let tiler = Tiler::start(Out::new(), dir.clone(), docs);
        let path = dir.join("dgone-r0-l0-p0-s256-x0-y0-light.bmp");
        let mut announced = false;
        let published = tiler
            .publish("dgone", &path, b"BM", || announced = true)
            .unwrap();
        assert!(!published);
        assert!(!announced);
        assert!(!path.exists());
        assert!(!path.with_extension("tmp").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
