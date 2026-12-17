use super::MemoryPressure;

pub(crate) fn windows_memory_pressure(
    total_phys: u64,
    avail_phys: u64,
    low_memory_signaled: bool,
) -> MemoryPressure {
    if total_phys == 0 {
        return if low_memory_signaled {
            MemoryPressure::Warning
        } else {
            MemoryPressure::Normal
        };
    }
    let total = u128::from(total_phys);
    let avail = u128::from(avail_phys);
    if avail.saturating_mul(20) < total {
        MemoryPressure::Critical
    } else if avail.saturating_mul(10) < total || low_memory_signaled {
        MemoryPressure::Warning
    } else {
        MemoryPressure::Normal
    }
}

pub(crate) fn windows_power_state(
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
) -> (bool, Option<f64>, bool) {
    let on_battery = ac_line_status == 0;
    let has_battery =
        (battery_flag & 128) == 0 && battery_flag != 255 && battery_life_percent <= 100;
    let battery_level = has_battery.then(|| f64::from(battery_life_percent) / 100.0);
    let low_power_mode = (system_status_flag & 1) != 0;
    (on_battery, battery_level, low_power_mode)
}
