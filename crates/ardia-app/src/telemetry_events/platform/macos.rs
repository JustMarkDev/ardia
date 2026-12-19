use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};

use super::super::thermal_label;
use super::Graphics;

pub(in crate::telemetry_events) use crate::update_prewarm::last_run_for_current_build as update_prewarm;

type DisplayId = u32;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetActiveDisplayList(max: u32, displays: *mut DisplayId, count: *mut u32) -> i32;
    fn CGDisplayCopyDisplayMode(display: DisplayId) -> *mut std::ffi::c_void;
    fn CGDisplayModeGetWidth(mode: *mut std::ffi::c_void) -> usize;
    fn CGDisplayModeGetPixelWidth(mode: *mut std::ffi::c_void) -> usize;
    fn CGDisplayModeRelease(mode: *mut std::ffi::c_void);
}

pub(in crate::telemetry_events) fn chip() -> Option<String> {
    let name = c"machdep.cpu.brand_string";
    let mut size = 0usize;
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size == 0
    {
        return None;
    }
    let mut buffer = vec![0u8; size];
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    let text = String::from_utf8_lossy(&buffer[..size])
        .trim_end_matches('\0')
        .trim()
        .to_owned();
    Some(text).filter(|t| !t.is_empty())
}

pub(in crate::telemetry_events) fn pressure_level() -> Option<i64> {
    let name = c"kern.memorystatus_vm_pressure_level";
    let mut value: i32 = 0;
    let mut size = std::mem::size_of::<i32>();
    let ok = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&mut value as *mut i32).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    ok.then_some(i64::from(value))
}

#[allow(deprecated)]
pub fn running_image_uuid() -> Option<String> {
    const LC_UUID: u32 = 0x1b;
    const HEADER_64: usize = 32;
    let header = unsafe { libc::_dyld_get_image_header(0) };
    if header.is_null() {
        return None;
    }
    let commands = unsafe { (*header).ncmds };
    let mut at = unsafe { header.cast::<u8>().add(HEADER_64) };
    for _ in 0..commands {
        let (cmd, size) = unsafe {
            (
                at.cast::<u32>().read_unaligned(),
                at.cast::<u32>().add(1).read_unaligned(),
            )
        };
        if cmd == LC_UUID {
            let mut bytes = [0u8; 16];
            unsafe { std::ptr::copy_nonoverlapping(at.add(8), bytes.as_mut_ptr(), 16) };
            return Some(uuid::Uuid::from_bytes(bytes).hyphenated().to_string());
        }
        if size == 0 {
            return None;
        }
        at = unsafe { at.add(size as usize) };
    }
    None
}

pub(in crate::telemetry_events) fn thermal_state() -> Option<&'static str> {
    use objc2::runtime::AnyObject;
    let info: *mut AnyObject =
        unsafe { objc2::msg_send![objc2::class!(NSProcessInfo), processInfo] };
    if info.is_null() {
        return None;
    }
    let state: isize = unsafe { objc2::msg_send![info, thermalState] };
    thermal_label(state)
}

pub(in crate::telemetry_events) fn graphics() -> Option<Graphics> {
    let gpu = MTLCreateSystemDefaultDevice().map(|device| device.name().to_string());
    let (displays, scale) = displays();
    Some(Graphics {
        gpu,
        displays,
        scale,
    })
}

fn displays() -> (u32, f64) {
    let mut count = 0u32;
    unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
    let mut ids = vec![0u32; count as usize];
    unsafe { CGGetActiveDisplayList(count, ids.as_mut_ptr(), &mut count) };
    let scale = ids
        .iter()
        .take(count as usize)
        .filter_map(|id| {
            let mode = unsafe { CGDisplayCopyDisplayMode(*id) };
            if mode.is_null() {
                return None;
            }
            let width = unsafe { CGDisplayModeGetWidth(mode) };
            let pixels = unsafe { CGDisplayModeGetPixelWidth(mode) };
            unsafe { CGDisplayModeRelease(mode) };
            (width > 0).then(|| pixels as f64 / width as f64)
        })
        .fold(0.0, f64::max);
    (count, scale)
}

pub(in crate::telemetry_events) fn cpu_and_wakeups() -> Option<(f64, f64)> {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let read = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        )
    };
    if read == 0 {
        let (numer, denom) = timebase();
        if denom == 0 {
            return None;
        }
        let ticks = (info.ri_user_time + info.ri_system_time) as f64;
        let cpu_ms = ticks * f64::from(numer) / f64::from(denom) / 1_000_000.0;
        let wakeups = (info.ri_pkg_idle_wkups + info.ri_interrupt_wkups) as f64;
        return Some((cpu_ms, wakeups));
    }
    None
}

#[allow(deprecated)]
fn timebase() -> (u32, u32) {
    let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
    unsafe { libc::mach_timebase_info(&mut timebase) };
    (timebase.numer, timebase.denom)
}

#[test]
fn freeze_and_suggest_mappings_match_the_old_tables() {
    use crate::telemetry_events::{suggest_outcome, tabs_floor};

    assert_eq!(tabs_floor(0), 0);
    assert_eq!(tabs_floor(24), 10);
    assert_eq!(tabs_floor(2000), 1000);
    assert_eq!(thermal_label(2), Some("serious"));
    assert_eq!(thermal_label(9), None);
    assert_eq!(suggest_outcome(200, false), 0);
    assert_eq!(suggest_outcome(429, true), 1);
    assert_eq!(suggest_outcome(500, false), 2);
    assert!(running_image_uuid().is_some_and(|id| id.len() == 36));
}

#[test]
fn hardware_props_include_graphics_and_display_scale() {
    let props = crate::telemetry_events::hardware_props();
    assert!(props.contains_key("gpu"));
    assert!(props.contains_key("displays"));
    assert!(props.contains_key("max_scale"));
}
