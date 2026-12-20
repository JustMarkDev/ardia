use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

use crate::system_state::{MemoryPressure, SystemState};

pub(crate) const CAN_FORCE_LOW_POWER: bool = true;

const MACOS_PRESSURE_RELIEF_GOAL: usize = 16 << 20;
const QOS_CLASS_BACKGROUND: c_uint = 0x09;

static TRIM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct TrimInFlightGuard;

impl Drop for TrimInFlightGuard {
    fn drop(&mut self) {
        TRIM_IN_FLIGHT.store(false, Ordering::Release);
    }
}

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    fn pthread_set_qos_class_self_np(qos_class: c_uint, relative_priority: c_int) -> c_int;
}

pub fn trim_process_memory(engine_trimmed: bool) {
    if engine_trimmed || TRIM_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return;
    }
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-memory-trim".into())
        .spawn(move || {
            let _counting = carried.enter();
            let _guard = TrimInFlightGuard;
            unsafe {
                pthread_set_qos_class_self_np(QOS_CLASS_BACKGROUND, 0);
            }
            let released = unsafe {
                malloc_zone_pressure_relief(std::ptr::null_mut(), MACOS_PRESSURE_RELIEF_GOAL)
            };
            log::debug!("the malloc zones returned {released} bytes to the system");
        });
    if spawned.is_err() {
        TRIM_IN_FLIGHT.store(false, Ordering::Release);
    }
}

fn read_memory_pressure_only() -> MemoryPressure {
    MemoryPressure::from_level(sysctl_number(c"kern.memorystatus_vm_pressure_level").unwrap_or(1))
}

pub fn read() -> SystemState {
    let (on_battery, battery_level) = battery();
    SystemState {
        on_battery,
        battery_level,
        low_power_mode: low_power_mode(),
        memory_pressure: read_memory_pressure_only(),
        physical_memory: physical_memory(),
    }
}

type CfRef = *const c_void;

const UTF8: u32 = 0x0800_0100;
const NUMBER_DOUBLE: isize = 13;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CfRef;
    fn IOPSCopyPowerSourcesList(blob: CfRef) -> CfRef;
    fn IOPSGetPowerSourceDescription(blob: CfRef, source: CfRef) -> CfRef;
    fn IOPSGetProvidingPowerSourceType(blob: CfRef) -> CfRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: CfRef);
    fn CFArrayGetCount(array: CfRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CfRef, index: isize) -> CfRef;
    fn CFDictionaryGetValue(dictionary: CfRef, key: CfRef) -> CfRef;
    fn CFNumberGetValue(number: CfRef, kind: isize, out: *mut c_void) -> bool;
    fn CFStringCreateWithCString(allocator: CfRef, text: *const c_char, encoding: u32) -> CfRef;
    fn CFStringGetCString(text: CfRef, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
}

struct Owned(CfRef);

impl Owned {
    fn new(value: CfRef) -> Option<Self> {
        (!value.is_null()).then_some(Owned(value))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

fn cf_string(text: &CStr) -> Option<Owned> {
    Owned::new(unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) })
}

fn rust_string(text: CfRef) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let mut buffer = [0 as c_char; 64];
    let ok = unsafe { CFStringGetCString(text, buffer.as_mut_ptr(), buffer.len() as isize, UTF8) };
    ok.then(|| {
        unsafe { CStr::from_ptr(buffer.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    })
}

fn number(dictionary: CfRef, key: &CStr) -> Option<f64> {
    let key = cf_string(key)?;
    let value = unsafe { CFDictionaryGetValue(dictionary, key.0) };
    if value.is_null() {
        return None;
    }
    let mut out = 0f64;
    let ok = unsafe { CFNumberGetValue(value, NUMBER_DOUBLE, (&raw mut out).cast()) };
    ok.then_some(out)
}

fn battery() -> (bool, Option<f64>) {
    let Some(info) = Owned::new(unsafe { IOPSCopyPowerSourcesInfo() }) else {
        return (false, None);
    };
    let providing = rust_string(unsafe { IOPSGetProvidingPowerSourceType(info.0) });
    let mut level = None;
    if let Some(list) = Owned::new(unsafe { IOPSCopyPowerSourcesList(info.0) }) {
        let type_key = cf_string(c"Type");
        for index in 0..unsafe { CFArrayGetCount(list.0) } {
            let source = unsafe { CFArrayGetValueAtIndex(list.0, index) };
            let description = unsafe { IOPSGetPowerSourceDescription(info.0, source) };
            if description.is_null() {
                continue;
            }
            let kind = type_key
                .as_ref()
                .and_then(|key| rust_string(unsafe { CFDictionaryGetValue(description, key.0) }));
            if kind.as_deref() != Some("InternalBattery") {
                continue;
            }
            if let (Some(current), Some(max)) = (
                number(description, c"Current Capacity"),
                number(description, c"Max Capacity"),
            ) && max > 0.0
            {
                level = Some(current / max);
            }
        }
    }
    (providing.as_deref() == Some("Battery Power"), level)
}

fn low_power_mode() -> bool {
    let enabled: Bool = unsafe {
        let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
        msg_send![&*info, isLowPowerModeEnabled]
    };
    enabled.as_bool()
}

fn physical_memory() -> u64 {
    static MEMORY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MEMORY.get_or_init(|| {
        sysctl_number(c"hw.memsize")
            .and_then(|bytes| u64::try_from(bytes).ok())
            .unwrap_or(0)
    })
}

fn sysctl_number(name: &CStr) -> Option<i64> {
    let mut buffer = [0u8; 8];
    let mut size = buffer.len();
    let ok = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    match (ok, size) {
        (true, 4) => Some(i64::from(i32::from_ne_bytes([
            buffer[0], buffer[1], buffer[2], buffer[3],
        ]))),
        (true, 8) => Some(i64::from_ne_bytes(buffer)),
        _ => None,
    }
}

const DISPATCH_MEMORYPRESSURE_ALL: usize = 0x01 | 0x02 | 0x04;
const NOTIFY_STATUS_OK: u32 = 0;

#[repr(C)]
struct DispatchQueue {
    _opaque: [u8; 0],
}

#[repr(C)]
struct DispatchSourceType {
    _private: [u8; 0],
}

unsafe extern "C" {
    static _dispatch_source_type_memorypressure: DispatchSourceType;
    fn dispatch_queue_attr_make_with_qos_class(
        attr: *const c_void,
        qos: libc::qos_class_t,
        relative_priority: i32,
    ) -> *const c_void;
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_async_f(
        queue: *const DispatchQueue,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
    fn dispatch_source_create(
        kind: *const DispatchSourceType,
        handle: usize,
        mask: usize,
        queue: *mut c_void,
    ) -> *mut c_void;
    fn dispatch_source_set_event_handler_f(
        source: *mut c_void,
        handler: extern "C" fn(*mut c_void),
    );
    fn dispatch_source_cancel(source: *mut c_void);
    fn dispatch_resume(object: *mut c_void);
    fn dispatch_release(object: *mut c_void);
    fn notify_register_dispatch(
        name: *const c_char,
        out_token: *mut i32,
        queue: *mut c_void,
        handler: &block2::Block<dyn Fn(i32)>,
    ) -> u32;
    fn notify_cancel(token: i32) -> u32;
}

extern "C" fn refresh_from_source(_context: *mut c_void) {
    if let Some(hub) = crate::system_state::WatchHub::existing() {
        hub.refresh_with(read);
    }
}

extern "C" fn refresh_memory_pressure_from_source(_context: *mut c_void) {
    if let Some(hub) = crate::system_state::WatchHub::existing() {
        hub.refresh_memory_pressure(read_memory_pressure_only());
    }
}

pub(crate) fn start_notifications() -> bool {
    let utility_attr = unsafe {
        dispatch_queue_attr_make_with_qos_class(
            std::ptr::null(),
            libc::qos_class_t::QOS_CLASS_UTILITY,
            0,
        )
    };
    let queue = unsafe { dispatch_queue_create(c"com.ardia.system-state".as_ptr(), utility_attr) };
    if queue.is_null() {
        return false;
    }
    let pressure_queue =
        unsafe { dispatch_queue_create(c"com.ardia.memory-pressure".as_ptr(), utility_attr) };
    if pressure_queue.is_null() {
        unsafe { dispatch_release(queue) };
        return false;
    }
    let power_block = block2::RcBlock::new(|_token: i32| {
        if let Some(hub) = crate::system_state::WatchHub::existing() {
            hub.refresh_with(read);
        }
    });
    let mut power_token = 0i32;
    let power_ok = unsafe {
        notify_register_dispatch(
            c"com.apple.system.powersources".as_ptr(),
            &raw mut power_token,
            queue,
            &power_block,
        ) == NOTIFY_STATUS_OK
    };
    if !power_ok {
        unsafe {
            dispatch_release(pressure_queue);
            dispatch_release(queue);
        }
        return false;
    }

    let pressure = unsafe {
        dispatch_source_create(
            &raw const _dispatch_source_type_memorypressure,
            0,
            DISPATCH_MEMORYPRESSURE_ALL,
            pressure_queue,
        )
    };
    if pressure.is_null() {
        unsafe {
            notify_cancel(power_token);
            dispatch_release(pressure_queue);
            dispatch_release(queue);
        }
        return false;
    }
    unsafe {
        dispatch_source_set_event_handler_f(pressure, refresh_memory_pressure_from_source);
    }

    let queue_addr = queue as usize;
    let low_power_block = block2::RcBlock::new(move |_note: std::ptr::NonNull<AnyObject>| unsafe {
        dispatch_async_f(
            queue_addr as *const DispatchQueue,
            std::ptr::null_mut(),
            refresh_from_source,
        );
    });
    let center: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
    let observer: Option<Retained<AnyObject>> = center.and_then(|center| {
        let name =
            objc2_foundation::NSString::from_str("NSProcessInfoPowerStateDidChangeNotification");
        unsafe {
            msg_send![
                &*center,
                addObserverForName: &*name,
                object: std::ptr::null::<AnyObject>(),
                queue: std::ptr::null::<AnyObject>(),
                usingBlock: &*low_power_block
            ]
        }
    });
    let Some(observer) = observer else {
        unsafe {
            notify_cancel(power_token);
            dispatch_source_cancel(pressure);
            dispatch_resume(pressure);
            dispatch_release(pressure);
            dispatch_release(pressure_queue);
            dispatch_release(queue);
        }
        return false;
    };
    unsafe {
        dispatch_resume(pressure);
    }
    std::mem::forget(power_block);
    std::mem::forget(observer);
    std::mem::forget(low_power_block);
    true
}

#[cfg(test)]
#[test]
fn this_mac_reports_its_memory() {
    let state = read();
    assert!(state.physical_memory > 1 << 30);
    assert!(
        state
            .battery_level
            .is_none_or(|level| (0.0..=1.5).contains(&level))
    );
}
