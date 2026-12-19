use super::ScrollPhase;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Owner {
    #[default]
    Gpui,
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Gpui,
    Page { hit_page: bool },
}

impl Owner {
    pub fn takes(&mut self, source: Source, phase: ScrollPhase) -> bool {
        if phase == ScrollPhase::MayBegin {
            *self = Owner::Gpui;
            return matches!(source, Source::Page { .. });
        }
        if phase == ScrollPhase::Began
            && let Source::Page { hit_page } = source
        {
            *self = if hit_page { Owner::Page } else { Owner::Gpui };
        }
        let takes = match source {
            Source::Gpui => *self == Owner::Gpui,
            Source::Page { .. } => *self == Owner::Page,
        };
        if takes
            && matches!(source, Source::Page { .. })
            && matches!(phase, ScrollPhase::Ended | ScrollPhase::Cancelled)
        {
            *self = Owner::Gpui;
        }
        takes
    }
}

#[cfg(any(test, kani))]
fn check(events: [u8; 5]) {
    let mut owner = Owner::default();
    for event in events {
        let hit_page = event == 1;
        let phase = match event {
            0 | 1 => ScrollPhase::Began,
            2 => ScrollPhase::MayBegin,
            3 => ScrollPhase::Cancelled,
            4 => ScrollPhase::Ended,
            _ => ScrollPhase::Changed,
        };
        let before = owner;
        let took = owner.takes(Source::Page { hit_page }, phase);
        if phase == ScrollPhase::Began {
            assert_eq!(took, hit_page);
            assert_eq!(owner.takes(Source::Gpui, phase), !hit_page);
        } else if phase == ScrollPhase::MayBegin {
            assert!(took);
            assert!(!owner.takes(Source::Gpui, phase));
            assert_eq!(owner, Owner::Gpui);
        } else if phase == ScrollPhase::Changed {
            assert_eq!(took, before == Owner::Page);
            assert_eq!(owner, before);
        } else {
            assert_eq!(owner, Owner::Gpui);
        }
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn monitor_ownership() {
    check(kani::any());
}

#[test]
fn every_monitor_sequence() {
    for mut code in 0..6usize.pow(5) {
        check(std::array::from_fn(|_| {
            let event = (code % 6) as u8;
            code /= 6;
            event
        }));
    }
}
