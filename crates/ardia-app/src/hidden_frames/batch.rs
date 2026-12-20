pub(super) struct FrameBatch<T>(Vec<T>);

impl<T: Eq> FrameBatch<T> {
    pub(super) fn new() -> Self {
        Self(Vec::new())
    }

    pub(super) fn request(&mut self, window: T) -> bool {
        let arm = self.0.is_empty();
        if !self.0.contains(&window) {
            self.0.push(window);
        }
        arm
    }

    pub(super) fn take(&mut self) -> Vec<T> {
        std::mem::take(&mut self.0)
    }
}

#[cfg(test)]
fn check(pending: u8, events: u8, redraw: u8) {
    let mut frames = FrameBatch::new();
    let mut wakes = 0;
    for requests in [pending, events] {
        for id in 0..2 {
            if requests & (1 << id) != 0 {
                wakes += u8::from(frames.request(id));
            }
        }
    }
    let wanted = (pending | events) & 3;
    assert_eq!(wakes, u8::from(wanted != 0));
    let due = frames.take();
    assert_eq!(due.len(), wanted.count_ones() as usize);
    let mut next = 0;
    for id in 0..2 {
        assert_eq!(due.contains(&id), wanted & (1 << id) != 0);
        if due.contains(&id) && redraw & (1 << id) != 0 {
            next += u8::from(frames.request(id));
        }
    }
    assert_eq!(next, u8::from(wanted & redraw != 0));
    assert_eq!(frames.take().len(), (wanted & redraw).count_ones() as usize);
    assert!(frames.take().is_empty());
    assert!(frames.request(0));
    assert_eq!(frames.take().as_slice(), &[0]);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn hidden_frame_quiescence() {
    let mut frames = FrameBatch::new();
    let pending: bool = kani::any();
    let event: bool = kani::any();
    let redraw: bool = kani::any();
    if pending {
        assert!(frames.request(()));
    }
    if event {
        assert_eq!(frames.request(()), !pending);
    }
    let due = frames.take();
    assert_eq!(due.len(), usize::from(pending || event));
    assert!(frames.take().is_empty());
    if redraw && !due.is_empty() {
        assert!(frames.request(()));
    }
    assert_eq!(
        frames.take().len(),
        usize::from(redraw && (pending || event))
    );
    assert!(frames.take().is_empty());
    assert!(frames.request(()));
    assert_eq!(frames.take().len(), 1);
}

#[test]
fn every_two_window_transition_coalesces_and_drains() {
    for pending in 0..4 {
        for events in 0..4 {
            for redraw in 0..4 {
                check(pending, events, redraw);
            }
        }
    }
}
