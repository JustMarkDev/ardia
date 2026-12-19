mod grant;

use std::time::{Duration, Instant};

use parking_lot::Mutex;

#[cfg_attr(target_os = "macos", path = "owner_check/macos.rs")]
#[cfg_attr(windows, path = "owner_check/windows.rs")]
mod platform;

pub const VALIDITY: Duration = Duration::from_secs(60);
pub const REASON: &str = "show your sync recovery phrase";

static GRANT: Mutex<grant::Grant<Instant>> = Mutex::new(grant::Grant::new());

pub fn revoke() {
    GRANT.lock().revoke();
}

pub fn test_grant(test: Option<&str>) -> bool {
    test.is_some_and(|value| {
        value
            .split([',', ';', ' '])
            .any(|part| part.trim() == "reauth=granted")
    })
}

pub fn background() -> bool {
    std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
}

pub fn confirm(reason: &str) -> bool {
    confirm_with_evaluator(reason, platform::evaluate)
}

pub fn confirm_with_evaluator(reason: &str, evaluator: impl FnOnce(&str) -> bool) -> bool {
    confirm_with(
        reason,
        background(),
        std::env::var("ARDIA_TEST").ok().as_deref(),
        evaluator,
    )
}

pub fn confirm_with(
    reason: &str,
    background: bool,
    test: Option<&str>,
    evaluate: impl FnOnce(&str) -> bool,
) -> bool {
    let generation = {
        let grant = GRANT.lock();
        if grant.at.is_some_and(|at| at.elapsed() < VALIDITY) {
            return true;
        }
        grant.generation
    };
    let granted = if background {
        let granted = test_grant(test);
        log::info!(
            "[sync] device owner check ({reason}) in a hidden test instance, no prompt: {}",
            if granted { "granted" } else { "denied" }
        );
        granted
    } else {
        evaluate(reason)
    };
    GRANT.lock().finish(generation, granted, Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never(_: &str) -> bool {
        panic!("a hidden instance never prompts")
    }

    fn yes(_: &str) -> bool {
        true
    }

    #[test]
    fn hidden_instances_grant_only_when_the_test_says_so_and_grants_last_a_minute() {
        revoke();
        assert!(!confirm_with(REASON, true, None, never));
        assert!(!confirm_with(REASON, true, Some("reauth=denied"), never));
        assert!(confirm_with(
            REASON,
            true,
            Some("loginsTimeout=1,reauth=granted"),
            never
        ));
        assert!(confirm_with(REASON, false, None, never));
        revoke();
        assert!(!confirm_with(REASON, false, None, |_| {
            revoke();
            true
        }));
        assert!(!confirm_with(REASON, true, None, never));
        assert!(confirm_with(REASON, false, None, yes));
        revoke();
    }
}
