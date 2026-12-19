use std::time::Duration;

pub(super) const PRESENT_RETRIES: u32 = 3;
pub(super) const IMMEDIATE_DRAWABLE_WAIT: Duration = Duration::from_millis(17);
pub(super) const FRAME_DRAWABLE_WAIT: Duration = Duration::from_millis(4);

pub(super) fn frame_drawable_wait(in_live_resize: bool, has_frame_driver: bool) -> Duration {
    if in_live_resize || !has_frame_driver {
        IMMEDIATE_DRAWABLE_WAIT
    } else {
        FRAME_DRAWABLE_WAIT
    }
}
