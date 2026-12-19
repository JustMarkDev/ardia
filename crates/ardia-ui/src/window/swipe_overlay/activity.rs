#[derive(Clone, Copy, Debug, Default)]
pub(super) enum Activity {
    #[default]
    Inactive,
    Tracking,
}

impl Activity {
    pub(super) fn tracking(self) -> bool {
        matches!(self, Self::Tracking)
    }

    pub(super) fn list_open(self, has_rows: bool) -> bool {
        self.tracking() && has_rows
    }

    pub(super) fn dismiss(&mut self, has_rows: bool) -> Option<bool> {
        let was_open = self.list_open(has_rows);
        *self = Self::Inactive;
        was_open.then_some(false)
    }
}

#[cfg(any(test, kani))]
fn check(events: [u8; 4]) {
    let mut activity = Activity::default();
    let mut rows = false;
    let mut open = false;
    for event in events {
        match event {
            0 => {
                activity = Activity::Tracking;
                rows = false;
                open = false;
            }
            1 if activity.tracking() => {
                rows = true;
                open = true;
            }
            2 => {
                rows = false;
                open = false;
            }
            _ => {
                let closed = activity.dismiss(rows);
                assert_eq!(closed, open.then_some(false));
                open = false;
            }
        }
        assert_eq!(activity.list_open(rows), open);
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn list_dismissal() {
    check(kani::any());
}

#[test]
fn all_list_sequences() {
    for mut code in 0..256 {
        check(std::array::from_fn(|_| {
            let event = (code % 4) as u8;
            code /= 4;
            event
        }));
    }
}
