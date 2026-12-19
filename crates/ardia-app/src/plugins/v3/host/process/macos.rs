use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::Command;

use crate::plugins::v3::host::process::os::{Launch, last_error};
pub(crate) use crate::spawn::pty::spawn as spawn_pty;

pub(crate) fn open_pair() -> Result<(OwnedFd, OwnedFd), String> {
    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    let opened = unsafe {
        libc::openpty(
            &raw mut master,
            &raw mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut::<libc::termios>(),
            std::ptr::null_mut::<libc::winsize>(),
        )
    };
    if opened != 0 {
        return Err(last_error("open a pty"));
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) })
}

pub(crate) fn command(launch: &Launch<'_>) -> std::io::Result<Command> {
    if launch.pty.is_some() {
        return crate::spawn::pty::command(launch.program);
    }
    if let Some(cwd) = launch.cwd
        && launch.program.is_relative()
    {
        let mut command = Command::new(std::path::absolute(cwd)?.join(launch.program));
        command.arg0(launch.program);
        return Ok(command);
    }
    Ok(Command::new(launch.program))
}

pub(crate) fn configure_pty(_command: &mut Command, _slave: &OwnedFd) -> Result<(), String> {
    Ok(())
}

pub(crate) fn configure_pipes(_command: &mut Command) {}
