use std::collections::HashMap;

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_BASIC_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::busy_tabs::CpuReading;
use crate::platform::child_counters::{
    MAX_CHILDREN, ProcessTimes, ProcessTree, bytes_from_memory_counters, collect_descendants,
    page_readings,
};
pub use crate::platform::child_cpu_stub::gpu_processes;

const MAX_DEPTH: u8 = 3;
const TICKS_PER_MS: f64 = 10_000.0;
const MAX_COMMAND_LINE_BYTES: u32 = 128 * 1024;

struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn open(handle: HANDLE) -> Option<Self> {
        (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then(|| Self(handle))
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn filetime_ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

fn created_and_used(handle: HANDLE) -> Option<(u64, u64)> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe {
        GetProcessTimes(
            handle,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    (ok != 0).then(|| {
        (
            filetime_ticks(created),
            filetime_ticks(kernel).saturating_add(filetime_ticks(user)),
        )
    })
}

fn creation_time(handle: HANDLE) -> Option<u64> {
    created_and_used(handle).map(|(created, _)| created)
}

fn private_working_set_bytes(handle: HANDLE) -> Option<u64> {
    let ex2_size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>();
    let mut ex2 = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: ex2_size as u32,
        ..PROCESS_MEMORY_COUNTERS_EX2::default()
    };
    if unsafe { K32GetProcessMemoryInfo(handle, (&raw mut ex2).cast(), ex2.cb) } != 0 {
        return Some(bytes_from_memory_counters(
            ex2.cb as usize,
            ex2_size,
            ex2.PrivateWorkingSetSize as u64,
            ex2.PrivateUsage as u64,
        ));
    }
    let mut ex = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..PROCESS_MEMORY_COUNTERS_EX::default()
    };
    if unsafe { K32GetProcessMemoryInfo(handle, (&raw mut ex).cast(), ex.cb) } != 0 {
        return Some(ex.PrivateUsage as u64);
    }
    None
}

fn snapshot_edges() -> Option<Vec<(u32, u32)>> {
    let snapshot = OwnedHandle::open(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    let mut edges = Vec::new();
    if unsafe { Process32FirstW(snapshot.0, &raw mut entry) } == 0 {
        return Some(edges);
    }
    loop {
        if entry.th32ProcessID != 0 && entry.th32ProcessID != entry.th32ParentProcessID {
            edges.push((entry.th32ProcessID, entry.th32ParentProcessID));
        }
        if unsafe { Process32NextW(snapshot.0, &raw mut entry) } == 0 {
            break;
        }
    }
    Some(edges)
}

fn parent_of(handle: HANDLE, expected_pid: u32) -> Option<u32> {
    let mut info = PROCESS_BASIC_INFORMATION::default();
    let mut returned = 0u32;
    let status = unsafe {
        NtQueryInformationProcess(
            handle,
            ProcessBasicInformation,
            (&raw mut info).cast(),
            std::mem::size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            &raw mut returned,
        )
    };
    (status >= 0 && info.UniqueProcessId == expected_pid as usize)
        .then(|| u32::try_from(info.InheritedFromUniqueProcessId).ok())
        .flatten()
}

fn open_for_query(pid: u32) -> Option<OwnedHandle> {
    OwnedHandle::open(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
}

fn command_line_of(handle: HANDLE) -> Option<String> {
    let mut needed = 0u32;
    unsafe {
        NtQueryInformationProcess(
            handle,
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &raw mut needed,
        );
    }
    let header = std::mem::size_of::<UNICODE_STRING>();
    if (needed as usize) < header || needed > MAX_COMMAND_LINE_BYTES {
        return None;
    }
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    let status = unsafe {
        NtQueryInformationProcess(
            handle,
            ProcessCommandLineInformation,
            buffer.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        )
    };
    if status < 0 {
        return None;
    }
    let bytes: Vec<u8> = buffer.iter().flat_map(|word| word.to_ne_bytes()).collect();
    let length = usize::from(u16::from_ne_bytes([bytes[0], bytes[1]]));
    let text = bytes.get(header..header.checked_add(length)?)?;
    let units: Vec<u16> = text
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_ne_bytes(*unit))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

struct Toolhelp;

impl ProcessTree for Toolhelp {
    const MAX_DEPTH: u8 = MAX_DEPTH;

    fn edges(&self) -> Option<Vec<(u32, u32)>> {
        snapshot_edges()
    }

    fn times(&self, pid: u32) -> Option<ProcessTimes> {
        let process = open_for_query(pid)?;
        let (started, used) = created_and_used(process.0)?;
        Some(ProcessTimes {
            parent: parent_of(process.0, pid)?,
            started,
            cpu_ms: used as f64 / TICKS_PER_MS,
        })
    }

    fn command_line(&self, pid: u32) -> Option<String> {
        command_line_of(open_for_query(pid)?.0)
    }
}

pub fn sample() -> Option<Vec<CpuReading>> {
    page_readings(&Toolhelp, std::process::id())
}

pub fn sample_with_footprint() -> (Option<Vec<CpuReading>>, Option<u64>) {
    (sample(), None)
}

pub fn process_tree_footprint_bytes() -> Option<u64> {
    let me = std::process::id();
    let current = unsafe { GetCurrentProcess() };
    let me_created = creation_time(current)?;
    let mut total = private_working_set_bytes(current)?;
    let Some(edges) = snapshot_edges() else {
        return Some(total);
    };
    let mut verified: HashMap<u32, (Option<OwnedHandle>, u64)> = HashMap::new();
    verified.insert(me, (None, me_created));
    for (pid, ppid) in collect_descendants(me, &edges, MAX_DEPTH, MAX_CHILDREN) {
        let Some(&(_, parent_created)) = verified.get(&ppid) else {
            continue;
        };
        let Some(process) = open_for_query(pid) else {
            continue;
        };
        if parent_of(process.0, pid) != Some(ppid) {
            continue;
        }
        let Some(child_created) = creation_time(process.0) else {
            continue;
        };
        if child_created < parent_created {
            continue;
        }
        let Some(bytes) = private_working_set_bytes(process.0) else {
            continue;
        };
        total = total.saturating_add(bytes);
        verified.insert(pid, (Some(process), child_created));
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use std::os::windows::process::CommandExt as _;
    use std::process::Command;

    use crate::child_cpu::process_tree_footprint_bytes;
    use crate::platform::child_counters::assert_only_the_page_is_read;

    fn endless_loop(tail: &str) -> Command {
        let mut command = Command::new("cmd.exe");
        command.raw_arg(format!("/d /c for /L %i in (0,0,1) do @rem{tail}"));
        command
    }

    #[test]
    fn a_busy_page_process_is_read_and_another_child_is_not() {
        assert_only_the_page_is_read(&mut endless_loop(" --type=renderer"), &mut endless_loop(""));
    }

    #[test]
    fn windows_process_tree_footprint_includes_this_process() {
        assert!(process_tree_footprint_bytes().is_some_and(|bytes| bytes > 0));
    }
}
