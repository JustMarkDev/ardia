#[cfg(target_os = "macos")]
mod ast_guard;
#[cfg(target_os = "macos")]
mod cgu_graph;
#[cfg(target_os = "macos")]
mod cli;
#[cfg(target_os = "macos")]
mod freshness;
#[cfg(target_os = "macos")]
mod func_graph;
#[cfg(target_os = "macos")]
mod macho;
#[cfg(target_os = "macos")]
mod patcher;
#[cfg(target_os = "macos")]
mod socket;
#[cfg(target_os = "macos")]
mod stubs;
#[cfg(target_os = "macos")]
mod tty;
#[cfg(target_os = "macos")]
mod watch;
#[cfg(target_os = "macos")]
mod wire;
#[cfg(target_os = "macos")]
mod wrapper;

use std::process::ExitCode;

#[cfg(target_os = "macos")]
fn main() -> ExitCode {
    cli::run(std::env::args_os().skip(1).collect())
}

#[cfg(not(target_os = "macos"))]
fn main() -> ExitCode {
    eprintln!("ardia-hotpatch: hot patching drives the macOS Ardia.app; run it on a Mac");
    ExitCode::FAILURE
}
