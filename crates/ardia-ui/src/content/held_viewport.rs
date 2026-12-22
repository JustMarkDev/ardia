use ardia_engine::Rect as EngineRect;
use ardia_state::TabId;
use ardia_state::model::{EffectiveLayout, Orientation};
use ardia_state::splits::{SplitSlot, SplitView as Split};
use ardia_state::tabs::Tab;
use gpui::{AnyElement as El, Corners, IntoElement, ParentElement, Pixels, Styled, Window, div};

use crate::content::split_view::{Divider, build_split_geometry, cut, pane_rects, split_geometry};
use crate::window::{browser_window::BrowserWindowView, chrome::Chrome, layout::*};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raster {
    pub interface: f32,
    pub device: f32,
}

impl Raster {
    pub fn new(device: f32) -> Self {
        let interface = crate::scale::current();
        Self { interface, device }
    }
    pub fn of(c: &Chrome) -> Self {
        Self::new(f32::from_bits(c.ui.scale_bits))
    }
    fn sane(self) -> (f32, f32) {
        let ok = |s: f32| if s.is_finite() && s > 0.0 { s } else { 1.0 };
        (ok(self.interface), ok(self.device))
    }
    pub fn device_dots(self, points: f32) -> f32 {
        let (i, d) = self.sane();
        let dots = points * i * d;
        (dots.abs() - 0.5).ceil().copysign(dots)
    }
    pub fn points(self, dots: f32) -> f32 {
        let (i, d) = self.sane();
        dots / d / i
    }
    pub fn snap_pane(self, bx: f32, lx: f32, w: f32) -> (f32, f32) {
        let l = self.device_dots(bx) + self.device_dots(lx);
        (l, l + self.device_dots(w).max(0.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedSpan {
    pub vis_left: f32,
    pub vis_right: f32,
    pub vp_left: f32,
    pub vp_width: f32,
    pub clipped: bool,
}

impl PlacedSpan {
    pub fn resting_offset(self) -> gpui::Point<gpui::ScaledPixels> {
        let (dx, z) = (self.vp_left - self.vis_left, gpui::ScaledPixels(0.0));
        gpui::point(gpui::ScaledPixels(dx), z)
    }
}

pub fn place_held_pane(px: f32, vis: Rect, hx: f32, vp: Rect, r: Raster) -> PlacedSpan {
    let (vis_left, vis_right) = r.snap_pane(px, vis.x, vis.w);
    let (vp_left, vp_right) = r.snap_pane(hx, vp.x, vp.w);
    let vp_width = vp_right - vp_left;
    let clipped = vp_width > vis_right - vis_left;
    PlacedSpan {
        vis_left,
        vis_right,
        vp_left,
        vp_width,
        clipped,
    }
}

pub fn quantize_held_card(c: Rect, n: Rect, s: Option<&Split>, g: f32, r: Raster) -> Rect {
    let (mut left, mut right) = r.snap_pane(c.x, 0.0, c.w);
    let full = r.snap_pane(n.x, 0.0, n.w);
    let span = |sizes: &[f64]| {
        let h = cut(n.w, sizes, g);
        let (Some(&(a, aw)), Some(&(b, bw))) = (h.first(), h.last()) else {
            return full;
        };
        let l = r.snap_pane(n.x, a, aw).0;
        (l, r.snap_pane(n.x, b, bw).1.max(l))
    };
    let (mut hl, mut hr) = full;
    if let Some(s) = s {
        if s.orientation == Orientation::Horizontal {
            let sz: Vec<f64> = s.slots.iter().map(SplitSlot::size).collect();
            (hl, hr) = span(&sz);
        } else {
            for slot in &s.slots {
                if let SplitSlot::Stack { stack_sizes, .. } = slot {
                    let (cl, cr) = span(stack_sizes);
                    if cr - cl < hr - hl {
                        (hl, hr) = (cl, cr);
                    }
                }
            }
        }
    }
    let excess = (right - left) - (hr - hl);
    if excess > 0.0 {
        let trim = (hl - left).max(0.0).min(excess);
        left += trim;
        right = (right - (excess - trim)).max(left);
    }
    Rect::new(r.points(left), c.y, r.points(right - left), c.h)
}

fn cut_within(page: Rect, nat: Rect, sizes: &[f64], gap: f32, r: Raster) -> Vec<(f32, f32)> {
    let mut sp = Vec::with_capacity(sizes.len());
    for (a, w) in cut(nat.w, sizes, gap) {
        sp.push(r.snap_pane(nat.x, a, w));
    }
    let gap_at = |i: usize| sp.get(i + 1).map_or(0.0, |&(b, _)| (b - sp[i].1).max(0.0));
    let (vl, vr) = r.snap_pane(page.x, 0.0, page.w);
    let gaps: f32 = (0..sp.len().saturating_sub(1)).map(gap_at).sum();
    let (free, mut cur, mut used) = ((vr - vl - gaps).max(0.0), vl, 0.0);
    let mut out = Vec::with_capacity(sizes.len());
    for (i, &share) in sizes.iter().enumerate() {
        let left = (free - used).max(0.0);
        let cap = sp.get(i).map_or(left, |&(l, r)| r - l);
        let dw = if i + 1 == sizes.len() {
            left.min(cap)
        } else {
            let tail: f32 = sp[i + 1..].iter().map(|&(l, r)| r - l).sum();
            let hi = cap.min(left);
            let lo = (left - tail).max(0.0).min(hi);
            (free * share as f32).round().clamp(lo, hi)
        };
        out.push((r.points(cur - vl), r.points(dw)));
        cur += dw + gap_at(i);
        used += dw;
    }
    out
}

pub struct HeldSplit {
    pub panes: Vec<(TabId, Rect)>,
    pub dividers: Vec<Divider>,
    pub viewports: Vec<(TabId, Rect)>,
}

pub fn held_split_geometry(s: &Split, pg: Rect, h: Option<Rect>, g: f32, r: Raster) -> HeldSplit {
    let rest = held_split_at(s, pg, h, g, r);
    crate::content::split_view::settle(s, pg, h.map_or(pg.x, |n| n.x), rest)
}

pub(crate) fn held_split_at(s: &Split, pg: Rect, h: Option<Rect>, g: f32, r: Raster) -> HeldSplit {
    let ((panes, dividers), viewports) = match h {
        None => (split_geometry(s, pg.w, pg.h, g), Vec::new()),
        Some(nat) => (
            build_split_geometry(s, pg.w, pg.h, g, &|sz| cut_within(pg, nat, sz, g, r)),
            pane_rects(s, nat.w, nat.h, g),
        ),
    };
    HeldSplit {
        panes,
        dividers,
        viewports,
    }
}

pub fn visible_pane_rects(c: &Chrome, split: &Split, page: Rect) -> Vec<(TabId, Rect)> {
    let (h, g, r) = (c.ui.native_page, c.layout.frame.split_gap, Raster::of(c));
    held_split_geometry(split, page, h, g, r).panes
}

pub fn docked_corners_in(s: Corners<Pixels>, r: EngineRect, v: EngineRect) -> Corners<Pixels> {
    let (z, l, t) = (gpui::px(0.0), r.x <= v.x + 0.5, r.y <= v.y + 0.5);
    let ri = r.x + r.width >= v.x + v.width - 0.5;
    let b = r.y + r.height >= v.y + v.height - 0.5;
    let p = |k, rad| if k { rad } else { z };
    Corners {
        top_left: p(l && t, s.top_left),
        top_right: p(ri && t, s.top_right),
        bottom_right: p(ri && b, s.bottom_right),
        bottom_left: p(l && b, s.bottom_left),
    }
}

pub fn visible_devtools_rect(d: [f32; 2], p: PlacedSpan, c: Option<f32>, r: Raster) -> EngineRect {
    let dim = |v: f32| f64::from(v.max(0.0).trunc());
    let (dw, dh) = (dim(d[0]), dim(d[1]));
    let (ui, ds) = r.sane();
    let vw = if p.clipped {
        f64::from((p.vis_right - p.vis_left) / ds).clamp(0.0, dw)
    } else {
        dw
    };
    let vh = c.map_or(dh, |h| f64::from((h.max(0.0) * ui).trunc()).min(dh));
    EngineRect::new(0.0, 0.0, vw, vh)
}

pub fn wrap_clipped_slot(el: El, x: f32, r: Rect, hx: f32, v: Rect, window: &Window) -> El {
    let s = Raster::new(window.scale_factor());
    let p = place_held_pane(x, r, hx, v, s);
    if !p.clipped {
        return el;
    }
    let sc = s.sane().1;
    let mut outer = div().relative().size_full().overflow_hidden();
    let (placed, width) = if let Some(area) = window.native_view_area() {
        let screen = Raster {
            interface: 1.0,
            device: sc,
        };
        let left = screen.device_dots(area.left().into());
        let right = screen.device_dots(area.right().into());
        let width = p.vp_width.min((right - left).max(0.0));
        outer = outer.max_w(gpui::px((right - p.vis_left).max(0.0) / sc));
        (p.vis_left.max(left), width)
    } else {
        (p.vis_left, p.vp_width)
    };
    let dx = gpui::px((placed - p.vis_left) / sc);
    let w = gpui::px(width / sc);
    let inner = div().absolute().top_0().left(dx).w(w).child(el);
    let inner = if v.h > r.h + 0.5 {
        inner.h(gpui::px(v.h))
    } else {
        inner.h_full()
    };
    outer.child(inner).into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HeldPageSpans([(f32, f32); 3]);

impl HeldPageSpans {
    pub(crate) fn new(card: Rect, uw: f32) -> Self {
        Self([(0.0, uw), (card.x, card.w), (0.0, uw)])
    }
    pub(crate) fn undocked_width(self) -> f32 {
        self.0[0].1
    }
    pub(crate) fn reserve_side_panel(&mut self, room: f32) {
        self.0[0].1 = (self.0[0].1 - room).max(0.0);
    }
    pub(crate) fn reserve_docks(&mut self, side: f32, clamp: impl Fn(f32) -> [f32; 2]) {
        for (i, res) in [side, 0.0, 0.0].into_iter().enumerate() {
            let [l, r] = clamp((self.0[i].1 - res).max(0.0));
            self.0[i].0 += l;
            self.0[i].1 = (self.0[i].1 - l - r).max(0.0);
        }
    }
    pub(crate) fn native_page(self, g: Rect, l: EffectiveLayout, i: f32, d: bool, p: bool) -> Rect {
        let (x, w) = match (d && l != EffectiveLayout::TopStrip, p) {
            (true, true) => (i + self.0[2].0, self.0[2].1),
            (true, false) => (i + self.0[0].0, self.0[0].1),
            (false, true) => self.0[1],
            (false, false) => return g,
        };
        if w > g.w {
            Rect::new(x, g.y, w, g.h)
        } else {
            g
        }
    }
}

pub(crate) struct AttachPane {
    pub vp: Rect,
    pub placed: PlacedSpan,
    pub clipped_height: Option<f32>,
    pub clipped: bool,
}

impl AttachPane {
    pub(crate) fn configure(&self, view: &Option<gpui::NativeView>, clip: bool, shift: bool) {
        if let Some(v) = view {
            v.set_round_visible_clip(clip && self.clipped);
            let off = if shift {
                self.placed.resting_offset()
            } else {
                gpui::Point::default()
            };
            v.set_resting_offset(off);
        }
    }
}

pub(crate) fn held_attach_pane(
    live: Rect,
    held: Rect,
    split: Option<&HeldSplit>,
    tab: &TabId,
    overhang: f32,
    r: Raster,
) -> AttachPane {
    let find = |rs: &[(TabId, Rect)]| rs.iter().find_map(|(id, r)| (id == tab).then_some(*r));
    let sp = split.and_then(|s| find(&s.panes).map(|v| (v, find(&s.viewports).unwrap_or(v))));
    let oh = overhang > 0.0 && sp.is_none();
    let (vis, vp) = sp.unwrap_or_else(|| {
        let h = crate::content::auto_hide::held_page(Rect::new(0.0, 0.0, held.w, held.h), overhang);
        (Rect::new(0.0, 0.0, live.w, live.h), h)
    });
    let placed = place_held_pane(live.x, vis, held.x, vp, r);
    let (clipped_height, clipped) = (oh.then_some(vis.h.min(vp.h)), placed.clipped || oh);
    AttachPane {
        vp,
        placed,
        clipped_height,
        clipped,
    }
}

impl BrowserWindowView {
    pub(crate) fn prepare_held_page(
        &mut self,
        layout: &mut ChromeLayout,
        active: Option<&TabId>,
        now: std::time::Instant,
        panel: bool,
        window: &Window,
    ) -> Option<Rect> {
        let nat = layout.native_page(self.dock_holds_page(now), panel);
        let held = (nat.w > layout.page().w).then_some(nat);
        if let Some(tab) = active.filter(|t| self.state.split_of(t.as_str()).is_none()) {
            crate::content::split_view::note_whole(&self.window_id, tab);
        }
        let sc = window.scale_factor();
        (self.ui.scale_bits, self.ui.native_page) = (sc.to_bits(), held);
        if let Some(h) = held {
            let sp = active.and_then(|t| self.state.split_of(t.as_str()));
            let (g, r) = (layout.frame.split_gap, Raster::new(sc));
            layout.card = quantize_held_card(layout.card, h, sp.map(std::sync::Arc::as_ref), g, r);
        } else if self.dock.running(now) && layout.layout != EffectiveLayout::TopStrip {
            let r = Raster::new(sc);
            let card = &mut layout.card;
            let left = r.device_dots(card.x);
            let right = r.device_dots(card.right());
            card.x = r.points(left);
            card.w = r.points(right - left);
        }
        layout.refresh_windows_strip();
        self.layout = Some(*layout);
        held
    }
    pub(crate) fn held_split(
        &self,
        l: &ChromeLayout,
        h: Option<Rect>,
        f: bool,
        r: Raster,
    ) -> Option<HeldSplit> {
        let tab = (!f).then(|| self.state.active_tab(self.window_id.as_str()))??;
        let sp = self.state.split_of(tab.id.as_str())?;
        let g = l.frame.split_gap;
        Some(held_split_geometry(sp, l.page(), h, g, r))
    }
    pub(crate) fn active_pane(&self, page: Rect, tab: &TabId) -> Rect {
        let Some(sp) = self.state.split_of(tab.as_str()) else {
            return page;
        };
        let gap = self.layout.map_or(0.0, |l| l.frame.split_gap);
        let r = Raster::new(f32::from_bits(self.ui.scale_bits));
        for (id, rect) in held_split_geometry(sp, page, self.ui.native_page, gap, r).panes {
            if &id == tab {
                return Rect::new(page.x + rect.x, page.y + rect.y, rect.w, rect.h);
            }
        }
        page
    }
    pub(crate) fn prompt_target<'a>(
        &'a self,
        c: &Chrome,
        page: Rect,
        active: Option<&'a Tab>,
        shown: bool,
    ) -> Option<(&'a Tab, Rect)> {
        let active = active.filter(|_| shown)?;
        Some(match self.state.fullscreen_tab(self.window_id.as_str()) {
            Some(full) => (full, page),
            None => (active, self.prompt_page(c, page, active)),
        })
    }
    pub(crate) fn prompt_page(&self, c: &Chrome, page: Rect, tab: &Tab) -> Rect {
        let pane = self.active_pane(page, &tab.id);
        let local = Rect::new(pane.x - page.x, pane.y - page.y, pane.w, pane.h);
        let bar = crate::content::toolbar::lower_pane_bar(c, tab, local);
        Rect::new(pane.x, pane.y + bar, pane.w, (pane.h - bar).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::interactive_motion::{set_side_panel_open, with_split_browser};
    use crate::tests::support::SteppedClock;
    use gpui::{PaintNativeView, Point, TestAppContext};
    type Pair = [PaintNativeView; 2];

    #[gpui::test]
    fn side_panel_slide_keeps_wayland_logical_widths_stable(cx: &mut TestAppContext) {
        let _clock = SteppedClock::start();
        let steps = [1, 16, 16, 17, 17, 16, 17, 17, 16, 17, 16];
        for (w, sc, ui, ratios, check_raw) in [
            (1366.0_f32, 1.5_f32, 1.0_f64, None, true),
            (1366.0, 1.5, 1.0, Some([0.8_f64, 0.2]), false),
            (1365.0, 1.75, 1.0, None, false),
            (1127.0 * 1.1, 1.5, 1.1, None, false),
            (1151.0, 2.0, 1.1, Some([0.8, 0.2]), false),
        ] {
            with_split_browser((w, sc, ui, ratios, None), cx, |b, t0, t1, cx| {
                let (pair_t, wid) = ([t0, t1], b.handle.window_id());
                let sample = |cx: &mut TestAppContext| -> Pair {
                    b.redraw(cx);
                    let out = b.handle.update(cx, |v, w, cx| {
                        let s = w.rendered_scene().flatten_groups();
                        pair_t.map(|t| {
                            let id = v.natives.view_of(t, wid, cx).unwrap().id();
                            *s.attached_native_views().find(|n| n.id == id).unwrap()
                        })
                    });
                    out.expect("open")
                };
                let slide = |open: bool, seq: &[u64], cx: &mut TestAppContext| {
                    set_side_panel_open(b, open);
                    let mut rows = vec![sample(cx)];
                    for &ms in seq {
                        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(ms));
                        rows.push(sample(cx));
                    }
                    rows
                };
                let (closed, open_r) = (sample(cx), slide(true, &steps, cx));
                let open = *open_r.last().unwrap();
                let mut rev_o = slide(false, &[50, 33], cx);
                rev_o.extend(slide(true, &steps, cx));
                let close_r = slide(false, &steps, cx);
                let mut rev_c = slide(true, &[50, 33], cx);
                rev_c.extend(slide(false, &steps, cx));
                let lw = |nv: PaintNativeView| {
                    let (f, v) = nv.logical_placement(sc).expect("placed");
                    let (fl, vl) = (f.origin.x, v.origin.x);
                    assert!(fl <= vl && vl + v.size.width <= fl + f.size.width);
                    f.size.width
                };
                let (cw, ow) = (closed.map(lw), open.map(lw));
                let (ce, re) = (close_r.last().unwrap(), rev_c.last().unwrap());
                for s in [&closed, &open, ce, re] {
                    assert!(s.iter().all(|n| n.resting_offset == Point::default()));
                }
                assert!(cw[0] > ow[0] && cw[1] > ow[1]);
                let chk = |h: Option<Pair>, rs: &[Pair], w: &[usize]| {
                    for i in 0..2 {
                        let (p, mut g) = ([cw[i], ow[i]], Vec::new());
                        for r in h.into_iter().chain(rs.iter().copied()) {
                            g.push(lw(r[i]));
                        }
                        g.dedup();
                        let want: Vec<i32> = w.iter().map(|&k| p[k]).collect();
                        assert_eq!(g, want);
                    }
                };
                chk(Some(closed), &open_r, &[0, 1]);
                chk(Some(open), &rev_o, &[1, 0, 1]);
                chk(Some(open), &close_r, &[1, 0]);
                chk(None, &rev_c, &[0]);
                if check_raw {
                    let mut raw = Vec::new();
                    for mut nv in std::iter::once(closed[1]).chain(open_r.iter().map(|r| r[1])) {
                        nv.resting_offset = Point::default();
                        raw.push(nv.logical_placement(sc).unwrap().0.size.width);
                    }
                    raw.dedup();
                    assert!(raw.len() > 2, "unfixed widths: {raw:?}");
                }
            });
        }
    }
}
