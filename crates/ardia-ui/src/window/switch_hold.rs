use std::time::{Duration, Instant};

use ardia_engine::PageFrame;
use ardia_state::TabId;
use gpui::{AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div};

pub const SWITCH_HOLD_TIMEOUT: Duration = Duration::from_millis(500);
pub const SWITCH_ACTIVATE_TIMEOUT: Duration = Duration::from_millis(40);
pub(crate) const LOST_DRAW_TIMEOUT: Duration = Duration::from_millis(100);
pub use SWITCH_ACTIVATE_TIMEOUT as SWITCH_ACTIVATE_AFTER;
pub use SWITCH_HOLD_TIMEOUT as SWITCH_HOLD_MAX;
pub const HELD_SUFFIX: &str = "#held";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitchHold {
    pub outgoing: Option<TabId>,
    pub incoming: TabId,
    pub(super) waiting_for: WaitingFor,
    since: Instant,
    released: bool,
    ticket: u64,
    held: ardia_profile::gate::Held,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WaitingFor {
    Engine(u64),
    Surface(gpui::NativeViewId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    Holding,
    Drawn,
    Gone,
    TimedOut,
}

pub fn held_slot(incoming: &TabId) -> TabId {
    TabId::new(format!("{incoming}{HELD_SUFFIX}"))
}

pub fn held_swap(
    live: AnyElement,
    held: Option<AnyElement>,
    incoming: &TabId,
    arriving_above: bool,
) -> AnyElement {
    let arriving = div().absolute().inset_0().child(live);
    let kept = div().absolute().inset_0().children(held);
    let (below, above) = if arriving_above {
        (kept, arriving)
    } else {
        (arriving.opacity(0.), kept)
    };
    let shield = div()
        .id(SharedString::from(format!("switch-hold-shield:{incoming}")))
        .debug_selector(|| "switch-hold-shield".into())
        .absolute()
        .inset_0()
        .occlude();
    div()
        .relative()
        .size_full()
        .child(below)
        .child(above)
        .child(shield)
        .into_any_element()
}

pub fn begin(
    shown_before: &[TabId],
    shown_now: &[TabId],
    outgoing_has_page: bool,
    incoming_frame: Option<PageFrame>,
    now: Instant,
) -> Option<SwitchHold> {
    let [incoming] = shown_now else {
        return None;
    };
    if shown_before.contains(incoming) {
        return None;
    }
    let outgoing = match shown_before {
        [outgoing] if outgoing_has_page => Some(outgoing.clone()),
        _ => None,
    };
    let frame = incoming_frame.filter(|frame| frame.widget_hidden)?;
    Some(SwitchHold::new(
        outgoing,
        incoming,
        WaitingFor::Engine(frame.mark),
        now,
    ))
}

impl SwitchHold {
    pub(super) fn new(
        outgoing: Option<TabId>,
        incoming: &TabId,
        waiting_for: WaitingFor,
        now: Instant,
    ) -> Self {
        Self {
            outgoing,
            incoming: incoming.clone(),
            waiting_for,
            since: now,
            released: false,
            ticket: 0,
            held: ardia_profile::gate::hold(ardia_profile::gate::Gate::SwitchHold),
        }
    }

    pub fn settle(&self, frame: Option<PageFrame>, now: Instant) -> Settled {
        let WaitingFor::Engine(mark) = self.waiting_for else {
            return Settled::Gone;
        };
        self.settle_shown(
            frame.map(|frame| frame.mark != mark && !frame.widget_hidden),
            now,
        )
    }

    pub(super) fn settle_shown(&self, shown: Option<bool>, now: Instant) -> Settled {
        match shown {
            None => Settled::Gone,
            Some(true) => Settled::Drawn,
            Some(false) if self.held_for(now) >= SWITCH_HOLD_TIMEOUT => Settled::TimedOut,
            Some(false) => Settled::Holding,
        }
    }

    pub fn held_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.since)
    }

    pub fn with_ticket(self, ticket: u64) -> Self {
        Self { ticket, ..self }
    }

    pub fn ticket(&self) -> u64 {
        self.ticket
    }

    pub fn released(&self) -> bool {
        self.released
    }

    pub fn release(&mut self) -> bool {
        !std::mem::replace(&mut self.released, true)
    }

    pub fn due_for_release(&self, now: Instant) -> bool {
        !self.released && self.held_for(now) >= SWITCH_ACTIVATE_TIMEOUT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str) -> TabId {
        TabId::new(id)
    }

    fn cold(mark: u64) -> Option<PageFrame> {
        Some(PageFrame {
            mark,
            widget_hidden: true,
        })
    }

    fn drawn(mark: u64) -> Option<PageFrame> {
        Some(PageFrame {
            mark,
            widget_hidden: false,
        })
    }

    #[test]
    fn a_switch_to_a_cold_page_holds_the_outgoing_page() {
        let now = Instant::now();
        let hold = begin(&[tab("a")], &[tab("b")], true, cold(7), now).expect("held");
        assert_eq!(hold.outgoing, Some(tab("a")));
        assert_eq!(hold.incoming, tab("b"));
    }

    #[test]
    fn a_cold_page_arriving_with_no_page_to_keep_up_is_still_held_out_of_sight() {
        let now = Instant::now();
        for before in [vec![], vec![tab("new-tab")], vec![tab("a"), tab("c")]] {
            let hold = begin(&before, &[tab("b")], false, cold(7), now).expect("held");
            assert_eq!(hold.outgoing, None, "{before:?}");
            assert_eq!(hold.incoming, tab("b"));
        }
        let hold = begin(&[tab("a")], &[tab("b")], false, cold(7), now).expect("held");
        assert_eq!(hold.outgoing, None);
    }

    #[test]
    fn only_a_single_cold_page_coming_into_view_is_held() {
        let now = Instant::now();
        assert_eq!(begin(&[tab("a")], &[tab("b")], true, drawn(7), now), None);
        assert_eq!(begin(&[], &[tab("b")], false, drawn(7), now), None);
        assert_eq!(begin(&[tab("a")], &[tab("b")], true, None, now), None);
        assert_eq!(begin(&[tab("a")], &[tab("a")], true, cold(7), now), None);
        assert_eq!(
            begin(&[tab("a"), tab("b")], &[tab("b")], true, cold(7), now),
            None
        );
        assert_eq!(
            begin(&[tab("a")], &[tab("b"), tab("c")], true, cold(7), now),
            None
        );
    }

    #[test]
    fn the_hold_ends_on_the_first_new_frame_or_at_its_limit() {
        let now = Instant::now();
        let hold = begin(&[tab("a")], &[tab("b")], true, cold(7), now).expect("held");
        assert_eq!(hold.settle(cold(7), now), Settled::Holding);
        assert_eq!(hold.settle(drawn(7), now), Settled::Holding);
        assert_eq!(hold.settle(cold(8), now), Settled::Holding);
        assert_eq!(hold.settle(drawn(8), now), Settled::Drawn);
        assert_eq!(hold.settle(None, now), Settled::Gone);
        assert_eq!(
            hold.settle(drawn(7), now + SWITCH_HOLD_TIMEOUT),
            Settled::TimedOut
        );
    }

    #[test]
    fn held_slots_never_collide_with_real_tabs() {
        let slot = held_slot(&tab("tab-1"));
        assert_ne!(slot, tab("tab-1"));
        assert_eq!(slot.as_str().strip_suffix(HELD_SUFFIX), Some("tab-1"));
    }
}
