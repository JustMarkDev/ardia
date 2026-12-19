use std::collections::HashMap;

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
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

use crate::platform::child_counters::{bytes_from_memory_counters, collect_descendants};
pub use crate::platform::child_cpu_stub::{gpu_processes, sample, sample_with_footprint};

const MAX_CHILDREN: usize = 1024;
const MAX_DEPTH: u8 = 3;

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

fn creation_time(handle: HANDLE) -> Option<u64> {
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
    (ok != 0).then(|| filetime_ticks(created))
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

fn verified_identity(handle: HANDLE, expected_pid: u32, expected_ppid: u32) -> bool {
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
    status >= 0
        && info.UniqueProcessId == expected_pid as usize
        && info.InheritedFromUniqueProcessId == expected_ppid as usize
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
        let Some(process) =
            OwnedHandle::open(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
        else {
            continue;
        };
        if !verified_identity(process.0, pid, ppid) {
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
    use crate::child_cpu::process_tree_footprint_bytes;

    #[test]
    fn windows_process_tree_footprint_includes_this_process() {
        assert!(process_tree_footprint_bytes().is_some_and(|bytes| bytes > 0));
    }
}
