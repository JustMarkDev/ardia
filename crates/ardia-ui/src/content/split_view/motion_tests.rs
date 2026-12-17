use std::time::{Duration, Instant};

use ardia_state::model::Orientation;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, SplitId, TabId};
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, point};

use super::{LandingPresence, PaneDropSide};
use crate::sidebar::motion_clock;
use crate::tests::support::{Browser, SteppedClock, handle_of};
use crate::window::layout::Rect;

const STEP: Duration = Duration::from_millis(8);
const SETTLE: Duration = Duration::from_millis(1200);

#[derive(Clone, Debug)]
struct Frame {
    panes: [Bounds<Pixels>; 2],
    divider: Option<Bounds<Pixels>>,
    laid_out: [Option<(f32, f32)>; 2],
}

fn leak(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{tab}").into_boxed_str())
}

fn laid_out(b: &Browser, cx: &mut TestAppContext, tabs: &[TabId; 2]) -> [Option<(f32, f32)>; 2] {
    let window = b.handle.window_id();
    b.update(cx, |view, w, cx| {
        let scene = w.rendered_scene().flatten_groups();
        tabs.clone().map(|tab| {
            let id = view.natives.view_of(&tab, window, cx)?.id();
            let drawn = scene.attached_native_views().find(|n| n.id == id)?;
            Some((drawn.layout_size.width.0, drawn.layout_size.height.0))
        })
    })
}

fn frame(b: &Browser, cx: &mut TestAppContext, tabs: &[TabId; 2]) -> Frame {
    b.redraw(cx);
    let panes = [0, 1].map(|i| b.drawn(cx, leak("pane", &tabs[i])));
    Frame {
        panes,
        divider: b.bounds(cx, "split-handle-0"),
        laid_out: laid_out(b, cx, tabs),
    }
}

fn wait(cx: &mut TestAppContext, by: Duration) {
    motion_clock::advance(by);
    cx.executor().advance_clock(by);
}

fn tick(b: &Browser, cx: &mut TestAppContext, tabs: &[TabId; 2]) -> Frame {
    wait(cx, STEP);
    frame(b, cx, tabs)
}

fn run(b: &Browser, cx: &mut TestAppContext, tabs: &[TabId; 2], count: usize) -> Vec<Frame> {
    (0..count).map(|_| tick(b, cx, tabs)).collect()
}

fn page_pair(cx: &mut TestAppContext) -> (Browser, [TabId; 2]) {
    let b = Browser::open_with(cx, |host| host.enable_page_slots());
    let first = b.active();
    let second = b.new_tab(cx, "https://second.example");
    b.host
        .set_native_views(first.clone(), Some(handle_of(0x4600_0100)), None);
    b.host
        .set_native_views(second.clone(), Some(handle_of(0x4600_0120)), None);
    b.activate_tab(cx, &first);
    b.redraw(cx);
    (b, [first, second])
}

fn split_pair(cx: &mut TestAppContext, orientation: Orientation) -> (Browser, [TabId; 2], SplitId) {
    let (b, tabs) = page_pair(cx);
    b.act(
        cx,
        Action::SplitTabs {
            tabs: tabs.to_vec(),
            orientation,
        },
    );
    b.activate_tab(cx, &tabs[0]);
    b.redraw(cx);
    wait(cx, SETTLE);
    b.redraw(cx);
    let split = b
        .state()
        .split_of(tabs[0].as_str())
        .expect("a split")
        .id
        .clone();
    (b, tabs, split)
}

fn xs(frames: &[Frame], at: impl Fn(&Frame) -> f32) -> Vec<f32> {
    frames.iter().map(at).collect()
}

fn steady(values: &[f32], from: f32, to: f32) -> bool {
    let toward = (to - from).signum();
    values
        .windows(2)
        .all(|pair| (pair[1] - pair[0]) * toward >= -0.01)
}

fn largest_step(values: &[f32]) -> f32 {
    values
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max)
}

fn between(values: &[f32], from: f32, to: f32) -> usize {
    values
        .iter()
        .filter(|v| (**v - from).abs() > 0.5 && (**v - to).abs() > 0.5)
        .count()
}

fn moves_in_one_motion(name: &str, values: &[f32], from: f32, to: f32) {
    assert!((to - from).abs() > 20.0, "{name}: it moves, {from} to {to}");
    assert!(
        steady(values, from, to),
        "{name}: never turns back: {values:?}"
    );
    assert!(
        between(values, from, to) >= 4,
        "{name}: passes through frames between, not a cut: {values:?}"
    );
    assert!(
        largest_step(values) < 0.4 * (to - from).abs(),
        "{name}: no single frame carries it most of the way: {values:?}"
    );
    let last = values.last().copied().expect("frames");
    assert!(
        (last - to).abs() < 0.5,
        "{name}: lands where it rests: {last} vs {to}"
    );
}

fn progress(values: &[f32], from: f32, to: f32) -> Vec<f32> {
    values.iter().map(|v| (v - from) / (to - from)).collect()
}

fn right(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.x + b.size.width)
}

fn left(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.x)
}

fn centre_x(b: Option<Bounds<Pixels>>) -> f32 {
    b.map_or(f32::NAN, |b| f32::from(b.center().x))
}

fn distinct_layouts(frames: &[Frame], pane: usize) -> Vec<(f32, f32)> {
    let mut seen: Vec<(f32, f32)> = Vec::new();
    for size in frames.iter().filter_map(|f| f.laid_out[pane]) {
        if seen.last() != Some(&size) {
            seen.push(size);
        }
    }
    seen
}

fn resize(b: &Browser, cx: &mut TestAppContext, split: &SplitId, sizes: Vec<f64>) {
    b.act(
        cx,
        Action::ResizeSplit {
            split: split.clone(),
            sizes,
        },
    );
}

#[gpui::test]
fn resizing_a_split_moves_the_divider_and_both_pane_edges_on_one_eased_value(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let (b, tabs, split) = split_pair(cx, Orientation::Horizontal);
    let start = frame(&b, cx, &tabs);
    resize(&b, cx, &split, vec![0.3, 0.7]);
    let mut frames = vec![frame(&b, cx, &tabs)];
    frames.extend(run(&b, cx, &tabs, 60));
    wait(cx, SETTLE);
    let rest = frame(&b, cx, &tabs);
    let lead = xs(&frames, |f| right(f.panes[0]));
    let trail = xs(&frames, |f| left(f.panes[1]));
    let divider = xs(&frames, |f| centre_x(f.divider));
    moves_in_one_motion(
        "the left pane's edge",
        &lead,
        right(start.panes[0]),
        right(rest.panes[0]),
    );
    moves_in_one_motion(
        "the right pane's edge",
        &trail,
        left(start.panes[1]),
        left(rest.panes[1]),
    );
    moves_in_one_motion(
        "the divider",
        &divider,
        centre_x(start.divider),
        centre_x(rest.divider),
    );
    let curves = [
        progress(&lead, right(start.panes[0]), right(rest.panes[0])),
        progress(&trail, left(start.panes[1]), left(rest.panes[1])),
        progress(&divider, centre_x(start.divider), centre_x(rest.divider)),
    ];
    for (i, at) in curves[0].iter().enumerate() {
        assert!(
            (at - curves[1][i]).abs() < 0.02 && (at - curves[2][i]).abs() < 0.02,
            "frame {i}: the divider and both edges share one progress: {curves:?}"
        );
    }
    for pane in 0..2 {
        let sizes = distinct_layouts(&frames, pane);
        assert!(
            sizes.len() <= 2,
            "pane {pane}: the page is laid out at most twice, not every frame: {sizes:?}"
        );
    }
}

#[gpui::test]
fn evening_a_split_and_cancelling_a_divider_drag_glide_back(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, tabs, split) = split_pair(cx, Orientation::Horizontal);
    resize(&b, cx, &split, vec![0.3, 0.7]);
    wait(cx, SETTLE);
    let start = frame(&b, cx, &tabs);
    let shown = b
        .state()
        .split_of(tabs[0].as_str())
        .expect("a split")
        .as_ref()
        .clone();
    let even = super::evened(&shown, super::DividerKind::Root(0)).expect("an even");
    b.act(cx, even);
    let mut frames = vec![frame(&b, cx, &tabs)];
    frames.extend(run(&b, cx, &tabs, 60));
    wait(cx, SETTLE);
    let rest = frame(&b, cx, &tabs);
    let divider = xs(&frames, |f| centre_x(f.divider));
    moves_in_one_motion(
        "the evened divider",
        &divider,
        centre_x(start.divider),
        centre_x(rest.divider),
    );
}

#[gpui::test]
fn a_resize_that_lands_mid_motion_carries_on_from_where_the_divider_is(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, tabs, split) = split_pair(cx, Orientation::Horizontal);
    resize(&b, cx, &split, vec![0.3, 0.7]);
    let mut frames = run(&b, cx, &tabs, 8);
    let before = frames.last().cloned().expect("frames");
    resize(&b, cx, &split, vec![0.7, 0.3]);
    let after = frame(&b, cx, &tabs);
    assert!(
        (centre_x(after.divider) - centre_x(before.divider)).abs() < 0.5,
        "the divider carries on from {} instead of jumping to {}",
        centre_x(before.divider),
        centre_x(after.divider)
    );
    frames = vec![after];
    frames.extend(run(&b, cx, &tabs, 60));
    wait(cx, SETTLE);
    let rest = frame(&b, cx, &tabs);
    let divider = xs(&frames, |f| centre_x(f.divider));
    moves_in_one_motion(
        "the retargeted divider",
        &divider,
        centre_x(before.divider),
        centre_x(rest.divider),
    );
}

#[gpui::test]
fn reduce_motion_lands_a_resize_on_the_next_frame(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, tabs, split) = split_pair(cx, Orientation::Horizontal);
    cx.update(|cx| cx.set_reduce_motion(true));
    b.redraw(cx);
    resize(&b, cx, &split, vec![0.3, 0.7]);
    let first = frame(&b, cx, &tabs);
    wait(cx, SETTLE);
    let rest = frame(&b, cx, &tabs);
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!(
        (centre_x(first.divider) - centre_x(rest.divider)).abs() < 0.5,
        "with Reduce Motion the divider jumps to rest"
    );
}

#[gpui::test]
fn dragging_the_divider_follows_the_pointer_with_no_lag(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, tabs, _) = split_pair(cx, Orientation::Horizontal);
    let start = frame(&b, cx, &tabs);
    let grab = start.divider.expect("a divider").center();
    let mut visual = b.visual(cx);
    visual.simulate_mouse_move(grab, None, Modifiers::none());
    visual.simulate_mouse_down(grab, gpui::MouseButton::Left, Modifiers::none());
    let mut held = None;
    for dx in [10.0, 20.0, 60.0, 120.0] {
        let at = point(grab.x + gpui::px(dx), grab.y);
        visual.simulate_mouse_move(at, Some(gpui::MouseButton::Left), Modifiers::none());
        visual.run_until_parked();
        let now = centre_x(frame(&b, cx, &tabs).divider);
        let Some((pointer, divider)) = held else {
            if dx >= 20.0 {
                held = Some((dx, now));
            }
            continue;
        };
        assert!(
            (now - divider - (dx - pointer)).abs() < 2.0,
            "the divider moves with the pointer on the same frame at {dx}: {now} from {divider}"
        );
    }
    let end = point(grab.x + gpui::px(120.0), grab.y);
    visual.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn flipping_a_split_moves_each_pane_to_its_new_place(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, tabs, split) = split_pair(cx, Orientation::Horizontal);
    let start = frame(&b, cx, &tabs);
    b.act(cx, Action::FlipSplit { split });
    let mut frames = vec![frame(&b, cx, &tabs)];
    frames.extend(run(&b, cx, &tabs, 60));
    wait(cx, SETTLE);
    let rest = frame(&b, cx, &tabs);
    let width = |f: &Frame| f32::from(f.panes[0].size.width);
    let height = |f: &Frame| f32::from(f.panes[0].size.height);
    let top = |f: &Frame| f32::from(f.panes[1].origin.y);
    moves_in_one_motion(
        "the first pane's width",
        &xs(&frames, width),
        width(&start),
        width(&rest),
    );
    moves_in_one_motion(
        "the first pane's height",
        &xs(&frames, height),
        height(&start),
        height(&rest),
    );
    moves_in_one_motion(
        "the second pane's top",
        &xs(&frames, top),
        top(&start),
        top(&rest),
    );
}

#[gpui::test]
fn creating_a_split_slides_the_new_pane_in_from_the_trailing_edge(cx: &mut TestAppContext) {
    assert_split_creation(cx, false);
}

#[gpui::test]
fn creating_a_split_preserves_native_width_inside_the_linux_frame(cx: &mut TestAppContext) {
    let _linux =
        crate::tests::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux);
    assert_split_creation(cx, true);
}

fn assert_split_creation(cx: &mut TestAppContext, client_frame: bool) {
    let _clock = SteppedClock::start();
    let (b, tabs) = page_pair(cx);
    if client_frame {
        cx.simulate_window_decorations_change(
            b.handle.into(),
            gpui::Decorations::Client {
                tiling: gpui::Tiling::default(),
            },
        );
        b.redraw(cx);
        assert!(b.update(cx, |_, w, _| w.native_view_area().is_some()));
    }
    let page = b.drawn(cx, "page");
    b.act(
        cx,
        Action::SplitTabs {
            tabs: tabs.to_vec(),
            orientation: Orientation::Horizontal,
        },
    );
    b.activate_tab(cx, &tabs[0]);
    let mut frames = vec![frame(&b, cx, &tabs)];
    frames.extend(run(&b, cx, &tabs, 60));
    wait(cx, SETTLE);
    let rest = frame(&b, cx, &tabs);
    let first = &frames[0];
    assert!(
        (right(first.panes[0]) - right(page)).abs() < 1.0,
        "the page the split grows from still fills the card: {:?} vs {page:?}",
        first.panes[0]
    );
    assert!(
        left(first.panes[1]) >= right(page) - 1.0,
        "the new pane starts at the trailing edge: {:?}",
        first.panes[1]
    );
    let lead = xs(&frames, |f| right(f.panes[0]));
    let trail = xs(&frames, |f| left(f.panes[1]));
    moves_in_one_motion(
        "the first pane's edge",
        &lead,
        right(page),
        right(rest.panes[0]),
    );
    moves_in_one_motion(
        "the new pane's edge",
        &trail,
        right(page),
        left(rest.panes[1]),
    );
    for pane in 0..2 {
        let sizes = distinct_layouts(&frames, pane);
        assert!(
            sizes.len() <= 2,
            "pane {pane}: the page is laid out at most twice: {sizes:?}"
        );
    }
}

fn zone(x: f32) -> super::Landing {
    (Rect::new(x, 8.0, 300.0, 400.0), PaneDropSide::Right, false)
}

fn preview_x(presence: &LandingPresence, now: Instant) -> f32 {
    presence
        .visible(now)
        .map_or(f32::NAN, |((rect, _, _), _)| rect.x)
}

#[test]
fn the_drop_preview_glides_between_zones_instead_of_teleporting() {
    let _clock = SteppedClock::start();
    let mut presence = LandingPresence::default();
    let t0 = motion_clock::now();
    presence.aim(Some(zone(800.0)), t0);
    let shown = t0 + Duration::from_millis(400);
    presence.aim(Some(zone(800.0)), shown);
    assert!((preview_x(&presence, shown) - 800.0).abs() < 0.5);
    presence.aim(Some(zone(200.0)), shown);
    let xs: Vec<f32> = (0..40)
        .map(|i| {
            let now = shown + STEP * i;
            presence.aim(Some(zone(200.0)), now);
            preview_x(&presence, now)
        })
        .collect();
    assert!(
        (xs[0] - 800.0).abs() < 0.5,
        "the preview starts where it was, not at the new zone: {xs:?}"
    );
    moves_in_one_motion("the drop preview", &xs, 800.0, 200.0);
}

#[test]
fn a_fresh_drop_preview_appears_in_place_and_reduce_motion_skips_the_fade() {
    let _clock = SteppedClock::start();
    let mut presence = LandingPresence::default();
    let t0 = motion_clock::now();
    presence.aim(Some(zone(500.0)), t0);
    assert!((preview_x(&presence, t0 + STEP) - 500.0).abs() < 0.5);
    motion_clock::note_still(true);
    let mut still = LandingPresence::default();
    still.aim(Some(zone(500.0)), t0);
    let appear = still.visible(t0).map(|(_, appear)| appear);
    still.aim(None, t0);
    let gone = still.visible(t0);
    motion_clock::note_still(false);
    assert_eq!(
        appear,
        Some(1.0),
        "with Reduce Motion the preview shows at once"
    );
    assert!(
        gone.is_none(),
        "with Reduce Motion the preview goes at once"
    );
}

fn plate_alpha(b: &Browser, cx: &mut TestAppContext, tab: &TabId) -> f32 {
    let Some(bounds) = b.bounds(cx, leak("pane-handle", tab)) else {
        return 0.0;
    };
    let (quads, device) = b.update(cx, |_, w, _| (w.painted_quads(), w.scale_factor()));
    let near = |a: gpui::ScaledPixels, b: Pixels| (a.0 - f32::from(b) * device).abs() < 1.0;
    quads
        .into_iter()
        .filter(|q| {
            near(q.bounds.origin.x, bounds.origin.x)
                && near(q.bounds.size.width, bounds.size.width)
                && near(q.bounds.size.height, bounds.size.height)
        })
        .filter_map(|q| q.background.as_solid().map(|fill| fill.a))
        .fold(0.0, f32::max)
}

fn hover_at(b: &Browser, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
    let mut visual = b.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    b.redraw(cx);
}

#[gpui::test]
fn the_pane_handle_fades_out_and_back_in_from_where_it_is(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, tabs, _) = split_pair(cx, Orientation::Horizontal);
    b.patch(cx, SettingsPatch::new().set("addressBar", "sidebar"));
    wait(cx, SETTLE);
    b.redraw(cx);
    let split = b.drawn(cx, "split-view");
    let inside = |share: f32| {
        point(
            split.origin.x + split.size.width * share,
            split.origin.y + split.size.height * 0.5,
        )
    };
    hover_at(&b, cx, inside(0.25));
    wait(cx, SETTLE);
    b.redraw(cx);
    let full = plate_alpha(&b, cx, &tabs[0]);
    assert!(full > 0.0, "the hovered pane shows its handle");
    hover_at(&b, cx, inside(0.75));
    let leaving: Vec<f32> = (0..6)
        .map(|_| {
            wait(cx, STEP);
            b.redraw(cx);
            plate_alpha(&b, cx, &tabs[0]) / full
        })
        .collect();
    assert!(
        leaving[0] > 0.5,
        "the handle fades out instead of vanishing: {leaving:?}"
    );
    assert!(
        leaving.windows(2).all(|p| p[1] <= p[0] + 0.01),
        "the handle fades down steadily: {leaving:?}"
    );
    let left_at = *leaving.last().expect("frames");
    hover_at(&b, cx, inside(0.25));
    wait(cx, STEP);
    b.redraw(cx);
    let back = plate_alpha(&b, cx, &tabs[0]) / full;
    assert!(
        back >= left_at - 0.05,
        "the handle comes back from {left_at}, not from nothing: {back}"
    );
    wait(cx, SETTLE);
    b.redraw(cx);
    hover_at(&b, cx, inside(0.75));
    wait(cx, SETTLE);
    b.redraw(cx);
    assert!(
        b.bounds(cx, leak("pane-handle", &tabs[0])).is_none(),
        "once faded the handle is gone"
    );
}
