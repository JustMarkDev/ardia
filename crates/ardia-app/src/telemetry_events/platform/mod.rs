use crate::platform::system_metrics as native;

#[cfg(unix)]
#[path = "unix.rs"]
mod usage;
#[cfg(windows)]
#[path = "windows.rs"]
mod usage;
#[cfg(not(any(unix, windows)))]
#[path = "non_unix.rs"]
mod usage;

use super::ProcessWork;

pub use native::running_image_uuid;
pub(super) use native::{chip, graphics, pressure_level, thermal_state, update_prewarm};
pub use usage::{load_average, resource_usage};

pub(super) fn process_work() -> Option<ProcessWork> {
    Some(ProcessWork {
        cpu_us: usage::process_cpu_us()?,
        wakeups: native::wakeups(),
    })
}

pub(crate) struct Graphics {
    pub gpu: Option<String>,
    pub displays: u32,
    pub scale: f64,
}
