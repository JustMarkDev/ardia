pub const MIN_WORK_WINDOW_MS: i64 = 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessWork {
    pub cpu_us: u64,
    pub wakeups: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkSample {
    pub at: i64,
    pub work: ProcessWork,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkShare {
    pub cpu_tenths_pct: u64,
    pub wakeups_tenths_per_s: Option<u64>,
}

fn rounded_tenths(amount: u64, scale: u128, elapsed_ms: u64) -> Option<u64> {
    let elapsed_ms = u128::from(elapsed_ms);
    let tenths = (u128::from(amount) * scale + elapsed_ms / 2) / elapsed_ms;
    u64::try_from(tenths).ok()
}

pub fn work_share(before: WorkSample, after: WorkSample) -> Option<WorkShare> {
    let elapsed_ms = u64::try_from(after.at.checked_sub(before.at)?).ok()?;
    if elapsed_ms < MIN_WORK_WINDOW_MS as u64 {
        return None;
    }
    let cpu_us = after.work.cpu_us.checked_sub(before.work.cpu_us)?;
    let wakeups = match (before.work.wakeups, after.work.wakeups) {
        (Some(before), Some(after)) => after.checked_sub(before),
        _ => None,
    };
    Some(WorkShare {
        cpu_tenths_pct: rounded_tenths(cpu_us, 1, elapsed_ms)?,
        wakeups_tenths_per_s: wakeups.and_then(|n| rounded_tenths(n, 10_000, elapsed_ms)),
    })
}

#[cfg(any(test, kani))]
pub(crate) fn check_work_share(before: WorkSample, after: WorkSample) {
    let share = work_share(before, after);
    let window = after.at.checked_sub(before.at);
    let counted =
        window.is_some_and(|w| w >= MIN_WORK_WINDOW_MS) && after.work.cpu_us >= before.work.cpu_us;
    assert_eq!(share.is_some(), counted);
    let Some(share) = share else {
        return;
    };
    let elapsed_ms = window.unwrap_or_default() as u64;
    let cpu_us = after.work.cpu_us - before.work.cpu_us;
    assert!(
        u128::from(share.cpu_tenths_pct) * u128::from(elapsed_ms)
            <= u128::from(cpu_us) + u128::from(elapsed_ms)
    );
    assert!(u128::from(cpu_us) < (u128::from(share.cpu_tenths_pct) + 1) * u128::from(elapsed_ms));
    let wakeups_known = matches!(
        (before.work.wakeups, after.work.wakeups),
        (Some(b), Some(a)) if a >= b
    );
    assert_eq!(share.wakeups_tenths_per_s.is_some(), wakeups_known);
}

#[cfg(kani)]
fn any_work() -> ProcessWork {
    let wakeups: Option<u32> = kani::any();
    ProcessWork {
        cpu_us: u64::from(kani::any::<u32>()),
        wakeups: wakeups.map(u64::from),
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(8)]
fn cpu_share_is_counted_only_over_a_full_window_and_rounds_to_the_nearest_tenth() {
    let started: i64 = kani::any();
    let before = WorkSample {
        at: started,
        work: any_work(),
    };
    for window in [
        i64::MIN,
        -1,
        0,
        MIN_WORK_WINDOW_MS - 1,
        MIN_WORK_WINDOW_MS,
        3_600_000,
    ] {
        let after = WorkSample {
            at: started.wrapping_add(window),
            work: any_work(),
        };
        check_work_share(before, after);
    }
}
