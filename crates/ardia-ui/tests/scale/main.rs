#[cfg_attr(not(target_os = "macos"), path = "../common/unsupported_harness.rs")]
mod cases;

fn main() {
    cases::run();
}
