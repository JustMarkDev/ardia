use std::fs::File;
use std::io::Read;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::cause::WaitKind;
use super::lazy_timer::LazyTimer;
use super::load::{Machine, Reading};
use super::watch::{RawStack, Sampler, Taken, Unsampled, worker};

static STARTED: AtomicBool = AtomicBool::new(false);
static MAIN_CLOCK: OnceLock<libc::clockid_t> = OnceLock::new();

const RUN_LOOPS: [libc::c_long; 4] = [
    libc::SYS_epoll_pwait,
    libc::SYS_ppoll,
    libc::SYS_pselect6,
    libc::SYS_epoll_pwait2,
];
const LOCKS: [libc::c_long; 1] = [libc::SYS_futex];
const MESSAGES: [libc::c_long; 6] = [
    libc::SYS_recvmsg,
    libc::SYS_recvfrom,
    libc::SYS_sendmsg,
    libc::SYS_sendto,
    libc::SYS_connect,
    libc::SYS_wait4,
];
const FILES: [libc::c_long; 16] = [
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_readv,
    libc::SYS_writev,
    libc::SYS_pread64,
    libc::SYS_pwrite64,
    libc::SYS_openat,
    libc::SYS_close,
    libc::SYS_fsync,
    libc::SYS_fdatasync,
    libc::SYS_statx,
    libc::SYS_newfstatat,
    libc::SYS_getdents64,
    libc::SYS_unlinkat,
    libc::SYS_renameat2,
    libc::SYS_ftruncate,
];
const MEMORY: [libc::c_long; 5] = [
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_madvise,
    libc::SYS_mprotect,
    libc::SYS_brk,
];
const SLEEPS: [libc::c_long; 3] = [
    libc::SYS_nanosleep,
    libc::SYS_clock_nanosleep,
    libc::SYS_sched_yield,
];
#[cfg(target_arch = "x86_64")]
const OLD_CALLS: [(libc::c_long, WaitKind); 9] = [
    (libc::SYS_poll, WaitKind::RunLoop),
    (libc::SYS_select, WaitKind::RunLoop),
    (libc::SYS_epoll_wait, WaitKind::RunLoop),
    (libc::SYS_open, WaitKind::File),
    (libc::SYS_stat, WaitKind::File),
    (libc::SYS_lstat, WaitKind::File),
    (libc::SYS_rename, WaitKind::File),
    (libc::SYS_unlink, WaitKind::File),
    (libc::SYS_access, WaitKind::File),
];
#[cfg(not(target_arch = "x86_64"))]
const OLD_CALLS: [(libc::c_long, WaitKind); 0] = [];

fn wait_of_call(call: libc::c_long) -> WaitKind {
    let groups: [(&[libc::c_long], WaitKind); 6] = [
        (&RUN_LOOPS, WaitKind::RunLoop),
        (&LOCKS, WaitKind::Lock),
        (&MESSAGES, WaitKind::Ipc),
        (&FILES, WaitKind::File),
        (&MEMORY, WaitKind::Memory),
        (&SLEEPS, WaitKind::Sleep),
    ];
    groups
        .iter()
        .find(|(calls, _)| calls.contains(&call))
        .map(|(_, wait)| *wait)
        .or_else(|| {
            OLD_CALLS
                .iter()
                .find(|(old, _)| *old == call)
                .map(|(_, wait)| *wait)
        })
        .unwrap_or(WaitKind::Other)
}

fn wait_in(status: &str) -> Option<WaitKind> {
    let first = status.split_whitespace().next()?;
    match first {
        "running" => Some(WaitKind::Cpu),
        "-1" => Some(WaitKind::PageIn),
        call => call.parse().ok().map(wait_of_call),
    }
}

fn head<const N: usize>(path: &str, read: impl FnOnce(&str)) {
    let mut bytes = [0_u8; N];
    let filled = File::open(path)
        .and_then(|mut file| file.read(&mut bytes))
        .unwrap_or(0);
    if let Ok(text) = std::str::from_utf8(&bytes[..filled]) {
        read(text);
    }
}

fn machine_in(stat: &str) -> Option<Machine> {
    let mut fields = stat.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let ticks: Vec<u64> = fields
        .take(8)
        .filter_map(|word| word.parse().ok())
        .collect();
    let [_, _, _, idle, io_wait, ..] = ticks[..] else {
        return None;
    };
    let total = ticks
        .iter()
        .fold(0_u64, |sum, tick| sum.saturating_add(*tick));
    Some(Machine {
        busy: total.saturating_sub(idle.saturating_add(io_wait)),
        total,
    })
}

fn thread_clock(thread: libc::pid_t) -> libc::clockid_t {
    const PER_THREAD_SCHEDULED: libc::clockid_t = 6;
    (!thread << 3) | PER_THREAD_SCHEDULED
}

fn main_cpu_ns() -> Option<u64> {
    let clock = *MAIN_CLOCK.get()?;
    let mut time: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(clock, &mut time) } != 0 {
        return None;
    }
    let seconds = u64::try_from(time.tv_sec).ok()?;
    let nanos = u64::try_from(time.tv_nsec).ok()?;
    Some(seconds.saturating_mul(1_000_000_000).saturating_add(nanos))
}

fn page_ins() -> Option<u64> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let read = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0;
    read.then(|| u64::try_from(usage.ru_majflt).ok()).flatten()
}

pub(super) fn reading() -> Reading {
    if MAIN_CLOCK.get().is_none() {
        return Reading::default();
    }
    let mut machine = None;
    head::<256>("/proc/stat", |stat| machine = machine_in(stat));
    Reading {
        main_cpu_ns: main_cpu_ns(),
        machine,
        page_ins: page_ins(),
    }
}

pub(super) fn symbol(_: u64) -> Option<&'static str> {
    None
}

struct MainThread {
    status: String,
}

impl Sampler for MainThread {
    fn take(&mut self, out: &mut RawStack) -> Taken {
        head::<128>(&self.status, |status| out.wait = wait_in(status));
        if out.wait.is_some() {
            Taken::Stack
        } else {
            Taken::Missed
        }
    }
}

pub(crate) fn start() -> bool {
    if STARTED.swap(true, Ordering::AcqRel) {
        return false;
    }
    let timer = Some(LazyTimer::default());
    let thread = unsafe { libc::syscall(libc::SYS_gettid) } as libc::pid_t;
    if thread <= 0 {
        return worker::spawn(Unsampled, timer);
    }
    let _ = MAIN_CLOCK.set(thread_clock(thread));
    let main = MainThread {
        status: format!("/proc/self/task/{thread}/syscall"),
    };
    worker::spawn(main, timer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_syscall_line_names_only_what_the_thread_waits_for() {
        let line =
            |call: libc::c_long| format!("{call} 0x7f00 0x80 0x0 0x0 0x0 0x0 0x7ffc 0x7f01\n");
        assert_eq!(wait_in(&line(libc::SYS_futex)), Some(WaitKind::Lock));
        assert_eq!(wait_in(&line(libc::SYS_ppoll)), Some(WaitKind::RunLoop));
        assert_eq!(wait_in(&line(libc::SYS_recvmsg)), Some(WaitKind::Ipc));
        assert_eq!(wait_in(&line(libc::SYS_fsync)), Some(WaitKind::File));
        assert_eq!(wait_in(&line(libc::SYS_madvise)), Some(WaitKind::Memory));
        assert_eq!(wait_in(&line(libc::SYS_getpid)), Some(WaitKind::Other));
        assert_eq!(wait_in("running\n"), Some(WaitKind::Cpu));
        assert_eq!(wait_in("-1 0x7ffc 0x7f01\n"), Some(WaitKind::PageIn));
        assert_eq!(wait_in(""), None);
    }

    #[test]
    fn the_machine_line_splits_busy_from_idle_and_disk_wait() {
        let stat = "cpu  10 5 5 70 10 0 0 0 0 0\ncpu0 1 1 1 1 1 1 1 1 0 0\n";
        assert_eq!(
            machine_in(stat),
            Some(Machine {
                busy: 20,
                total: 100
            })
        );
        assert_eq!(machine_in("intr 5 5"), None);
        assert_eq!(machine_in("cpu 1 2"), None);
    }

    #[test]
    fn another_thread_blocked_on_a_lock_reads_as_a_lock() {
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        let held = gate.lock().unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let waiting = std::sync::Arc::clone(&gate);
        let blocked = std::thread::spawn(move || {
            tell.send(unsafe { libc::syscall(libc::SYS_gettid) })
                .unwrap();
            drop(waiting.lock());
        });
        let mut sampler = MainThread {
            status: format!("/proc/self/task/{}/syscall", told.recv().unwrap()),
        };
        let mut wait = None;
        for _ in 0..2_000 {
            let mut out = RawStack::EMPTY;
            sampler.take(&mut out);
            wait = out.wait;
            if wait == Some(WaitKind::Lock) || !std::path::Path::new(&sampler.status).exists() {
                break;
            }
            std::thread::yield_now();
        }
        let readable = std::path::Path::new(&sampler.status).exists();
        drop(held);
        blocked.join().unwrap();
        if readable {
            assert_eq!(wait, Some(WaitKind::Lock));
        }
    }
}
