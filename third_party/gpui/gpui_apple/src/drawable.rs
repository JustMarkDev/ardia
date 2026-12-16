use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use std::panic::AssertUnwindSafe;

pub type Drawable = Retained<ProtocolObject<dyn CAMetalDrawable>>;

pub fn next_drawable(layer: &CAMetalLayer) -> Option<Drawable> {
    match objc2::exception::catch(AssertUnwindSafe(|| layer.nextDrawable())) {
        Ok(drawable) => drawable,
        Err(exception) => {
            log::error!("nextDrawable raised {exception:?}");
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use objc2::AnyThread;
    use objc2_metal::{MTLCreateSystemDefaultDevice, MTLPixelFormat};
    use objc2_quartz_core::CAMetalDisplayLink;

    pub(crate) fn drawable_layer() -> Option<Retained<CAMetalLayer>> {
        let device = MTLCreateSystemDefaultDevice()?;
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setDrawableSize(objc2_core_foundation::CGSize::new(16.0, 16.0));
        Some(layer)
    }

    pub(crate) fn raised(layer: &CAMetalLayer) -> Option<String> {
        objc2::exception::catch(AssertUnwindSafe(|| layer.nextDrawable()))
            .err()
            .map(|exception| format!("{exception:?}"))
    }

    #[test]
    fn a_layer_driven_by_a_display_link_gives_no_drawable_instead_of_raising() {
        if !crate::display_link::MetalFrameSource::is_available() {
            return;
        }
        let Some(layer) = drawable_layer() else {
            return;
        };
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
        link.setPaused(true);
        let reason = raised(&layer).expect("a bound layer raises");
        assert!(reason.contains("CAMetalLayerInvalidOperation"), "{reason}");
        assert!(next_drawable(&layer).is_none());
        link.invalidate();
        assert!(next_drawable(&layer).is_some());
    }
}
