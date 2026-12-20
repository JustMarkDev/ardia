use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ardia_ui::icon_picker::symbols::{SymbolRequest, SymbolWeight};
use ardia_ui::primitives::symbol_glyphs::{
    SymbolMask, SymbolRaster, drawn_mask_seeds, prerender_masks,
};
use gpui::Image;
use parking_lot::Mutex;

use crate::platform::symbols as platform;

mod warm_seeds;

use warm_seeds::{FIRST_WINDOWS, REST_WAITS_AT_MOST, warm_in_launch_order};
pub use warm_seeds::{first_windows_shown, parse_warm_seeds, warm_seeds_json};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SymbolKey {
    name: String,
    point_tenths: u32,
    box_tenths: u32,
    weight: SymbolWeight,
    rgba: u32,
}

const CACHE_LIMIT: usize = 1024;
const CACHE_BYTE_LIMIT: usize = 4 * 1024 * 1024;

struct CacheEntry {
    key: SymbolKey,
    value: Option<Arc<Image>>,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

struct SymbolCache {
    index: HashMap<SymbolKey, usize>,
    nodes: Vec<Option<CacheEntry>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    total_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

#[derive(Debug, PartialEq)]
enum SymbolHit {
    Miss,
    Hit(Option<Arc<Image>>),
}

impl SymbolCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            index: HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
            total_bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    fn entry_bytes(key: &SymbolKey, value: &Option<Arc<Image>>) -> usize {
        key.name
            .len()
            .saturating_add(value.as_ref().map_or(0, |image| image.bytes().len()))
    }

    fn get(&mut self, key: &SymbolKey) -> SymbolHit {
        let Some(&slot) = self.index.get(key) else {
            return SymbolHit::Miss;
        };
        self.move_to_front(slot);
        match self.nodes[slot].as_ref() {
            Some(entry) => SymbolHit::Hit(entry.value.clone()),
            None => SymbolHit::Miss,
        }
    }

    fn insert(&mut self, key: SymbolKey, value: Option<Arc<Image>>) {
        let bytes = Self::entry_bytes(&key, &value);
        if self.max_entries == 0 || bytes > self.max_bytes {
            if let Some(slot) = self.index.remove(&key) {
                self.remove_slot(slot);
            }
            return;
        }
        if let Some(&slot) = self.index.get(&key) {
            if let Some(entry) = self.nodes[slot].as_mut() {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes) + bytes;
                entry.value = value;
                entry.bytes = bytes;
            }
            self.move_to_front(slot);
            while self.total_bytes > self.max_bytes && self.index.len() > 1 {
                if !self.evict_lru() {
                    break;
                }
            }
            return;
        }
        while self.index.len() >= self.max_entries
            || self.total_bytes.saturating_add(bytes) > self.max_bytes
        {
            if !self.evict_lru() {
                break;
            }
        }
        let slot = match self.free.pop() {
            Some(slot) => {
                self.nodes[slot] = Some(CacheEntry {
                    key: key.clone(),
                    value,
                    bytes,
                    prev: None,
                    next: None,
                });
                slot
            }
            None => {
                let slot = self.nodes.len();
                self.nodes.push(Some(CacheEntry {
                    key: key.clone(),
                    value,
                    bytes,
                    prev: None,
                    next: None,
                }));
                slot
            }
        };
        self.index.insert(key, slot);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.push_front(slot);
    }

    fn push_front(&mut self, slot: usize) {
        let old_head = self.head;
        if let Some(entry) = self.nodes[slot].as_mut() {
            entry.prev = None;
            entry.next = old_head;
        }
        match old_head {
            Some(head) => {
                if let Some(head_entry) = self.nodes[head].as_mut() {
                    head_entry.prev = Some(slot);
                }
            }
            None => {
                self.tail = Some(slot);
            }
        }
        self.head = Some(slot);
    }

    fn unlink(&mut self, slot: usize) {
        let Some(entry) = self.nodes[slot].as_mut() else {
            return;
        };
        let prev = entry.prev.take();
        let next = entry.next.take();
        match prev {
            Some(prev_slot) => {
                if let Some(prev_entry) = self.nodes[prev_slot].as_mut() {
                    prev_entry.next = next;
                }
            }
            None => {
                self.head = next;
            }
        }
        match next {
            Some(next_slot) => {
                if let Some(next_entry) = self.nodes[next_slot].as_mut() {
                    next_entry.prev = prev;
                }
            }
            None => {
                self.tail = prev;
            }
        }
    }

    fn move_to_front(&mut self, slot: usize) {
        if self.head == Some(slot) {
            return;
        }
        self.unlink(slot);
        self.push_front(slot);
    }

    fn remove_slot(&mut self, slot: usize) {
        self.unlink(slot);
        if let Some(removed) = self.nodes[slot].take() {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            self.free.push(slot);
        }
    }

    fn evict_lru(&mut self) -> bool {
        let Some(slot) = self.tail else {
            return false;
        };
        self.unlink(slot);
        if let Some(removed) = self.nodes[slot].take() {
            self.index.remove(&removed.key);
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            self.free.push(slot);
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.index.len()
    }

    #[cfg(test)]
    fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    #[cfg(test)]
    fn contains(&self, key: &SymbolKey) -> bool {
        self.index.contains_key(key)
    }
}

fn cache() -> &'static Mutex<SymbolCache> {
    static CACHE: OnceLock<Mutex<SymbolCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SymbolCache::new(CACHE_LIMIT, CACHE_BYTE_LIMIT)))
}

fn tenths(value: f32) -> u32 {
    (value.clamp(0.0, 512.0) * 10.0).round() as u32
}

pub fn symbol_image(request: SymbolRequest<'_>) -> Option<Arc<Image>> {
    if request.name.is_empty() || request.box_size <= 0.0 || request.point_size <= 0.0 {
        return None;
    }
    let key = SymbolKey {
        name: request.name.to_owned(),
        point_tenths: tenths(request.point_size),
        box_tenths: tenths(request.box_size),
        weight: request.weight,
        rgba: request.rgba,
    };
    if let SymbolHit::Hit(found) = cache().lock().get(&key) {
        return found;
    }
    let rendered = platform::render(&request)
        .map(|png| Arc::new(Image::from_bytes(gpui::ImageFormat::Png, png)));
    cache().lock().insert(key, rendered.clone());
    rendered
}

pub fn symbol_mask(raster: &SymbolRaster<'_>) -> Option<SymbolMask> {
    fitted_symbol_mask(raster, 1.0)
}

pub fn fitted_symbol_mask(raster: &SymbolRaster<'_>, fit: f32) -> Option<SymbolMask> {
    platform::mask(raster, fit)
}

pub fn register_icon_symbols() {
    ardia_ui::primitives::symbol_glyphs::set_symbol_renderer(fitted_symbol_mask);
}

const WARM_DOC: &str = "symbol-warm.json";
const WARM_LIMIT: usize = 256;
const WARM_MAX_BYTES: usize = 64 * 1024;
const REMEMBER_AFTER: std::time::Duration = std::time::Duration::from_secs(8);

static WARMING: OnceLock<()> = OnceLock::new();

pub fn warm_from_last_launch(data_dir: &std::path::Path) {
    if WARMING.set(()).is_err() {
        return;
    }
    let dir = ardia_state::DataDir::new(data_dir);
    let _ = std::thread::Builder::new()
        .name("ardia-symbol-warm".into())
        .spawn(move || {
            ardia_platform::scheduling::ThreadRole::Utility.apply();
            let saved = dir.read(WARM_DOC, WARM_MAX_BYTES).ok().flatten();
            let seeds = saved.as_deref().map(parse_warm_seeds).unwrap_or_default();
            warm_in_launch_order(&seeds, &FIRST_WINDOWS, REST_WAITS_AT_MOST, prerender_masks);
            std::thread::sleep(REMEMBER_AFTER);
            let drawn = warm_seeds_json(&drawn_mask_seeds(WARM_LIMIT));
            if saved.as_deref() != Some(drawn.as_slice())
                && let Err(problem) = dir.write_atomic(WARM_DOC, &drawn)
            {
                log::debug!("the symbol warm list wasn't saved: {problem}");
            }
        });
}

#[cfg(test)]
pub(crate) fn ink_width(alpha: &[u8], wide: usize, scale: f32) -> Option<f32> {
    if wide == 0 || !alpha.len().is_multiple_of(wide) {
        return None;
    }
    let inked = |column: usize| alpha.chunks_exact(wide).any(|line| line[column] > 0);
    let first = (0..wide).find(|&column| inked(column))?;
    let last = (0..wide).rfind(|&column| inked(column))?;
    Some((last - first + 1) as f32 / scale)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ardia_ui::primitives::symbol_glyphs::MaskSeed;

    pub(crate) fn request(name: &str) -> SymbolRequest<'_> {
        SymbolRequest {
            name,
            point_size: 11.0,
            box_size: 26.0,
            weight: SymbolWeight::Semibold,
            rgba: 0xffff_ffff,
        }
    }

    #[test]
    fn ink_width_measures_covered_columns_in_points() {
        assert_eq!(ink_width(&[0, 9, 0, 9, 0, 0, 0, 0], 4, 2.0), Some(1.5));
        assert_eq!(ink_width(&[0; 8], 4, 2.0), None);
        assert_eq!(ink_width(&[1; 7], 4, 2.0), None);
    }

    #[test]
    fn warm_lists_round_trip_and_drop_what_does_not_parse() {
        let seeds = vec![
            MaskSeed {
                name: "sidebar.left".into(),
                point_size: 13.5,
                weight: SymbolWeight::Medium,
                scale: 2.0,
                fit: 0.75,
            },
            MaskSeed {
                name: "plus".into(),
                point_size: 12.0,
                weight: SymbolWeight::Bold,
                scale: 1.0,
                fit: 1.0,
            },
        ];
        assert_eq!(parse_warm_seeds(&warm_seeds_json(&seeds)), seeds);
        let hostile = br#"[["", 12, 400, 2, 1], ["x", -1, 400, 2, 1], ["x", 12, 401, 2, 1],
            ["x", 12, 400, 9, 1], ["x", 12, 400, 2, 1.5], "x", ["ok", 12, 400, 2, 1]]"#;
        let kept = parse_warm_seeds(hostile);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].name, "ok");
        assert!(parse_warm_seeds(b"{not json").is_empty());
        assert!(parse_warm_seeds(b"{\"a\":1}").is_empty());
    }

    #[test]
    fn empty_requests_are_refused() {
        assert!(symbol_image(request("")).is_none());
        assert!(
            symbol_image(SymbolRequest {
                box_size: 0.0,
                ..request("house.fill")
            })
            .is_none()
        );
    }

    fn test_key(id: usize) -> SymbolKey {
        SymbolKey {
            name: format!("sym.{id}"),
            point_tenths: 120,
            box_tenths: 240,
            weight: SymbolWeight::Medium,
            rgba: 0xffff_ffff,
        }
    }

    fn fake_image(size: usize) -> Option<Arc<Image>> {
        Some(Arc::new(Image::from_bytes(
            gpui::ImageFormat::Png,
            vec![0u8; size],
        )))
    }

    #[test]
    fn lru_cache_evicts_only_the_oldest_entry_without_clearing_hot_items() {
        let mut cache = SymbolCache::new(4, 1024 * 1024);
        for i in 0..4 {
            cache.insert(test_key(i), fake_image(100));
        }
        assert_eq!(cache.len(), 4);
        assert!(matches!(cache.get(&test_key(0)), SymbolHit::Hit(_)));
        cache.insert(test_key(4), fake_image(100));
        assert_eq!(cache.len(), 4);
        assert!(cache.contains(&test_key(0)), "touched entry stays hot");
        assert!(
            !cache.contains(&test_key(1)),
            "least-recently-used entry is evicted"
        );
        assert!(cache.contains(&test_key(2)));
        assert!(cache.contains(&test_key(3)));
        assert!(cache.contains(&test_key(4)));
    }

    #[test]
    fn lru_cache_enforces_byte_budget_and_skips_oversized_entries() {
        let mut cache = SymbolCache::new(1024, 300);
        for i in 0..3 {
            cache.insert(test_key(i), fake_image(80));
        }
        assert_eq!(cache.len(), 3);
        assert!(cache.total_bytes() <= 300);

        cache.insert(test_key(3), fake_image(180));
        assert!(cache.total_bytes() <= 300);
        assert!(cache.contains(&test_key(3)));
        assert!(cache.contains(&test_key(2)));
        assert!(!cache.contains(&test_key(0)));
        assert!(!cache.contains(&test_key(1)));

        let before_bytes = cache.total_bytes();
        let before_len = cache.len();
        cache.insert(test_key(99), fake_image(500));
        assert!(!cache.contains(&test_key(99)));
        assert_eq!(cache.len(), before_len);
        assert_eq!(cache.total_bytes(), before_bytes);

        cache.insert(test_key(3), fake_image(40));
        assert_eq!(cache.len(), before_len);
        assert!(cache.total_bytes() < before_bytes);

        cache.insert(test_key(100), None);
        assert_eq!(cache.get(&test_key(100)), SymbolHit::Hit(None));
        assert!(cache.total_bytes() <= 300);
    }
}
