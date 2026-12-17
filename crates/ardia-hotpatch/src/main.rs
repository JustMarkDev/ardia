#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "unsupported.rs"]
mod platform;

fn main() -> std::process::ExitCode {
    platform::run()
}
