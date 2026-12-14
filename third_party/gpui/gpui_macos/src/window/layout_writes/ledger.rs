use super::crash_note;
use std::collections::HashMap;

pub(super) const BURST_AFTER: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writer {
    TrafficLights,
    LiquidGlass,
    VisualEffect,
    PageView,
    Appearance,
    AppearanceNotice,
    Callback,
}

impl Writer {
    pub const ALL: [Writer; 7] = [
        Writer::TrafficLights,
        Writer::LiquidGlass,
        Writer::VisualEffect,
        Writer::PageView,
        Writer::Appearance,
        Writer::AppearanceNotice,
        Writer::Callback,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Writer::TrafficLights => "traffic",
            Writer::LiquidGlass => "glass",
            Writer::VisualEffect => "effect",
            Writer::PageView => "page",
            Writer::Appearance => "appearance",
            Writer::AppearanceNotice => "appearance_changes",
            Writer::Callback => "callbacks",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Writes {
    pub(super) traffic: u32,
    pub(super) glass: u32,
    pub(super) effect: u32,
    pub(super) page: u32,
    pub(super) appearance: u32,
    pub(super) appearance_changes: u32,
    pub(super) callbacks: u32,
    pub(super) reentrant: u32,
}

impl Writes {
    fn count(mut self, writer: Writer) -> u32 {
        *self.count_mut(writer)
    }

    fn count_mut(&mut self, writer: Writer) -> &mut u32 {
        match writer {
            Writer::TrafficLights => &mut self.traffic,
            Writer::LiquidGlass => &mut self.glass,
            Writer::VisualEffect => &mut self.effect,
            Writer::PageView => &mut self.page,
            Writer::Appearance => &mut self.appearance,
            Writer::AppearanceNotice => &mut self.appearance_changes,
            Writer::Callback => &mut self.callbacks,
        }
    }

    pub(super) fn total(&self) -> u32 {
        Writer::ALL
            .iter()
            .fold(0, |total, writer| total.saturating_add(self.count(*writer)))
    }

    pub(super) fn busiest_writer(&self, fallback: Writer) -> Writer {
        let mut best = fallback;
        let mut best_count = self.count(fallback);
        for writer in Writer::ALL {
            let count = self.count(writer);
            if count > best_count {
                best = writer;
                best_count = count;
            }
        }
        best
    }

    fn publish(&self) {
        use std::io::Write;
        let mut buffer = [0; crash_note::NOTE_CAPACITY];
        let mut remaining = &mut buffer[..];
        if write!(&mut remaining, "{self}").is_ok() {
            let length = crash_note::NOTE_CAPACITY - remaining.len();
            if let Ok(line) = std::str::from_utf8(&buffer[..length]) {
                crash_note::publish(line);
            }
        }
    }

    pub(super) fn line_with_exception(&self, exception: &str, dirty: &str) -> String {
        format!("{self} exc={exception} dirty={dirty}")
    }
}

impl std::fmt::Display for Writes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ardia-layout-writes traffic={} glass={} effect={} page={} appearance={} appearance_changes={} callbacks={} reentrant={}",
            self.traffic,
            self.glass,
            self.effect,
            self.page,
            self.appearance,
            self.appearance_changes,
            self.callbacks,
            self.reentrant,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Outcome {
    pub(super) writes: Writes,
    pub(super) publish: bool,
    pub(super) burst: Option<Writer>,
}

#[derive(Default)]
struct Tally {
    writes: Writes,
    reported: bool,
    last_writer: Option<Writer>,
}

#[derive(Default)]
pub(super) struct Ledger {
    turn: u64,
    windows: HashMap<usize, Tally>,
    previous_writers: HashMap<usize, Writer>,
    previous_published_window: Option<usize>,
    published_window: Option<usize>,
    published_total: u32,
}

impl Ledger {
    fn reset_if_new_turn(&mut self, turn: u64) {
        if self.turn != turn {
            if turn == self.turn.saturating_add(1) {
                self.previous_writers = self
                    .windows
                    .iter()
                    .filter_map(|(&id, tally)| tally.last_writer.map(|writer| (id, writer)))
                    .collect();
                self.previous_published_window = self.published_window;
            } else {
                self.previous_writers.clear();
                self.previous_published_window = None;
            }
            self.turn = turn;
            self.windows.clear();
            self.published_window = None;
            self.published_total = 0;
        }
    }

    pub(super) fn note(
        &mut self,
        turn: u64,
        window: usize,
        writer: Writer,
        reentrant: bool,
        on_first_burst: Option<fn(Writer)>,
    ) {
        let outcome = self.record(turn, window, writer, reentrant);
        if outcome.publish
            && (outcome.writes.total() <= BURST_AFTER + 2
                || outcome.writes.total().is_multiple_of(8)
                || reentrant
                || outcome.writes.count(writer) == 1)
        {
            outcome.writes.publish();
        }
        if let (Some(on_first_burst), Some(busiest)) = (on_first_burst, outcome.burst) {
            on_first_burst(busiest);
        }
    }

    pub(super) fn exception_line(
        &mut self,
        turn: u64,
        target: Option<usize>,
        exception: &str,
        dirty: &str,
    ) -> String {
        self.reset_if_new_turn(turn);
        let tally = target
            .or(self.published_window)
            .and_then(|id| self.windows.get(&id));
        let writes = tally.map_or_default(|tally| tally.writes);
        let mut line = writes.line_with_exception(exception, dirty);
        let last_writer = tally.and_then(|tally| tally.last_writer).or_else(|| {
            target
                .or(self.previous_published_window)
                .and_then(|id| self.previous_writers.get(&id).copied())
        });
        if let Some(writer) = last_writer {
            line.push_str(" writer=");
            line.push_str(writer.name());
        }
        line
    }

    fn record(&mut self, turn: u64, window: usize, writer: Writer, reentrant: bool) -> Outcome {
        self.reset_if_new_turn(turn);
        let tally = self.windows.entry(window).or_default();
        if !matches!(writer, Writer::Callback | Writer::AppearanceNotice) {
            tally.last_writer = Some(writer);
        }
        let count = tally.writes.count_mut(writer);
        *count = count.saturating_add(1);
        if reentrant {
            tally.writes.reentrant = tally.writes.reentrant.saturating_add(1);
        }
        let total = tally.writes.total();
        let publish = self.published_window == Some(window) || total >= self.published_total;
        if publish {
            self.published_window = Some(window);
            self.published_total = total;
        }
        let burst = if total > BURST_AFTER && !tally.reported {
            tally.reported = true;
            Some(tally.writes.busiest_writer(writer))
        } else {
            None
        };
        Outcome {
            writes: tally.writes,
            publish,
            burst,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static BURSTS_SEEN: AtomicU32 = AtomicU32::new(0);
    static LAST_BURST_BY: AtomicU32 = AtomicU32::new(u32::MAX);

    fn count_burst(writer: Writer) {
        BURSTS_SEEN.fetch_add(1, Ordering::SeqCst);
        LAST_BURST_BY.store(writer as u32, Ordering::SeqCst);
    }

    fn note_many(ledger: &mut Ledger, turn: u64, window: usize, writer: Writer, times: u32) {
        for _ in 0..times {
            ledger.note(turn, window, writer, false, Some(count_burst));
        }
    }

    fn write_many(ledger: &mut Ledger, turn: u64, window: usize, writer: Writer, times: u32) {
        for _ in 0..times {
            ledger.record(turn, window, writer, false);
        }
    }

    #[test]
    fn writes_publish_from_the_first_write_and_burst_past_the_limit() {
        let mut ledger = Ledger::default();
        for index in 1..=BURST_AFTER {
            let outcome = ledger.record(1, 7, Writer::LiquidGlass, false);
            assert!(outcome.publish);
            assert_eq!(outcome.burst, None);
            assert_eq!(outcome.writes.glass, index);
        }
        let first = ledger.record(1, 7, Writer::LiquidGlass, false);
        assert!(first.publish);
        assert_eq!(first.burst, Some(Writer::LiquidGlass));
        assert_eq!(first.writes.glass, BURST_AFTER + 1);

        let second = ledger.record(1, 7, Writer::LiquidGlass, false);
        assert!(second.publish);
        assert_eq!(second.burst, None);
        assert_eq!(second.writes.glass, BURST_AFTER + 2);
    }

    #[test]
    fn sub_limit_writes_across_multiple_writers_publish_and_burst_when_total_passes_limit() {
        let _guard = crash_note::ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crash_note::clear();
        BURSTS_SEEN.store(0, Ordering::SeqCst);
        let mut ledger = Ledger::default();

        note_many(&mut ledger, 1, 7, Writer::TrafficLights, 4);
        assert_eq!(
            crash_note::published(),
            Some(
                "ardia-layout-writes traffic=4 glass=0 effect=0 page=0 appearance=0 appearance_changes=0 callbacks=0 reentrant=0"
                    .to_owned()
            )
        );
        assert_eq!(BURSTS_SEEN.load(Ordering::SeqCst), 0);

        note_many(&mut ledger, 1, 7, Writer::LiquidGlass, 6);
        note_many(&mut ledger, 1, 7, Writer::VisualEffect, 5);
        note_many(&mut ledger, 1, 7, Writer::PageView, 1);
        assert_eq!(BURSTS_SEEN.load(Ordering::SeqCst), 0);

        note_many(&mut ledger, 1, 7, Writer::Callback, 1);
        assert_eq!(BURSTS_SEEN.load(Ordering::SeqCst), 1);
        assert_eq!(
            LAST_BURST_BY.load(Ordering::SeqCst),
            Writer::LiquidGlass as u32
        );
        assert_eq!(
            crash_note::published(),
            Some(
                "ardia-layout-writes traffic=4 glass=6 effect=5 page=1 appearance=0 appearance_changes=0 callbacks=1 reentrant=0"
                    .to_owned()
            )
        );
        crash_note::clear();
    }

    #[test]
    fn a_quieter_window_never_overwrites_a_busier_windows_crash_note() {
        let _guard = crash_note::ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crash_note::clear();
        let mut ledger = Ledger::default();

        note_many(&mut ledger, 1, 7, Writer::LiquidGlass, 5);
        note_many(&mut ledger, 1, 8, Writer::PageView, 1);
        assert_eq!(
            crash_note::published(),
            Some(
                "ardia-layout-writes traffic=0 glass=5 effect=0 page=0 appearance=0 appearance_changes=0 callbacks=0 reentrant=0"
                    .to_owned()
            )
        );

        note_many(&mut ledger, 1, 8, Writer::PageView, 5);
        assert_eq!(
            crash_note::published(),
            Some(
                "ardia-layout-writes traffic=0 glass=0 effect=0 page=6 appearance=0 appearance_changes=0 callbacks=0 reentrant=0"
                    .to_owned()
            )
        );
        crash_note::clear();
    }

    #[test]
    fn reentrant_writes_and_exception_breadcrumbs_are_recorded() {
        let _guard = crash_note::ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crash_note::clear();
        let mut ledger = Ledger::default();

        ledger.note(1, 7, Writer::Callback, true, None);
        ledger.note(1, 7, Writer::TrafficLights, true, None);
        ledger.note(1, 7, Writer::Callback, true, None);
        note_many(&mut ledger, 1, 8, Writer::LiquidGlass, 5);
        crash_note::publish(&ledger.exception_line(1, Some(7), "layout_loop", "titlebar"));
        assert_eq!(
            crash_note::published(),
            Some(
                "ardia-layout-writes traffic=1 glass=0 effect=0 page=0 appearance=0 appearance_changes=0 callbacks=2 reentrant=3 exc=layout_loop dirty=titlebar writer=traffic"
                    .to_owned()
            )
        );
        crash_note::clear();
    }

    #[test]
    fn windows_are_counted_apart() {
        let mut ledger = Ledger::default();
        write_many(&mut ledger, 1, 7, Writer::LiquidGlass, BURST_AFTER);
        write_many(&mut ledger, 1, 8, Writer::LiquidGlass, BURST_AFTER);
        assert_eq!(
            ledger.record(1, 7, Writer::LiquidGlass, false).burst,
            Some(Writer::LiquidGlass)
        );
        assert_eq!(
            ledger.record(1, 8, Writer::LiquidGlass, false).burst,
            Some(Writer::LiquidGlass)
        );
    }

    #[test]
    fn a_new_turn_starts_every_count_again() {
        let mut ledger = Ledger::default();
        write_many(&mut ledger, 1, 7, Writer::LiquidGlass, BURST_AFTER + 5);
        assert_eq!(ledger.record(2, 7, Writer::LiquidGlass, false).burst, None);
        write_many(&mut ledger, 2, 7, Writer::LiquidGlass, BURST_AFTER - 1);
        assert_eq!(
            ledger.record(2, 7, Writer::LiquidGlass, false).burst,
            Some(Writer::LiquidGlass)
        );
    }

    #[test]
    fn exception_on_the_following_turn_keeps_the_preceding_turns_last_writer() {
        let mut ledger = Ledger::default();
        ledger.record(10, 7, Writer::LiquidGlass, false);
        assert_eq!(
            ledger.exception_line(11, Some(7), "layout_loop", "glass_hosting"),
            "ardia-layout-writes traffic=0 glass=0 effect=0 page=0 appearance=0 appearance_changes=0 callbacks=0 reentrant=0 exc=layout_loop dirty=glass_hosting writer=glass"
        );
        assert_eq!(
            ledger.exception_line(13, Some(7), "layout_loop", "glass_hosting"),
            "ardia-layout-writes traffic=0 glass=0 effect=0 page=0 appearance=0 appearance_changes=0 callbacks=0 reentrant=0 exc=layout_loop dirty=glass_hosting"
        );
    }

    #[test]
    fn every_writer_has_its_own_crash_note_key_and_longest_line_fits() {
        let keys: Vec<&str> = Writer::ALL.iter().map(|writer| writer.name()).collect();
        assert_eq!(
            keys,
            [
                "traffic",
                "glass",
                "effect",
                "page",
                "appearance",
                "appearance_changes",
                "callbacks",
            ]
        );
        let mut all = Writes::default();
        for writer in Writer::ALL {
            *all.count_mut(writer) = u32::MAX;
        }
        all.reentrant = u32::MAX;
        for dirty in ["theme_widget_hosting", "glass_content_holder"] {
            let line = all.line_with_exception("constraints_loop", dirty) + " writer=appearance";
            assert!(line.len() < crash_note::NOTE_CAPACITY, "{}", line.len());
        }
    }
}
