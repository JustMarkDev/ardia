use std::os::unix::process::CommandExt;
use std::process::Command;

pub(super) fn die_with_parent() -> std::io::Result<()> {
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(in super::super) fn configure_pipes(command: &mut Command) {
    unsafe {
        command.pre_exec(die_with_parent);
    }
}
