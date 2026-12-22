use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, GetThreadContext};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, GetSystemTimes, GetThreadTimes, OpenThread, ResumeThread, SuspendThread,
    THREAD_GET_CONTEXT, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};

use super::cause::WaitKind;
use super::lazy_timer::LazyTimer;
use super::load::{Machine, Reading};
use super::watch::{RawStack, Sampler, Taken, Unsampled, worker};

static STARTED: AtomicBool = AtomicBool::new(false);
static MAIN: OnceLock<usize> = OnceLock::new();

const STUB_BYTES: u64 = 32;
const SUSPEND_FAILED: u32 = u32::MAX;
#[cfg(target_arch = "x86_64")]
const CONTROL_REGISTERS: u32 =
    windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_CONTROL_AMD64;
#[cfg(target_arch = "aarch64")]
const CONTROL_REGISTERS: u32 =
    windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_CONTROL_ARM64;

const NTDLL: [(&[u8], WaitKind); 23] = [
    (b"NtWaitForAlertByThreadId\0", WaitKind::Lock),
    (b"NtWaitForKeyedEvent\0", WaitKind::Lock),
    (b"NtWaitForSingleObject\0", WaitKind::Semaphore),
    (b"NtWaitForMultipleObjects\0", WaitKind::Semaphore),
    (b"NtSignalAndWaitForSingleObject\0", WaitKind::Semaphore),
    (b"NtRemoveIoCompletion\0", WaitKind::Queue),
    (b"NtRemoveIoCompletionEx\0", WaitKind::Queue),
    (b"NtAlpcSendWaitReceivePort\0", WaitKind::Ipc),
    (b"NtDelayExecution\0", WaitKind::Sleep),
    (b"NtYieldExecution\0", WaitKind::Sleep),
    (b"NtReadFile\0", WaitKind::File),
    (b"NtWriteFile\0", WaitKind::File),
    (b"NtCreateFile\0", WaitKind::File),
    (b"NtOpenFile\0", WaitKind::File),
    (b"NtClose\0", WaitKind::File),
    (b"NtFlushBuffersFile\0", WaitKind::File),
    (b"NtSetInformationFile\0", WaitKind::File),
    (b"NtQueryAttributesFile\0", WaitKind::File),
    (b"NtQueryDirectoryFileEx\0", WaitKind::File),
    (b"NtDeviceIoControlFile\0", WaitKind::File),
    (b"NtAllocateVirtualMemory\0", WaitKind::Memory),
    (b"NtFreeVirtualMemory\0", WaitKind::Memory),
    (b"NtMapViewOfSection\0", WaitKind::Memory),
];
const WIN32U: [(&[u8], WaitKind); 5] = [
    (b"NtUserMsgWaitForMultipleObjectsEx\0", WaitKind::RunLoop),
    (b"NtUserGetMessage\0", WaitKind::RunLoop),
    (b"NtUserWaitMessage\0", WaitKind::RunLoop),
    (b"NtUserMessageCall\0", WaitKind::Ipc),
    (b"NtUserSendInput\0", WaitKind::Ipc),
];

struct Stubs(Vec<(u64, WaitKind)>);

impl Stubs {
    fn load() -> Self {
        let mut stubs = Vec::with_capacity(NTDLL.len() + WIN32U.len());
        for (module, calls) in [("ntdll.dll\0", &NTDLL[..]), ("win32u.dll\0", &WIN32U[..])] {
            let name: Vec<u16> = module.encode_utf16().collect();
            let module = unsafe { GetModuleHandleW(name.as_ptr()) };
            if module.is_null() {
                continue;
            }
            for (call, wait) in calls {
                if let Some(at) = unsafe { GetProcAddress(module, call.as_ptr()) } {
                    stubs.push((at as usize as u64, *wait));
                }
            }
        }
        Self(stubs)
    }

    fn wait_at(&self, address: u64) -> WaitKind {
        self.0
            .iter()
            .find(|(start, _)| address >= *start && address - *start < STUB_BYTES)
            .map_or(WaitKind::Cpu, |(_, wait)| *wait)
    }
}

#[repr(C, align(16))]
struct Registers(CONTEXT);

fn program_counter(thread: HANDLE) -> Option<u64> {
    let mut registers = Registers(unsafe { std::mem::zeroed() });
    registers.0.ContextFlags = CONTROL_REGISTERS;
    if unsafe { SuspendThread(thread) } == SUSPEND_FAILED {
        return None;
    }
    let read = unsafe { GetThreadContext(thread, &mut registers.0) } != 0;
    unsafe { ResumeThread(thread) };
    #[cfg(target_arch = "x86_64")]
    let at = registers.0.Rip;
    #[cfg(target_arch = "aarch64")]
    let at = registers.0.Pc;
    read.then_some(at)
}

fn units(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

const ZERO: FILETIME = FILETIME {
    dwLowDateTime: 0,
    dwHighDateTime: 0,
};

fn main_cpu_ns(thread: HANDLE) -> Option<u64> {
    let (mut born, mut died, mut kernel, mut user) = (ZERO, ZERO, ZERO, ZERO);
    let read = unsafe { GetThreadTimes(thread, &mut born, &mut died, &mut kernel, &mut user) } != 0;
    read.then(|| {
        units(kernel)
            .saturating_add(units(user))
            .saturating_mul(100)
    })
}

fn machine() -> Option<Machine> {
    let (mut idle, mut kernel, mut user) = (ZERO, ZERO, ZERO);
    let read = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0;
    let total = units(kernel).saturating_add(units(user));
    read.then(|| Machine {
        busy: total.saturating_sub(units(idle)),
        total,
    })
}

pub(super) fn reading() -> Reading {
    let Some(thread) = MAIN.get() else {
        return Reading::default();
    };
    Reading {
        main_cpu_ns: main_cpu_ns(*thread as HANDLE),
        machine: machine(),
        page_ins: None,
    }
}

pub(super) fn symbol(_: u64) -> Option<&'static str> {
    None
}

struct MainThread {
    thread: usize,
    stubs: Stubs,
}

impl Sampler for MainThread {
    fn take(&mut self, out: &mut RawStack) -> Taken {
        match program_counter(self.thread as HANDLE) {
            Some(at) => {
                out.wait = Some(self.stubs.wait_at(at));
                Taken::Stack
            }
            None => Taken::Missed,
        }
    }
}

fn open(thread: u32) -> Option<usize> {
    let access = THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION | THREAD_SUSPEND_RESUME;
    let handle = unsafe { OpenThread(access, 0, thread) };
    (!handle.is_null()).then_some(handle as usize)
}

pub(crate) fn start() -> bool {
    if STARTED.swap(true, Ordering::AcqRel) {
        return false;
    }
    let timer = Some(LazyTimer::default());
    match open(unsafe { GetCurrentThreadId() }) {
        Some(thread) => {
            let _ = MAIN.set(thread);
            let main = MainThread {
                thread,
                stubs: Stubs::load(),
            };
            worker::spawn(main, timer)
        }
        None => worker::spawn(Unsampled, timer),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_call_stub_names_its_wait_and_any_other_code_is_running() {
        let stubs = Stubs(vec![(0x1000, WaitKind::Lock), (0x1020, WaitKind::File)]);
        assert_eq!(stubs.wait_at(0x1000), WaitKind::Lock);
        assert_eq!(stubs.wait_at(0x101f), WaitKind::Lock);
        assert_eq!(stubs.wait_at(0x1020), WaitKind::File);
        assert_eq!(stubs.wait_at(0x1040), WaitKind::Cpu);
        assert_eq!(stubs.wait_at(0xfff), WaitKind::Cpu);
    }

    #[test]
    fn another_thread_asleep_reads_as_asleep() {
        assert!(Stubs::load().0.len() > NTDLL.len() / 2);
        let (tell, told) = std::sync::mpsc::channel();
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let sleeper = std::thread::spawn(move || {
            tell.send(unsafe { GetCurrentThreadId() }).unwrap();
            while stopped.try_recv().is_err() {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        let mut sampler = MainThread {
            thread: open(told.recv().unwrap()).unwrap(),
            stubs: Stubs::load(),
        };
        let asleep = (0..2_000).any(|_| {
            let mut out = RawStack::EMPTY;
            sampler.take(&mut out);
            std::thread::yield_now();
            matches!(out.wait, Some(WaitKind::Sleep | WaitKind::Semaphore))
        });
        stop.send(()).unwrap();
        sleeper.join().unwrap();
        assert!(asleep);
    }
}
