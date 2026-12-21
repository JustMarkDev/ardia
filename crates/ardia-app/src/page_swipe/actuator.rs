use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ardia_ui::sidebar::motion_clock;
use ardia_ui::window::swipe_overlay::DetentWeight;
use objc2_core_foundation::{CFRetained, CFType};

const RETRY_AFTER: Duration = Duration::from_secs(2);

unsafe extern "C" {
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
}

type Devices = unsafe extern "C" fn() -> *mut CFType;
type DeviceId = unsafe extern "C" fn(*const c_void, *mut u64) -> i32;
type Create = unsafe extern "C" fn(u64) -> *mut CFType;
type Open = unsafe extern "C" fn(&CFType) -> i32;
type Actuate = unsafe extern "C" fn(&CFType, i32, u32, f32, f32) -> i32;

struct Driver {
    devices: Devices,
    device_id: DeviceId,
    create: Create,
    open: Open,
    actuate: Actuate,
}

impl Driver {
    fn load() -> Option<Self> {
        let library = unsafe {
            libc::dlopen(
                c"/System/Library/PrivateFrameworks/MultitouchSupport.framework/MultitouchSupport"
                    .as_ptr(),
                libc::RTLD_LOCAL | libc::RTLD_LAZY,
            )
        };
        if library.is_null() {
            return None;
        }
        macro_rules! symbol {
            ($name:literal, $signature:ty) => {{
                let address = NonNull::new(unsafe { libc::dlsym(library, $name.as_ptr()) })?;
                unsafe { std::mem::transmute::<*mut c_void, $signature>(address.as_ptr()) }
            }};
        }
        Some(Self {
            devices: symbol!(c"MTDeviceCreateList", Devices),
            device_id: symbol!(c"MTDeviceGetDeviceID", DeviceId),
            create: symbol!(c"MTActuatorCreateFromDeviceID", Create),
            open: symbol!(c"MTActuatorOpen", Open),
            actuate: symbol!(c"MTActuatorActuate", Actuate),
        })
    }

    fn connect(&self) -> Option<CFRetained<CFType>> {
        let list = NonNull::new(unsafe { (self.devices)() })?;
        let devices = unsafe { CFRetained::from_raw(list) };
        let array: *const c_void = std::ptr::from_ref::<CFType>(&devices).cast();
        let mut actuators = (0..unsafe { CFArrayGetCount(array) }).filter_map(|index| {
            let device = unsafe { CFArrayGetValueAtIndex(array, index) };
            let mut id = 0;
            if device.is_null() || unsafe { (self.device_id)(device, &mut id) } != 0 {
                return None;
            }
            let raw = NonNull::new(unsafe { (self.create)(id) })?;
            let actuator = unsafe { CFRetained::from_raw(raw) };
            (unsafe { (self.open)(&actuator) } == 0).then_some(actuator)
        });
        let first = actuators.next()?;
        actuators.next().is_none().then_some(first)
    }
}

#[derive(Default)]
struct Actuator {
    opened: Option<CFRetained<CFType>>,
    last_attempt: Option<Instant>,
}

fn actuation(weight: DetentWeight) -> i32 {
    match weight {
        DetentWeight::Light => 3,
        DetentWeight::Medium => 4,
        DetentWeight::Strong => 6,
    }
}

fn retry_due(last_attempt: Option<Instant>, now: Instant) -> bool {
    last_attempt.is_none_or(|last| now.saturating_duration_since(last) >= RETRY_AFTER)
}

pub(super) fn click(weight: DetentWeight) -> bool {
    if unsafe { libc::pthread_main_np() } == 0 {
        return false;
    }
    static DRIVER: OnceLock<Option<Driver>> = OnceLock::new();
    thread_local! {
        static ACTUATOR: RefCell<Actuator> = RefCell::default();
    }
    let Some(driver) = DRIVER.get_or_init(Driver::load) else {
        return false;
    };
    ACTUATOR.with_borrow_mut(|state| {
        if state.opened.is_none() {
            let now = motion_clock::now();
            if !retry_due(state.last_attempt, now) {
                return false;
            }
            state.last_attempt = Some(now);
            state.opened = driver.connect();
        }
        let Some(actuator) = &state.opened else {
            return false;
        };
        if unsafe { (driver.actuate)(actuator, actuation(weight), 0, 0., 0.) } == 0 {
            return true;
        }
        state.opened = None;
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heavier_detents_ask_for_stronger_actuations() {
        let strengths = [
            DetentWeight::Light,
            DetentWeight::Medium,
            DetentWeight::Strong,
        ]
        .map(actuation);
        assert_eq!(strengths, [3, 4, 6]);
    }

    #[test]
    fn a_missing_actuator_is_looked_up_again_only_after_the_retry_window() {
        let start = motion_clock::now();
        assert!(retry_due(None, start));
        assert!(!retry_due(Some(start), start));
        assert!(!retry_due(
            Some(start),
            start + RETRY_AFTER - Duration::from_millis(1)
        ));
        assert!(retry_due(Some(start), start + RETRY_AFTER));
        assert!(!retry_due(Some(start + RETRY_AFTER), start));
    }
}
