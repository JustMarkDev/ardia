use std::sync::atomic::{AtomicBool, Ordering};

use dispatch2::{DispatchQoS, DispatchQueue, DispatchRetained, GlobalQueueIdentifier};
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
    queue(DispatchQoS::UserInitiated).exec_async(warm_primary);
}

fn queue(qos: DispatchQoS) -> DispatchRetained<DispatchQueue> {
    DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(qos))
}

const BACKGROUND_STAGES: [fn() -> anyhow::Result<()>; 2] =
    [renderer::prewarm_secondary, renderer::prewarm_deep_color];

fn warm_primary() {
    if warm(renderer::prewarm_primary) {
        queue(DispatchQoS::Utility).exec_async(|| {
            warm_background();
        });
    }
}

fn warm_background() -> bool {
    BACKGROUND_STAGES.into_iter().all(warm)
}

fn warm(step: fn() -> anyhow::Result<()>) -> bool {
    autoreleasepool(|_| match step() {
        Ok(()) => true,
        Err(problem) => {
            log::warn!("Metal prewarm failed: {problem:#}");
            false
        }
    })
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
    fn first_path_after_prewarm_builds_no_pipelines() -> anyhow::Result<()> {
        use gpui::{
            Bounds, ContentMask, DevicePixels, PaintedPath, PathBuilder, Scene, point, px, size,
        };

        assert!(
            std::thread::spawn(|| warm(renderer::prewarm_primary) && warm_background())
                .join()
                .unwrap()
        );
        let mut path = PathBuilder::fill();
        path.move_to(point(px(1.), px(1.)));
        path.line_to(point(px(15.), px(1.)));
        path.line_to(point(px(1.), px(15.)));
        path.close();
        let mut scene = Scene::default();
        scene.insert_primitive(PaintedPath::new(
            path.build().unwrap(),
            1.,
            ContentMask {
                bounds: Bounds::new(point(px(0.), px(0.)), size(px(16.), px(16.))),
            },
            gpui::red().into(),
        ));
        scene.finish();
        for deep_color in [false, true] {
            let mut renderer = renderer::new_renderer(Default::default(), false, true, deep_color)?;
            let image =
                renderer.render_scene_to_image(&scene, size(DevicePixels(16), DevicePixels(16)))?;
            assert!(image.get_pixel(3, 3).0[0] > 200);
            assert_eq!(renderer.pipeline_builds(), 0);
        }
        Ok(())
    }

    #[test]
    fn first_masked_frame_after_prewarm_builds_no_pipelines() -> anyhow::Result<()> {
        use gpui::{Bounds, ContentMask, DevicePixels, ScaledPixels, Scene, point, size};
        assert!(
            std::thread::spawn(|| warm(renderer::prewarm_primary) && warm_background())
                .join()
                .unwrap()
        );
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
