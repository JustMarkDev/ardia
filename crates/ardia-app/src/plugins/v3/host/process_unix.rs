use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

pub const PATH_SEPARATOR: char = ':';

pub fn extensions(_command: &str) -> Vec<String> {
    vec![String::new()]
}
pub const LOGIN_PATH_TIMEOUT: Duration = Duration::from_secs(3);
pub const PIPE_POLL: Duration = Duration::from_millis(25);
pub const STDIN_CHUNK: usize = 512;
pub const MAX_LOGIN_OUTPUT: usize = 64 * 1024;
const PATH_MARK: &str = "__ARDIA_LOGIN_PATH__";
const PATH_END: &str = "__ARDIA_LOGIN_PATH_END__";
const WATCHDOG_SHELL: &str = "/bin/sh";
const WATCHDOG: &str = "read -r lifeline; kill -KILL -\"$1\" 2>/dev/null";

pub struct Launch<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub cwd: Option<&'a Path>,
    pub env: &'a [(String, String)],
    pub pty: Option<(u16, u16)>,
}

pub struct Tree {
    pgid: libc::pid_t,
    child: Mutex<Option<Child>>,
    status: Mutex<Option<(Option<i32>, Option<i32>)>>,
    reaped: AtomicBool,
    gone: AtomicBool,
    watchdog: Mutex<Option<Watchdog>>,
    pty: Option<OwnedFd>,
}

struct Watchdog {
    child: Child,
    lifeline: ChildStdin,
}

impl Watchdog {
    fn stand_down(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        drop(self.lifeline);
    }
}

struct PolledStdin {
    file: File,
    closed: Arc<AtomicBool>,
}

fn poll_one(fd: libc::c_int, events: libc::c_short, wait: Duration) -> std::io::Result<bool> {
    let mut entry = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    let millis = wait.as_millis().min(i32::MAX as u128) as libc::c_int;
    match unsafe { libc::poll(&raw mut entry, 1, millis) } {
        ready if ready > 0 => Ok(true),
        0 => Ok(false),
        _ => {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(error)
            }
        }
    }
}

impl Write for PolledStdin {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "its stdin was closed",
                ));
            }
            if poll_one(self.file.as_raw_fd(), libc::POLLOUT, PIPE_POLL)? {
                return self.file.write(&buf[..buf.len().min(STDIN_CHUNK)]);
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Tree {
    pub fn pgid(&self) -> i32 {
        self.pgid
    }

    fn group_alive(&self) -> bool {
        if self.gone.load(Ordering::Acquire) {
            return false;
        }
        let alive = unsafe { libc::killpg(self.pgid, 0) } == 0;
        if !alive && self.reaped.load(Ordering::Acquire) {
            self.gone.store(true, Ordering::Release);
        }
        alive
    }

    fn signal(&self, signal: libc::c_int) {
        if self.group_alive() {
            unsafe {
                libc::killpg(self.pgid, signal);
            }
        }
    }

    pub fn terminate(&self) {
        self.signal(libc::SIGTERM);
        if self.pty.is_some() {
            self.signal(libc::SIGHUP);
        }
    }

    pub fn kill(&self) {
        self.signal(libc::SIGKILL);
        if let Some(watchdog) = self.watchdog.lock().take() {
            watchdog.stand_down();
        }
    }

    pub fn exited(&self) -> bool {
        self.reaped.load(Ordering::Acquire) && !self.group_alive()
    }

    pub fn wait(&self) -> (Option<i32>, Option<i32>) {
        let taken = self.child.lock().take();
        if let Some(mut child) = taken {
            let outcome = child
                .wait()
                .map(|status| (status.code(), status.signal()))
                .unwrap_or((None, None));
            *self.status.lock() = Some(outcome);
            self.reaped.store(true, Ordering::Release);
        }
        self.status.lock().unwrap_or((None, None))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let Some(master) = self.pty.as_ref() else {
            return Err("only a pty process can be resized".into());
        };
        set_size(master, cols, rows)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

#[derive(Clone, Default)]
pub struct StdinWaker;

impl StdinWaker {
    pub fn wake(&self) {}
}

pub struct Spawned {
    pub pid: u32,
    pub stdin: Option<Box<dyn Write + Send>>,
    pub stdin_closed: Arc<AtomicBool>,
    pub stdin_waker: StdinWaker,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub tree: Tree,
}

fn cloexec(fd: libc::c_int) {
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
}

fn last_error(doing: &str) -> String {
    format!("couldn't {doing} ({})", std::io::Error::last_os_error())
}

#[cfg(target_os = "macos")]
fn open_pair() -> Result<(OwnedFd, OwnedFd), String> {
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

#[cfg(not(target_os = "macos"))]
fn open_pair() -> Result<(OwnedFd, OwnedFd), String> {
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

fn set_size(master: &OwnedFd, cols: u16, rows: u16) -> Result<(), String> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let done = unsafe {
        libc::ioctl(
            master.as_raw_fd(),
            libc::TIOCSWINSZ as _,
            &size as *const libc::winsize,
        )
    };
    if done == 0 {
        Ok(())
    } else {
        Err(last_error("resize it"))
    }
}

fn open_pty(cols: u16, rows: u16) -> Result<(OwnedFd, OwnedFd), String> {
    let (master, slave) = open_pair()?;
    cloexec(master.as_raw_fd());
    cloexec(slave.as_raw_fd());
    set_size(&master, cols, rows)?;
    Ok((master, slave))
}

fn dup_file(fd: &OwnedFd) -> Result<File, String> {
    fd.try_clone()
        .map(File::from)
        .map_err(|error| format!("couldn't share the pty ({error})"))
}

fn watchdog_in(shell: &str, pgid: libc::pid_t) -> Option<Watchdog> {
    if pgid <= 0 {
        return None;
    }
    let mut child = Command::new(shell)
        .arg("-c")
        .arg(WATCHDOG)
        .arg("ardia-plugin-watchdog")
        .arg(pgid.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    match child.stdin.take() {
        Some(lifeline) => Some(Watchdog { child, lifeline }),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

fn watchdog(pgid: libc::pid_t) -> Option<Watchdog> {
    watchdog_in(WATCHDOG_SHELL, pgid)
}

#[cfg(target_os = "linux")]
fn die_with_parent() -> std::io::Result<()> {
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn mac_command(launch: &Launch<'_>) -> std::io::Result<Command> {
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

pub fn spawn(launch: &Launch<'_>) -> Result<Spawned, String> {
    #[cfg(target_os = "macos")]
    let mut command =
        mac_command(launch).map_err(|error| format!("it couldn't start ({error})"))?;
    #[cfg(not(target_os = "macos"))]
    let mut command = Command::new(launch.program);
    command.args(launch.args);
    if let Some(cwd) = launch.cwd {
        command.current_dir(cwd);
    }
    for (key, value) in launch.env {
        command.env(key, value);
    }
    let mut pty_master = None;
    let stdin_closed = Arc::new(AtomicBool::new(false));
    let polled = |file: File| -> Box<dyn Write + Send> {
        Box::new(PolledStdin {
            file,
            closed: Arc::clone(&stdin_closed),
        })
    };
    let stdin: Option<Box<dyn Write + Send>>;
    let stdout: Box<dyn Read + Send>;
    let stderr: Option<Box<dyn Read + Send>>;
    let child = match launch.pty {
        Some((cols, rows)) => {
            let (master, slave) = open_pty(cols, rows)?;
            stdin = Some(polled(dup_file(&master)?));
            stdout = Box::new(dup_file(&master)?);
            #[cfg(not(target_os = "macos"))]
            {
                command
                    .stdout(Stdio::from(dup_file(&slave)?))
                    .stderr(Stdio::from(dup_file(&slave)?));
                unsafe {
                    command.pre_exec(|| {
                        #[cfg(target_os = "linux")]
                        die_with_parent()?;
                        if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
            }
            command
                .stdin(Stdio::from(slave))
                .env("TERM", "xterm-256color");
            #[cfg(target_os = "macos")]
            let child = crate::spawn::pty::spawn(&mut command);
            #[cfg(not(target_os = "macos"))]
            let child = crate::spawn::spawn(&mut command);
            let child = child.map_err(|error| format!("it couldn't start ({error})"))?;
            drop(command);
            stderr = None;
            pty_master = Some(master);
            child
        }
        None => {
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
            #[cfg(target_os = "linux")]
            unsafe {
                command.pre_exec(die_with_parent);
            }
            let mut child = crate::spawn::spawn(&mut command)
                .map_err(|error| format!("it couldn't start ({error})"))?;
            stdin = child
                .stdin
                .take()
                .map(|pipe| polled(File::from(OwnedFd::from(pipe))));
            stdout = match child.stdout.take() {
                Some(pipe) => Box::new(pipe),
                None => Box::new(std::io::empty()),
            };
            stderr = child
                .stderr
                .take()
                .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>);
            child
        }
    };
    let pid = child.id();
    let pgid = pid as libc::pid_t;
    let guard = watchdog(pgid);
    if guard.is_none() {
        log::warn!(target: "ardia_app::plugins::v3", "couldn't start the process watchdog");
    }
    Ok(Spawned {
        pid,
        stdin,
        stdin_closed,
        stdin_waker: StdinWaker,
        stdout,
        stderr,
        tree: Tree {
            pgid,
            child: Mutex::new(Some(child)),
            status: Mutex::new(None),
            reaped: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            watchdog: Mutex::new(guard),
            pty: pty_master,
        },
    })
}

pub fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn merged(login: &str, current: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for dir in login.split(':').chain(current.split(':')) {
        if !dir.is_empty() && !seen.contains(&dir) {
            seen.push(dir);
        }
    }
    seen.join(":")
}

fn login_output(text: &str) -> Option<String> {
    let (_, rest) = text.rsplit_once(PATH_MARK)?;
    let (path, _) = rest.split_once(PATH_END)?;
    Some(path.trim().to_owned()).filter(|path| !path.is_empty())
}

fn read_marked(stdout: &mut std::process::ChildStdout, deadline: Instant) -> Option<String> {
    let fd = stdout.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return None;
    }
    let mut text = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                text.extend_from_slice(&buffer[..read]);
                if text.len() > MAX_LOGIN_OUTPUT {
                    return None;
                }
                if text
                    .windows(PATH_END.len())
                    .any(|window| window == PATH_END.as_bytes())
                {
                    break;
                }
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => return None,
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        poll_one(fd, libc::POLLIN, left.min(PIPE_POLL)).ok()?;
    }
    login_output(&String::from_utf8_lossy(&text))
}

fn ask_shell(shell: &str, timeout: Duration) -> Option<String> {
    ask_shell_pausing(shell, timeout, std::thread::sleep)
}

fn ask_shell_pausing(
    shell: &str,
    timeout: Duration,
    pause: impl FnMut(Duration),
) -> Option<String> {
    let mut command = Command::new(shell);
    command
        .arg("-l")
        .arg("-c")
        .arg(format!(
            "printf '\\n{PATH_MARK}%s\\n{PATH_END}\\n' \"$PATH\""
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = crate::spawn::spawn_pausing(&mut command, pause).ok()?;
    let deadline = Instant::now() + timeout;
    let found = child
        .stdout
        .take()
        .and_then(|mut stdout| read_marked(&mut stdout, deadline));
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = child.wait();
    found
}

fn ask_login_shell() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|shell| shell.starts_with('/'))
        .unwrap_or_else(|| "/bin/sh".to_owned());
    ask_shell(&shell, LOGIN_PATH_TIMEOUT)
}

pub fn login_path() -> Option<String> {
    static LOGIN: OnceLock<Option<String>> = OnceLock::new();
    LOGIN
        .get_or_init(|| {
            let current = std::env::var("PATH").unwrap_or_default();
            if cfg!(test) || std::env::var_os("ARDIA_BACKGROUND").is_some_and(|value| value == "1")
            {
                return Some(current);
            }
            Some(match ask_login_shell() {
                Some(login) => merged(&login, &current),
                None => current,
            })
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(script: &str, pty: Option<(u16, u16)>) -> Spawned {
        spawn(&Launch {
            program: Path::new("/bin/sh"),
            args: &["-c".to_owned(), script.to_owned()],
            cwd: None,
            env: &[],
            pty,
        })
        .expect("sh starts")
    }

    fn group_gone(pgid: i32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if unsafe { libc::killpg(pgid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    const HANG_GUARD: Duration = Duration::from_secs(20);

    fn exit_status(child: &mut Child) -> std::process::ExitStatus {
        let deadline = Instant::now() + HANG_GUARD;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("pid {} still runs after {HANG_GUARD:?}", child.id());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(target_os = "macos")]
    fn run_without_fork(program: &str, script: &str, pty: Option<(u16, u16)>) -> Spawned {
        thread_local! {
            static FORKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        extern "C" fn before_fork() {
            FORKED.set(true);
        }
        static REGISTER: std::sync::Once = std::sync::Once::new();
        REGISTER.call_once(|| {
            assert_eq!(
                unsafe { libc::pthread_atfork(Some(before_fork), None, None) },
                0
            );
        });
        FORKED.set(false);
        let spawned = spawn(&Launch {
            program: Path::new(program),
            args: &["-c".to_owned(), script.to_owned()],
            cwd: Some(Path::new("/")),
            env: &[("PATH".into(), "/usr/bin:/bin".into())],
            pty,
        })
        .expect("sh starts");
        if FORKED.get() {
            spawned.tree.kill();
            spawned.tree.wait();
            panic!("plugin spawn called fork");
        }
        spawned
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pipes_start_a_process_group_without_fork() {
        for program in ["/bin/sh", "bin/sh"] {
            let mut spawned = run_without_fork(program, "read -r line; echo \"$line\"", None);
            let pid = spawned.pid as libc::pid_t;
            assert_eq!(unsafe { libc::getpgid(pid) }, pid);
            spawned.stdin.unwrap().write_all(b"ping\n").unwrap();
            assert_eq!(first_line(&mut spawned.stdout), "ping");
            assert_eq!(spawned.tree.wait(), (Some(0), None));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pty_starts_a_session_with_a_controlling_terminal_without_fork() {
        let mut spawned = run_without_fork(
            "/bin/sh",
            "stty -echo </dev/tty && stty size </dev/tty && read -r line && echo \"reply:$line\" >/dev/tty && stty size </dev/tty && read -r done",
            Some((100, 30)),
        );
        assert_eq!(first_line(&mut spawned.stdout).trim(), "30 100");
        let pid = spawned.pid as libc::pid_t;
        assert_eq!(unsafe { libc::getsid(pid) }, pid);
        let master = spawned.tree.pty.as_ref().unwrap().as_raw_fd();
        assert_eq!(unsafe { libc::tcgetpgrp(master) }, pid);
        spawned.tree.resize(120, 40).unwrap();
        let mut stdin = spawned.stdin.unwrap();
        stdin.write_all(b"ping\n").unwrap();
        assert_eq!(first_line(&mut spawned.stdout).trim(), "reply:ping");
        assert_eq!(first_line(&mut spawned.stdout).trim(), "40 120");
        stdin.write_all(b"done\n").unwrap();
        assert_eq!(spawned.tree.wait(), (Some(0), None));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pty_reports_exec_failure_before_returning_a_tree() {
        let result = spawn(&Launch {
            program: Path::new("/dev/null/no-such-program"),
            args: &[],
            cwd: None,
            env: &[],
            pty: Some((80, 24)),
        });
        let error = result.err().expect("the target cannot be executed");
        assert!(
            error.contains(&std::io::Error::from_raw_os_error(libc::ENOTDIR).to_string()),
            "{error}"
        );
    }

    #[test]
    fn killing_the_tree_ends_every_grandchild_in_its_group() {
        let spawned = run("sleep 30 & sleep 30 & echo ready; wait", None);
        let pgid = spawned.tree.pgid();
        let mut stdout = spawned.stdout;
        let mut first = [0u8; 6];
        stdout.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"ready\n");
        assert!(unsafe { libc::killpg(pgid, 0) } == 0, "the group is alive");
        let tree = spawned.tree;
        tree.terminate();
        let (code, signal) = tree.wait();
        assert!(code.is_none() && signal.is_some(), "{code:?} {signal:?}");
        tree.kill();
        assert!(group_gone(pgid), "no process of the plugin's tree is left");
        assert!(tree.exited());
    }

    #[test]
    fn a_pty_process_sees_a_terminal_and_can_be_resized() {
        let spawned = run(
            "if [ -t 1 ]; then echo tty; else echo pipe; fi",
            Some((100, 30)),
        );
        let mut stdout = spawned.stdout;
        let mut seen = String::new();
        let mut buffer = [0u8; 64];
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen.contains("tty") && !seen.contains("pipe") && Instant::now() < deadline {
            match stdout.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => seen.push_str(&String::from_utf8_lossy(&buffer[..read])),
            }
        }
        assert!(seen.contains("tty"), "{seen:?}");
        assert!(spawned.tree.resize(120, 40).is_ok());
        spawned.tree.wait();
        spawned.tree.kill();
    }

    #[test]
    fn the_merged_search_path_keeps_order_and_drops_repeats() {
        assert_eq!(merged("/a:/b", "/b:/c::"), "/a:/b:/c");
    }

    fn pid_gone(pid: i32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn first_line(stdout: &mut Box<dyn Read + Send>) -> String {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while stdout.read(&mut byte).unwrap_or(0) == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        String::from_utf8(line).unwrap()
    }

    #[test]
    fn the_watchdog_ends_the_tree_when_the_browser_vanishes() {
        let mut spawned = run("sleep 30 & echo $!; wait", None);
        let grandchild: i32 = first_line(&mut spawned.stdout).trim().parse().unwrap();
        assert!(
            unsafe { libc::kill(grandchild, 0) } == 0,
            "the grandchild runs"
        );
        let Watchdog {
            mut child,
            lifeline,
        } = spawned
            .tree
            .watchdog
            .lock()
            .take()
            .expect("every tree has a watchdog");
        drop(lifeline);
        assert!(
            exit_status(&mut child).success(),
            "the watchdog exits on its own"
        );
        let (code, signal) = spawned.tree.wait();
        assert_eq!((code, signal), (None, Some(libc::SIGKILL)));
        assert!(
            pid_gone(grandchild),
            "the watchdog killed the background grandchild after the browser's end of its pipe closed"
        );
    }

    #[test]
    fn the_watchdog_script_runs_under_every_posix_shell_here() {
        for shell in ["/bin/sh", "/bin/dash", "/bin/bash"] {
            if !Path::new(shell).exists() {
                continue;
            }
            let leader = Command::new("sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap();
            let pgid = leader.id() as libc::pid_t;
            let mut members = vec![leader];
            for _ in 0..2 {
                members.push(
                    Command::new("sleep")
                        .arg("30")
                        .process_group(pgid)
                        .spawn()
                        .unwrap(),
                );
            }
            let Watchdog {
                mut child,
                lifeline,
            } = watchdog_in(shell, pgid).expect("the watchdog starts");
            assert!(unsafe { libc::killpg(pgid, 0) } == 0, "{shell}: alive");
            drop(lifeline);
            assert!(exit_status(&mut child).success(), "{shell}: kill parsed");
            for member in &mut members {
                assert_eq!(
                    exit_status(member).signal(),
                    Some(libc::SIGKILL),
                    "{shell}: the watchdog killed every member of the group"
                );
            }
            assert!(
                unsafe { libc::killpg(pgid, 0) } != 0,
                "{shell}: the group is gone"
            );
        }
        assert!(watchdog_in("/bin/sh", 0).is_none());
        assert!(watchdog_in("/bin/sh", -5).is_none());
    }

    fn fake_shell(dir: &Path, body: &str) -> String {
        let shell = dir.join("fake-login-shell");
        std::fs::write(&shell, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        shell.to_string_lossy().into_owned()
    }

    #[test]
    fn the_login_path_comes_back_even_when_a_background_job_keeps_stdout_open() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(
            dir.path(),
            "sleep 30 &\necho \"$!\" > \"$(dirname \"$0\")/job.pid\"\nexec /bin/sh -c \"$3\"",
        );
        let started = Instant::now();
        let found = ask_shell(&shell, Duration::from_secs(10));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "took {:?}",
            started.elapsed()
        );
        assert!(found.is_some_and(|path| !path.is_empty()));
        let job: i32 = std::fs::read_to_string(dir.path().join("job.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(pid_gone(job), "the inherited background job is ended");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_login_shell_still_open_for_writing_starts_once_the_writer_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "exec /bin/sh -c \"$3\"");
        let writer = std::fs::OpenOptions::new()
            .write(true)
            .open(&shell)
            .unwrap();
        let mut writer = Some(writer);
        let mut busy = 0;
        let found = ask_shell_pausing(&shell, Duration::from_secs(10), |wait| {
            busy += 1;
            drop(writer.take());
            std::thread::sleep(wait);
        });
        assert!(busy >= 1, "the first start hit a busy executable");
        assert!(found.is_some_and(|path| !path.is_empty()));
    }

    #[test]
    fn a_login_shell_that_never_answers_gives_up_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(dir.path(), "sleep 30 & sleep 30");
        let started = Instant::now();
        assert_eq!(ask_shell(&shell, Duration::from_millis(300)), None);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "took {:?}",
            started.elapsed()
        );
        assert_eq!(
            login_output("noise\n__ARDIA_LOGIN_PATH__/a:/b\n__ARDIA_LOGIN_PATH_END__\n").as_deref(),
            Some("/a:/b")
        );
        assert_eq!(login_output("__ARDIA_LOGIN_PATH__/a:/b"), None);
    }
}
