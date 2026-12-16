#[cfg(windows)]
mod windows;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Once, OnceLock};

use parking_lot::Mutex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryPressure {
    #[default]
    Normal,
    Warning,
    Critical,
}

impl MemoryPressure {
    pub fn from_level(level: i64) -> Self {
        match level {
            2 => MemoryPressure::Warning,
            4 => MemoryPressure::Critical,
            _ => MemoryPressure::Normal,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MemoryPressure::Normal => "normal",
            MemoryPressure::Warning => "warning",
            MemoryPressure::Critical => "critical",
        }
    }

    pub const fn severity(self) -> u8 {
        match self {
            MemoryPressure::Normal => 0,
            MemoryPressure::Warning => 1,
            MemoryPressure::Critical => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SystemState {
    pub on_battery: bool,
    pub battery_level: Option<f64>,
    pub low_power_mode: bool,
    pub memory_pressure: MemoryPressure,
    pub physical_memory: u64,
}

impl SystemState {
    pub(crate) fn low_battery(self) -> bool {
        self.battery_level
            .is_some_and(|level| (level * 100.0).round() <= 20.0)
    }
}

pub const LOW_POWER_TEST_KEY: &str = "lowPowerMode";

pub fn low_power_forced(scratch: bool, test: Option<&str>) -> bool {
    if !cfg!(target_os = "macos") || !scratch {
        return false;
    }
    test.filter(|_| !crate::control_peer::signed_for_distribution())
        .and_then(|text| crate::control_peer::test_value(text, LOW_POWER_TEST_KEY))
        .is_some_and(|value| crate::control_peer::truthy(&value))
}

#[cfg(any(windows, test))]
pub(crate) fn windows_memory_pressure(
    total_phys: u64,
    avail_phys: u64,
    low_memory_signaled: bool,
) -> MemoryPressure {
    if total_phys == 0 {
        return if low_memory_signaled {
            MemoryPressure::Warning
        } else {
            MemoryPressure::Normal
        };
    }
    let total = u128::from(total_phys);
    let avail = u128::from(avail_phys);
    if avail.saturating_mul(20) < total {
        MemoryPressure::Critical
    } else if avail.saturating_mul(10) < total || low_memory_signaled {
        MemoryPressure::Warning
    } else {
        MemoryPressure::Normal
    }
}

#[cfg(any(windows, test))]
pub(crate) fn windows_power_state(
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
) -> (bool, Option<f64>, bool) {
    let on_battery = ac_line_status == 0;
    let has_battery =
        (battery_flag & 128) == 0 && battery_flag != 255 && battery_life_percent <= 100;
    let battery_level = has_battery.then(|| f64::from(battery_life_percent) / 100.0);
    let low_power_mode = (system_status_flag & 1) != 0;
    (on_battery, battery_level, low_power_mode)
}

pub fn trim_process_memory() {
    #[cfg(windows)]
    windows::trim_process_memory();
}

pub fn read() -> SystemState {
    #[cfg(target_os = "macos")]
    {
        let (on_battery, battery_level) = mac::battery();
        SystemState {
            on_battery,
            battery_level,
            low_power_mode: mac::low_power_mode(),
            memory_pressure: MemoryPressure::from_level(
                mac::sysctl_number(c"kern.memorystatus_vm_pressure_level").unwrap_or(1),
            ),
            physical_memory: mac::physical_memory(),
        }
    }
    #[cfg(windows)]
    {
        windows::read()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        SystemState::default()
    }
}

type Listener = Arc<dyn Fn() + Send + Sync>;

struct WatchHub {
    refresh_lock: Mutex<()>,
    state: Mutex<SystemState>,
    listeners: Mutex<Vec<(u64, Listener)>>,
    next_id: AtomicU64,
    active: AtomicBool,
    started: Once,
}

static WATCH_HUB: OnceLock<WatchHub> = OnceLock::new();

impl WatchHub {
    fn new(initial: SystemState) -> Self {
        WatchHub {
            refresh_lock: Mutex::new(()),
            state: Mutex::new(initial),
            listeners: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            active: AtomicBool::new(false),
            started: Once::new(),
        }
    }

    fn global() -> &'static Self {
        let hub = WATCH_HUB.get_or_init(|| WatchHub::new(read()));
        #[cfg(target_os = "macos")]
        hub.start_with(mac::start_notifications, read);
        #[cfg(windows)]
        hub.start_with(windows::start_notifications, read);
        #[cfg(not(any(target_os = "macos", windows)))]
        hub.start_with(|| false, read);
        hub
    }

    fn start_with(&self, register: impl FnOnce() -> bool, reader: impl FnOnce() -> SystemState) {
        self.started.call_once(|| {
            if register() {
                self.refresh_with(reader);
                self.active.store(true, Ordering::Release);
            }
        });
    }

    #[cfg(any(target_os = "macos", windows))]
    fn refresh(&self) {
        self.refresh_with(read);
    }

    #[cfg(windows)]
    fn pressure(&self) -> MemoryPressure {
        self.state.lock().memory_pressure
    }

    fn refresh_with(&self, reader: impl FnOnce() -> SystemState) {
        let changed = {
            let _refresh = self.refresh_lock.lock();
            let next = reader();
            let mut guard = self.state.lock();
            let previous = std::mem::replace(&mut *guard, next);
            previous.on_battery != next.on_battery
                || previous.low_power_mode != next.low_power_mode
                || previous.memory_pressure != next.memory_pressure
                || previous.physical_memory != next.physical_memory
                || previous.low_battery() != next.low_battery()
        };
        if changed {
            self.notify_listeners();
        }
    }

    fn notify_listeners(&self) {
        let targets: Vec<Listener> = self
            .listeners
            .lock()
            .iter()
            .map(|(_, listener)| Arc::clone(listener))
            .collect();
        for listener in targets {
            listener();
        }
    }

    fn subscribe(&self, listener: Listener) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.listeners.lock().push((id, listener));
        id
    }

    fn unsubscribe(&self, id: u64) {
        self.listeners.lock().retain(|(known, _)| *known != id);
    }
}

pub struct WatchGuard {
    id: u64,
}

impl std::fmt::Debug for WatchGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchGuard").field("id", &self.id).finish()
    }
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        if let Some(hub) = WATCH_HUB.get() {
            hub.unsubscribe(self.id);
        }
    }
}

pub fn watch(on_change: Listener) -> WatchGuard {
    let hub = WatchHub::global();
    let id = hub.subscribe(on_change);
    WatchGuard { id }
}

pub fn is_watching() -> bool {
    WATCH_HUB
        .get()
        .is_some_and(|hub| hub.active.load(Ordering::Acquire))
}

pub fn current_for(force_low_power: bool) -> SystemState {
    current_for_hub(WATCH_HUB.get(), force_low_power)
}

fn current_for_hub(hub: Option<&WatchHub>, force_low_power: bool) -> SystemState {
    let mut state = match hub {
        Some(hub) if hub.active.load(Ordering::Acquire) => *hub.state.lock(),
        _ => read(),
    };
    state.low_power_mode |= force_low_power;
    state
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CStr, c_char, c_void};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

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
        fn CFStringCreateWithCString(allocator: CfRef, text: *const c_char, encoding: u32)
        -> CfRef;
        fn CFStringGetCString(text: CfRef, buffer: *mut c_char, size: isize, encoding: u32)
        -> bool;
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
        let ok =
            unsafe { CFStringGetCString(text, buffer.as_mut_ptr(), buffer.len() as isize, UTF8) };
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

    pub fn battery() -> (bool, Option<f64>) {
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
                let kind = type_key.as_ref().and_then(|key| {
                    rust_string(unsafe { CFDictionaryGetValue(description, key.0) })
                });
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

    pub fn low_power_mode() -> bool {
        let enabled: Bool = unsafe {
            let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            msg_send![&*info, isLowPowerModeEnabled]
        };
        enabled.as_bool()
    }

    pub fn physical_memory() -> u64 {
        static MEMORY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        *MEMORY.get_or_init(|| {
            sysctl_number(c"hw.memsize")
                .and_then(|bytes| u64::try_from(bytes).ok())
                .unwrap_or(0)
        })
    }

    pub fn sysctl_number(name: &CStr) -> Option<i64> {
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
        if let Some(hub) = super::WATCH_HUB.get() {
            hub.refresh();
        }
    }

    pub fn start_notifications() -> bool {
        let queue =
            unsafe { dispatch_queue_create(c"com.ardia.system-state".as_ptr(), std::ptr::null()) };
        if queue.is_null() {
            return false;
        }
        let power_block = block2::RcBlock::new(|_token: i32| {
            if let Some(hub) = super::WATCH_HUB.get() {
                hub.refresh();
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
            unsafe { dispatch_release(queue) };
            return false;
        }

        let pressure = unsafe {
            dispatch_source_create(
                &raw const _dispatch_source_type_memorypressure,
                0,
                DISPATCH_MEMORYPRESSURE_ALL,
                queue,
            )
        };
        if pressure.is_null() {
            unsafe {
                notify_cancel(power_token);
                dispatch_release(queue);
            }
            return false;
        }
        unsafe {
            dispatch_source_set_event_handler_f(pressure, refresh_from_source);
        }

        let queue_addr = queue as usize;
        let low_power_block =
            block2::RcBlock::new(move |_note: std::ptr::NonNull<AnyObject>| unsafe {
                dispatch_async_f(
                    queue_addr as *const DispatchQueue,
                    std::ptr::null_mut(),
                    refresh_from_source,
                );
            });
        let center: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
        let observer: Option<Retained<AnyObject>> = center.and_then(|center| {
            let name = objc2_foundation::NSString::from_str(
                "NSProcessInfoPowerStateDidChangeNotification",
            );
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_levels_follow_the_kernel_numbers() {
        assert_eq!(MemoryPressure::from_level(1), MemoryPressure::Normal);
        assert_eq!(MemoryPressure::from_level(2), MemoryPressure::Warning);
        assert_eq!(MemoryPressure::from_level(4), MemoryPressure::Critical);
        assert_eq!(MemoryPressure::from_level(-3), MemoryPressure::Normal);
    }

    #[test]
    fn only_a_scratch_mac_test_instance_can_fake_low_power_mode() {
        let test_build =
            cfg!(target_os = "macos") && !crate::control_peer::signed_for_distribution();
        assert_eq!(low_power_forced(true, Some("lowPowerMode")), test_build);
        assert_eq!(
            low_power_forced(true, Some("appMenu, lowPowerMode=1")),
            test_build
        );
        assert!(!low_power_forced(true, Some("lowPowerMode=0")));
        assert!(!low_power_forced(true, Some("appMenu")));
        assert!(!low_power_forced(true, None));
        assert!(!low_power_forced(false, Some("lowPowerMode")));
    }

    #[cfg(target_os = "macos")]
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

    #[test]
    fn watch_hub_notifies_only_on_state_change_and_unsubscribes() {
        let initial = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let hub = WatchHub::new(initial);
        hub.active.store(true, Ordering::Release);
        let hits = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&hits);
        let id = hub.subscribe(Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        hub.refresh_with(|| initial);
        assert_eq!(hits.load(Ordering::Relaxed), 0);
        let on_battery = SystemState {
            on_battery: true,
            battery_level: Some(0.8),
            memory_pressure: MemoryPressure::Warning,
            ..initial
        };
        for snapshot in [initial, on_battery] {
            hub.refresh_with(|| snapshot);
            assert_eq!(
                current_for_hub(Some(&hub), true),
                SystemState {
                    low_power_mode: true,
                    ..snapshot
                }
            );
            assert_eq!(current_for_hub(Some(&hub), false), snapshot);
        }
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        for (level, expected) in [(0.79, 1), (0.20, 2), (0.19, 2), (0.21, 3)] {
            let latest = SystemState {
                battery_level: Some(level),
                ..on_battery
            };
            hub.refresh_with(|| latest);
            assert_eq!(current_for_hub(Some(&hub), false), latest);
            assert_eq!(hits.load(Ordering::Relaxed), expected);
        }
        hub.unsubscribe(id);
        let real_low_power = SystemState {
            low_power_mode: true,
            ..on_battery
        };
        hub.refresh_with(|| real_low_power);
        assert_eq!(current_for_hub(Some(&hub), false), real_low_power);
        assert_eq!(hits.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn concurrent_refresh_never_overwrites_newer_state_with_stale_snapshot() {
        use std::sync::Barrier;
        use std::time::Duration;

        let base = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let hub = Arc::new(WatchHub::new(base));
        hub.active.store(true, Ordering::Release);
        let os_low_power = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(Barrier::new(2));

        let hub1 = Arc::clone(&hub);
        let os1 = Arc::clone(&os_low_power);
        let entered1 = Arc::clone(&entered);
        let t1 = std::thread::spawn(move || {
            hub1.refresh_with(|| {
                let low = os1.load(Ordering::Acquire);
                entered1.wait();
                std::thread::sleep(Duration::from_millis(50));
                SystemState {
                    on_battery: true,
                    low_power_mode: low,
                    ..base
                }
            });
        });

        entered.wait();
        os_low_power.store(true, Ordering::Release);
        let hub2 = Arc::clone(&hub);
        let os2 = Arc::clone(&os_low_power);
        let t2 = std::thread::spawn(move || {
            hub2.refresh_with(|| SystemState {
                on_battery: true,
                low_power_mode: os2.load(Ordering::Acquire),
                ..base
            });
        });

        t1.join().expect("first refresh finishes");
        t2.join().expect("second refresh finishes");
        assert!(
            hub.state.lock().low_power_mode,
            "stale snapshot from earlier refresh must not overwrite newer low_power_mode=true"
        );
    }

    #[test]
    fn startup_refresh_captures_transitions_during_observer_registration() {
        let initial = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let transitioned = SystemState {
            on_battery: true,
            low_power_mode: true,
            ..initial
        };
        let hub = WatchHub::new(initial);
        let os_state = Mutex::new(initial);
        hub.start_with(
            || {
                *os_state.lock() = transitioned;
                true
            },
            || *os_state.lock(),
        );
        assert!(hub.active.load(Ordering::Acquire));
        assert_eq!(*hub.state.lock(), transitioned);
    }

    #[test]
    fn windows_pressure_thresholds_and_low_memory_signal_classify_correctly() {
        let ram = 20u64 << 30;
        assert_eq!(
            windows_memory_pressure(ram, ram / 5, false),
            MemoryPressure::Normal
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 5, true),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 10, false),
            MemoryPressure::Normal
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 10 - 1, false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 20, false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 20 - 1, false),
            MemoryPressure::Critical
        );
        let ram_16g = 16u64 << 30;
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g.div_ceil(10), false),
            MemoryPressure::Normal
        );
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g / 10, false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g.div_ceil(20), false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g / 20, false),
            MemoryPressure::Critical
        );
        assert_eq!(windows_memory_pressure(0, 0, false), MemoryPressure::Normal);
        assert_eq!(windows_memory_pressure(0, 0, true), MemoryPressure::Warning);
    }

    #[test]
    fn windows_power_state_decodes_battery_and_energy_saver() {
        assert_eq!(windows_power_state(1, 128, 255, 0), (false, None, false));
        assert_eq!(windows_power_state(0, 1, 75, 0), (true, Some(0.75), false));
        assert_eq!(windows_power_state(0, 2, 18, 1), (true, Some(0.18), true));
        assert_eq!(windows_power_state(1, 255, 100, 1), (false, None, true));
        assert_eq!(windows_power_state(0, 1, 101, 0), (true, None, false));
    }

    #[cfg(windows)]
    #[test]
    fn this_windows_pc_reports_its_memory() {
        let state = read();
        assert!(state.physical_memory > 1 << 30);
        assert!(
            state
                .battery_level
                .is_none_or(|level| (0.0..=1.0).contains(&level))
        );
    }
}
