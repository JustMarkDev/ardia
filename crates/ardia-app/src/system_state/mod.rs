use crate::platform::system_state as platform;

#[cfg(any(windows, test))]
mod windows_values;

pub use platform::*;
#[cfg(any(windows, test))]
pub(crate) use windows_values::{windows_memory_pressure, windows_power_state};

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Once, OnceLock};

use parking_lot::Mutex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryPressure {
    #[default]
    Normal,
    Warning,
    Critical,
}

impl MemoryPressure {
    pub fn from_level(level: i64) -> Self {
        match level {
            2 => MemoryPressure::Warning,
            4 => MemoryPressure::Critical,
            _ => MemoryPressure::Normal,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MemoryPressure::Normal => "normal",
            MemoryPressure::Warning => "warning",
            MemoryPressure::Critical => "critical",
        }
    }

    pub const fn severity(self) -> u8 {
        match self {
            MemoryPressure::Normal => 0,
            MemoryPressure::Warning => 1,
            MemoryPressure::Critical => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SystemState {
    pub on_battery: bool,
    pub battery_level: Option<f64>,
    pub low_power_mode: bool,
    pub memory_pressure: MemoryPressure,
    pub physical_memory: u64,
}

impl SystemState {
    pub(crate) fn low_battery(self) -> bool {
        self.battery_level
            .is_some_and(|level| (level * 100.0).round() <= 20.0)
    }
}

pub const LOW_POWER_TEST_KEY: &str = "lowPowerMode";

pub fn low_power_forced(scratch: bool, test: Option<&str>) -> bool {
    if !platform::CAN_FORCE_LOW_POWER || !scratch {
        return false;
    }
    test.filter(|_| !crate::control_peer::signed_for_distribution())
        .and_then(|text| crate::control_peer::test_value(text, LOW_POWER_TEST_KEY))
        .is_some_and(|value| crate::control_peer::truthy(&value))
}

type Listener = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct WatchHub {
    refresh_lock: Mutex<()>,
    state: Mutex<SystemState>,
    listeners: Mutex<Vec<(u64, Listener)>>,
    next_id: AtomicU64,
    active: AtomicBool,
    started: Once,
}

static WATCH_HUB: OnceLock<WatchHub> = OnceLock::new();

impl WatchHub {
    pub(crate) fn existing() -> Option<&'static Self> {
        WATCH_HUB.get()
    }

    pub(crate) fn snapshot(&self) -> SystemState {
        *self.state.lock()
    }

    pub(crate) fn new(initial: SystemState) -> Self {
        WatchHub {
            refresh_lock: Mutex::new(()),
            state: Mutex::new(initial),
            listeners: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            active: AtomicBool::new(false),
            started: Once::new(),
        }
    }

    fn global() -> &'static Self {
        let hub = WATCH_HUB.get_or_init(|| WatchHub::new(read()));
        hub.start_with(platform::start_notifications, read);
        hub
    }

    fn start_with(&self, register: impl FnOnce() -> bool, reader: impl FnOnce() -> SystemState) {
        self.started.call_once(|| {
            if register() {
                self.refresh_with(reader);
                self.active.store(true, Ordering::Release);
            }
        });
    }

    pub(crate) fn refresh_with(&self, reader: impl FnOnce() -> SystemState) {
        let changed = {
            let _refresh = self.refresh_lock.lock();
            let next = reader();
            let mut guard = self.state.lock();
            let previous = std::mem::replace(&mut *guard, next);
            if previous.memory_pressure != next.memory_pressure {
                ardia_profile::trace::flight::note(
                    ardia_profile::trace::flight::EventKind::MemoryPressure,
                    next.memory_pressure.severity().into(),
                    0,
                );
            }
            previous.on_battery != next.on_battery
                || previous.low_power_mode != next.low_power_mode
                || previous.memory_pressure != next.memory_pressure
                || previous.physical_memory != next.physical_memory
                || previous.low_battery() != next.low_battery()
        };
        if changed {
            self.notify_listeners();
        }
    }

    pub fn refresh_memory_pressure(&self, pressure: MemoryPressure) {
        let changed = {
            let mut guard = self.state.lock();
            let previous = std::mem::replace(&mut guard.memory_pressure, pressure);
            previous != pressure
        };
        if changed {
            self.notify_listeners();
        }
    }

    fn notify_listeners(&self) {
        let targets: Vec<Listener> = self
            .listeners
            .lock()
            .iter()
            .map(|(_, listener)| Arc::clone(listener))
            .collect();
        for listener in targets {
            listener();
        }
    }

    pub(crate) fn subscribe(&self, listener: Listener) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.listeners.lock().push((id, listener));
        id
    }

    fn unsubscribe(&self, id: u64) {
        self.listeners.lock().retain(|(known, _)| *known != id);
    }
}

pub struct WatchGuard {
    id: u64,
}

impl std::fmt::Debug for WatchGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchGuard").field("id", &self.id).finish()
    }
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        if let Some(hub) = WATCH_HUB.get() {
            hub.unsubscribe(self.id);
        }
    }
}

pub fn watch(on_change: Listener) -> WatchGuard {
    let hub = WatchHub::global();
    let id = hub.subscribe(on_change);
    WatchGuard { id }
}

pub fn is_watching() -> bool {
    WATCH_HUB
        .get()
        .is_some_and(|hub| hub.active.load(Ordering::Acquire))
}

pub fn current_for(force_low_power: bool) -> SystemState {
    current_for_hub(WatchHub::existing(), force_low_power)
}

fn current_for_hub(hub: Option<&WatchHub>, force_low_power: bool) -> SystemState {
    let mut state = match hub {
        Some(hub) if hub.active.load(Ordering::Acquire) => hub.snapshot(),
        _ => read(),
    };
    state.low_power_mode |= force_low_power;
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_levels_follow_the_kernel_numbers() {
        assert_eq!(MemoryPressure::from_level(1), MemoryPressure::Normal);
        assert_eq!(MemoryPressure::from_level(2), MemoryPressure::Warning);
        assert_eq!(MemoryPressure::from_level(4), MemoryPressure::Critical);
        assert_eq!(MemoryPressure::from_level(-3), MemoryPressure::Normal);
    }

    #[test]
    fn only_a_scratch_mac_test_instance_can_fake_low_power_mode() {
        let test_build = ardia_platform::OsKind::current().is_mac()
            && !crate::control_peer::signed_for_distribution();
        assert_eq!(low_power_forced(true, Some("lowPowerMode")), test_build);
        assert_eq!(
            low_power_forced(true, Some("appMenu, lowPowerMode=1")),
            test_build
        );
        assert!(!low_power_forced(true, Some("lowPowerMode=0")));
        assert!(!low_power_forced(true, Some("appMenu")));
        assert!(!low_power_forced(true, None));
        assert!(!low_power_forced(false, Some("lowPowerMode")));
    }

    #[test]
    fn watch_hub_notifies_only_on_state_change_and_unsubscribes() {
        let initial = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let hub = WatchHub::new(initial);
        hub.active.store(true, Ordering::Release);
        let hits = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&hits);
        let id = hub.subscribe(Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        hub.refresh_with(|| initial);
        assert_eq!(hits.load(Ordering::Relaxed), 0);
        let on_battery = SystemState {
            on_battery: true,
            battery_level: Some(0.8),
            memory_pressure: MemoryPressure::Warning,
            ..initial
        };
        for snapshot in [initial, on_battery] {
            hub.refresh_with(|| snapshot);
            assert_eq!(
                current_for_hub(Some(&hub), true),
                SystemState {
                    low_power_mode: true,
                    ..snapshot
                }
            );
            assert_eq!(current_for_hub(Some(&hub), false), snapshot);
        }
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        for (level, expected) in [(0.79, 1), (0.20, 2), (0.19, 2), (0.21, 3)] {
            let latest = SystemState {
                battery_level: Some(level),
                ..on_battery
            };
            hub.refresh_with(|| latest);
            assert_eq!(current_for_hub(Some(&hub), false), latest);
            assert_eq!(hits.load(Ordering::Relaxed), expected);
        }
        hub.unsubscribe(id);
        let real_low_power = SystemState {
            low_power_mode: true,
            ..on_battery
        };
        hub.refresh_with(|| real_low_power);
        assert_eq!(current_for_hub(Some(&hub), false), real_low_power);
        assert_eq!(hits.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn concurrent_refresh_never_overwrites_newer_state_with_stale_snapshot() {
        use std::sync::Barrier;
        use std::time::Duration;

        let base = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let hub = Arc::new(WatchHub::new(base));
        hub.active.store(true, Ordering::Release);
        let os_low_power = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(Barrier::new(2));

        let hub1 = Arc::clone(&hub);
        let os1 = Arc::clone(&os_low_power);
        let entered1 = Arc::clone(&entered);
        let t1 = std::thread::spawn(move || {
            hub1.refresh_with(|| {
                let low = os1.load(Ordering::Acquire);
                entered1.wait();
                std::thread::sleep(Duration::from_millis(50));
                SystemState {
                    on_battery: true,
                    low_power_mode: low,
                    ..base
                }
            });
        });

        entered.wait();
        os_low_power.store(true, Ordering::Release);
        let hub2 = Arc::clone(&hub);
        let os2 = Arc::clone(&os_low_power);
        let t2 = std::thread::spawn(move || {
            hub2.refresh_with(|| SystemState {
                on_battery: true,
                low_power_mode: os2.load(Ordering::Acquire),
                ..base
            });
        });

        t1.join().expect("first refresh finishes");
        t2.join().expect("second refresh finishes");
        assert!(
            hub.state.lock().low_power_mode,
            "stale snapshot from earlier refresh must not overwrite newer low_power_mode=true"
        );
    }

    #[test]
    fn startup_refresh_captures_transitions_during_observer_registration() {
        let initial = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let transitioned = SystemState {
            on_battery: true,
            low_power_mode: true,
            ..initial
        };
        let hub = WatchHub::new(initial);
        let os_state = Mutex::new(initial);
        hub.start_with(
            || {
                *os_state.lock() = transitioned;
                true
            },
            || *os_state.lock(),
        );
        assert!(hub.active.load(Ordering::Acquire));
        assert_eq!(*hub.state.lock(), transitioned);
    }

    #[test]
    fn windows_pressure_thresholds_and_low_memory_signal_classify_correctly() {
        let ram = 20u64 << 30;
        assert_eq!(
            windows_memory_pressure(ram, ram / 5, false),
            MemoryPressure::Normal
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 5, true),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 10, false),
            MemoryPressure::Normal
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 10 - 1, false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 20, false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram, ram / 20 - 1, false),
            MemoryPressure::Critical
        );
        let ram_16g = 16u64 << 30;
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g.div_ceil(10), false),
            MemoryPressure::Normal
        );
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g / 10, false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g.div_ceil(20), false),
            MemoryPressure::Warning
        );
        assert_eq!(
            windows_memory_pressure(ram_16g, ram_16g / 20, false),
            MemoryPressure::Critical
        );
        assert_eq!(windows_memory_pressure(0, 0, false), MemoryPressure::Normal);
        assert_eq!(windows_memory_pressure(0, 0, true), MemoryPressure::Warning);
    }

    #[test]
    fn windows_power_state_decodes_battery_and_energy_saver() {
        assert_eq!(windows_power_state(1, 128, 255, 0), (false, None, false));
        assert_eq!(windows_power_state(0, 1, 75, 0), (true, Some(0.75), false));
        assert_eq!(windows_power_state(0, 2, 18, 1), (true, Some(0.18), true));
        assert_eq!(windows_power_state(1, 255, 100, 1), (false, None, true));
        assert_eq!(windows_power_state(0, 1, 101, 0), (true, None, false));
    }

    #[test]
    fn memory_pressure_refresh_updates_pressure_without_touching_power_state() {
        let initial = SystemState {
            on_battery: true,
            battery_level: Some(0.65),
            low_power_mode: true,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 24 << 30,
        };
        let hub = WatchHub::new(initial);
        hub.active.store(true, Ordering::Release);
        let hits = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&hits);
        let _id = hub.subscribe(Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        hub.refresh_memory_pressure(MemoryPressure::Normal);
        assert_eq!(hits.load(Ordering::Relaxed), 0);
        hub.refresh_memory_pressure(MemoryPressure::Warning);
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        assert_eq!(
            hub.snapshot(),
            SystemState {
                memory_pressure: MemoryPressure::Warning,
                ..initial
            }
        );
        hub.refresh_memory_pressure(MemoryPressure::Critical);
        assert_eq!(hits.load(Ordering::Relaxed), 2);
        assert_eq!(hub.snapshot().memory_pressure, MemoryPressure::Critical);
        assert_eq!(hub.snapshot().battery_level, Some(0.65));
    }
}
