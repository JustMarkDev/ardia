use super::*;

fn any_id() -> u8 {
    let id: u8 = kani::any();
    kani::assume(id < 3);
    id
}

fn any_tether() -> Option<u64> {
    if kani::any() {
        Some(kani::any::<u8>() as u64 % 2)
    } else {
        None
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn fork_refusal_matches_the_eligibility_rule() {
    let window = WindowKind::ALL[kani::any::<u8>() as usize % WindowKind::ALL.len()];
    let source = ForkSource {
        window,
        private: kani::any(),
        peek: kani::any(),
        has_page: kani::any(),
    };
    let refusal = source.refusal();
    if source.private || window == WindowKind::Incognito {
        assert!(refusal == Some(ForkRefusal::Private));
    }
    if source.peek {
        assert!(refusal.is_some());
    }
    if refusal.is_none() {
        assert!(matches!(window, WindowKind::Main | WindowKind::LittleArdia));
        assert!(source.has_page && !source.peek);
    }
}

fn one_fork() -> ForkLedger<u8, u8> {
    let mut ledger = ForkLedger::default();
    let copy = any_id();
    let source = any_id();
    kani::assume(copy != source);
    ledger.forks.push(Fork {
        copy,
        source: Some(source),
        owner: kani::any::<u8>() % 2,
        tether: any_tether(),
    });
    ledger
}

#[kani::proof]
#[kani::unwind(3)]
fn a_tab_never_recorded_as_a_clone_is_never_closable_or_released() {
    let mut ledger = one_fork();
    let user = any_id();
    kani::assume(!ledger.is_clone(&user));
    let owner: u8 = kani::any::<u8>() % 2;
    assert!(ledger.verdict(&user, &owner) == CloseVerdict::NotAClone);
    let released = ledger.tethered_to(kani::any::<u8>() as u64 % 2);
    assert!(!released.contains(&user));
    ledger.retain_open(|tab| !released.contains(tab));
    assert!(ledger.verdict(&user, &owner) == CloseVerdict::NotAClone);
}

#[kani::proof]
#[kani::unwind(3)]
fn releasing_a_connection_leaves_none_of_its_clones() {
    let mut ledger = one_fork();
    let connection = kani::any::<u8>() as u64 % 2;
    let tethered = ledger.forks[0].tether == Some(connection);
    let released = ledger.tethered_to(connection);
    assert!(released.len() == usize::from(tethered));
    assert!(ledger.len() == 1);
    ledger.retain_open(|tab| !released.contains(tab));
    assert!(ledger.len() == usize::from(!tethered));
}

#[kani::proof]
#[kani::unwind(3)]
fn recording_refuses_a_clone_of_itself_or_a_known_tab() {
    let mut ledger = one_fork();
    let copy = any_id();
    let source = any_id();
    let known = ledger.forks[0].copy == copy || ledger.forks[0].source == Some(copy);
    let recorded = ledger.record(copy, source, 0, None);
    assert!(recorded == (copy != source && !known));
}

#[kani::proof]
#[kani::unwind(3)]
fn closing_a_source_unlinks_it_and_closing_a_clone_forgets_it() {
    let mut ledger = one_fork();
    let closed = any_id();
    let was_clone = ledger.is_clone(&closed);
    ledger.forget(&closed);
    assert!(!ledger.is_clone(&closed));
    assert!(ledger.len() == usize::from(!was_clone));
    if let Some(f) = ledger.forks.first() {
        assert!(f.source != Some(closed));
    }
}
