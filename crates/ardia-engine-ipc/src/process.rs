use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use crate::epoch::EngineEpoch;

pub const EPOCH_ENV: &str = "ARDIA_ENGINE_EPOCH";
pub const COMMAND_BUFFER_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug)]
pub struct EngineLaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(OsString, OsString)>,
}

impl EngineLaunch {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            envs: Vec::new(),
        }
    }
}

pub struct EngineChannel {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
}

pub struct EngineProcess {
    child: Child,
    reaped: bool,
    torn_down: bool,
    #[cfg(windows)]
    job: windows_job::Job,
}

impl EngineProcess {
    pub fn spawn(
        launch: &EngineLaunch,
        epoch: EngineEpoch,
    ) -> io::Result<(EngineProcess, EngineChannel)> {
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .envs(launch.envs.iter().map(|(key, value)| (key, value)))
            .env(EPOCH_ENV, epoch.get().to_string())
            .stderr(Stdio::inherit());
        platform_spawn(command)
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn has_exited(&mut self) -> io::Result<bool> {
        if self.reaped {
            return Ok(true);
        }
        let exited = self.child.try_wait()?.is_some();
        self.reaped = exited;
        Ok(exited)
    }

    pub fn kill_tree(&mut self) -> io::Result<()> {
        if self.torn_down {
            return Ok(());
        }
        let signalled = self.signal_tree();
        self.torn_down = true;
        if !self.reaped {
            self.child.wait()?;
            self.reaped = true;
        }
        signalled
    }
}

impl Drop for EngineProcess {
    fn drop(&mut self) {
        if let Err(error) = self.kill_tree() {
            log::warn!(
                "engine ipc: tearing down engine process {} failed: {error}",
                self.child.id()
            );
        }
    }
}

#[cfg(unix)]
fn platform_spawn(mut command: Command) -> io::Result<(EngineProcess, EngineChannel)> {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::CommandExt;

    let (parent, child_end) = UnixStream::pair()?;
    bound_buffer(&parent, libc::SO_SNDBUF)?;
    bound_buffer(&child_end, libc::SO_RCVBUF)?;
    command
        .stdin(Stdio::from(OwnedFd::from(child_end)))
        .stdout(Stdio::inherit())
        .process_group(0);
    let child = command.spawn()?;
    drop(command);
    let reader = parent.try_clone()?;
    Ok((
        EngineProcess {
            child,
            reaped: false,
            torn_down: false,
        },
        EngineChannel {
            reader: Box::new(reader),
            writer: Box::new(parent),
        },
    ))
}

#[cfg(unix)]
pub fn engine_side_channel() -> io::Result<EngineChannel> {
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;

    let socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let reader = socket.try_clone()?;
    Ok(EngineChannel {
        reader: Box::new(reader),
        writer: Box::new(socket),
    })
}

#[cfg(windows)]
pub fn engine_side_channel() -> io::Result<EngineChannel> {
    Ok(EngineChannel {
        reader: Box::new(io::stdin()),
        writer: Box::new(io::stdout()),
    })
}

#[cfg(unix)]
fn bound_buffer(socket: &impl std::os::fd::AsRawFd, option: libc::c_int) -> io::Result<()> {
    let bytes = libc::c_int::try_from(COMMAND_BUFFER_BYTES).unwrap_or(libc::c_int::MAX);
    let size = libc::socklen_t::try_from(std::mem::size_of::<libc::c_int>()).unwrap_or(4);
    let status = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            option,
            (&raw const bytes).cast(),
            size,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(unix)]
impl EngineProcess {
    fn signal_tree(&mut self) -> io::Result<()> {
        let Ok(group) = libc::pid_t::try_from(self.child.id()) else {
            return self.child.kill();
        };
        if unsafe { libc::kill(-group, libc::SIGKILL) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        match self.child.kill() {
            Ok(()) => Ok(()),
            Err(_) if self.reaped => Ok(()),
            Err(_) => Err(error),
        }
    }
}

#[cfg(windows)]
fn platform_spawn(mut command: Command) -> io::Result<(EngineProcess, EngineChannel)> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let job = windows_job::Job::new()?;
    let mut child = command.spawn()?;
    if let Err(error) = job.assign(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let (Some(writer), Some(reader)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other("engine process has no stdio pipes"));
    };
    Ok((
        EngineProcess {
            child,
            reaped: false,
            torn_down: false,
            job,
        },
        EngineChannel {
            reader: Box::new(reader),
            writer: Box::new(writer),
        },
    ))
}

#[cfg(windows)]
impl EngineProcess {
    fn signal_tree(&mut self) -> io::Result<()> {
        if self.job.terminate() {
            return Ok(());
        }
        match self.child.kill() {
            Ok(()) => Ok(()),
            Err(_) if self.reaped => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(windows)]
mod windows_job {
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    pub(super) struct Job {
        handle: HANDLE,
    }

    unsafe impl Send for Job {}

    impl Job {
        pub(super) fn new() -> io::Result<Self> {
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Job { handle };
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                .map_err(io::Error::other)?;
            let ok = unsafe {
                SetInformationJobObject(
                    job.handle,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }

        pub(super) fn assign(&self, child: &Child) -> io::Result<()> {
            let ok =
                unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle() as HANDLE) };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        pub(super) fn terminate(&self) -> bool {
            unsafe { TerminateJobObject(self.handle, 1) != 0 }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}
