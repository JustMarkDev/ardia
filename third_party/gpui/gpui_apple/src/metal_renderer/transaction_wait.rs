use std::time::Duration;

#[allow(missing_docs)]
pub fn is_standard_refresh_interval(interval: f64) -> bool {
    interval.is_finite() && interval >= 1.0 / 60.5
}

pub(super) fn budget(
    deferred: bool,
    chrome: bool,
    refresh_interval: f64,
    wait_override: Option<Duration>,
) -> Duration {
    if let Some(wait) = wait_override {
        return wait;
    }
    if !deferred {
        Duration::from_millis(50)
    } else if !is_standard_refresh_interval(refresh_interval) {
        Duration::from_millis(2)
    } else if chrome {
        Duration::ZERO
    } else {
        Duration::from_millis(8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_standard_refresh_chrome_defers_completion_without_waiting() {
        for (interval, standard) in [
            (1. / 30., true),
            (1. / 59.94, true),
            (1. / 60., true),
            (1. / 60.5, true),
            (1. / 60.51, false),
            (1. / 120., false),
            (0., false),
            (-1., false),
            (f64::NAN, false),
            (f64::INFINITY, false),
        ] {
            for deferred in [false, true] {
                for chrome in [false, true] {
                    let expected = match (deferred, chrome, standard) {
                        (false, _, _) => 50,
                        (true, _, false) => 2,
                        (true, false, true) => 8,
                        (true, true, true) => 0,
                    };
                    for wait in [None, Some(Duration::ZERO), Some(Duration::from_millis(7))] {
                        assert_eq!(
                            budget(deferred, chrome, interval, wait),
                            wait.unwrap_or(Duration::from_millis(expected))
                        );
                    }
                }
            }
        }
    }
}
