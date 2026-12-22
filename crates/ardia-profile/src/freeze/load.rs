use super::cause::WaitKind;

pub const MIN_WINDOW_NS: u64 = 50_000_000;
const MOSTLY_OFF_CPU_PCT: u64 = 25;
const MACHINE_FULL_PCT: u64 = 85;
const MANY_PAGE_INS: u64 = 64;
pub const MAX_PAGE_INS: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub main_cpu_ns: Option<u64>,
    pub machine: Option<Machine>,
    pub page_ins: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    pub busy: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Load {
    pub main_cpu_pct: Option<u64>,
    pub machine_cpu_pct: Option<u64>,
    pub page_ins: Option<u64>,
}

fn percent(part: u64, whole: u64) -> Option<u64> {
    (whole > 0).then(|| (part.min(whole) as u128 * 100 / whole as u128) as u64)
}

impl Load {
    pub fn between(from: &Reading, to: &Reading, window_ns: u64) -> Load {
        if window_ns < MIN_WINDOW_NS {
            return Load::default();
        }
        let main_cpu_pct = from
            .main_cpu_ns
            .zip(to.main_cpu_ns)
            .and_then(|(from, to)| percent(to.saturating_sub(from), window_ns));
        let machine_cpu_pct = from.machine.zip(to.machine).and_then(|(from, to)| {
            percent(
                to.busy.saturating_sub(from.busy),
                to.total.saturating_sub(from.total),
            )
        });
        let page_ins = from
            .page_ins
            .zip(to.page_ins)
            .map(|(from, to)| to.saturating_sub(from).min(MAX_PAGE_INS));
        Load {
            main_cpu_pct,
            machine_cpu_pct,
            page_ins,
        }
    }

    pub fn settle(&self, wait: WaitKind) -> WaitKind {
        let off_cpu = self
            .main_cpu_pct
            .is_some_and(|share| share < MOSTLY_OFF_CPU_PCT);
        if wait != WaitKind::Cpu || !off_cpu {
            return wait;
        }
        if self.page_ins.is_some_and(|count| count >= MANY_PAGE_INS) {
            WaitKind::PageIn
        } else if self
            .machine_cpu_pct
            .is_some_and(|share| share >= MACHINE_FULL_PCT)
        {
            WaitKind::Starved
        } else {
            wait
        }
    }
}

#[cfg(any(test, kani))]
fn check_load(from: Reading, to: Reading, window_ns: u64) {
    let load = Load::between(&from, &to, window_ns);
    assert!(load.main_cpu_pct.is_none_or(|share| share <= 100));
    assert!(load.machine_cpu_pct.is_none_or(|share| share <= 100));
    assert!(load.page_ins.is_none_or(|count| count <= MAX_PAGE_INS));
    assert!(window_ns >= MIN_WINDOW_NS || load == Load::default());
}

#[cfg(kani)]
mod proofs {
    use super::*;

    fn reading() -> Reading {
        Reading {
            main_cpu_ns: kani::any(),
            machine: kani::any::<bool>().then(|| Machine {
                busy: kani::any(),
                total: kani::any(),
            }),
            page_ins: kani::any(),
        }
    }

    #[kani::proof]
    fn a_load_stays_in_bounds_for_any_two_readings() {
        check_load(reading(), reading(), kani::any());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(cpu: u64, busy: u64, total: u64, page_ins: u64) -> Reading {
        Reading {
            main_cpu_ns: Some(cpu),
            machine: Some(Machine { busy, total }),
            page_ins: Some(page_ins),
        }
    }

    #[test]
    fn every_edge_keeps_a_load_in_bounds() {
        let edges = [
            0,
            1,
            99,
            MIN_WINDOW_NS - 1,
            MIN_WINDOW_NS,
            u64::MAX - 1,
            u64::MAX,
        ];
        for a in edges {
            for b in edges {
                for window in edges {
                    check_load(reading(a, a, b, a), reading(b, b, a, b), window);
                    check_load(Reading::default(), reading(a, b, b, a), window);
                }
            }
        }
    }

    #[test]
    fn shares_come_from_the_window_between_two_readings() {
        let load = Load::between(
            &reading(10_000_000, 100, 1_000, 5),
            &reading(60_000_000, 190, 1_100, 12),
            100_000_000,
        );
        assert_eq!(
            load,
            Load {
                main_cpu_pct: Some(50),
                machine_cpu_pct: Some(90),
                page_ins: Some(7),
            }
        );
    }

    #[test]
    fn only_an_off_cpu_thread_with_no_known_wait_is_paging_or_starved() {
        let load = |main, machine, page_ins| Load {
            main_cpu_pct: Some(main),
            machine_cpu_pct: Some(machine),
            page_ins: Some(page_ins),
        };
        assert_eq!(load(5, 20, 64).settle(WaitKind::Cpu), WaitKind::PageIn);
        assert_eq!(load(5, 95, 0).settle(WaitKind::Cpu), WaitKind::Starved);
        assert_eq!(load(5, 20, 0).settle(WaitKind::Cpu), WaitKind::Cpu);
        assert_eq!(load(90, 95, 900).settle(WaitKind::Cpu), WaitKind::Cpu);
        assert_eq!(load(5, 95, 900).settle(WaitKind::Lock), WaitKind::Lock);
        assert_eq!(Load::default().settle(WaitKind::Cpu), WaitKind::Cpu);
    }
}
