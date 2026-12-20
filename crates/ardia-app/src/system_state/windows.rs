use std::ffi::c_void;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Memory::{
    CreateMemoryResourceNotification, GetProcessHeap, HeapCompact, HighMemoryResourceNotification,
    LowMemoryResourceNotification, QueryMemoryResourceNotification,
};
use windows_sys::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, GetSystemPowerStatus, HPOWERNOTIFY,
    PowerSettingRegisterNotification, PowerSettingUnregisterNotification, SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_POWER_SAVING_STATUS,
};
use windows_sys::Win32::System::Threading::{
    CloseThreadpoolWait, CreateThreadpoolWait, PTP_CALLBACK_INSTANCE, PTP_WAIT, SetThreadpoolWait,
};
use windows_sys::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;

use crate::system_state::{
    MemoryPressure, SystemState, windows_memory_pressure, windows_power_state,
};

pub(crate) const CAN_FORCE_LOW_POWER: bool = false;

const NORMAL_MEMORY_RECHECK_SECS: i64 = 60;
const ELEVATED_MEMORY_RECHECK_SECS: i64 = 30;

struct SyncParams(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS);

unsafe impl Sync for SyncParams {}

static POWER_PARAMS: SyncParams = SyncParams(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
    Callback: Some(power_callback),
    Context: std::ptr::null_mut(),
});

struct MemoryWait {
    wait: PTP_WAIT,
    low: HANDLE,
    high: HANDLE,
}

unsafe impl Send for MemoryWait {}
unsafe impl Sync for MemoryWait {}

static LOW_MEMORY_HANDLE: OnceLock<Option<usize>> = OnceLock::new();
static MEMORY_WAIT: OnceLock<MemoryWait> = OnceLock::new();

fn valid_handle(handle: HANDLE) -> bool {
    !handle.is_null() && handle != INVALID_HANDLE_VALUE
}

fn low_memory_handle() -> Option<HANDLE> {
    LOW_MEMORY_HANDLE
        .get_or_init(|| {
            let handle = unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) };
            valid_handle(handle).then_some(handle as usize)
        })
        .map(|raw| raw as HANDLE)
}

fn query_low_memory(handle: HANDLE) -> bool {
    let mut signaled = 0i32;
    let ok = unsafe { QueryMemoryResourceNotification(handle, &raw mut signaled) };
    ok != 0 && signaled != 0
}

fn relative_timeout(seconds: i64) -> FILETIME {
    let ticks = seconds.saturating_mul(-10_000_000) as u64;
    FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }
}

fn arm_memory_wait(state: &MemoryWait, pressure: MemoryPressure) {
    if query_low_memory(state.low) {
        let timeout = relative_timeout(ELEVATED_MEMORY_RECHECK_SECS);
        unsafe { SetThreadpoolWait(state.wait, state.high, &raw const timeout) };
    } else {
        let secs = if pressure == MemoryPressure::Normal {
            NORMAL_MEMORY_RECHECK_SECS
        } else {
            ELEVATED_MEMORY_RECHECK_SECS
        };
        let timeout = relative_timeout(secs);
        unsafe { SetThreadpoolWait(state.wait, state.low, &raw const timeout) };
    }
}

unsafe extern "system" fn power_callback(
    _context: *const c_void,
    _kind: u32,
    _setting: *const c_void,
) -> u32 {
    if let Some(hub) = crate::system_state::WatchHub::existing() {
        hub.refresh_with(read);
    }
    ERROR_SUCCESS
}

fn read_memory_pressure_only() -> MemoryPressure {
    let mut memory: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    memory.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let memory_ok = unsafe { GlobalMemoryStatusEx(&raw mut memory) } != 0;
    let (physical_memory, avail_memory) = if memory_ok {
        (memory.ullTotalPhys, memory.ullAvailPhys)
    } else {
        (0, 0)
    };
    let low_memory = low_memory_handle().is_some_and(query_low_memory);
    windows_memory_pressure(physical_memory, avail_memory, low_memory)
}

unsafe extern "system" fn memory_wait_callback(
    _instance: PTP_CALLBACK_INSTANCE,
    _context: *mut c_void,
    _wait: PTP_WAIT,
    _result: u32,
) {
    let pressure = if let Some(hub) = crate::system_state::WatchHub::existing() {
        let next = read_memory_pressure_only();
        hub.refresh_memory_pressure(next);
        next
    } else {
        MemoryPressure::Normal
    };
    if let Some(wait) = MEMORY_WAIT.get() {
        arm_memory_wait(wait, pressure);
    }
}

pub fn read() -> SystemState {
    let mut power: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let power_ok = unsafe { GetSystemPowerStatus(&raw mut power) } != 0;
    let (on_battery, battery_level, low_power_mode) = if power_ok {
        windows_power_state(
            power.ACLineStatus,
            power.BatteryFlag,
            power.BatteryLifePercent,
            power.SystemStatusFlag,
        )
    } else {
        (false, None, false)
    };

    let mut memory: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    memory.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let memory_ok = unsafe { GlobalMemoryStatusEx(&raw mut memory) } != 0;
    let (physical_memory, avail_memory) = if memory_ok {
        (memory.ullTotalPhys, memory.ullAvailPhys)
    } else {
        (0, 0)
    };
    let low_memory = low_memory_handle().is_some_and(query_low_memory);

    SystemState {
        on_battery,
        battery_level,
        low_power_mode,
        memory_pressure: windows_memory_pressure(physical_memory, avail_memory, low_memory),
        physical_memory,
    }
}

pub(crate) fn start_notifications() -> bool {
    let Some(low) = low_memory_handle() else {
        return false;
    };
    let high = unsafe { CreateMemoryResourceNotification(HighMemoryResourceNotification) };
    if !valid_handle(high) {
        return false;
    }

    let guids = [
        GUID_ACDC_POWER_SOURCE,
        GUID_BATTERY_PERCENTAGE_REMAINING,
        GUID_POWER_SAVING_STATUS,
    ];
    let mut registered: Vec<HPOWERNOTIFY> = Vec::with_capacity(guids.len());
    for guid in &guids {
        let mut handle: *mut c_void = std::ptr::null_mut();
        let status = unsafe {
            PowerSettingRegisterNotification(
                guid,
                DEVICE_NOTIFY_CALLBACK,
                (&raw const POWER_PARAMS.0).cast_mut().cast(),
                &raw mut handle,
            )
        };
        if status == ERROR_SUCCESS && !handle.is_null() {
            registered.push(handle as HPOWERNOTIFY);
        } else {
            log::debug!("power setting notification skipped: status={status}");
        }
    }

    let wait = unsafe {
        CreateThreadpoolWait(
            Some(memory_wait_callback),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if wait == 0 {
        for active in registered {
            unsafe { PowerSettingUnregisterNotification(active) };
        }
        unsafe { CloseHandle(high) };
        return false;
    }

    if MEMORY_WAIT.set(MemoryWait { wait, low, high }).is_err() {
        unsafe { CloseThreadpoolWait(wait) };
        for active in registered {
            unsafe { PowerSettingUnregisterNotification(active) };
        }
        unsafe { CloseHandle(high) };
        return false;
    }

    if let Some(wait) = MEMORY_WAIT.get() {
        arm_memory_wait(wait, read().memory_pressure);
    }
    true
}

pub fn trim_process_memory(_engine_trimmed: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static TRIM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    struct TrimInFlightGuard;
    impl Drop for TrimInFlightGuard {
        fn drop(&mut self) {
            TRIM_IN_FLIGHT.store(false, Ordering::Release);
        }
    }
    if TRIM_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return;
    }
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-memory-trim".into())
        .spawn(move || {
            let _counting = carried.enter();
            let _guard = TrimInFlightGuard;
            let heap = unsafe { GetProcessHeap() };
            if valid_handle(heap) {
                unsafe {
                    HeapCompact(heap, 0);
                }
            }
        });
    if spawned.is_err() {
        TRIM_IN_FLIGHT.store(false, Ordering::Release);
    }
}

#[cfg(test)]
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
