use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{App, Global};

use super::{
    BudgetLease, MAX_CACHED_IMAGES_PER_OWNER, MIN_IMAGE_EVICT_AGE, PluginImageKey,
    PluginImageSource,
};

type DrawPass = (u64, u64);

struct CachedEntry {
    seq: u64,
    last_used: Instant,
    drawn: DrawPass,
    handle: PluginImageSource,
}

pub(super) enum RecordOutcome {
    Accepted(Vec<PluginImageSource>),
    Full,
}

#[derive(Default)]
pub(super) struct OwnerImageCache {
    next_seq: u64,
    order: BTreeMap<u64, PluginImageKey>,
    entries: HashMap<PluginImageKey, CachedEntry>,
    refused_this_pass: bool,
    pending_retry: Option<u64>,
}

impl OwnerImageCache {
    pub(super) fn record(
        &mut self,
        source: &PluginImageSource,
        cap: usize,
        now: Instant,
        min_age: Duration,
        drawn: DrawPass,
    ) -> RecordOutcome {
        let key = source.key();
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if let Some(entry) = self.entries.get_mut(&key) {
            self.order.remove(&entry.seq);
            entry.seq = seq;
            entry.last_used = now;
            entry.drawn = drawn;
            self.order.insert(seq, key);
            return RecordOutcome::Accepted(Vec::new());
        }
        let mut evicted = Vec::new();
        while self.entries.len() >= cap {
            let oldest_stale = self
                .order
                .first_key_value()
                .and_then(|(_, oldest_key)| self.entries.get(oldest_key))
                .is_some_and(|entry| now.saturating_duration_since(entry.last_used) >= min_age);
            if !oldest_stale {
                self.refused_this_pass = true;
                return RecordOutcome::Full;
            }
            let Some((_, oldest_key)) = self.order.pop_first() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest_key) {
                evicted.push(removed.handle);
            }
        }
        self.order.insert(seq, key.clone());
        self.entries.insert(
            key,
            CachedEntry {
                seq,
                last_used: now,
                drawn,
                handle: source.removal_handle(),
            },
        );
        RecordOutcome::Accepted(evicted)
    }

    pub(super) fn make_room(
        &mut self,
        lease: &mut BudgetLease,
        bytes: u64,
    ) -> anyhow::Result<Vec<PluginImageSource>> {
        if bytes > lease.budget.limit {
            anyhow::bail!("plugin image memory budget exceeded");
        }
        let mut state = lease.budget.state.lock();
        let mut needed = state
            .used
            .saturating_sub(lease.reserved)
            .saturating_sub(lease.budget.limit - bytes);
        let mut victims = Vec::new();
        for (seq, key) in &self.order {
            if needed == 0 {
                break;
            }
            if let Some(cost) = state.by_key.get(key) {
                victims.push((*seq, key.clone()));
                needed = needed.saturating_sub(*cost);
            }
        }
        if needed > 0 {
            anyhow::bail!("plugin image memory budget exceeded");
        }
        let evicted = victims
            .into_iter()
            .filter_map(|(seq, key)| {
                self.order.remove(&seq);
                state.release_key(&key);
                self.entries.remove(&key).map(|entry| entry.handle)
            })
            .collect();
        state.reserve(lease.budget.limit, lease.token, bytes - lease.reserved)?;
        lease.reserved = bytes;
        Ok(evicted)
    }

    pub(super) fn retry_after_pass(
        &mut self,
        pass: u64,
        idle_windows: &HashSet<u64>,
        now: Instant,
        min_age: Duration,
    ) -> Option<Duration> {
        if !std::mem::take(&mut self.refused_this_pass) || self.pending_retry.is_some() {
            return None;
        }
        let oldest = self
            .order
            .first_key_value()
            .and_then(|(_, oldest_key)| self.entries.get(oldest_key))?;
        let (window, drawn_pass) = oldest.drawn;
        if drawn_pass >= pass || idle_windows.contains(&window) {
            return None;
        }
        let wait = min_age.saturating_sub(now.saturating_duration_since(oldest.last_used));
        self.pending_retry = Some(pass);
        Some(wait)
    }

    pub(super) fn retry_due(&mut self, pass: u64) -> bool {
        if self.pending_retry != Some(pass) {
            return false;
        }
        self.pending_retry = None;
        true
    }

    pub(super) fn drain_sources(self) -> Vec<PluginImageSource> {
        self.entries
            .into_values()
            .map(|entry| entry.handle)
            .collect()
    }
}

#[derive(Default)]
pub(super) struct CachedPluginImages {
    pub(super) by_owner: HashMap<String, OwnerImageCache>,
    pass: u64,
    pass_windows: HashSet<u64>,
}

impl Global for CachedPluginImages {}

impl CachedPluginImages {
    pub(super) fn register(
        &mut self,
        owner: &str,
        source: &PluginImageSource,
        now: Instant,
        window: u64,
    ) -> (RecordOutcome, bool) {
        let opens_pass = self.pass_windows.insert(window) && self.pass_windows.len() == 1;
        let drawn = (window, self.pass);
        let outcome = self.by_owner.entry(owner.to_owned()).or_default().record(
            source,
            MAX_CACHED_IMAGES_PER_OWNER,
            now,
            MIN_IMAGE_EVICT_AGE,
            drawn,
        );
        (outcome, opens_pass)
    }
}

pub(super) fn close_image_pass(cx: &mut App) {
    let open_windows = cx.windows();
    let now = cx.background_executor().now();
    let images = cx.default_global::<CachedPluginImages>();
    let pass = images.pass;
    images.pass += 1;
    let drew = std::mem::take(&mut images.pass_windows);
    let idle_windows: HashSet<u64> = open_windows
        .iter()
        .map(|handle| handle.window_id().as_u64())
        .filter(|window| !drew.contains(window))
        .collect();
    let retries: Vec<_> = images
        .by_owner
        .iter_mut()
        .filter_map(|(owner, cache)| {
            cache
                .retry_after_pass(pass, &idle_windows, now, MIN_IMAGE_EVICT_AGE)
                .map(|wait| (owner.clone(), wait))
        })
        .collect();
    for (owner, wait) in retries {
        crate::counted::spawn_in_app(cx, async move |cx| {
            cx.background_executor().timer(wait).await;
            cx.update(|cx| {
                let due = cx
                    .default_global::<CachedPluginImages>()
                    .by_owner
                    .get_mut(&owner)
                    .is_some_and(|cache| cache.retry_due(pass));
                if due {
                    cx.refresh_windows();
                }
            });
        })
        .detach();
    }
}
