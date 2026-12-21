use crate::Millis;
use std::sync::Arc;
use vstd::prelude::*;

pub type Hlc = String;

const WALL_DIGITS: usize = 9;
const COUNTER_DIGITS: usize = 4;
const OLDEST_COUNTER_DIGITS: usize = 12;
pub const MOST_CLOCK_LEAD: Millis = 30 * 86_400_000;

fn base36(mut n: u64) -> String {
    if n == 0 {
        return "0".to_owned();
    }
    let mut digits = Vec::new();
    while n > 0 {
        let d = (n % 36) as u8;
        digits.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        n /= 36;
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

fn parse36(text: &str) -> u64 {
    let mut n: u64 = 0;
    for c in text.chars() {
        let Some(d) = c.to_digit(36) else { break };
        n = n.saturating_mul(36).saturating_add(u64::from(d));
    }
    n
}

pub fn format_hlc(wall: Millis, counter: u64, device: &str) -> Hlc {
    format!(
        "{:0>w$}.{:0>c$}.{device}",
        base36(wall.clamp(0, WALL_MAX as Millis) as u64),
        base36(counter.min(COUNTER_MAX)),
        w = WALL_DIGITS,
        c = COUNTER_DIGITS
    )
}

fn digits(text: &str, lengths: std::ops::RangeInclusive<usize>) -> Option<u64> {
    (lengths.contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()))
    .then(|| parse36(text))
}

#[cfg(kani)]
pub fn counter_for_proof(text: &str) -> Option<u64> {
    digits(text, COUNTER_DIGITS..=OLDEST_COUNTER_DIGITS)
}

fn parse_hlc(h: &str) -> Option<(u64, u64)> {
    let mut parts = h.splitn(3, '.');
    let wall = digits(parts.next()?, WALL_DIGITS..=WALL_DIGITS)?;
    let counter = digits(parts.next()?, COUNTER_DIGITS..=OLDEST_COUNTER_DIGITS)?;
    parts.next()?;
    Some((wall, counter))
}

pub fn is_hlc(h: &str) -> bool {
    parse_hlc(h).is_some()
}

pub fn hlc_wall(h: &str) -> Millis {
    let end = h
        .char_indices()
        .nth(WALL_DIGITS)
        .map_or(h.len(), |(i, _)| i);
    parse36(&h[..end]) as Millis
}

pub type NowSource = Arc<dyn Fn() -> Millis + Send + Sync>;

#[derive(Clone)]
pub struct Clock {
    wall: u64,
    counter: u64,
    device: String,
    now: NowSource,
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clock")
            .field("wall", &self.wall)
            .field("counter", &self.counter)
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

verus! {

const WALL_MAX: u64 = 101_559_956_668_415;
const COUNTER_MAX: u64 = 1_679_615;

spec fn stamp_precedes(earlier: (u64, u64), later: (u64, u64)) -> bool {
    earlier.0 < later.0 || (earlier.0 == later.0 && earlier.1 < later.1)
}

spec fn stamp_fits(stamp: (u64, u64)) -> bool {
    stamp.0 <= WALL_MAX && stamp.1 <= COUNTER_MAX
}

spec fn last_stamp() -> (u64, u64) {
    (WALL_MAX, COUNTER_MAX)
}

spec fn wall_at(now: i64) -> u64 {
    if now < 0 {
        0
    } else if now > WALL_MAX as i64 {
        WALL_MAX
    } else {
        now as u64
    }
}

proof fn lemma_stamps_are_totally_ordered(a: (u64, u64), b: (u64, u64), c: (u64, u64))
    ensures
        !stamp_precedes(a, a),
        stamp_precedes(a, b) ==> !stamp_precedes(b, a),
        stamp_precedes(a, b) && stamp_precedes(b, c) ==> stamp_precedes(a, c),
        stamp_precedes(a, b) || a == b || stamp_precedes(b, a),
{
}

proof fn lemma_a_tick_after_observing_passes_the_observed_stamp(
    seen: (u64, u64),
    settled: (u64, u64),
    kept: (u64, u64),
    next: (u64, u64),
)
    requires
        seen.0 <= WALL_MAX,
        stamp_fits(kept),
        settled == seen || stamp_precedes(seen, settled) || settled == last_stamp(),
        !stamp_precedes(kept, settled),
        stamp_precedes(kept, next) || kept == last_stamp(),
    ensures
        stamp_precedes(seen, next) || kept == last_stamp(),
{
}

fn wall_now(now: i64) -> (wall: u64)
    ensures
        wall == wall_at(now),
{
    if now < 0 {
        0
    } else if now as u64 > WALL_MAX {
        WALL_MAX
    } else {
        now as u64
    }
}

fn next_stamp(wall: u64, counter: u64, now: i64) -> (next: (u64, u64))
    ensures
        wall_at(now) > wall ==> next == (wall_at(now), 0u64),
        wall_at(now) <= wall && counter < COUNTER_MAX ==> next.0 == wall && next.1 == counter + 1,
        wall_at(now) <= wall && counter >= COUNTER_MAX && wall < WALL_MAX ==> next.0 == wall + 1 && next.1 == 0,
        wall_at(now) <= wall && counter >= COUNTER_MAX && wall >= WALL_MAX ==> next == (wall, counter),
        next.0 >= wall_at(now),
        stamp_fits((wall, counter)) ==> stamp_fits(next),
        stamp_fits((wall, counter)) ==> stamp_precedes((wall, counter), next) || (wall, counter) == last_stamp(),
{
    let t = wall_now(now);
    if t > wall {
        (t, 0)
    } else if counter < COUNTER_MAX {
        (wall, counter + 1)
    } else if wall < WALL_MAX {
        (wall + 1, 0)
    } else {
        (wall, counter)
    }
}

fn settle_observed(wall: u64, counter: u64) -> (settled: (u64, u64))
    ensures
        counter <= COUNTER_MAX ==> settled == (wall, counter),
        counter > COUNTER_MAX && wall < WALL_MAX ==> settled.0 == wall + 1 && settled.1 == 0,
        counter > COUNTER_MAX && wall >= WALL_MAX ==> settled == last_stamp(),
        wall <= WALL_MAX ==> stamp_fits(settled),
        settled == (wall, counter) || stamp_precedes((wall, counter), settled) || settled == last_stamp(),
{
    if counter > COUNTER_MAX && wall >= WALL_MAX {
        (WALL_MAX, COUNTER_MAX)
    } else if counter > COUNTER_MAX {
        (wall + 1, 0)
    } else {
        (wall, counter)
    }
}

fn later_stamp(own: (u64, u64), seen: (u64, u64)) -> (kept: (u64, u64))
    ensures
        kept == own || kept == seen,
        !stamp_precedes(kept, own),
        !stamp_precedes(kept, seen),
{
    if seen.0 > own.0 || (seen.0 == own.0 && seen.1 > own.1) {
        seen
    } else {
        own
    }
}

}

#[cfg(kani)]
#[kani::proof]
fn ticks_advance_until_saturation() {
    let wall = kani::any::<u64>();
    let counter = kani::any::<u64>();
    kani::assume(wall <= WALL_MAX && counter <= COUNTER_MAX);
    let now = kani::any::<i64>();
    let next = next_stamp(wall, counter, now);
    assert!(next.0 <= WALL_MAX && next.1 <= COUNTER_MAX);
    assert!(next.0 >= now.clamp(0, WALL_MAX as i64) as u64);
    assert!(next > (wall, counter) || (wall, counter) == (WALL_MAX, COUNTER_MAX));
}

impl Clock {
    pub fn new(device: &str, last: Option<&str>) -> Clock {
        Clock::with_now(device, last, crate::now_ms)
    }

    pub fn with_now(device: &str, last: Option<&str>, now: fn() -> Millis) -> Clock {
        Clock::with_clock(device, last, Arc::new(now))
    }

    pub fn with_clock(device: &str, last: Option<&str>, now: NowSource) -> Clock {
        let mut clock = Clock {
            wall: 0,
            counter: 0,
            device: device.to_owned(),
            now,
        };
        if let Some(last) = last.filter(|l| !l.is_empty()) {
            clock.observe(last);
        }
        clock
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn tick(&mut self) -> Hlc {
        (self.wall, self.counter) = next_stamp(self.wall, self.counter, (self.now)());
        format_hlc(self.wall as Millis, self.counter, &self.device)
    }

    pub fn at(&self, time: Millis) -> Hlc {
        format_hlc(
            time.min((self.now)()).min(WALL_MAX as Millis),
            0,
            &self.device,
        )
    }

    pub fn observe(&mut self, h: &str) {
        let Some((wall, counter)) = parse_hlc(h).filter(|(wall, _)| self.within_lead(*wall)) else {
            return;
        };
        (self.wall, self.counter) =
            later_stamp((self.wall, self.counter), settle_observed(wall, counter));
    }

    pub fn accepts(&self, h: &str) -> bool {
        parse_hlc(h).is_some_and(|(wall, _)| self.within_lead(wall))
    }

    fn within_lead(&self, wall: u64) -> bool {
        let horizon = (self.now)().max(0).saturating_add(MOST_CLOCK_LEAD);
        Millis::try_from(wall).is_ok_and(|wall| wall <= horizon)
    }

    pub fn last(&self) -> Hlc {
        format_hlc(self.wall as Millis, self.counter, &self.device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed() -> Millis {
        1_790_000_000_000
    }

    #[test]
    fn stamps_match_the_old_format_and_order() {
        let mut clock = Clock::with_now("DEV", None, fixed);
        let a = clock.tick();
        assert_eq!(a, format!("{:0>9}.0000.DEV", base36(1_790_000_000_000)));
        assert_eq!(a.len(), 9 + 1 + 4 + 1 + 3);
        let b = clock.tick();
        assert!(b > a);
        assert_eq!(hlc_wall(&b), 1_790_000_000_000);
        let mut other = Clock::with_now("X", None, fixed);
        other.observe(&format_hlc(1_790_000_000_500, 3, "Y"));
        assert!(other.tick() > format_hlc(1_790_000_000_500, 3, "Y"));
        assert_eq!(clock.at(1_000), format_hlc(1_000, 0, "DEV"));
        assert_eq!(clock.at(i64::MAX), format_hlc(fixed(), 0, "DEV"));
        let mut maxed = Clock::with_now("D", Some(&format_hlc(fixed(), COUNTER_MAX, "D")), fixed);
        assert_eq!(maxed.tick(), format_hlc(fixed() + 1, 0, "D"));
        assert_eq!(
            parse_hlc("0mwwsalis.0000.dev").map(|p| p.0),
            Some(parse36("0mwwsalis"))
        );
    }

    #[test]
    fn stamps_parse_only_in_the_shapes_old_and_new_clocks_wrote() {
        for good in [
            "0mwwsalis.0000.dev",
            "000000001.10000.legacy",
            "0mwwsalis.0000.",
            "0mwwsalis.0000.a.b",
        ] {
            assert!(is_hlc(good), "{good}");
        }
        for bad in [
            "",
            "0mwwsalis.000.d",
            "0mwwsalis.0000000000000.d",
            "0mwwsali.0000.d",
            "0MWWSALIS.0000.d",
            "0mwwsalis.0000",
            "zzzzzzzzzzzzzzzzzzzz.0000.d",
            "+mwwsalis.0000.d",
        ] {
            assert!(!is_hlc(bad), "{bad}");
        }
        let mut clock = Clock::with_now("DEV", None, fixed);
        let first = clock.tick();
        clock.observe("garbage");
        assert!(clock.tick() > first);
    }

    fn last_wall() -> Millis {
        (36i64.pow(WALL_DIGITS as u32)) - 1
    }

    fn past_the_last_wall() -> Millis {
        36i64.pow(WALL_DIGITS as u32) + 5
    }

    #[test]
    fn a_clock_at_the_last_wall_never_writes_an_unreadable_stamp() {
        let full = format_hlc(last_wall(), COUNTER_MAX, "D");
        assert!(is_hlc(&full), "{full}");
        let mut clock = Clock::with_now("D", Some(&full), last_wall);
        let mut stamps = vec![full.clone()];
        stamps.extend((0..3).map(|_| clock.tick()));
        let mut ahead = Clock::with_now("D", Some(&full), past_the_last_wall);
        stamps.push(ahead.tick());
        let mut observed = Clock::with_now("D", None, last_wall);
        observed.observe(&format!("{}.zzzzz.X", &full[..WALL_DIGITS]));
        stamps.push(observed.tick());
        stamps.push(observed.last());
        for h in &stamps {
            assert!(is_hlc(h), "{h} can't be read back");
            assert!(*h >= full, "{h} sorts before {full}");
        }
        let edited = ahead.at(past_the_last_wall());
        assert!(is_hlc(&edited), "{edited} can't be read back");
    }

    #[test]
    fn the_stamp_limits_are_the_largest_base36_parts() {
        assert_eq!(WALL_MAX, 36u64.pow(WALL_DIGITS as u32) - 1);
        assert_eq!(COUNTER_MAX, 36u64.pow(COUNTER_DIGITS as u32) - 1);
    }

    #[test]
    fn a_peer_stamp_far_ahead_neither_pins_nor_drags_the_clock() {
        let mut pinned = Clock::with_now("dev", Some("zzzzzzzzz.zzzz.peer"), fixed);
        let first = pinned.tick();
        let second = pinned.tick();
        assert!(second > first, "{second} must sort after {first}");
        assert_eq!(hlc_wall(&first), fixed());
        let mut dragged = Clock::with_now("dev", None, fixed);
        dragged.observe(&format_hlc(fixed() + 365 * 86_400_000, 0, "peer"));
        assert_eq!(hlc_wall(&dragged.tick()), fixed());
        let mut near = Clock::with_now("dev", None, fixed);
        let lead = format_hlc(fixed() + 60_000, 7, "peer");
        near.observe(&lead);
        assert!(near.tick() > lead, "a small lead is still followed");
    }

    #[test]
    fn only_stamps_within_the_lead_are_accepted() {
        let clock = Clock::with_now("dev", None, fixed);
        assert!(clock.accepts(&format_hlc(fixed() + MOST_CLOCK_LEAD, 0, "p")));
        assert!(!clock.accepts(&format_hlc(fixed() + MOST_CLOCK_LEAD + 1, 0, "p")));
        assert!(!clock.accepts("zzzzzzzzz.zzzz.p"));
        assert!(!clock.accepts("garbage"));
        assert!(clock.accepts(&format_hlc(0, 0, "p")));
    }

    #[test]
    fn every_formatted_stamp_reads_back() {
        for (wall, counter) in [
            (past_the_last_wall(), 0),
            (i64::MAX, 0),
            (-5, 0),
            (fixed(), COUNTER_MAX + 1),
            (fixed(), u64::MAX),
        ] {
            let h = format_hlc(wall, counter, "D");
            assert!(is_hlc(&h), "{h} can't be read back");
        }
        assert_eq!(
            format_hlc(past_the_last_wall(), u64::MAX, "D"),
            format_hlc(last_wall(), COUNTER_MAX, "D")
        );
        assert_eq!(format_hlc(-5, 0, "D"), format_hlc(0, 0, "D"));
    }
}

#[test]
fn observed_clocks_respect_skew_and_rollover() {
    for now in [i64::MIN, 0, 1, WALL_MAX as i64, i64::MAX] {
        for wall in [
            0,
            1,
            MOST_CLOCK_LEAD,
            MOST_CLOCK_LEAD + 1,
            WALL_MAX as i64 - 1,
            WALL_MAX as i64,
        ] {
            for counter in [0, 1, COUNTER_MAX - 1, COUNTER_MAX] {
                let mut clock = Clock::with_clock("a", None, Arc::new(move || now));
                let h = format_hlc(wall, counter, "b");
                let accepted =
                    i128::from(wall) <= i128::from(now.max(0)) + i128::from(MOST_CLOCK_LEAD);
                assert_eq!(clock.accepts(&h), accepted);
                clock.observe(&h);
                let before = clock.last();
                let next = clock.tick();
                assert!(is_hlc(&next));
                if accepted && (wall as u64, counter) != (WALL_MAX, COUNTER_MAX) {
                    assert!(next > h);
                }
                assert!(next > before || before == format_hlc(i64::MAX, u64::MAX, "a"));
            }
        }
    }
}

#[cfg(test)]
mod spots {
    use super::*;
    use vstd::pervasive::runtime_assert;

    verus! {

    /// pdd_spot: a clock ahead of the wall clock bumps its counter.
    #[test]
    fn spot_a_clock_ahead_of_now_bumps_its_counter() {
        let next = next_stamp(5, 3, 2);
        runtime_assert(next.0 == 5 && next.1 == 4);
    }

    #[cfg(pdd_refute = "a_clock_ahead_of_now_repeats_its_stamp")]
    #[test]
    fn refute_a_clock_ahead_of_now_repeats_its_stamp() {
        let next = next_stamp(5, 3, 2);
        runtime_assert(next.0 == 5 && next.1 == 3);
    }

    /// pdd_spot: a wall clock past the stamp restarts the counter at its time.
    #[test]
    fn spot_a_later_wall_clock_restarts_the_counter() {
        let next = next_stamp(5, 3, 9);
        runtime_assert(next.0 == 9 && next.1 == 0);
    }

    /// pdd_spot: a full counter rolls over into the next millisecond.
    #[test]
    fn spot_a_full_counter_rolls_into_the_next_millisecond() {
        let next = next_stamp(5, COUNTER_MAX, 2);
        runtime_assert(next.0 == 6 && next.1 == 0);
    }

    /// pdd_spot: a negative wall clock reads as zero.
    #[test]
    fn spot_a_negative_wall_clock_reads_as_zero() {
        let next = next_stamp(0, 0, -5);
        runtime_assert(next.0 == 0 && next.1 == 1);
    }

    /// pdd_spot: a legacy counter past four digits settles into the next millisecond.
    #[test]
    fn spot_a_long_counter_settles_into_the_next_millisecond() {
        let settled = settle_observed(7, COUNTER_MAX + 1);
        runtime_assert(settled.0 == 8 && settled.1 == 0);
    }

    /// pdd_spot: observing a later stamp moves the clock to it.
    #[test]
    fn spot_a_later_observed_stamp_is_kept() {
        let kept = later_stamp((5, 3), (5, 4));
        runtime_assert(kept.0 == 5 && kept.1 == 4);
    }

    /// pdd_spot: observing an earlier stamp leaves the clock where it was.
    #[test]
    fn spot_an_earlier_observed_stamp_is_ignored() {
        let kept = later_stamp((6, 0), (5, 9));
        runtime_assert(kept.0 == 6 && kept.1 == 0);
    }

    #[cfg(pdd_refute = "an_earlier_observed_stamp_drags_the_clock_back")]
    #[test]
    fn refute_an_earlier_observed_stamp_drags_the_clock_back() {
        let kept = later_stamp((6, 0), (5, 9));
        runtime_assert(kept.0 == 5 && kept.1 == 9);
    }

    }
}
