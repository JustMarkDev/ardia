use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use ardia_state::{TabId, WindowId};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div};

use super::{FIELD_TEXT_LEFT, LOCK_GAP, LOCK_LEFT, LOCK_WIDTH};
use crate::primitives::tokens::{Curve, Tween, duration};
use crate::scale::px;
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeTargets {
    pub reserve: f32,
    pub update: bool,
    pub incognito: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldEdge {
    pub reserve: f32,
    pub update: f32,
    pub incognito: f32,
    pub moving: bool,
}

impl FieldEdge {
    pub fn at_rest(targets: EdgeTargets) -> Self {
        FieldEdge {
            reserve: targets.reserve,
            update: level(targets.update),
            incognito: level(targets.incognito),
            moving: false,
        }
    }
}

struct Edge {
    tab: Option<TabId>,
    reserve: Tween,
    update: Tween,
    incognito: Tween,
}

thread_local! {
    static EDGES: RefCell<HashMap<WindowId, Edge>> = RefCell::new(HashMap::new());
}

fn level(on: bool) -> f32 {
    if on { 1.0 } else { 0.0 }
}

fn follow(tween: &mut Tween, to: f32, jump: bool, now: Instant) {
    if jump {
        tween.jump(to);
    } else {
        tween.retarget(to, duration::BASE, Curve::Enter, now);
    }
}

pub fn field_edge(c: &Chrome, tab: Option<&TabId>, targets: EdgeTargets) -> FieldEdge {
    let now = motion_clock::now();
    let still = motion_clock::still();
    EDGES.with(|edges| {
        let mut edges = edges.borrow_mut();
        if !edges.contains_key(&c.window.id) {
            edges.retain(|window, _| c.state.windows.contains_key(window));
        }
        let rest = FieldEdge::at_rest(targets);
        let edge = edges.entry(c.window.id.clone()).or_insert_with(|| Edge {
            tab: tab.cloned(),
            reserve: Tween::at(rest.reserve),
            update: Tween::at(rest.update),
            incognito: Tween::at(rest.incognito),
        });
        let switched = edge.tab.as_ref() != tab;
        edge.tab = tab.cloned();
        follow(&mut edge.reserve, rest.reserve, still || switched, now);
        follow(&mut edge.update, rest.update, still, now);
        follow(&mut edge.incognito, rest.incognito, still, now);
        FieldEdge {
            reserve: edge.reserve.value(now),
            update: edge.update.value(now),
            incognito: edge.incognito.value(now),
            moving: [edge.reserve, edge.update, edge.incognito]
                .iter()
                .any(|tween| tween.running(now)),
        }
    })
}

pub fn text_left(incognito: f32, lock: bool) -> f32 {
    if lock {
        LOCK_GAP
    } else {
        FIELD_TEXT_LEFT + (LOCK_GAP - FIELD_TEXT_LEFT) * incognito.clamp(0.0, 1.0)
    }
}

pub fn collapsing_badges(
    mut badges: impl Iterator<Item = AnyElement>,
    incognito: f32,
    lock: bool,
) -> Vec<AnyElement> {
    if incognito <= 0.0 || incognito >= 1.0 {
        return badges.collect();
    }
    let kept = if lock { LOCK_LEFT } else { 0.0 };
    let width = kept + (LOCK_LEFT + LOCK_WIDTH - kept) * incognito;
    let first = badges.next().map(|badge| {
        div()
            .flex_none()
            .h_full()
            .w(px(width))
            .overflow_hidden()
            .opacity(incognito)
            .flex()
            .items_center()
            .child(badge)
            .into_any_element()
    });
    first.into_iter().chain(badges).collect()
}
