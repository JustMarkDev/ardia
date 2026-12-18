use crate::fast::anchored_popup::{Observer, observe};
use block2::{Block, RcBlock};
use core_foundation::base::CFTypeRef;
use core_foundation_sys::runloop::{
    CFRunLoopGetMain, CFRunLoopRef, CFRunLoopWakeUp, kCFRunLoopCommonModes,
};
use gpui::{Pixels, Point};
use objc2::{Message, rc::Retained};
use objc2_app_kit::NSView;
use std::{cell::Cell, rc::Rc};

const FRAME_DID_CHANGE: &str = "NSViewFrameDidChangeNotification";

unsafe extern "C" {
    fn CFRunLoopPerformBlock(run_loop: CFRunLoopRef, mode: CFTypeRef, block: &Block<dyn Fn()>);
}

pub(super) struct TrafficLightWatch {
    views: Vec<Retained<NSView>>,
    _observers: Vec<Observer>,
}

impl TrafficLightWatch {
    pub(super) fn new(views: &[&NSView], put_back: impl Fn() + 'static) -> Self {
        let put_back: Rc<dyn Fn()> = Rc::new(put_back);
        let queued = Rc::new(Cell::new(false));
        let observers = views
            .iter()
            .map(|&view| {
                let put_back = put_back.clone();
                let queued = queued.clone();
                unsafe {
                    observe(
                        FRAME_DID_CHANGE,
                        std::ptr::from_ref(view).cast_mut().cast(),
                        move || queue_put_back(&put_back, &queued),
                    )
                }
            })
            .collect();
        Self {
            views: views.iter().map(|view| view.retain()).collect(),
            _observers: observers,
        }
    }

    pub(super) fn watches(&self, views: &[&NSView]) -> bool {
        self.views.len() == views.len()
            && self
                .views
                .iter()
                .zip(views)
                .all(|(watched, view)| std::ptr::eq(&**watched, *view))
    }
}

fn queue_put_back(put_back: &Rc<dyn Fn()>, queued: &Rc<Cell<bool>>) {
    if queued.replace(true) {
        return;
    }
    let put_back = put_back.clone();
    let done = queued.clone();
    let block = RcBlock::new(move || {
        put_back();
        done.set(false);
    });
    unsafe {
        let main = CFRunLoopGetMain();
        CFRunLoopPerformBlock(main, kCFRunLoopCommonModes.cast(), &block);
        CFRunLoopWakeUp(main);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TrafficLightRequest {
    sequence: u64,
    pub(super) alpha: Option<f32>,
    position: Point<Pixels>,
}

impl TrafficLightRequest {
    pub(super) fn newer(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        match (a, b) {
            (Some(a), Some(b)) if b.sequence > a.sequence => Some(b),
            (Some(a), _) => Some(a),
            (None, b) => b,
        }
    }
}

#[derive(Default)]
pub(super) struct TrafficLightRequests {
    issued: u64,
    applied: u64,
    pending: Option<TrafficLightRequest>,
    stale_dropped: u64,
}

impl TrafficLightRequests {
    pub(super) fn request(&mut self, position: Point<Pixels>) -> TrafficLightRequest {
        let request = self.issue(position, None);
        self.pending = Some(request);
        request
    }

    fn issue(&mut self, position: Point<Pixels>, alpha: Option<f32>) -> TrafficLightRequest {
        self.issued += 1;
        TrafficLightRequest {
            sequence: self.issued,
            position,
            alpha,
        }
    }

    pub(super) fn for_scene(
        &mut self,
        lights: Option<(Point<Pixels>, f32)>,
        shown: Option<Point<Pixels>>,
        alpha: f64,
        queued: bool,
    ) -> Option<TrafficLightRequest> {
        let Some((position, opacity)) = lights else {
            return self.for_frame();
        };
        if !queued
            && self.pending.is_none()
            && shown == Some(position)
            && alpha == f64::from(opacity)
        {
            return None;
        }
        Some(self.issue(position, Some(opacity)))
    }

    pub(super) fn pending(&self) -> Option<TrafficLightRequest> {
        self.pending
    }

    pub(super) fn for_frame(&mut self) -> Option<TrafficLightRequest> {
        self.pending
    }

    pub(super) fn accept(&mut self, request: TrafficLightRequest) -> Option<Point<Pixels>> {
        if request.sequence <= self.applied {
            self.stale_dropped += 1;
            return None;
        }
        self.applied = request.sequence;
        if self
            .pending
            .is_some_and(|pending| pending.sequence <= request.sequence)
        {
            self.pending = None;
        }
        Some(request.position)
    }

    pub(super) fn stale_dropped(&self) -> u64 {
        self.stale_dropped
    }
}

pub(super) fn sharing_indicator(window: &objc2_app_kit::NSWindow) -> Option<Retained<NSView>> {
    use objc2::{msg_send, runtime::AnyObject, sel};
    let responds: bool = unsafe { msg_send![window, respondsToSelector: sel!(sharingIndicator)] };
    if !responds {
        return None;
    }
    let indicator: Option<Retained<AnyObject>> = unsafe { msg_send![window, sharingIndicator] };
    indicator?.downcast::<NSView>().ok()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SharingIndicatorStep {
    Hide,
    Show,
    Keep,
}

pub(super) fn sharing_indicator_step(
    lights_alpha: f64,
    hidden: bool,
    hidden_by_us: bool,
) -> SharingIndicatorStep {
    let lights_shown = lights_alpha >= 1.0;
    match (lights_shown, hidden) {
        (false, false) => SharingIndicatorStep::Hide,
        (true, true) if hidden_by_us => SharingIndicatorStep::Show,
        _ => SharingIndicatorStep::Keep,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::{
        deferred_presents::{DeferredPresents, Pending, Supersedes},
        drawable_parking::DrawableParking,
        native_views::Layout,
        traffic_light_request_without_frame,
    };
    use gpui::{DevicePixels, point, px, size};

    #[test]
    fn the_sharing_pill_hides_with_the_window_buttons_and_returns_only_if_we_hid_it() {
        use SharingIndicatorStep::{Hide, Keep, Show};
        assert_eq!(sharing_indicator_step(1.0, false, false), Keep);
        assert_eq!(sharing_indicator_step(0.4, false, false), Hide);
        assert_eq!(sharing_indicator_step(0.0, false, false), Hide);
        assert_eq!(sharing_indicator_step(0.0, true, true), Keep);
        assert_eq!(sharing_indicator_step(1.0, true, true), Show);
        assert_eq!(sharing_indicator_step(1.0, true, false), Keep);
    }

    struct Frame;

    impl Pending for Frame {
        fn is_ready(&self) -> bool {
            true
        }

        fn is_stale(&self) -> bool {
            false
        }
    }

    struct StaleFrame;

    impl Pending for StaleFrame {
        fn is_ready(&self) -> bool {
            false
        }

        fn is_stale(&self) -> bool {
            true
        }
    }

    fn shown_at(requests: &mut TrafficLightRequests, position: Point<Pixels>) {
        let request = requests.request(position);
        assert_eq!(requests.accept(request), Some(position));
    }

    fn planned_with(requests: &mut TrafficLightRequests) -> Layout {
        let mut layout = Layout::default();
        layout.set_traffic_light(requests.for_frame());
        layout
    }

    #[test]
    fn every_peek_move_waits_for_its_own_drawable_even_during_a_relayout() {
        struct Drawable<'a> {
            ready: &'a Cell<bool>,
            toggle: Pixels,
        }

        impl Pending for Drawable<'_> {
            fn is_ready(&self) -> bool {
                self.ready.get()
            }

            fn is_stale(&self) -> bool {
                false
            }
        }

        let ready = Cell::new(false);
        let mut requests = TrafficLightRequests::default();
        let mut queue = DeferredPresents::default();
        let mut shown = point(px(-127.), px(17.));
        shown_at(&mut requests, shown);
        for x in [-78., -49., -27., -12., -3., 2., 5., 2., -12., -49.] {
            let position = point(px(x + 18.), px(22.));
            let mut layout = Layout::default();
            layout.set_traffic_light(requests.for_scene(
                Some((position, 1.)),
                Some(shown),
                1.,
                false,
            ));
            assert_eq!(requests.pending(), None);
            ready.set(false);
            queue.push(
                Drawable {
                    ready: &ready,
                    toggle: px(x + 94.),
                },
                layout,
            );
            assert!(queue.take_ready().is_none());
            assert_eq!(traffic_light_request_without_frame(&requests, &queue), None);
            ready.set(true);
            let (drawable, presented) = queue.take_ready().expect("completed drawable");
            let request = presented.traffic_light.expect("scene lights");
            assert_eq!(request.alpha, Some(1.));
            shown = requests.accept(request).expect("new position");
            assert_eq!(drawable.toggle - (shown.x + px(60.)), px(16.));
        }
        assert_eq!(
            requests.for_scene(Some((shown, 1.)), Some(shown), 1., false),
            None
        );
        let fading = requests
            .for_scene(Some((shown, 0.5)), Some(shown), 1., false)
            .expect("alpha-only change");
        let reversed = requests
            .for_scene(Some((shown, 1.)), Some(shown), 1., true)
            .expect("reverse while queued");
        assert_eq!(requests.accept(reversed), Some(shown));
        assert_eq!(requests.accept(fading), None);
    }

    #[test]
    fn a_frame_that_never_draws_keeps_the_traffic_light_move_for_the_next_frame() {
        let mut requests = TrafficLightRequests::default();
        let closed = point(px(14.), px(18.));
        requests.request(closed);
        let skipped = planned_with(&mut requests);
        assert!(skipped.traffic_light.is_some());
        drop(skipped);
        let next = planned_with(&mut requests);
        let carried = next
            .traffic_light
            .expect("the next frame carries the move the skipped frame dropped");
        assert_eq!(requests.accept(carried), Some(closed));
        assert_eq!(requests.pending(), None);
        assert_eq!(planned_with(&mut requests).traffic_light, None);
    }

    #[test]
    fn a_deferred_frame_never_restores_an_older_traffic_light_position() {
        let mut requests = TrafficLightRequests::default();
        let mut queue: DeferredPresents<Frame, Layout> = DeferredPresents::default();
        let older = point(px(14.), px(18.));
        let newer = point(px(80.), px(18.));
        requests.request(older);
        queue.push(Frame, planned_with(&mut requests));
        let immediate = requests.request(newer);
        assert_eq!(requests.accept(immediate), Some(newer));
        let (_, delivered) = queue.take_ready().expect("the stalled frame presents");
        let stale = delivered
            .traffic_light
            .expect("the deferred frame carries its own move");
        assert_eq!(requests.accept(stale), None);
        assert_eq!(requests.stale_dropped(), 1);
    }

    #[test]
    fn a_synchronous_frame_superseding_a_queued_one_keeps_the_newest_move() {
        let mut requests = TrafficLightRequests::default();
        let mut queue: DeferredPresents<Frame, Layout> = DeferredPresents::default();
        let older = point(px(14.), px(18.));
        let newer = point(px(80.), px(18.));
        requests.request(older);
        queue.push(Frame, planned_with(&mut requests));
        let immediate = requests.request(newer);
        assert_eq!(requests.accept(immediate), Some(newer));
        let merged = queue.supersede_all(planned_with(&mut requests));
        if let Some(request) = merged.traffic_light {
            assert_eq!(requests.accept(request), None);
        }

        let in_frame = requests.request(older);
        let mut newest = Layout::default();
        newest.set_traffic_light(Some(in_frame));
        let mut stale = Layout::default();
        stale.set_traffic_light(Some(immediate));
        assert_eq!(newest.over(stale).traffic_light, Some(in_frame));
        let mut stale = Layout::default();
        stale.set_traffic_light(Some(immediate));
        let mut newest = Layout::default();
        newest.set_traffic_light(Some(in_frame));
        assert_eq!(stale.over(newest).traffic_light, Some(in_frame));
    }

    #[test]
    fn an_occlusion_relayout_with_parking_off_leaves_a_frame_owned_move_for_its_presentation() {
        let mut parking = DrawableParking::from_setting(Some("0"));
        assert_eq!(
            parking.park(size(DevicePixels(2400), DevicePixels(1520))),
            None
        );
        assert!(
            !parking.is_occlusion_parked(),
            "with ARDIA_GPUI_PARK_DRAWABLES=0 becoming visible presents no unpark frame"
        );
        let mut requests = TrafficLightRequests::default();
        let mut queue: DeferredPresents<Frame, Layout> = DeferredPresents::default();
        let shown = point(px(14.), px(18.));
        let framed = point(px(80.), px(18.));
        shown_at(&mut requests, shown);
        requests.request(framed);
        queue.push(Frame, planned_with(&mut requests));
        assert_eq!(traffic_light_request_without_frame(&requests, &queue), None);
        assert!(requests.pending().is_some());
        assert!(
            !queue.is_empty(),
            "the flush paths wait for the stalled frame"
        );
        let (_, delivered) = queue.take_ready().expect("the stalled frame presents");
        let carried = delivered
            .traffic_light
            .expect("the presented frame still carries its move");
        assert_eq!(requests.accept(carried), Some(framed));
        assert_eq!(requests.pending(), None);
        assert_eq!(requests.stale_dropped(), 0);
    }

    #[test]
    fn a_frame_owned_move_stays_with_its_layout_after_the_frame_goes_stale() {
        let mut requests = TrafficLightRequests::default();
        let mut queue: DeferredPresents<StaleFrame, Layout> = DeferredPresents::default();
        shown_at(&mut requests, point(px(14.), px(18.)));
        let framed = point(px(80.), px(18.));
        requests.request(framed);
        queue.push(StaleFrame, planned_with(&mut requests));
        assert!(queue.take_ready().is_none());
        assert_eq!(traffic_light_request_without_frame(&requests, &queue), None);
        let next = queue.supersede_all(Layout::default());
        let carried = next
            .traffic_light
            .expect("the next frame carries the stale frame's move");
        assert_eq!(requests.accept(carried), Some(framed));
    }

    #[test]
    fn a_scheduled_relayout_still_applies_a_move_no_frame_carries() {
        let mut requests = TrafficLightRequests::default();
        let mut queue: DeferredPresents<Frame, Layout> = DeferredPresents::default();
        let older = point(px(14.), px(18.));
        let newer = point(px(80.), px(18.));
        requests.request(older);
        queue.push(Frame, planned_with(&mut requests));
        let unframed = requests.request(newer);
        assert_eq!(
            traffic_light_request_without_frame(&requests, &queue),
            Some(unframed)
        );
        queue.clear();
        let dropped = requests.request(older);
        queue.push(Frame, planned_with(&mut requests));
        queue.clear();
        assert_eq!(
            traffic_light_request_without_frame(&requests, &queue),
            Some(dropped)
        );
    }
}
