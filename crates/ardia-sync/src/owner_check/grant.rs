pub struct Grant<T> {
    pub at: Option<T>,
    pub generation: u64,
}

impl<T> Grant<T> {
    pub const fn new() -> Self {
        Self {
            at: None,
            generation: 0,
        }
    }

    pub fn revoke(&mut self) {
        self.at = None;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn finish(&mut self, generation: u64, granted: bool, now: T) -> bool {
        let granted = granted && self.generation == generation;
        if granted {
            self.at = Some(now);
        }
        granted
    }
}

#[cfg(kani)]
#[kani::proof]
fn only_current_requests_can_grant() {
    let mut grant = Grant::new();
    let generation = grant.generation;
    let revoked = kani::any::<bool>();
    if revoked {
        grant.revoke();
    }
    let granted = kani::any::<bool>();
    let now = 0;
    assert_eq!(grant.finish(generation, granted, now), granted && !revoked);
    assert_eq!(grant.at.is_some(), granted && !revoked);
}

#[test]
fn stale_results_leave_newer_grants_alone() {
    for revoked in [true, false] {
        for granted in [true, false] {
            for newer in [true, false] {
                let mut grant = Grant::new();
                let request = grant.generation;
                if revoked {
                    grant.revoke();
                }
                if newer {
                    assert!(grant.finish(grant.generation, true, 1));
                }
                let valid = granted && !revoked;
                assert_eq!(grant.finish(request, granted, 2), valid);
                assert_eq!(grant.at, if valid { Some(2) } else { newer.then_some(1) });
            }
        }
    }
}
