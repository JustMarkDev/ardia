#[cfg_attr(not(any(target_os = "linux", windows)), path = "unsupported.rs")]
mod hosted;

fn main() {
    hosted::run();
}
