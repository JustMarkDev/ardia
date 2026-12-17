use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};

use super::{argv_of, is_gpu_command, is_renderer_command};
use crate::busy_tabs::CpuReading;

const PROC_PPID_ONLY: u32 = 6;
const MAX_CHILDREN: usize = 1024;

#[derive(Clone, Copy)]
struct Known {
    started: u64,
    bsd_started: (u64, u64),
    renderer: bool,
}

#[derive(Clone, Copy)]
struct BsdInfo {
    ppid: i32,
    started: (u64, u64),
}

fn known() -> &'static Mutex<HashMap<i32, Known>> {
    static KNOWN: OnceLock<Mutex<HashMap<i32, Known>>> = OnceLock::new();
    KNOWN.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone)]
struct KnownGpu {
    started: (u64, u64),
    argv: Option<Vec<String>>,
}

fn known_gpu() -> &'static Mutex<HashMap<i32, KnownGpu>> {
    static KNOWN_GPU: OnceLock<Mutex<HashMap<i32, KnownGpu>>> = OnceLock::new();
    KNOWN_GPU.get_or_init(|| Mutex::new(HashMap::new()))
}

#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

fn ticks_to_nanos() -> f64 {
    static RATIO: OnceLock<f64> = OnceLock::new();
    *RATIO.get_or_init(|| {
        let mut info = Timebase { numer: 0, denom: 0 };
        let read = unsafe { mach_timebase_info(&mut info) };
        if read != 0 || info.denom == 0 {
            1.0
        } else {
            f64::from(info.numer) / f64::from(info.denom)
        }
    })
}

fn rusage(pid: i32) -> Option<libc::rusage_info_v2> {
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let read = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V2,
            (&raw mut usage).cast::<libc::rusage_info_t>(),
        )
    };
    (read == 0).then_some(usage)
}

fn bsd_info(pid: i32) -> Option<BsdInfo> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let read =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (read == size).then_some(BsdInfo {
        ppid: info.pbi_ppid as i32,
        started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
    })
}

fn command_args(pid: i32) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 {
        return None;
    }
    let mut args = vec![0u8; size];
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            args.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    args.truncate(size);
    argv_of(&args)
}

fn command_line(pid: i32) -> Option<String> {
    command_args(pid).map(|argv| argv.join(" "))
}

fn children(me: i32) -> Vec<i32> {
    let mut pids = vec![0i32; MAX_CHILDREN];
    let bytes = unsafe {
        libc::proc_listpids(
            PROC_PPID_ONLY,
            me as u32,
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<i32>()) as i32,
        )
    };
    if bytes <= 0 {
        return Vec::new();
    }
    let count = (bytes as usize / std::mem::size_of::<i32>()).min(pids.len());
    pids.truncate(count);
    pids.retain(|pid| *pid > 0);
    pids
}

pub fn gpu_processes() -> Vec<(i32, Vec<String>)> {
    let me = std::process::id() as i32;
    let pids = children(me);
    let Ok(mut known) = known_gpu().lock() else {
        return Vec::new();
    };
    let mut alive = HashMap::new();
    let mut found = Vec::new();
    for pid in pids {
        let Some(bsd) = bsd_info(pid).filter(|bsd| bsd.ppid == me) else {
            continue;
        };
        let argv = match known.get(&pid).filter(|k| k.started == bsd.started) {
            Some(seen) => seen.argv.clone(),
            None => match command_args(pid) {
                Some(argv) => is_gpu_command(&argv).then_some(argv),
                None => continue,
            },
        };
        if bsd_info(pid).map(|again| again.started) != Some(bsd.started) {
            continue;
        }
        if let Some(argv) = &argv {
            found.push((pid, argv.clone()));
        }
        alive.insert(
            pid,
            KnownGpu {
                started: bsd.started,
                argv,
            },
        );
    }
    *known = alive;
    found
}

pub fn sample() -> Option<Vec<CpuReading>> {
    let me = std::process::id() as i32;
    let pids = children(me);
    if pids.is_empty() {
        return Some(Vec::new());
    }
    let mut known = known().lock().ok()?;
    let mut alive = HashMap::new();
    let mut rows = Vec::new();
    for pid in pids {
        let Some(bsd) = bsd_info(pid) else {
            continue;
        };
        if bsd.ppid != me {
            continue;
        }
        if let Some(&cached) = known.get(&pid).filter(|k| k.bsd_started == bsd.started) {
            if !cached.renderer {
                alive.insert(pid, cached);
                continue;
            }
            let Some(usage) = rusage(pid) else {
                continue;
            };
            if usage.ri_proc_start_abstime != cached.started {
                continue;
            }
            alive.insert(pid, cached);
            let ticks = usage.ri_user_time.wrapping_add(usage.ri_system_time);
            rows.push(CpuReading {
                pid,
                started: cached.started as f64,
                cpu_ms: ticks as f64 * ticks_to_nanos() / 1_000_000.0,
            });
            continue;
        }
        let renderer = command_line(pid).is_some_and(|line| is_renderer_command(&line));
        let Some(usage) = rusage(pid) else {
            continue;
        };
        let Some(after) = bsd_info(pid) else {
            continue;
        };
        if after.ppid != me || after.started != bsd.started {
            continue;
        }
        let started = usage.ri_proc_start_abstime;
        alive.insert(
            pid,
            Known {
                started,
                bsd_started: bsd.started,
                renderer,
            },
        );
        if !renderer {
            continue;
        }
        let ticks = usage.ri_user_time.wrapping_add(usage.ri_system_time);
        rows.push(CpuReading {
            pid,
            started: started as f64,
            cpu_ms: ticks as f64 * ticks_to_nanos() / 1_000_000.0,
        });
    }
    *known = alive;
    Some(rows)
}

pub fn process_tree_footprint_bytes() -> Option<u64> {
    let me = std::process::id() as i32;
    let mut total = rusage(me)?.ri_phys_footprint;
    let mut seen = HashSet::new();
    seen.insert(me);
    let mut queue = VecDeque::new();
    queue.push_back((me, None::<(u64, u64)>, 0u8));
    while let Some((parent, expected_started, depth)) = queue.pop_front() {
        if depth >= 3 || seen.len() >= MAX_CHILDREN {
            continue;
        }
        if let Some(started) = expected_started
            && bsd_info(parent).map(|info| info.started) != Some(started)
        {
            continue;
        }
        for pid in children(parent) {
            if seen.len() >= MAX_CHILDREN || !seen.insert(pid) {
                continue;
            }
            let Some(before) = bsd_info(pid).filter(|info| info.ppid == parent) else {
                continue;
            };
            let Some(usage) = rusage(pid) else {
                continue;
            };
            let Some(after) = bsd_info(pid) else {
                continue;
            };
            if after.ppid != parent || after.started != before.started {
                continue;
            }
            total = total.saturating_add(usage.ri_phys_footprint);
            queue.push_back((pid, Some(before.started), depth + 1));
        }
    }
    Some(total)
}
