use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::autoreleasepool;

use crate::renderer;

const KILL_SWITCH: &str = "ARDIA_GPUI_PREWARM";

static STARTED: AtomicBool = AtomicBool::new(false);

fn allowed_by(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("0" | "false" | "off" | "no"))
}

fn claim(started: &AtomicBool) -> bool {
    !started.swap(true, Ordering::AcqRel)
}

pub fn start() {
    if !allowed_by(std::env::var(KILL_SWITCH).ok().as_deref()) || !claim(&STARTED) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("gpui-metal-prewarm".into())
        .spawn(warm);
    if let Err(problem) = spawned {
        log::warn!("couldn't start the Metal prewarm thread: {problem}");
    }
}

fn warm() {
    autoreleasepool(|_| {
        if let Err(problem) = renderer::prewarm() {
            log::warn!("Metal prewarm failed: {problem:#}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prewarm_is_on_unless_switched_off() {
        assert!(allowed_by(None));
        assert!(allowed_by(Some("1")));
        assert!(allowed_by(Some("")));
        for off in ["0", "false", "off", "no", " 0 "] {
            assert!(!allowed_by(Some(off)), "{off:?} should switch prewarm off");
        }
    }

    #[test]
    fn prewarm_starts_once() {
        let started = AtomicBool::new(false);
        assert!(claim(&started));
        assert!(!claim(&started));
        assert!(!claim(&started));
    }
    #[test]
    fn first_masked_frame_after_prewarm_builds_no_pipelines() -> anyhow::Result<()> {
        use gpui::{Bounds, ContentMask, DevicePixels, ScaledPixels, Scene, point, size};
        std::thread::spawn(warm).join().unwrap();
        let bounds = Bounds::new(
            point(ScaledPixels(0.), ScaledPixels(0.)),
            size(ScaledPixels(16.), ScaledPixels(16.)),
        );
        let mut scene = Scene::default();
        scene.push_group(0.5);
        scene.push_group(0.5);
        scene.insert_primitive(gpui::PaintNativeView::new(
            gpui::NativeViewId::for_test(7),
            gpui::HitboxId::placeholder(),
            bounds,
            ContentMask { bounds },
            gpui::transparent_black(),
        ));
        scene.pop_group();
        scene.pop_group();
        scene.finish();
        for deep_color in [false, true] {
            let mut renderer = renderer::new_renderer(Default::default(), false, true, deep_color)?;
            renderer.render_scene_to_image(&scene, size(DevicePixels(16), DevicePixels(16)))?;
            assert_eq!(renderer.pipeline_builds(), 0);
        }
        Ok(())
    }
}
