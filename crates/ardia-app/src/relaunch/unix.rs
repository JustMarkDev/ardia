use std::io::PipeReader;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::RelaunchTarget;

pub(super) const WAIT_FOR_EXIT_THEN_RUN: &str = "/bin/cat >/dev/null; exec \"$@\"";

pub fn waiter(
    lifeline: PipeReader,
    program: impl AsRef<std::ffi::OsStr>,
    args: &[String],
) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(WAIT_FOR_EXIT_THEN_RUN)
        .arg("ardia-relaunch")
        .arg(program)
        .args(args)
        .stdin(Stdio::from(lifeline))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.process_group(0);
    command
}

use crate::platform::relaunch as platform;

pub(super) use platform::{available, program};

pub(super) fn start(target: &RelaunchTarget) -> std::io::Result<()> {
    let (lifeline, keep) = std::io::pipe()?;
    crate::spawn::spawn(&mut target.waiter(lifeline))?;
    std::mem::forget(keep);
    Ok(())
}
