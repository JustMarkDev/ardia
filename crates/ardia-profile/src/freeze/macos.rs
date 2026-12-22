use std::ffi::{CStr, c_void};
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use libc::{kern_return_t, mach_port_t};
use mach2::dyld::{_dyld_get_image_header, _dyld_get_image_name, _dyld_image_count};
use mach2::kern_return::KERN_SUCCESS;
use mach2::loader::mach_header;
use mach2::thread_act::{thread_get_state, thread_resume, thread_suspend};
use mach2::traps::mach_task_self;
use mach2::vm::mach_vm_read_overwrite;

use super::load::{Machine, Reading};
use super::stacks::set_images;
use super::stacks::walk::walk;
use super::watch::{RawStack, Sampler, Taken, Unsampled, WatchBackend, worker};
use super::{Images, Range};
use worker::Timer;

const FRAME_RECORD_BYTES: u64 = 16;
const PROC_BYTES: usize = 1024;
const P_FLAG_OFFSET: usize = 32;
const P_TRACED: u32 = 0x800;
const LC_UUID: u32 = 0x1b;
const UUID_BYTES: usize = 8;
const HEADER_64_BYTES: usize = size_of::<mach_header>() + size_of::<u32>();

#[cfg(target_arch = "aarch64")]
mod arch {
    use mach2::structs::arm_thread_state64_t;

    use crate::freeze::stacks::walk::Registers;

    pub type State = arm_thread_state64_t;

    pub fn flavor() -> i32 {
        mach2::thread_status::ARM_THREAD_STATE64
    }

    pub fn count() -> u32 {
        State::count()
    }

    pub fn registers(state: &State) -> Registers {
        Registers {
            pc: state.__pc,
            lr: state.__lr,
            fp: state.__fp as usize,
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod arch {
    use mach2::structs::x86_thread_state64_t;

    use crate::freeze::stacks::walk::Registers;

    pub type State = x86_thread_state64_t;

    pub fn flavor() -> i32 {
        mach2::thread_status::x86_THREAD_STATE64
    }

    pub fn count() -> u32 {
        State::count()
    }

    pub fn registers(state: &State) -> Registers {
        Registers {
            pc: state.__rip,
            lr: 0,
            fp: state.__rbp as usize,
        }
    }
}

fn debugger_attached() -> bool {
    let mut name = [
        libc::CTL_KERN,
        libc::KERN_PROC,
        libc::KERN_PROC_PID,
        std::process::id() as libc::pid_t,
    ];
    let mut info = [0_u8; PROC_BYTES];
    let mut size = PROC_BYTES;
    let status = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            name.len() as u32,
            info.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 || size < P_FLAG_OFFSET + 4 {
        return true;
    }
    let flags = u32::from_ne_bytes([
        info[P_FLAG_OFFSET],
        info[P_FLAG_OFFSET + 1],
        info[P_FLAG_OFFSET + 2],
        info[P_FLAG_OFFSET + 3],
    ]);
    flags & P_TRACED != 0
}

fn read_frame_record(address: usize) -> Option<[u64; 2]> {
    let mut record = [0_u64; 2];
    let mut got = 0_u64;
    let status = unsafe {
        mach_vm_read_overwrite(
            mach_task_self(),
            address as u64,
            FRAME_RECORD_BYTES,
            record.as_mut_ptr() as u64,
            &mut got,
        )
    };
    (status == KERN_SUCCESS && got == FRAME_RECORD_BYTES).then_some(record)
}

unsafe fn read_at<T: Copy>(base: *const u8, offset: usize) -> T {
    unsafe { base.add(offset).cast::<T>().read_unaligned() }
}

unsafe fn text_range(header: *const u8) -> Option<Range> {
    let image = unsafe { read_at::<mach_header>(header, 0) };
    if image.magic != libc::MH_MAGIC_64 {
        return None;
    }
    let low = header as u64;
    let mut high = 0_u64;
    let mut uuid = None;
    let mut command = unsafe { header.add(HEADER_64_BYTES) };
    for _ in 0..image.ncmds {
        let load = unsafe { read_at::<libc::load_command>(command, 0) };
        let size = load.cmdsize as usize;
        if size < size_of::<libc::load_command>() {
            break;
        }
        match load.cmd {
            libc::LC_SEGMENT_64 if size >= size_of::<libc::segment_command_64>() => {
                let segment = unsafe { read_at::<libc::segment_command_64>(command, 0) };
                if segment
                    .segname
                    .map(|byte| byte as u8)
                    .starts_with(b"__TEXT\0")
                {
                    high = low.saturating_add(segment.vmsize);
                }
            }
            LC_UUID if size >= UUID_BYTES + 16 => {
                uuid = Some(unsafe { read_at::<[u8; 16]>(command, UUID_BYTES) });
            }
            _ => {}
        }
        command = unsafe { command.add(size) };
    }
    Some(Range {
        low,
        high,
        uuid: uuid?,
    })
    .filter(|range| range.high > range.low)
}

fn shared_cache() -> Option<Range> {
    type RangeFn = unsafe extern "C" fn(*mut usize) -> *const c_void;
    type UuidFn = unsafe extern "C" fn(*mut u8) -> bool;
    let range =
        unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_dyld_get_shared_cache_range".as_ptr()) };
    let uuid = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_dyld_get_shared_cache_uuid".as_ptr()) };
    if range.is_null() || uuid.is_null() {
        return None;
    }
    let range = unsafe { std::mem::transmute::<*mut c_void, RangeFn>(range) };
    let uuid = unsafe { std::mem::transmute::<*mut c_void, UuidFn>(uuid) };
    let mut length = 0_usize;
    let low = unsafe { range(&mut length) } as u64;
    let mut bytes = [0_u8; 16];
    let found = low != 0 && length != 0 && unsafe { uuid(bytes.as_mut_ptr()) };
    found.then(|| Range {
        low,
        high: low.saturating_add(length as u64),
        uuid: bytes,
    })
}

fn load_images() -> Images {
    let mut images = Images::default();
    for index in 0..unsafe { _dyld_image_count() } {
        let header = unsafe { _dyld_get_image_header(index) }.cast::<u8>();
        let name = unsafe { _dyld_get_image_name(index) };
        if header.is_null() || name.is_null() {
            continue;
        }
        let path = unsafe { CStr::from_ptr(name) }.to_bytes();
        let base = path.rsplit(|byte| *byte == b'/').next().unwrap_or(path);
        let slot = if index == 0 {
            &mut images.ardia
        } else if base == b"Chromium Framework" {
            &mut images.chromium
        } else {
            continue;
        };
        *slot = unsafe { text_range(header) };
    }
    images.system = shared_cache();
    images
}

struct MainThread {
    port: mach_port_t,
    low: usize,
    high: usize,
    image_count: u32,
}

impl MainThread {
    fn current() -> Option<Self> {
        let thread = unsafe { libc::pthread_self() };
        let high = unsafe { libc::pthread_get_stackaddr_np(thread) } as usize;
        let size = unsafe { libc::pthread_get_stacksize_np(thread) };
        let port = unsafe { libc::pthread_mach_thread_np(thread) };
        (high != 0 && size != 0 && size <= high && port != 0).then_some(MainThread {
            port,
            low: high - size,
            high,
            image_count: 0,
        })
    }

    fn refresh_images(&mut self) {
        let count = unsafe { _dyld_image_count() };
        if count != self.image_count {
            self.image_count = count;
            set_images(load_images());
        }
    }

    fn walk(&self, state: &arch::State, out: &mut RawStack) {
        walk(
            &arch::registers(state),
            self.low..self.high,
            read_frame_record,
            out,
        );
    }

    fn suspended(&self) -> bool {
        basic_info(self.port).is_none_or(|info| info.suspend_count > 0)
    }

    fn sample(&self, out: &mut RawStack) -> bool {
        if self.port == unsafe { libc::pthread_mach_thread_np(libc::pthread_self()) } {
            return false;
        }
        if self.suspended() {
            return false;
        }
        let mut state = arch::State::default();
        let mut words = arch::count();
        if unsafe { thread_suspend(self.port) } != KERN_SUCCESS {
            return false;
        }
        let read = unsafe {
            thread_get_state(
                self.port,
                arch::flavor(),
                (&raw mut state).cast(),
                &mut words,
            )
        };
        if read == KERN_SUCCESS {
            self.walk(&state, out);
        }
        unsafe { thread_resume(self.port) };
        out.len() > 0
    }
}

impl Sampler for MainThread {
    fn take(&mut self, out: &mut RawStack) -> Taken {
        if debugger_attached() {
            return Taken::Declined;
        }
        self.refresh_images();
        match ardia_platform::scheduling::sample_interactively(|| self.sample(out)) {
            None => Taken::Declined,
            Some(false) => Taken::Missed,
            Some(true) => Taken::Stack,
        }
    }
}

static STARTED: AtomicBool = AtomicBool::new(false);
static MAIN_PORT: AtomicU32 = AtomicU32::new(0);

fn basic_info(port: mach_port_t) -> Option<libc::thread_basic_info> {
    let mut info: libc::thread_basic_info = unsafe { std::mem::zeroed() };
    let mut count = libc::THREAD_BASIC_INFO_COUNT;
    let described: kern_return_t = unsafe {
        libc::thread_info(
            port,
            libc::THREAD_BASIC_INFO as libc::thread_flavor_t,
            (&raw mut info).cast(),
            &mut count,
        )
    };
    (described == KERN_SUCCESS).then_some(info)
}

fn main_cpu_ns(port: mach_port_t) -> Option<u64> {
    let info = basic_info(port)?;
    [info.user_time, info.system_time]
        .into_iter()
        .try_fold(0_u64, |sum, time| {
            let seconds = u64::try_from(time.seconds).ok()?;
            let micros = u64::try_from(time.microseconds).ok()?;
            Some(sum + seconds * 1_000_000_000 + micros * 1_000)
        })
}

const HOST_CPU_LOAD_INFO: i32 = 3;
const CPU_STATES: usize = 4;
const CPU_STATE_IDLE: usize = 2;

unsafe extern "C" {
    fn mach_host_self() -> mach_port_t;
    fn host_statistics(
        host: mach_port_t,
        flavor: i32,
        info: *mut i32,
        count: *mut u32,
    ) -> kern_return_t;
}

fn machine() -> Option<Machine> {
    static HOST: std::sync::OnceLock<mach_port_t> = std::sync::OnceLock::new();
    let host = *HOST.get_or_init(|| unsafe { mach_host_self() });
    let mut ticks = [0_u32; CPU_STATES];
    let mut count = CPU_STATES as u32;
    let read = unsafe {
        host_statistics(
            host,
            HOST_CPU_LOAD_INFO,
            ticks.as_mut_ptr().cast(),
            &mut count,
        )
    };
    let total = ticks.iter().map(|tick| u64::from(*tick)).sum::<u64>();
    (read == KERN_SUCCESS).then(|| Machine {
        busy: total - u64::from(ticks[CPU_STATE_IDLE]),
        total,
    })
}

fn page_ins() -> Option<u64> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let read = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0;
    read.then(|| u64::try_from(usage.ru_majflt).ok()).flatten()
}

pub(super) fn reading() -> Reading {
    match MAIN_PORT.load(Ordering::Acquire) {
        0 => Reading::default(),
        port => Reading {
            main_cpu_ns: main_cpu_ns(port),
            machine: machine(),
            page_ins: page_ins(),
        },
    }
}

pub(super) fn symbol(address: u64) -> Option<&'static str> {
    let mut found: libc::Dl_info = unsafe { std::mem::zeroed() };
    let named = unsafe { libc::dladdr(address as *const c_void, &mut found) } != 0;
    (named && !found.dli_sname.is_null())
        .then(|| unsafe { CStr::from_ptr(found.dli_sname) })?
        .to_str()
        .ok()
}

pub(crate) fn start() -> bool {
    if STARTED.swap(true, Ordering::AcqRel) {
        return false;
    }
    let main = MainThread::current();
    if let Some(main) = &main {
        MAIN_PORT.store(main.port, Ordering::Release);
    }
    match main {
        Some(main) => worker::spawn(main, WatchKq::new()),
        None => worker::spawn(Unsampled, WatchKq::new()),
    }
}

const TIMER_IDENT: libc::uintptr_t = 1;
const WAKE_IDENT: libc::uintptr_t = 2;

struct WatchKq {
    fd: libc::c_int,
}

impl WatchKq {
    fn new() -> Option<Self> {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return None;
        }
        unsafe {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        let user_event = libc::kevent {
            ident: WAKE_IDENT,
            filter: libc::EVFILT_USER,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        if !Self::apply(fd, &user_event) {
            unsafe {
                libc::close(fd);
            }
            return None;
        }
        Some(Self { fd })
    }

    fn apply(fd: libc::c_int, change: &libc::kevent) -> bool {
        loop {
            let rc =
                unsafe { libc::kevent(fd, change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
            if rc == 0 {
                return true;
            }
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                return false;
            }
        }
    }
}

impl Timer for WatchKq {
    fn wait(&self) -> Option<bool> {
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        loop {
            let rc = unsafe {
                libc::kevent(
                    self.fd,
                    std::ptr::null(),
                    0,
                    &mut event,
                    1,
                    std::ptr::null(),
                )
            };
            if rc > 0 {
                return Some(event.filter == libc::EVFILT_TIMER);
            }
            if rc < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
    }
}

fn freeze_timer(delay_ns: u64) -> libc::kevent {
    libc::kevent {
        ident: TIMER_IDENT,
        filter: libc::EVFILT_TIMER,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_NSECONDS,
        data: delay_ns.max(1).min(libc::intptr_t::MAX as u64) as libc::intptr_t,
        udata: std::ptr::null_mut(),
    }
}

impl WatchBackend for WatchKq {
    fn arm_timer(&self, delay_ns: u64) -> bool {
        Self::apply(self.fd, &freeze_timer(delay_ns))
    }

    fn disarm_timer(&self) -> bool {
        let change = libc::kevent {
            ident: TIMER_IDENT,
            filter: libc::EVFILT_TIMER,
            flags: libc::EV_DELETE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        Self::apply(self.fd, &change)
    }

    fn wake(&self) {
        let change = libc::kevent {
            ident: WAKE_IDENT,
            filter: libc::EVFILT_USER,
            flags: 0,
            fflags: libc::NOTE_TRIGGER,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let _ = Self::apply(self.fd, &change);
    }
}

impl Drop for WatchKq {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::freeze::watch::{MARK_NS, WatchCore};

    const MS: u64 = 1_000_000;

    #[test]
    fn freeze_timer_allows_kernel_coalescing() {
        let timer = freeze_timer(400_000_000);
        let flags = timer.fflags;
        let delay = timer.data;
        assert_eq!(flags, libc::NOTE_NSECONDS);
        assert_eq!(delay, 400_000_000);
    }

    #[test]
    fn paired_turns_leave_no_idle_timer_wakeup() {
        let core = WatchCore::new();
        let stopping = AtomicBool::new(false);
        let kq = WatchKq::new().expect("kqueue");
        for start in [1_000 * MS, 1_016 * MS] {
            core.busy_began(start, start, &stopping, Some(&kq), None);
            assert!(core.is_armed());
            core.busy_ended(Some(&kq));
        }

        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: (MARK_NS + 100 * MS) as _,
        };
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        let events = loop {
            let count =
                unsafe { libc::kevent(kq.fd, std::ptr::null(), 0, &mut event, 1, &timeout) };
            if count >= 0 {
                break count;
            }
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EINTR)
            );
        };
        assert_eq!(
            events, 0,
            "watchdog wakeups during idle after two short turns"
        );
        assert!(!core.is_armed());
    }

    #[test]
    fn kqueue_timer_cancels_before_expiry_and_fires_when_left_armed() {
        let kq = WatchKq::new().expect("kqueue");
        assert!(kq.arm_timer(200 * MS));
        assert!(kq.disarm_timer());
        assert!(!kq.disarm_timer());
        assert!(kq.arm_timer(20 * MS));
        assert_eq!(kq.wait(), Some(true));
        assert!(!kq.disarm_timer());
    }
}
