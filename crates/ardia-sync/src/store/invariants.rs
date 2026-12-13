use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use super::codec::{FORMAT, SnapshotBodyRef, SnapshotHeader, doc_value, encoded_len};
use super::durable::MAX_WRITE;
use super::model::Head;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    pub invariant: u8,
    pub detail: String,
}

impl Broken {
    pub fn new(invariant: u8, detail: impl Into<String>) -> Broken {
        Broken {
            invariant,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invariant {}: {}", self.invariant, self.detail)
    }
}

pub fn links_are_whole(head: &Head) -> Result<(), Broken> {
    let mut sync_ids = BTreeSet::new();
    for (profile, link) in &head.doc.profiles {
        if !sync_ids.insert(link.sync_id.clone()) {
            return Err(Broken::new(
                7,
                format!("two links to {} ({profile})", link.sync_id),
            ));
        }
    }
    if head.locked || !head.enabled() {
        return Ok(());
    }
    let wanted: BTreeMap<String, Option<String>> = head
        .doc
        .profiles
        .values()
        .flat_map(|link| {
            let sgen = link
                .extra
                .get("scopeGen")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            [
                (format!("p:{}", link.sync_id), sgen.clone()),
                (format!("p:{}:h", link.sync_id), sgen),
            ]
        })
        .collect();
    for (scope, sgen) in &wanted {
        let held = head.sgens.get(scope);
        match (held, sgen) {
            (None, _) if !head.scopes.contains_key(scope) => {}
            (Some(held), Some(sgen)) if held != sgen => {
                return Err(Broken::new(
                    7,
                    format!("{scope}'s link names {sgen} but its scope is {held}"),
                ));
            }
            _ => {}
        }
    }
    for scope in head.scopes.keys() {
        if scope.starts_with("p:") && !wanted.contains_key(scope) {
            return Err(Broken::new(7, format!("{scope} has no link")));
        }
        if !head.sgens.contains_key(scope) {
            return Err(Broken::new(7, format!("{scope} has no scope generation")));
        }
    }
    Ok(())
}

pub fn setup_matches_device(head: &Head) -> Result<(), Broken> {
    if head.setup.is_some() != head.device.is_some() {
        return Err(Broken::new(6, "a setup without a device, or the reverse"));
    }
    if head.setup.is_none() && !head.scopes.is_empty() {
        return Err(Broken::new(9, "sync is off but scopes are still held"));
    }
    if head.doc.enabled && head.setup.is_none() {
        return Err(Broken::new(6, "the doc is on but no setup is committed"));
    }
    Ok(())
}

pub fn after_commit(head: &Head) -> Result<(), Broken> {
    setup_matches_device(head)?;
    links_are_whole(head)
}

fn snapshot_len_at(head: &Head, generation: u64) -> Option<u64> {
    let header = SnapshotHeader {
        v: FORMAT,
        kind: "snapshot".into(),
        generation,
        setup: head.setup.clone(),
        device: head.device.clone(),
        doc: doc_value(&head.doc),
        effects: (*head.effects).clone(),
    };
    let body = head.setup.is_some().then_some(SnapshotBodyRef {
        clock: head.clock.as_deref(),
        scopes: &head.scopes,
        sgens: &head.sgens,
    });
    encoded_len(&header, body.as_ref())
}

pub fn snapshot_len_of(head: &Head) -> Option<u64> {
    snapshot_len_at(head, head.id.generation)
}

pub fn next_snapshot_len_of(head: &Head) -> Option<u64> {
    snapshot_len_at(head, head.id.generation.saturating_add(1))
}

pub fn bounded_applying(head: &Head, max_batches_per_prefix: usize) -> Result<(), Broken> {
    for (scope, state) in head.scopes.iter() {
        let mut per_prefix: HashMap<&str, usize> = HashMap::new();
        for batch in state.applying.iter().flatten().filter(|b| b.ok.is_none()) {
            let count = per_prefix.entry(batch.p.as_str()).or_insert(0);
            *count += 1;
            if *count > max_batches_per_prefix {
                return Err(Broken::new(
                    10,
                    format!(
                        "{scope} holds {count} active applying batches for prefix {} (limit {max_batches_per_prefix})",
                        batch.p
                    ),
                ));
            }
        }
    }
    let Some(bytes) = next_snapshot_len_of(head) else {
        return Err(Broken::new(10, "snapshot length could not be measured"));
    };
    if bytes > MAX_WRITE {
        return Err(Broken::new(
            10,
            format!("next compacted snapshot length {bytes} exceeds write cap {MAX_WRITE}"),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrowthSample {
    pub cycle: usize,
    pub applying_batches: usize,
    pub applying_steps: usize,
    pub active_applying_batches: usize,
    pub active_applying_steps: usize,
    pub max_active_batches_per_prefix: usize,
    pub unapplied_keys: usize,
    pub outbox_ops: usize,
    pub journal_files: usize,
    pub snapshot_bytes: u64,
    pub store_files: usize,
    pub store_bytes: u64,
    pub vault_files: usize,
    pub vault_bytes: u64,
}

fn dir_usage(root: &Path, allow_missing: bool) -> std::io::Result<(usize, u64)> {
    match std::fs::symlink_metadata(root) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotADirectory,
                format!("{} is not a directory", root.display()),
            ));
        }
        Err(err) if allow_missing && err.kind() == std::io::ErrorKind::NotFound => {
            return Ok((0, 0));
        }
        Err(err) => return Err(err),
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                files += 1;
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    Ok((files, bytes))
}

impl GrowthSample {
    pub fn try_measure(
        cycle: usize,
        head: &Head,
        store_dir: &Path,
        vault_dir: Option<&Path>,
    ) -> std::io::Result<GrowthSample> {
        let mut applying_batches = 0usize;
        let mut applying_steps = 0usize;
        let mut active_applying_batches = 0usize;
        let mut active_applying_steps = 0usize;
        let mut max_active_batches_per_prefix = 0usize;
        let mut unapplied_keys = 0usize;
        let mut outbox_ops = 0usize;
        let mut journal_files = 0usize;
        for state in head.scopes.values() {
            let mut per_prefix: HashMap<&str, usize> = HashMap::new();
            for batch in state.applying.iter().flatten() {
                applying_batches += 1;
                applying_steps += batch.k.len();
                if batch.ok.is_none() {
                    active_applying_batches += 1;
                    active_applying_steps += batch.k.len();
                    let count = per_prefix.entry(batch.p.as_str()).or_insert(0);
                    *count += 1;
                    max_active_batches_per_prefix = max_active_batches_per_prefix.max(*count);
                }
            }
            unapplied_keys += state.unapplied.len();
            outbox_ops += state.outbox.len();
            journal_files += state.journal.as_ref().map_or(0, Vec::len);
        }
        let snapshot_bytes = snapshot_len_of(head).unwrap_or(u64::MAX);
        let (store_files, store_bytes) = dir_usage(store_dir, false)?;
        let (vault_files, vault_bytes) = match vault_dir {
            Some(dir) => dir_usage(dir, true)?,
            None => (0, 0),
        };
        Ok(GrowthSample {
            cycle,
            applying_batches,
            applying_steps,
            active_applying_batches,
            active_applying_steps,
            max_active_batches_per_prefix,
            unapplied_keys,
            outbox_ops,
            journal_files,
            snapshot_bytes,
            store_files,
            store_bytes,
            vault_files,
            vault_bytes,
        })
    }

    pub fn measure(
        cycle: usize,
        head: &Head,
        store_dir: &Path,
        vault_dir: Option<&Path>,
    ) -> GrowthSample {
        GrowthSample::try_measure(cycle, head, store_dir, vault_dir)
            .expect("growth sample directories should be readable")
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GrowthLimits {
    pub settle_after: usize,
    pub max_batches_per_prefix: usize,
    pub max_applying_steps: Option<usize>,
    pub exact_steady_snapshot: bool,
    pub max_snapshot_ratio: f64,
    pub max_store_bytes_ratio: f64,
    pub max_store_files_growth: usize,
    pub max_vault_files_growth: usize,
    pub max_vault_bytes_ratio: f64,
}

impl GrowthLimits {
    pub fn strict_settled(settle_after: usize, max_batches_per_prefix: usize) -> GrowthLimits {
        GrowthLimits {
            settle_after,
            max_batches_per_prefix,
            max_applying_steps: None,
            exact_steady_snapshot: true,
            max_snapshot_ratio: 1.0,
            max_store_bytes_ratio: 1.0,
            max_store_files_growth: 0,
            max_vault_files_growth: 0,
            max_vault_bytes_ratio: 1.0,
        }
    }

    pub fn relaunch_bounded(settle_after: usize, max_batches_per_prefix: usize) -> GrowthLimits {
        GrowthLimits {
            settle_after,
            max_batches_per_prefix,
            max_applying_steps: None,
            exact_steady_snapshot: false,
            max_snapshot_ratio: 1.1,
            max_store_bytes_ratio: 1.1,
            max_store_files_growth: 2,
            max_vault_files_growth: 0,
            max_vault_bytes_ratio: 1.0,
        }
    }
}

fn scaled_cap(base: u64, ratio: f64) -> u64 {
    if ratio <= 1.0 {
        base
    } else {
        ((base as f64) * ratio).ceil() as u64
    }
}

pub fn check_growth_bound(samples: &[GrowthSample], limits: &GrowthLimits) -> Result<(), Broken> {
    if samples.is_empty() {
        return Err(Broken::new(10, "no growth samples were recorded"));
    }
    let mut baseline: Option<&GrowthSample> = None;
    let mut prev_cycle: Option<usize> = None;
    let mut compared = 0usize;
    for sample in samples {
        if let Some(prev) = prev_cycle
            && sample.cycle <= prev
        {
            return Err(Broken::new(
                10,
                format!(
                    "growth sample cycle {} is not strictly greater than previous cycle {prev}",
                    sample.cycle
                ),
            ));
        }
        prev_cycle = Some(sample.cycle);
        if sample.max_active_batches_per_prefix > limits.max_batches_per_prefix {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} reached {} active applying batches for one prefix (limit {})",
                    sample.cycle,
                    sample.max_active_batches_per_prefix,
                    limits.max_batches_per_prefix
                ),
            ));
        }
        if let Some(max_steps) = limits.max_applying_steps
            && sample.active_applying_steps > max_steps
        {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} held {} active applying steps (limit {max_steps})",
                    sample.cycle, sample.active_applying_steps
                ),
            ));
        }
        if sample.snapshot_bytes > MAX_WRITE {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} snapshot_bytes {} exceeded write cap {MAX_WRITE}",
                    sample.cycle, sample.snapshot_bytes
                ),
            ));
        }
        if sample.cycle == limits.settle_after {
            baseline = Some(sample);
        }
        let Some(base) = baseline else {
            continue;
        };
        if sample.cycle <= limits.settle_after {
            continue;
        }
        compared += 1;
        if sample.applying_batches > base.applying_batches {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} applying_batches grew from {} to {}",
                    sample.cycle, base.applying_batches, sample.applying_batches
                ),
            ));
        }
        if sample.active_applying_batches > base.active_applying_batches {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} active_applying_batches grew from {} to {}",
                    sample.cycle, base.active_applying_batches, sample.active_applying_batches
                ),
            ));
        }
        if sample.applying_steps > base.applying_steps {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} applying_steps grew from {} to {}",
                    sample.cycle, base.applying_steps, sample.applying_steps
                ),
            ));
        }
        if sample.active_applying_steps > base.active_applying_steps {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} active_applying_steps grew from {} to {}",
                    sample.cycle, base.active_applying_steps, sample.active_applying_steps
                ),
            ));
        }
        if sample.unapplied_keys > base.unapplied_keys {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} unapplied_keys grew from {} to {}",
                    sample.cycle, base.unapplied_keys, sample.unapplied_keys
                ),
            ));
        }
        if sample.outbox_ops > base.outbox_ops {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} outbox_ops grew from {} to {}",
                    sample.cycle, base.outbox_ops, sample.outbox_ops
                ),
            ));
        }
        if sample.journal_files > base.journal_files {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} journal_files grew from {} to {}",
                    sample.cycle, base.journal_files, sample.journal_files
                ),
            ));
        }
        if limits.exact_steady_snapshot {
            if sample.snapshot_bytes != base.snapshot_bytes {
                return Err(Broken::new(
                    10,
                    format!(
                        "cycle {} snapshot_bytes drifted from {} to {}",
                        sample.cycle, base.snapshot_bytes, sample.snapshot_bytes
                    ),
                ));
            }
        } else {
            let cap = scaled_cap(base.snapshot_bytes, limits.max_snapshot_ratio);
            if sample.snapshot_bytes > cap {
                return Err(Broken::new(
                    10,
                    format!(
                        "cycle {} snapshot_bytes grew from {} to {} (cap {cap})",
                        sample.cycle, base.snapshot_bytes, sample.snapshot_bytes
                    ),
                ));
            }
        }
        let store_cap = scaled_cap(base.store_bytes, limits.max_store_bytes_ratio);
        if sample.store_bytes > store_cap {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} store_bytes grew from {} to {} (cap {store_cap})",
                    sample.cycle, base.store_bytes, sample.store_bytes
                ),
            ));
        }
        let files_cap = base
            .store_files
            .saturating_add(limits.max_store_files_growth);
        if sample.store_files > files_cap {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} store_files grew from {} to {} (cap {files_cap})",
                    sample.cycle, base.store_files, sample.store_files
                ),
            ));
        }
        let vault_files_cap = base
            .vault_files
            .saturating_add(limits.max_vault_files_growth);
        if sample.vault_files > vault_files_cap {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} vault_files grew from {} to {} (cap {vault_files_cap})",
                    sample.cycle, base.vault_files, sample.vault_files
                ),
            ));
        }
        let vault_bytes_cap = scaled_cap(base.vault_bytes, limits.max_vault_bytes_ratio);
        if sample.vault_bytes > vault_bytes_cap {
            return Err(Broken::new(
                10,
                format!(
                    "cycle {} vault_bytes grew from {} to {} (cap {vault_bytes_cap})",
                    sample.cycle, base.vault_bytes, sample.vault_bytes
                ),
            ));
        }
    }
    if baseline.is_none() {
        return Err(Broken::new(
            10,
            format!(
                "growth samples never reached settle_after cycle {}",
                limits.settle_after
            ),
        ));
    }
    if compared == 0 {
        return Err(Broken::new(
            10,
            format!(
                "no growth samples after settle_after cycle {} were compared",
                limits.settle_after
            ),
        ));
    }
    Ok(())
}
