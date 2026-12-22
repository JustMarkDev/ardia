#[cfg_attr(not(unix), path = "../common/unsupported_harness.rs")]
mod cases;

fn main() {
    cases::run();
}
