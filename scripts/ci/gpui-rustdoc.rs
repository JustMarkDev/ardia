use std::{env, process};

fn main() {
    if env::args_os().any(|arg| arg == "--test") {
        let package = env::var("CARGO_PKG_NAME").unwrap();
        let selected = env::var("GPUI_DOCTEST_PACKAGES").unwrap();
        if !selected.split(',').any(|name| name == package) {
            return;
        }
    }
    let status = process::Command::new(env::var_os("GPUI_RUSTDOC").unwrap())
        .args(env::args_os().skip(1))
        .status()
        .expect("failed to run rustdoc");
    process::exit(status.code().unwrap_or(1));
}
