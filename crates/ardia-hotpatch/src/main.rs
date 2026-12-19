#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

fn main() -> std::process::ExitCode {
    platform::run()
}
