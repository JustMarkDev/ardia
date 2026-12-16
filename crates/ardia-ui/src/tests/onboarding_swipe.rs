use std::sync::Arc;
use std::time::Duration;

use ardia_state::windows::WindowKind;
use gpui::{
    Bounds, Pixels, ScrollDelta, ScrollEvent, ScrollPhase, TestAppContext, VisualTestContext,
    WindowHandle, point, px,
};

use crate::mock::MockUiHost;
use crate::onboarding::{OnboardingWindowView, Step};
use crate::{UiHost, bind_global_keybindings, open_onboarding_window};

const GAP: f32 = crate::onboarding::parts::SECTION_GAP;
const PROFILE_RATE: f32 = crate::sidebar::pager::TRACKING_SCALE;

struct Onboarding {
    handle: WindowHandle<OnboardingWindowView>,
    visual: VisualTestContext,
    stamp: Duration,
}

impl Drop for Onboarding {
    fn drop(&mut self) {
        crate::sidebar::motion_clock::run_freely();
    }
}

impl Onboarding {
    fn on_layout(cx: &mut TestAppContext) -> Self {
        Self::sized(cx, None)
    }

    fn sized(cx: &mut TestAppContext, size: Option<(f32, f32)>) -> Self {
        crate::sidebar::motion_clock::step_by_hand();
        cx.update(bind_global_keybindings);
        let host = MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://example.com"))
            .expect("a main window");
        let shared: Arc<dyn UiHost> = host;
        let handle = cx
            .update(|cx| open_onboarding_window(shared, cx))
            .expect("onboarding opens")
            .downcast::<OnboardingWindowView>()
            .expect("an onboarding window");
        cx.run_until_parked();
        handle
            .update(cx, |view, _, _| {
                view.flow.mode = crate::onboarding::flow::SetupMode::Custom;
                view.flow.go_to(Step::Layout, 0)
            })
            .expect("open");
        let mut onboarding = Onboarding {
            handle,
            visual: VisualTestContext::from_window(handle.into(), cx),
            stamp: Duration::from_secs(1),
        };
        if let Some((width, height)) = size {
            onboarding
                .visual
                .simulate_resize(gpui::size(px(width), px(height)));
        }
        onboarding.settle();
        onboarding
    }

    fn frame(&mut self) {
        crate::sidebar::motion_clock::advance(Duration::from_millis(8));
        self.visual.update(|window, _| window.refresh());
        self.visual.run_until_parked();
    }

    fn settle(&mut self) {
        for _ in 0..6 {
            self.frame();
        }
        crate::sidebar::motion_clock::advance(Duration::from_millis(700));
        for _ in 0..3 {
            self.frame();
        }
    }

    fn index(&mut self) -> usize {
        self.handle
            .update(&mut self.visual, |view, _, _| {
                view.flow.section_index(&view.context())
            })
            .expect("open")
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is on screen"))
    }

    fn top(&mut self, selector: &'static str) -> f32 {
        let frame = self.bounds("onboarding-sections").origin.y;
        f32::from(self.bounds(selector).origin.y - frame)
    }

    fn scroll(&mut self, dx: f32, dy: f32, phase: ScrollPhase) {
        self.stamp += Duration::from_millis(8);
        let at = self.bounds("onboarding-active").center();
        let event = ScrollEvent {
            position: point(at.x, px(300.)),
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            gesture_phase: phase,
            timestamp: Some(self.stamp),
            ..ScrollEvent::default()
        };
        self.visual.simulate_event(event);
        self.visual.run_until_parked();
    }

    fn swipe(&mut self, deltas: &[f32]) {
        self.scroll(0.0, 0.0, ScrollPhase::MayBegin);
        for (i, dy) in deltas.iter().enumerate() {
            let phase = if i == 0 {
                ScrollPhase::Began
            } else {
                ScrollPhase::Changed
            };
            self.scroll(0.0, *dy, phase);
        }
    }
}

#[gpui::test]
fn onboarding_swipe_skips_an_empty_picker_and_keeps_a_chosen_browser(cx: &mut TestAppContext) {
    use crate::onboarding::flow::{QuestionId, SetupMode, Source};

    let mut onboarding = Onboarding::sized(cx, Some((1360., 860.)));
    for (mode, source, next) in [
        (SetupMode::Quick, None, QuestionId::Color),
        (SetupMode::Custom, None, QuestionId::Tabs),
        (SetupMode::Quick, Some(Source::Chrome), QuestionId::Color),
    ] {
        onboarding
            .handle
            .update(&mut onboarding.visual, |view, _, cx| {
                view.flow.mode = mode;
                view.flow.go_to(Step::Source, 0);
                view.flow.choose_source(source);
                cx.notify();
            })
            .unwrap();
        onboarding.settle();
        onboarding.swipe(&[-3., -8., -16., -24., -28.]);
        onboarding.scroll(0., 0., ScrollPhase::Ended);
        onboarding.settle();
        onboarding
            .handle
            .update(&mut onboarding.visual, |view, _, _| {
                assert_eq!(view.flow.current(&view.context()), Some(next));
                assert_eq!(view.flow.source, source);
                assert_eq!(
                    view.flow
                        .picked
                        .iter()
                        .any(|(id, _)| *id == QuestionId::Source),
                    source.is_some()
                );
            })
            .unwrap();
    }
    onboarding.visual.simulate_keystrokes("up");
    onboarding.settle();
    onboarding
        .handle
        .update(&mut onboarding.visual, |view, window, cx| {
            view.open_setup_code(window, cx);
        })
        .unwrap();
    onboarding.settle();
    onboarding.swipe(&[-3., -8., -16., -24., -28.]);
    onboarding.scroll(0., 0., ScrollPhase::Ended);
    onboarding.settle();
    assert_eq!(onboarding.index(), 0);
}

#[gpui::test]
fn a_swipe_moves_the_section_at_the_profile_swipes_rate_without_jumping_to_the_next(
    cx: &mut TestAppContext,
) {
    let mut onboarding = Onboarding::on_layout(cx);
    let index = onboarding.index();
    let rest = onboarding.top("onboarding-active");
    onboarding.scroll(0.0, 0.0, ScrollPhase::MayBegin);
    onboarding.scroll(0.0, -10.0, ScrollPhase::Began);
    let mut tops = vec![onboarding.top("onboarding-active")];
    for _ in 0..5 {
        onboarding.scroll(0.0, -10.0, ScrollPhase::Changed);
        tops.push(onboarding.top("onboarding-active"));
        assert_eq!(onboarding.index(), index, "the section stays put mid-swipe");
    }
    let moved: Vec<f32> = tops.iter().map(|top| rest - top).collect();
    for (k, by) in moved.iter().enumerate() {
        assert!(
            (by - 10.0 * PROFILE_RATE * (k + 1) as f32).abs() < 0.6,
            "the section follows the fingers like the profile swipe: {moved:?}"
        );
    }
}

#[gpui::test]
fn a_flick_hands_over_to_the_next_section_from_where_it_was(cx: &mut TestAppContext) {
    let mut onboarding = Onboarding::on_layout(cx);
    let index = onboarding.index();
    onboarding.swipe(&[-3.0, -8.0, -16.0, -24.0, -28.0]);
    let next_top = onboarding.top("onboarding-peek-after");
    onboarding.scroll(0.0, 0.0, ScrollPhase::Ended);
    onboarding.frame();
    assert_eq!(onboarding.index(), index + 1, "a flick turns one section");
    let arrived = onboarding.top("onboarding-active");
    assert!(
        (arrived - next_top).abs() < 40.0,
        "the next section starts from where it was ({next_top}), not a jump ({arrived})"
    );
    onboarding.settle();
    let rest = onboarding.top("onboarding-active");
    let frame = onboarding.bounds("onboarding-sections").origin.y;
    let previous_bottom = f32::from(onboarding.bounds("onboarding-peek-before").bottom() - frame);
    assert!((rest - previous_bottom - GAP).abs() < 0.6);
    assert!(rest < arrived, "it springs up into place");
}

#[gpui::test]
fn the_keys_animate_with_the_same_spring(cx: &mut TestAppContext) {
    let mut onboarding = Onboarding::on_layout(cx);
    let index = onboarding.index();
    let next_top = onboarding.top("onboarding-peek-after");
    onboarding.visual.simulate_keystrokes("down");
    onboarding.frame();
    assert_eq!(onboarding.index(), index + 1);
    let arrived = onboarding.top("onboarding-active");
    assert!(
        (arrived - next_top).abs() < 40.0,
        "{next_top} then {arrived}"
    );
    onboarding.settle();
    let previous_top = onboarding.top("onboarding-peek-before");
    onboarding.visual.simulate_keystrokes("up");
    onboarding.frame();
    assert_eq!(onboarding.index(), index);
    let back = onboarding.top("onboarding-active");
    assert!(
        (back - previous_top).abs() < 40.0,
        "{previous_top} then {back}"
    );
}

#[gpui::test]
fn with_reduce_motion_on_a_turn_lands_on_the_next_section_at_once(cx: &mut TestAppContext) {
    let mut onboarding = Onboarding::on_layout(cx);
    onboarding.visual.update(|_, cx| cx.set_reduce_motion(true));
    let index = onboarding.index();
    onboarding.visual.simulate_keystrokes("down");
    onboarding.frame();
    assert_eq!(onboarding.index(), index + 1);
    let landed = onboarding.top("onboarding-active");
    onboarding.settle();
    assert_eq!(onboarding.top("onboarding-active"), landed, "the key turn");
    onboarding.swipe(&[-3.0, -8.0, -16.0, -24.0, -28.0]);
    onboarding.scroll(0.0, 0.0, ScrollPhase::Ended);
    onboarding.frame();
    assert_eq!(onboarding.index(), index + 2);
    let landed = onboarding.top("onboarding-active");
    onboarding.settle();
    assert_eq!(onboarding.top("onboarding-active"), landed, "the flick");
}

#[gpui::test]
fn a_sideways_swipe_and_a_short_drag_leave_the_section_in_place(cx: &mut TestAppContext) {
    let mut onboarding = Onboarding::on_layout(cx);
    let index = onboarding.index();
    let rest = onboarding.top("onboarding-active");
    onboarding.scroll(0.0, 0.0, ScrollPhase::MayBegin);
    onboarding.scroll(-14.0, -1.0, ScrollPhase::Began);
    for _ in 0..6 {
        onboarding.scroll(-14.0, -1.0, ScrollPhase::Changed);
    }
    assert_eq!(onboarding.top("onboarding-active"), rest);
    onboarding.scroll(0.0, 0.0, ScrollPhase::Ended);
    let mut drag = vec![-3.0; 10];
    drag.extend([2.0; 14]);
    onboarding.swipe(&drag);
    onboarding.scroll(0.0, 0.0, ScrollPhase::Ended);
    onboarding.settle();
    assert_eq!(onboarding.index(), index);
    assert!((onboarding.top("onboarding-active") - rest).abs() < 0.6);
}

#[gpui::test]
fn small_and_large_windows_hand_over_from_where_the_section_was(cx: &mut TestAppContext) {
    for size in [(760.0, 520.0), (1800.0, 1200.0)] {
        let mut onboarding = Onboarding::sized(cx, Some(size));
        let index = onboarding.index();
        onboarding.swipe(&[-3.0, -8.0, -16.0, -24.0, -28.0]);
        let next_top = onboarding.top("onboarding-peek-after");
        onboarding.scroll(0.0, 0.0, ScrollPhase::Ended);
        onboarding.frame();
        assert_eq!(onboarding.index(), index + 1, "{size:?}");
        let arrived = onboarding.top("onboarding-active");
        assert!(
            (arrived - next_top).abs() < 40.0,
            "{size:?}: {next_top} then {arrived}"
        );
        onboarding.settle();
        assert!(onboarding.top("onboarding-active") < arrived, "{size:?}");
    }
}

#[gpui::test]
fn a_section_taller_than_a_small_window_scrolls_inside_before_it_turns(cx: &mut TestAppContext) {
    let mut onboarding = Onboarding::sized(cx, Some((760.0, 480.0)));
    let room = f32::from(onboarding.bounds("onboarding-sections").size.height);
    let mut tall = false;
    for _ in 0..12 {
        if f32::from(onboarding.bounds("onboarding-active").size.height) > room {
            tall = true;
            break;
        }
        onboarding.visual.simulate_keystrokes("down");
        onboarding.settle();
    }
    assert!(tall, "some question is taller than a 480-point window");
    let index = onboarding.index();
    let rest = onboarding.top("onboarding-active");
    onboarding.swipe(&[-20.0; 5]);
    let inside = 100.0 * PROFILE_RATE;
    assert!((rest - onboarding.top("onboarding-active") - inside).abs() < 0.6);
    onboarding.scroll(0.0, 0.0, ScrollPhase::Ended);
    onboarding.settle();
    assert_eq!(onboarding.index(), index, "scrolling inside never turns");
    assert!((rest - onboarding.top("onboarding-active") - inside).abs() < 0.6);
}

#[gpui::test]
fn a_swipe_over_a_dimmed_neighbour_still_moves_the_sections(cx: &mut TestAppContext) {
    let mut onboarding = Onboarding::on_layout(cx);
    let rest = onboarding.top("onboarding-active");
    let peek = onboarding.bounds("onboarding-peek-before");
    let frame = onboarding.bounds("onboarding-sections");
    assert!(peek.bottom() > frame.origin.y + px(20.));
    let over = point(peek.center().x, frame.origin.y + px(10.));
    onboarding.stamp += Duration::from_millis(8);
    for (dy, phase) in [(-10.0, ScrollPhase::Began), (-10.0, ScrollPhase::Changed)] {
        onboarding.stamp += Duration::from_millis(8);
        onboarding.visual.simulate_event(ScrollEvent {
            position: over,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            gesture_phase: phase,
            timestamp: Some(onboarding.stamp),
            ..ScrollEvent::default()
        });
        onboarding.visual.run_until_parked();
    }
    assert!((rest - onboarding.top("onboarding-active") - 20.0 * PROFILE_RATE).abs() < 0.6);
}

#[gpui::test]
fn growing_the_glass_section_keeps_the_gap_on_the_first_frame(cx: &mut TestAppContext) {
    use crate::onboarding::flow::QuestionId;

    let mut onboarding = Onboarding::on_layout(cx);
    let previous = crate::look::liquid_glass_available();
    crate::look::note_liquid_glass_available(true);
    onboarding
        .handle
        .update(&mut onboarding.visual, |view, _, _| {
            let style = view
                .flow
                .questions_for(Step::Layout, &view.context())
                .iter()
                .position(|question| question.id == QuestionId::Style)
                .unwrap();
            view.flow.go_to(Step::Layout, style);
            view.flow
                .draft
                .insert("interfaceStyle".into(), "classic".into());
            view.flow
                .draft
                .insert("glassTintWithTheme".into(), false.into());
        })
        .unwrap();
    onboarding.settle();
    let mut height = onboarding.bounds("onboarding-active").size.height;
    for (key, value) in [
        ("interfaceStyle", serde_json::json!("glass")),
        ("glassTintWithTheme", serde_json::json!(true)),
    ] {
        onboarding
            .handle
            .update(&mut onboarding.visual, |view, _, _| {
                view.flow.draft.insert(key.into(), value);
            })
            .unwrap();
        onboarding.frame();
        let active = onboarding.bounds("onboarding-active");
        assert!(active.size.height > height);
        height = active.size.height;
        let gap = onboarding.bounds("onboarding-peek-after").top() - active.bottom();
        assert!((f32::from(gap) - GAP).abs() < 1.1, "{key}: {gap:?}");
        onboarding.settle();
    }
    crate::look::note_liquid_glass_available(previous);
}

#[gpui::test]
fn onboarding_views_leave_native_actions_available(cx: &mut TestAppContext) {
    use crate::chrome_slots::{self, Composition, Contribution, SlotId};
    use gpui::{div, prelude::*};

    let mut onboarding = Onboarding::on_layout(cx);
    let handle = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "plugin:reading",
                SlotId::OnboardingRoot,
                Composition::Replace,
                |_, _| {
                    div()
                        .w_full()
                        .h(px(60.))
                        .debug_selector(|| "reading-onboarding".into())
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    onboarding.settle();
    onboarding.bounds("reading-onboarding");
    onboarding.bounds("onboarding-actions");
    for step in [Step::SearchPrivacy, Step::Layout] {
        onboarding
            .handle
            .update(cx, |view, _, cx| {
                view.flow.go_to(step, 0);
                cx.notify();
            })
            .expect("open");
        onboarding.settle();
        assert_eq!(
            onboarding
                .visual
                .debug_bounds("reading-onboarding")
                .is_some(),
            step == Step::Layout
        );
        onboarding.bounds("onboarding-actions");
    }
    cx.update(|cx| handle.dispose(cx));
    onboarding.settle();
    assert!(
        onboarding
            .visual
            .debug_bounds("reading-onboarding")
            .is_none()
    );
    onboarding.bounds("onboarding-sections");
}

#[gpui::test]
fn moving_forward_from_the_pins_step_pins_the_chosen_apps(cx: &mut TestAppContext) {
    use crate::onboarding::flow::SetupMode;

    let mut onboarding = Onboarding::on_layout(cx);
    let pinned = onboarding
        .handle
        .update(&mut onboarding.visual, |view, window, cx| {
            view.flow.mode = SetupMode::Custom;
            view.flow.go_to(Step::Pins, 0);
            view.flow.extras.pins = Some(vec!["github".to_owned()]);
            view.key_forward(window, cx);
            view.host
                .store()
                .snapshot()
                .tabs
                .values()
                .any(|tab| tab.pin.is_some() && tab.url.contains("github.com"))
        })
        .unwrap();
    assert!(pinned);
}

#[gpui::test]
fn the_pin_button_pins_the_chosen_apps_in_the_open_window(cx: &mut TestAppContext) {
    use crate::onboarding::flow::SetupMode;

    let mut onboarding = Onboarding::on_layout(cx);
    let pinned = onboarding
        .handle
        .update(&mut onboarding.visual, |view, window, cx| {
            view.flow.mode = SetupMode::Quick;
            view.flow.go_to(Step::Pins, 0);
            view.flow.extras.pins = Some(vec!["gmail".to_owned()]);
            view.forward(window, cx);
            let state = view.host.store().snapshot();
            state
                .tabs
                .values()
                .filter(|tab| tab.pin.is_some() && tab.url.contains("mail.google.com"))
                .map(|tab| tab.window_id.clone())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(pinned.len(), 1);
}
