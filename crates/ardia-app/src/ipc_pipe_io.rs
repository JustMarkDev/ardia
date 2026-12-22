use std::cell::{RefCell, UnsafeCell};
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_PIPE_CONNECTED_STATE, FILE_PIPE_LOCAL_INFORMATION, FilePipeLocalInformation,
    NtQueryInformationFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_NO_DATA,
    ERROR_OPERATION_ABORTED, ERROR_PIPE_NOT_CONNECTED, STATUS_SUCCESS, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OVERLAPPED, FlushFileBuffers, ReadFile, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, IO_STATUS_BLOCK, OVERLAPPED,
};
use windows_sys::Win32::System::Pipes::DisconnectNamedPipe;
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, ResetEvent};

thread_local! {
    static IO_EVENT: RefCell<Option<OwnedHandle>> = const { RefCell::new(None) };
}

struct PooledEvent {
    handle: Option<OwnedHandle>,
    reusable: bool,
}

impl PooledEvent {
    fn acquire() -> io::Result<Self> {
        let cached = IO_EVENT.with(|slot| slot.borrow_mut().take());
        if let Some(handle) = cached
            && unsafe { ResetEvent(handle.as_raw_handle()) } != 0
        {
            return Ok(Self {
                handle: Some(handle),
                reusable: true,
            });
        }
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(event) };
        Ok(Self {
            handle: Some(handle),
            reusable: true,
        })
    }

    fn as_raw_handle(&self) -> RawHandle {
        self.handle
            .as_ref()
            .expect("pooled event handle")
            .as_raw_handle()
    }

    fn discard(&mut self) {
        self.reusable = false;
    }
}

impl Drop for PooledEvent {
    fn drop(&mut self) {
        if self.reusable
            && let Some(handle) = self.handle.take()
        {
            let _ = IO_EVENT.try_with(|slot| {
                let mut slot = slot.borrow_mut();
                if slot.is_none() {
                    *slot = Some(handle);
                }
            });
        }
    }
}

const READER_WAIT: Duration = Duration::from_secs(2);
const READER_WAIT_AT_STOP: Duration = Duration::from_millis(250);
const READ_CHECK: Duration = Duration::from_millis(5);
const FLUSH_RELEASE: Duration = Duration::from_millis(50);

pub(super) struct ReaderWait {
    limits: Mutex<(Duration, Duration)>,
    stop_by: OnceLock<Instant>,
}

impl Default for ReaderWait {
    fn default() -> Self {
        Self {
            limits: Mutex::new((READER_WAIT, READER_WAIT_AT_STOP)),
            stop_by: OnceLock::new(),
        }
    }
}

impl ReaderWait {
    #[cfg(test)]
    pub(super) fn set(&self, running: Duration, stopping: Duration) {
        *self.limits.lock() = (running, stopping);
    }

    pub(super) fn stop(&self) {
        self.stop_at(Instant::now());
    }

    fn stop_at(&self, now: Instant) {
        self.stop_by.get_or_init(|| now + self.limits.lock().1);
    }

    pub(super) fn over(&self, ended: Instant) -> bool {
        self.over_at(ended, Instant::now())
    }

    fn over_at(&self, ended: Instant, now: Instant) -> bool {
        now.saturating_duration_since(ended) >= self.limits.lock().0
            || self.stop_by.get().is_some_and(|by| now >= *by)
    }
}

#[derive(Default)]
struct State {
    closed: bool,
    deadline: Option<Instant>,
    pending: usize,
}

struct Handle {
    file: Arc<OwnedHandle>,
    state: Mutex<State>,
    idle: Condvar,
}

struct PendingIo<'a>(&'a Handle);

impl Drop for PendingIo<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock();
        state.pending -= 1;
        if state.pending == 0 {
            self.0.idle.notify_all();
        }
    }
}

#[derive(Clone)]
pub(crate) struct Pipe(Arc<Handle>);

impl From<OwnedHandle> for Pipe {
    fn from(file: OwnedHandle) -> Self {
        Self::with_handle(Arc::new(file))
    }
}

impl AsRawHandle for Pipe {
    fn as_raw_handle(&self) -> RawHandle {
        self.0.file.as_raw_handle()
    }
}

impl Pipe {
    fn with_handle(file: Arc<OwnedHandle>) -> Self {
        Self(Arc::new(Handle {
            file,
            state: Mutex::new(State::default()),
            idle: Condvar::new(),
        }))
    }

    pub(super) fn new_connection(&self) -> Self {
        Self::with_handle(self.0.file.clone())
    }

    pub(crate) fn open(name: &str) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
            .open(name)
            .map(|file| Self::from(OwnedHandle::from(file)))
    }

    pub(crate) fn set_deadline(&self, deadline: Instant) {
        self.0.state.lock().deadline = Some(deadline);
    }

    pub(crate) fn cancel(&self) {
        let mut state = self.0.state.lock();
        if !state.closed {
            state.closed = true;
            unsafe { CancelIoEx(self.as_raw_handle(), null()) };
        }
    }

    pub(super) fn cancel_and_drain(&self) {
        self.cancel();
        let mut state = self.0.state.lock();
        while state.pending != 0 {
            self.0.idle.wait(&mut state);
        }
    }

    pub(crate) fn peer_left(&self) -> bool {
        let state = self.0.state.lock();
        state.closed || self.connected().is_none()
    }

    fn connected(&self) -> Option<FILE_PIPE_LOCAL_INFORMATION> {
        let mut info = FILE_PIPE_LOCAL_INFORMATION::default();
        let mut result = IO_STATUS_BLOCK::default();
        let status = unsafe {
            NtQueryInformationFile(
                self.as_raw_handle(),
                &raw mut result,
                (&raw mut info).cast(),
                std::mem::size_of::<FILE_PIPE_LOCAL_INFORMATION>() as u32,
                FilePipeLocalInformation,
            )
        };
        (status == STATUS_SUCCESS && info.NamedPipeState == FILE_PIPE_CONNECTED_STATE)
            .then_some(info)
    }

    fn watch_reader(&self) -> Option<Arc<AtomicBool>> {
        let info = self.connected()?;
        if info.WriteQuotaAvailable >= info.OutboundQuota {
            return None;
        }
        let read = Arc::new(AtomicBool::new(false));
        let (file, done) = (self.0.file.clone(), read.clone());
        let flush = move || {
            unsafe { FlushFileBuffers(file.as_raw_handle()) };
            drop(file);
            done.store(true, Ordering::Release);
        };
        crate::counted::thread_under("ardia-control-pipe-read", crate::counted::token(), flush)
            .ok()?;
        Some(read)
    }

    pub(super) fn disconnect_once_read(&self, given_up: impl Fn() -> bool) -> bool {
        let read = self.watch_reader();
        let unread = || {
            read.as_ref()
                .is_some_and(|read| !read.load(Ordering::Acquire))
        };
        while unread() && !given_up() {
            std::thread::sleep(READ_CHECK);
        }
        let disconnected = unsafe { DisconnectNamedPipe(self.as_raw_handle()) } != 0;
        let released = Instant::now();
        while unread() && released.elapsed() < FLUSH_RELEASE {
            std::thread::sleep(READ_CHECK);
        }
        if unread() {
            log::error!("a control pipe's flush outlived its connection");
        }
        disconnected
    }

    pub(super) fn run(
        &self,
        start: impl FnOnce(*mut OVERLAPPED, *mut u32) -> i32,
    ) -> io::Result<usize> {
        let mut event = PooledEvent::acquire()?;
        let overlapped = UnsafeCell::new(OVERLAPPED {
            hEvent: event.as_raw_handle(),
            ..OVERLAPPED::default()
        });
        let overlapped_ptr = overlapped.get();
        let mut transferred = 0;
        let deadline = {
            let mut state = self.0.state.lock();
            if state.closed {
                return Err(io::Error::from_raw_os_error(ERROR_OPERATION_ABORTED as i32));
            }
            if state
                .deadline
                .is_some_and(|deadline| deadline <= Instant::now())
            {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if start(overlapped_ptr, &mut transferred) != 0 {
                return Ok(transferred as usize);
            }
            let problem = io::Error::last_os_error();
            if problem.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(problem);
            }
            state.pending += 1;
            state.deadline
        };
        let _pending = PendingIo(&self.0);
        let timeout = deadline.map_or(INFINITE, |deadline| {
            deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(u128::from(INFINITE - 1)) as u32
        });
        let handle = self.as_raw_handle();
        if unsafe { GetOverlappedResultEx(handle, overlapped_ptr, &mut transferred, timeout, 0) }
            != 0
        {
            return Ok(transferred as usize);
        }
        let problem = io::Error::last_os_error();
        let completed = unsafe {
            CancelIoEx(handle, overlapped_ptr);
            GetOverlappedResult(handle, overlapped_ptr, &mut transferred, 1) != 0
        };
        if !completed
            && io::Error::last_os_error().raw_os_error() != Some(ERROR_OPERATION_ABORTED as i32)
        {
            event.discard();
        }
        finish_after_cancel(problem, completed.then_some(transferred))
    }
}

fn finish_after_cancel(problem: io::Error, completed: Option<u32>) -> io::Result<usize> {
    if let Some(transferred) = completed {
        return Ok(transferred as usize);
    }
    if problem
        .raw_os_error()
        .is_some_and(|code| code == WAIT_TIMEOUT as i32 || code == ERROR_IO_INCOMPLETE as i32)
    {
        Err(io::ErrorKind::TimedOut.into())
    } else {
        Err(problem)
    }
}

impl Read for Pipe {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let length = bytes.len().min(u32::MAX as usize) as u32;
        let result = self.run(|overlapped, transferred| unsafe {
            ReadFile(
                self.as_raw_handle(),
                bytes.as_mut_ptr(),
                length,
                transferred,
                overlapped,
            )
        });
        match result {
            Err(problem)
                if problem.raw_os_error().is_some_and(|code| {
                    matches!(
                        code as u32,
                        ERROR_BROKEN_PIPE
                            | ERROR_PIPE_NOT_CONNECTED
                            | ERROR_NO_DATA
                            | ERROR_OPERATION_ABORTED
                    )
                }) =>
            {
                Ok(0)
            }
            other => other,
        }
    }
}

impl Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let length = bytes.len().min(u32::MAX as usize) as u32;
        self.run(|overlapped, transferred| unsafe {
            WriteFile(
                self.as_raw_handle(),
                bytes.as_ptr(),
                length,
                transferred,
                overlapped,
            )
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_wait_when_ardia_stops_is_shorter_than_a_freeze() {
        let timer_rounding = Duration::from_millis(16) * 2;
        let longest = READER_WAIT_AT_STOP + FLUSH_RELEASE + timer_rounding;
        assert!(longest < Duration::from_millis(400), "{longest:?}");
    }

    const MOMENT: Duration = Duration::from_millis(1);

    #[test]
    fn while_ardia_runs_a_slot_gives_up_exactly_at_its_own_limit() {
        let wait = ReaderWait::default();
        let start = Instant::now();
        for ended in [start, start + Duration::from_secs(60)] {
            assert!(!wait.over_at(ended, ended));
            assert!(!wait.over_at(ended, ended + READER_WAIT - MOMENT));
            assert!(wait.over_at(ended, ended + READER_WAIT));
        }
    }

    #[test]
    fn once_ardia_stops_every_slot_gives_up_at_one_shared_deadline() {
        let wait = ReaderWait::default();
        let start = Instant::now();
        let stopped = start + READER_WAIT;
        wait.stop_at(stopped);
        let deadline = stopped + READER_WAIT_AT_STOP;
        for ended in [
            stopped - READER_WAIT / 2,
            stopped,
            stopped + READER_WAIT_AT_STOP / 2,
            deadline - MOMENT,
        ] {
            assert!(!wait.over_at(ended, deadline - MOMENT));
            assert!(wait.over_at(ended, deadline));
        }
        let nearly_done = start + READER_WAIT_AT_STOP / 2;
        assert!(!wait.over_at(nearly_done, nearly_done + READER_WAIT - MOMENT));
        assert!(
            wait.over_at(nearly_done, nearly_done + READER_WAIT),
            "stopping never gives a slot longer than its own limit"
        );
    }

    #[test]
    fn a_second_stop_does_not_move_the_deadline() {
        let wait = ReaderWait::default();
        let stopped = Instant::now();
        wait.stop_at(stopped);
        wait.stop_at(stopped + READER_WAIT_AT_STOP / 2);
        let deadline = stopped + READER_WAIT_AT_STOP;
        assert!(!wait.over_at(stopped, deadline - MOMENT));
        assert!(wait.over_at(stopped, deadline));
    }

    #[test]
    fn a_write_that_finishes_during_cancellation_keeps_its_byte_count() {
        let timed_out = || io::Error::from_raw_os_error(WAIT_TIMEOUT as i32);
        assert_eq!(finish_after_cancel(timed_out(), Some(128)).unwrap(), 128);
        assert_eq!(
            finish_after_cancel(timed_out(), None).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }
}
