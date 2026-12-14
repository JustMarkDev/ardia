use gpui_apple::display_link::MetalFrameSource as AppleFrameSource;
use objc2::MainThreadMarker;
use objc2_quartz_core::{CAMetalDisplayLinkUpdate, CAMetalLayer};
use std::{cell::Cell, sync::OnceLock};

const FRAME_LATENCY_ENV: &str = "ARDIA_GPUI_FRAME_LATENCY";
const DEFAULT_FRAME_LATENCY: f32 = 2.0;

fn metal_display_link_enabled(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

/// How many refreshes ahead each frame targets, read once per process.
///
/// Two frames by default, as upstream; `ARDIA_GPUI_FRAME_LATENCY` overrides it within the
/// one to three frames `CAMetalDisplayLink` accepts.
pub fn preferred_frame_latency() -> f32 {
    static LATENCY: OnceLock<f32> = OnceLock::new();
    *LATENCY.get_or_init(|| parse_frame_latency(std::env::var(FRAME_LATENCY_ENV).ok().as_deref()))
}

fn parse_frame_latency(value: Option<&str>) -> f32 {
    value
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|latency| latency.is_finite())
        .map_or(DEFAULT_FRAME_LATENCY, |latency| latency.clamp(1.0, 3.0))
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
        callback: impl Fn(&CAMetalDisplayLinkUpdate) + 'static,
    ) -> Option<Self> {
        if !Self::is_available() {
            return None;
        }
        let inner = AppleFrameSource::new_with_frame_latency(
            layer,
            main_thread,
            Some(preferred_frame_latency()),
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

    pub fn frame_latency(&self) -> f32 {
        self.inner.frame_latency()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_latency_defaults_to_two_frames_and_clamps_overrides() {
        assert_eq!(parse_frame_latency(None), 2.0);
        assert_eq!(parse_frame_latency(Some("1")), 1.0);
        assert_eq!(parse_frame_latency(Some(" 1.5 ")), 1.5);
        assert_eq!(parse_frame_latency(Some("0")), 1.0);
        assert_eq!(parse_frame_latency(Some("9")), 3.0);
        assert_eq!(parse_frame_latency(Some("NaN")), 2.0);
        assert_eq!(parse_frame_latency(Some("fast")), 2.0);
    }

    #[test]
    fn only_zero_forces_core_video() {
        assert!(metal_display_link_enabled(None));
        assert!(metal_display_link_enabled(Some("1")));
        assert!(!metal_display_link_enabled(Some("0")));
        assert!(!metal_display_link_enabled(Some(" 0 ")));
    }
}
