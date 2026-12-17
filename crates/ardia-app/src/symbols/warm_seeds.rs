use std::time::Duration;

use ardia_ui::icon_picker::symbols::SymbolWeight;
use ardia_ui::primitives::symbol_glyphs::MaskSeed;
use parking_lot::{Condvar, Mutex};

use super::WARM_LIMIT;

pub const WARM_BEFORE_FIRST_WINDOWS: usize = 16;
pub const REST_WAITS_AT_MOST: Duration = Duration::from_secs(2);

pub struct LaunchGate {
    shown: Mutex<bool>,
    wake: Condvar,
}

impl LaunchGate {
    pub const fn new() -> Self {
        Self {
            shown: parking_lot::const_mutex(false),
            wake: Condvar::new(),
        }
    }

    pub fn open(&self) {
        *self.shown.lock() = true;
        self.wake.notify_all();
    }

    pub fn wait(&self, limit: Duration) -> bool {
        let mut shown = self.shown.lock();
        self.wake.wait_while_for(&mut shown, |shown| !*shown, limit);
        *shown
    }
}

pub static FIRST_WINDOWS: LaunchGate = LaunchGate::new();

pub fn first_windows_shown() {
    FIRST_WINDOWS.open();
}

pub fn warm_in_launch_order(
    seeds: &[MaskSeed],
    gate: &LaunchGate,
    limit: Duration,
    warm: impl Fn(&[MaskSeed]) -> usize,
) -> usize {
    let (first, rest) = seeds.split_at(seeds.len().min(WARM_BEFORE_FIRST_WINDOWS));
    let warmed = warm(first);
    if rest.is_empty() {
        return warmed;
    }
    gate.wait(limit);
    warmed + warm(rest)
}

fn seed_weight(value: u64) -> Option<SymbolWeight> {
    [
        SymbolWeight::Regular,
        SymbolWeight::Medium,
        SymbolWeight::Semibold,
        SymbolWeight::Bold,
    ]
    .into_iter()
    .find(|weight| u64::from(weight.value()) == value)
}

pub fn parse_warm_seeds(bytes: &[u8]) -> Vec<MaskSeed> {
    let Ok(serde_json::Value::Array(rows)) = serde_json::from_slice(bytes) else {
        return Vec::new();
    };
    rows.iter()
        .take(WARM_LIMIT)
        .filter_map(|row| {
            let [name, point, weight, scale, fit] = row.as_array()?.as_slice() else {
                return None;
            };
            let number = |value: &serde_json::Value| {
                value
                    .as_f64()
                    .map(|n| n as f32)
                    .filter(|n| n.is_finite() && *n > 0.0 && *n <= 512.0)
            };
            let name = name
                .as_str()
                .filter(|name| !name.is_empty() && name.len() <= 128)?;
            Some(MaskSeed {
                name: name.to_owned(),
                point_size: number(point)?,
                weight: seed_weight(weight.as_u64()?)?,
                scale: number(scale).filter(|scale| *scale <= 8.0)?,
                fit: number(fit).filter(|fit| *fit <= 1.0)?,
            })
        })
        .collect()
}

pub fn warm_seeds_json(seeds: &[MaskSeed]) -> Vec<u8> {
    let rows: Vec<serde_json::Value> = seeds
        .iter()
        .map(|seed| {
            serde_json::json!([
                seed.name,
                seed.point_size,
                seed.weight.value(),
                seed.scale,
                seed.fit
            ])
        })
        .collect();
    serde_json::to_vec(&rows).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeds(count: usize) -> Vec<MaskSeed> {
        (0..count)
            .map(|index| MaskSeed {
                name: format!("symbol.{index}"),
                point_size: 13.0,
                weight: SymbolWeight::Regular,
                scale: 2.0,
                fit: 1.0,
            })
            .collect()
    }

    #[test]
    fn launch_warms_sixteen_masks_then_waits_for_the_first_windows_before_the_rest() {
        let gate = LaunchGate::new();
        let all = seeds(20);
        let (first_done, first_warmed) = std::sync::mpsc::channel();
        let batches = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            let warming = scope.spawn(|| {
                warm_in_launch_order(&all, &gate, Duration::from_secs(3600), |batch| {
                    let opened = *gate.shown.lock();
                    batches.lock().push((batch.len(), opened));
                    let _ = first_done.send(());
                    batch.len()
                })
            });
            first_warmed.recv().expect("the first batch warms");
            gate.open();
            assert_eq!(warming.join().expect("warming finishes"), 20);
        });
        assert_eq!(*batches.lock(), vec![(16, false), (4, true)]);
    }

    #[test]
    fn a_short_seed_list_never_waits_and_a_closed_gate_only_delays_the_rest() {
        let gate = LaunchGate::new();
        let warmed = warm_in_launch_order(&seeds(5), &gate, Duration::from_secs(3600), |batch| {
            batch.len()
        });
        assert_eq!(warmed, 5);
        let batches = Mutex::new(Vec::new());
        let warmed = warm_in_launch_order(&seeds(40), &gate, Duration::from_millis(5), |batch| {
            batches.lock().push(batch.len());
            batch.len()
        });
        assert_eq!(warmed, 40);
        assert_eq!(*batches.lock(), vec![16, 24]);
        assert!(!gate.wait(Duration::ZERO));
    }
}
