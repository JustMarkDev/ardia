use std::fs::File;
use std::io::ErrorKind;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::system_state::{MemoryPressure, SystemState};

#[path = "linux/psi.rs"]
mod psi;
use psi::{
    NO_PSI, POLLED_WAIT_MS, PsiSource, open_psi, own_pressure_files, psi_pressure, read_psi,
    store_level, sync_sources, worse,
};

pub(crate) const CAN_FORCE_LOW_POWER: bool = false;
const POWER_POLL_WAIT_MS: u64 = 5_000;

pub fn trim_process_memory(_engine_trimmed: bool) {
    #[cfg(target_env = "gnu")]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static TRIM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
        struct TrimInFlightGuard;
        impl Drop for TrimInFlightGuard {
            fn drop(&mut self) {
                TRIM_IN_FLIGHT.store(false, Ordering::Release);
            }
        }
        if TRIM_IN_FLIGHT.swap(true, Ordering::AcqRel) {
            return;
        }
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-memory-trim".into())
            .spawn(move || {
                let _counting = carried.enter();
                let _guard = TrimInFlightGuard;
                unsafe {
                    libc::malloc_trim(0);
                }
            });
        if spawned.is_err() {
            TRIM_IN_FLIGHT.store(false, Ordering::Release);
        }
    }
}

const POWER_SUPPLY_ROOT: &str = "/sys/class/power_supply";
const PLATFORM_PROFILE: &str = "/sys/firmware/acpi/platform_profile";
const MEMINFO: &str = "/proc/meminfo";
const UEVENT_COALESCE: Duration = Duration::from_millis(200);
const UEVENT_DRAIN_MAX: usize = 256;
const UEVENT_GROUP_KERNEL: u32 = 1;

pub(crate) fn kib_bytes(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let value = line.strip_prefix(name)?.strip_prefix(':')?.trim();
        let kib: u64 = value.strip_suffix("kB")?.trim_end().parse().ok()?;
        kib.checked_mul(1024)
    })
}

fn attribute(dir: &Path, name: &str) -> Option<String> {
    crate::posix::read_lossy(dir.join(name)).map(|text| text.trim().to_owned())
}

fn number(dir: &Path, name: &str) -> Option<u64> {
    attribute(dir, name)?.parse().ok()
}

#[derive(Clone, Copy, PartialEq)]
enum ChargeUnit {
    Energy,
    Charge,
    Percent,
}

fn battery_charge(dir: &Path) -> Option<(ChargeUnit, u64, u64)> {
    for (unit, now, full) in [
        (ChargeUnit::Energy, "energy_now", "energy_full"),
        (ChargeUnit::Charge, "charge_now", "charge_full"),
    ] {
        if let (Some(now), Some(full)) = (number(dir, now), number(dir, full))
            && full > 0
        {
            return Some((unit, now.min(full), full));
        }
    }
    number(dir, "capacity").map(|percent| (ChargeUnit::Percent, percent.min(100), 100))
}

fn battery_level(charges: &[(ChargeUnit, u64, u64)]) -> Option<f64> {
    let &(first, _, _) = charges.first()?;
    if charges.iter().all(|&(unit, _, _)| unit == first) {
        let now: u128 = charges.iter().map(|&(_, now, _)| u128::from(now)).sum();
        let full: u128 = charges.iter().map(|&(_, _, full)| u128::from(full)).sum();
        return Some(now as f64 / full as f64);
    }
    let sum: f64 = charges
        .iter()
        .map(|&(_, now, full)| now as f64 / full as f64)
        .sum();
    Some(sum / charges.len() as f64)
}

pub(super) fn power_state(root: &Path) -> (bool, Option<f64>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return (false, None);
    };
    let mut mains_online = false;
    let mut mains_known = false;
    let mut external_online = false;
    let mut external_known = false;
    let mut batteries = 0usize;
    let mut discharging = false;
    let mut charges = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        let scope = attribute(&dir, "scope");
        if scope.as_deref() == Some("Device") {
            continue;
        }
        match attribute(&dir, "type").as_deref() {
            Some("Mains") => {
                if let Some(online) = number(&dir, "online") {
                    mains_online |= online != 0;
                    mains_known = true;
                }
            }
            Some("Battery") => {
                if attribute(&dir, "present").as_deref() == Some("0") {
                    continue;
                }
                batteries += 1;
                discharging |= attribute(&dir, "status").as_deref() == Some("Discharging");
                charges.extend(battery_charge(&dir));
            }
            Some(_) if scope.as_deref() == Some("System") => {
                if let Some(online) = number(&dir, "online") {
                    external_online |= online != 0;
                    external_known = true;
                }
            }
            _ => {}
        }
    }
    if batteries == 0 {
        return (false, None);
    }
    let plugged = mains_online || (external_online && !discharging);
    let on_battery = !plugged && (discharging || mains_known || external_known);
    (on_battery, battery_level(&charges))
}

pub(super) fn low_power_profile(profile: &str) -> bool {
    matches!(profile.trim(), "low-power" | "power-saver")
}

fn read_at_start(file: &File, buffer: &mut [u8]) -> Option<usize> {
    loop {
        match file.read_at(buffer, 0) {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            result => return result.ok(),
        }
    }
}

pub(super) fn meminfo(text: &str) -> (u64, Option<u64>) {
    (
        kib_bytes(text, "MemTotal").unwrap_or(0),
        kib_bytes(text, "MemAvailable"),
    )
}

fn available_memory_pressure(total_phys: u64, avail_phys: u64) -> MemoryPressure {
    if total_phys == 0 {
        return MemoryPressure::Normal;
    }
    let total = u128::from(total_phys);
    let avail = u128::from(avail_phys);
    if avail.saturating_mul(20) < total {
        MemoryPressure::Critical
    } else if avail.saturating_mul(10) < total {
        MemoryPressure::Warning
    } else {
        MemoryPressure::Normal
    }
}

fn combined_memory_pressure(
    psi: Option<MemoryPressure>,
    physical_memory: u64,
    available: Option<u64>,
) -> MemoryPressure {
    let avail = available.map_or(MemoryPressure::Normal, |available| {
        available_memory_pressure(physical_memory, available)
    });
    psi.map_or(avail, |psi| worse(psi, avail))
}

pub fn read() -> SystemState {
    let (on_battery, battery_level) = power_state(Path::new(POWER_SUPPLY_ROOT));
    let (physical_memory, available) =
        crate::posix::read_lossy(MEMINFO).map_or((0, None), |text| meminfo(&text));
    let memory_pressure = combined_memory_pressure(psi_pressure(), physical_memory, available);
    SystemState {
        on_battery,
        battery_level,
        low_power_mode: crate::posix::read_lossy(PLATFORM_PROFILE)
            .is_some_and(|profile| low_power_profile(&profile)),
        memory_pressure,
        physical_memory,
    }
}

pub(super) fn is_power_supply_uevent(message: &[u8]) -> bool {
    message
        .split(|byte| *byte == 0)
        .any(|field| field == b"SUBSYSTEM=power_supply")
}

fn uevent_socket() -> Option<OwnedFd> {
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_KOBJECT_UEVENT,
        )
    };
    if fd < 0 {
        return None;
    }
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    address.nl_groups = UEVENT_GROUP_KERNEL;
    let bound = unsafe {
        libc::bind(
            socket.as_raw_fd(),
            (&raw const address).cast(),
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        )
    } == 0;
    bound.then_some(socket)
}

fn drain_uevents(socket: &OwnedFd, poll_err: bool) -> (bool, bool) {
    let mut buffer = [0u8; 8192];
    let mut power = false;
    let mut saw_enobufs = false;
    let mut received_any = false;
    let mut fatal_err = false;
    for _ in 0..UEVENT_DRAIN_MAX {
        let length = unsafe {
            libc::recv(
                socket.as_raw_fd(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if let Ok(length) = usize::try_from(length) {
            received_any = true;
            power |= is_power_supply_uevent(&buffer[..length]);
            continue;
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::ENOBUFS) => {
                power = true;
                saw_enobufs = true;
            }
            _ if error.kind() == std::io::ErrorKind::WouldBlock => break,
            _ => {
                fatal_err = true;
                break;
            }
        }
    }
    let keep = !fatal_err && (!poll_err || saw_enobufs || received_any);
    (power, keep)
}

fn open_profile() -> Option<File> {
    let file = File::open(PLATFORM_PROFILE).ok()?;
    read_at_start(&file, &mut [0u8; 64])?;
    Some(file)
}

fn remaining_timeout_ms(deadline: Instant, now: Instant) -> i32 {
    let left = deadline.saturating_duration_since(now);
    let ceil_ms = left.as_millis() + u128::from(!left.subsec_nanos().is_multiple_of(1_000_000));
    ceil_ms.min(i32::MAX as u128) as i32
}

fn poll_ready(fds: &mut [libc::pollfd], deadline: Instant) -> libc::c_int {
    let ptr = if fds.is_empty() {
        std::ptr::null_mut()
    } else {
        fds.as_mut_ptr()
    };
    loop {
        let timeout_ms = remaining_timeout_ms(deadline, Instant::now());
        if timeout_ms == 0 {
            return 0;
        }
        let ready = unsafe { libc::poll(ptr, fds.len() as libc::nfds_t, timeout_ms) };
        if ready >= 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return ready;
        }
    }
}

fn wait_until_deadline(deadline: Instant) {
    let _ = poll_ready(&mut [], deadline);
}

struct Watcher {
    uevents: Option<OwnedFd>,
    profile: Option<File>,
    psi: Vec<PsiSource>,
    started: Instant,
}

impl Watcher {
    fn run(mut self) {
        loop {
            self.sample_psi();
            if let Some(hub) = crate::system_state::WatchHub::existing() {
                if let Some(level) = psi_pressure() {
                    hub.refresh_memory_pressure(level);
                }
                hub.refresh_with(read);
            }
            let deadline = Instant::now() + Duration::from_millis(self.next_timeout_ms());
            self.wait_for_cycle(deadline);
        }
    }

    fn wait_for_cycle(&mut self, deadline: Instant) {
        while !self.wait_until(deadline) {}
    }

    fn next_timeout_ms(&self) -> u64 {
        let timeout_ms = self
            .psi
            .iter()
            .map(|source| source.tracker.wait_ms(source.armed))
            .min()
            .unwrap_or(POLLED_WAIT_MS);
        let timeout_ms = u64::try_from(timeout_ms).unwrap_or(POLLED_WAIT_MS as u64);
        if self.uevents.is_none() {
            timeout_ms.min(POWER_POLL_WAIT_MS)
        } else {
            timeout_ms
        }
    }

    fn sample_psi(&mut self) {
        let wanted = own_pressure_files();
        sync_sources(&mut self.psi, &wanted, open_psi);
        let now_us = u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let mut level = MemoryPressure::Normal;
        self.psi.retain_mut(|source| {
            let Some(totals) = read_psi(&source.file) else {
                return false;
            };
            let triggered = std::mem::take(&mut source.triggered);
            level = worse(level, source.tracker.observe(totals, now_us, triggered));
            true
        });
        let severity = if self.psi.is_empty() {
            NO_PSI
        } else {
            level.severity()
        };
        store_level(severity);
    }

    fn wait_until(&mut self, deadline: Instant) -> bool {
        let watch = |fd: i32, events: i16| libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let mut fds = Vec::new();
        let uevent_at = self.uevents.as_ref().map(|socket| {
            fds.push(watch(socket.as_raw_fd(), libc::POLLIN));
            fds.len() - 1
        });
        let profile_at = self.profile.as_ref().map(|profile| {
            fds.push(watch(profile.as_raw_fd(), libc::POLLPRI));
            fds.len() - 1
        });
        let psi_from = fds.len();
        let armed: Vec<usize> = (0..self.psi.len())
            .filter(|index| self.psi[*index].armed)
            .collect();
        fds.extend(
            armed
                .iter()
                .map(|index| watch(self.psi[*index].file.as_raw_fd(), libc::POLLPRI)),
        );
        if fds.is_empty() {
            wait_until_deadline(deadline);
            return true;
        }
        let ready = poll_ready(&mut fds, deadline);
        if ready < 0 {
            wait_until_deadline(deadline);
            return true;
        }
        if ready == 0 {
            return true;
        }
        let mut changed = false;
        let broken = libc::POLLERR | libc::POLLHUP | libc::POLLNVAL;
        for (offset, index) in armed.into_iter().enumerate() {
            let revents = fds[psi_from + offset].revents;
            let source = &mut self.psi[index];
            if revents & broken != 0 {
                source.armed = false;
                changed = true;
            } else if revents & libc::POLLPRI != 0 {
                source.triggered = true;
                changed = true;
            }
        }
        if let Some(at) = profile_at
            && fds[at].revents != 0
        {
            changed = true;
            let rearmed = fds[at].revents & (libc::POLLNVAL | libc::POLLHUP) == 0
                && self
                    .profile
                    .as_ref()
                    .is_some_and(|profile| read_at_start(profile, &mut [0u8; 64]).is_some());
            if !rearmed {
                self.profile = None;
            }
        }
        if let Some(at) = uevent_at
            && fds[at].revents != 0
        {
            changed |= self.handle_uevent_revents(fds[at].revents, deadline);
        }
        changed || Instant::now() >= deadline
    }

    fn handle_uevent_revents(&mut self, revents: i16, deadline: Instant) -> bool {
        if revents & (libc::POLLHUP | libc::POLLNVAL) != 0 {
            if revents & libc::POLLNVAL == 0
                && let Some(socket) = self.uevents.as_ref()
            {
                let _ = drain_uevents(socket, false);
            }
            self.uevents = None;
            return true;
        }
        let Some(socket) = self.uevents.as_ref() else {
            return false;
        };
        let poll_err = revents & libc::POLLERR != 0;
        if !poll_err {
            let coalesce_until = deadline.min(Instant::now() + UEVENT_COALESCE);
            wait_until_deadline(coalesce_until);
        }
        let (power, keep) = drain_uevents(socket, poll_err);
        if !keep {
            self.uevents = None;
            return true;
        }
        power
    }
}

pub(crate) fn start_notifications() -> bool {
    let uevents = uevent_socket();
    let profile = open_profile();
    let psi: Vec<PsiSource> = own_pressure_files()
        .iter()
        .filter_map(|path| open_psi(path))
        .collect();
    if uevents.is_none() && profile.is_none() && psi.is_empty() {
        return false;
    }
    let watcher = Watcher {
        uevents,
        profile,
        psi,
        started: Instant::now(),
    };
    std::thread::Builder::new()
        .name("ardia-sys-state".into())
        .spawn(move || watcher.run())
        .is_ok()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::system_state::WatchHub;

    fn supply(root: &Path, name: &str, attributes: &[(&str, &str)]) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).expect("supply dir");
        for (key, value) in attributes {
            std::fs::write(dir.join(key), format!("{value}\n")).expect("supply attribute");
        }
    }

    #[test]
    fn power_supplies_decide_unplugged_and_charge() {
        let root = tempfile::tempdir().expect("tempdir");
        let root = root.path();
        assert_eq!(power_state(&root.join("missing")), (false, None));
        supply(
            root,
            "hidpp_battery_0",
            &[
                ("type", "Battery"),
                ("scope", "Device"),
                ("status", "Discharging"),
                ("capacity", "40"),
            ],
        );
        supply(root, "AC", &[("type", "Mains"), ("online", "0")]);
        assert_eq!(power_state(root), (false, None));
        supply(
            root,
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Discharging"),
                ("energy_now", "30000000"),
                ("energy_full", "40000000"),
            ],
        );
        assert_eq!(power_state(root), (true, Some(0.75)));
        supply(
            root,
            "BAT1",
            &[
                ("type", "Battery"),
                ("scope", "System"),
                ("status", "Not charging"),
                ("energy_now", "0"),
                ("energy_full", "20000000"),
            ],
        );
        assert_eq!(power_state(root), (true, Some(0.5)));
        supply(root, "BAT1", &[("present", "0")]);
        assert_eq!(power_state(root), (true, Some(0.75)));
        supply(root, "AC", &[("online", "1")]);
        supply(root, "BAT0", &[("status", "Charging")]);
        assert_eq!(power_state(root), (false, Some(0.75)));
    }

    #[test]
    fn batteries_without_mains_follow_their_status_and_mixed_units() {
        let root = tempfile::tempdir().expect("tempdir");
        let root = root.path();
        supply(
            root,
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Full"),
                ("charge_now", "5000000"),
                ("charge_full", "4000000"),
            ],
        );
        supply(root, "BAT1", &[("type", "Battery"), ("capacity", "250")]);
        assert_eq!(power_state(root), (false, Some(1.0)));
        supply(
            root,
            "BAT1",
            &[("capacity", "0"), ("status", "Discharging")],
        );
        assert_eq!(power_state(root), (true, Some(0.5)));
        supply(
            root,
            "ucsi-source-psy-USBC000:001",
            &[("type", "USB"), ("online", "1")],
        );
        assert_eq!(power_state(root), (true, Some(0.5)));
        supply(root, "ucsi-source-psy-USBC000:001", &[("online", "0")]);
        supply(root, "BAT1", &[("status", "Full")]);
        assert_eq!(power_state(root), (false, Some(0.5)));
    }

    #[test]
    fn system_scoped_usbc_charger_overrides_offline_mains_and_replugs_cleanly() {
        let root = tempfile::tempdir().expect("tempdir");
        let r = root.path();
        let (u1, u2) = ("ucsi-source-psy-USBC000:001", "ucsi-source-psy-USBC000:002");
        supply(r, "AC0", &[("type", "Mains"), ("online", "0")]);
        supply(
            r,
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Charging"),
                ("capacity", "42"),
            ],
        );
        supply(
            r,
            u1,
            &[("type", "USB"), ("scope", "System"), ("online", "1")],
        );
        supply(
            r,
            u2,
            &[("type", "USB"), ("scope", "System"), ("online", "0")],
        );
        assert_eq!(power_state(r), (false, Some(0.42)));
        supply(r, u1, &[("online", "0")]);
        supply(r, u2, &[("online", "1")]);
        assert_eq!(power_state(r), (false, Some(0.42)));
        supply(r, "BAT0", &[("status", "Discharging")]);
        assert_eq!(power_state(r), (true, Some(0.42)));
        supply(r, u2, &[("online", "0")]);
        supply(r, "BAT0", &[("status", "Not charging")]);
        assert_eq!(power_state(r), (true, Some(0.42)));
    }

    #[test]
    fn usbc_only_unplug_and_replug_work_with_unknown_battery_status() {
        let root = tempfile::tempdir().expect("tempdir");
        let r = root.path();
        supply(
            r,
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Unknown"),
                ("capacity", "60"),
            ],
        );
        supply(
            r,
            "ucsi-source-psy-USBC000:001",
            &[("type", "USB"), ("scope", "System"), ("online", "1")],
        );
        assert_eq!(power_state(r), (false, Some(0.6)));
        supply(r, "ucsi-source-psy-USBC000:001", &[("online", "0")]);
        assert_eq!(power_state(r), (true, Some(0.6)));
        supply(r, "ucsi-source-psy-USBC000:001", &[("online", "1")]);
        assert_eq!(power_state(r), (false, Some(0.6)));
    }

    #[test]
    fn available_memory_pressure_combines_with_psi() {
        let total = 16u64 << 30;
        assert_eq!(
            combined_memory_pressure(Some(MemoryPressure::Normal), total, Some(total / 25)),
            MemoryPressure::Critical
        );
        assert_eq!(
            combined_memory_pressure(Some(MemoryPressure::Normal), total, Some(total / 12)),
            MemoryPressure::Warning
        );
        assert_eq!(
            combined_memory_pressure(Some(MemoryPressure::Warning), total, None),
            MemoryPressure::Warning
        );
        assert_eq!(
            combined_memory_pressure(Some(MemoryPressure::Critical), total, Some(total / 2)),
            MemoryPressure::Critical
        );
    }

    #[test]
    fn remaining_timeout_and_unrelated_events_honor_deadline() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let dl = start + ms(250);
        assert_eq!(remaining_timeout_ms(dl, start), 250);
        assert_eq!(remaining_timeout_ms(dl, start + ms(249)), 1);
        assert_eq!(remaining_timeout_ms(dl, dl - Duration::from_micros(200)), 1);
        assert_eq!(remaining_timeout_ms(dl, dl), 0);
        assert_eq!(remaining_timeout_ms(dl, dl + ms(10)), 0);

        let mut pair = [0i32; 2];
        let kind = libc::SOCK_DGRAM | libc::SOCK_NONBLOCK;
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, pair.as_mut_ptr()) },
            0
        );
        let (rfd, wfd) = unsafe { (OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1])) };
        let mut w = Watcher {
            uevents: Some(rfd),
            profile: None,
            psi: Vec::new(),
            started: start,
        };
        let end = Instant::now() + ms(60);
        let send = |data: &[u8]| unsafe {
            libc::send(wfd.as_raw_fd(), data.as_ptr().cast(), data.len(), 0)
        };
        let usb = b"change@/devices/pci\0SUBSYSTEM=usb\0";
        assert_eq!(send(usb), usb.len() as isize);
        w.wait_for_cycle(end);
        let done = Instant::now();
        assert!(done + ms(5) >= end && done < end + ms(120));

        assert_eq!(send(usb), usb.len() as isize);
        assert!(!w.handle_uevent_revents(libc::POLLERR | libc::POLLIN, Instant::now() + ms(500)));
        assert!(w.uevents.is_some());
        let pwr = b"change@/devices/AC0\0SUBSYSTEM=power_supply\0";
        assert_eq!(send(pwr), pwr.len() as isize);
        assert!(w.wait_until(Instant::now() + ms(500)));
        assert!(w.uevents.is_some());
        assert_eq!(w.next_timeout_ms(), POLLED_WAIT_MS as u64);
        assert!(w.handle_uevent_revents(libc::POLLERR, Instant::now() + ms(500)));
        assert!(w.uevents.is_none());
        assert_eq!(w.next_timeout_ms(), POWER_POLL_WAIT_MS);
        w.psi.push(PsiSource {
            path: std::path::PathBuf::from("/proc/pressure/memory"),
            file: File::open("/dev/null").unwrap(),
            armed: true,
            triggered: false,
            tracker: Default::default(),
        });
        assert_eq!(w.next_timeout_ms(), POWER_POLL_WAIT_MS);
    }

    #[test]
    fn only_low_power_profiles_count() {
        assert!(low_power_profile("low-power\n"));
        assert!(low_power_profile("power-saver"));
        assert!(!low_power_profile("balanced\n"));
        assert!(!low_power_profile(""));
    }

    #[test]
    fn meminfo_reads_total_and_available_bytes() {
        let text = "MemTotal:       16318268 kB\nMemFree:  100 kB\nMemAvailable:    8159134 kB\n";
        assert_eq!(meminfo(text), (16_318_268 * 1024, Some(8_159_134 * 1024)));
        assert_eq!(meminfo("MemTotal: 2048 kB\n"), (2 << 20, None));
        assert_eq!(
            meminfo("MemTotal: lots kB\nMemAvailableX: 1 kB\n"),
            (0, None)
        );
    }

    #[test]
    fn only_power_supply_uevents_wake_the_hub() {
        let message = concat!(
            "change@/devices/LNXSYSTM:00/ACPI0003:00/power_supply/AC\0",
            "ACTION=change\0SUBSYSTEM=power_supply\0POWER_SUPPLY_ONLINE=0\0"
        )
        .as_bytes();
        assert!(is_power_supply_uevent(message));
        assert!(!is_power_supply_uevent(
            b"add@/devices/usb1\0ACTION=add\0SUBSYSTEM=usb\0"
        ));
        assert!(!is_power_supply_uevent(b"SUBSYSTEM=power_supply_extra\0"));
    }

    #[test]
    fn unplugging_draining_and_replugging_notify_the_hub() {
        let root = tempfile::tempdir().expect("tempdir");
        let root = root.path();
        supply(root, "AC", &[("type", "Mains"), ("online", "1")]);
        supply(
            root,
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Charging"),
                ("capacity", "80"),
            ],
        );
        let snapshot = || {
            let (on_battery, battery_level) = power_state(root);
            SystemState {
                on_battery,
                battery_level,
                physical_memory: 8 << 30,
                ..SystemState::default()
            }
        };
        let hub = WatchHub::new(snapshot());
        let hits = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&hits);
        hub.subscribe(Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        let steps: [&[(&str, &str, &str)]; 4] = [
            &[("AC", "online", "0"), ("BAT0", "status", "Discharging")],
            &[("BAT0", "capacity", "20")],
            &[("BAT0", "capacity", "19")],
            &[("AC", "online", "1"), ("BAT0", "status", "Charging")],
        ];
        let mut seen = Vec::new();
        for step in steps {
            for (name, key, value) in step {
                supply(root, name, &[(key, value)]);
            }
            hub.refresh_with(snapshot);
            let state = hub.snapshot();
            seen.push((
                state.on_battery,
                state.low_battery(),
                hits.load(Ordering::Relaxed),
            ));
        }
        assert_eq!(
            seen,
            vec![
                (true, false, 1),
                (true, true, 2),
                (true, true, 2),
                (false, true, 3)
            ]
        );
    }
}
