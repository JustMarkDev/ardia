use super::drawable_budget::PRESENT_RETRIES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Landing {
    Ignore,
    Serve,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FetchService {
    armed: bool,
    unserved: u32,
}

impl FetchService {
    pub(super) fn arm(&mut self) {
        if self.unserved < PRESENT_RETRIES {
            self.armed = true;
        }
    }

    pub(super) fn landed(&mut self, owed: bool, can_see: bool) -> Landing {
        if !self.armed {
            return Landing::Ignore;
        }
        if !owed {
            self.armed = false;
            return Landing::Ignore;
        }
        if !can_see {
            return Landing::Ignore;
        }
        self.armed = false;
        self.unserved += 1;
        Landing::Serve
    }

    pub(super) fn presented(&mut self) {
        self.armed = false;
        self.unserved = 0;
    }

    pub(super) fn shown(&mut self) {
        self.unserved = 0;
    }

    pub(super) fn is_armed(&self) -> bool {
        self.armed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landed_fetch_serves_one_frame_while_one_is_owed_and_can_be_seen() {
        let mut service = FetchService::default();
        assert_eq!(service.landed(true, true), Landing::Ignore, "nothing armed");
        service.arm();
        assert_eq!(
            service.landed(true, false),
            Landing::Ignore,
            "nobody can see it"
        );
        assert!(service.is_armed(), "kept for when it can be seen");
        assert_eq!(service.landed(true, true), Landing::Serve);
        assert_eq!(
            service.landed(true, true),
            Landing::Ignore,
            "one frame per landing"
        );
        service.arm();
        assert_eq!(service.landed(false, true), Landing::Ignore);
        assert!(!service.is_armed(), "nothing owed disarms it");
    }

    #[test]
    fn frames_that_keep_failing_stop_after_the_retry_budget_until_it_is_shown_or_presents() {
        let mut service = FetchService::default();
        for _ in 0..PRESENT_RETRIES {
            service.arm();
            assert_eq!(service.landed(true, true), Landing::Serve);
        }
        service.arm();
        assert!(!service.is_armed(), "backs off after the budget");
        service.shown();
        service.arm();
        assert!(service.is_armed());
        assert_eq!(service.landed(true, true), Landing::Serve);
        service.presented();
        for _ in 0..PRESENT_RETRIES {
            service.arm();
            assert_eq!(service.landed(true, true), Landing::Serve);
        }
    }
}
