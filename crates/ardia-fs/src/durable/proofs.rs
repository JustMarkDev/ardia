use super::model::{Chance, Disk, Op, Saves};
use super::plan::{self, Health, Source, Step, choose};

struct AnyChance;

impl Chance for AnyChance {
    fn pick(&mut self) -> bool {
        kani::any()
    }
}

fn crash_rounds(plan: &[Step], keeps_backup: bool) {
    let mut disk = Disk::default();
    for version in 1..=3u8 {
        let steps: usize = kani::any();
        kani::assume(steps <= plan.len() + 1);
        disk.write(plan, version, steps.min(plan.len()));
        if steps <= plan.len() {
            disk.crash(&mut AnyChance);
        }
        assert!(disk.check(keeps_backup).is_ok());
    }
}

#[kani::proof]
#[kani::unwind(8)]
fn a_crash_at_any_step_keeps_the_newest_or_previous_snapshot() {
    crash_rounds(plan::KEEPING_BACKUP, true);
}

#[kani::proof]
#[kani::unwind(8)]
fn a_crash_at_any_step_of_a_plain_replace_keeps_the_newest_snapshot() {
    crash_rounds(plan::PLAIN, false);
}

#[kani::proof]
fn recovery_reads_the_backup_only_for_a_broken_primary() {
    let pick = |n: u8| match n % 3 {
        0 => Health::Missing,
        1 => Health::Invalid,
        _ => Health::Valid,
    };
    let primary = pick(kani::any());
    let backup = pick(kani::any());
    let source = choose(primary, backup);
    assert_eq!(source == Source::Primary, primary == Health::Valid);
    assert_eq!(
        source == Source::Backup,
        primary == Health::Invalid && backup == Health::Valid
    );
}

#[kani::proof]
#[kani::unwind(10)]
fn coalesced_saves_never_write_an_older_snapshot_over_a_newer_one() {
    let mut saves = Saves::default();
    for _ in 0..8 {
        let op = match kani::any::<u8>() % 3 {
            0 => Op::Submit,
            1 => Op::Take(usize::from(kani::any::<bool>())),
            _ => Op::Finish(usize::from(kani::any::<bool>()), kani::any()),
        };
        assert!(saves.step(op).is_ok());
        assert!(saves.check_settled().is_ok());
    }
}
