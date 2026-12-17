use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_theme::layout::panel;
use gpui::{IntoElement, Styled, canvas};

use crate::primitives::tokens::Curve;
use crate::window::layout::{ChromeLayout, Rect};

pub const APPEAR: Duration = Duration::from_millis(150);
pub const APPEAR_RISE: f32 = 6.0;
pub const RESTACK: Duration = Duration::from_millis(200);
pub const STACK_GAP: f32 = panel::POPOVER_MARGIN;
pub const CENTRE_MARGIN: f32 = panel::POPOVER_MARGIN;

pub fn appear_travel(progress: f32) -> f32 {
    APPEAR_RISE * (1.0 - progress.clamp(0.0, 1.0))
}

pub fn appear_ease(progress: f32) -> f32 {
    Curve::Enter.ease(progress)
}

pub fn centred_left(layout: &ChromeLayout, page: Rect, width: f32) -> f32 {
    let lowest = page.x + CENTRE_MARGIN;
    let highest = page.right() - CENTRE_MARGIN - width;
    if highest < lowest {
        return page.x + (page.w - width) / 2.0;
    }
    (layout.width / 2.0 - width / 2.0).clamp(lowest, highest)
}

pub fn centring_insets(layout: &ChromeLayout, left: f32, right: f32, content: f32) -> (f32, f32) {
    let lean = layout.width - (left + right);
    let spare = (right - left - content).max(0.0);
    let inset = lean.abs().min(spare);
    if lean > 0.0 {
        (inset, 0.0)
    } else {
        (0.0, inset)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum StageKey {
    Find(TabId),
    Zoom,
    Handoff(TabId),
    MeetingAlert,
}

impl StageKey {
    pub fn priority(&self) -> u8 {
        match self {
            StageKey::Find(_) => 100,
            StageKey::Zoom => 90,
            StageKey::Handoff(_) => 70,
            StageKey::MeetingAlert => 60,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StageClaim {
    pub key: StageKey,
    pub rect: Rect,
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

pub fn stacked(claims: &[StageClaim]) -> Vec<(StageKey, f32)> {
    let mut order: Vec<&StageClaim> = claims.iter().collect();
    order.sort_by_key(|claim| std::cmp::Reverse(claim.key.priority()));
    let mut placed: Vec<Rect> = Vec::with_capacity(order.len());
    let mut shifts = Vec::with_capacity(order.len());
    for claim in order {
        let mut rect = claim.rect;
        for _ in 0..=placed.len() {
            let Some(lowest) = placed
                .iter()
                .filter(|above| overlaps(&rect, above))
                .map(Rect::bottom)
                .reduce(f32::max)
            else {
                break;
            };
            rect.y = lowest + STACK_GAP;
        }
        shifts.push((claim.key.clone(), rect.y - claim.rect.y));
        placed.push(rect);
    }
    shifts
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shift {
    from: f32,
    to: f32,
    at: Instant,
}

impl Shift {
    fn value(&self, now: Instant, still: bool) -> f32 {
        if still {
            return self.to;
        }
        let t = now.saturating_duration_since(self.at).as_secs_f32() / RESTACK.as_secs_f32();
        self.from + (self.to - self.from) * Curve::Enter.ease(t)
    }

    fn running(&self, now: Instant, still: bool) -> bool {
        !still && self.from != self.to && now < self.at + RESTACK
    }
}

crate::window::forget::window_state! {
    static HEIGHTS: HashMap<(String, StageKey), f32>;
}

pub fn measured_height(window: &str, key: &StageKey) -> Option<f32> {
    HEIGHTS.with_borrow(|heights| heights.get(&(window.to_owned(), key.clone())).copied())
}

pub fn measure(window: &str, key: StageKey) -> impl IntoElement + use<> {
    let slot = (window.to_owned(), key);
    canvas(
        move |bounds, window, _| {
            let height = crate::scale::points(bounds.size.height);
            let previous = HEIGHTS.with_borrow_mut(|heights| heights.insert(slot, height));
            if previous != Some(height) {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

#[derive(Default)]
pub struct OverlayStage {
    shifts: HashMap<StageKey, Shift>,
    now: Option<Instant>,
    still: bool,
}

impl OverlayStage {
    pub fn arrange(
        &mut self,
        window: &str,
        claims: &[StageClaim],
        now: Instant,
        still: bool,
    ) -> bool {
        let targets = stacked(claims);
        self.shifts
            .retain(|key, _| targets.iter().any(|(target, _)| target == key));
        HEIGHTS.with_borrow_mut(|heights| {
            heights.retain(|(owner, key), _| {
                owner != window || targets.iter().any(|(target, _)| target == key)
            })
        });
        for (key, to) in targets {
            match self.shifts.get_mut(&key) {
                Some(shift) if shift.to != to => {
                    *shift = Shift {
                        from: shift.value(now, still),
                        to,
                        at: now,
                    };
                }
                Some(_) => {}
                None => {
                    self.shifts.insert(
                        key,
                        Shift {
                            from: to,
                            to,
                            at: now,
                        },
                    );
                }
            }
        }
        self.now = Some(now);
        self.still = still;
        self.shifts.values().any(|shift| shift.running(now, still))
    }

    pub fn shift(&self, key: &StageKey) -> f32 {
        match (self.shifts.get(key), self.now) {
            (Some(shift), Some(now)) => shift.value(now, self.still),
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str) -> TabId {
        TabId::new(id)
    }

    fn shift_of(shifts: &[(StageKey, f32)], key: &StageKey) -> f32 {
        shifts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, shift)| *shift)
            .expect("the key is stacked")
    }

    #[test]
    fn zoom_drops_below_the_find_bar_it_would_cover() {
        let find = StageKey::Find(tab("a"));
        let shifts = stacked(&[
            StageClaim {
                key: StageKey::Zoom,
                rect: Rect::new(900.0, 52.0, 240.0, 50.0),
            },
            StageClaim {
                key: find.clone(),
                rect: Rect::new(820.0, 56.0, 340.0, 40.0),
            },
        ]);
        assert_eq!(shift_of(&shifts, &find), 0.0);
        assert_eq!(shift_of(&shifts, &StageKey::Zoom), 96.0 + STACK_GAP - 52.0);
    }

    #[test]
    fn a_full_corner_stacks_in_priority_order_without_touching() {
        let find = StageKey::Find(tab("a"));
        let handoff = StageKey::Handoff(tab("a"));
        let claims = [
            StageClaim {
                key: StageKey::MeetingAlert,
                rect: Rect::new(860.0, 20.0, 300.0, 110.0),
            },
            StageClaim {
                key: handoff.clone(),
                rect: Rect::new(860.0, 24.0, 300.0, 32.0),
            },
            StageClaim {
                key: StageKey::Zoom,
                rect: Rect::new(920.0, 16.0, 240.0, 50.0),
            },
            StageClaim {
                key: find.clone(),
                rect: Rect::new(820.0, 20.0, 340.0, 40.0),
            },
        ];
        let shifts = stacked(&claims);
        let placed: Vec<Rect> = claims
            .iter()
            .map(|claim| {
                let mut rect = claim.rect;
                rect.y += shift_of(&shifts, &claim.key);
                rect
            })
            .collect();
        for (i, a) in placed.iter().enumerate() {
            for b in placed.iter().skip(i + 1) {
                assert!(!overlaps(a, b), "{a:?} overlaps {b:?}");
            }
        }
        let top = |key: &StageKey| {
            claims
                .iter()
                .find(|claim| &claim.key == key)
                .map(|claim| claim.rect.y + shift_of(&shifts, key))
                .expect("claimed")
        };
        assert!(top(&find) < top(&StageKey::Zoom));
        assert!(top(&StageKey::Zoom) < top(&handoff));
        assert!(top(&handoff) < top(&StageKey::MeetingAlert));
    }

    #[test]
    fn overlays_in_different_panes_keep_their_places() {
        let left = StageKey::Find(tab("a"));
        let right = StageKey::Find(tab("b"));
        let shifts = stacked(&[
            StageClaim {
                key: left.clone(),
                rect: Rect::new(240.0, 20.0, 300.0, 40.0),
            },
            StageClaim {
                key: right.clone(),
                rect: Rect::new(820.0, 20.0, 300.0, 40.0),
            },
        ]);
        assert_eq!(shift_of(&shifts, &left), 0.0);
        assert_eq!(shift_of(&shifts, &right), 0.0);
    }

    #[test]
    fn a_restack_slides_from_where_the_overlay_was() {
        let mut stage = OverlayStage::default();
        let start = Instant::now();
        let find = StageClaim {
            key: StageKey::Find(tab("a")),
            rect: Rect::new(820.0, 20.0, 340.0, 40.0),
        };
        let zoom = StageClaim {
            key: StageKey::Zoom,
            rect: Rect::new(920.0, 16.0, 240.0, 50.0),
        };
        assert!(!stage.arrange("w", std::slice::from_ref(&zoom), start, false));
        assert_eq!(stage.shift(&StageKey::Zoom), 0.0);
        assert!(stage.arrange("w", &[zoom.clone(), find.clone()], start, false));
        assert_eq!(stage.shift(&StageKey::Zoom), 0.0);
        let half = start + RESTACK / 2;
        stage.arrange("w", &[zoom.clone(), find.clone()], half, false);
        let midway = stage.shift(&StageKey::Zoom);
        assert!(midway > 0.0 && midway < 60.0 + STACK_GAP - 16.0);
        assert!(!stage.arrange("w", &[zoom.clone(), find], start + RESTACK, false));
        assert_eq!(stage.shift(&StageKey::Zoom), 60.0 + STACK_GAP - 16.0);
        assert!(stage.arrange("w", std::slice::from_ref(&zoom), start + RESTACK, false));
        assert!(!stage.arrange("w", &[zoom], start + RESTACK * 2, false));
        assert_eq!(stage.shift(&StageKey::Zoom), 0.0);
    }

    #[test]
    fn reduce_motion_restacks_in_place() {
        let mut stage = OverlayStage::default();
        let now = Instant::now();
        let zoom = StageClaim {
            key: StageKey::Zoom,
            rect: Rect::new(920.0, 16.0, 240.0, 50.0),
        };
        let find = StageClaim {
            key: StageKey::Find(tab("a")),
            rect: Rect::new(820.0, 20.0, 340.0, 40.0),
        };
        stage.arrange("w", std::slice::from_ref(&zoom), now, true);
        assert!(!stage.arrange("w", &[zoom, find], now, true));
        assert_eq!(stage.shift(&StageKey::Zoom), 60.0 + STACK_GAP - 16.0);
    }

    #[test]
    fn centred_overlays_follow_the_window_and_stay_clear_of_the_sidebar() {
        let mut layout = crate::window::layout::floating_for_tests(false, 1.0);
        layout.width = 1200.0;
        let page = Rect::new(260.0, 8.0, 932.0, 840.0);
        assert_eq!(centred_left(&layout, page, 300.0), 450.0);
        let narrow = Rect::new(800.0, 8.0, 392.0, 840.0);
        assert_eq!(centred_left(&layout, narrow, 300.0), 800.0 + CENTRE_MARGIN);
        let tiny = Rect::new(800.0, 8.0, 200.0, 840.0);
        assert_eq!(centred_left(&layout, tiny, 300.0), 750.0);
    }

    #[test]
    fn centring_insets_lean_the_content_toward_the_window_centre() {
        let mut layout = crate::window::layout::floating_for_tests(false, 1.0);
        layout.width = 1200.0;
        assert_eq!(centring_insets(&layout, 272.0, 1180.0, 160.0), (0.0, 252.0));
        assert_eq!(centring_insets(&layout, 20.0, 928.0, 160.0), (252.0, 0.0));
        assert_eq!(centring_insets(&layout, 272.0, 500.0, 160.0), (68.0, 0.0));
    }
}
