use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::RenderImage;

use super::{BACKDROP_EVICT_BATCH, BackdropKey, BlurredIcon, MAX_BACKDROPS, MAX_BLURRED_ICONS};

#[derive(Default)]
pub struct BackdropCache {
    ready: HashMap<BackdropKey, (Arc<RenderImage>, u64)>,
    pub(super) blurred: HashMap<u64, (Arc<BlurredIcon>, u64)>,
    uses: u64,
    blurring: HashSet<u64>,
    warming: HashSet<u64>,
    failed: HashSet<u64>,
    drawn: HashSet<u64>,
    retired: Vec<Arc<RenderImage>>,
}

impl BackdropCache {
    pub fn ready(&mut self, key: &BackdropKey) -> Option<Arc<RenderImage>> {
        self.uses += 1;
        let uses = self.uses;
        let found = self.ready.get_mut(key).map(|(image, used)| {
            *used = uses;
            Arc::clone(image)
        })?;
        self.blurred(key.source());
        Some(found)
    }

    pub fn is_blurring(&self) -> bool {
        !self.blurring.is_empty()
    }

    pub fn blurred(&mut self, source: u64) -> Option<Arc<BlurredIcon>> {
        self.uses += 1;
        let uses = self.uses;
        self.blurred.get_mut(&source).map(|(blurred, used)| {
            *used = uses;
            Arc::clone(blurred)
        })
    }

    pub fn begin(&mut self, source: u64) -> bool {
        self.warming.remove(&source);
        !self.blurred.contains_key(&source)
            && !self.failed.contains(&source)
            && self.blurring.insert(source)
    }

    pub fn begin_warm(&mut self, source: u64) -> bool {
        let start = self.blurring.is_empty()
            && self.blurred.len() + 1 < MAX_BLURRED_ICONS
            && self.begin(source);
        if start {
            self.warming.insert(source);
        }
        start
    }

    pub fn drew_before(&self, source: u64) -> bool {
        self.drawn.contains(&source)
    }

    pub fn abandon(&mut self, source: u64) {
        self.blurring.remove(&source);
        self.warming.remove(&source);
    }

    pub fn finish(&mut self, source: u64, blurred: Option<BlurredIcon>) {
        self.blurring.remove(&source);
        let warmed = self.warming.remove(&source);
        if warmed && blurred.is_some() && self.blurred.len() + 1 >= MAX_BLURRED_ICONS {
            return;
        }
        match blurred {
            Some(blurred) => {
                if self.blurred.len() >= MAX_BLURRED_ICONS {
                    let oldest = self
                        .blurred
                        .iter()
                        .min_by_key(|(_, (_, used))| *used)
                        .map(|(source, _)| *source);
                    if let Some(oldest) = oldest {
                        self.blurred.remove(&oldest);
                    }
                }
                self.uses += 1;
                self.blurred.insert(source, (Arc::new(blurred), self.uses));
            }
            None => {
                if self.failed.len() >= MAX_BACKDROPS {
                    self.failed.clear();
                }
                self.failed.insert(source);
            }
        }
    }

    pub fn keep(&mut self, key: BackdropKey, image: Arc<RenderImage>) {
        if self.drawn.len() >= MAX_BACKDROPS * 4 {
            self.drawn.clear();
        }
        self.drawn.insert(key.source());
        if !self.ready.contains_key(&key) && self.ready.len() >= MAX_BACKDROPS {
            self.evict_oldest_ready(BACKDROP_EVICT_BATCH);
        }
        self.uses += 1;
        if let Some((replaced, _)) = self.ready.insert(key, (image, self.uses)) {
            self.retired.push(replaced);
        }
    }

    pub fn trim_cold(&mut self, keep_recent: usize) -> usize {
        self.evict_oldest_ready(self.ready.len().saturating_sub(keep_recent))
    }

    fn evict_oldest_ready(&mut self, count: usize) -> usize {
        if count == 0 || self.ready.is_empty() {
            return 0;
        }
        let drop_count = count.min(self.ready.len());
        let mut by_use: Vec<(BackdropKey, u64)> = self
            .ready
            .iter()
            .map(|(key, (_, used))| (*key, *used))
            .collect();
        by_use.select_nth_unstable_by_key(drop_count - 1, |(_, used)| *used);
        let mut removed = 0usize;
        for (stale, _) in by_use.into_iter().take(drop_count) {
            if let Some((image, _)) = self.ready.remove(&stale) {
                self.retired.push(image);
                removed += 1;
            }
        }
        removed
    }

    pub fn has_retired(&self) -> bool {
        !self.retired.is_empty()
    }

    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }
}
