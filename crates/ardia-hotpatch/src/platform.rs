use std::process::ExitCode;

pub(super) fn run() -> ExitCode {
    eprintln!("ardia-hotpatch: hot patching drives the macOS Ardia.app; run it on a Mac");
    ExitCode::FAILURE
}
