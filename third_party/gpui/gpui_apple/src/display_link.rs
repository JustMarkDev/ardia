use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, ProtocolObject},
};
use objc2_foundation::{
    NSObject, NSObjectProtocol, NSOperationQueue, NSProcessInfo, NSRunLoop, NSRunLoopCommonModes,
};
use objc2_quartz_core::{
    CAMetalDisplayLink, CAMetalDisplayLinkDelegate, CAMetalDisplayLinkUpdate, CAMetalLayer,
};
use std::{
    cell::{Cell, RefCell},
    sync::OnceLock,
};

const MIN_MACOS_MAJOR_FOR_METAL_DISPLAY_LINK: isize = 15;

fn supports_metal_display_link(macos: bool, major: isize) -> bool {
    if macos {
        major >= MIN_MACOS_MAJOR_FOR_METAL_DISPLAY_LINK
    } else {
        major >= 17
    }
}

struct CallbackGuard<'a> {
    in_callback: &'a Cell<bool>,
    previous: bool,
}

impl<'a> CallbackGuard<'a> {
    fn enter(in_callback: &'a Cell<bool>) -> Self {
        Self {
            in_callback,
            previous: in_callback.replace(true),
        }
    }
}

impl Drop for CallbackGuard<'_> {
    fn drop(&mut self) {
        self.in_callback.set(self.previous);
    }
}

struct MetalDisplayLinkDelegateIvars {
    in_callback: Cell<bool>,
    callback: Box<dyn Fn(&CAMetalDisplayLinkUpdate)>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MetalDisplayLinkDelegateIvars]
    struct MetalDisplayLinkDelegate;

    unsafe impl NSObjectProtocol for MetalDisplayLinkDelegate {}

    unsafe impl CAMetalDisplayLinkDelegate for MetalDisplayLinkDelegate {
        #[unsafe(method(metalDisplayLink:needsUpdate:))]
        fn needs_update(&self, link: &CAMetalDisplayLink, update: &CAMetalDisplayLinkUpdate) {
            // The callback may destroy its frame source, releasing our owner's retain.
            let _link = link.retain();
            let delegate = self.retain();
            let _guard = CallbackGuard::enter(&delegate.ivars().in_callback);
            (delegate.ivars().callback)(update);
        }
    }
);

impl MetalDisplayLinkDelegate {
    fn new(
        main_thread: MainThreadMarker,
        callback: impl Fn(&CAMetalDisplayLinkUpdate) + 'static,
    ) -> Retained<Self> {
        let this = Self::alloc(main_thread).set_ivars(MetalDisplayLinkDelegateIvars {
            in_callback: Cell::new(false),
            callback: Box::new(callback),
        });
        // SAFETY: `NSObject`'s `init` is its designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// Callbacks run on the run loop the link is registered with:
/// <https://developer.apple.com/documentation/quartzcore/cametaldisplaylink>.
/// This wrapper uses the main run loop because GPUI renders on the foreground thread.
pub struct MetalFrameSource {
    link: Retained<CAMetalDisplayLink>,
    // The link holds its delegate weakly.
    delegate: Retained<MetalDisplayLinkDelegate>,
    layer: usize,
    _main_thread: MainThreadMarker,
}

impl MetalFrameSource {
    pub fn is_available() -> bool {
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            let version = NSProcessInfo::processInfo().operatingSystemVersion();
            supports_metal_display_link(cfg!(target_os = "macos"), version.majorVersion)
                && AnyClass::get(c"CAMetalDisplayLink").is_some()
        })
    }

    /// Starts delivering updates for `layer`, or returns `None` where
    /// `CAMetalDisplayLink` is unavailable.
    pub fn new(
        layer: &CAMetalLayer,
        main_thread: MainThreadMarker,
        callback: impl Fn(&CAMetalDisplayLinkUpdate) + 'static,
    ) -> Option<Self> {
        Self::new_with_frame_latency(layer, main_thread, None, callback)
    }

    pub fn new_with_frame_latency(
        layer: &CAMetalLayer,
        main_thread: MainThreadMarker,
        frame_latency: Option<f32>,
        callback: impl Fn(&CAMetalDisplayLinkUpdate) + 'static,
    ) -> Option<Self> {
        if !Self::is_available() {
            return None;
        }
        let delegate = MetalDisplayLinkDelegate::new(main_thread, callback);
        let link = display_link_for_layer(layer, frame_latency);
        link.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The default range follows the display and system power policy:
        // https://developer.apple.com/documentation/quartzcore/cametaldisplaylink/preferredframeraterange
        // SAFETY: the retained marker confines the source to the main thread,
        // and the main run loop outlives the source.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        Some(Self {
            link,
            delegate,
            layer: layer_key(layer),
            _main_thread: main_thread,
        })
    }

    /// A paused link delivers no updates and acquires no drawables.
    pub fn set_paused(&self, paused: bool) {
        self.link.setPaused(paused);
    }

    pub fn set_frame_latency(&self, latency: f32) {
        self.link.setPreferredFrameLatency(latency);
    }

    pub fn frame_latency(&self) -> f32 {
        self.link.preferredFrameLatency()
    }

    pub fn is_paused(&self) -> bool {
        self.link.isPaused()
    }
}

impl Drop for MetalFrameSource {
    fn drop(&mut self) {
        let layer = self.layer;
        detach(
            &self.link,
            self.delegate.ivars().in_callback.get(),
            |link| {
                let retiring = Cell::new(Some(RetiringLink::new(link, layer)));
                let invalidate = RcBlock::new(move || drop(retiring.take()));
                unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&invalidate) };
            },
        );
    }
}

thread_local! {
    static RETIRING_LAYERS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

fn layer_key(layer: &CAMetalLayer) -> usize {
    std::ptr::from_ref(layer) as usize
}

pub fn is_bound_to_retiring_link(layer: &CAMetalLayer) -> bool {
    let layer = layer_key(layer);
    RETIRING_LAYERS.with_borrow(|layers| layers.contains(&layer))
}

struct RetiringLink {
    link: Retained<CAMetalDisplayLink>,
    layer: usize,
}

impl RetiringLink {
    fn new(link: Retained<CAMetalDisplayLink>, layer: usize) -> Self {
        RETIRING_LAYERS.with_borrow_mut(|layers| layers.push(layer));
        Self { link, layer }
    }
}

impl Drop for RetiringLink {
    fn drop(&mut self) {
        invalidate_link(&self.link);
        RETIRING_LAYERS.with_borrow_mut(|layers| {
            if let Some(index) = layers.iter().position(|layer| *layer == self.layer) {
                layers.swap_remove(index);
            }
        });
    }
}

fn display_link_for_layer(
    layer: &CAMetalLayer,
    frame_latency: Option<f32>,
) -> Retained<CAMetalDisplayLink> {
    let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), layer);
    if let Some(latency) = frame_latency {
        link.setPreferredFrameLatency(latency);
    }
    link
}

fn detach(
    link: &CAMetalDisplayLink,
    in_callback: bool,
    defer: impl FnOnce(Retained<CAMetalDisplayLink>),
) {
    link.setPaused(true);
    link.setDelegate(None);
    if in_callback {
        defer(link.retain());
    } else {
        invalidate_link(link);
    }
}

fn invalidate_link(link: &CAMetalDisplayLink) {
    unsafe { link.removeFromRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
    link.invalidate();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metal_display_link_requires_sequoia_or_ios_17() {
        assert!(!supports_metal_display_link(true, 14));
        assert!(supports_metal_display_link(true, 15));
        assert!(supports_metal_display_link(true, 26));
        assert!(!supports_metal_display_link(false, 16));
        assert!(supports_metal_display_link(false, 17));
    }

    #[test]
    fn callback_guard_restores_nested_state_on_unwind() {
        let active = Cell::new(false);
        let outer = CallbackGuard::enter(&active);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _inner = CallbackGuard::enter(&active);
            panic!("callback unwound");
        }));
        assert!(result.is_err());
        assert!(active.get());
        drop(outer);
        assert!(!active.get());
    }

    #[test]
    fn a_created_link_reports_its_preferred_frame_latency() {
        if !MetalFrameSource::is_available() {
            return;
        }
        let layer = CAMetalLayer::new();
        for latency in [1.0, 2.0] {
            let link = display_link_for_layer(&layer, Some(latency));
            assert_eq!(link.preferredFrameLatency(), latency);
            link.invalidate();
        }
    }

    #[test]
    fn callback_teardown_pauses_before_deferring_invalidation() {
        if !MetalFrameSource::is_available() {
            return;
        }
        let layer = CAMetalLayer::new();
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
        let mut pending = None;
        detach(&link, true, |link| {
            assert!(link.isPaused());
            assert!(link.delegate().is_none());
            pending = Some(link);
        });
        drop(link);
        let link = pending.expect("the queued operation owns the link");
        detach(&link, false, |_| {
            panic!("teardown outside a callback must be immediate")
        });
    }

    #[test]
    fn a_link_retired_inside_its_callback_keeps_the_layer_unavailable_until_invalidated() {
        if !MetalFrameSource::is_available() {
            return;
        }
        let Some(layer) = crate::drawable::tests::drawable_layer() else {
            return;
        };
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
        assert!(!is_bound_to_retiring_link(&layer));
        let mut retiring = None;
        detach(&link, true, |link| {
            retiring = Some(RetiringLink::new(link, layer_key(&layer)));
        });
        drop(link);
        assert!(is_bound_to_retiring_link(&layer));
        assert!(
            crate::drawable::tests::raised(&layer).is_some(),
            "a paused link still owns the layer's drawables"
        );
        drop(retiring);
        assert!(!is_bound_to_retiring_link(&layer));
        assert!(crate::drawable::next_drawable(&layer).is_some());
    }
}
