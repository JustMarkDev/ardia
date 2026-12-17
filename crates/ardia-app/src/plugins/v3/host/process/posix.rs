use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::{Launch, dup_file, last_error};
pub(super) use crate::spawn::spawn as spawn_pty;

pub(super) fn command(launch: &Launch<'_>) -> std::io::Result<Command> {
    Ok(Command::new(launch.program))
}

pub(super) fn open_pair() -> Result<(OwnedFd, OwnedFd), String> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let master = unsafe { libc::posix_openpt(flags) };
    if master < 0 {
        return Err(last_error("open a pty"));
    }
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    if unsafe { libc::grantpt(master.as_raw_fd()) } != 0
        || unsafe { libc::unlockpt(master.as_raw_fd()) } != 0
    {
        return Err(last_error("unlock the pty"));
    }
    let mut name = [0 as libc::c_char; 128];
    if unsafe { libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len()) } != 0 {
        return Err(last_error("name the pty"));
    }
    let slave = unsafe { libc::open(name.as_ptr(), flags) };
    if slave < 0 {
        return Err(last_error("open the pty's terminal"));
    }
    Ok((master, unsafe { OwnedFd::from_raw_fd(slave) }))
}

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod parent;
#[cfg(not(target_os = "linux"))]
mod parent {
    pub(super) fn die_with_parent() -> std::io::Result<()> {
        Ok(())
    }

    pub(in super::super) fn configure_pipes(_command: &mut std::process::Command) {}
}

pub(super) use parent::configure_pipes;

#[cfg(not(target_os = "macos"))]
pub(super) fn configure_pty(command: &mut Command, slave: &OwnedFd) -> Result<(), String> {
    command
        .stdout(Stdio::from(dup_file(slave)?))
        .stderr(Stdio::from(dup_file(slave)?));
    unsafe {
        command.pre_exec(|| {
            parent::die_with_parent()?;
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}
