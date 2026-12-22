use std::collections::HashMap;
use std::time::{Duration, Instant};

const APART: Duration = Duration::from_millis(250);
const FIRST_REST: Duration = Duration::from_secs(30);
const LONGEST_REST: Duration = Duration::from_secs(300);
const MOST_HOSTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Now,
    At(Instant),
    Resting,
}

#[derive(Clone, Copy, Debug, Default)]
struct Host {
    next: Option<Instant>,
    rest_ends: Option<Instant>,
    refusals: u32,
}

impl Host {
    fn resting(&self, now: Instant) -> bool {
        self.rest_ends.is_some_and(|ends| now < ends)
    }
}

#[derive(Debug, Default)]
pub struct SuggestPacer {
    hosts: HashMap<String, Host>,
}

#[must_use]
pub const fn refused(status: u64) -> bool {
    matches!(status, 403 | 429)
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

impl SuggestPacer {
    #[must_use]
    pub fn resting(&self, url: &str, now: Instant) -> bool {
        self.hosts
            .get(&host_of(url))
            .is_some_and(|host| host.resting(now))
    }

    pub fn turn(&mut self, url: &str, now: Instant) -> Turn {
        let host = self.host(url, now);
        if host.resting(now) {
            return Turn::Resting;
        }
        if let Some(next) = host.next.filter(|next| now < *next) {
            return Turn::At(next);
        }
        host.next = Some(now + APART);
        Turn::Now
    }

    pub fn answered(&mut self, url: &str, status: u64, now: Instant) {
        let host = self.host(url, now);
        if host.resting(now) {
            return;
        }
        if refused(status) {
            let rest = FIRST_REST * 2_u32.saturating_pow(host.refusals.min(4));
            host.rest_ends = Some(now + rest.min(LONGEST_REST));
            host.refusals = host.refusals.saturating_add(1);
        } else if status == 200 {
            host.rest_ends = None;
            host.refusals = 0;
        }
    }

    fn host(&mut self, url: &str, now: Instant) -> &mut Host {
        let name = host_of(url);
        if self.hosts.len() >= MOST_HOSTS && !self.hosts.contains_key(&name) {
            self.hosts
                .retain(|_, host| host.resting(now) || host.next.is_some_and(|next| now < next));
        }
        self.hosts.entry(name).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://suggest.example/?q=a";

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Ask,
        Answer(u64),
        Wait(Duration),
    }

    const STEPS: [Step; 8] = [
        Step::Ask,
        Step::Answer(200),
        Step::Answer(429),
        Step::Answer(500),
        Step::Wait(Duration::from_millis(249)),
        Step::Wait(Duration::from_millis(1)),
        Step::Wait(FIRST_REST),
        Step::Wait(LONGEST_REST),
    ];

    #[test]
    fn every_order_of_asks_answers_and_waits_keeps_the_gap_and_the_rest() {
        let start = Instant::now();
        for run in 0..STEPS.len().pow(6) {
            let mut pacer = SuggestPacer::default();
            let mut now = start;
            let mut last_sent: Option<Instant> = None;
            let mut rest: Option<(Instant, Duration)> = None;
            let mut code = run;
            for _ in 0..6 {
                let step = STEPS[code % STEPS.len()];
                code /= STEPS.len();
                match step {
                    Step::Wait(by) => now += by,
                    Step::Answer(status) => {
                        let resting = rest.is_some_and(|(ends, _)| now < ends);
                        pacer.answered(URL, status, now);
                        if !resting && status == 429 {
                            let length =
                                rest.map_or(FIRST_REST, |(_, last)| (last * 2).min(LONGEST_REST));
                            rest = Some((now + length, length));
                        } else if !resting && status == 200 {
                            rest = None;
                        }
                    }
                    Step::Ask => {
                        let expected = if rest.is_some_and(|(ends, _)| now < ends) {
                            Turn::Resting
                        } else {
                            match last_sent.map(|sent| sent + APART) {
                                Some(due) if now < due => Turn::At(due),
                                _ => Turn::Now,
                            }
                        };
                        let turn = pacer.turn(URL, now);
                        assert_eq!(turn, expected, "run {run}");
                        if turn == Turn::Now {
                            last_sent = Some(now);
                        }
                    }
                }
                assert_eq!(
                    pacer.resting(URL, now),
                    rest.is_some_and(|(ends, _)| now < ends),
                    "run {run}"
                );
            }
        }
    }

    #[test]
    fn a_rest_doubles_up_to_five_minutes_and_an_answer_resets_it() {
        let mut pacer = SuggestPacer::default();
        let mut now = Instant::now();
        for seconds in [30, 60, 120, 240, 300, 300, 300] {
            pacer.answered(URL, 403, now);
            now += Duration::from_secs(seconds) - Duration::from_millis(1);
            assert_eq!(pacer.turn(URL, now), Turn::Resting, "{seconds}");
            now += Duration::from_millis(1);
            assert_eq!(pacer.turn(URL, now), Turn::Now, "{seconds}");
        }
        pacer.answered(URL, 200, now);
        pacer.answered(URL, 429, now);
        assert!(!pacer.resting(URL, now + FIRST_REST));
    }

    #[test]
    fn old_hosts_are_forgotten_and_a_resting_one_is_kept() {
        let mut pacer = SuggestPacer::default();
        let start = Instant::now();
        pacer.answered(URL, 429, start);
        for index in 0..1_000_u32 {
            let now = start + APART * (index % 100);
            pacer.turn(&format!("https://{index}.example/"), now);
            assert!(pacer.hosts.len() <= MOST_HOSTS + 1);
        }
        assert!(pacer.resting(URL, start));
    }
}
