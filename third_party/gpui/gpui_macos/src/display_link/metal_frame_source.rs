use gpui_apple::display_link::MetalFrameSource as AppleFrameSource;
use objc2::MainThreadMarker;
use objc2_quartz_core::{CAMetalDisplayLinkUpdate, CAMetalLayer};
use std::{cell::Cell, sync::OnceLock};

const FRAME_LATENCY_ENV: &str = "ARDIA_GPUI_FRAME_LATENCY";

fn metal_display_link_enabled(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

fn preferred_frame_latency(refresh_interval: f64) -> f32 {
    static OVERRIDE: OnceLock<Option<f32>> = OnceLock::new();
    let latency = OVERRIDE
        .get_or_init(|| parse_frame_latency(std::env::var(FRAME_LATENCY_ENV).ok().as_deref()));
    frame_latency(*latency, refresh_interval)
}

fn frame_latency(latency: Option<f32>, refresh_interval: f64) -> f32 {
    latency.unwrap_or(
        if gpui_apple::metal_renderer::is_standard_refresh_interval(refresh_interval) {
            2.0
        } else {
            1.0
        },
    )
}

fn parse_frame_latency(value: Option<&str>) -> Option<f32> {
    value?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| matches!(*value, 1.0 | 2.0))
}

pub struct MetalFrameSource {
    inner: AppleFrameSource,
    paused: Cell<bool>,
}

impl MetalFrameSource {
    pub fn is_available() -> bool {
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            metal_display_link_enabled(
                std::env::var("ARDIA_GPUI_METAL_DISPLAY_LINK")
                    .ok()
                    .as_deref(),
            ) && AppleFrameSource::is_available()
        })
    }

    pub fn new(
        layer: &CAMetalLayer,
        main_thread: MainThreadMarker,
        refresh_interval: f64,
        callback: impl Fn(&CAMetalDisplayLinkUpdate) + 'static,
    ) -> Option<Self> {
        if !Self::is_available() {
            return None;
        }
        let inner = AppleFrameSource::new_with_frame_latency(
            layer,
            main_thread,
            Some(preferred_frame_latency(refresh_interval)),
            callback,
        )?;
        inner.set_paused(true);
        Some(Self {
            inner,
            paused: Cell::new(true),
        })
    }

    pub fn set_paused(&self, paused: bool) {
        if self.paused.replace(paused) != paused {
            self.inner.set_paused(paused);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.get()
    }

    pub fn set_refresh_interval(&self, interval: f64) {
        let latency = preferred_frame_latency(interval);
        if self.frame_latency() != latency {
            self.inner.set_frame_latency(latency);
        }
    }

    pub fn frame_latency(&self) -> f32 {
        self.inner.frame_latency()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_follows_the_window_display_unless_explicitly_overridden() {
        for hz in [24.0, 59.94, 60.0, 60.5] {
            assert_eq!(frame_latency(None, 1.0 / hz), 2.0);
            assert_eq!(
                frame_latency(parse_frame_latency(Some(" 1 ")), 1.0 / hz),
                1.0
            );
        }
        for interval in [
            0.,
            -1.,
            f64::NAN,
            f64::INFINITY,
            1. / 60.51,
            1. / 61.,
            1. / 90.,
            1. / 120.,
        ] {
            assert_eq!(frame_latency(None, interval), 1.0);
            assert_eq!(frame_latency(parse_frame_latency(Some("2")), interval), 2.0);
        }
        for value in ["0", "1.5", "3", "NaN", "fast"] {
            assert_eq!(parse_frame_latency(Some(value)), None);
        }
    }

    #[test]
    fn only_zero_forces_core_video() {
        assert!(metal_display_link_enabled(None));
        assert!(metal_display_link_enabled(Some("1")));
        assert!(!metal_display_link_enabled(Some("0")));
        assert!(!metal_display_link_enabled(Some(" 0 ")));
    }
}
