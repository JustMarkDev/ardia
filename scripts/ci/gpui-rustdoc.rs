use std::{env, process};

fn main() {
    if let Ok(package) = env::var("CARGO_PKG_NAME") {
        let selected = env::var("GPUI_DOCTEST_PACKAGES").unwrap();
        if !selected.split(',').any(|name| name == package)
            && env::args_os()
                .skip(1)
                .any(|arg| arg == "--test" || arg.as_encoded_bytes().starts_with(b"@"))
        {
            return;
        }
    }
    let status = process::Command::new(env::var_os("GPUI_RUSTDOC").unwrap())
        .args(env::args_os().skip(1))
        .status()
        .expect("failed to run rustdoc");
    process::exit(status.code().unwrap_or(1));
}
