#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod native;
#[cfg(not(target_os = "macos"))]
#[path = "portable.rs"]
mod native;

#[cfg(unix)]
#[path = "unix.rs"]
mod usage;
#[cfg(not(unix))]
#[path = "non_unix.rs"]
mod usage;

pub use native::running_image_uuid;
pub(super) use native::{
    chip, cpu_and_wakeups, graphics, pressure_level, thermal_state, update_prewarm,
};
pub use usage::{load_average, resource_usage};

pub(super) struct Graphics {
    pub gpu: Option<String>,
    pub displays: u32,
    pub scale: f64,
}
