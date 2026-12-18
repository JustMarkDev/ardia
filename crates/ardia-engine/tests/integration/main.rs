mod desktop_lifecycle_props;
mod fixed_bugs_engine_props;
mod reply_latency;

#[cfg(target_os = "macos")]
#[path = "../support/pip_harness.rs"]
mod pip_harness;

#[cfg(target_os = "macos")]
mod auto_pip_hold;
#[cfg(target_os = "macos")]
mod code_range;
#[cfg(target_os = "macos")]
mod host_answers;
#[cfg(target_os = "macos")]
mod occlusion_frame;
#[cfg(target_os = "macos")]
mod pip_auto_reopen;
#[cfg(target_os = "macos")]
mod pip_click;
#[cfg(target_os = "macos")]
mod pip_document_window;
#[cfg(target_os = "macos")]
mod pip_zoom;
