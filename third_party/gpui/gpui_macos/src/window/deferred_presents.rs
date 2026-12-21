use super::{FrameSource, MacWindowState, gesture_present, layout_writes, native_views};
use crate::renderer::{DeferredPresent, DeferredPresentReady};
use dispatch2::{
    _dispatch_source_type_data_add, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    ffi::c_void,
    mem,
    rc::{Rc, Weak},
    sync::Arc,
};

pub(super) trait Pending {
    fn is_ready(&self) -> bool;
    fn is_stale(&self) -> bool;
}

pub(super) trait Supersedes {
    fn over(self, older: Self) -> Self;
}

impl Pending for DeferredPresent {
    fn is_ready(&self) -> bool {
        DeferredPresent::is_ready(self)
    }

    fn is_stale(&self) -> bool {
        DeferredPresent::is_stale(self)
    }
}

pub(super) struct DeferredPresents<P, L> {
    pending: VecDeque<(P, L)>,
    carried: Option<L>,
    requested_replacement: bool,
    presented: u64,
    superseded: u64,
}

impl<P, L> Default for DeferredPresents<P, L> {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            carried: None,
            requested_replacement: false,
            presented: 0,
            superseded: 0,
        }
    }
}

impl<P: Pending, L: Supersedes> DeferredPresents<P, L> {
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn holds_layouts(&self) -> bool {
        !self.pending.is_empty() || self.carried.is_some()
    }

    pub(super) fn holds_layout(&self, mut matches: impl FnMut(&L) -> bool) -> bool {
        self.carried.iter().any(&mut matches)
            || self.pending.iter().any(|(_, layout)| matches(layout))
    }

    pub(super) fn invalidate_geometry(&mut self) {
        while let Some((present, layout)) = self.pending.pop_front() {
            drop(present);
            self.carry(layout);
            self.superseded += 1;
        }
    }

    pub(super) fn release_stale(&mut self) {
        while let Some(index) = self
            .pending
            .iter()
            .position(|(present, _)| present.is_stale())
        {
            let Some((present, layout)) = self.pending.remove(index) else {
                break;
            };
            drop(present);
            self.carry(layout);
            self.superseded += 1;
        }
    }

    pub(super) fn revise_layouts(&mut self, revise: impl FnMut(&mut L)) {
        self.carried
            .iter_mut()
            .chain(self.pending.iter_mut().map(|(_, layout)| layout))
            .for_each(revise);
    }

    fn carry(&mut self, layout: L) {
        self.carried = Some(match self.carried.take() {
            Some(older) => layout.over(older),
            None => layout,
        });
    }

    fn needs_replacement(&mut self) -> bool {
        self.pending.is_empty()
            && self.carried.is_some()
            && !mem::replace(&mut self.requested_replacement, true)
    }

    fn with_carried(&mut self, layout: L) -> L {
        self.requested_replacement = false;
        match self.carried.take() {
            Some(older) => layout.over(older),
            None => layout,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn presented(&self) -> u64 {
        self.presented
    }

    pub(super) fn superseded(&self) -> u64 {
        self.superseded
    }

    pub(super) fn push(&mut self, present: P, layout: L) {
        self.pending.push_back((present, layout));
    }

    pub(super) fn take_ready(&mut self) -> Option<(P, L)> {
        self.release_stale();
        let newest = self
            .pending
            .iter()
            .rposition(|(present, _)| present.is_ready() && !present.is_stale())?;
        let mut taken = self.pending.drain(..=newest);
        let (mut present, mut layout) = taken.next()?;
        for (newer_present, newer_layout) in taken {
            drop(mem::replace(&mut present, newer_present));
            layout = newer_layout.over(layout);
            self.superseded += 1;
        }
        self.presented += 1;
        let layout = self.with_carried(layout);
        Some((present, layout))
    }

    pub(super) fn supersede_all(&mut self, layout: L) -> L {
        self.invalidate_geometry();
        self.with_carried(layout)
    }

    pub(super) fn clear(&mut self) {
        self.pending.clear();
        self.carried = None;
        self.requested_replacement = false;
    }
}

impl DeferredPresents<DeferredPresent, native_views::Layout> {
    pub(super) fn oldest_input(&self) -> Option<crate::PendingInput> {
        self.carried
            .iter()
            .chain(self.pending.iter().map(|(_, layout)| layout))
            .find_map(|layout| layout.deferred_input.and_then(|deferred| deferred.input))
    }
}

pub(super) struct DeferredPresentDelivery {
    source: DispatchRetained<DispatchSource>,
    observing_commit: bool,
}

impl DeferredPresentDelivery {
    pub(super) fn new(window_state: Weak<Mutex<MacWindowState>>) -> Self {
        let window_state = Weak::into_raw(window_state);
        let source = unsafe {
            let source = DispatchSource::new(
                &raw const _dispatch_source_type_data_add as *mut _,
                0,
                0,
                Some(DispatchQueue::main()),
            );
            source.set_context(window_state as *mut c_void);
            source.set_event_handler_f(present_ready_frame);
            source.set_cancel_handler_f(release_delivery_context);
            source.resume();
            source
        };
        Self {
            source,
            observing_commit: false,
        }
    }

    pub(super) fn is_observing_commit(&self) -> bool {
        self.observing_commit
    }

    pub(super) fn ready(&self) -> DeferredPresentReady {
        let source = self.source.clone();
        Arc::new(move || source.merge_data(1))
    }
}

impl Drop for DeferredPresentDelivery {
    fn drop(&mut self) {
        self.source.cancel();
    }
}

extern "C" fn release_delivery_context(context: *mut c_void) {
    drop(unsafe { Weak::from_raw(context as *const Mutex<MacWindowState>) });
}

extern "C" fn present_ready_frame(context: *mut c_void) {
    if let Some(window_state) = super::observed_window(context) {
        schedule_ready(&window_state);
    }
}

fn schedule_ready(window_state: &Rc<Mutex<MacWindowState>>) {
    let mut lock = window_state.lock();
    let Some(delivery) = &mut lock.deferred_present_delivery else {
        return;
    };
    if delivery.observing_commit {
        return;
    }
    delivery.observing_commit =
        super::schedule_before_ca_commit(window_state, present_before_waiting);
    if !delivery.observing_commit {
        drop(lock);
        super::after_window_callbacks(window_state, present_ready);
    }
}

extern "C" fn present_before_waiting(
    _observer: super::CFRunLoopObserverRef,
    _activity: super::CFRunLoopActivity,
    info: *mut c_void,
) {
    if let Some(window_state) = super::observed_window(info) {
        if let Some(delivery) = &mut window_state.lock().deferred_present_delivery {
            delivery.observing_commit = false;
        }
        present_ready(&window_state);
    }
}

fn present_ready(window_state: &Rc<Mutex<MacWindowState>>) {
    if layout_writes::in_layout_or_display_callback() {
        super::after_window_callbacks(window_state, schedule_ready);
        return;
    }
    let mut lock = window_state.lock();
    let Some((present, mut layout)) = lock.deferred_presents.take_ready() else {
        if lock.deferred_presents.needs_replacement()
            && !lock.closed.load(std::sync::atomic::Ordering::Acquire)
            && lock.commit_request.request()
        {
            drop(lock);
            super::schedule_commit_display(window_state);
        }
        return;
    };
    if let Some(crate::DeferredInput {
        input: Some(input),
        frame,
    }) = layout.deferred_input
        && let FrameSource::Metal(frames) = &lock.frame_source
        && let Some(log) = &*frames.latency_log()
        && let Some(drawable) = present.observable_drawable()
    {
        log.watch_input(drawable, input, frame);
    }
    let deferred_gesture = layout.deferred_gesture.take();
    let presented_with_transaction = lock.renderer.presents_with_transaction();
    lock.renderer.set_presents_with_transaction(true);
    drop(lock);
    super::liquid_glass::with_disabled_actions(|| {
        present.present();
        native_views::apply_layout(window_state, layout);
    });
    let (metal_frames, in_gesture, wake_non_gesture) = {
        let mut lock = window_state.lock();
        let metal_frames = match &lock.frame_source {
            FrameSource::Metal(metal_frames) => Some(metal_frames.clone()),
            FrameSource::DisplayLink(_) => None,
        };
        let in_gesture = metal_frames
            .as_ref()
            .is_some_and(|frames| frames.is_in_gesture_mode());
        let keep_transactional = presented_with_transaction || in_gesture;
        lock.renderer
            .set_presents_with_transaction(keep_transactional);
        let wake_non_gesture = !in_gesture
            && lock.unpresented_frames > 0
            && !lock.closed.load(std::sync::atomic::Ordering::Acquire)
            && !lock.keeps_drawables_parked();
        if wake_non_gesture {
            lock.unpresented_frames = 1;
        } else if !in_gesture && !lock.in_frame_callback && lock.deferred_presents.is_empty() {
            lock.flush_pending_traffic_light();
        }
        (metal_frames, in_gesture, wake_non_gesture)
    };
    if let (Some(metal_frames), Some(frame)) = (&metal_frames, deferred_gesture) {
        metal_frames.record_deferred_gesture_present(frame);
    }
    if in_gesture && let Some(metal_frames) = &metal_frames {
        gesture_present::present_if_due(window_state, metal_frames);
    } else if wake_non_gesture {
        super::after_window_callbacks(window_state, |state| {
            let mut lock = state.lock();
            if let Some(mut callback) = lock.request_frame_callback.take() {
                drop(lock);
                callback(gpui::RequestFrameOptions {
                    require_presentation: true,
                    signal_source: gpui::FrameRequestSource::NativeCallback,
                    ..Default::default()
                });
                state.lock().request_frame_callback = Some(callback);
                native_views::check_pointer_after_frame(state);
            }
        });
    }
    native_views::check_pointer_after_frame(window_state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Frame {
        number: u32,
        ready: Rc<Cell<bool>>,
        stale: Rc<Cell<bool>>,
        presented: Rc<Cell<Vec<u32>>>,
    }

    impl Frame {
        fn present(self) {
            let mut presented = self.presented.take();
            presented.push(self.number);
            self.presented.set(presented);
        }
    }

    impl Pending for Frame {
        fn is_ready(&self) -> bool {
            self.ready.get()
        }

        fn is_stale(&self) -> bool {
            self.stale.get()
        }
    }

    #[derive(Debug, PartialEq)]
    struct Placements(Vec<u32>);

    impl Supersedes for Placements {
        fn over(self, older: Self) -> Self {
            let mut placements = older.0;
            placements.extend(self.0);
            Placements(placements)
        }
    }

    type Readies = Vec<Rc<Cell<bool>>>;
    type Presented = Rc<Cell<Vec<u32>>>;

    fn frames(count: u32) -> (Vec<Frame>, Readies, Presented) {
        let presented = Rc::new(Cell::new(Vec::new()));
        let readies = (0..count)
            .map(|_| Rc::new(Cell::new(false)))
            .collect::<Vec<_>>();
        let frames = readies
            .iter()
            .enumerate()
            .map(|(index, ready)| Frame {
                number: index as u32 + 1,
                ready: ready.clone(),
                stale: Rc::new(Cell::new(false)),
                presented: presented.clone(),
            })
            .collect();
        (frames, readies, presented)
    }

    #[test]
    fn resize_supersedes_even_a_ready_drawable_but_preserves_pending_requests() {
        let (frames, readies, _) = frames(2);
        let mut queue = DeferredPresents::default();
        for frame in frames {
            let number = frame.number;
            queue.push(frame, Placements(vec![number]));
        }
        readies[0].set(true);
        queue.invalidate_geometry();
        readies[1].set(true);
        assert!(queue.take_ready().is_none());
        assert_eq!(
            queue.supersede_all(Placements(vec![3])),
            Placements(vec![1, 2, 3])
        );
    }

    #[test]
    fn each_layout_presents_with_its_own_frame_in_order() {
        let (frames, readies, presented) = frames(3);
        let mut queue = DeferredPresents::default();
        for frame in frames {
            let number = frame.number;
            queue.push(frame, Placements(vec![number]));
        }
        assert!(
            queue.take_ready().is_none(),
            "nothing presents before the GPU schedules it"
        );
        for (ready, expected) in readies.iter().zip(1..) {
            ready.set(true);
            let (frame, layout) = queue.take_ready().expect("the scheduled frame");
            assert_eq!(layout, Placements(vec![expected]));
            frame.present();
            assert!(queue.take_ready().is_none());
        }
        assert_eq!(presented.take(), vec![1, 2, 3]);
        assert_eq!((queue.presented(), queue.superseded()), (3, 0));
        assert!(queue.is_empty());
    }

    #[test]
    fn a_newer_ready_frame_drops_the_older_ones_and_keeps_their_layouts() {
        let (frames, readies, presented) = frames(3);
        let mut queue = DeferredPresents::default();
        for frame in frames {
            let number = frame.number;
            queue.push(frame, Placements(vec![number]));
        }
        readies[0].set(true);
        readies[1].set(true);
        let (frame, layout) = queue.take_ready().expect("the newest scheduled frame");
        assert_eq!(frame.number, 2);
        assert_eq!(layout, Placements(vec![1, 2]));
        frame.present();
        assert_eq!(queue.len(), 1);
        assert_eq!((queue.presented(), queue.superseded()), (1, 1));
        let layout = queue.supersede_all(Placements(vec![4]));
        assert_eq!(layout, Placements(vec![3, 4]));
        assert!(queue.is_empty());
        readies[2].set(true);
        assert!(queue.take_ready().is_none());
        assert_eq!(presented.take(), vec![2]);
        assert_eq!((queue.presented(), queue.superseded()), (1, 2));
    }

    #[test]
    fn a_cleared_queue_presents_nothing_once_its_frames_are_scheduled() {
        let (frames, readies, presented) = frames(2);
        let mut queue = DeferredPresents::default();
        for frame in frames {
            queue.push(frame, Placements(Vec::new()));
        }
        queue.clear();
        for ready in &readies {
            ready.set(true);
        }
        assert!(queue.take_ready().is_none());
        assert!(presented.take().is_empty());
    }

    #[test]
    fn a_frame_drawn_before_a_format_change_never_presents_and_hands_its_layout_on() {
        let (frames, readies, presented) = frames(2);
        let stale = frames[0].stale.clone();
        let mut queue = DeferredPresents::default();
        for frame in frames {
            let number = frame.number;
            queue.push(frame, Placements(vec![number]));
        }
        stale.set(true);
        readies[0].set(true);
        assert!(
            queue.take_ready().is_none(),
            "the old-format frame is ready but must not present"
        );
        assert_eq!(queue.len(), 1, "the old-format frame is released at once");
        readies[1].set(true);
        let (frame, layout) = queue.take_ready().expect("the new-format frame");
        assert_eq!(frame.number, 2);
        assert_eq!(layout, Placements(vec![1, 2]));
        frame.present();
        assert!(!queue.holds_layouts());
        assert_eq!(presented.take(), vec![2]);
        assert_eq!((queue.presented(), queue.superseded()), (1, 1));
    }

    #[test]
    fn a_failed_last_frame_requests_one_replacement_until_a_frame_presents() {
        let (frames, _, _) = frames(3);
        let mut queue = DeferredPresents::default();
        for (index, frame) in frames.into_iter().enumerate() {
            frame.stale.set(true);
            queue.push(frame, Placements(vec![]));
            assert!(!queue.needs_replacement());
            assert!(queue.take_ready().is_none());
            assert_eq!(queue.needs_replacement(), index != 1);
            assert!(!queue.needs_replacement());
            if index == 1 {
                queue.supersede_all(Placements(vec![]));
            }
        }
    }

    #[test]
    fn released_stale_frames_stop_blocking_the_next_drawable_and_keep_their_layouts() {
        let (frames, _readies, presented) = frames(2);
        let stales: Vec<_> = frames.iter().map(|frame| frame.stale.clone()).collect();
        let mut queue = DeferredPresents::default();
        for frame in frames {
            let number = frame.number;
            queue.push(frame, Placements(vec![number]));
        }
        assert!(
            !queue.is_empty(),
            "a queued frame holds back the next drawable"
        );
        for stale in &stales {
            stale.set(true);
        }
        queue.release_stale();
        assert!(
            queue.is_empty(),
            "no stale frame is left to hold back the replacement drawable"
        );
        assert!(
            queue.holds_layouts(),
            "their layouts still wait to be placed"
        );
        let layout = queue.supersede_all(Placements(vec![3]));
        assert_eq!(layout, Placements(vec![1, 2, 3]));
        assert!(!queue.holds_layouts());
        assert!(presented.take().is_empty());
        assert_eq!((queue.presented(), queue.superseded()), (0, 2));
    }

    struct UnseenWindow {
        queue: DeferredPresents<Frame, Placements>,
        in_flight: Vec<(Rc<Cell<bool>>, Rc<Cell<bool>>)>,
        presented: Presented,
        parked: bool,
        planned: u32,
        placed: Vec<u32>,
        replacement_owed: bool,
    }

    impl UnseenWindow {
        fn new() -> Self {
            Self {
                queue: DeferredPresents::default(),
                in_flight: Vec::new(),
                presented: Rc::new(Cell::new(Vec::new())),
                parked: false,
                planned: 0,
                placed: Vec::new(),
                replacement_owed: false,
            }
        }

        fn draw(&mut self, layout: Placements, deferred: bool) {
            if !self.parked && deferred {
                let ready = Rc::new(Cell::new(false));
                let stale = Rc::new(Cell::new(false));
                self.queue.push(
                    Frame {
                        number: self.planned,
                        ready: ready.clone(),
                        stale: stale.clone(),
                        presented: self.presented.clone(),
                    },
                    layout,
                );
                self.in_flight.push((ready, stale));
                return;
            }
            let layout = self.queue.supersede_all(layout);
            self.placed.extend(layout.0);
        }

        fn plan(&mut self, deferred: bool) {
            self.planned += 1;
            self.draw(Placements(vec![self.planned]), deferred);
        }

        fn present_ready(&mut self) {
            match self.queue.take_ready() {
                Some((frame, layout)) => {
                    frame.present();
                    self.placed.extend(layout.0);
                }
                None => self.replacement_owed |= self.queue.needs_replacement(),
            }
        }

        fn finish_gpu(&mut self, failed: bool) -> bool {
            let Some((ready, stale)) = self
                .in_flight
                .iter()
                .find(|(ready, stale)| !ready.get() && !stale.get())
                .cloned()
            else {
                return false;
            };
            if failed {
                stale.set(true);
            } else {
                ready.set(true);
            }
            self.present_ready();
            true
        }

        fn serve_replacement(&mut self) {
            if std::mem::take(&mut self.replacement_owed) {
                self.draw(Placements(vec![]), false);
            }
        }

        fn step(&mut self, event: u32) {
            match event {
                0 => self.plan(false),
                1 => self.plan(true),
                2 => {
                    self.finish_gpu(false);
                }
                3 => {
                    self.finish_gpu(true);
                }
                4 => {
                    self.parked = true;
                    self.queue.invalidate_geometry();
                }
                _ => {
                    self.replacement_owed |= std::mem::replace(&mut self.parked, false);
                }
            }
        }

        fn settle(&mut self) {
            while self.finish_gpu(false) {}
            self.serve_replacement();
        }
    }

    #[test]
    fn every_layout_reaches_its_page_once_the_gpu_finishes_without_another_draw_parked_or_not() {
        const EVENTS: u32 = 6;
        const STEPS: u32 = 6;
        for sequence in 0..EVENTS.pow(STEPS) {
            let mut window = UnseenWindow::new();
            let mut code = sequence;
            let mut events = Vec::new();
            for _ in 0..STEPS {
                let event = code % EVENTS;
                code /= EVENTS;
                events.push(event);
                window.step(event);
            }
            window.settle();
            assert!(
                !window.queue.holds_layouts(),
                "{events:?} left a layout waiting for a frame that never comes"
            );
            if window.planned > 0 {
                assert_eq!(
                    window.placed.iter().max(),
                    Some(&window.planned),
                    "{events:?} never placed the newest layout"
                );
            }
        }
    }
}
