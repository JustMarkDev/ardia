use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

const HELPER: &str = "ardia-plugin-pty";

pub(crate) fn command(program: &Path) -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg0(HELPER);
    #[cfg(test)]
    command.args(["--exact", "platform::pty::enter_if_requested", "--"]);
    command
        .arg(program)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    Ok(command)
}

#[cfg_attr(test, test)]
pub fn enter_if_requested() {
    let mut args = std::env::args_os();
    if args.next().as_deref() != Some(HELPER.as_ref()) {
        return;
    }
    #[cfg(test)]
    let mut args = args.skip(3);
    let Some(program) = args.next() else {
        std::process::exit(126);
    };
    let Ok(pipe) = io::stderr().as_fd().try_clone_to_owned() else {
        std::process::exit(126);
    };
    let mut status = File::from(pipe);
    let error = if unsafe { libc::login_tty(libc::STDIN_FILENO) } != 0 {
        io::Error::last_os_error()
    } else {
        if status.write_all(&[0]).is_err() {
            std::process::exit(126);
        }
        Command::new(program).args(args).exec()
    };
    let _ = status.write_all(&error.raw_os_error().unwrap_or(libc::EIO).to_ne_bytes());
    std::process::exit(126);
}

pub(crate) fn spawn(command: &mut Command) -> io::Result<Child> {
    crate::spawn_shared::retry_busy(|| start(command), std::thread::sleep)
}

fn start(command: &mut Command) -> io::Result<Child> {
    let mut child = command.spawn()?;
    let mut status = Vec::new();
    let result = child
        .stderr
        .take()
        .unwrap()
        .take(6)
        .read_to_end(&mut status);
    if result.is_ok() && status == [0] {
        return Ok(child);
    }
    let _ = child.kill();
    let _ = child.wait();
    result?;
    let errno = match status.as_slice() {
        [0, a, b, c, d] | [a, b, c, d] => i32::from_ne_bytes([*a, *b, *c, *d]),
        _ => libc::EIO,
    };
    Err(io::Error::from_raw_os_error(errno))
}
