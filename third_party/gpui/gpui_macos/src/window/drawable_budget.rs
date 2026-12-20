use std::{task::Poll, time::Duration};

pub(super) const PRESENT_RETRIES: u32 = 3;
pub(super) const FRAME_DRAWABLE_WAIT: Duration = Duration::from_micros(1500);
const COLD_DRAWABLE_WAIT: Duration = Duration::from_millis(17);
const MAX_STARTUP_DRAWS: u8 = 16;

pub(super) fn frame_drawable_wait(in_live_resize: bool, has_frame_driver: bool) -> Duration {
    if in_live_resize && has_frame_driver {
        Duration::ZERO
    } else {
        FRAME_DRAWABLE_WAIT
    }
}

#[derive(Default)]
pub(super) struct MainDrawableBudget {
    startup_draws: std::cell::Cell<u8>,
}

impl MainDrawableBudget {
    pub(super) fn wait(&self, live: bool, driver: bool, zoom: bool) -> Duration {
        if driver || live {
            self.startup_draws.set(MAX_STARTUP_DRAWS);
        }
        let count = self.startup_draws.get();
        if count < MAX_STARTUP_DRAWS {
            self.startup_draws.set(count + 1);
        }
        if !live && (zoom || count < MAX_STARTUP_DRAWS) {
            COLD_DRAWABLE_WAIT
        } else {
            frame_drawable_wait(live, driver)
        }
    }
}

#[cfg(any(test, kani))]
fn check_waits(live: bool, driver: bool, count: u8, zoom: bool) {
    let history = MainDrawableBudget {
        startup_draws: count.into(),
    };
    let main = history.wait(live, driver, zoom).as_micros();
    let groups = frame_drawable_wait(live, driver).as_micros();
    assert_eq!(groups, if live && driver { 0 } else { 1500 });
    assert_eq!(
        main > 1500,
        !live && (zoom || (count < MAX_STARTUP_DRAWS && !driver))
    );
    assert!(main == groups || main == 17_000);
    let startup = !live && !driver && count < MAX_STARTUP_DRAWS - 1;
    assert_eq!(
        history.wait(false, false, false) == COLD_DRAWABLE_WAIT,
        startup
    );
    history.wait(false, true, false);
    assert_eq!(history.wait(false, false, false), FRAME_DRAWABLE_WAIT);
}

#[cfg(kani)]
#[kani::proof]
fn cold_main_drawable_allowance() {
    check_waits(kani::any(), kani::any(), kani::any(), kani::any());
}

pub(super) fn quantize_drawable_size(width: u32, height: u32) -> (u32, u32) {
    fn axis(value: u32) -> u32 {
        let step = 1 << (value / 9).max(1).ilog2().min(6);
        value.checked_next_multiple_of(step).unwrap_or(u32::MAX)
    }
    (axis(width), axis(height))
}

#[derive(Default, Debug, PartialEq)]
pub(super) enum Slot<T> {
    #[default]
    Idle,
    Pending,
    Abandoned,
    Ready(T),
}

impl<T> Slot<T> {
    pub(super) fn start(&mut self) -> bool {
        if !matches!(self, Self::Idle) {
            return false;
        }
        *self = Self::Pending;
        true
    }

    pub(super) fn complete(&mut self, value: T) -> Option<T> {
        match self {
            Self::Pending => {
                *self = Self::Ready(value);
                None
            }
            Self::Abandoned => {
                *self = Self::Idle;
                Some(value)
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn finish(&mut self) -> Option<T> {
        match std::mem::take(self) {
            Self::Ready(value) => Some(value),
            Self::Pending => {
                *self = Self::Abandoned;
                None
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn poll(&mut self) -> Poll<T> {
        if matches!(self, Self::Pending) {
            Poll::Pending
        } else {
            Poll::Ready(self.finish().unwrap())
        }
    }
}

#[cfg(any(test, kani))]
fn check_requests(events: [u8; 6]) {
    let mut slot = Slot::Idle;
    let mut worker = None;
    let mut owner = None;
    for (id, event) in events.into_iter().enumerate() {
        match event {
            0 => {
                let free = worker.is_none() && owner.is_none();
                assert_eq!(slot.start(), free);
                if free {
                    worker = Some(id);
                    owner = Some(id);
                }
            }
            1 if worker.is_some() => {
                let value = worker.take().unwrap();
                assert_eq!(slot.complete(value), owner.is_none().then_some(value));
            }
            2 if owner.is_some() => {
                let expected = if worker.is_some() {
                    Poll::Pending
                } else {
                    Poll::Ready(owner.take().unwrap())
                };
                assert_eq!(slot.poll(), expected);
            }
            _ if owner.is_some() => {
                let expected = owner.take().filter(|_| worker.is_none());
                assert_eq!(slot.finish(), expected);
            }
            _ => {}
        }
        assert_eq!(
            matches!(slot, Slot::Idle),
            worker.is_none() && owner.is_none()
        );
    }
    if let Some(id) = worker {
        assert_eq!(slot.complete(id), owner.is_none().then_some(id));
    }
    if let Some(id) = owner {
        assert_eq!(slot.finish(), Some(id));
    }
    assert_eq!(slot, Slot::Idle);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(8)]
fn drawable_request_lifecycle() {
    check_requests(kani::any());
}

#[cfg(kani)]
#[kani::proof]
fn drawable_resize_bounds() {
    let (w, h) = (kani::any::<u32>(), kani::any::<u32>());
    let step = kani::any::<u32>();
    kani::assume((1..=64).contains(&step));
    let (x, y) = quantize_drawable_size(w, h);
    assert!(x >= w && y >= h);
    let max_ratio = |size: u32, bucket: u32| {
        let ratio = if size == bucket { 9u64 } else { 10 };
        assert!(9 * u64::from(bucket) <= ratio * u64::from(size));
        ratio
    };
    assert!(4 * max_ratio(w, x) * max_ratio(h, y) <= 5 * 9 * 9);
    let (larger, smaller) = quantize_drawable_size(w.saturating_add(step), h.saturating_sub(step));
    assert!(larger >= x && smaller <= y);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_driverless_startup_and_native_zoom_can_outwait_the_frame_budget() {
        for bits in 0..8 {
            for count in 0..=MAX_STARTUP_DRAWS {
                check_waits(bits & 1 != 0, bits & 2 != 0, count, bits & 4 != 0);
            }
        }
    }

    #[test]
    fn all_drawable_request_interleavings() {
        for mut code in 0..4usize.pow(6) {
            check_requests(std::array::from_fn(|_| {
                let event = (code % 4) as u8;
                code /= 4;
                event
            }));
        }
    }

    #[test]
    fn drawable_buckets_cover_monotone_resizes_with_at_most_a_quarter_extra_area() {
        for width in (0..=2048).chain(u32::MAX - 128..=u32::MAX) {
            for delta in 1..=64 {
                let height = width.saturating_add(delta);
                let (x, y) = quantize_drawable_size(width, height);
                assert!(width <= x && height <= y && x <= y);
                assert!(
                    4 * u128::from(x) * u128::from(y) <= 5 * u128::from(width) * u128::from(height)
                );
            }
        }
        assert_eq!(quantize_drawable_size(601, 1025), (640, 1088));
        assert_eq!(quantize_drawable_size(602, 1026), (640, 1088));
    }
}
