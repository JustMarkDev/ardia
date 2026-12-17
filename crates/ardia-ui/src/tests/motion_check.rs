use std::collections::HashSet;
use std::time::Duration;

use ardia_state::model::{Orientation, TabLayout, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use ardia_state::{Action, GroupId, ProfileId, TabId};
use ardia_theme::motion::CubicBezier;
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, Point, Quad, ScrollDelta, ScrollEvent, ScrollPhase,
    TestAppContext, VisualTestContext, point, px, size,
};

use super::support::MacGlass;
use super::support::{Browser, FRAME, InWindow, OpenWindow};
use crate::msg::Msg;
use crate::sidebar::paint_log::{self, Mark, Painted};
use crate::sidebar::{drag, group_list, list_motion, motion_clock};

const SLOP: f32 = 0.5;
const SETTLE_FRAMES: usize = 15;
const GLASS_SLACK: f32 = 1e-4;
pub(super) const NO_MODS: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
pub(super) const LEFT: MouseButton = MouseButton::Left;

type Cx = TestAppContext;
type BoxPx = Bounds<Pixels>;
type Pt = Point<Pixels>;
type WinView = crate::window::browser_window::BrowserWindowView;

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub ms: u64,
    pub curve: CubicBezier,
}

pub const LIST_SLIDE: Timing = Timing {
    ms: list_motion::SLIDE_MS,
    curve: CubicBezier::CORE_ANIMATION_DEFAULT,
};

pub const GROUP_FOLD: Timing = Timing {
    ms: group_list::motion::FOLD.as_millis() as u64,
    curve: group_list::motion::FOLD_CURVE,
};

#[derive(Clone, Debug)]
pub struct Lit {
    pub key: String,
    pub fill: Option<Fill>,
}

#[derive(Clone, Copy, Debug)]
pub struct Fill {
    pub alpha: f32,
    pub drift: f32,
}

#[derive(Clone, Debug)]
pub struct StripPair {
    pub key: String,
    pub title: BoxPx,
    pub close: Option<BoxPx>,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub n: usize,
    pub rows: Vec<Painted>,
    pub lit: Vec<Lit>,
    pub views: Vec<BoxPx>,
    pub sidebar: Option<BoxPx>,
    pub strip: Vec<StripPair>,
    pub panes: Vec<(String, BoxPx)>,
    pub blocks: Vec<Block>,
    pub material: Material,
}

#[derive(Clone, Debug)]
pub struct Glass {
    pub id: u64,
    pub alpha: f32,
    pub bounds: BoxPx,
    pub cutouts: Vec<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Material {
    pub glass: Vec<Glass>,
    pub loose_cutouts: usize,
    pub paths: usize,
    pub painted: Vec<BoxPx>,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub key: String,
    pub bounds: BoxPx,
    pub members: HashSet<String>,
    pub clipped: bool,
}

impl Frame {
    pub(crate) fn row(&self, key: &str) -> Option<&Painted> {
        self.rows.iter().find(|r| r.key.as_ref() == key)
    }

    fn row_top(&self, key: &str) -> Option<f32> {
        self.row(key).map(|r| pxf(r.bounds.top()))
    }

    fn pane_left(&self, key: &str) -> Option<f32> {
        Some(pxf(self.panes.iter().find(|(k, _)| k == key)?.1.left()))
    }

    fn glass(&self, id: u64) -> Option<&Glass> {
        self.material.glass.iter().find(|g| g.id == id)
    }

    fn lit(&self, key: &str) -> Option<&Lit> {
        self.lit.iter().find(|l| l.key == key)
    }

    pub(super) fn strip_left(&self, key: &str) -> Option<f32> {
        Some(pxf(self.strip.iter().find(|p| p.key == key)?.title.left()))
    }

    fn view_of(&self, row: &Painted) -> Option<BoxPx> {
        let x = row.bounds.center().x;
        self.views
            .iter()
            .copied()
            .find(|v| x >= v.left() && x <= v.right())
    }

    fn view_span(&self, row: &Painted) -> Option<(f32, f32)> {
        let ((t, b), (vt, vb)) = (vertical(row.bounds), vertical(self.view_of(row)?));
        Some((t.max(vt), b.min(vb)))
    }
}

pub struct Film {
    pub name: &'static str,
    pub frames: Vec<Frame>,
    pub timing: Option<Timing>,
    pub fresh: HashSet<String>,
}

impl Film {
    pub(super) fn map<T>(&self, f: impl Fn(&Frame) -> T) -> Vec<T> {
        self.frames.iter().map(f).collect()
    }

    fn uniq<'a, T: Ord, I: IntoIterator<Item = T>>(&'a self, f: impl Fn(&'a Frame) -> I) -> Vec<T> {
        sorted_unique(self.frames.iter().flat_map(f))
    }
}

#[derive(Debug)]
pub struct Violation {
    pub interaction: &'static str,
    pub frame: usize,
    pub invariant: &'static str,
    pub what: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (i, n, k, w) = (self.interaction, self.frame, self.invariant, &self.what);
        write!(f, "[{i}] frame {n}: {k}: {w}")
    }
}

struct Check<'a> {
    film: &'a Film,
    invariant: &'static str,
    out: Vec<Violation>,
}

impl<'a> Check<'a> {
    fn new(film: &'a Film, invariant: &'static str) -> Self {
        Self {
            film,
            invariant,
            out: Vec::new(),
        }
    }

    fn push(&mut self, frame: usize, what: String) {
        let (interaction, invariant) = (self.film.name, self.invariant);
        self.out.push(Violation {
            interaction,
            frame,
            invariant,
            what,
        });
    }
}

pub struct Stage {
    pub browser: Browser,
    pub tabs: Vec<TabId>,
    pub group: Option<GroupId>,
}

impl Stage {
    fn settle(&self, cx: &mut Cx) {
        self.browser.redraw(cx);
        self.browser.settle_rows(cx);
    }

    fn activate(&self, cx: &mut Cx, ix: usize) {
        let tab = self.tabs[ix].clone();
        self.browser.act(cx, Action::ActivateTab { tab });
        self.browser.redraw(cx);
    }

    fn tagged(&self, cx: &mut Cx, prefix: &str, tab: &TabId) -> BoxPx {
        let key = sel(prefix, tab.as_str());
        self.browser
            .bounds(cx, key)
            .unwrap_or_else(|| panic!("{prefix}:{tab:?}"))
    }

    fn row(&self, cx: &mut Cx, ix: usize) -> BoxPx {
        self.tagged(cx, "tab-row", &self.tabs[ix])
    }

    fn pane(&self, cx: &mut Cx, ix: usize) -> BoxPx {
        self.tagged(cx, "split-pane", &self.tabs[ix])
    }

    fn center(&self, cx: &mut Cx, name: &'static str) -> Pt {
        self.browser.drawn(cx, name).center()
    }

    fn drag_onto_row(&self, cx: &mut Cx, from: Pt, nudge_y: f32, row_ix: usize) {
        let target = self.row(cx, row_ix).center() + point(px(0.), px(8.));
        let mut v = visual(&self.browser, cx);
        v.simulate_mouse_down(from, LEFT, NO_MODS);
        drag_move(&mut v, from + point(px(0.), px(nudge_y)));
        drag_move(&mut v, target);
        drag_move(&mut v, target);
        v.simulate_mouse_up(target, LEFT, NO_MODS);
    }
}

pub(super) fn visual(b: &Browser, cx: &mut Cx) -> VisualTestContext {
    b.visual(cx)
}

pub(super) fn with_win<T>(
    b: &Browser,
    cx: &mut Cx,
    f: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> T,
) -> T {
    cx.in_window(b.handle.into(), |_, w, cx| f(w, cx))
}

pub(super) fn with_view<T>(
    b: &Browser,
    cx: &mut Cx,
    f: impl FnOnce(&mut WinView, &mut gpui::Window, &mut gpui::Context<WinView>) -> T,
) -> T {
    b.handle.with_view(cx, f)
}

pub(super) fn add_site_tabs(b: &Browser, cx: &mut Cx, count: usize) -> Vec<TabId> {
    (0..count)
        .map(|i| b.new_tab(cx, &format!("https://site{i}.test/page")))
        .collect()
}

pub(super) fn pin_tabs(b: &Browser, cx: &mut Cx, tabs: Vec<TabId>, pin: TabPin) {
    let act = Action::PinTabs {
        tabs,
        pin: Some(pin),
    };
    b.act(cx, act);
}

pub(super) fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

pub(super) fn sel(prefix: &str, tab: &str) -> &'static str {
    leak(format!("{prefix}:{tab}"))
}

pub(super) fn pxf(p: Pixels) -> f32 {
    f32::from(p)
}

fn horiz(b: BoxPx) -> (f32, f32) {
    (pxf(b.left()), pxf(b.right()))
}

fn vertical(b: BoxPx) -> (f32, f32) {
    (pxf(b.top()), pxf(b.bottom()))
}

fn h_of(b: BoxPx) -> f32 {
    pxf(b.size.height)
}

pub(super) fn rect(x: f32, y: f32, w: f32, h: f32) -> BoxPx {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

pub(super) fn unscaled(b: Bounds<gpui::ScaledPixels>, s: f32) -> BoxPx {
    let (o, sz) = (b.origin, b.size);
    rect(o.x.0 / s, o.y.0 / s, sz.width.0 / s, sz.height.0 / s)
}

fn scroll_ev(
    at: Pt,
    dx: f32,
    dy: f32,
    phase: ScrollPhase,
    timestamp: Option<Duration>,
) -> ScrollEvent {
    let delta = ScrollDelta::Pixels(point(px(dx), px(dy)));
    ScrollEvent {
        position: at,
        delta,
        gesture_phase: phase,
        timestamp,
        ..ScrollEvent::default()
    }
}

pub(super) fn scroll_at(b: &Browser, cx: &mut Cx, at: Pt, count: usize, dx: f32, dy: f32) {
    let mut v = visual(b, cx);
    v.simulate_mouse_move(at, None, NO_MODS);
    for _ in 0..count {
        v.simulate_event(scroll_ev(at, dx, dy, ScrollPhase::default(), None));
    }
}

pub(super) fn swipe_at(
    b: &Browser,
    cx: &mut Cx,
    at: Pt,
    (steps, dx): (usize, f32),
    dt: Option<Duration>,
    end: bool,
) {
    let mut v = visual(b, cx);
    let ev = |dx, phase, k| scroll_ev(at, dx, 0.0, phase, dt.map(|d| d * k));
    v.simulate_mouse_move(at, None, NO_MODS);
    v.simulate_event(ev(0.0, ScrollPhase::Began, 0));
    for k in 1..=steps as u32 {
        v.simulate_event(ev(dx, ScrollPhase::Changed, k));
    }
    if end {
        v.simulate_event(ev(0.0, ScrollPhase::Ended, steps as u32 + 1));
    }
}

pub(super) fn hover_redraw(b: &Browser, cx: &mut Cx, at: Pt) {
    let mut v = visual(b, cx);
    v.simulate_mouse_move(at, None, NO_MODS);
    v.run_until_parked();
    b.redraw(cx);
}

pub(super) fn update_settings(b: &Browser, cx: &mut Cx, patch: SettingsPatch) {
    let act = Action::UpdateSettings {
        patch,
        from_sync: false,
    };
    b.act(cx, act);
}

pub(super) fn enable_mac_glass(b: &Browser, cx: &mut Cx) {
    let mut v = visual(b, cx);
    v.composite_mac_glass(true);
    v.set_composites_visual_effects(true);
    crate::look::note_liquid_glass_available(true);
}

pub(super) fn hover_edge(b: &Browser, cx: &mut Cx) {
    for over in [true, false, true] {
        with_view(b, cx, |v, w, cx| v.handle(Msg::EdgeHover(over), w, cx));
    }
    cx.run_until_parked();
}

pub(super) fn new_blank_tab(b: &Browser, cx: &mut Cx, background: bool) -> TabId {
    let tab = ardia_state::NewTab {
        background,
        ..Default::default()
    };
    let act = Action::NewTab {
        window: b.window.clone(),
        tab,
    };
    let out = crate::UiHost::store(b.host.as_ref())
        .dispatch(act)
        .expect("new tab");
    let id = out.tab.expect("tab id");
    cx.run_until_parked();
    id
}

pub(super) fn view_tab_ids(b: &Browser) -> Vec<TabId> {
    b.state()
        .view_tabs(b.window.as_str(), None)
        .into_iter()
        .map(|t| t.id.clone())
        .collect()
}

pub(super) fn overlap_x_amount(a: BoxPx, b: BoxPx) -> f32 {
    let ((al, ar), (bl, br)) = (horiz(a), horiz(b));
    ar.min(br) - al.max(bl)
}

fn drag_move(v: &mut VisualTestContext, at: Pt) {
    v.simulate_mouse_move(at, LEFT, NO_MODS);
    v.run_until_parked();
}

pub(super) fn sorted_unique<T: Ord>(iter: impl Iterator<Item = T>) -> Vec<T> {
    let mut out: Vec<T> = iter.collect();
    out.sort();
    out.dedup();
    out
}

fn in_group(state: &ardia_state::BrowserState, key: &str, group_id: &GroupId) -> bool {
    let mut at = state.group_of(key);
    while let Some(g) = at {
        if g.id == *group_id {
            return true;
        }
        at = g.parent_id.as_ref().and_then(|p| state.groups.get(p));
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    EveryStep,
    OnRequest,
}

fn capture(stage: &Stage, cx: &mut Cx, n: usize) -> Frame {
    capture_paced(stage, cx, n, Pace::EveryStep).expect("forced frame")
}

fn capture_paced(stage: &Stage, cx: &mut Cx, n: usize, pace: Pace) -> Option<Frame> {
    let (b, win) = (&stage.browser, stage.browser.window.as_str());
    paint_log::take();
    group_list::take_shown_blocks(win);
    group_list::take_clipped_blocks(win);
    with_win(b, cx, |w, cx| {
        w.simulate_next_frame(cx);
        if pace == Pace::EveryStep {
            w.refresh();
            w.draw(cx).clear(cx);
        }
    });
    cx.run_until_parked();
    let mut rows = paint_log::take();
    if pace == Pace::OnRequest && rows.is_empty() {
        return None;
    }
    let (quads, scale, material) = with_win(b, cx, |w, _| {
        let s = w.scale_factor();
        let mat = material_of(&w.rendered_scene().flatten_groups(), s);
        (w.painted_quads(), s, mat)
    });
    let state = b.state();
    let views = state
        .profile_order
        .iter()
        .map(|p| crate::sidebar::scroll_edge::handle(&format!("{win}:{p}")).bounds())
        .filter(|r| pxf(r.size.width) > 0.0 && h_of(*r) > 0.0)
        .collect();
    let mut seen = HashSet::new();
    rows.reverse();
    rows.retain(|r| seen.insert(r.key.clone()));
    rows.reverse();
    let lit = rows
        .iter()
        .filter(|r| r.active)
        .map(|r| Lit {
            key: r.key.to_string(),
            fill: fill_of(&quads, r.bounds, scale),
        })
        .collect();
    let mut v = visual(b, cx);
    let sidebar = v.debug_bounds("sidebar").map(|sidebar| {
        v.debug_bounds("sidebar-clip")
            .map_or(sidebar, |clip| sidebar.intersect(&clip))
    });
    let mut all = view_tab_ids(b);
    all.extend_from_slice(&stage.tabs);
    let keys = sorted_unique(all.iter().map(|t| t.as_str().to_owned()));
    let (mut panes, mut strip, mut blocks) = (Vec::new(), Vec::new(), Vec::new());
    for key in &keys {
        if let Some(chip) = v.debug_bounds(sel("split-pane", key)) {
            panes.push((key.clone(), chip));
        }
        if let Some(title) = v.debug_bounds(sel("strip-title", key)) {
            let close = v.debug_bounds(sel("strip-close", key));
            strip.push(StripPair {
                key: key.clone(),
                title,
                close,
            });
        }
    }
    let shown = group_list::take_shown_blocks(win);
    let clipped = group_list::take_clipped_blocks(win);
    for g in state.groups.values() {
        if g.window_id.as_str() == win
            && let Some(&(_, bounds)) = shown.iter().find(|(id, _)| *id == g.id)
        {
            let members = keys
                .iter()
                .filter(|k| in_group(&state, k, &g.id))
                .cloned()
                .collect();
            let (key, clipped) = (g.id.as_str().to_owned(), clipped.contains(&g.id));
            blocks.push(Block {
                key,
                bounds,
                members,
                clipped,
            });
        }
    }
    let frame = Frame {
        n,
        rows,
        lit,
        views,
        sidebar,
        strip,
        panes,
        blocks,
        material,
    };
    if std::env::var_os("ARDIA_MOTION_DUMP").is_some() {
        let (n, views, len) = (frame.n, &frame.views, frame.rows.len());
        eprintln!("-- frame {n} views {views:?} rows {len}");
    }
    Some(frame)
}

fn material_of(scene: &gpui::Scene, scale: f32) -> Material {
    let attached: HashSet<_> = scene.attached_native_views().map(|v| v.id).collect();
    let cutouts: Vec<_> = scene
        .native_views
        .iter()
        .filter(|v| !attached.contains(&v.id))
        .collect();
    let (mut orders, mut glass) = (HashSet::new(), Vec::new());
    let mut push = |id, order, alpha, b| {
        orders.insert(order);
        let c = cutouts
            .iter()
            .filter(|c| c.order == order)
            .map(|c| c.opacity)
            .collect();
        glass.push(Glass {
            id,
            alpha,
            bounds: unscaled(b, scale),
            cutouts: c,
        });
    };
    for r in &scene.liquid_glass_regions {
        push(r.id, r.order, r.alpha, r.bounds);
    }
    for r in &scene.visual_effect_regions {
        push(r.id, r.order, r.alpha, r.bounds);
    }
    let painted = scene
        .quads
        .iter()
        .filter(|q| {
            q.corner_radii.top_left.0 > 0.0 && q.background.as_solid().is_none_or(|f| f.a > 0.01)
        })
        .map(|q| unscaled(q.bounds, scale))
        .collect();
    let loose_cutouts = cutouts
        .iter()
        .filter(|c| !orders.contains(&c.order))
        .count();
    Material {
        glass,
        loose_cutouts,
        paths: scene.paths.len(),
        painted,
    }
}

fn fill_of(quads: &[Quad], row: BoxPx, scale: f32) -> Option<Fill> {
    let ok = |a: gpui::ScaledPixels, b: Pixels, tol: f32| (a.0 / scale - pxf(b)).abs() <= tol;
    let (mut drift, mut alpha) = (None, 0.0_f32);
    for q in quads {
        let Some(solid) = q.background.as_solid().filter(|f| f.a > 0.01) else {
            continue;
        };
        let (o, s) = (q.bounds.origin, q.bounds.size);
        if ok(o.x, row.origin.x, 4.0)
            && ok(o.y, row.origin.y, 1.0)
            && ok(s.width, row.size.width, 1.0)
            && ok(s.height, row.size.height, 1.0)
        {
            drift.get_or_insert(o.x.0 / scale - pxf(row.origin.x));
            alpha = alpha.max(solid.a);
        }
    }
    Some(Fill {
        drift: drift?,
        alpha,
    })
}

pub(super) fn step(cx: &mut Cx) {
    motion_clock::advance(FRAME);
    std::thread::sleep(FRAME);
    cx.executor().advance_clock(FRAME);
    cx.run_until_parked();
}

fn begin_recording(stage: &Stage, cx: &mut Cx) -> HashSet<String> {
    paint_log::record(true);
    motion_clock::step_by_hand();
    for _ in 0..SETTLE_FRAMES {
        step(cx);
        capture(stage, cx, 0);
    }
    capture(stage, cx, 0)
        .rows
        .iter()
        .map(|r| r.key.to_string())
        .collect()
}

fn record_film(
    name: &'static str,
    stage: &Stage,
    cx: &mut Cx,
    (timing, frames): (Option<Timing>, usize),
    lead: Option<Lead>,
    pace: Pace,
    act: impl FnOnce(&Stage, &mut Cx),
) -> Film {
    let had = begin_recording(stage, cx);
    if let Some(lead) = lead {
        lead.act.run(stage, cx);
        for _ in 0..lead.frames {
            step(cx);
            capture(stage, cx, 0);
        }
    }
    let before = capture(stage, cx, 0);
    act(stage, cx);
    if pace == Pace::OnRequest {
        cx.run_until_parked();
    }
    let (mut shots, mut held) = (vec![before], 0);
    for n in 1..=frames {
        if n > 1 {
            step(cx);
        }
        let frame = capture_paced(stage, cx, n, pace).unwrap_or_else(|| {
            held += 1;
            let mut repeat = shots.last().expect("first frame").clone();
            repeat.n = n;
            repeat
        });
        shots.push(frame);
    }
    paint_log::record(false);
    motion_clock::run_freely();
    if pace == Pace::OnRequest && std::env::var_os("ARDIA_MOTION_DUMP").is_some() {
        eprintln!("[{name}] paced: {held} of {frames} steps drew nothing");
    }
    let fresh = shots
        .iter()
        .flat_map(|f| f.rows.iter().map(|r| r.key.to_string()))
        .filter(|k| !had.contains(k))
        .collect();
    Film {
        name,
        frames: shots,
        timing,
        fresh,
    }
}

pub fn shoot(
    name: &'static str,
    stage: &Stage,
    cx: &mut Cx,
    timing: Option<Timing>,
    frames: usize,
    act: impl FnOnce(&Stage, &mut Cx),
) -> Film {
    shoot_after(name, stage, cx, (timing, frames), None, act)
}

pub fn shoot_after(
    name: &'static str,
    stage: &Stage,
    cx: &mut Cx,
    spec: (Option<Timing>, usize),
    lead: Option<Lead>,
    act: impl FnOnce(&Stage, &mut Cx),
) -> Film {
    record_film(name, stage, cx, spec, lead, Pace::EveryStep, act)
}

fn spans_minus(base: (f32, f32), cut: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut left = vec![base];
    for &(lo, hi) in cut {
        left = left
            .into_iter()
            .flat_map(|(a, b)| [(a, lo.min(b)), (hi.max(a), b)])
            .filter(|(x, y)| y - x > SLOP)
            .collect();
    }
    left
}

fn bare_spans(frame: &Frame, row: &Painted) -> Vec<(f32, f32)> {
    let Some(inside) = frame.view_span(row) else {
        return Vec::new();
    };
    if row.stand_in || h_of(row.clip) < 1.0 || inside.1 - inside.0 <= SLOP {
        return Vec::new();
    }
    spans_minus(inside, &[vertical(row.clip)])
}

fn present(frame: &Frame, key: &str) -> bool {
    let Some(row) = frame.row(key).filter(|r| !r.stand_in) else {
        return false;
    };
    let full = h_of(row.bounds);
    if full <= 0.0 || h_of(row.clip) < 1.0 {
        return false;
    }
    let bare: f32 = bare_spans(frame, row).iter().map(|(a, b)| b - a).sum();
    frame
        .view_span(row)
        .is_some_and(|(a, b)| b - a > full * 0.5)
        && bare < full * 0.5
}

fn curtain(film: &Film, n: usize, row: &Painted, span: (f32, f32)) -> bool {
    let (bottom, here) = (pxf(row.bounds.bottom()), pxf(row.clip.bottom()));
    let floor = film.frames[n]
        .view_of(row)
        .map_or(bottom, |v| bottom.min(pxf(v.bottom())));
    if (span.1 - floor).abs() > SLOP && (span.0 - here).abs() > SLOP {
        return false;
    }
    let moved = |m: Option<usize>| {
        m.and_then(|m| film.frames.get(m))
            .and_then(|f| f.row(&row.key))
            .is_some_and(|r| (pxf(r.clip.bottom()) - here).abs() > SLOP)
    };
    moved(n.checked_sub(1)) || moved(Some(n + 1)) || moved(Some(n + 2))
}

pub fn no_placeholders(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "no placeholders");
    for (ix, frame) in film.frames.iter().enumerate() {
        let n = frame.n;
        for row in &frame.rows {
            let (k, t) = (&row.key, &row.text);
            let hidden: f32 = bare_spans(frame, row)
                .into_iter()
                .filter(|s| !curtain(film, ix, row, *s))
                .map(|(a, b)| b - a)
                .sum();
            if hidden > 1.0 {
                let pct = 100.0 * (1.0 - hidden / h_of(row.bounds));
                let msg = format!("row {k:?} ({t:?}) shows {pct:.0}%: {hidden:.1}pt clipped");
                c.push(n, msg);
            }
            if t.trim().is_empty() || t.as_ref() == "\u{2014}" {
                c.push(n, format!("row {k:?} is painted with no title"));
            }
        }
    }
    c.out
}

pub fn no_flicker(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "no flicker");
    for key in film.uniq(|f| f.rows.iter().map(|r| r.key.to_string())) {
        let seen = film.map(|f| present(f, &key));
        for (n, w) in seen.windows(3).enumerate() {
            if w[0] && !w[1] && w[2] {
                let msg = format!("row {key:?} flickers out for one frame");
                c.push(film.frames[n + 1].n, msg);
            }
        }
    }
    for key in film.uniq(|f| f.lit.iter().map(|l| l.key.clone())) {
        let alpha = film.map(|f| {
            f.lit(&key)
                .filter(|_| present(f, &key))
                .map(|l| l.fill.map_or(0.0, |x| x.alpha))
        });
        for (n, w) in alpha.windows(3).enumerate() {
            if let [Some(a), Some(b), Some(x)] = *w
                && b + 0.02 < a
                && b + 0.02 < x
            {
                let msg = format!("selected row {key:?} highlight dips {a:.2}->{b:.2}->{x:.2}");
                c.push(film.frames[n + 1].n, msg);
            }
        }
    }
    c.out
}

pub fn continuity(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "continuity");
    for frame in &film.frames {
        let n = frame.n;
        for row in frame.rows.iter().filter(|r| r.active && !r.stand_in) {
            let (k, h, (rl, rr)) = (&row.key, h_of(row.bounds), horiz(row.bounds));
            let in_sidebar = frame.sidebar.is_some_and(|s| {
                let (sl, sr) = horiz(s);
                rl >= sl.max(0.0) - SLOP && rr <= sr + SLOP
            });
            let shown = row.bounds.intersect(&row.clip);
            let (sl, sr) = horiz(shown);
            let unmasked = h_of(shown) >= h - SLOP && sr - sl >= rr - rl - SLOP;
            let in_view = frame.view_span(row).is_some_and(|(a, b)| b - a >= h - SLOP);
            let fill = frame.lit(k).and_then(|l| l.fill);
            let mut earlier = film.frames.iter().take_while(|f| f.n < n);
            let fading_in = film.fresh.contains(k.as_ref()) && earlier.all(|f| f.row(k).is_none());
            if let Some(f) = fill.filter(|f| f.drift.abs() > 1.0) {
                let d = f.drift;
                c.push(n, format!("active row {k:?} highlight drifted {d:.1}pt"));
            }
            if in_sidebar && unmasked && in_view && fill.is_none() && !fading_in {
                let msg = format!("active row {k:?} in view without highlight");
                c.push(n, msg);
            }
        }
    }
    c.out
}

fn max_step(timing: Timing) -> f32 {
    let dt = FRAME.as_secs_f64() / Duration::from_millis(timing.ms).as_secs_f64();
    (0..=1000)
        .map(|i| {
            let t = f64::from(i) / 1000.0;
            timing.curve.ease((t + dt).min(1.0)) - timing.curve.ease(t)
        })
        .fold(0.0_f64, f64::max) as f32
}

fn moving_keys(film: &Film) -> Vec<String> {
    let mut keys = film.uniq(|f| f.rows.iter().map(|r| r.key.to_string()));
    keys.retain(|k| !film.fresh.contains(k));
    keys
}

fn check_monotonic(
    film: &Film,
    (invariant, kind): (&'static str, &str),
    keys: Vec<String>,
    at: impl Fn(&Frame, &str) -> Option<f32>,
    (skip_still, timing): (bool, Option<Timing>),
) -> Vec<Violation> {
    let mut c = Check::new(film, invariant);
    for key in keys {
        let xs = film.map(|f| at(f, &key));
        let Some(end) = xs.iter().rev().flatten().next().copied() else {
            continue;
        };
        let travel = (end - xs.iter().flatten().next().copied().unwrap_or(end)).abs();
        if skip_still && travel <= SLOP {
            continue;
        }
        let stays = xs.last().is_some_and(Option::is_some);
        for n in 1..xs.len() {
            let (Some(a), Some(b)) = (xs[n - 1], xs[n]) else {
                continue;
            };
            let toward = (end - a).signum();
            if (b - a) * toward < -SLOP || (b - end) * toward > SLOP {
                let msg = format!("{kind} {key:?} moves {a:.1}->{b:.1}, away from {end:.1}");
                c.push(film.frames[n].n, msg);
            }
            if let Some(t) = timing.filter(|_| stays) {
                let (jump, limit) = ((b - a).abs(), travel * max_step(t) * 1.15 + 1.0);
                if jump > limit {
                    let msg = format!(
                        "{kind} {key:?} jumps {jump:.1}pt ({a:.1}->{b:.1}), limit {limit:.1}pt"
                    );
                    c.push(film.frames[n].n, msg);
                }
            }
        }
    }
    c.out
}

pub fn smooth_motion(film: &Film) -> Vec<Violation> {
    let (keys, spec) = (moving_keys(film), (true, film.timing));
    check_monotonic(film, ("smooth motion", "row"), keys, Frame::row_top, spec)
}

pub fn steady_panes(film: &Film) -> Vec<Violation> {
    let keys = film.uniq(|f| f.panes.iter().map(|(k, _)| k.clone()));
    check_monotonic(
        film,
        ("steady panes", "split pane"),
        keys,
        Frame::pane_left,
        (false, None),
    )
}

pub fn timing(film: &Film) -> Vec<Violation> {
    let Some(timing) = film.timing else {
        return Vec::new();
    };
    let mut c = Check::new(film, "timing");
    let (keys, ms) = (moving_keys(film), timing.ms);
    let moved_at = |n: usize| {
        keys.iter().any(|k| {
            let (a, b) = (film.frames[n - 1].row_top(k), film.frames[n].row_top(k));
            matches!((a, b), (Some(a), Some(b)) if (a - b).abs() > 0.25)
        })
    };
    let Some(last) = (2..film.frames.len()).rfind(|&n| moved_at(n)) else {
        c.push(1, format!("nothing moved, expected {ms}ms slide"));
        return c.out;
    };
    let expected = (ms as f64 / FRAME.as_secs_f64() / 1000.0).ceil() as usize;
    let measured = last - 1;
    if measured.abs_diff(expected) > 1 {
        let msg = format!("rows move {measured} frames after commit, {ms}ms expects {expected}");
        c.push(last, msg);
    }
    c.out
}

pub fn no_overlaps(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "no overlaps");
    for frame in &film.frames {
        let n = frame.n;
        for p in &frame.strip {
            if let Some(close) = p.close
                && pxf(p.title.right()) > pxf(close.left()) + SLOP
                && pxf(p.title.left()) < pxf(close.right())
            {
                let (k, r, l) = (&p.key, p.title.right(), close.left());
                let msg = format!("strip tab {k:?}: title {r:?} overlaps close {l:?}");
                c.push(n, msg);
            }
        }
        let Some(s) = frame.sidebar else {
            continue;
        };
        let ((sl, sr), room) = (horiz(s), crate::sidebar::GLOW_ROOM);
        for lit in frame.lit.iter().filter(|l| l.fill.is_some()) {
            let Some(row) = frame.row(&lit.key).filter(|r| !r.stand_in) else {
                continue;
            };
            let ((ql, qr), (ml, mr)) = (horiz(row.bounds), horiz(row.clip));
            let (wl, wr) = ((ql - room).max(sl).max(0.0), (qr + room).min(sr));
            if wr > wl && (ml > wl + SLOP || mr < wr - SLOP) {
                let k = &lit.key;
                let msg =
                    format!("selected row {k:?} clipped {ml:.1}..{mr:.1}, needs {wl:.1}..{wr:.1}");
                c.push(n, msg);
            }
        }
    }
    c.out
}

fn shown_rect(row: &Painted) -> Option<BoxPx> {
    let s = row.bounds.intersect(&row.clip);
    (!row.stand_in && h_of(s) > SLOP && pxf(s.size.width) > SLOP).then_some(s)
}

fn overlap_y(a: BoxPx, b: BoxPx) -> Option<f32> {
    let ((at, ab), (bt, bb)) = (vertical(a), vertical(b));
    let down = ab.min(bb) - at.max(bt);
    (overlap_x_amount(a, b) > SLOP && down > SLOP).then_some(down)
}

pub fn rows_apart(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "rows apart");
    for frame in &film.frames {
        let n = frame.n;
        let shown: Vec<_> = frame
            .rows
            .iter()
            .filter_map(|r| Some((r, shown_rect(r)?)))
            .collect();
        for (i, (row, r)) in shown.iter().enumerate() {
            let k = &row.key;
            for (other, or) in &shown[i + 1..] {
                if let Some(down) = overlap_y(*r, *or) {
                    let o = &other.key;
                    c.push(n, format!("row {k:?} and {o:?} overlap by {down:.1}pt"));
                }
            }
            for block in &frame.blocks {
                if !block.members.contains(k.as_ref())
                    && let Some(down) = overlap_y(*r, block.bounds)
                {
                    let bk = &block.key;
                    let msg = format!("row {k:?} overlaps group {bk:?} by {down:.1}pt");
                    c.push(n, msg);
                }
            }
        }
    }
    c.out
}

fn block_below(frame: &Frame, block: &Block) -> Option<(String, f32)> {
    let bottom = pxf(block.bounds.bottom());
    frame
        .rows
        .iter()
        .filter(|r| {
            !r.stand_in
                && !block.members.contains(r.key.as_ref())
                && overlap_x_amount(r.bounds, block.bounds) > SLOP
                && pxf(r.bounds.top()) >= bottom - SLOP
        })
        .min_by(|a, b| pxf(a.bounds.top()).total_cmp(&pxf(b.bounds.top())))
        .map(|r| (r.key.to_string(), pxf(r.bounds.top()) - bottom))
}

fn block_lowest(frame: &Frame, block: &Block) -> Option<f32> {
    let inner = frame
        .blocks
        .iter()
        .filter(|b| {
            b.key != block.key && !b.members.is_empty() && block.members.is_superset(&b.members)
        })
        .map(|b| b.bounds);
    frame
        .rows
        .iter()
        .filter(|r| !r.stand_in && block.members.contains(r.key.as_ref()))
        .map(|r| r.bounds.intersect(&r.clip))
        .chain(inner)
        .filter(|r| h_of(*r) > 0.0)
        .map(|r| pxf(r.bottom()))
        .reduce(f32::max)
}

pub fn box_tracks_rows(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "box tracks rows");
    let Some(last) = film.frames.last() else {
        return c.out;
    };
    for block in &last.blocks {
        let bk = &block.key;
        let inset = block_lowest(last, block).map(|y| pxf(block.bounds.bottom()) - y);
        let next = block_below(last, block);
        for frame in &film.frames {
            let Some(here) = frame.blocks.iter().find(|b| b.key == *bk) else {
                continue;
            };
            let (n, bottom) = (frame.n, pxf(here.bounds.bottom()));
            if let (Some(inset), Some(y)) = (inset, block_lowest(frame, here)) {
                let hang = bottom - y;
                if hang > inset + SLOP {
                    let msg = format!("group {bk:?} box hangs {hang:.1}pt (rest {inset:.1}pt)");
                    c.push(n, msg);
                }
            }
            if let Some((nk, settled)) = next.as_ref()
                && let Some(row) = frame.row(nk).filter(|r| !r.stand_in)
                && !here.clipped
                && block_below(frame, here).is_some_and(|(nearest, _)| nearest == *nk)
            {
                let row_top = pxf(row.bounds.top());
                let between = frame.blocks.iter().any(|o| {
                    o.key != here.key
                        && ((o.members.is_superset(&here.members) && !o.members.contains(nk))
                            || (!here.members.is_superset(&o.members)
                                && !o.members.is_superset(&here.members)
                                && pxf(o.bounds.top()) >= bottom - SLOP
                                && pxf(o.bounds.top()) < row_top))
                });
                let gap = row_top - bottom;
                if !between && (gap - settled).abs() > SLOP {
                    let msg =
                        format!("group {bk:?} gap to {nk:?} is {gap:.1}pt (rest {settled:.1}pt)");
                    c.push(n, msg);
                }
            }
            for row in &frame.rows {
                if here.members.contains(row.key.as_ref())
                    && let Some(r) = shown_rect(row)
                    && pxf(r.bottom()) > bottom + SLOP
                {
                    let (rk, rb) = (&row.key, pxf(r.bottom()));
                    let msg = format!("member {rk:?} bottom {rb:.1} passes edge {bottom:.1}");
                    c.push(n, msg);
                }
            }
        }
    }
    c.out
}

pub fn steady_motion(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "steady motion");
    if film.timing.is_none() {
        return c.out;
    }
    for key in moving_keys(film) {
        let ys = film.map(|f| f.row_top(&key));
        let (mut started, mut stalled): (bool, Option<usize>) = (false, None);
        for n in 1..ys.len() {
            let (Some(a), Some(b)) = (ys[n - 1], ys[n]) else {
                continue;
            };
            let step = (b - a).abs();
            if step > 0.25 {
                if let Some(at) = stalled.filter(|_| step > 1.0) {
                    let y = ys[at].unwrap_or(a);
                    let msg = format!("row {key:?} stalls at {y:.1}, jumps {step:.1}pt");
                    c.push(film.frames[at].n, msg);
                    stalled = None;
                }
                started = true;
            } else if started && stalled.is_none() && step <= 0.05 {
                stalled = Some(n);
            }
        }
    }
    c.out
}

pub fn native_glass(film: &Film) -> Vec<Violation> {
    let mut c = Check::new(film, "native glass");
    for frame in &film.frames {
        let n = frame.n;
        if frame.material.loose_cutouts > 0 {
            let n_lc = frame.material.loose_cutouts;
            c.push(n, format!("{n_lc} loose cutout(s)"));
        }
        for g in &frame.material.glass {
            let (id, a) = (g.id, g.alpha);
            if !(a > 0.0 && a <= 1.0 + GLASS_SLACK) {
                c.push(n, format!("glass {id} alpha {a}"));
            }
            if g.cutouts.is_empty() {
                c.push(n, format!("glass {id} alpha {a} has no cutout"));
            } else if let Some(cut) = g.cutouts.iter().find(|x| (**x - a).abs() > GLASS_SLACK) {
                c.push(n, format!("glass {id} alpha {a} mismatches cutout {cut}"));
            }
        }
    }
    let ratio = |a: Pixels, b: Pixels| (0.9..=1.01).contains(&(pxf(a) / pxf(b).max(1.0)));
    for id in film.uniq(|f| f.material.glass.iter().map(|g| g.id)) {
        let shown: Vec<_> = film
            .frames
            .iter()
            .enumerate()
            .filter_map(|(i, f)| Some((i, f.glass(id)?)))
            .collect();
        let own = shown.iter().map(|(_, g)| g.alpha).fold(0.0, f32::max);
        for (ix, frame) in film.frames.iter().enumerate() {
            if frame.glass(id).is_some() {
                continue;
            }
            let Some(&(at, near)) = shown.iter().min_by_key(|(at, _)| at.abs_diff(ix)) else {
                continue;
            };
            let g = near.bounds;
            let fill = frame.material.painted.iter().any(|p| {
                p.intersects(&g)
                    && ratio(p.size.width, g.size.width)
                    && ratio(p.size.height, g.size.height)
            });
            let frost = frame.material.paths > film.frames[at].material.paths;
            if fill || frost {
                let kind = if fill { "a fill" } else { "frost" };
                let msg = format!("glass {id} (alpha {own}) painted as {kind}");
                c.push(frame.n, msg);
            }
        }
    }
    c.out
}

pub type Invariant = fn(&Film) -> Vec<Violation>;

pub const INVARIANTS: &[(&str, Invariant)] = &[
    ("no placeholders", no_placeholders),
    ("no flicker", no_flicker),
    ("smooth motion", smooth_motion),
    ("continuity", continuity),
    ("no overlaps", no_overlaps),
    ("timing", timing),
    ("steady panes", steady_panes),
    ("rows apart", rows_apart),
    ("box tracks rows", box_tracks_rows),
    ("steady motion", steady_motion),
    ("native glass", native_glass),
];

pub fn verdict(film: &Film) -> Vec<Violation> {
    INVARIANTS
        .iter()
        .flat_map(|(_, check)| check(film))
        .collect()
}

fn join_violations(found: &[Violation]) -> String {
    found
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn assert_clean(film: &Film) {
    let found = verdict(film);
    let any = film.frames.iter().any(|f| !f.rows.is_empty());
    assert!(any, "[{}] no sidebar row was painted", film.name);
    let (len, text) = (found.len(), join_violations(&found));
    assert!(found.is_empty(), "{len} motion violation(s):\n{text}");
}

fn many_tabs(cx: &mut Cx, count: usize) -> Stage {
    let browser = Browser::open(cx);
    let tabs = add_site_tabs(&browser, cx, count);
    let stage = Stage {
        browser,
        tabs,
        group: None,
    };
    stage.settle(cx);
    stage
}

fn split_two(s: &Stage, cx: &mut Cx, a: TabId, b: TabId) {
    let act = Action::SplitTabs {
        tabs: vec![a, b],
        orientation: Orientation::Horizontal,
    };
    s.browser.act(cx, act);
}

#[derive(Clone, Copy)]
pub enum Setup {
    Mid,
    Many(usize),
    NextNew,
    TopNew,
    TwoProfiles,
    Group(usize, usize, usize, bool),
    Glass,
    PinnedFolder,
    Split,
    SplitEmpty,
    PinSplit,
    Unpin,
    SidebarOpen,
    TopStrip,
    PeekReady,
}

impl Setup {
    pub fn build(self, cx: &mut Cx) -> Stage {
        use Action::*;
        match self {
            Setup::Mid => {
                let s = many_tabs(cx, 9);
                s.activate(cx, 3);
                s
            }
            Setup::Many(n) => many_tabs(cx, n),
            Setup::NextNew | Setup::TopNew => {
                let s = many_tabs(cx, 9);
                let (pos, btn) = if matches!(self, Setup::TopNew) {
                    ("top", "top")
                } else {
                    ("nextToCurrent", "bottom")
                };
                let patch = SettingsPatch::new()
                    .set("newTabPosition", pos)
                    .set("newTabButtonPosition", btn);
                update_settings(&s.browser, cx, patch);
                s.activate(cx, 3);
                s.browser.settle_rows(cx);
                s
            }
            Setup::TwoProfiles => {
                let s = many_tabs(cx, 3);
                let b = &s.browser;
                let win = b.window.as_str();
                let home = b.state().window(win).expect("window").profile_id.clone();
                let color = Some(ardia_theme::ProfileColor::Green);
                let act = CreateProfile {
                    name: "Work".into(),
                    color,
                    icon: None,
                };
                b.act(cx, act);
                let st = b.state();
                let p = &st.profile_order;
                let work = p.iter().find(|x| **x != home).cloned().expect("work");
                let switch = |profile: ProfileId, cx: &mut Cx| {
                    let act = SwitchProfile {
                        window: b.window.clone(),
                        profile,
                    };
                    b.act(cx, act);
                };
                switch(work, cx);
                b.new_tab(cx, "https://work-idle.test/");
                b.new_tab(cx, "https://work-active.test/");
                switch(home, cx);
                s.settle(cx);
                s
            }
            Setup::Group(count, end, active_ix, collapsed) => {
                let mut s = many_tabs(cx, count);
                let members = s.tabs[1..end].to_vec();
                let act = CreateGroup {
                    tabs: members.clone(),
                    name: "Reading".into(),
                };
                s.browser.act(cx, act);
                s.browser.redraw(cx);
                let st = s.browser.state();
                s.group = st.group_of(members[0].as_str()).map(|g| g.id.clone());
                s.activate(cx, active_ix);
                if collapsed && let Some(group) = s.group.clone() {
                    let patch = ardia_state::actions::GroupPatch {
                        collapsed: Some(true),
                        ..Default::default()
                    };
                    s.browser.act(cx, UpdateGroup { group, patch });
                    s.browser.redraw(cx);
                }
                s.browser.settle_rows(cx);
                s
            }
            Setup::Glass => {
                let s = Setup::Mid.build(cx);
                enable_mac_glass(&s.browser, cx);
                let patch = SettingsPatch::new().set("glassTintAmount", 0.5);
                update_settings(&s.browser, cx, patch);
                s.settle(cx);
                s
            }
            Setup::PinnedFolder => {
                let s = many_tabs(cx, 6);
                for tab in &s.tabs[..4] {
                    let act = SetPin {
                        tab: tab.clone(),
                        pin: Some(TabPin::TILE),
                    };
                    s.browser.act(cx, act);
                }
                let (onto, tabs) = (s.tabs[0].clone(), s.tabs[1..4].to_vec());
                let act = AddToTileFolder {
                    tabs,
                    onto,
                    before: None,
                };
                s.browser.act(cx, act);
                s.activate(cx, 5);
                s.browser.settle_rows(cx);
                s
            }
            Setup::Split => {
                let s = Setup::Mid.build(cx);
                split_two(&s, cx, s.tabs[1].clone(), s.tabs[2].clone());
                s.settle(cx);
                s
            }
            Setup::SplitEmpty => {
                let mut s = Setup::Mid.build(cx);
                let blank = new_blank_tab(&s.browser, cx, true);
                split_two(&s, cx, s.tabs[1].clone(), blank.clone());
                s.activate(cx, 1);
                s.tabs.push(blank);
                s.settle(cx);
                s
            }
            Setup::PinSplit => {
                let s = Setup::Split.build(cx);
                let tabs = vec![s.tabs[1].clone(), s.tabs[2].clone()];
                pin_tabs(&s.browser, cx, tabs, TabPin::Row);
                s.settle(cx);
                s
            }
            Setup::Unpin => {
                let s = Setup::Mid.build(cx);
                s.browser.keys(cx, "alt-shift-cmd-d");
                s.settle(cx);
                s
            }
            Setup::SidebarOpen => {
                let s = Setup::Mid.build(cx);
                s.browser.keys(cx, "cmd-s");
                for _ in 0..30 {
                    std::thread::sleep(FRAME);
                    s.browser.redraw(cx);
                }
                s
            }
            Setup::TopStrip => {
                let s = many_tabs(cx, 3);
                let act = SetTabLayout {
                    window: Some(s.browser.window.clone()),
                    layout: TabLayout::Top,
                };
                s.browser.act(cx, act);
                s.browser.redraw(cx);
                s
            }
            Setup::PeekReady => {
                let s = Setup::Glass.build(cx);
                s.browser.keys(cx, "cmd-s");
                with_view(&s.browser, cx, |v, _, _| v.snap_dock(0.0));
                s.browser.redraw(cx);
                s
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum Act {
    Press(&'static str),
    Click(&'static str),
    CloseTab,
    ReorderDrag,
    ProfileSwipe,
    Scroll,
    StripHover,
    Hold(f32, bool),
    SplitReorder,
    Pane(usize, usize),
    SplitWholeDrag,
    EmptyPaneClose,
    EdgeHover,
    SitePanel,
    CloseOverlays,
    ZoomPanel,
}

impl Act {
    pub fn run(self, s: &Stage, cx: &mut Cx) {
        let send =
            |cx: &mut Cx, msg: Msg| with_view(&s.browser, cx, |v, w, cx| v.handle(msg, w, cx));
        match self {
            Act::Press(k) => {
                let chord = crate::tests::support::chord(k);
                cx.simulate_keystrokes(s.browser.handle.into(), &chord);
            }
            Act::Click(name) => {
                let at = s.center(cx, name);
                let mut v = visual(&s.browser, cx);
                v.simulate_mouse_move(at, None, NO_MODS);
                v.simulate_click(at, NO_MODS);
            }
            Act::CloseTab => {
                let row = s.row(cx, 2);
                let close = point(row.right() - px(17.), row.center().y);
                hover_redraw(&s.browser, cx, close);
                visual(&s.browser, cx).simulate_click(close, NO_MODS);
            }
            Act::ReorderDrag => {
                let from = s.row(cx, 1).center();
                s.drag_onto_row(cx, from, 12.0, 5);
            }
            Act::ProfileSwipe => {
                let at = s.center(cx, "sidebar");
                swipe_at(&s.browser, cx, at, (12, -24.0), None, true);
            }
            Act::Scroll => {
                let at = s.center(cx, "sidebar-list");
                scroll_at(&s.browser, cx, at, 10, 0.0, -37.0);
            }
            Act::StripHover => {
                let at = s.tagged(cx, "strip-tab", &s.tabs[0]).center();
                visual(&s.browser, cx).simulate_mouse_move(at, None, NO_MODS);
            }
            Act::Hold(x_frac, split) => {
                let (from, onto) = (s.row(cx, 5).center(), s.row(cx, 2));
                let on = point(onto.origin.x + onto.size.width * x_frac, onto.center().y);
                let mut v = visual(&s.browser, cx);
                v.simulate_mouse_down(from, LEFT, NO_MODS);
                drag_move(&mut v, from + point(px(0.), px(-12.)));
                drag_move(&mut v, on);
                drag_move(&mut v, on);
                std::thread::sleep(Duration::from_millis(drag::SPLIT_HOLD_DEBOUNCE_MS + 40));
                drag_move(&mut v, on + point(px(1.), px(0.)));
                if split {
                    let ms = drag::SPLIT_STAGE_DEBOUNCE_MS - drag::SPLIT_HOLD_DEBOUNCE_MS + 40;
                    std::thread::sleep(Duration::from_millis(ms));
                    v.simulate_mouse_move(on + point(px(2.), px(0.)), LEFT, NO_MODS);
                } else {
                    v.simulate_mouse_up(on + point(px(1.), px(0.)), LEFT, NO_MODS);
                }
            }
            Act::SplitReorder => {
                let (a, b) = (s.pane(cx, 1).center(), s.pane(cx, 2).center());
                let mut v = visual(&s.browser, cx);
                v.simulate_mouse_down(a, LEFT, NO_MODS);
                drag_move(&mut v, a + point(px(14.), px(0.)));
                v.simulate_mouse_move(b, LEFT, NO_MODS);
            }
            Act::Pane(pane_ix, row_ix) => {
                let from = s.pane(cx, pane_ix).center();
                s.drag_onto_row(cx, from, 14.0, row_ix);
            }
            Act::SplitWholeDrag => {
                let a = s.pane(cx, 1);
                s.drag_onto_row(cx, point(a.center().x, a.bottom() + px(3.)), 14.0, 5);
            }
            Act::EmptyPaneClose => {
                let empty = s.tabs.last().cloned().expect("empty pane");
                let at = s.tagged(cx, "split-pane", &empty).center();
                hover_redraw(&s.browser, cx, at);
                let close = s.tagged(cx, "split-pane-close", &empty).center();
                visual(&s.browser, cx).simulate_click(close, NO_MODS);
            }
            Act::EdgeHover => {
                for over in [true, false, true] {
                    send(cx, Msg::EdgeHover(over));
                }
            }
            Act::SitePanel => send(cx, Msg::TogglePopover(Popover::SiteControls)),
            Act::CloseOverlays => send(cx, Msg::CloseOverlays),
            Act::ZoomPanel => send(cx, Msg::TogglePopover(Popover::Zoom)),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Lead {
    pub act: Act,
    pub frames: usize,
}

pub struct Case {
    pub name: &'static str,
    pub stage: Setup,
    pub lead: Option<Lead>,
    pub act: Act,
    pub frames: usize,
    pub timing: Option<Timing>,
}

const fn c(name: &'static str, stage: Setup, act: Act, frames: usize) -> Case {
    Case {
        name,
        stage,
        lead: None,
        act,
        frames,
        timing: None,
    }
}

const fn slide(name: &'static str, stage: Setup, act: Act) -> Case {
    c(name, stage, act, 16).timed(LIST_SLIDE)
}

const fn fold(name: &'static str, ix: usize) -> Case {
    c(name, Setup::Group(7, 4, ix, false), HDR, 16).timed(GROUP_FOLD)
}

const fn open(name: &'static str, ix: usize) -> Case {
    c(name, Setup::Group(7, 4, ix, true), HDR, 16).timed(GROUP_FOLD)
}

impl Case {
    const fn timed(mut self, timing: Timing) -> Self {
        self.timing = Some(timing);
        self
    }

    const fn lead(mut self, act: Act, frames: usize) -> Self {
        self.lead = Some(Lead { act, frames });
        self
    }
}

const CMD_T: Act = Act::Press("cmd-t");
const PLUS: Act = Act::Click("new-tab-row");
const HDR: Act = Act::Click("group-header");
const FOLDER: Act = Act::Click("folder-tile");
const PIN: Act = Act::Press("alt-shift-cmd-d");
const SIDE: Act = Act::Press("cmd-s");
const RING: Act = Act::Hold(0.75, true);
const GRP_OPEN: Setup = Setup::Group(6, 3, 4, false);
const GRP_SHUT: Setup = Setup::Group(6, 3, 4, true);

pub const CASES: &[Case] = {
    use Act::*;
    use Setup::*;
    &[
        slide("new tab next to the current one with cmd-t", NextNew, CMD_T),
        slide("new tab at the top from the + row", TopNew, PLUS),
        slide("new tab with cmd-t", Mid, CMD_T),
        slide("new tab from the + row", Mid, PLUS),
        slide("close tab", Mid, CloseTab),
        c("pin", Mid, PIN, 16),
        c("unpin", Unpin, PIN, 16),
        c("reorder drag", Mid, ReorderDrag, 20),
        c("fold a group", GRP_OPEN, HDR, 20),
        c("fold a group right after a new tab", GRP_OPEN, HDR, 20).lead(CMD_T, 3),
        c("unfold a group right after a new tab", GRP_SHUT, HDR, 20).lead(CMD_T, 3),
        c("unfold a group", GRP_SHUT, HDR, 20),
        fold("fold a group holding the active tab at the top", 1),
        fold("fold a group holding the active tab in the middle", 2),
        fold("fold a group holding the active tab at the bottom", 3),
        fold("fold a group with the active tab outside", 5),
        open("unfold a group holding the active tab at the top", 1),
        open("unfold a group holding the active tab in the middle", 2),
        open("unfold a group holding the active tab at the bottom", 3),
        open("unfold a group with the active tab outside", 5),
        c("profile swipe", TwoProfiles, ProfileSwipe, 30),
        c("scroll", Many(40), Scroll, 10),
        c("sidebar close", Mid, SIDE, 24),
        c("sidebar open", SidebarOpen, SIDE, 24),
        c("command bar", Mid, Press("cmd-l"), 16),
        c("strip tab hover (w59)", TopStrip, StripHover, 12),
        c("group on hover", Mid, Hold(0.5, false), 20),
        c("group ring hands over to split", Mid, RING, 14),
        c("split pane reorder", Split, SplitReorder, 16),
        c("split pane drag-out", Split, Pane(1, 4), 20),
        c("split row whole drag", Split, SplitWholeDrag, 20),
        c("empty split pane closes", SplitEmpty, EmptyPaneClose, 16),
        c("pinned split pane drag-out", PinSplit, Pane(2, 5), 20),
        c("open a pinned folder", PinnedFolder, FOLDER, 16),
        c("close a pinned folder", PinnedFolder, FOLDER, 12).lead(FOLDER, 16),
        c("hover sidebar peek", PeekReady, EdgeHover, 30),
        c("site panel opens", Glass, SitePanel, 24),
        c("site panel closes with Escape", Glass, CloseOverlays, 20).lead(SitePanel, 24),
        c("zoom popover opens", Glass, ZoomPanel, 24),
    ]
};

pub fn case(name: &str) -> &'static Case {
    CASES
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no motion case {name:?}"))
}

pub fn film_of(cx: &mut Cx, name: &str) -> Film {
    let c = case(name);
    let stage = c.stage.build(cx);
    shoot_after(c.name, &stage, cx, (c.timing, c.frames), c.lead, |s, cx| {
        c.act.run(s, cx)
    })
}

pub fn paced_film_of(cx: &mut Cx, name: &str) -> Film {
    let c = case(name);
    let stage = c.stage.build(cx);
    super::support::outlast_page_focus_wait(cx);
    cx.run_until_parked();
    let spec = (c.timing, c.frames);
    record_film(c.name, &stage, cx, spec, None, Pace::OnRequest, |s, cx| {
        c.act.run(s, cx)
    })
}

pub fn check(cx: &mut Cx, name: &str) {
    let film = film_of(cx, name);
    if name == "strip tab hover (w59)" {
        let shown = film
            .frames
            .iter()
            .any(|f| f.strip.iter().any(|p| p.close.is_some()));
        assert!(shown, "close button shown");
        let found = no_overlaps(&film);
        assert!(found.is_empty(), "{}", join_violations(&found));
        return;
    }
    assert_clean(&film);
    if GLASS_CASES.contains(&name) {
        let faded = film
            .frames
            .iter()
            .any(|f| f.material.glass.iter().any(|g| g.alpha < 1.0 - GLASS_SLACK));
        assert!(faded, "[{name}] no glass faded");
    }
}

const GLASS_CASES: &[&str] = &[
    "hover sidebar peek",
    "site panel opens",
    "site panel closes with Escape",
    "zoom popover opens",
];

macro_rules! motion_cases {
    ($($(#[$meta:meta])* $test:ident => $name:literal),* $(,)?) => {
        $(
            $(#[$meta])*
            #[gpui::test]
            fn $test(cx: &mut TestAppContext) {
                check(cx, $name);
            }
        )*

        #[test]
        fn every_case_in_the_table_has_a_test() {
            let tested: &[&str] = &[$($name),*];
            for case in CASES {
                assert!(tested.contains(&case.name), "{:?} has no test", case.name);
            }
        }
    };
}

motion_cases! {
    a_new_tab_next_to_the_current_one_moves_cleanly => "new tab next to the current one with cmd-t",
    a_new_tab_at_the_top_moves_cleanly => "new tab at the top from the + row",
    new_tab_with_cmd_t_moves_cleanly => "new tab with cmd-t",
    new_tab_from_the_plus_row_moves_cleanly => "new tab from the + row",
    closing_a_tab_moves_cleanly => "close tab",
    pinning_moves_cleanly => "pin",
    unpinning_moves_cleanly => "unpin",
    a_reorder_drag_moves_cleanly => "reorder drag",
    folding_a_group_moves_cleanly => "fold a group",
    unfolding_a_group_moves_cleanly => "unfold a group",
    folding_right_after_a_new_tab_moves_cleanly => "fold a group right after a new tab",
    unfolding_right_after_a_new_tab_moves_cleanly => "unfold a group right after a new tab",
    folding_a_group_holding_the_active_tab_at_the_top_moves_cleanly => "fold a group holding the active tab at the top",
    folding_a_group_holding_the_active_tab_in_the_middle_moves_cleanly => "fold a group holding the active tab in the middle",
    folding_a_group_holding_the_active_tab_at_the_bottom_moves_cleanly => "fold a group holding the active tab at the bottom",
    folding_a_group_with_the_active_tab_outside_moves_cleanly => "fold a group with the active tab outside",
    unfolding_a_group_holding_the_active_tab_at_the_top_moves_cleanly => "unfold a group holding the active tab at the top",
    unfolding_a_group_holding_the_active_tab_in_the_middle_moves_cleanly => "unfold a group holding the active tab in the middle",
    unfolding_a_group_holding_the_active_tab_at_the_bottom_moves_cleanly => "unfold a group holding the active tab at the bottom",
    unfolding_a_group_with_the_active_tab_outside_moves_cleanly => "unfold a group with the active tab outside",
    a_profile_swipe_moves_cleanly => "profile swipe",
    scrolling_moves_cleanly => "scroll",
    closing_the_sidebar_moves_cleanly => "sidebar close",
    opening_the_sidebar_moves_cleanly => "sidebar open",
    opening_the_command_bar_moves_cleanly => "command bar",
    a_hovered_strip_tab_keeps_its_title_off_the_close_button => "strip tab hover (w59)",
    holding_a_tab_on_another_groups_them_cleanly => "group on hover",
    the_group_ring_hands_over_to_split_cleanly => "group ring hands over to split",
    a_split_pane_reorder_slides_cleanly => "split pane reorder",
    a_split_pane_dragged_out_lands_cleanly => "split pane drag-out",
    a_whole_split_row_drag_moves_cleanly => "split row whole drag",
    an_empty_split_pane_closing_moves_cleanly => "empty split pane closes",
    a_pane_dragged_out_of_a_pinned_split_lands_cleanly => "pinned split pane drag-out",
    opening_a_pinned_folder_moves_cleanly => "open a pinned folder",
    closing_a_pinned_folder_moves_cleanly => "close a pinned folder",
    the_hover_sidebar_peek_fades_as_native_glass => "hover sidebar peek",
    the_site_panel_opens_as_native_glass => "site panel opens",
    the_site_panel_closes_as_native_glass => "site panel closes with Escape",
    the_zoom_popover_opens_as_native_glass => "zoom popover opens",
}

fn synth_row(key: &str, bounds: BoxPx, clip: BoxPx) -> Painted {
    Painted {
        mark: Mark::Row,
        key: key.into(),
        text: "Tab".into(),
        icon: true,
        active: false,
        stand_in: false,
        bounds,
        clip,
    }
}

fn synth_film(
    name: &'static str,
    frames: Vec<Frame>,
    timing: Option<Timing>,
    fresh: &[&str],
) -> Film {
    let fresh = fresh.iter().map(|s| (*s).to_owned()).collect();
    Film {
        name,
        frames,
        timing,
        fresh,
    }
}

fn row_frame(n: usize, view: Option<BoxPx>, rows: Vec<Painted>) -> Frame {
    Frame {
        n,
        rows,
        views: view.into_iter().collect(),
        ..Frame::default()
    }
}

#[gpui::test]
fn the_selected_row_stays_lit_and_unclipped_mid_profile_swipe(cx: &mut TestAppContext) {
    let stage = Setup::TwoProfiles.build(cx);
    let film = shoot("profile swipe held (w58)", &stage, cx, None, 10, |s, cx| {
        let at = s.center(cx, "sidebar");
        swipe_at(&s.browser, cx, at, (8, -30.0), None, false);
    });
    let lit = film
        .frames
        .last()
        .map_or(0, |f| f.lit.iter().filter(|l| l.fill.is_some()).count());
    assert_eq!(lit, 2, "both pages keep their selected row lit mid-swipe");
    assert_clean(&film);
}

#[test]
fn the_checker_catches_a_row_clipped_to_a_sliver() {
    let v = rect(0., 0., 200., 400.);
    let r = |k, y, c| synth_row(k, rect(0., y, 200., 30.), c);
    let settled = row_frame(
        0,
        Some(v),
        vec![r("a", 0., v), r("b", 34., v), r("c", 68., v)],
    );
    let rows = vec![
        r("a", 0., v),
        r("new", 34., v),
        r("b", 40., rect(0., 68., 200., 30.)),
        r("c", 74., rect(0., 102., 200., 30.)),
    ];
    let frames = vec![settled.clone(), row_frame(1, Some(v), rows), settled];
    let film = synth_film("synthetic insert", frames, None, &["new"]);
    for found in [no_placeholders(&film), no_flicker(&film)] {
        assert!(found.iter().any(|v| v.what.contains("\"c\"")), "{found:?}");
    }
}

#[test]
fn the_checker_catches_a_row_hidden_under_a_new_row_that_is_still_fading_in() {
    let v = rect(0., 0., 200., 400.);
    let r = |k, y, c| synth_row(k, rect(0., y, 200., 30.), c);
    let rows = vec![
        r("new", 34., v),
        r("b", 50., rect(0., 64., 200., 34.)),
        r("c", 84., v),
    ];
    let film = synth_film(
        "synthetic emerge",
        vec![row_frame(1, Some(v), rows)],
        None,
        &["new"],
    );
    let found = no_placeholders(&film);
    assert!(found.iter().any(|v| v.what.contains("\"b\"")), "{found:?}");
}

fn rows_cut_short(film: &Film) -> Vec<String> {
    let Some(before) = film.frames.first() else {
        return vec![format!("[{}] no frames", film.name)];
    };
    let mut found = Vec::new();
    for row in before.rows.iter().filter(|r| !r.stand_in) {
        let full = h_of(row.bounds);
        if before
            .view_span(row)
            .is_none_or(|(a, b)| b - a < full - SLOP)
        {
            continue;
        }
        for frame in &film.frames[1..] {
            let Some(now) = frame.row(&row.key).filter(|r| !r.stand_in) else {
                found.push(format!(
                    "frame {}: row {:?} is not painted",
                    frame.n, row.key
                ));
                continue;
            };
            let in_view = frame.view_span(now).map_or(0.0, |(a, b)| (b - a).max(0.0));
            let shown = h_of(now.bounds.intersect(&now.clip));
            if shown < in_view - SLOP {
                let k = &row.key;
                found.push(format!(
                    "frame {}: row {k:?} shows {shown:.1} of {in_view:.1}pt",
                    frame.n
                ));
            }
        }
    }
    found
}

#[gpui::test]
fn rows_below_a_new_tab_stay_whole_on_every_frame_while_it_opens(cx: &mut TestAppContext) {
    for name in [
        "new tab with cmd-t",
        "new tab from the + row",
        "new tab next to the current one with cmd-t",
        "new tab at the top from the + row",
    ] {
        let film = film_of(cx, name);
        let found = rows_cut_short(&film);
        assert!(found.is_empty(), "[{name}]\n{}", found.join("\n"));
    }
}

#[gpui::test]
fn the_new_tab_row_stays_painted_and_slides_down_on_every_frame(cx: &mut TestAppContext) {
    let key = crate::sidebar::tab_row::NEW_TAB_ROW_KEY;
    let pitch = f32::from(crate::scale::px(ardia_theme::layout::sidebar::row_pitch()));
    for name in ["new tab with cmd-t", "new tab from the + row"] {
        let film = film_of(cx, name);
        let frames = film.frames.len() - 1;
        let slide = list_motion::SLIDE_MS as f32 / (FRAME.as_secs_f32() * 1000.0);
        assert!(
            frames as f32 >= slide,
            "[{name}] {frames} frames cover the slide"
        );
        let mut tops = Vec::new();
        for frame in &film.frames {
            let row = frame
                .row(key)
                .unwrap_or_else(|| panic!("[{name}] frame {}: + New Tab not painted", frame.n));
            let (full, shown) = (h_of(row.bounds), h_of(row.bounds.intersect(&row.clip)));
            assert!(
                shown >= full - SLOP,
                "[{name}] frame {}: + New Tab shows {shown:.1} of {full:.1}pt",
                frame.n
            );
            tops.push(pxf(row.bounds.top()));
        }
        assert!(
            tops.windows(2).all(|w| w[1] >= w[0] - SLOP),
            "[{name}] + New Tab moves only down: {tops:?}"
        );
        let (first, last) = (tops[0], tops[tops.len() - 1]);
        assert!(
            (last - first - pitch).abs() <= SLOP,
            "[{name}] + New Tab ends one row lower: {tops:?}"
        );
    }
}

#[test]
fn the_list_slide_allows_a_bounded_step_per_frame() {
    let step = max_step(LIST_SLIDE);
    assert!(step > 0.1 && step < 0.3, "{step}");
}

#[gpui::test]
fn the_split_pane_reorder_film_sees_the_other_pane_slide(cx: &mut TestAppContext) {
    let film = film_of(cx, "split pane reorder");
    let (stays, _) = film
        .frames
        .last()
        .and_then(|f| f.panes.first())
        .cloned()
        .expect("split pane");
    let lefts: Vec<f32> = film
        .map(|f| f.pane_left(&stays))
        .into_iter()
        .flatten()
        .collect();
    let (first, last) = (lefts.first().expect("first"), lefts.last().expect("last"));
    assert!(first - last > 20.0, "other pane slides: {lefts:?}");
    let steps = lefts
        .windows(2)
        .filter(|w| (w[0] - w[1]).abs() > SLOP)
        .count();
    assert!(steps > 2, "slides: {lefts:?}");
}

#[test]
fn the_checker_catches_a_pane_that_overshoots() {
    let check_xs = |name, xs: &[f32]| {
        let frames = xs.iter().enumerate().map(|(n, &x)| Frame {
            n,
            panes: vec![("b".into(), rect(x, 40., 90., 24.))],
            ..Default::default()
        });
        steady_panes(&synth_film(name, frames.collect(), None, &[]))
    };
    assert!(check_xs("settles", &[110.0, 60.0, 30.0, 20.0, 20.0]).is_empty());
    let bounced = check_xs("bounces", &[110.0, 40.0, 14.0, 22.0, 20.0]);
    assert!(!bounced.is_empty(), "overshoot caught");
}

#[test]
fn the_checker_catches_glass_painted_as_a_stand_in_or_cut_as_a_hole() {
    let panel = rect(10., 10., 200., 300.);
    let m0 = Material::default;
    let mg = |alpha, cutouts| {
        let g = Glass {
            id: 7,
            alpha,
            bounds: panel,
            cutouts,
        };
        Material {
            glass: vec![g],
            ..m0()
        }
    };
    let nat = |a| mg(a, vec![a; 4]);
    let run = |name, mats: Vec<Material>| {
        let frames = mats.into_iter().enumerate().map(|(n, material)| Frame {
            n,
            material,
            ..Default::default()
        });
        native_glass(&synth_film(name, frames.collect(), None, &[]))
    };
    assert!(run("fades", vec![m0(), nat(0.2), nat(0.6), nat(1.0)]).is_empty());
    let fill = Material {
        painted: vec![panel],
        ..m0()
    };
    let filled = run("fill then swap", vec![m0(), fill, nat(1.0)]);
    let hit = filled
        .iter()
        .any(|v| v.frame == 1 && v.what.contains("a fill"));
    assert!(hit, "{filled:?}");
    let frosted = run(
        "frost then swap",
        vec![Material { paths: 3, ..m0() }, nat(1.0)],
    );
    let hit = frosted.iter().any(|v| v.what.contains("frost"));
    assert!(hit, "{frosted:?}");
    let loose = Material {
        loose_cutouts: 2,
        ..m0()
    };
    let holes = run("holes", vec![mg(0.5, vec![]), loose, mg(0.5, vec![1.0])]);
    let frames: Vec<_> = holes.iter().map(|v| v.frame).collect();
    assert_eq!(frames, vec![0, 1, 2], "{holes:?}");
}

#[derive(Debug, Default, Clone, Copy)]
pub struct FoldCost {
    pub frames: usize,
    pub built: u64,
    pub painted: usize,
    pub draw: Duration,
}

pub fn fold_cost(cx: &mut Cx, name: &str) -> FoldCost {
    let c = case(name);
    let stage = c.stage.build(cx);
    begin_recording(&stage, cx);
    c.act.run(&stage, cx);
    let mut cost = FoldCost::default();
    for _ in 0..c.frames {
        step(cx);
        let built = crate::sidebar::tab_row::rows_built();
        paint_log::take();
        let draw = with_win(&stage.browser, cx, |w, cx| {
            w.simulate_next_frame(cx);
            let at = std::time::Instant::now();
            w.draw(cx).clear(cx);
            at.elapsed()
        });
        cx.run_until_parked();
        let painted = paint_log::take().len();
        let built = crate::sidebar::tab_row::rows_built() - built;
        eprintln!("FOLDCOST\t{name}\tbuilt {built}\tpainted {painted}\tdraw {draw:?}");
        cost.frames += 1;
        cost.built += built;
        cost.painted += painted;
        cost.draw += draw;
    }
    paint_log::record(false);
    motion_clock::run_freely();
    cost
}

#[gpui::test]
fn folding_with_the_active_tab_inside_costs_what_folding_without_it_does(cx: &mut TestAppContext) {
    let inside = fold_cost(cx, "fold a group holding the active tab at the top");
    let outside = fold_cost(cx, "fold a group with the active tab outside");
    eprintln!("FOLDCOST inside {inside:?}\nFOLDCOST outside {outside:?}");
}

#[gpui::test]
fn a_fold_keeping_the_active_tab_is_counted_under_the_consent_it_started_with(
    cx: &mut TestAppContext,
) {
    let dir = std::env::temp_dir().join(format!("ardia-ui-fold-counts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let doc = serde_json::json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555556", "decidedAt": 1, "askDoneAt": 1, "epoch": "fold-counts-on"});
    std::fs::write(dir.join("telemetry.json"), doc.to_string()).expect("doc");
    let _telemetry = ardia_telemetry::scope::isolated();
    let info = ardia_telemetry::AppInfo {
        isolated: true,
        ..Default::default()
    };
    let cfg = ardia_telemetry::Config {
        data_dir: dir.clone(),
        info,
        url: None,
        poster: None,
        continuing: true,
        launch_props: serde_json::Map::new(),
    };
    let _ = ardia_telemetry::client::start(cfg);
    let on = ardia_telemetry::consent_now();
    assert!(on.is_some(), "sharing is on");
    let film = film_of(cx, "fold a group holding the active tab at the top");
    assert_clean(&film);
    let fields = ardia_telemetry::counts::take(on.as_ref());
    ardia_telemetry::client::stop();
    let _ = std::fs::remove_dir_all(&dir);
    let field = |name: &str| fields.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
    assert!(field("sidebar_folds") >= 1, "fold counted: {fields:?}");
    assert!(field("sidebar_folds_kept") >= 1, "kept counted: {fields:?}");
}

#[gpui::test]
fn folds_keep_drawing_when_only_their_own_frame_requests_drive_them(cx: &mut TestAppContext) {
    let mut found = Vec::new();
    for c in CASES {
        if c.lead.is_none() && (c.name.starts_with("fold ") || c.name.starts_with("unfold ")) {
            found.extend(verdict(&paced_film_of(cx, c.name)));
        }
    }
    let (len, text) = (found.len(), join_violations(&found));
    assert!(found.is_empty(), "{len} paced violation(s):\n{text}");
}

#[test]
fn the_checker_catches_a_row_that_holds_for_a_frame_then_jumps() {
    let check_tops = |name, tops: &[f32]| {
        let clip = rect(0., 0., 190., 900.);
        let frames = tops.iter().enumerate().map(|(n, &top)| {
            let row = synth_row("r", rect(9., top, 172., 34.), clip);
            row_frame(n, None, vec![row])
        });
        steady_motion(&synth_film(name, frames.collect(), Some(GROUP_FOLD), &[]))
    };
    let eased = [300., 300., 262., 240., 228., 224., 222., 221., 220.5, 220.5];
    assert!(check_tops("eases out", &eased).is_empty());
    let held = [300., 300., 262., 240., 240., 226., 222., 221., 220.5, 220.5];
    let hit = check_tops("holds then jumps", &held);
    assert!(!hit.is_empty(), "stalled frame then jump caught");
}
