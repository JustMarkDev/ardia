use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::theme_look::{self, LOOK_KEYS, ThemeLook};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    look: Map<String, Value>,
    scales: [Option<f32>; 4],
}

const MOTION: [(&str, f32, f32); 3] = [
    ("durationScale", 0.0, 3.0),
    ("responseScale", 0.5, 2.0),
    ("dampingScale", 0.75, 1.5),
];

static SCALES: [AtomicU32; 4] = [const { AtomicU32::new(1.0_f32.to_bits()) }; 4];

fn scale(index: usize) -> f32 {
    f32::from_bits(SCALES[index].load(Ordering::Relaxed))
}

pub fn spacing(value: f32) -> f32 {
    value * scale(3)
}

pub fn transition(duration: Duration) -> Duration {
    let factor = scale(0);
    if factor == 1.0 {
        duration
    } else {
        Duration::try_from_secs_f64(duration.as_secs_f64() * f64::from(factor))
            .unwrap_or(Duration::MAX)
    }
}

pub fn response(seconds: f64) -> f64 {
    seconds * f64::from(scale(1))
}

pub fn damping(ratio: f64) -> f64 {
    crate::motion::scaled_damping_ratio(ratio, f64::from(scale(2)))
}

fn merge(target: &mut Map<String, Value>, source: &Map<String, Value>) {
    for (key, value) in source {
        match (target.get_mut(key), value) {
            (Some(Value::Object(below)), Value::Object(above)) => merge(below, above),
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

impl Style {
    pub fn parse(spec: &Map<String, Value>, problems: &mut Vec<String>) -> Self {
        let mut style = Self::default();
        for key in LOOK_KEYS {
            if let Some(value) = spec.get(key) {
                style.look.insert(key.to_owned(), value.clone());
            }
        }
        theme_look::parse_look("theme", &style.look, problems);
        if let Some(value) = spec.get("spacingScale") {
            match value.as_f64().filter(|v| (0.75..=1.5).contains(v)) {
                Some(v) => style.scales[3] = Some(v as f32),
                None => problems.push("spacingScale must be a number from 0.75 to 1.5".into()),
            }
        }
        if let Some(motion) = spec.get("motion") {
            let Some(fields) = motion.as_object() else {
                problems.push("motion must be an object".into());
                return style;
            };
            for (key, value) in fields {
                let Some((index, &(_, min, max))) = MOTION
                    .iter()
                    .enumerate()
                    .find(|(_, (name, _, _))| *name == key)
                else {
                    problems.push(format!("motion.{key} isn't a motion token"));
                    continue;
                };
                match value
                    .as_f64()
                    .map(|v| v as f32)
                    .filter(|v| (min..=max).contains(v))
                {
                    Some(v) => style.scales[index] = Some(v),
                    None => {
                        problems.push(format!("motion.{key} must be a number from {min} to {max}"))
                    }
                }
            }
        }
        style
    }

    pub fn is_empty(&self) -> bool {
        self.look.is_empty() && self.scales.iter().all(Option::is_none)
    }

    pub fn take_radii(&mut self) -> Vec<(String, f32)> {
        let Some(Value::Object(radii)) = self
            .look
            .get_mut("metrics")
            .and_then(Value::as_object_mut)
            .and_then(|metrics| metrics.remove("radius"))
        else {
            return Vec::new();
        };
        self.look
            .retain(|_, v| v.as_object().is_none_or(|fields| !fields.is_empty()));
        radii
            .into_iter()
            .filter_map(|(name, value)| value.as_f64().map(|v| (name, v as f32)))
            .collect()
    }

    pub(crate) fn layer(&mut self, above: &Self) {
        merge(&mut self.look, &above.look);
        for (below, value) in self.scales.iter_mut().zip(above.scales) {
            if value.is_some() {
                *below = value;
            }
        }
    }

    pub(crate) fn apply(&self, base: Option<&ThemeLook>) -> Option<ThemeLook> {
        if self.look.is_empty() {
            return base.cloned();
        }
        let mut look = base.cloned().unwrap_or_default();
        theme_look::apply_look(&mut look, &self.look, |_| {});
        (look != ThemeLook::default()).then_some(look)
    }

    pub(crate) fn publish_scales(&self) {
        for (scale, value) in SCALES.iter().zip(self.scales) {
            scale.store(value.unwrap_or(1.).to_bits(), Ordering::Relaxed);
        }
    }
}
