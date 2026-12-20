use std::collections::{HashMap, HashSet};

use ardia_state::WindowId;

pub(crate) const STALE_STRIP_WIDTHS_KEPT: usize = 512;

pub(super) type WidthKey = (String, u32);

#[derive(Default)]
pub(super) struct StripWidths {
    widths: HashMap<u32, HashMap<String, (f32, u64)>>,
    shown: HashMap<WindowId, Vec<WidthKey>>,
    pub(super) count: usize,
    clock: u64,
}

impl StripWidths {
    pub(super) fn width(&self, text: &str, size_bits: u32) -> Option<f32> {
        self.widths
            .get(&size_bits)
            .and_then(|by_text| by_text.get(text))
            .map(|(width, _)| *width)
    }

    pub(super) fn note(&mut self, key: WidthKey, width: f32) {
        self.clock += 1;
        let (text, size_bits) = key;
        let existed = self
            .widths
            .entry(size_bits)
            .or_default()
            .insert(text, (width, self.clock))
            .is_some();
        if !existed {
            self.count += 1;
        }
        let shown: usize = self.shown.values().map(Vec::len).sum();
        if self.count > shown + STALE_STRIP_WIDTHS_KEPT {
            self.forget_stale();
        }
    }

    pub(super) fn show(&mut self, window: &WindowId, keys: Vec<WidthKey>) {
        if self.shown.get(window) == Some(&keys) {
            return;
        }
        self.clock += 1;
        for (text, size_bits) in &keys {
            if let Some((_, used)) = self
                .widths
                .get_mut(size_bits)
                .and_then(|by_text| by_text.get_mut(text.as_str()))
            {
                *used = self.clock;
            }
        }
        self.shown.insert(window.clone(), keys);
        self.forget_stale();
    }

    pub(super) fn forget_window(&mut self, window: &WindowId) {
        if self.shown.remove(window).is_some() {
            self.forget_stale();
        }
    }

    fn forget_stale(&mut self) {
        let shown: HashSet<(&str, u32)> = self
            .shown
            .values()
            .flatten()
            .map(|(text, size_bits)| (text.as_str(), *size_bits))
            .collect();
        let mut stale: Vec<(u64, u32, String)> = Vec::new();
        for (&size_bits, by_text) in &self.widths {
            for (text, &(_, used)) in by_text {
                if !shown.contains(&(text.as_str(), size_bits)) {
                    stale.push((used, size_bits, text.clone()));
                }
            }
        }
        if stale.len() <= STALE_STRIP_WIDTHS_KEPT {
            return;
        }
        let excess = stale.len() - STALE_STRIP_WIDTHS_KEPT * 3 / 4;
        stale.sort_unstable_by_key(|(used, _, _)| *used);
        for (_, size_bits, text) in stale.into_iter().take(excess) {
            if let Some(by_text) = self.widths.get_mut(&size_bits)
                && by_text.remove(&text).is_some()
            {
                self.count = self.count.saturating_sub(1);
            }
        }
    }
}
