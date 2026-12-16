use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::scale::px;
use ardia_engine::{PageHole, Rect};
use ardia_state::omnibox::url::display_url;
use ardia_state::tabs::Tab;
use ardia_state::{TabId, WindowId};
use gpui::{
    AnyElement, App, Bounds, DevicePixels, ForeignWindowShade, IntoElement, NativeView,
    ParentElement, Pixels, SharedString, Styled, Window, canvas, div, prelude::*, relative,
};

use crate::look::Palette;
use crate::primitives::controls::spinner;
use crate::primitives::{favicon::render_favicon, tokens::space};
use crate::window::chrome::{Chrome, tab_title};

#[derive(Default)]
struct Measured {
    frames: Vec<(TabId, Rect)>,
    holes: Vec<(usize, PageHole)>,
    shades: Vec<(usize, f32)>,
}

type Shared = Rc<RefCell<Measured>>;

thread_local! {
    static OPEN_SLOTS: RefCell<HashMap<gpui::WindowId, Shared>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Default)]
pub(crate) struct PageSlots(Shared);

impl PageSlots {
    pub(crate) fn collect(
        host: &Arc<dyn crate::UiHost>,
        id: &WindowId,
        window: &Window,
        cx: &mut App,
    ) -> Option<Self> {
        Self::collect_rounded(host, id, window, cx, 0.0, 0.0)
    }

    pub(crate) fn collect_rounded(
        host: &Arc<dyn crate::UiHost>,
        id: &WindowId,
        window: &Window,
        cx: &mut App,
        radius: f32,
        top_radius: f32,
    ) -> Option<Self> {
        if !host.tracks_page_slots() {
            return None;
        }
        let slots = Self::default();
        let taken = slots.clone();
        let window_id = window.window_handle().window_id();
        OPEN_SLOTS.with_borrow_mut(|open| open.insert(window_id, Rc::clone(&slots.0)));
        let host = Arc::clone(host);
        let id = id.clone();
        window.defer(cx, move |window, _| {
            OPEN_SLOTS.with_borrow_mut(|open| {
                if open
                    .get(&window_id)
                    .is_some_and(|open| Rc::ptr_eq(open, &taken.0))
                {
                    open.remove(&window_id);
                }
            });
            let measured = taken.0.take();
            let holes = holes_by_tab(&measured.frames, &measured.holes);
            if window.shades_foreign_windows() {
                window.set_foreign_window_shades(page_shades(&measured));
            }
            let device = |points: f32| {
                if points.is_finite() && points > 0.0 {
                    f64::from(points * crate::scale::current() * window.scale_factor())
                } else {
                    0.0
                }
            };
            host.page_slots_with_radius(
                id,
                measured.frames,
                holes,
                device(radius),
                device(top_radius),
            );
        });
        Some(slots)
    }

    pub(crate) fn current(window: &Window) -> Option<Self> {
        let window_id = window.window_handle().window_id();
        OPEN_SLOTS.with_borrow(|open| open.get(&window_id).cloned().map(PageSlots))
    }

    pub(crate) fn measure(&self, tab: &TabId) -> impl IntoElement {
        let measured = Rc::clone(&self.0);
        let tab = tab.clone();
        canvas(
            move |bounds, window, _| {
                let bounds = window.visible_native_view_bounds(bounds);
                if let Some(frame) = device_frame(bounds, window.scale_factor()) {
                    measured.borrow_mut().frames.push((tab, frame));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

fn holes_by_tab(frames: &[(TabId, Rect)], holes: &[(usize, PageHole)]) -> Vec<(TabId, PageHole)> {
    holes
        .iter()
        .flat_map(|(below, hole)| {
            frames
                .iter()
                .take(*below)
                .map(move |(tab, _)| (tab.clone(), *hole))
        })
        .collect()
}

fn page_shades(measured: &Measured) -> Vec<ForeignWindowShade> {
    let device = |value: f64| DevicePixels(value.round() as i32);
    let mut shades: Vec<ForeignWindowShade> = Vec::new();
    for (below, opacity) in &measured.shades {
        for (tab, frame) in measured.frames.iter().take(*below) {
            let id = shade_id(tab);
            let bounds = Bounds {
                origin: gpui::point(device(frame.x), device(frame.y)),
                size: gpui::size(device(frame.width), device(frame.height)),
            };
            match shades.iter_mut().find(|shade| shade.id == id) {
                Some(shade) => shade.opacity = shade.opacity.max(*opacity),
                None => shades.push(ForeignWindowShade {
                    id,
                    bounds,
                    opacity: *opacity,
                }),
            }
        }
    }
    shades
}

fn shade_id(tab: &TabId) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tab.hash(&mut hasher);
    hasher.finish()
}

pub fn page_shade(opacity: f32) -> impl IntoElement {
    let pane = crate::window::panes::drawing_pane();
    let parts = crate::window::parts::enclosing_parts();
    canvas(
        move |_, window, _| {
            if opacity.is_nan() || opacity <= 0.0 {
                return;
            }
            let window_id = window.window_handle().window_id();
            let Some(measured) = OPEN_SLOTS.with_borrow(|open| open.get(&window_id).cloned())
            else {
                return;
            };
            let mut shaded = measured.borrow_mut();
            let below = shaded.frames.len();
            shaded.shades.push((below, opacity.min(1.0)));
            crate::window::panes::note_hole_in(pane);
            crate::window::parts::note_hole_in(&parts);
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

pub fn page_cover() -> impl IntoElement {
    page_hole(0.0)
}

fn push_hole(measured: &Shared, below: Option<usize>, hole: PageHole) {
    let mut measured = measured.borrow_mut();
    let below = below.unwrap_or(measured.frames.len());
    measured.holes.push((below, hole));
}

fn record_hole(
    window_id: gpui::WindowId,
    measured: &Shared,
    below: Option<usize>,
    hole: PageHole,
    pane: Option<gpui::EntityId>,
    parts: &[gpui::EntityId],
) {
    push_hole(measured, below, hole);
    crate::window::panes::note_hole_in(pane);
    crate::window::parts::note_hole_in(parts);
    crate::window::parts::on_reuse(|| {
        Rc::new(move |_: &mut gpui::Window, _: &mut gpui::App| {
            if let Some(measured) = OPEN_SLOTS.with_borrow(|open| open.get(&window_id).cloned()) {
                push_hole(&measured, None, hole);
            }
        })
    });
}

pub fn page_hole(radius: f32) -> impl IntoElement {
    let pane = crate::window::panes::drawing_pane();
    let parts = crate::window::parts::enclosing_parts();
    canvas(
        move |bounds, window, _| record_drawn_hole(window, bounds, radius, pane, &parts),
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

fn record_drawn_hole(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    radius: f32,
    pane: Option<gpui::EntityId>,
    parts: &[gpui::EntityId],
) {
    let window_id = window.window_handle().window_id();
    let Some(measured) = OPEN_SLOTS.with_borrow(|open| open.get(&window_id).cloned()) else {
        return;
    };
    if !has_area(bounds) {
        return;
    }
    let drawn = window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
    let visible = drawn.bounds.intersect(&drawn.content_mask.bounds);
    let scale = window.scale_factor();
    let Some(frame) = covering_frame(visible, scale) else {
        return;
    };
    let whole = covering_frame(drawn.bounds, scale).unwrap_or(frame);
    let radius = hole_radius(radius, crate::scale::current(), window.paint_scale(), scale);
    for hole in clipped_hole(whole, frame, radius) {
        record_hole(window_id, &measured, None, hole, pane, parts);
    }
}

fn clipped_hole(whole: Rect, visible: Rect, radius: f64) -> Vec<PageHole> {
    if radius <= 0.0 || visible == whole {
        return vec![PageHole::new(visible, radius)];
    }
    let edges = |rect: Rect| {
        (
            rect.x as i64,
            rect.y as i64,
            (rect.x + rect.width) as i64,
            (rect.y + rect.height) as i64,
        )
    };
    let (left, top, right, bottom) = edges(whole);
    let (shown_left, shown_top, shown_right, shown_bottom) = edges(visible);
    let corner = (radius.round() as i64).min((right - left).min(bottom - top) / 2);
    let (body_top, body_bottom) = (top + corner, bottom - corner);
    let span_at = |inset: i64| {
        let (x0, x1) = (
            (left + inset).max(shown_left),
            (right - inset).min(shown_right),
        );
        (x0 < x1).then_some((x0, x1))
    };
    let shown_row = |y: i64| y >= shown_top && y < shown_bottom;
    let mut rects: Vec<(i64, i64, i64, i64)> = Vec::new();
    let mut corner_spans: Vec<(i64, i64)> = Vec::new();
    let mut previous = None;
    for row in 0..corner {
        let y = top + row;
        let Some(span) = span_at(region_row_inset(corner, row)).filter(|_| shown_row(y)) else {
            continue;
        };
        if previous == Some(span) {
            continue;
        }
        previous = Some(span);
        corner_spans.push(span);
        rects.push((span.0, y, span.1, shown_bottom.min(body_bottom).max(y + 1)));
    }
    previous = None;
    for row in 0..corner {
        let y = bottom - row - 1;
        let Some(span) = span_at(region_row_inset(corner, row)).filter(|_| shown_row(y)) else {
            continue;
        };
        if previous == Some(span) {
            continue;
        }
        previous = Some(span);
        corner_spans.push(span);
        rects.push((span.0, shown_top.max(body_top).min(y), span.1, y + 1));
    }
    let (body_y0, body_y1) = (shown_top.max(body_top), shown_bottom.min(body_bottom));
    if let Some(span) = span_at(0).filter(|_| body_y0 < body_y1)
        && !corner_spans.contains(&span)
    {
        rects.push((span.0, body_y0, span.1, body_y1));
    }
    rects
        .into_iter()
        .map(|(x0, y0, x1, y1)| {
            PageHole::new(
                Rect::new(x0 as f64, y0 as f64, (x1 - x0) as f64, (y1 - y0) as f64),
                0.0,
            )
        })
        .collect()
}

fn region_row_inset(corner: i64, row: i64) -> i64 {
    if corner <= 0 || row < 0 || row >= corner {
        return 0;
    }
    let reach_of = corner as f64;
    let rise = reach_of - (row as f64 + 0.5);
    let reach = (reach_of * reach_of - rise * rise).max(0.0).sqrt();
    ((reach_of - reach - 0.5).ceil() as i64).clamp(0, corner)
}

pub fn page_hole_cover(child: AnyElement) -> AnyElement {
    PageHoleCover {
        child,
        pane: crate::window::panes::drawing_pane(),
        parts: crate::window::parts::enclosing_parts(),
        below: None,
    }
    .into_any_element()
}

const MAX_SURFACE_HOLES: usize = 32;
const MAX_MERGE_CANDIDATES: usize = 128;
const MAX_EXACT_COVER_PIECES: usize = 24;

type Surface = (Bounds<Pixels>, Pixels);

fn merged_surfaces(surfaces: Vec<Surface>) -> Vec<Surface> {
    let candidates = bounded_candidates(surfaces);
    let mut kept = without_contained(candidates);
    if kept.len() <= MAX_MERGE_CANDIDATES {
        while let Some(fewer) = join_gapless(&kept) {
            kept = without_contained(fewer);
        }
    }
    within_budget(kept)
}

fn bounded_candidates(surfaces: Vec<Surface>) -> Vec<Surface> {
    let mut unique: std::collections::HashMap<(u32, u32, u32, u32), Surface> =
        std::collections::HashMap::with_capacity(surfaces.len().min(MAX_MERGE_CANDIDATES * 4));
    let mut order: Vec<(u32, u32, u32, u32)> = Vec::new();
    for (bounds, radius) in surfaces {
        if !has_area(bounds) {
            continue;
        }
        let key = (
            f32::from(bounds.origin.x).to_bits(),
            f32::from(bounds.origin.y).to_bits(),
            f32::from(bounds.size.width).to_bits(),
            f32::from(bounds.size.height).to_bits(),
        );
        match unique.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                if radius > slot.get().1 {
                    slot.get_mut().1 = radius;
                }
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert((bounds, radius));
                order.push(key);
            }
        }
    }
    let mut out: Vec<Surface> = order
        .into_iter()
        .filter_map(|key| unique.remove(&key))
        .collect();
    if out.len() > MAX_MERGE_CANDIDATES {
        let mut indices: Vec<usize> = (0..out.len()).collect();
        let cmp =
            |a: &usize, b: &usize| surface_area(&out[*b].0).total_cmp(&surface_area(&out[*a].0));
        indices.select_nth_unstable_by(MAX_MERGE_CANDIDATES - 1, cmp);
        indices.truncate(MAX_MERGE_CANDIDATES);
        indices.sort_unstable();
        out = indices.into_iter().map(|at| out[at]).collect();
    }
    out
}

fn without_contained(surfaces: Vec<Surface>) -> Vec<Surface> {
    let mut kept: Vec<Surface> = Vec::with_capacity(surfaces.len());
    for (bounds, radius) in surfaces {
        if !has_area(bounds) {
            continue;
        }
        if kept
            .iter()
            .any(|(known, _)| bounds.is_contained_within(known))
        {
            continue;
        }
        kept.retain(|(known, _)| !known.is_contained_within(&bounds));
        kept.push((bounds, radius));
    }
    kept
}

fn touching(a: &Bounds<Pixels>, b: &Bounds<Pixels>) -> bool {
    a.dilate(px(0.5)).intersects(b)
}

fn touching_groups(surfaces: &[Surface]) -> Vec<Vec<usize>> {
    fn root(parent: &mut [usize], mut at: usize) -> usize {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    }
    let mut parent: Vec<usize> = (0..surfaces.len()).collect();
    for (i, (near, _)) in surfaces.iter().enumerate() {
        for (j, (far, _)) in surfaces.iter().enumerate().skip(i + 1) {
            if touching(near, far) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                if a != b {
                    parent[b.max(a)] = a.min(b);
                }
            }
        }
    }
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for at in 0..surfaces.len() {
        let top = root(&mut parent, at);
        match groups.iter_mut().find(|(known, _)| *known == top) {
            Some((_, members)) => members.push(at),
            None => groups.push((top, vec![at])),
        }
    }
    groups.into_iter().map(|(_, members)| members).collect()
}

fn join_gapless(surfaces: &[Surface]) -> Option<Vec<Surface>> {
    let groups = touching_groups(surfaces);
    for members in groups.iter().filter(|members| members.len() > 1) {
        let pieces: Vec<Bounds<Pixels>> = members.iter().map(|&at| surfaces[at].0).collect();
        if covers_without_gaps(&pieces) {
            return Some(joined(surfaces, members));
        }
    }
    for members in groups.iter().filter(|members| members.len() > 2) {
        for (index, &i) in members.iter().enumerate() {
            for &j in &members[index + 1..] {
                let (a, b) = (surfaces[i].0, surfaces[j].0);
                if touching(&a, &b) && covers_without_gaps(&[a, b]) {
                    return Some(joined(surfaces, &[i, j]));
                }
            }
        }
    }
    None
}

fn joined(surfaces: &[Surface], members: &[usize]) -> Vec<Surface> {
    let first = members.iter().copied().min().unwrap_or(0);
    let (bounds, radius) = members
        .iter()
        .fold(surfaces[first], |(bounds, radius), &at| {
            let (next, next_radius) = surfaces[at];
            (bounds.union(&next), radius.max(next_radius))
        });
    surfaces
        .iter()
        .enumerate()
        .filter_map(|(at, surface)| {
            if at == first {
                Some((bounds, radius))
            } else if members.contains(&at) {
                None
            } else {
                Some(*surface)
            }
        })
        .collect()
}

fn surface_area(bounds: &Bounds<Pixels>) -> f32 {
    f32::from(bounds.size.width).max(0.0) * f32::from(bounds.size.height).max(0.0)
}

fn covers_without_gaps(pieces: &[Bounds<Pixels>]) -> bool {
    if pieces.is_empty() || pieces.len() > MAX_EXACT_COVER_PIECES {
        return false;
    }
    let mut xs: Vec<f32> = pieces
        .iter()
        .flat_map(|piece| [f32::from(piece.left()), f32::from(piece.right())])
        .collect();
    let mut ys: Vec<f32> = pieces
        .iter()
        .flat_map(|piece| [f32::from(piece.top()), f32::from(piece.bottom())])
        .collect();
    xs.sort_by(f32::total_cmp);
    xs.dedup();
    ys.sort_by(f32::total_cmp);
    ys.dedup();
    for column in xs.windows(2) {
        if column[1] - column[0] <= 0.0 {
            continue;
        }
        for row in ys.windows(2) {
            if row[1] - row[0] <= 0.0 {
                continue;
            }
            let inside = pieces.iter().any(|piece| {
                f32::from(piece.left()) <= column[0]
                    && column[1] <= f32::from(piece.right())
                    && f32::from(piece.top()) <= row[0]
                    && row[1] <= f32::from(piece.bottom())
            });
            if !inside {
                return false;
            }
        }
    }
    true
}

fn within_budget(surfaces: Vec<Surface>) -> Vec<Surface> {
    if surfaces.len() <= MAX_SURFACE_HOLES {
        return surfaces;
    }
    let mut order: Vec<usize> = (0..surfaces.len()).collect();
    order.sort_by(|a, b| surface_area(&surfaces[*b].0).total_cmp(&surface_area(&surfaces[*a].0)));
    order.truncate(MAX_SURFACE_HOLES);
    order.sort_unstable();
    order.into_iter().map(|at| surfaces[at]).collect()
}

fn record_covered_surfaces(
    window: &Window,
    window_id: gpui::WindowId,
    start: usize,
    below: Option<usize>,
    pane: Option<gpui::EntityId>,
    parts: &[gpui::EntityId],
) {
    let Some(measured) = OPEN_SLOTS.with_borrow(|open| open.get(&window_id).cloned()) else {
        return;
    };
    let scale = window.scale_factor();
    for (bounds, radius) in merged_surfaces(window.painted_surfaces_since(start)) {
        if let Some(frame) = covering_frame(bounds, scale) {
            let hole = PageHole::new(frame, hole_radius(f32::from(radius), 1.0, 1.0, scale));
            record_hole(window_id, &measured, below, hole, pane, parts);
        }
    }
}

struct PageHoleCover {
    child: AnyElement,
    pane: Option<gpui::EntityId>,
    parts: Vec<gpui::EntityId>,
    below: Option<usize>,
}

impl gpui::Element for PageHoleCover {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let window_id = window.window_handle().window_id();
        self.below = OPEN_SLOTS.with_borrow(|open| {
            open.get(&window_id)
                .map(|measured| measured.borrow().frames.len())
        });
        if self.below.is_some() {
            let pane = self.pane;
            let parts = self.parts.clone();
            window.with_deferred_paint_hook(
                Rc::new(move |window, start| {
                    record_covered_surfaces(window, window_id, start, None, pane, &parts);
                }),
                |window| {
                    self.child.prepaint(window, cx);
                },
            );
        } else {
            self.child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let start = window.painted_count();
        self.child.paint(window, cx);
        let Some(below) = self.below else {
            return;
        };
        record_covered_surfaces(
            window,
            window.window_handle().window_id(),
            start,
            Some(below),
            self.pane,
            &self.parts,
        );
    }
}

pub struct PageHoleShell<E> {
    shell: E,
    radius: f32,
    pane: Option<gpui::EntityId>,
    parts: Vec<gpui::EntityId>,
}

pub fn page_hole_shell<E: gpui::Element + Styled>(shell: E, radius: f32) -> PageHoleShell<E> {
    PageHoleShell {
        shell,
        radius,
        pane: crate::window::panes::drawing_pane(),
        parts: crate::window::parts::enclosing_parts(),
    }
}

impl<E: Styled> Styled for PageHoleShell<E> {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.shell.style()
    }
}

impl<E: gpui::InteractiveElement> gpui::InteractiveElement for PageHoleShell<E> {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.shell.interactivity()
    }
}

impl<E: gpui::StatefulInteractiveElement> gpui::StatefulInteractiveElement for PageHoleShell<E> {}

impl<E: ParentElement> ParentElement for PageHoleShell<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.shell.extend(elements)
    }
}

impl<E: gpui::Element + Styled> gpui::Element for PageHoleShell<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<gpui::ElementId> {
        self.shell.id()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.shell.source_location()
    }

    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        self.shell.a11y_role()
    }

    fn a11y_clickable(&self) -> bool {
        self.shell.a11y_clickable()
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        self.shell.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.shell.a11y_synthetic_children(prepaint, builder);
    }

    fn request_layout(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        self.shell.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let style = self.shell.style();
        let scale = style.scale.unwrap_or(1.0);
        let (scale_x, scale_y) = style.scale_xy.unwrap_or((1.0, 1.0));
        let angle = style.rotation.unwrap_or(gpui::Radians(0.0));
        let radius = self.radius;
        let pane = self.pane;
        let parts = self.parts.clone();
        window.with_transform_xy(
            bounds.center(),
            scale * scale_x,
            scale * scale_y,
            angle,
            |window| record_drawn_hole(window, bounds, radius, pane, &parts),
        );
        self.shell
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.shell.paint(
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        );
    }
}

fn has_area(bounds: Bounds<Pixels>) -> bool {
    f32::from(bounds.size.width) > 0.0 && f32::from(bounds.size.height) > 0.0
}

fn hole_radius(points: f32, ui_scale: f32, paint_scale: f32, device_scale: f32) -> f64 {
    let radius = points * ui_scale * paint_scale * device_scale;
    if radius.is_finite() {
        f64::from(radius.max(0.0))
    } else {
        0.0
    }
}

fn float_noise(device_edge: f32) -> f32 {
    device_edge.abs().max(1.0) * 8.0 * f32::EPSILON
}

fn covering_frame(bounds: Bounds<Pixels>, scale: f32) -> Option<Rect> {
    let edges = [
        f32::from(bounds.left()) * scale,
        f32::from(bounds.top()) * scale,
        f32::from(bounds.right()) * scale,
        f32::from(bounds.bottom()) * scale,
    ];
    if !edges.iter().all(|edge| edge.is_finite()) || edges[2] <= edges[0] || edges[3] <= edges[1] {
        return None;
    }
    let left = f64::from((edges[0] + float_noise(edges[0])).floor());
    let top = f64::from((edges[1] + float_noise(edges[1])).floor());
    let frame = Rect::new(
        left,
        top,
        f64::from((edges[2] - float_noise(edges[2])).ceil()) - left,
        f64::from((edges[3] - float_noise(edges[3])).ceil()) - top,
    );
    (frame.is_valid() && frame.width > 0.0 && frame.height > 0.0).then_some(frame)
}

fn device_frame(bounds: Bounds<Pixels>, scale: f32) -> Option<Rect> {
    let snap = |edge: Pixels| {
        let scaled = f32::from(edge) * scale;
        f64::from((scaled.abs() - 0.5).ceil().copysign(scaled))
    };
    let left = snap(bounds.left());
    let top = snap(bounds.top());
    let frame = Rect::new(
        left,
        top,
        snap(bounds.right()) - left,
        snap(bounds.bottom()) - top,
    );
    (frame.is_valid() && frame.width > 0.0 && frame.height > 0.0).then_some(frame)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotCorners {
    pub top: f32,
    pub bottom: f32,
}

impl SlotCorners {
    pub fn native(&self) -> gpui::Corners<gpui::Pixels> {
        gpui::Corners {
            top_left: px(self.top),
            top_right: px(self.top),
            bottom_right: px(self.bottom),
            bottom_left: px(self.bottom),
        }
    }
}

pub fn placeholder(c: &Chrome, tab: &Tab, corners: SlotCorners) -> AnyElement {
    let p: &Palette = c.p;
    let url = SharedString::from(display_url(&tab.url));
    let loading = tab.live.loading;
    div()
        .id(SharedString::from(format!("web-placeholder:{}", tab.id)))
        .debug_selector(|| "web-placeholder".into())
        .size_full()
        .relative()
        .rounded_t(px(corners.top))
        .rounded_b(px(corners.bottom))
        .bg(p.card)
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(space::ML))
        .when(loading, |this| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h(px(2.))
                    .w(relative(tab.live.progress.clamp(0.05, 1.0)))
                    .bg(p.accent),
            )
        })
        .child(render_favicon(&c.favicon(tab), 32., p))
        .child(
            crate::primitives::tokens::typography::TextRole::Title
                .apply(div())
                .max_w(px(520.))
                .px(px(space::XXXL))
                .text_color(p.text)
                .truncate()
                .child(tab_title(tab)),
        )
        .child(
            div()
                .max_w(px(520.))
                .px(px(space::XXXL))
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(p.text_tertiary)
                .truncate()
                .child(url),
        )
        .when(loading, |this| this.child(spinner(14., p.text_secondary)))
        .into_any_element()
}

pub fn docked_corners(
    shape: gpui::Corners<gpui::Pixels>,
    rect: ardia_engine::Rect,
    container: [f32; 2],
) -> gpui::Corners<gpui::Pixels> {
    let zero = gpui::px(0.0);
    let width = f64::from(container[0].max(0.0).trunc());
    let height = f64::from(container[1].max(0.0).trunc());
    let left = rect.x <= 0.5;
    let top = rect.y <= 0.5;
    let right = rect.x + rect.width >= width - 0.5;
    let bottom = rect.y + rect.height >= height - 0.5;
    gpui::Corners {
        top_left: if left && top { shape.top_left } else { zero },
        top_right: if right && top { shape.top_right } else { zero },
        bottom_right: if right && bottom {
            shape.bottom_right
        } else {
            zero
        },
        bottom_left: if left && bottom {
            shape.bottom_left
        } else {
            zero
        },
    }
}

pub const DOCKED_DEVTOOLS_SHARE: f32 = 0.38;

pub fn page_area(
    size: (f32, f32),
    layout: Option<ardia_engine::DevToolsLayout>,
) -> (f32, f32, f32, f32) {
    match layout.filter(|layout| layout.devtools.width > 0.0 && layout.devtools.height > 0.0) {
        Some(layout) => (
            layout.page.x as f32,
            layout.page.y as f32,
            layout.page.width as f32,
            layout.page.height as f32,
        ),
        None => (0.0, 0.0, size.0 * (1.0 - DOCKED_DEVTOOLS_SHARE), size.1),
    }
}

pub(crate) fn web_slot(
    c: &Chrome,
    tab: &Tab,
    page: Option<NativeView>,
    devtools: Option<NativeView>,
    devtools_layout: Option<ardia_engine::DevToolsLayout>,
    corners: SlotCorners,
    slots: Option<&PageSlots>,
) -> AnyElement {
    if let Some(internal) = crate::pages::InternalPage::of(&tab.url)
        .and_then(|internal| crate::pages::internal_page(c, tab, &internal))
    {
        return div()
            .size_full()
            .rounded_t(px(corners.top))
            .rounded_b(px(corners.bottom))
            .overflow_hidden()
            .child(internal)
            .into_any_element();
    }
    let Some(page) = page else {
        let page = placeholder(c, tab, corners);
        return if let Some(slots) = slots {
            div()
                .size_full()
                .relative()
                .child(page)
                .child(slots.measure(&tab.id))
                .into_any_element()
        } else {
            page
        };
    };
    let frame = div()
        .size_full()
        .rounded_t(px(corners.top))
        .rounded_b(px(corners.bottom))
        .overflow_hidden();
    if let (Some(devtools), Some(layout)) = (&devtools, devtools_layout)
        && layout.devtools.width > 0.0
        && layout.devtools.height > 0.0
    {
        let dt = layout.devtools;
        let pg = layout.page;
        return frame
            .relative()
            .child(
                div()
                    .id(SharedString::from(format!("devtools-pane:{}", tab.id)))
                    .debug_selector(|| "devtools-pane".into())
                    .key_context(crate::keybindings::DEVTOOLS_CONTEXT)
                    .absolute()
                    .left(gpui::px(dt.x as f32))
                    .top(gpui::px(dt.y as f32))
                    .w(gpui::px(dt.width as f32))
                    .h(gpui::px(dt.height as f32))
                    .child(devtools.clone()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("page-pane:{}", tab.id)))
                    .debug_selector(|| "page-pane".into())
                    .absolute()
                    .left(gpui::px(pg.x as f32))
                    .top(gpui::px(pg.y as f32))
                    .w(gpui::px(pg.width as f32))
                    .h(gpui::px(pg.height as f32))
                    .when_some(slots, |pane, slots| pane.child(slots.measure(&tab.id)))
                    .child(page),
            )
            .into_any_element();
    }
    frame
        .flex()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .when_some(slots, |pane, slots| pane.child(slots.measure(&tab.id)))
                .child(page),
        )
        .when_some(devtools, |this, devtools| {
            this.child(
                div()
                    .flex_none()
                    .key_context(crate::keybindings::DEVTOOLS_CONTEXT)
                    .w(relative(DOCKED_DEVTOOLS_SHARE))
                    .h_full()
                    .border_l(px(1.))
                    .border_color(c.p.divider)
                    .child(devtools),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_slots_snap_both_edges_at_fractional_dpi() {
        let bounds = Bounds::from_corners(
            gpui::point(gpui::px(1.0), gpui::px(17.0)),
            gpui::point(gpui::px(101.5), gpui::px(250.0)),
        );
        assert_eq!(
            device_frame(bounds, 1.0),
            Some(Rect::new(1.0, 17.0, 100.0, 233.0))
        );
        assert_eq!(
            device_frame(bounds, 1.5),
            Some(Rect::new(1.0, 25.0, 151.0, 350.0))
        );
        assert_eq!(device_frame(bounds, f32::NAN), None);
    }

    #[gpui::test]
    fn desktop_page_slots_follow_sidebar_resize_split_and_visibility(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::tests::support::Browser;
        use ardia_state::Action;
        use ardia_state::model::{Orientation, TabLayout};
        let browser = Browser::open_with(cx, |host| host.enable_page_slots());
        let size = |cx: &gpui::TestAppContext, width, height| {
            gpui::VisualTestContext::from_window(browser.handle.into(), cx)
                .simulate_resize(gpui::size(gpui::px(width), gpui::px(height)));
        };
        let frames = |cx: &mut gpui::TestAppContext| {
            browser.redraw(cx);
            browser.host.measured_page_slots()
        };
        size(cx, 1150.0, 820.0);
        let visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_scale_factor_change(1.0);
        let first = browser.active();
        let open = frames(cx);
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].0, first);
        visual.simulate_scale_factor_change(2.0);
        let scaled = frames(cx);
        assert_eq!(scaled.len(), 1);
        assert_eq!(scaled[0].0, first);
        assert!((scaled[0].1.width - 2.0 * open[0].1.width).abs() <= 2.0);
        assert!((scaled[0].1.height - 2.0 * open[0].1.height).abs() <= 2.0);
        visual.simulate_scale_factor_change(1.0);
        browser.act(
            cx,
            Action::ToggleSidebar {
                window: browser.window.clone(),
            },
        );
        browser
            .handle
            .update(cx, |view, _, _| view.snap_dock(0.0))
            .unwrap();
        let closed = frames(cx);
        assert!(closed[0].1.width > open[0].1.width);
        browser.act(
            cx,
            crate::settings::panes::update_settings(
                ardia_state::settings::SettingsPatch::new().set("autoHideTabs", true),
            ),
        );
        let auto_hidden = frames(cx);
        browser.act(
            cx,
            Action::SetSidebarPeeking {
                window: browser.window.clone(),
                peeking: true,
            },
        );
        assert_eq!(frames(cx), auto_hidden);
        size(cx, 980.0, 730.0);
        let resized = frames(cx);
        assert!(resized[0].1.width < auto_hidden[0].1.width);
        assert!(resized[0].1.height < auto_hidden[0].1.height);
        browser.act(
            cx,
            Action::ToggleSidebar {
                window: browser.window.clone(),
            },
        );
        browser.act(
            cx,
            Action::SetTabLayout {
                window: Some(browser.window.clone()),
                layout: TabLayout::Top,
            },
        );
        browser
            .handle
            .update(cx, |view, _, _| view.snap_dock(view.dock.target()))
            .expect("the window is open");
        let top = frames(cx);
        assert_ne!(top, resized);
        let second = browser.new_tab(cx, "https://second.example/");
        assert_eq!(
            frames(cx)
                .iter()
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>(),
            vec![second.clone()]
        );
        browser.act(
            cx,
            Action::SplitTabs {
                tabs: vec![first.clone(), second.clone()],
                orientation: Orientation::Horizontal,
            },
        );
        let horizontal = frames(cx);
        assert_eq!(horizontal.len(), 2);
        assert_ne!(horizontal[0].1.x, horizontal[1].1.x);
        browser.act(
            cx,
            Action::RemoveFromSplit {
                tab: second.clone(),
            },
        );
        browser.act(
            cx,
            Action::SplitTabs {
                tabs: vec![first, second],
                orientation: Orientation::Vertical,
            },
        );
        let vertical = frames(cx);
        assert_eq!(vertical.len(), 2);
        assert_ne!(vertical[0].1.y, vertical[1].1.y);
    }

    #[gpui::test]
    fn desktop_page_slots_send_the_app_computed_window_corner_radius(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::tests::support::Browser;
        use ardia_state::Action;
        let browser = Browser::open_with(cx, |host| host.enable_page_slots());
        let visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(1150.0), gpui::px(820.0)));
        visual.simulate_scale_factor_change(1.0);
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("interfaceScale", 1.25),
                from_sync: false,
            },
        );
        browser.redraw(cx);
        let layout_radius = browser.view(cx, |view| {
            view.chrome_layout()
                .expect("the layout is computed")
                .frame
                .radius
        });
        let ui = crate::scale::current();
        let dpi = browser
            .handle
            .update(cx, |_, window, _| window.scale_factor())
            .expect("the window is open");
        let expected = f64::from(layout_radius * ui * dpi);
        assert!(expected > 0.0);
        assert!(
            (browser.host.measured_page_radius() - expected).abs() < 0.01,
            "the page receives the frame radius in physical pixels: {} vs {expected}",
            browser.host.measured_page_radius()
        );
        assert_eq!(
            browser.host.measured_page_top_radius(),
            0.0,
            "the page under the toolbar keeps its top corners square"
        );

        visual.simulate_scale_factor_change(2.0);
        browser.redraw(cx);
        let hidpi = f64::from(layout_radius * crate::scale::current() * 2.0);
        assert!(
            (browser.host.measured_page_radius() - hidpi).abs() < 0.01,
            "the page radius follows the display scale: {} vs {hidpi}",
            browser.host.measured_page_radius()
        );

        browser.act(
            cx,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
                from_sync: false,
            },
        );
        browser.redraw(cx);
        assert!(
            browser.host.measured_page_top_radius() > 0.0,
            "a page at the card's top follows the corner radius there too"
        );
        assert!(
            (browser.host.measured_page_top_radius() - browser.host.measured_page_radius()).abs()
                < 0.01,
            "top and bottom corners share the same concentric radius"
        );

        crate::tests::support::page_full_screen(&browser, cx, &browser.active(), true);
        browser.redraw(cx);
        assert_eq!(
            browser.host.measured_page_radius(),
            0.0,
            "a full-screen page has square corners"
        );
        assert_eq!(browser.host.measured_page_top_radius(), 0.0);
        crate::scale::set(1.0);
    }

    #[test]
    fn docked_corners_round_only_outer_edges() {
        let shape = gpui::Corners {
            top_left: gpui::px(10.0),
            top_right: gpui::px(10.0),
            bottom_right: gpui::px(12.0),
            bottom_left: gpui::px(12.0),
        };
        let z = gpui::px(0.0);
        let bottom_page = docked_corners(
            shape,
            ardia_engine::Rect {
                x: 0.0,
                y: 0.0,
                width: 1000.0,
                height: 400.0,
            },
            [1000.0, 700.0],
        );
        assert_eq!(bottom_page.top_left, gpui::px(10.0));
        assert_eq!(bottom_page.top_right, gpui::px(10.0));
        assert_eq!(bottom_page.bottom_left, z);
        assert_eq!(bottom_page.bottom_right, z);

        let left_page = docked_corners(
            shape,
            ardia_engine::Rect {
                x: 320.0,
                y: 0.0,
                width: 680.0,
                height: 700.0,
            },
            [1000.0, 700.0],
        );
        assert_eq!(left_page.top_left, z);
        assert_eq!(left_page.bottom_left, z);
        assert_eq!(left_page.top_right, gpui::px(10.0));
        assert_eq!(left_page.bottom_right, gpui::px(12.0));

        let right_page = docked_corners(
            shape,
            ardia_engine::Rect {
                x: 0.0,
                y: 0.0,
                width: 680.0,
                height: 700.0,
            },
            [1000.0, 700.0],
        );
        assert_eq!(right_page.top_left, gpui::px(10.0));
        assert_eq!(right_page.bottom_left, gpui::px(12.0));
        assert_eq!(right_page.top_right, z);
        assert_eq!(right_page.bottom_right, z);

        let scaled_bottom_devtools = docked_corners(
            shape,
            ardia_engine::Rect {
                x: 0.0,
                y: 400.0,
                width: 1000.0,
                height: 300.0,
            },
            [1000.9, 700.9],
        );
        assert_eq!(scaled_bottom_devtools.top_left, z);
        assert_eq!(scaled_bottom_devtools.top_right, z);
        assert_eq!(scaled_bottom_devtools.bottom_left, gpui::px(12.0));
        assert_eq!(scaled_bottom_devtools.bottom_right, gpui::px(12.0));
    }

    #[test]
    fn page_holes_cover_every_device_pixel_an_overlay_touches() {
        let bounds = Bounds::from_corners(
            gpui::point(gpui::px(10.4), gpui::px(20.6)),
            gpui::point(gpui::px(110.2), gpui::px(80.1)),
        );
        assert_eq!(
            covering_frame(bounds, 1.0),
            Some(Rect::new(10.0, 20.0, 101.0, 61.0))
        );
        assert_eq!(
            covering_frame(bounds, 1.5),
            Some(Rect::new(15.0, 30.0, 151.0, 91.0))
        );
        let empty = Bounds::from_corners(
            gpui::point(gpui::px(10.0), gpui::px(20.0)),
            gpui::point(gpui::px(10.0), gpui::px(80.0)),
        );
        assert_eq!(covering_frame(empty, 1.0), None);
        let fractional_width = Bounds::from_corners(
            gpui::point(gpui::px(10.4), gpui::px(20.0)),
            gpui::point(gpui::px(10.4), gpui::px(80.0)),
        );
        assert_eq!(covering_frame(fractional_width, 1.0), None);
        let fractional_height = Bounds::from_corners(
            gpui::point(gpui::px(10.0), gpui::px(20.6)),
            gpui::point(gpui::px(90.0), gpui::px(20.6)),
        );
        assert_eq!(covering_frame(fractional_height, 1.5), None);
        assert!(!has_area(fractional_width));
        assert_eq!(covering_frame(bounds, f32::NAN), None);
        let device_aligned_with_float_noise = Bounds::from_corners(
            gpui::point(gpui::px(99.99999), gpui::px(100.00001)),
            gpui::point(gpui::px(300.00001), gpui::px(199.99999)),
        );
        assert_eq!(
            covering_frame(device_aligned_with_float_noise, 1.5),
            Some(Rect::new(150.0, 150.0, 300.0, 150.0))
        );
    }

    #[test]
    fn a_shade_darkens_only_the_pages_drawn_beneath_it() {
        let measured = Measured {
            frames: vec![
                (TabId::new("main"), Rect::new(0.0, 0.0, 400.0, 600.0)),
                (TabId::new("side"), Rect::new(400.4, 0.0, 400.0, 600.0)),
                (TabId::new("peek"), Rect::new(100.0, 120.0, 600.0, 400.0)),
            ],
            shades: vec![(2, 0.25), (1, 0.45)],
            ..Default::default()
        };
        let shades = page_shades(&measured);
        let shaded = shades
            .iter()
            .map(|shade| {
                (
                    shade.bounds.origin.x.0,
                    shade.bounds.size.width.0,
                    shade.opacity,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            shaded,
            vec![(0, 400, 0.45), (400, 400, 0.25)],
            "the pages beneath the scrim are shaded at its opacity, the darker of two wins, and the Peek's own page never is"
        );
        assert_eq!(shades[0].id, shade_id(&TabId::new("main")));
        assert_ne!(
            shades[0].id, shades[1].id,
            "each page keeps its own shade while its slot moves"
        );
    }

    #[test]
    fn nothing_is_shaded_without_a_scrim() {
        let measured = Measured {
            frames: vec![(TabId::new("main"), Rect::new(0.0, 0.0, 400.0, 600.0))],
            ..Default::default()
        };
        assert!(page_shades(&measured).is_empty());
    }

    #[test]
    fn a_hole_cuts_only_the_pages_drawn_beneath_it() {
        let main = TabId::new("main");
        let peek = TabId::new("peek");
        let frames = [
            (main.clone(), Rect::new(0.0, 0.0, 800.0, 600.0)),
            (peek.clone(), Rect::new(100.0, 80.0, 600.0, 440.0)),
        ];
        let scrim = PageHole::new(Rect::new(0.0, 0.0, 800.0, 600.0), 12.0);
        let menu = PageHole::new(Rect::new(300.0, 200.0, 200.0, 300.0), 10.0);
        assert_eq!(
            holes_by_tab(&frames, &[(1, scrim), (2, menu)]),
            vec![(main.clone(), scrim), (main, menu), (peek, menu)]
        );
        assert!(holes_by_tab(&frames, &[(0, menu)]).is_empty());
    }

    struct ScaledHoleProbe {
        host: Arc<dyn crate::UiHost>,
    }

    impl gpui::Render for ScaledHoleProbe {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let slots = PageSlots::collect(&self.host, &WindowId::new("probe"), window, cx)
                .expect("the mock host tracks page slots");
            div()
                .size_full()
                .relative()
                .child(slots.measure(&TabId::new("page")))
                .child(
                    div()
                        .id("scaled-ancestor")
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(gpui::px(800.0))
                        .h(gpui::px(600.0))
                        .scale(0.5)
                        .child(
                            div()
                                .absolute()
                                .left(gpui::px(100.0))
                                .top(gpui::px(100.0))
                                .w(gpui::px(200.0))
                                .h(gpui::px(100.0))
                                .child(page_hole(0.0)),
                        ),
                )
        }
    }

    #[gpui::test]
    fn a_hole_follows_a_scaled_ancestor_to_where_its_surface_is_drawn(
        cx: &mut gpui::TestAppContext,
    ) {
        let mock = crate::mock::MockUiHost::new(Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::default(),
            ardia_state::IdGen::with_launch("hole-probe"),
        )));
        mock.enable_page_slots();
        let host: Arc<dyn crate::UiHost> = mock.clone();
        let window = cx.add_window(|_, _| ScaledHoleProbe { host });
        let visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(800.0), gpui::px(600.0)));
        visual.simulate_scale_factor_change(1.0);
        window
            .update(cx, |_, window, cx| {
                window.refresh();
                cx.notify();
            })
            .expect("the probe is open");
        cx.run_until_parked();
        let holes = mock.measured_page_holes();
        assert_eq!(
            holes.iter().map(|hole| hole.frame).collect::<Vec<_>>(),
            vec![Rect::new(250.0, 200.0, 100.0, 50.0)],
            "a panel at (100, 100, 200 × 100) under a half-scale ancestor about (400, 300) draws at (250, 200, 100 × 50)"
        );
    }

    #[derive(Clone, Copy)]
    enum ProbeShell {
        Popover,
        AsymmetricBorder,
    }

    #[derive(Clone, Copy)]
    struct ProbeCase {
        shell: ProbeShell,
        device_scale: f32,
        origin: (f32, f32),
        clips_itself: bool,
        ancestor_clip: Option<(f32, f32)>,
    }

    impl ProbeCase {
        fn popover_at(device_scale: f32) -> Self {
            ProbeCase {
                shell: ProbeShell::Popover,
                device_scale,
                origin: (100.0, 100.0),
                clips_itself: false,
                ancestor_clip: None,
            }
        }
    }

    struct BorderedPanelProbe {
        host: Arc<dyn crate::UiHost>,
        case: ProbeCase,
    }

    impl gpui::Render for BorderedPanelProbe {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let slots = PageSlots::collect(&self.host, &WindowId::new("probe"), window, cx)
                .expect("the mock host tracks page slots");
            let palette = crate::look::Look::new(
                &crate::mock::fresh_state(),
                "probe",
                gpui::WindowAppearance::Light,
            )
            .p;
            let case = self.case;
            let shell = match case.shell {
                ProbeShell::Popover => palette.solid_panel("bordered-panel", 10.0),
                ProbeShell::AsymmetricBorder => page_hole_shell(
                    div()
                        .id("bordered-panel")
                        .rounded(gpui::px(10.0))
                        .bg(gpui::rgb(0x223344))
                        .border_color(gpui::rgb(0x556677))
                        .border_l(gpui::px(3.0))
                        .border_t(gpui::px(0.5))
                        .border_r(gpui::px(1.0))
                        .border_b(gpui::px(2.0)),
                    10.0,
                ),
            };
            let panel = shell
                .debug_selector(|| "bordered-panel".into())
                .absolute()
                .left(gpui::px(case.origin.0))
                .top(gpui::px(case.origin.1))
                .w(gpui::px(200.0))
                .h(gpui::px(100.0))
                .when(case.clips_itself, |panel| panel.overflow_hidden());
            let overlay = match case.ancestor_clip {
                Some((width, height)) => div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(gpui::px(width))
                    .h(gpui::px(height))
                    .overflow_hidden()
                    .child(panel)
                    .into_any_element(),
                None => panel.into_any_element(),
            };
            div()
                .size_full()
                .relative()
                .child(slots.measure(&TabId::new("page")))
                .child(overlay)
        }
    }

    fn bordered_panel_holes(
        cx: &mut gpui::TestAppContext,
        case: ProbeCase,
    ) -> (Vec<PageHole>, Bounds<Pixels>) {
        let mock = crate::mock::MockUiHost::new(Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::default(),
            ardia_state::IdGen::with_launch("bordered-hole-probe"),
        )));
        mock.enable_page_slots();
        let host: Arc<dyn crate::UiHost> = mock.clone();
        let window = cx.add_window(|_, _| BorderedPanelProbe { host, case });
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(800.0), gpui::px(600.0)));
        visual.simulate_scale_factor_change(case.device_scale);
        window
            .update(cx, |_, window, cx| {
                window.refresh();
                cx.notify();
            })
            .expect("the probe is open");
        cx.run_until_parked();
        let laid_out = visual
            .debug_bounds("bordered-panel")
            .expect("the probe panel is laid out");
        (mock.measured_page_holes(), laid_out)
    }

    fn device_rect(left: f32, top: f32, right: f32, bottom: f32, scale: f32) -> Rect {
        Rect::new(
            f64::from(left * scale),
            f64::from(top * scale),
            f64::from((right - left) * scale),
            f64::from((bottom - top) * scale),
        )
    }

    #[gpui::test]
    fn a_bordered_popover_cuts_the_page_under_its_whole_border_at_every_device_scale(
        cx: &mut gpui::TestAppContext,
    ) {
        for device_scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            for clips_itself in [false, true] {
                let case = ProbeCase {
                    clips_itself,
                    ..ProbeCase::popover_at(device_scale)
                };
                let (holes, _) = bordered_panel_holes(cx, case);
                assert_eq!(
                    holes,
                    vec![PageHole::new(
                        device_rect(100.0, 100.0, 300.0, 200.0, device_scale),
                        f64::from(10.0 * device_scale),
                    )],
                    "a popover at (100, 100, 200 × 100) paints its border out to its outer edge at {device_scale}× (clips itself: {clips_itself}), so the page window must be cut under all of it"
                );
            }
        }
    }

    #[gpui::test]
    fn an_asymmetric_border_is_cut_out_to_the_shell_outer_edge(cx: &mut gpui::TestAppContext) {
        for device_scale in [1.0, 1.5, 2.0] {
            let case = ProbeCase {
                shell: ProbeShell::AsymmetricBorder,
                ..ProbeCase::popover_at(device_scale)
            };
            let (holes, _) = bordered_panel_holes(cx, case);
            assert_eq!(
                holes,
                vec![PageHole::new(
                    device_rect(100.0, 100.0, 300.0, 200.0, device_scale),
                    f64::from(10.0 * device_scale),
                )],
                "borders of 3, 0.5, 1 and 2 points all sit inside the shell's outer edge at {device_scale}×"
            );
        }
    }

    fn engine_cuts(holes: &[PageHole], x: i64, y: i64) -> bool {
        holes.iter().any(|hole| {
            let (left, top) = (hole.frame.x as i64, hole.frame.y as i64);
            let (right, bottom) = (
                (hole.frame.x + hole.frame.width) as i64,
                (hole.frame.y + hole.frame.height) as i64,
            );
            if x < left || x >= right || y < top || y >= bottom {
                return false;
            }
            let corner = (hole.radius.round() as i64).min((right - left).min(bottom - top) / 2);
            let row = (y - top).min(bottom - 1 - y);
            let inset = region_row_inset(corner, row);
            x >= left + inset && x < right - inset
        })
    }

    fn cut_exactly_where_the_clipped_shell_shows(whole: Rect, visible: Rect, radius: f64) {
        let holes = clipped_hole(whole, visible, radius);
        let unclipped = [PageHole::new(whole, radius)];
        let (left, top) = (whole.x as i64 - 2, whole.y as i64 - 2);
        let (right, bottom) = (
            (whole.x + whole.width) as i64 + 2,
            (whole.y + whole.height) as i64 + 2,
        );
        for y in top..bottom {
            for x in left..right {
                let shown = (x as f64) >= visible.x
                    && (x as f64) < visible.x + visible.width
                    && (y as f64) >= visible.y
                    && (y as f64) < visible.y + visible.height
                    && engine_cuts(&unclipped, x, y);
                assert_eq!(
                    engine_cuts(&holes, x, y),
                    shown,
                    "pixel ({x}, {y}) of a {whole:?} shell rounded {radius} and clipped to {visible:?}: {holes:?}"
                );
            }
        }
    }

    #[test]
    fn a_clipped_hole_cuts_exactly_the_rounded_shell_inside_the_clip() {
        let whole = Rect::new(0.0, 0.0, 300.0, 200.0);
        for visible in [
            Rect::new(0.0, 0.0, 260.0, 160.0),
            Rect::new(0.0, 0.0, 8.0, 160.0),
            Rect::new(0.0, 0.0, 260.0, 8.0),
            Rect::new(0.0, 0.0, 299.0, 200.0),
            Rect::new(0.0, 0.0, 300.0, 199.0),
            Rect::new(1.0, 1.0, 298.0, 198.0),
            Rect::new(40.0, 0.0, 260.0, 200.0),
            Rect::new(0.0, 30.0, 300.0, 170.0),
            Rect::new(5.0, 5.0, 3.0, 3.0),
        ] {
            cut_exactly_where_the_clipped_shell_shows(whole, visible, 12.0);
            cut_exactly_where_the_clipped_shell_shows(whole, visible, 17.5);
        }
        let holes = clipped_hole(whole, Rect::new(0.0, 0.0, 260.0, 160.0), 12.0);
        assert!(
            engine_cuts(&holes, 259, 159),
            "the corner the clip made is cut"
        );
        assert!(
            !engine_cuts(&holes, 0, 0),
            "the shell's own corner stays round"
        );
        assert!(!engine_cuts(&holes, 260, 159) && !engine_cuts(&holes, 259, 160));
        let narrow = clipped_hole(whole, Rect::new(0.0, 0.0, 8.0, 160.0), 12.0);
        assert!(
            !engine_cuts(&narrow, 0, 0),
            "a narrow right clip keeps the left corner round"
        );
        let flat = clipped_hole(whole, Rect::new(0.0, 0.0, 260.0, 8.0), 12.0);
        assert!(
            !engine_cuts(&flat, 0, 0),
            "a flat bottom clip keeps the top corner round"
        );
        let nicked = clipped_hole(whole, Rect::new(0.0, 0.0, 299.0, 200.0), 12.0);
        assert!(
            !engine_cuts(&nicked, 298, 0),
            "a clip one pixel into a round corner leaves the page outside that corner"
        );
        assert!(engine_cuts(&nicked, 298, 100) && engine_cuts(&nicked, 150, 0));
        assert_eq!(
            clipped_hole(whole, whole, 12.0),
            vec![PageHole::new(whole, 12.0)],
            "an unclipped shell is one rounded hole"
        );
        assert_eq!(
            clipped_hole(whole, Rect::new(0.0, 0.0, 260.0, 160.0), 0.0),
            vec![PageHole::new(Rect::new(0.0, 0.0, 260.0, 160.0), 0.0)],
            "a square shell is one square hole"
        );
    }

    fn x11_keeps_cut(holes: &[PageHole], scale: f64, x: i64, y: i64) -> bool {
        holes.iter().any(|hole| {
            let left = (hole.frame.x / scale).ceil() as i64;
            let top = (hole.frame.y / scale).ceil() as i64;
            let right = ((hole.frame.x + hole.frame.width) / scale).floor() as i64;
            let bottom = ((hole.frame.y + hole.frame.height) / scale).floor() as i64;
            x >= left && x < right && y >= top && y < bottom
        })
    }

    #[test]
    fn a_clipped_hole_keeps_every_whole_dip_on_an_x11_page_at_twice_scale() {
        let whole = Rect::new(20.0, 20.0, 300.0, 200.0);
        let unclipped = [PageHole::new(whole, 12.0)];
        for visible in [
            Rect::new(20.0, 20.0, 260.0, 160.0),
            Rect::new(20.0, 20.0, 300.0, 9.0),
            Rect::new(20.0, 31.0, 300.0, 189.0),
            Rect::new(20.0, 20.0, 8.0, 160.0),
            Rect::new(41.0, 20.0, 279.0, 200.0),
            Rect::new(20.0, 20.0, 299.0, 200.0),
        ] {
            let holes = clipped_hole(whole, visible, 12.0);
            for dip_y in 5..115 {
                for dip_x in 5..165 {
                    let every_device_pixel_shows = (0..2).all(|dy| {
                        (0..2).all(|dx| {
                            let (x, y) = (dip_x * 2 + dx, dip_y * 2 + dy);
                            (x as f64) >= visible.x
                                && (x as f64) < visible.x + visible.width
                                && (y as f64) >= visible.y
                                && (y as f64) < visible.y + visible.height
                                && engine_cuts(&unclipped, x, y)
                        })
                    });
                    assert_eq!(
                        x11_keeps_cut(&holes, 2.0, dip_x, dip_y),
                        every_device_pixel_shows,
                        "DIP ({dip_x}, {dip_y}) of a shell clipped to {visible:?} at 2x: {holes:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_clipped_hole_rounds_its_corners_to_the_engine_insets() {
        let holes = clipped_hole(
            Rect::new(0.0, 0.0, 20.0, 10.0),
            Rect::new(0.0, 0.0, 15.0, 10.0),
            4.0,
        );
        for (x, y) in [
            (2, 0),
            (1, 1),
            (0, 2),
            (14, 0),
            (14, 9),
            (2, 9),
            (1, 8),
            (0, 7),
        ] {
            assert!(
                engine_cuts(&holes, x, y),
                "({x}, {y}) is inside the rounded shell"
            );
        }
        for (x, y) in [(1, 0), (0, 0), (0, 1), (1, 9), (0, 8), (15, 0), (15, 5)] {
            assert!(
                !engine_cuts(&holes, x, y),
                "({x}, {y}) is outside the clipped shell"
            );
        }
    }

    #[gpui::test]
    fn an_ancestor_clip_bounds_the_cut_to_what_is_drawn(cx: &mut gpui::TestAppContext) {
        for device_scale in [1.0_f32, 1.75, 2.0] {
            let case = ProbeCase {
                ancestor_clip: Some((260.0, 160.0)),
                ..ProbeCase::popover_at(device_scale)
            };
            let (holes, _) = bordered_panel_holes(cx, case);
            let at = |points: f32| (points * device_scale) as i64;
            let (left, top, right, bottom) = (at(100.0), at(100.0), at(260.0), at(160.0));
            for (x, y) in [
                (right - 1, bottom - 1),
                (right - 1, top),
                (left, bottom - 1),
                (left + at(10.0), top),
                (left, top + at(10.0)),
            ] {
                assert!(
                    engine_cuts(&holes, x, y),
                    "at {device_scale}× the popover shows at device pixel ({x}, {y}) inside the clip, so the page is cut there: {holes:?}"
                );
            }
            for (x, y) in [
                (right, bottom - 1),
                (right - 1, bottom),
                (left, top),
                (left - 1, top + at(20.0)),
            ] {
                assert!(
                    !engine_cuts(&holes, x, y),
                    "at {device_scale}× device pixel ({x}, {y}) is outside the clipped popover, so the page keeps it: {holes:?}"
                );
            }
        }
    }

    #[gpui::test]
    fn a_popover_at_a_fractional_origin_is_cut_exactly_where_it_is_laid_out(
        cx: &mut gpui::TestAppContext,
    ) {
        for device_scale in [1.0, 1.25, 1.5, 1.75, 2.5] {
            let case = ProbeCase {
                origin: (100.3, 100.6),
                ..ProbeCase::popover_at(device_scale)
            };
            let (holes, laid_out) = bordered_panel_holes(cx, case);
            let edges = [
                f32::from(laid_out.left()) * device_scale,
                f32::from(laid_out.top()) * device_scale,
                f32::from(laid_out.right()) * device_scale,
                f32::from(laid_out.bottom()) * device_scale,
            ]
            .map(f32::round);
            assert_eq!(
                holes,
                vec![PageHole::new(
                    Rect::new(
                        f64::from(edges[0]),
                        f64::from(edges[1]),
                        f64::from(edges[2] - edges[0]),
                        f64::from(edges[3] - edges[1]),
                    ),
                    f64::from(10.0 * device_scale),
                )],
                "a popover laid out at {laid_out:?} at {device_scale}× covers those device pixels and no others"
            );
        }
    }

    struct DeferredCoverProbe {
        host: Arc<dyn crate::UiHost>,
    }

    impl gpui::Render for DeferredCoverProbe {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let slots = PageSlots::collect(&self.host, &WindowId::new("win"), window, cx)
                .expect("the probe tracks page slots");
            let overlay = div()
                .size_full()
                .child(gpui::deferred(
                    div()
                        .absolute()
                        .left(gpui::px(40.0))
                        .top(gpui::px(50.0))
                        .w(gpui::px(120.0))
                        .h(gpui::px(40.0))
                        .bg(gpui::rgb(0x112233))
                        .child(gpui::deferred(
                            div()
                                .absolute()
                                .left(gpui::px(220.0))
                                .top(gpui::px(100.0))
                                .w(gpui::px(80.0))
                                .h(gpui::px(60.0))
                                .bg(gpui::rgb(0x445566)),
                        )),
                ))
                .into_any_element();
            div()
                .size_full()
                .relative()
                .child(slots.measure(&TabId::new("page")))
                .child(page_hole_cover(overlay))
        }
    }

    #[gpui::test]
    fn deferred_and_nested_deferred_overlays_inside_page_hole_cover_record_holes(
        cx: &mut gpui::TestAppContext,
    ) {
        let mock = crate::mock::MockUiHost::new(Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::default(),
            ardia_state::IdGen::with_launch("deferred-cover"),
        )));
        mock.enable_page_slots();
        let host: Arc<dyn crate::UiHost> = mock.clone();
        let window = cx.add_window(|_, _| DeferredCoverProbe { host });
        let visual = gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(800.0), gpui::px(600.0)));
        visual.simulate_scale_factor_change(1.0);
        window
            .update(cx, |_, window, cx| {
                window.refresh();
                cx.notify();
            })
            .expect("the probe is open");
        cx.run_until_parked();
        let frames: Vec<Rect> = mock
            .measured_page_holes()
            .into_iter()
            .map(|hole| hole.frame)
            .collect();
        assert!(
            frames.contains(&Rect::new(40.0, 50.0, 120.0, 40.0)),
            "deferred overlay surface should produce a page hole, got {frames:?}"
        );
        assert!(
            frames.contains(&Rect::new(260.0, 150.0, 80.0, 60.0)),
            "nested deferred overlay surface should also produce a page hole, got {frames:?}"
        );
    }

    #[test]
    fn hole_corners_follow_the_ui_scale_the_paint_scale_and_the_display() {
        assert_eq!(hole_radius(12.0, 1.0, 1.0, 1.0), 12.0);
        assert_eq!(hole_radius(12.0, 1.25, 1.0, 2.0), 30.0);
        assert_eq!(hole_radius(12.0, 0.875, 1.0, 1.0), 10.5);
        assert_eq!(hole_radius(12.0, 1.0, 0.5, 2.0), 12.0);
        assert_eq!(hole_radius(-3.0, 1.0, 1.0, 1.0), 0.0);
        assert_eq!(hole_radius(12.0, f32::NAN, 1.0, 1.0), 0.0);
    }

    #[gpui::test]
    fn desktop_menus_and_the_command_bar_cut_holes_where_they_draw_over_the_page(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::msg::{MenuTarget, Msg};
        use crate::tests::support::Browser;
        let browser = Browser::open_with(cx, |host| host.enable_page_slots());
        let visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(1150.0), gpui::px(820.0)));
        visual.simulate_scale_factor_change(1.0);
        let holes = |cx: &mut gpui::TestAppContext| {
            browser.redraw(cx);
            cx.run_until_parked();
            browser.host.measured_page_holes()
        };
        let send = |cx: &mut gpui::TestAppContext, msg: Msg| {
            browser
                .handle
                .update(cx, |view, window, cx| view.handle(msg, window, cx))
                .expect("the window is open");
        };
        assert!(holes(cx).is_empty(), "nothing is drawn over the page");
        let page = browser.host.measured_page_slots()[0].1;
        let at = gpui::point(
            gpui::px((page.x + 120.0) as f32),
            gpui::px((page.y + 120.0) as f32),
        );
        send(cx, Msg::Menu(Some((MenuTarget::SidebarOverflow, at))));
        let menu = holes(cx);
        let inside = |hole: &PageHole, x: f64, y: f64| {
            hole.frame.x <= x
                && hole.frame.y <= y
                && x < hole.frame.x + hole.frame.width
                && y < hole.frame.y + hole.frame.height
        };
        let probe = (page.x + 130.0, page.y + 130.0);
        assert!(
            menu.iter()
                .any(|hole| inside(hole, probe.0, probe.1) && hole.radius > 0.0),
            "the menu at {at:?} leaves no hole in the page: {menu:?}"
        );
        assert!(
            menu.iter()
                .all(|hole| hole.frame.width < page.width && hole.frame.height < page.height),
            "a menu cuts only itself out of the page: {menu:?}"
        );
        send(cx, Msg::CloseOverlays);
        assert!(holes(cx).is_empty(), "a closed menu gives the page back");
        browser.keys(cx, "cmd-l");
        let bar = holes(cx);
        assert!(
            !bar.is_empty(),
            "the command bar over the page leaves no hole in it"
        );
        assert!(
            bar.iter().any(|hole| hole.frame.width >= 300.0),
            "the command bar's hole is too small: {bar:?}"
        );
    }

    fn slotted_browser(cx: &mut gpui::TestAppContext) -> crate::tests::support::Browser {
        let browser =
            crate::tests::support::Browser::open_with(cx, |host| host.enable_page_slots());
        let visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(1150.0), gpui::px(820.0)));
        visual.simulate_scale_factor_change(1.0);
        browser.redraw(cx);
        cx.run_until_parked();
        browser
    }

    #[gpui::test]
    fn a_press_in_the_page_closes_an_open_menu_as_the_click_catcher_would(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::msg::{MenuTarget, Msg};
        let browser = slotted_browser(cx);
        let tab = browser.active();
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.handle(
                    Msg::Menu(Some((
                        MenuTarget::SidebarOverflow,
                        gpui::point(gpui::px(400.0), gpui::px(200.0)),
                    ))),
                    window,
                    cx,
                )
            })
            .expect("the window is open");
        browser.redraw(cx);
        cx.run_until_parked();
        assert!(browser.view(cx, |view| view.ui.menu.is_some()));
        assert!(
            browser.host.page_is_inert(&browser.window),
            "an open menu holds presses away from the page"
        );
        browser.host.press_page(&browser.window);
        cx.run_until_parked();
        assert!(
            browser.view(cx, |view| view.ui.menu.is_none()),
            "a press in the page closes the menu"
        );
        browser.redraw(cx);
        cx.run_until_parked();
        assert!(
            !browser.host.page_is_inert(&browser.window),
            "the page takes presses again once the menu is gone"
        );
        browser.redraw(cx);
        cx.run_until_parked();
        browser.host.press_page(&browser.window);
        cx.run_until_parked();
        assert_eq!(
            browser.active(),
            tab,
            "a press with nothing open changes nothing"
        );
    }

    #[test]
    fn overlay_surfaces_merge_what_overlaps_and_keep_separate_badges_apart() {
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)))
        };
        let merged = merged_surfaces(vec![
            (rect(10.0, 10.0, 40.0, 20.0), px(6.0)),
            (rect(14.0, 14.0, 8.0, 10.0), px(0.0)),
            (rect(200.0, 300.0, 40.0, 20.0), px(4.0)),
        ]);
        assert_eq!(
            merged,
            vec![
                (rect(10.0, 10.0, 40.0, 20.0), px(6.0)),
                (rect(200.0, 300.0, 40.0, 20.0), px(4.0)),
            ],
            "a label inside its badge adds nothing, and two badges stay two holes"
        );
        let pieces = merged_surfaces(vec![
            (rect(3.0, 1.0, 34.0, 22.0), px(0.0)),
            (rect(0.0, 0.0, 40.0, 1.0), px(6.0)),
            (rect(0.0, 23.0, 40.0, 1.0), px(6.0)),
            (rect(0.0, 1.0, 3.0, 22.0), px(6.0)),
            (rect(37.0, 1.0, 3.0, 22.0), px(6.0)),
        ]);
        assert_eq!(
            pieces,
            vec![(rect(0.0, 0.0, 40.0, 24.0), px(6.0))],
            "a rounded badge painted as touching pieces is one hole"
        );
    }

    #[test]
    fn a_full_size_wrapper_with_only_a_border_cuts_four_strips_and_leaves_the_page_center() {
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)))
        };
        let strips = vec![
            (rect(0.0, 0.0, 1000.0, 2.0), px(0.0)),
            (rect(0.0, 798.0, 1000.0, 2.0), px(0.0)),
            (rect(0.0, 2.0, 2.0, 796.0), px(0.0)),
            (rect(998.0, 2.0, 2.0, 796.0), px(0.0)),
        ];
        let holes = merged_surfaces(strips.clone());
        assert_eq!(holes, strips, "each border strip stays its own thin hole");
        let center = gpui::point(px(500.0), px(400.0));
        assert!(
            holes.iter().all(|(bounds, _)| !bounds.contains(&center)),
            "the page center stays uncovered"
        );
    }

    #[test]
    fn many_separate_badges_keep_the_largest_and_never_span_the_gaps_between_them() {
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)))
        };
        let badges: Vec<(Bounds<Pixels>, Pixels)> = (0..35)
            .map(|index| {
                let side = if index >= 32 { 20.0 } else { 12.0 };
                (rect(index as f32 * 30.0, 0.0, side, side), px(4.0))
            })
            .collect();
        let holes = merged_surfaces(badges.clone());
        assert_eq!(holes.len(), MAX_SURFACE_HOLES);
        for (bounds, _) in &holes {
            assert!(
                badges.iter().any(|(badge, _)| badge == bounds),
                "{bounds:?} is one badge, not a box across the gaps"
            );
        }
        for (badge, _) in &badges[32..] {
            assert!(
                holes.iter().any(|(bounds, _)| bounds == badge),
                "the larger badges are kept first"
            );
        }
        let gap = gpui::point(px(20.0), px(6.0));
        assert!(holes.iter().all(|(bounds, _)| !bounds.contains(&gap)));
    }

    #[gpui::test]
    fn a_hole_drawn_in_a_cached_part_is_measured_again_when_the_part_is_reused(
        cx: &mut gpui::TestAppContext,
    ) {
        let visual = cx.add_empty_window();
        visual.update(|window, cx| {
            let window_id = window.window_handle().window_id();
            let measured: Shared = Rc::new(RefCell::new(Measured::default()));
            OPEN_SLOTS.with_borrow_mut(|open| open.insert(window_id, Rc::clone(&measured)));
            let hole = PageHole::new(Rect::new(10.0, 20.0, 30.0, 40.0), 4.0);
            let hooks = crate::window::parts::collecting_reuse_hooks(|| {
                record_hole(window_id, &measured, None, hole, None, &[])
            });
            assert_eq!(measured.borrow().holes, vec![(0, hole)]);
            assert_eq!(
                hooks.len(),
                1,
                "the hole leaves a hook for when its part is reused"
            );
            measured.borrow_mut().holes.clear();
            for hook in &hooks {
                hook(window, cx);
            }
            assert_eq!(
                measured.borrow().holes,
                vec![(0, hole)],
                "reusing the cached part measures its hole again"
            );
            OPEN_SLOTS.with_borrow_mut(|open| open.remove(&window_id));
        });
    }

    #[derive(Clone, PartialEq)]
    struct CardSpec;

    struct PanedHoleProbe {
        host: Arc<dyn crate::UiHost>,
        state: Arc<ardia_state::BrowserState>,
        browser: Arc<ardia_state::windows::BrowserWindow>,
        look: crate::look::Look,
        layout: crate::window::layout::ChromeLayout,
        ui: crate::window::chrome::ChromeUi,
        sections: Rc<crate::sidebar::model::Sections>,
        rename: gpui::Entity<crate::primitives::text_input::TextInput>,
        emit: crate::msg::Emit,
        pane: crate::window::panes::PaneSlot<CardSpec>,
    }

    impl PanedHoleProbe {
        fn ignore(&mut self, _: crate::msg::Msg, _: &mut Window, _: &mut gpui::Context<Self>) {}
    }

    fn card_in_a_part(
        c: &crate::window::chrome::Chrome,
        _: &CardSpec,
        _: &mut Window,
        _: &mut gpui::App,
    ) -> gpui::AnyElement {
        crate::window::parts::sidebar_part(c, "probe-card", 0, false, |_| {
            gpui::deferred(
                div()
                    .absolute()
                    .left(gpui::px(100.0))
                    .top(gpui::px(100.0))
                    .w(gpui::px(200.0))
                    .h(gpui::px(100.0))
                    .child(page_hole(0.0)),
            )
            .into_any_element()
        })
    }

    type PaneBody = fn(
        &crate::window::chrome::Chrome,
        &CardSpec,
        &mut Window,
        &mut gpui::App,
    ) -> gpui::AnyElement;

    #[derive(Clone, Copy)]
    struct Growing {
        height: f32,
        pane: Option<gpui::EntityId>,
        part: Option<gpui::EntityId>,
    }

    const UNGROWN: Growing = Growing {
        height: 20.0,
        pane: None,
        part: None,
    };

    thread_local! {
        static GROWING: std::cell::Cell<Growing> = const { std::cell::Cell::new(UNGROWN) };
    }

    fn part_above_a_row(
        c: &crate::window::chrome::Chrome,
        _: &CardSpec,
        _: &mut Window,
        _: &mut gpui::App,
    ) -> gpui::AnyElement {
        let pane = crate::window::panes::drawing_pane();
        div()
            .flex()
            .flex_col()
            .child(crate::window::parts::sidebar_part(
                c,
                "growing",
                0,
                false,
                move |_| {
                    let part = crate::window::parts::drawing_part();
                    let height = GROWING.get().height;
                    GROWING.set(Growing { height, pane, part });
                    div().h(gpui::px(height)).into_any_element()
                },
            ))
            .child(
                div()
                    .h(gpui::px(10.0))
                    .debug_selector(|| "below-part".into()),
            )
            .into_any_element()
    }

    impl gpui::Render for PanedHoleProbe {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let slots = PageSlots::collect(&self.host, &WindowId::new("probe"), window, cx)
                .expect("the mock host tracks page slots");
            let chrome = crate::window::chrome::Chrome {
                drag_source: Default::default(),
                memo: Default::default(),
                state: &self.state,
                window: &self.browser,
                look: &self.look,
                p: &self.look.p,
                layout: &self.layout,
                emit: &self.emit,
                host: &self.host,
                ui: &self.ui,
                active: None,
                rename_input: &self.rename,
                sections: &self.sections,
                toast_focus: None,
            };
            let pane = self.pane.place(&chrome, &CardSpec, cx);
            div()
                .size_full()
                .relative()
                .child(slots.measure(&TabId::new("page")))
                .child(pane)
        }
    }

    fn open_paned_probe(
        cx: &mut gpui::TestAppContext,
        body: PaneBody,
    ) -> (
        Arc<crate::mock::MockUiHost>,
        gpui::WindowHandle<PanedHoleProbe>,
    ) {
        let browser =
            crate::tests::support::Browser::open_with(cx, |host| host.enable_page_slots());
        let layout = browser
            .handle
            .read_with(cx, |view, _| {
                *view.layout.as_ref().expect("a laid out window")
            })
            .expect("the window is open");
        let state = browser.state();
        let shown = state
            .window(browser.window.as_str())
            .cloned()
            .expect("the browser window");
        let mock = crate::mock::MockUiHost::new(Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::default(),
            ardia_state::IdGen::with_launch("paned-hole"),
        )));
        mock.enable_page_slots();
        let host: Arc<dyn crate::UiHost> = mock.clone();
        let probe = cx.add_window(|_, cx| PanedHoleProbe {
            look: crate::look::Look::new(
                &state,
                browser.window.as_str(),
                gpui::WindowAppearance::Light,
            ),
            host,
            state: Arc::clone(&state),
            browser: shown,
            layout,
            ui: crate::window::chrome::ChromeUi::default(),
            sections: Rc::new(crate::sidebar::model::Sections::default()),
            rename: cx.new(|cx| crate::primitives::text_input::TextInput::new("Name", cx)),
            emit: crate::msg::Emit::new(cx.weak_entity(), PanedHoleProbe::ignore),
            pane: crate::window::panes::PaneSlot::new(body, cx),
        });
        let visual = gpui::VisualTestContext::from_window(probe.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(800.0), gpui::px(600.0)));
        visual.simulate_scale_factor_change(1.0);
        probe
            .update(cx, |_, window, cx| {
                window.refresh();
                cx.notify();
            })
            .expect("the probe is open");
        cx.run_until_parked();
        (mock, probe)
    }

    #[gpui::test]
    fn a_cached_part_that_outgrows_its_size_moves_the_row_below_it(cx: &mut gpui::TestAppContext) {
        GROWING.set(UNGROWN);
        let (_, probe) = open_paned_probe(cx, part_above_a_row);
        let mut visual = gpui::VisualTestContext::from_window(probe.into(), cx);
        let row_top = |visual: &mut gpui::VisualTestContext| {
            visual.debug_bounds("below-part").expect("the row").top()
        };
        assert_eq!(row_top(&mut visual), gpui::px(20.0));
        let drawn = GROWING.get();
        GROWING.set(Growing {
            height: 60.0,
            ..drawn
        });
        visual.update(|_, cx| {
            cx.notify(drawn.part.expect("drawn in a part"));
            cx.notify(drawn.pane.expect("drawn in a pane"));
        });
        visual.run_until_parked();
        visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        assert_eq!(row_top(&mut visual), gpui::px(60.0));
    }

    #[gpui::test]
    fn a_deferred_hole_in_a_cached_pane_and_part_is_still_cut_on_the_next_frame(
        cx: &mut gpui::TestAppContext,
    ) {
        let (mock, probe) = open_paned_probe(cx, card_in_a_part);
        let cut = |mock: &crate::mock::MockUiHost| {
            mock.measured_page_holes_for(&TabId::new("page"))
                .iter()
                .any(|hole| hole.frame.width >= 200.0 && hole.frame.height >= 100.0)
        };
        assert!(cut(&mock), "the deferred card in the part cuts its hole");
        for frame in 2..=3 {
            probe
                .update(cx, |_, _, cx| cx.notify())
                .expect("the probe is open");
            cx.run_until_parked();
            assert!(
                cut(&mock),
                "frame {frame}: the pane and part are drawn fresh rather than from their caches, so the hole is still cut"
            );
        }
    }

    #[gpui::test]
    fn a_press_in_the_page_closes_downloads_without_reaching_the_page(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_state::windows::Popover;
        let browser = slotted_browser(cx);
        browser.act(
            cx,
            ardia_state::Action::SetPopover {
                window: browser.window.clone(),
                popover: Some(Popover::Downloads),
            },
        );
        browser.redraw(cx);
        cx.run_until_parked();
        assert!(
            browser.host.page_is_inert(&browser.window),
            "open Downloads holds presses away from the page"
        );
        browser.host.press_page(&browser.window);
        cx.run_until_parked();
        browser.redraw(cx);
        cx.run_until_parked();
        assert_eq!(
            browser
                .state()
                .window(browser.window.as_str())
                .and_then(|window| window.chrome.popover.clone()),
            None,
            "a press in the page closes Downloads"
        );
        assert!(
            !browser.host.page_is_inert(&browser.window),
            "the page takes presses again once Downloads is gone"
        );
    }

    #[gpui::test]
    fn a_modal_sheet_covers_the_whole_page_so_the_page_cannot_be_pressed(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::msg::Msg;
        let browser = slotted_browser(cx);
        let page = browser.host.measured_page_slots()[0].1;
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.handle(
                    Msg::People(crate::profiles::layer::PeopleMsg::CreateProfile),
                    window,
                    cx,
                )
            })
            .expect("the window is open");
        browser.redraw(cx);
        cx.run_until_parked();
        let holes = browser.host.measured_page_holes();
        assert!(
            holes.iter().any(|hole| {
                hole.frame.x <= page.x
                    && hole.frame.y <= page.y
                    && hole.frame.x + hole.frame.width >= page.x + page.width
                    && hole.frame.y + hole.frame.height >= page.y + page.height
            }),
            "the sheet's scrim covers {page:?}: {holes:?}"
        );
    }

    #[gpui::test]
    fn the_find_bar_cuts_its_hole_in_the_page_it_searches(cx: &mut gpui::TestAppContext) {
        let browser = slotted_browser(cx);
        let (tab, page) = browser.host.measured_page_slots()[0].clone();
        assert!(browser.host.measured_page_holes_for(&tab).is_empty());
        browser.keys(cx, "cmd-f");
        browser.redraw(cx);
        cx.run_until_parked();
        let holes = browser.host.measured_page_holes_for(&tab);
        assert!(
            holes.iter().any(|hole| {
                hole.frame.x > page.x + page.width / 2.0
                    && hole.frame.y >= page.y
                    && hole.frame.y < page.y + page.height / 3.0
                    && hole.radius > 0.0
            }),
            "the find bar at the page's top right leaves no hole: {holes:?}"
        );
    }

    #[gpui::test]
    fn search_tabs_and_the_icon_picker_close_like_any_other_overlay(cx: &mut gpui::TestAppContext) {
        use crate::msg::Msg;
        let browser = slotted_browser(cx);
        let tab = browser.active();
        browser.new_tab(cx, "https://second.example/");
        let key = browser.window.as_str().to_owned();
        let send = |cx: &mut gpui::TestAppContext, msg: Msg| {
            browser
                .handle
                .update(cx, |view, window, cx| view.handle(msg, window, cx))
                .expect("the window is open");
            browser.redraw(cx);
            cx.run_until_parked();
        };

        send(cx, Msg::command("searchTabs"));
        assert!(crate::sidebar::search_tabs::is_open(&key));
        browser.host.press_page(&browser.window);
        cx.run_until_parked();
        assert!(
            !crate::sidebar::search_tabs::is_open(&key),
            "a press in the page closes Search Tabs"
        );

        send(cx, Msg::command("searchTabs"));
        assert!(crate::sidebar::search_tabs::is_open(&key));
        send(cx, Msg::CloseOverlays);
        assert!(!crate::sidebar::search_tabs::is_open(&key));

        browser
            .handle
            .update(cx, |view, window, cx| {
                crate::sidebar::icon_picker::open(
                    view,
                    crate::sidebar::icon_picker::Target::Tab(tab.clone()),
                    window,
                    cx,
                )
            })
            .expect("the window is open");
        browser.redraw(cx);
        cx.run_until_parked();
        assert!(crate::sidebar::icon_picker::is_open(&key));
        browser.host.press_page(&browser.window);
        cx.run_until_parked();
        assert!(
            !crate::sidebar::icon_picker::is_open(&key),
            "a press in the page closes the icon picker"
        );
    }

    #[gpui::test]
    fn the_tile_letters_editor_cuts_its_hole_and_closes_like_any_other_overlay(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::msg::Msg;
        let browser = slotted_browser(cx);
        let tab = browser.active();
        let key = browser.window.as_str().to_owned();
        crate::sidebar::tile_letters::open(&key, Some(tab));
        browser.redraw(cx);
        cx.run_until_parked();
        assert!(browser.bounds(cx, "tile-letters").is_some());
        assert!(
            browser
                .host
                .measured_page_holes()
                .iter()
                .any(|hole| hole.radius > 0.0),
            "the tile letters editor cuts its rounded hole"
        );
        assert!(browser.host.page_is_inert(&browser.window));
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.handle(Msg::CloseOverlays, window, cx)
            })
            .expect("the window is open");
        cx.run_until_parked();
        assert!(crate::sidebar::tile_letters::open_tab(&key).is_none());
    }

    #[gpui::test]
    fn closing_overlays_cancels_an_open_tab_switcher(cx: &mut gpui::TestAppContext) {
        use crate::msg::Msg;
        use ardia_state::Action;
        let browser = crate::tests::support::Browser::open(cx);
        browser.act(
            cx,
            crate::settings::panes::update_settings(
                ardia_state::settings::SettingsPatch::new().set("tabSwitcherOrder", "inOrder"),
            ),
        );
        let first = browser.active();
        for i in 0..3 {
            browser.new_tab(cx, &format!("https://switch{i}.example/"));
        }
        browser.act(cx, Action::ActivateTab { tab: first.clone() });
        let switcher_keys = {
            let state = browser.state();
            let map = state.shortcut_map(ardia_state::shortcuts::Platform::current());
            crate::keybindings::keystroke(map.primary("tabSwitcher:forward").expect("bound"))
                .expect("typeable")
        };
        gpui::VisualTestContext::from_window(browser.handle.into(), cx)
            .simulate_modifiers_change(gpui::Modifiers::control());
        cx.simulate_keystrokes(browser.handle.into(), &switcher_keys);
        cx.run_until_parked();
        let key = browser.window.as_str().to_owned();
        assert!(crate::sidebar::tab_switcher::is_open(&key));
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.handle(Msg::CloseOverlays, window, cx)
            })
            .expect("the window is open");
        cx.run_until_parked();
        assert!(
            !crate::sidebar::tab_switcher::is_open(&key),
            "closing overlays cancels the tab switcher"
        );
        assert_eq!(browser.active(), first, "a cancelled switch stays put");
    }

    #[test]
    fn notch_rectangles_do_not_merge_and_dense_overlays_stay_bounded() {
        let top = Bounds::new(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(20.0), px(19.0)),
        );
        let strip = Bounds::new(
            gpui::point(px(0.0), px(19.0)),
            gpui::size(px(19.0), px(1.0)),
        );
        let kept = merged_surfaces(vec![(top, px(0.0)), (strip, px(0.0))]);
        assert_eq!(
            kept.len(),
            2,
            "a 1x1 notch must not merge into a 20x20 hole"
        );

        let exact_bottom = Bounds::new(
            gpui::point(px(0.0), px(19.0)),
            gpui::size(px(20.0), px(1.0)),
        );
        let joined = merged_surfaces(vec![(top, px(0.0)), (exact_bottom, px(0.0))]);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].0.size, gpui::size(px(20.0), px(20.0)));

        let dense: Vec<Surface> = (0..20_000)
            .map(|index| {
                let col = (index % 200) as f32;
                let row = (index / 200) as f32;
                (
                    Bounds::new(
                        gpui::point(px(col * 10.0), px(row * 10.0)),
                        gpui::size(px(4.0), px(4.0)),
                    ),
                    px(0.0),
                )
            })
            .collect();
        let budgeted = merged_surfaces(dense);
        assert_eq!(budgeted.len(), MAX_SURFACE_HOLES);

        let next = f32::from_bits(1.0_f32.to_bits() + 1);
        let left_piece = Bounds::new(gpui::point(px(0.0), px(0.0)), gpui::size(px(1.0), px(10.0)));
        let right_piece = Bounds::new(
            gpui::point(px(next), px(0.0)),
            gpui::size(px(10.0), px(10.0)),
        );
        assert!(
            !covers_without_gaps(&[left_piece, right_piece]),
            "a one-ulp positive gap must not pass midpoint coverage"
        );
    }
}
