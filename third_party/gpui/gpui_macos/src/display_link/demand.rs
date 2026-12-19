use std::cell::Cell;

#[derive(Default)]
pub(crate) struct FrameDemand {
    pending: Cell<bool>,
    follow_up: Cell<bool>,
    continuous_capture: Cell<bool>,
}

impl FrameDemand {
    pub(crate) fn for_capture(films_while_hidden: bool) -> Self {
        Self {
            continuous_capture: Cell::new(films_while_hidden),
            ..Self::default()
        }
    }

    pub(crate) fn use_frame_waker(&self) {
        self.continuous_capture.set(false);
    }

    pub(crate) fn request(&self) -> bool {
        !self.pending.replace(true)
    }

    pub(crate) fn pending(&self) -> bool {
        self.pending.get() || self.continuous_capture.get()
    }

    pub(crate) fn take(&self) -> bool {
        self.pending.replace(false) || self.continuous_capture.get()
    }

    pub(crate) fn has_follow_up(&self, paused: bool) -> bool {
        !paused && self.follow_up.get() && self.pending()
    }

    pub(crate) fn reset_link(&self) {
        self.follow_up.set(false);
    }

    pub(crate) fn end_update(&self, used_drawable: bool) -> bool {
        let pause = !self.pending();
        self.follow_up.set(used_drawable && !pause);
        pause
    }
}
