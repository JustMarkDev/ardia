use super::{
    is_macos_version_at_least,
    layout_writes::{self, Writer},
    visual_effect::set_triangle_path,
};
use core_foundation::base::{CFType, TCFType};
use gpui::{
    BackdropAppearance, Bounds, DrawOrder, LiquidGlassRegion, LiquidGlassStyle, Rgba, ScaledPixels,
};
use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSColor, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView, NSWindowOrderingMode,
};
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{
    NSComparisonResult, NSOperatingSystemVersion, NSPoint, NSRect, NSSize, NSString,
};
use objc2_quartz_core::CATransaction;
use std::{
    cmp::Ordering,
    ffi::{CStr, c_void},
    ptr::{self, NonNull},
    sync::OnceLock,
};

const SPARE_VIEWS: usize = 8;
pub(super) const BACKING_MARGIN: f64 = 6.;
const SPARE_IDLE_SYNCS: u32 = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GroupKey {
    id: u64,
    alpha: u32,
    clip: [f64; 4],
    run: u32,
    partition: u32,
}

pub(super) fn liquid_glass_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        is_macos_version_at_least(NSOperatingSystemVersion {
            majorVersion: 26,
            minorVersion: 0,
            patchVersion: 0,
        }) && AnyClass::get(c"NSGlassEffectView").is_some()
    })
}

fn glass_groups_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        liquid_glass_available()
            && AnyClass::get(c"NSGlassEffectContainerView")
                .is_some_and(|class| class.instance_method(sel!(setContentView:)).is_some())
    })
}

pub(super) fn transparent_class(
    name: &'static CStr,
    superclass: &'static AnyClass,
) -> &'static AnyClass {
    let Some(mut builder) = ClassBuilder::new(name, superclass) else {
        return AnyClass::get(name).unwrap_or(superclass);
    };
    unsafe {
        builder.add_method(
            sel!(hitTest:),
            ignore_hit_test as extern "C" fn(_, Sel, NSPoint) -> *mut AnyObject,
        );
    }
    builder.register()
}

extern "C" fn ignore_hit_test(_: &AnyObject, _: Sel, _: NSPoint) -> *mut AnyObject {
    ptr::null_mut()
}

const ADAPTIVE_APPEARANCE_OFF: isize = 1;

fn disable_adaptive_appearance(view: &NSView) {
    let supported: Bool =
        unsafe { msg_send![view, respondsToSelector: sel!(set_adaptiveAppearance:)] };
    if supported.as_bool() {
        let _: () = unsafe { msg_send![view, set_adaptiveAppearance: ADAPTIVE_APPEARANCE_OFF] };
    }
}

pub(super) fn new_glass_view(class: &AnyClass, frame: NSRect) -> Retained<NSView> {
    let view: Retained<NSView> =
        unsafe { msg_send![msg_send![class, alloc], initWithFrame: frame] };
    if view.downcast_ref::<NSVisualEffectView>().is_none() {
        disable_adaptive_appearance(&view);
    }
    view
}

pub(super) fn system_glass_class() -> Option<&'static AnyClass> {
    AnyClass::get(c"NSGlassEffectView")
}

pub(super) fn glass_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| match AnyClass::get(c"NSGlassEffectView") {
        Some(glass) if liquid_glass_available() => transparent_class(c"GPUILiquidGlassView", glass),
        _ => transparent_class(c"GPUILiquidGlassVibrancyView", class!(NSVisualEffectView)),
    })
}

fn group_clip_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUILiquidGlassGroupView", class!(NSView)))
}

fn group_class() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        glass_groups_available()
            .then(|| AnyClass::get(c"NSGlassEffectContainerView"))
            .flatten()
            .map(|container| transparent_class(c"GPUILiquidGlassGroupContainerView", container))
    })
}

fn slot_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUILiquidGlassSlotView", class!(NSView)))
}

pub(super) trait PoolKey: Copy + PartialEq {
    fn same_view(&self, other: &Self) -> bool {
        self == other
    }
}

impl PoolKey for u64 {}

impl PoolKey for GroupKey {
    fn same_view(&self, other: &Self) -> bool {
        self.id == other.id && self.run == other.run && self.partition == other.partition
    }
}

type Binds<V, K, P> = dyn Fn(&PoolEntry<V, K, P>, &K, &P) -> bool;

pub(super) trait PoolOps<V, P> {
    fn create(&mut self) -> V;
    fn apply(&mut self, view: &V, placement: &P, previous: Option<&P>);
    fn placement_parent(&self, _placement: &P) -> *const NSView {
        ptr::null()
    }
    fn show(&mut self, view: &V);
    fn hide(&mut self, view: &V);
    fn discard(&mut self, view: V);
}

struct PoolEntry<V, K, P> {
    view: V,
    key: Option<K>,
    applied: Option<P>,
    placed_parent: *const NSView,
    shown: bool,
    idle_syncs: u32,
}

impl<V, K, P: Clone + PartialEq> PoolEntry<V, K, P> {
    fn place(&mut self, placement: &P, ops: &mut impl PoolOps<V, P>) {
        let parent = ops.placement_parent(placement);
        let same_parent = self.placed_parent == parent;
        if !same_parent || self.applied.as_ref() != Some(placement) {
            ops.apply(
                &self.view,
                placement,
                if same_parent {
                    self.applied.as_ref()
                } else {
                    None
                },
            );
            self.applied = Some(placement.clone());
            self.placed_parent = parent;
        }
    }
}

pub(super) struct Pool<V, K, P> {
    entries: Vec<PoolEntry<V, K, P>>,
}

impl<V, K, P> Default for Pool<V, K, P> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<V: Clone, K: PoolKey, P: Clone + PartialEq> Pool<V, K, P> {
    fn in_order(&self, wanted: &[(K, P)]) -> bool {
        self.entries.len() == wanted.len()
            && self
                .entries
                .iter()
                .zip(wanted)
                .all(|(entry, (key, _))| entry.shown && entry.key.as_ref() == Some(key))
    }

    pub(super) fn invalidate_frames(&mut self) {
        for entry in &mut self.entries {
            entry.applied = None;
        }
    }

    fn bind(&self, wanted: &[(K, P)]) -> (Vec<Option<usize>>, Vec<bool>) {
        let mut used = vec![false; self.entries.len()];
        let mut slots = vec![None; wanted.len()];
        let passes: [&Binds<V, K, P>; 6] = [
            &|entry, key, _| entry.shown && entry.key.as_ref() == Some(key),
            &|entry, key, _| entry.shown && entry.key.is_some_and(|own| own.same_view(key)),
            &|entry, key, _| entry.key.as_ref() == Some(key),
            &|entry, _, placement| entry.applied.as_ref() == Some(placement),
            &|entry, _, _| entry.shown,
            &|_, _, _| true,
        ];
        for binds in passes {
            for (slot, (key, placement)) in slots.iter_mut().zip(wanted) {
                if slot.is_some() {
                    continue;
                }
                let found = (0..self.entries.len())
                    .find(|&index| !used[index] && binds(&self.entries[index], key, placement));
                if let Some(index) = found {
                    used[index] = true;
                    *slot = Some(index);
                }
            }
        }
        (slots, used)
    }

    #[cfg(test)]
    pub(super) fn changes_shown(&self, wanted: &[(K, P)]) -> bool {
        let (slots, used) = self.bind(wanted);
        slots
            .iter()
            .any(|slot| slot.is_none_or(|index| !self.entries[index].shown))
            || self
                .entries
                .iter()
                .zip(&used)
                .any(|(entry, used)| entry.shown && !used)
    }

    pub(super) fn changes_where(&self, wanted: &[(K, P)], moved: impl Fn(&P, &P) -> bool) -> bool {
        if self.in_order(wanted) {
            return self
                .entries
                .iter()
                .zip(wanted)
                .any(|(entry, (_, placement))| {
                    entry
                        .applied
                        .as_ref()
                        .is_none_or(|previous| moved(previous, placement))
                });
        }
        let (slots, used) = self.bind(wanted);
        slots.iter().zip(wanted).any(|(slot, (_, placement))| {
            slot.is_none_or(|index| {
                let entry = &self.entries[index];
                !entry.shown
                    || entry
                        .applied
                        .as_ref()
                        .is_none_or(|previous| moved(previous, placement))
            })
        }) || self
            .entries
            .iter()
            .zip(&used)
            .any(|(entry, used)| entry.shown && !used)
    }

    pub(super) fn sync(&mut self, wanted: &[(K, P)], ops: &mut impl PoolOps<V, P>) -> Vec<V> {
        if self.in_order(wanted) {
            return self
                .entries
                .iter_mut()
                .zip(wanted)
                .map(|(entry, (_, placement))| {
                    entry.place(placement, ops);
                    entry.view.clone()
                })
                .collect();
        }
        let (mut slots, mut used) = self.bind(wanted);
        for slot in &mut slots {
            if slot.is_none() {
                self.entries.push(PoolEntry {
                    view: ops.create(),
                    key: None,
                    applied: None,
                    placed_parent: ptr::null(),
                    shown: false,
                    idle_syncs: 0,
                });
                used.push(true);
                *slot = Some(self.entries.len() - 1);
            }
        }
        for (entry, used) in self.entries.iter_mut().zip(&used) {
            if *used {
                continue;
            }
            if entry.shown {
                entry.shown = false;
                entry.idle_syncs = 0;
                ops.hide(&entry.view);
            } else {
                entry.idle_syncs = entry.idle_syncs.saturating_add(1);
            }
        }
        let mut views = Vec::with_capacity(wanted.len());
        for ((key, placement), index) in wanted.iter().zip(slots.into_iter().flatten()) {
            let entry = &mut self.entries[index];
            entry.place(placement, ops);
            if !entry.shown {
                ops.show(&entry.view);
                entry.shown = true;
            }
            entry.key = Some(*key);
            entry.idle_syncs = 0;
            views.push(entry.view.clone());
        }
        let mut spares = 0;
        let mut index = 0;
        while index < self.entries.len() {
            let entry = &self.entries[index];
            if !entry.shown {
                if spares >= SPARE_VIEWS || entry.idle_syncs >= SPARE_IDLE_SYNCS {
                    ops.discard(self.entries.remove(index).view);
                    continue;
                }
                spares += 1;
            }
            index += 1;
        }
        views
    }

    pub(super) fn views(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|entry| &entry.view)
    }

    pub(super) fn is_idle(&self) -> bool {
        self.entries.iter().all(|entry| !entry.shown)
    }
}

fn is_finite(region: &LiquidGlassRegion) -> bool {
    has_finite_geometry(region) && is_visible(region)
}

fn has_finite_geometry(region: &LiquidGlassRegion) -> bool {
    let bounds = region.bounds;
    let mask = region.content_mask;
    let values_finite = [
        bounds.origin.x,
        bounds.origin.y,
        bounds.size.width,
        bounds.size.height,
        mask.origin.x,
        mask.origin.y,
        mask.size.width,
        mask.size.height,
        region.corner_radius,
    ]
    .iter()
    .all(|value| value.0.is_finite());
    if !values_finite
        || bounds.size.width.0 <= 0.
        || bounds.size.height.0 <= 0.
        || region.corner_radius.0 < 0.
    {
        return false;
    }
    true
}

fn is_visible(region: &LiquidGlassRegion) -> bool {
    let visible = region.visible_bounds();
    let shown = visible.size.width.0 > 0. && visible.size.height.0 > 0.;
    visible.origin.x.0.is_finite()
        && visible.origin.y.0.is_finite()
        && visible.size.width.0.is_finite()
        && visible.size.height.0.is_finite()
        && shown
}

fn native_alpha(region: &LiquidGlassRegion) -> f32 {
    if region.alpha.is_finite() {
        region.alpha.clamp(0., 1.)
    } else {
        1.
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GroupPlacement {
    spacing: f64,
    pub(super) clip: [f64; 4],
    pub(super) bounds: [f64; 4],
    pub(super) alpha: f64,
    pub(super) appearance: BackdropAppearance,
}

#[derive(Clone)]
pub(super) struct GroupView {
    pub(super) clip: Retained<NSView>,
    pub(super) container: Retained<NSView>,
    pub(super) slot: Retained<NSView>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct GlassPlacement {
    pub(super) frame: [f64; 4],
    pub(super) clip: Option<[f64; 4]>,
    pub(super) corner_radius: f64,
    pub(super) tint: Option<Rgba>,
    pub(super) style: LiquidGlassStyle,
    pub(super) group: Option<GroupKey>,
    pub(super) appearance: BackdropAppearance,
    pub(super) alpha: f64,
    pub(super) holes: Vec<[f64; 4]>,
    pub(super) backing: Option<GlassBacking>,
    pub(super) triangle: Option<[[f64; 2]; 3]>,
    pointed_body: Option<[f64; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GlassBacking {
    pub(super) color: Rgba,
    pub(super) frame: [f64; 4],
}

fn host_frame(
    region: &LiquidGlassRegion,
    scale_factor: f64,
    [gpui_x, gpui_y, _, gpui_height]: [f64; 4],
) -> [f64; 4] {
    let points = |value: ScaledPixels| f64::from(value) / scale_factor;
    let bounds = region.bounds;
    let (x, top) = (points(bounds.origin.x), points(bounds.origin.y));
    let (width, height) = (points(bounds.size.width), points(bounds.size.height));
    let y = gpui_y + gpui_height - top - height;
    [gpui_x + x, y, width, height]
}

fn union_rect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let min_x = a[0].min(b[0]);
    let min_y = a[1].min(b[1]);
    let max_x = (a[0] + a[2]).max(b[0] + b[2]);
    let max_y = (a[1] + a[3]).max(b[1] + b[3]);
    [
        min_x,
        min_y,
        (max_x - min_x).max(0.),
        (max_y - min_y).max(0.),
    ]
}

impl GlassPlacement {
    fn new(
        region: &LiquidGlassRegion,
        scale_factor: f64,
        gpui_frame: [f64; 4],
        group: Option<GroupKey>,
        group_origin: [f64; 2],
        appearance: BackdropAppearance,
    ) -> Self {
        let points = |value: ScaledPixels| f64::from(value) / scale_factor;
        let [gpui_x, gpui_y, _, gpui_height] = gpui_frame;
        let bounds = region.bounds;
        let (x, top) = (points(bounds.origin.x), points(bounds.origin.y));
        let (width, height) = (points(bounds.size.width), points(bounds.size.height));
        let y = gpui_y + gpui_height - top - height;
        let frame = match group {
            Some(_) => [
                gpui_x + x - group_origin[0],
                y - group_origin[1],
                width,
                height,
            ],
            None => [gpui_x + x, y, width, height],
        };
        let clip = (group.is_none() && region.is_clipped()).then(|| {
            let visible = region.visible_bounds();
            let visible_height = points(visible.size.height);
            [
                points(visible.origin.x) - x,
                top + height - points(visible.origin.y) - visible_height,
                points(visible.size.width),
                visible_height,
            ]
        });
        Self {
            frame,
            clip,
            corner_radius: points(region.corner_radius),
            tint: region.tint,
            style: region.style,
            group,
            appearance,
            alpha: match group {
                Some(_) => 1.,
                None => f64::from(native_alpha(region)),
            },
            holes: Vec::new(),
            backing: None,
            pointed_body: None,
            triangle: region.triangle.map(|corners| {
                corners.map(|[x, y]| [width * f64::from(x), height * (1. - f64::from(y))])
            }),
        }
    }

    fn join_pointer(&mut self, pointer: &Self, pixel: f64) -> bool {
        let Some(corners) = pointer.triangle else {
            return false;
        };
        if self.triangle.is_some()
            || self.style != pointer.style
            || self.tint != pointer.tint
            || self.alpha != pointer.alpha
            || self.appearance != pointer.appearance
            || [&*self, pointer].iter().any(|p| {
                p.group.is_some() || p.clip.is_some() || !p.holes.is_empty() || p.backing.is_some()
            })
        {
            return false;
        }
        let [x, y, w, h] = self.frame;
        let [px, py, _, _] = pointer.frame;
        let mut points = corners.map(|[u, v]| [px + u - x, py + v - y]);
        let [[left, base], [tip, end], [right, other]] = points;
        let edge = if end < 0. {
            0.
        } else if end > h {
            h
        } else {
            return false;
        };
        if (base - edge).abs() > pixel
            || (other - edge).abs() > pixel
            || left < self.corner_radius - pixel
            || right > w - self.corner_radius + pixel
            || !(left < tip && tip < right)
        {
            return false;
        }
        let bottom = y.min(py);
        let offset = y - bottom;
        for point in &mut points {
            point[1] += offset;
        }
        points[0][1] = edge + offset;
        points[2][1] = edge + offset;
        self.frame = [x, bottom, w, (y + h).max(py + pointer.frame[3]) - bottom];
        self.pointed_body = Some([0., offset, w, h]);
        self.triangle = Some(points);
        true
    }

    fn cut(&mut self, holes: impl IntoIterator<Item = [f64; 4]>) {
        self.holes = holes_within(self.shown(), holes);
    }

    fn shown(&self) -> [f64; 4] {
        let [_, _, width, height] = self.frame;
        match self.clip {
            Some([x, y, w, h]) => [x, y, x + w, y + h],
            None => [0., 0., width, height],
        }
    }

    fn shown_pieces(&self) -> Vec<[f64; 4]> {
        pieces_around(self.shown(), self.holes.iter().copied())
    }
}

pub(super) fn holes_within(
    [left, bottom, right, top]: [f64; 4],
    holes: impl IntoIterator<Item = [f64; 4]>,
) -> Vec<[f64; 4]> {
    holes
        .into_iter()
        .map(|[x, y, w, h]| {
            [
                x.max(left),
                y.max(bottom),
                (x + w).min(right),
                (y + h).min(top),
            ]
        })
        .filter(|[x0, y0, x1, y1]| x0 < x1 && y0 < y1)
        .map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0])
        .collect()
}

pub(super) fn pieces_around(
    shown: [f64; 4],
    holes: impl IntoIterator<Item = [f64; 4]>,
) -> Vec<[f64; 4]> {
    let mut pieces = vec![shown];
    for [x, y, w, h] in holes {
        let [hx0, hy0, hx1, hy1] = [x, y, x + w, y + h];
        pieces = pieces
            .into_iter()
            .flat_map(|[x0, y0, x1, y1]| {
                if hx1 <= x0 || x1 <= hx0 || hy1 <= y0 || y1 <= hy0 {
                    return vec![[x0, y0, x1, y1]];
                }
                let (mid0, mid1) = (y0.max(hy0), y1.min(hy1));
                [
                    [x0, y0, x1, hy0],
                    [x0, hy1, x1, y1],
                    [x0, mid0, hx0, mid1],
                    [hx1, mid0, x1, mid1],
                ]
                .into_iter()
                .filter(|[a, b, c, d]| a < c && b < d)
                .collect()
            })
            .collect();
    }
    pieces
}

pub(super) fn pieces_path(pieces: &[[f64; 4]]) -> impl std::ops::Deref<Target = CGMutablePath> {
    let path = CGMutablePath::new();
    for &[x0, y0, x1, y1] in pieces {
        unsafe {
            CGMutablePath::add_rect(Some(&path), ptr::null(), rect([x0, y0, x1 - x0, y1 - y0]));
        }
    }
    path
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct GlassLayout {
    regions: Vec<(u64, DrawOrder, GlassPlacement)>,
    groups: Vec<(GroupKey, DrawOrder, [f64; 4])>,
    appearance: BackdropAppearance,
}

type AlphaGroup = (u64, u32, [f64; 4]);

fn clip_frame(
    content_mask: Bounds<ScaledPixels>,
    scale_factor: f64,
    [gpui_x, gpui_y, _, gpui_height]: [f64; 4],
) -> [f64; 4] {
    let points = |value: ScaledPixels| f64::from(value) / scale_factor;
    let height = points(content_mask.size.height);
    [
        gpui_x + points(content_mask.origin.x),
        gpui_y + gpui_height - points(content_mask.origin.y) - height,
        points(content_mask.size.width),
        height,
    ]
}

#[derive(Default)]
struct GroupRuns(Vec<(AlphaGroup, u32, u32, Vec<Bounds<ScaledPixels>>)>);

impl GroupRuns {
    fn close_under(&mut self, bounds: &Bounds<ScaledPixels>, group: Option<AlphaGroup>) {
        for (id, run, _, members) in &mut self.0 {
            if Some(*id) != group && members.iter().any(|member| member.intersects(bounds)) {
                members.clear();
                *run += 1;
            }
        }
    }

    fn join(&mut self, group: AlphaGroup, bounds: Bounds<ScaledPixels>) -> GroupKey {
        let (id, alpha, clip) = group;
        let (run, partition) = match self.0.iter_mut().find(|(joined, ..)| *joined == group) {
            Some((_, run, partition, members)) => {
                members.push(bounds);
                (*run, *partition)
            }
            None => {
                let partition = self
                    .0
                    .iter()
                    .filter(|((other_id, other_alpha, _), ..)| {
                        *other_id == id && *other_alpha == alpha
                    })
                    .count() as u32;
                self.0.push((group, 0, partition, vec![bounds]));
                (0, partition)
            }
        };
        GroupKey {
            id,
            alpha,
            clip,
            run,
            partition,
        }
    }
}

impl GlassLayout {
    pub(super) fn new(
        regions: &[LiquidGlassRegion],
        occluders: impl IntoIterator<Item = (DrawOrder, Bounds<ScaledPixels>)>,
        scale_factor: f64,
        gpui_frame: [f64; 4],
        appearance: BackdropAppearance,
    ) -> Self {
        Self::with_groups(
            regions,
            occluders,
            scale_factor,
            gpui_frame,
            appearance,
            group_class().is_some(),
        )
    }

    pub(super) fn with_groups(
        regions: &[LiquidGlassRegion],
        occluders: impl IntoIterator<Item = (DrawOrder, Bounds<ScaledPixels>)>,
        scale_factor: f64,
        gpui_frame: [f64; 4],
        appearance: BackdropAppearance,
        groups_available: bool,
    ) -> Self {
        let mut layout = Self {
            appearance,
            ..Self::default()
        };
        if !scale_factor.is_finite()
            || scale_factor <= 0.
            || !gpui_frame.iter().all(|value| value.is_finite())
        {
            return layout;
        }
        let mut runs = GroupRuns::default();
        let mut occluders = occluders.into_iter().peekable();
        let mut assigned = Vec::new();
        let alpha_group = |region: &LiquidGlassRegion| -> Option<AlphaGroup> {
            region
                .group_id
                .filter(|_| groups_available && region.triangle.is_none())
                .map(|group| {
                    (
                        group,
                        native_alpha(region).to_bits(),
                        clip_frame(region.content_mask, scale_factor, gpui_frame),
                    )
                })
        };
        let shown_groups = regions
            .iter()
            .filter(|region| is_finite(region))
            .filter_map(alpha_group)
            .collect::<Vec<_>>();
        let placed = |region: &&LiquidGlassRegion| {
            has_finite_geometry(region)
                && (is_visible(region)
                    || alpha_group(region).is_some_and(|group| shown_groups.contains(&group)))
        };
        for region in regions.iter().filter(placed) {
            while let Some((_, bounds)) = occluders.next_if(|(order, _)| *order < region.order) {
                runs.close_under(&bounds, None);
            }
            let visible = region.visible_bounds();
            let group = alpha_group(region);
            runs.close_under(&visible, group);
            let group = group.map(|group| runs.join(group, visible));
            if let Some(group) = group {
                let member_frame = host_frame(region, scale_factor, gpui_frame);
                match layout.groups.iter_mut().find(|(key, ..)| *key == group) {
                    Some((_, order, bounds)) => {
                        *order = (*order).max(region.order);
                        *bounds = union_rect(*bounds, member_frame);
                    }
                    None => layout.groups.push((group, region.order, member_frame)),
                }
            }
            assigned.push((region, group));
        }
        for (region, group) in assigned {
            let group_origin = group
                .and_then(|key| layout.group_origin(key))
                .unwrap_or([0., 0.]);
            layout.regions.push((
                region.id,
                region.order,
                GlassPlacement::new(
                    region,
                    scale_factor,
                    gpui_frame,
                    group,
                    group_origin,
                    appearance,
                ),
            ));
        }
        layout
    }

    fn group_origin(&self, key: GroupKey) -> Option<[f64; 2]> {
        self.groups
            .iter()
            .find(|(group, ..)| *group == key)
            .map(|(_, _, bounds)| [bounds[0], bounds[1]])
    }

    pub(super) fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub(super) fn with_holes(
        mut self,
        holes: &[(DrawOrder, Bounds<ScaledPixels>)],
        scale_factor: f64,
        [gpui_x, gpui_y, _, gpui_height]: [f64; 4],
    ) -> Self {
        if holes.is_empty() {
            return self;
        }
        let points = |value: ScaledPixels| f64::from(value) / scale_factor;
        let groups = &self.groups;
        for (_, order, placement) in &mut self.regions {
            let [frame_x, frame_y, _, _] = placement.frame;
            let [origin_x, origin_y] = placement
                .group
                .and_then(|key| {
                    groups
                        .iter()
                        .find(|(group, ..)| *group == key)
                        .map(|(_, _, bounds)| [bounds[0], bounds[1]])
                })
                .unwrap_or([0., 0.]);
            let local = holes
                .iter()
                .filter(|(at, _)| at == order)
                .map(|(_, hole)| {
                    let height = points(hole.size.height);
                    [
                        gpui_x + points(hole.origin.x) - origin_x - frame_x,
                        gpui_y + gpui_height - points(hole.origin.y) - height - origin_y - frame_y,
                        points(hole.size.width),
                        height,
                    ]
                })
                .collect::<Vec<_>>();
            if !local.is_empty() {
                placement.cut(local);
            }
        }
        self
    }

    pub(super) fn join_pointers(mut self, scale_factor: f64) -> Self {
        for i in (1..self.regions.len()).rev() {
            let (before, after) = self.regions.split_at_mut(i);
            if before[i - 1].2.join_pointer(&after[0].2, 1. / scale_factor) {
                self.regions.remove(i);
            }
        }
        self
    }

    pub(super) fn with_backings(
        mut self,
        backings: &[(u64, Rgba, Bounds<ScaledPixels>)],
        scale_factor: f64,
        [gpui_x, gpui_y, _, gpui_height]: [f64; 4],
    ) -> Self {
        let points = |value: ScaledPixels| f64::from(value) / scale_factor;
        let groups = &self.groups;
        for (id, _, placement) in &mut self.regions {
            placement.backing =
                backings
                    .iter()
                    .find(|(backed, ..)| backed == id)
                    .and_then(|(_, color, under)| {
                        let [frame_x, frame_y, width, height] = placement.frame;
                        let [origin_x, origin_y] = placement
                            .group
                            .and_then(|key| {
                                groups
                                    .iter()
                                    .find(|(group, ..)| *group == key)
                                    .map(|(_, _, bounds)| [bounds[0], bounds[1]])
                            })
                            .unwrap_or([0., 0.]);
                        let under_height = points(under.size.height);
                        let left = gpui_x + points(under.origin.x) - origin_x - frame_x;
                        let bottom = gpui_y + gpui_height
                            - points(under.origin.y)
                            - under_height
                            - origin_y
                            - frame_y;
                        let right = left + points(under.size.width);
                        let top = bottom + under_height;
                        let x = left.max(-BACKING_MARGIN);
                        let y = bottom.max(-BACKING_MARGIN);
                        let frame = [
                            x,
                            y,
                            right.min(width + BACKING_MARGIN) - x,
                            top.min(height + BACKING_MARGIN) - y,
                        ];
                        (frame[2] > 0. && frame[3] > 0.).then_some(GlassBacking {
                            color: *color,
                            frame,
                        })
                    });
        }
        self
    }

    fn group_frames(&self) -> Vec<(GroupKey, GroupPlacement)> {
        self.groups
            .iter()
            .map(|(group, _, bounds)| {
                (
                    *group,
                    GroupPlacement {
                        spacing: self
                            .regions
                            .iter()
                            .filter(|(_, _, member)| {
                                member.group == Some(*group)
                                    && member.style == LiquidGlassStyle::InteractiveRegular
                            })
                            .map(|(_, _, member)| member.corner_radius)
                            .reduce(f64::min)
                            .unwrap_or(0.),
                        clip: group.clip,
                        bounds: *bounds,
                        alpha: f64::from(f32::from_bits(group.alpha)),
                        appearance: self.appearance,
                    },
                )
            })
            .collect()
    }

    fn wanted_views(&self) -> Vec<(u64, GlassPlacement)> {
        self.regions
            .iter()
            .map(|(id, _, placement)| (*id, placement.clone()))
            .collect()
    }

    pub(super) fn units<V: Clone>(&self, views: &[V], containers: &[V]) -> Vec<(DrawOrder, V)> {
        let mut units = self
            .regions
            .iter()
            .zip(views)
            .filter(|((_, _, placement), _)| placement.group.is_none())
            .map(|((_, order, _), view)| (*order, view.clone()))
            .chain(
                self.groups
                    .iter()
                    .zip(containers)
                    .map(|((_, order, _), container)| (*order, container.clone())),
            )
            .collect::<Vec<_>>();
        units.sort_by_key(|(order, _)| *order);
        units
    }

    pub(super) fn order_entries(&self) -> Vec<(DrawOrder, u64, u32, u32, u32, [f64; 4])> {
        let mut entries = self
            .regions
            .iter()
            .filter(|(_, _, placement)| placement.group.is_none())
            .map(|(id, order, placement)| {
                let [x0, y0, x1, y1] = placement.shown();
                let visible = [
                    placement.frame[0] + x0,
                    placement.frame[1] + y0,
                    (x1 - x0).max(0.),
                    (y1 - y0).max(0.),
                ];
                (*order, *id, 0, 0, 0, visible)
            })
            .chain(self.groups.iter().map(|(key, order, bounds)| {
                let left = key.clip[0].max(bounds[0]);
                let bottom = key.clip[1].max(bounds[1]);
                let right = (key.clip[0] + key.clip[2]).min(bounds[0] + bounds[2]);
                let top = (key.clip[1] + key.clip[3]).min(bounds[1] + bounds[3]);
                let visible = [left, bottom, (right - left).max(0.), (top - bottom).max(0.)];
                (
                    *order,
                    key.id,
                    key.alpha,
                    key.run.wrapping_add(1),
                    key.partition,
                    visible,
                )
            }))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(order, ..)| *order);
        entries
    }
}

fn rects_overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn group_member_orders(layout: &GlassLayout) -> Vec<(GroupKey, Vec<(u64, [f64; 4])>)> {
    layout
        .groups
        .iter()
        .map(|(group, ..)| {
            let members = layout
                .regions
                .iter()
                .filter(|(_, _, placement)| placement.group == Some(*group))
                .map(|(id, _, placement)| (*id, placement.frame))
                .collect();
            (*group, members)
        })
        .collect()
}

fn member_restacks_overlap(previous: &[(u64, [f64; 4])], next: &[(u64, [f64; 4])]) -> bool {
    for (i, (id_a, frame_a)) in next.iter().enumerate() {
        let Some(prev_a) = previous.iter().position(|(id, _)| id == id_a) else {
            continue;
        };
        for (id_b, frame_b) in &next[i + 1..] {
            let Some(prev_b) = previous.iter().position(|(id, _)| id == id_b) else {
                continue;
            };
            if prev_a > prev_b && rects_overlap(*frame_a, *frame_b) {
                return true;
            }
        }
    }
    false
}

#[derive(Default)]
pub(super) struct GlassHost {
    views: Pool<Retained<NSView>, u64, GlassPlacement>,
    groups: Pool<GroupView, GroupKey, GroupPlacement>,
    slot_members: Vec<(*const NSView, Vec<*const NSView>)>,
    group_orders: Vec<(GroupKey, Vec<(u64, [f64; 4])>)>,
    subtree_layouts: u64,
}

impl GlassHost {
    pub(super) fn invalidate_frames(&mut self) {
        self.views.invalidate_frames();
        self.groups.invalidate_frames();
    }

    pub(super) fn changes_shown(&self, layout: &GlassLayout) -> bool {
        self.groups
            .changes_where(&layout.group_frames(), |prev, next| {
                prev.clip != next.clip
                    || prev.spacing != next.spacing
                    || prev.bounds != next.bounds
                    || prev.appearance != next.appearance
            })
            || self
                .views
                .changes_where(&layout.wanted_views(), |prev, next| {
                    prev.frame != next.frame
                        || prev.clip != next.clip
                        || prev.holes != next.holes
                        || prev.corner_radius != next.corner_radius
                        || prev.style != next.style
                        || prev.tint != next.tint
                        || prev.backing != next.backing
                        || prev.group != next.group
                        || prev.triangle != next.triangle
                        || prev.pointed_body != next.pointed_body
                        || prev.appearance != next.appearance
                })
            || group_member_orders(layout).iter().any(|(group, members)| {
                self.group_orders
                    .iter()
                    .find(|(key, _)| key == group)
                    .is_some_and(|(_, prev)| member_restacks_overlap(prev, members))
            })
    }

    pub(super) fn sync(
        &mut self,
        layout: &GlassLayout,
        host: &NSView,
        gpui_view: &NSView,
    ) -> Vec<(DrawOrder, Retained<NSView>)> {
        let group_frames = layout.group_frames();
        let mut group_ops = GroupOps {
            host,
            gpui_view,
            changed: Vec::new(),
        };
        let containers = self.groups.sync(&group_frames, &mut group_ops);
        let slots = layout
            .groups
            .iter()
            .zip(&containers)
            .map(|((group, ..), view)| (*group, view.slot.clone()))
            .collect::<Vec<_>>();
        let wanted = layout.wanted_views();
        let mut glass_ops = GlassOps {
            host,
            gpui_view,
            slots: &slots,
            changed_standalone: Vec::new(),
            changed_groups: Vec::new(),
            dirty_slots: Vec::new(),
            shown_views: Vec::new(),
        };
        let views = self.views.sync(&wanted, &mut glass_ops);
        let slot_members = slots
            .iter()
            .map(|(group, slot)| {
                let members = layout
                    .regions
                    .iter()
                    .zip(&views)
                    .filter(|((_, _, placement), _)| placement.group == Some(*group))
                    .map(|(_, view)| Retained::as_ptr(view))
                    .collect::<Vec<_>>();
                (Retained::as_ptr(slot), members)
            })
            .collect::<Vec<_>>();
        let mut membership_changed_groups = Vec::new();
        for ((slot_ptr, members), container) in slot_members.iter().zip(&containers) {
            let previous = self
                .slot_members
                .iter()
                .find(|(ptr, _)| ptr == slot_ptr)
                .map(|(_, prev)| prev);
            if previous != Some(members) {
                order_slot(&container.slot, members);
                membership_changed_groups.push(container.clone());
            }
        }
        self.slot_members = slot_members;
        self.group_orders = group_member_orders(layout);
        let mut dirty_groups = group_ops.changed;
        dirty_groups.extend(membership_changed_groups);
        for group_key in &glass_ops.changed_groups {
            if let Some((_, container)) = layout
                .groups
                .iter()
                .zip(&containers)
                .find(|((key, ..), _)| key == group_key)
            {
                dirty_groups.push(container.clone());
            }
        }
        for slot_ptr in &glass_ops.dirty_slots {
            if let Some(container) = containers
                .iter()
                .find(|container| Retained::as_ptr(&container.slot) == *slot_ptr)
            {
                dirty_groups.push(container.clone());
            }
        }
        let mut dirty_standalone = glass_ops.changed_standalone;
        for shown in glass_ops.shown_views {
            if let Some((_, container)) = slots
                .iter()
                .zip(&containers)
                .find(|((_, slot), _)| is_subview(slot, &shown))
            {
                dirty_groups.push(container.clone());
            } else {
                dirty_standalone.push(shown);
            }
        }
        let mut seen_groups: Vec<*const NSView> = Vec::new();
        for group in &dirty_groups {
            let ptr = Retained::as_ptr(&group.clip);
            if !seen_groups.contains(&ptr) {
                seen_groups.push(ptr);
                note_group_layout();
                self.subtree_layouts += 1;
                layout_writes::layout_subtree(&group.clip, &[&group.container, &group.clip]);
            }
        }
        let mut seen_standalone: Vec<*const NSView> = Vec::new();
        for view in &dirty_standalone {
            let ptr = Retained::as_ptr(view);
            if !seen_standalone.contains(&ptr) {
                seen_standalone.push(ptr);
                self.subtree_layouts += 1;
                layout_writes::layout_subtree(view, &[view]);
            }
        }
        let clip_views = containers
            .iter()
            .map(|group| group.clip.clone())
            .collect::<Vec<_>>();
        layout.units(&views, &clip_views)
    }

    pub(super) fn is_idle(&self) -> bool {
        self.views.is_idle() && self.groups.is_idle()
    }

    pub(super) fn owned_views(&self) -> impl Iterator<Item = &Retained<NSView>> {
        self.groups
            .views()
            .map(|group| &group.clip)
            .chain(self.views.views())
    }

    pub(super) fn remove(self) {
        for view in self.owned_views() {
            view.removeFromSuperview();
        }
    }
}

fn is_subview(parent: &NSView, view: &NSView) -> bool {
    unsafe { view.superview() }.is_some_and(|superview| ptr::eq(&*superview, parent))
}

fn is_below(host: &NSView, view: &NSView, gpui_view: &NSView) -> bool {
    if !is_subview(host, view) || !is_subview(host, gpui_view) {
        return false;
    }
    for subview in host.subviews().iter() {
        if ptr::eq(&*subview, view) {
            return true;
        }
        if ptr::eq(&*subview, gpui_view) {
            return false;
        }
    }
    false
}

fn order_slot(slot: &NSView, members: &[*const NSView]) -> bool {
    let current = slot
        .subviews()
        .iter()
        .map(|view| Retained::as_ptr(&view))
        .collect::<Vec<_>>();
    let in_order = current
        .iter()
        .filter(|view| members.contains(view))
        .eq(members.iter());
    if in_order {
        return false;
    }
    let mut ranking = (members, current);
    unsafe {
        slot.sortSubviewsUsingFunction_context(compare_slot_order, (&raw mut ranking).cast());
    }
    true
}

unsafe extern "C-unwind" fn compare_slot_order(
    first: NonNull<NSView>,
    second: NonNull<NSView>,
    ranking: *mut c_void,
) -> NSComparisonResult {
    let (members, current) = unsafe { &*ranking.cast::<(&[*const NSView], Vec<*const NSView>)>() };
    let rank = |view: NonNull<NSView>| {
        let view = view.as_ptr().cast_const();
        match members.iter().position(|member| *member == view) {
            Some(index) => (1, index),
            None => (
                0,
                current
                    .iter()
                    .position(|current| *current == view)
                    .unwrap_or_default(),
            ),
        }
    };
    match rank(first).cmp(&rank(second)) {
        Ordering::Less => NSComparisonResult::Ascending,
        Ordering::Equal => NSComparisonResult::Same,
        Ordering::Greater => NSComparisonResult::Descending,
    }
}

struct GlassOps<'a> {
    host: &'a NSView,
    gpui_view: &'a NSView,
    slots: &'a [(GroupKey, Retained<NSView>)],
    changed_standalone: Vec<Retained<NSView>>,
    changed_groups: Vec<GroupKey>,
    dirty_slots: Vec<*const NSView>,
    shown_views: Vec<Retained<NSView>>,
}

impl<'a> GlassOps<'a> {
    fn slot(&self, placement: &GlassPlacement) -> Option<&'a NSView> {
        let group = placement.group?;
        self.slots
            .iter()
            .find(|(id, _)| *id == group)
            .map(|(_, slot)| &**slot)
    }

    fn mark_dirty(&mut self, view: &Retained<NSView>, group: Option<GroupKey>) {
        match group {
            Some(group) => self.changed_groups.push(group),
            None => self.changed_standalone.push(view.clone()),
        }
    }
}

fn pin_appearance(
    host: &NSView,
    view: &NSView,
    requested: BackdropAppearance,
    call: &'static str,
) -> bool {
    let side = pinned_side(Some(requested), || window_side(host));
    let target = appearance(Some(side));
    if same_appearance(view.appearance().as_deref(), target.as_deref()) {
        return false;
    }
    note(call);
    if let Some(window) = view.window() {
        layout_writes::record_in_window(Writer::Appearance, &window);
    } else {
        layout_writes::record_in_view(Writer::Appearance, host);
    }
    view.setAppearance(target.as_deref());
    true
}

impl PoolOps<Retained<NSView>, GlassPlacement> for GlassOps<'_> {
    fn create(&mut self) -> Retained<NSView> {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        let view = new_glass_view(glass_class(), frame);
        let vibrancy = view.downcast_ref::<NSVisualEffectView>();
        view.setWantsLayer(true);
        view.setHidden(true);
        if let Some(vibrancy) = vibrancy {
            vibrancy.setMaterial(NSVisualEffectMaterial::Sidebar);
            vibrancy.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            vibrancy.setState(NSVisualEffectState::FollowsWindowActiveState);
        }
        view
    }

    fn placement_parent(&self, placement: &GlassPlacement) -> *const NSView {
        self.slot(placement).unwrap_or(self.host)
    }

    fn apply(
        &mut self,
        view: &Retained<NSView>,
        placement: &GlassPlacement,
        previous: Option<&GlassPlacement>,
    ) {
        let mut mutated = previous
            .is_none_or(|previous| previous.appearance != placement.appearance)
            && pin_appearance(self.host, view, placement.appearance, "appearance");
        let slot = self.slot(placement);
        let placed = match slot {
            Some(slot) => is_subview(slot, view),
            None => is_below(self.host, view, self.gpui_view),
        };
        if !placed {
            note("add");
            mutated = true;
            if let Some(old_superview) = unsafe { view.superview() } {
                self.dirty_slots.push(Retained::as_ptr(&old_superview));
            }
            super::native_views::anchor_to_metal(view, slot.is_none());
            match slot {
                Some(slot) => {
                    self.dirty_slots.push(slot as *const NSView);
                    slot.addSubview(view);
                }
                None => self.host.addSubview_positioned_relativeTo(
                    view,
                    NSWindowOrderingMode::Below,
                    Some(self.gpui_view),
                ),
            }
        }
        let size_changed =
            previous.is_none_or(|previous| previous.frame[2..4] != placement.frame[2..4]);
        let moves_only = placed && previous.is_some_and(|previous| moves_only(previous, placement));
        if previous.is_none_or(|previous| previous.frame != placement.frame) {
            note("frame");
            let target = rect(placement.frame);
            if view.frame() != target {
                layout_writes::record_in_view(Writer::LiquidGlass, view);
                if moves_only && view.frame().size == target.size {
                    view.setFrameOrigin(target.origin);
                } else {
                    mutated = true;
                    view.setFrame(target);
                }
            }
        }
        if previous.is_none_or(|previous| {
            previous.clip != placement.clip
                || previous.pointed_body != placement.pointed_body
                || (placement.pointed_body.is_some()
                    && previous.corner_radius != placement.corner_radius)
                || previous.holes != placement.holes
                || previous.triangle != placement.triangle
                || ((placement.clip.is_some()
                    || !placement.holes.is_empty()
                    || placement.triangle.is_some())
                    && size_changed)
        }) {
            note("clip");
            mutated |= size_changed
                || previous.is_none_or(|previous| {
                    previous.holes != placement.holes || previous.triangle != placement.triangle
                });
            set_clip(view, placement);
        }
        if previous.is_none_or(|previous| previous.alpha != placement.alpha) {
            note("alpha");
            view.setAlphaValue(placement.alpha);
        }
        if previous.is_none_or(|previous| {
            previous.corner_radius != placement.corner_radius
                || previous.tint != placement.tint
                || previous.style != placement.style
        }) {
            note("style");
            mutated = true;
            style_glass(view, placement);
        }
        if previous.is_none_or(|previous| {
            previous.backing != placement.backing
                || previous.corner_radius != placement.corner_radius
                || (placement.backing.is_some() && size_changed)
        }) {
            note("backing");
            mutated = true;
            back_glass(view, placement);
        }
        if mutated {
            self.mark_dirty(view, placement.group);
        }
    }

    fn show(&mut self, view: &Retained<NSView>) {
        note("show");
        view.setHidden(false);
        self.shown_views.push(view.clone());
    }

    fn hide(&mut self, view: &Retained<NSView>) {
        note("hide");
        if let Some(old_superview) = unsafe { view.superview() } {
            self.dirty_slots.push(Retained::as_ptr(&old_superview));
        }
        view.setHidden(true);
    }

    fn discard(&mut self, view: Retained<NSView>) {
        if let Some(old_superview) = unsafe { view.superview() } {
            self.dirty_slots.push(Retained::as_ptr(&old_superview));
        }
        view.removeFromSuperview();
    }
}

fn moves_only(previous: &GlassPlacement, placement: &GlassPlacement) -> bool {
    previous.frame[2..4] == placement.frame[2..4]
        && previous.clip == placement.clip
        && previous.corner_radius == placement.corner_radius
        && previous.tint == placement.tint
        && previous.style == placement.style
        && previous.group == placement.group
        && previous.appearance == placement.appearance
        && previous.holes == placement.holes
        && previous.backing == placement.backing
        && previous.triangle == placement.triangle
        && previous.pointed_body == placement.pointed_body
}

fn group_moves_only(previous: &GroupPlacement, placement: &GroupPlacement) -> bool {
    previous.bounds[2..4] == placement.bounds[2..4]
        && previous.clip == placement.clip
        && previous.spacing == placement.spacing
        && previous.appearance == placement.appearance
}

struct GroupOps<'a> {
    host: &'a NSView,
    gpui_view: &'a NSView,
    changed: Vec<GroupView>,
}

impl PoolOps<GroupView, GroupPlacement> for GroupOps<'_> {
    fn create(&mut self) -> GroupView {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        let class = group_class().unwrap_or(slot_class());
        unsafe {
            let clip: Retained<NSView> =
                msg_send![msg_send![group_clip_class(), alloc], initWithFrame: frame];
            clip.setWantsLayer(true);
            let _: () = msg_send![&*clip, setClipsToBounds: true];
            clip.setHidden(true);
            let container: Retained<NSView> =
                msg_send![msg_send![class, alloc], initWithFrame: frame];
            let slot: Retained<NSView> =
                msg_send![msg_send![slot_class(), alloc], initWithFrame: frame];
            if group_class().is_some() {
                let _: () = msg_send![&*container, setContentView: &*slot];
            } else {
                container.addSubview(&slot);
            }
            container.setWantsLayer(true);
            clip.addSubview(&container);
            GroupView {
                clip,
                container,
                slot,
            }
        }
    }

    fn placement_parent(&self, _: &GroupPlacement) -> *const NSView {
        self.host
    }

    fn apply(
        &mut self,
        group: &GroupView,
        placement: &GroupPlacement,
        previous: Option<&GroupPlacement>,
    ) {
        let mut mutated = previous
            .is_none_or(|previous| previous.appearance != placement.appearance)
            && pin_appearance(
                self.host,
                &group.container,
                placement.appearance,
                "group appearance",
            );
        if previous.is_none_or(|previous| previous.alpha != placement.alpha) {
            note("group alpha");
            group.container.setAlphaValue(placement.alpha);
        }
        let placed = is_below(self.host, &group.clip, self.gpui_view);
        if placed
            && !mutated
            && let Some(previous) = previous
            && group_moves_only(previous, placement)
        {
            if previous.bounds == placement.bounds {
                return;
            }
            let target = rect([
                placement.bounds[0] - placement.clip[0],
                placement.bounds[1] - placement.clip[1],
                placement.bounds[2],
                placement.bounds[3],
            ]);
            let frame = group.container.frame();
            if frame.size == target.size {
                note("group container");
                if frame.origin != target.origin {
                    layout_writes::record_in_view(Writer::LiquidGlass, &group.container);
                    with_disabled_actions(|| group.container.setFrameOrigin(target.origin));
                }
                return;
            }
        }
        if !placed {
            note("group add");
            mutated = true;
            super::native_views::anchor_to_metal(&group.clip, true);
            self.host.addSubview_positioned_relativeTo(
                &group.clip,
                NSWindowOrderingMode::Below,
                Some(self.gpui_view),
            );
        }
        if previous.is_none_or(|previous| previous.clip != placement.clip) {
            note("group frame");
            let target = rect(placement.clip);
            if group.clip.frame() != target {
                layout_writes::record_in_view(Writer::LiquidGlass, &group.clip);
                group.clip.setFrame(target);
            }
        }
        if group_class().is_some() && previous.is_none_or(|prev| prev.spacing != placement.spacing)
        {
            unsafe {
                let _: () = msg_send![&*group.container, setSpacing: placement.spacing];
            }
            mutated = true;
        }
        let container_frame = [
            placement.bounds[0] - placement.clip[0],
            placement.bounds[1] - placement.clip[1],
            placement.bounds[2],
            placement.bounds[3],
        ];
        let previous_container_frame = previous.map(|previous| {
            [
                previous.bounds[0] - previous.clip[0],
                previous.bounds[1] - previous.clip[1],
                previous.bounds[2],
                previous.bounds[3],
            ]
        });
        if previous_container_frame != Some(container_frame) {
            note("group container");
            let target = rect(container_frame);
            let current = group.container.frame();
            if current != target {
                mutated |= current.size != target.size;
                layout_writes::record_in_view(Writer::LiquidGlass, &group.container);
                group.container.setFrame(target);
            }
            let translates: Bool =
                unsafe { msg_send![&*group.slot, translatesAutoresizingMaskIntoConstraints] };
            if translates.as_bool() {
                let bounds = group.container.bounds();
                if group.slot.frame() != bounds {
                    mutated = true;
                    layout_writes::record_in_view(Writer::LiquidGlass, &group.slot);
                    group.slot.setFrame(bounds);
                }
            }
        }
        if mutated {
            self.changed.push(group.clone());
        }
    }

    fn show(&mut self, group: &GroupView) {
        note("group show");
        group.clip.setHidden(false);
        self.changed.push(group.clone());
    }

    fn hide(&mut self, group: &GroupView) {
        note("group hide");
        group.clip.setHidden(true);
    }

    fn discard(&mut self, group: GroupView) {
        group.clip.removeFromSuperview();
    }
}

#[cfg(test)]
thread_local! {
    static NATIVE_CALLS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    static GROUP_LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn note_group_layout() {
    GROUP_LAYOUTS.with(|count| count.set(count.get() + 1));
}

#[cfg(not(test))]
fn note_group_layout() {}

#[cfg(test)]
fn note(call: &'static str) {
    NATIVE_CALLS.with_borrow_mut(|calls| calls.push(call));
}

#[cfg(not(test))]
fn note(_: &'static str) {}

#[cfg(test)]
pub(super) fn assert_adaptive_appearance_off(view: &NSView) {
    let readable: Bool = unsafe { msg_send![view, respondsToSelector: sel!(_adaptiveAppearance)] };
    let writable: Bool =
        unsafe { msg_send![view, respondsToSelector: sel!(set_adaptiveAppearance:)] };
    assert_eq!(
        readable.as_bool(),
        writable.as_bool(),
        "AppKit exposes the adaptive appearance getter and setter together"
    );
    if readable.as_bool() {
        let adaptive: isize = unsafe { msg_send![view, _adaptiveAppearance] };
        assert_eq!(
            adaptive, ADAPTIVE_APPEARANCE_OFF,
            "a glass view kept adaptive appearance on, so its SwiftUI host re-dirties layout after a light/dark switch"
        );
    }
}

fn rect([x, y, width, height]: [f64; 4]) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

pub(super) fn same_appearance(
    current: Option<&NSAppearance>,
    target: Option<&NSAppearance>,
) -> bool {
    match (current, target) {
        (None, None) => true,
        (Some(current), Some(target)) => current.name().isEqualToString(&target.name()),
        _ => false,
    }
}

pub(super) fn appearance(appearance: Option<BackdropAppearance>) -> Option<Retained<NSAppearance>> {
    let name = unsafe {
        match appearance? {
            BackdropAppearance::Light => NSAppearanceNameAqua,
            BackdropAppearance::Dark => NSAppearanceNameDarkAqua,
            BackdropAppearance::System => return None,
        }
    };
    NSAppearance::appearanceNamed(name)
}

pub(super) fn pinned_side(
    chosen: Option<BackdropAppearance>,
    window: impl FnOnce() -> BackdropAppearance,
) -> BackdropAppearance {
    match chosen {
        Some(side @ (BackdropAppearance::Light | BackdropAppearance::Dark)) => side,
        Some(BackdropAppearance::System) | None => window(),
    }
}

pub(super) fn window_side(window: &AnyObject) -> BackdropAppearance {
    let appearance: Option<Retained<NSAppearance>> =
        unsafe { msg_send![window, effectiveAppearance] };
    if appearance.is_some_and(|appearance| crate::window_appearance::is_dark(&appearance)) {
        BackdropAppearance::Dark
    } else {
        BackdropAppearance::Light
    }
}

pub(super) fn ns_color(color: Rgba, display_p3: bool) -> Retained<NSColor> {
    let channel = |value: f32| f64::from(value.clamp(0., 1.));
    let (red, green, blue, alpha) = (
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a),
    );
    if display_p3 {
        NSColor::colorWithDisplayP3Red_green_blue_alpha(red, green, blue, alpha)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, alpha)
    }
}

pub(super) unsafe fn set_layer_color(layer: &AnyObject, color: Option<&NSColor>) {
    unsafe {
        let cg_color: *const CGColor = match color {
            Some(color) => msg_send![color, CGColor],
            None => ptr::null(),
        };
        let _: () = msg_send![layer, setBackgroundColor: cg_color];
    }
}

pub(super) unsafe fn new_layer() -> Retained<AnyObject> {
    unsafe { msg_send![class!(CALayer), layer] }
}

fn layer_of(view: &NSView) -> Option<Retained<AnyObject>> {
    unsafe { msg_send![view, layer] }
}

pub(super) fn mask_layer(parent: &AnyObject, shaped: bool) -> Retained<AnyObject> {
    unsafe {
        let existing: Option<Retained<AnyObject>> = msg_send![parent, mask];
        let expected = if shaped {
            class!(CAShapeLayer)
        } else {
            class!(CALayer)
        };
        if let Some(mask) = existing
            && mask.class() == expected
        {
            let children: Option<Retained<AnyObject>> = msg_send![&*mask, sublayers];
            if children.is_none() {
                return mask;
            }
        }
        msg_send![expected, layer]
    }
}

thread_local! {
    static MASK_PATHS: std::cell::RefCell<std::collections::VecDeque<(GlassPlacement, bool, CFType)>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

fn cached_path(shape: &AnyObject, placement: &GlassPlacement, cutout: bool, build: impl FnOnce()) {
    let cached = MASK_PATHS.with_borrow(|paths| {
        paths
            .iter()
            .rev()
            .find(|(key, cut, _)| {
                *cut == cutout
                    && key.frame[2..] == placement.frame[2..]
                    && key.corner_radius == placement.corner_radius
                    && key.clip == placement.clip
                    && key.holes == placement.holes
                    && key.triangle == placement.triangle
                    && key.pointed_body == placement.pointed_body
            })
            .map(|(_, _, path)| path.clone())
    });
    if let Some(path) = cached {
        unsafe {
            let _: () = msg_send![shape, setPath: path.as_CFTypeRef().cast::<CGPath>()];
        }
        return;
    }
    build();
    let path: *const CGPath = unsafe { msg_send![shape, path] };
    if !path.is_null() {
        let path = unsafe { CFType::wrap_under_get_rule(path.cast()) };
        MASK_PATHS.with_borrow_mut(|paths| {
            if paths.len() == SPARE_VIEWS {
                paths.pop_front();
            }
            paths.push_back((placement.clone(), cutout, path));
        });
    }
}

fn cutout_mask(parent: &AnyObject, placement: &GlassPlacement) -> Retained<AnyObject> {
    let [_, _, width, height] = placement.frame;
    let mask = mask_layer(parent, true);
    unsafe {
        let _: () = msg_send![&*mask, setFrame: rect([0., 0., width, height])];
        cached_path(&mask, placement, true, || {
            let pieces = placement.shown_pieces();
            let path = pieces_path(&pieces);
            let path: *const CGPath = &**path;
            let _: () = msg_send![&*mask, setPath: path];
        });
    }
    mask
}

fn clip_mask(layer: &AnyObject, placement: &GlassPlacement) -> Option<Retained<AnyObject>> {
    if !placement.holes.is_empty() {
        return Some(cutout_mask(layer, placement));
    }
    placement.clip.map(|clip| unsafe {
        let mask = mask_layer(layer, false);
        let _: () = msg_send![&*mask, setFrame: rect(clip)];
        set_layer_color(&mask, Some(&NSColor::blackColor()));
        mask
    })
}

fn triangle_mask(
    parent: &AnyObject,
    placement: &GlassPlacement,
    corners: [[f64; 2]; 3],
) -> Retained<AnyObject> {
    let [_, _, width, height] = placement.frame;
    let [left, bottom, right, top] = placement.shown();
    unsafe {
        let mask: Option<Retained<AnyObject>> = msg_send![parent, mask];
        let (container, shape) = mask
            .and_then(|mask| {
                let layers: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
                    msg_send![&*mask, sublayers];
                let shape = layers?.firstObject()?;
                (shape.class() == class!(CAShapeLayer)).then_some((mask, shape))
            })
            .unwrap_or_else(|| {
                let container = new_layer();
                let shape: Retained<AnyObject> = msg_send![class!(CAShapeLayer), layer];
                let _: () = msg_send![&*container, addSublayer: &*shape];
                (container, shape)
            });
        let _: () =
            msg_send![&*container, setFrame: rect([left, bottom, right - left, top - bottom])];
        let _: () = msg_send![&*container, setMasksToBounds: Bool::YES];
        let _: () = msg_send![&*shape, setFrame: rect([-left, -bottom, width, height])];
        cached_path(&shape, placement, false, || {
            if let Some(body) = placement.pointed_body {
                super::native_views::set_panel_path(
                    &shape,
                    body,
                    [placement.corner_radius; 4],
                    Some(corners),
                );
            } else {
                set_triangle_path(&shape, corners);
            }
        });
        if placement.holes.is_empty() {
            let _: () = msg_send![&*shape, setMask: ptr::null::<AnyObject>()];
        } else {
            let cut = cutout_mask(&shape, placement);
            let _: () = msg_send![&*shape, setMask: &*cut];
        }
        container
    }
}

fn set_clip(view: &NSView, placement: &GlassPlacement) {
    let Some(layer) = layer_of(view) else {
        return;
    };
    let mask = match placement.triangle {
        Some(corners) => Some(triangle_mask(&layer, placement, corners)),
        None => clip_mask(&layer, placement),
    };
    unsafe {
        match mask {
            Some(mask) => {
                let _: () = msg_send![&*layer, setMask: &*mask];
            }
            None => {
                let _: () = msg_send![&*layer, setMask: ptr::null::<AnyObject>()];
            }
        }
    }
}

#[cfg(test)]
const BACKING_LAYER: &str = "gpui.glass.backing";

fn backing_sublayer(layer: &AnyObject) -> Option<Retained<AnyObject>> {
    let name = objc2_foundation::ns_string!("gpui.glass.backing");
    let sublayers: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
        unsafe { msg_send![layer, sublayers] };
    sublayers.and_then(|sublayers| {
        sublayers.iter().find(|sublayer| {
            let sublayer_name: Option<Retained<NSString>> = unsafe { msg_send![&**sublayer, name] };
            sublayer_name.is_some_and(|sublayer_name| sublayer_name.isEqualToString(name))
        })
    })
}

fn back_glass(view: &NSView, placement: &GlassPlacement) {
    if view.downcast_ref::<NSVisualEffectView>().is_some() {
        return;
    }
    let Some(layer) = layer_of(view) else {
        return;
    };
    let existing = backing_sublayer(&layer);
    let Some(backing) = placement.backing else {
        if let Some(existing) = existing {
            let _: () = unsafe { msg_send![&*existing, removeFromSuperlayer] };
        }
        return;
    };
    let under = existing.unwrap_or_else(|| unsafe {
        let under = new_layer();
        let _: () = msg_send![&*under, setName: objc2_foundation::ns_string!("gpui.glass.backing")];
        let _: () = msg_send![&*layer, insertSublayer: &*under, atIndex: 0u32];
        under
    });
    let [x, y, width, height] = backing.frame;
    let [_, _, glass_width, glass_height] = placement.frame;
    let radius = (placement.corner_radius + BACKING_MARGIN)
        .min(width / 2.)
        .min(height / 2.)
        .max(0.);
    let whole = x <= -BACKING_MARGIN
        && y <= -BACKING_MARGIN
        && x + width >= glass_width + BACKING_MARGIN
        && y + height >= glass_height + BACKING_MARGIN;
    unsafe {
        let _: () = msg_send![&*under, setFrame: rect(backing.frame)];
        let _: () = msg_send![&*under, setCornerRadius: if whole { radius } else { 0. }];
        set_layer_color(&under, Some(&ns_color(backing.color, false)));
    }
}

pub(super) fn configure_glass(
    view: &NSView,
    corner_radius: f64,
    tint: Option<&NSColor>,
    style: LiquidGlassStyle,
) {
    let responds =
        |selector: Sel| -> bool { unsafe { msg_send![view, respondsToSelector: selector] } };
    unsafe {
        if responds(sel!(setCornerRadius:)) {
            let _: () = msg_send![view, setCornerRadius: corner_radius];
        }
        if responds(sel!(setTintColor:)) {
            let _: () = msg_send![view, setTintColor: tint];
        }
        if responds(sel!(setStyle:)) {
            let style: isize = match style {
                LiquidGlassStyle::Regular | LiquidGlassStyle::InteractiveRegular => 0,
                LiquidGlassStyle::Clear | LiquidGlassStyle::InteractiveClear => 1,
            };
            let _: () = msg_send![view, setStyle: style];
        }
        if responds(sel!(setEffectIsInteractive:)) {
            let interactive = matches!(
                style,
                LiquidGlassStyle::InteractiveRegular | LiquidGlassStyle::InteractiveClear
            );
            let _: () = msg_send![view, setEffectIsInteractive: Bool::new(interactive)];
        }
    }
}

fn style_glass(view: &NSView, placement: &GlassPlacement) {
    let tint = placement.tint.map(|tint| ns_color(tint, false));
    if view.downcast_ref::<NSVisualEffectView>().is_none() {
        configure_glass(
            view,
            placement.corner_radius,
            tint.as_deref(),
            placement.style,
        );
        return;
    }
    let Some(layer) = layer_of(view) else {
        return;
    };
    unsafe {
        let _: () = msg_send![&*layer, setCornerRadius: placement.corner_radius];
        let _: () = msg_send![&*layer, setCornerCurve: objc2_foundation::ns_string!("continuous")];
        let _: () = msg_send![&*layer, setMasksToBounds: Bool::new(placement.corner_radius > 0.)];
        let name = objc2_foundation::ns_string!("gpui.glass.tint");
        let sublayers: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
            msg_send![&*layer, sublayers];
        let existing = sublayers.and_then(|sublayers| {
            sublayers.iter().find(|sublayer| {
                let sublayer_name: Option<Retained<NSString>> = msg_send![&**sublayer, name];
                sublayer_name.is_some_and(|sublayer_name| sublayer_name.isEqualToString(name))
            })
        });
        let tint_layer = match existing {
            Some(existing) => existing,
            None => {
                let tint_layer = new_layer();
                let _: () = msg_send![&*tint_layer, setName: name];
                let _: () = msg_send![&*tint_layer, setAutoresizingMask: super::native_views::K_CALAYER_FULL_SIZE];
                let _: () = msg_send![&*layer, addSublayer: &*tint_layer];
                tint_layer
            }
        };
        let [_, _, width, height] = placement.frame;
        let _: () = msg_send![&*tint_layer, setFrame: rect([0., 0., width, height])];
        set_layer_color(&tint_layer, tint.as_deref());
    }
}

pub(super) fn with_disabled_actions<R>(f: impl FnOnce() -> R) -> R {
    struct RestoreActions;

    impl Drop for RestoreActions {
        fn drop(&mut self) {
            CATransaction::setDisableActions(false);
        }
    }

    let _restore = (!CATransaction::disableActions()).then(|| {
        CATransaction::setDisableActions(true);
        RestoreActions
    });
    f()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, point, size};
    use std::cell::RefCell;

    const DARK: BackdropAppearance = BackdropAppearance::Dark;

    #[derive(Default)]
    struct Recorder {
        next: u32,
        log: RefCell<Vec<String>>,
    }

    impl PoolOps<u32, &'static str> for Recorder {
        fn create(&mut self) -> u32 {
            self.next += 1;
            self.log.borrow_mut().push(format!("create {}", self.next));
            self.next
        }

        fn apply(&mut self, view: &u32, placement: &&'static str, previous: Option<&&'static str>) {
            self.log
                .borrow_mut()
                .push(format!("apply {view} {placement} from {previous:?}"));
        }

        fn show(&mut self, view: &u32) {
            self.log.borrow_mut().push(format!("show {view}"));
        }

        fn hide(&mut self, view: &u32) {
            self.log.borrow_mut().push(format!("hide {view}"));
        }

        fn discard(&mut self, view: u32) {
            self.log.borrow_mut().push(format!("discard {view}"));
        }
    }

    fn take_log(recorder: &Recorder) -> Vec<String> {
        recorder.log.take()
    }

    #[test]
    fn disabling_actions_restores_the_callers_transaction_settings() {
        let disabled = CATransaction::disableActions();
        with_disabled_actions(|| {
            assert!(CATransaction::disableActions());
            with_disabled_actions(|| assert!(CATransaction::disableActions()));
            assert!(CATransaction::disableActions());
        });
        assert_eq!(CATransaction::disableActions(), disabled);
    }

    #[test]
    fn pool_reuses_views_by_key_and_applies_only_changes() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        assert_eq!(pool.sync(&[(1, "a"), (2, "b")], &mut ops), [1, 2]);
        assert_eq!(
            take_log(&ops),
            [
                "create 1",
                "create 2",
                "apply 1 a from None",
                "show 1",
                "apply 2 b from None",
                "show 2"
            ]
        );

        assert_eq!(pool.sync(&[(2, "b"), (1, "a")], &mut ops), [2, 1]);
        assert_eq!(take_log(&ops), [] as [String; 0]);

        assert_eq!(pool.sync(&[(1, "moved")], &mut ops), [1]);
        assert_eq!(take_log(&ops), ["hide 2", "apply 1 moved from Some(\"a\")"]);
    }

    #[test]
    fn an_alpha_only_change_keeps_the_shown_group_container() {
        let clip = [0., 0., 90., 90.];
        let key = |alpha: f32| GroupKey {
            id: 7,
            alpha: alpha.to_bits(),
            clip,
            run: 0,
            partition: 0,
        };
        let mut pool = Pool::<u32, GroupKey, &'static str>::default();
        let mut ops = Recorder::default();
        pool.sync(&[(key(0.8), "faded in"), (key(0.5), "faded out")], &mut ops);
        pool.sync(&[(key(0.8), "faded in")], &mut ops);
        take_log(&ops);

        let wanted = [(key(0.5), "faded out")];
        assert!(!pool.changes_shown(&wanted));
        assert_eq!(pool.sync(&wanted, &mut ops), [1]);
        assert_eq!(
            take_log(&ops),
            ["apply 1 faded out from Some(\"faded in\")"]
        );
    }

    #[test]
    fn pool_reports_only_syncs_that_show_or_hide_a_view() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        assert!(pool.changes_shown(&[(1, "a")]));
        pool.sync(&[(1, "a"), (2, "b")], &mut ops);
        take_log(&ops);

        for wanted in [
            &[(1, "a"), (2, "b")][..],
            &[(2, "b"), (1, "a")],
            &[(1, "moved"), (2, "faded")],
        ] {
            assert!(!pool.changes_shown(wanted), "{wanted:?}");
            pool.sync(wanted, &mut ops);
            assert!(
                take_log(&ops)
                    .iter()
                    .all(|op| !op.starts_with("show") && !op.starts_with("hide")),
                "{wanted:?}"
            );
        }

        assert!(pool.changes_shown(&[(1, "moved")]));
        assert!(pool.changes_shown(&[(1, "moved"), (2, "faded"), (3, "c")]));
        pool.sync(&[(1, "moved")], &mut ops);
        assert!(pool.changes_shown(&[(1, "moved"), (2, "faded")]));
        assert!(pool.changes_shown(&[]));
    }

    #[test]
    fn pool_keeps_a_shown_view_for_a_new_key_over_a_hidden_spare() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        pool.sync(&[(1, "a"), (2, "b")], &mut ops);
        pool.sync(&[(2, "b")], &mut ops);
        take_log(&ops);

        assert!(!pool.changes_shown(&[(3, "c")]));
        assert_eq!(pool.sync(&[(3, "c")], &mut ops), [2]);
        assert_eq!(take_log(&ops), ["apply 2 c from Some(\"b\")"]);
    }

    #[test]
    fn pool_rebinds_hidden_views_before_creating_new_ones() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        pool.sync(&[(1, "a"), (2, "b")], &mut ops);
        pool.sync(&[], &mut ops);
        take_log(&ops);

        assert_eq!(pool.sync(&[(3, "c")], &mut ops), [1]);
        assert_eq!(take_log(&ops), ["apply 1 c from Some(\"a\")", "show 1"]);
    }

    #[test]
    fn pool_reshows_a_hidden_view_without_reapplying_its_placement() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        pool.sync(&[(1, "a"), (2, "b"), (3, "c")], &mut ops);
        pool.sync(&[(1, "a")], &mut ops);
        assert_eq!(take_log(&ops)[9..], ["hide 2", "hide 3"]);
        assert!(!pool.is_idle());

        assert_eq!(
            pool.sync(&[(3, "c"), (1, "a"), (2, "b")], &mut ops),
            [3, 1, 2]
        );
        assert_eq!(take_log(&ops), ["show 3", "show 2"]);

        pool.sync(&[], &mut ops);
        assert!(pool.is_idle());
        take_log(&ops);
        assert_eq!(pool.sync(&[(8, "b"), (9, "z")], &mut ops), [2, 1]);
        assert_eq!(
            take_log(&ops),
            ["show 2", "apply 1 z from Some(\"a\")", "show 1"]
        );
    }

    #[test]
    fn pool_discards_spare_views_left_idle_too_long() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        pool.sync(&[(1, "a"), (2, "b")], &mut ops);
        pool.sync(&[(1, "a")], &mut ops);
        take_log(&ops);

        for _ in 1..SPARE_IDLE_SYNCS {
            pool.sync(&[(1, "a")], &mut ops);
        }
        assert_eq!(take_log(&ops), [] as [String; 0]);
        assert_eq!(pool.views().count(), 2);

        pool.sync(&[(1, "a")], &mut ops);
        assert_eq!(take_log(&ops), ["discard 2"]);
        assert_eq!(pool.views().collect::<Vec<_>>(), [&1]);

        for _ in 0..SPARE_IDLE_SYNCS {
            pool.sync(&[], &mut ops);
        }
        pool.sync(&[(1, "a")], &mut ops);
        assert_eq!(take_log(&ops), ["hide 1", "show 1"]);
    }

    #[test]
    fn pool_rebinds_a_stale_view_from_its_previous_placement() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        pool.sync(&[(1, "a")], &mut ops);
        take_log(&ops);

        assert_eq!(pool.sync(&[(9, "a")], &mut ops), [1]);
        assert_eq!(take_log(&ops), [] as [String; 0]);
    }

    #[test]
    fn pool_gives_duplicate_keys_their_own_views() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        assert_eq!(pool.sync(&[(7, "a"), (7, "b")], &mut ops), [1, 2]);
        take_log(&ops);
        assert_eq!(pool.sync(&[(7, "a"), (7, "b")], &mut ops), [1, 2]);
        assert_eq!(take_log(&ops), [] as [String; 0]);
    }

    #[test]
    fn pool_keeps_a_few_spare_views_and_discards_the_rest() {
        let mut pool = Pool::<u32, u64, &'static str>::default();
        let mut ops = Recorder::default();
        let wanted = (0..12).map(|key| (key, "x")).collect::<Vec<_>>();
        pool.sync(&wanted, &mut ops);
        take_log(&ops);

        pool.sync(&[], &mut ops);
        let log = take_log(&ops);
        assert_eq!(
            log.iter().filter(|entry| entry.starts_with("hide")).count(),
            12
        );
        assert_eq!(
            log.iter()
                .filter(|entry| entry.starts_with("discard"))
                .count(),
            12 - SPARE_VIEWS
        );
        assert_eq!(pool.views().count(), SPARE_VIEWS);
    }

    const WINDOW_CLIP: [f64; 4] = [0., 300., 400., 300.];

    fn group_key(id: u64, alpha: f32, run: u32) -> GroupKey {
        GroupKey {
            id,
            alpha: alpha.to_bits(),
            clip: WINDOW_CLIP,
            run,
            partition: 0,
        }
    }

    fn opaque_group(id: u64, run: u32) -> GroupKey {
        group_key(id, 1., run)
    }

    fn region(id: u64, order: DrawOrder, x: f32, group_id: Option<u64>) -> LiquidGlassRegion {
        let bounds = Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(40.)),
            size: size(ScaledPixels(100.), ScaledPixels(60.)),
        };
        LiquidGlassRegion {
            id,
            order,
            bounds,
            content_mask: Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                size: size(ScaledPixels(800.), ScaledPixels(600.)),
            },
            corner_radius: ScaledPixels(20.),
            tint: None,
            style: LiquidGlassStyle::Regular,
            group_id,
            alpha: 1.,
            triangle: None,
        }
    }

    fn group_container(clip: &NSView) -> Retained<NSView> {
        clip.subviews()
            .firstObject()
            .expect("group clip wraps its glass container")
    }

    fn group_slot(clip: &NSView) -> Retained<NSView> {
        let container = group_container(clip);
        unsafe { msg_send![&*container, contentView] }
    }

    fn assert_pinned(units: &[(DrawOrder, Retained<NSView>)], side: BackdropAppearance) {
        let pinned = |view: &NSView| {
            assert!(view.appearance().is_some());
            assert_eq!(window_side(view), side);
        };
        for (_, unit) in units {
            let grouped: Bool = unsafe { msg_send![&**unit, isKindOfClass: group_clip_class()] };
            if !grouped.as_bool() {
                pinned(unit);
                continue;
            }
            pinned(&group_container(unit));
            if group_class().is_some() {
                for member in group_slot(unit).subviews().iter() {
                    pinned(&member);
                }
            }
        }
    }

    #[test]
    fn placement_converts_device_pixels_to_flipped_points() {
        let gpui_frame = [0., 10., 400., 300.];
        let placement = GlassPlacement::new(
            &region(1, 1, 60., None),
            2.,
            gpui_frame,
            None,
            [0., 0.],
            DARK,
        );
        assert_eq!(placement.frame, [30., 260., 50., 30.]);
        assert_eq!(placement.corner_radius, 10.);
        assert_eq!(placement.clip, None);

        let grouped = GlassPlacement::new(
            &region(1, 1, 60., Some(4)),
            2.,
            gpui_frame,
            Some(GroupKey {
                clip: [0., 10., 400., 300.],
                ..opaque_group(4, 0)
            }),
            [10., 200.],
            DARK,
        );
        assert_eq!(grouped.frame, [20., 60., 50., 30.]);
        assert_eq!(grouped.clip, None);
    }

    #[test]
    fn placement_masks_the_part_clipped_by_the_content_mask() {
        let mut clipped = region(1, 1, 60., None);
        clipped.content_mask = Bounds {
            origin: point(ScaledPixels(80.), ScaledPixels(60.)),
            size: size(ScaledPixels(800.), ScaledPixels(600.)),
        };
        let placement =
            GlassPlacement::new(&clipped, 2., [0., 0., 400., 300.], None, [0., 0.], DARK);
        assert_eq!(placement.frame, [30., 250., 50., 30.]);
        assert_eq!(placement.clip, Some([10., 0., 40., 20.]));
    }

    fn sidebar_mask() -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(20.), ScaledPixels(10.)),
            size: size(ScaledPixels(280.), ScaledPixels(500.)),
        }
    }

    fn masked(region: LiquidGlassRegion, content_mask: Bounds<ScaledPixels>) -> LiquidGlassRegion {
        LiquidGlassRegion {
            content_mask,
            ..region
        }
    }

    #[test]
    fn layout_splits_a_group_whose_members_have_different_content_masks() {
        let regions = [
            masked(region(1, 1, 0., Some(9)), sidebar_mask()),
            masked(region(2, 2, 240., Some(9)), sidebar_mask()),
            region(3, 3, 400., Some(9)),
        ];
        let layout = GlassLayout::with_groups(&regions, [], 2., [0., 0., 400., 300.], DARK, true);
        assert_eq!(layout.groups.len(), 2);
        let groups = layout
            .regions
            .iter()
            .map(|(_, _, placement)| placement.group)
            .collect::<Vec<_>>();
        assert_eq!(groups[0], groups[1]);
        assert_ne!(groups[1], groups[2]);
    }

    #[test]
    fn a_glass_group_is_clipped_to_its_members_content_mask() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let regions = [
            masked(region(1, 1, 0., Some(9)), sidebar_mask()),
            masked(region(2, 2, 240., Some(9)), sidebar_mask()),
        ];
        let layout = GlassLayout::new(&regions, [], 2., [0., 0., 400., 300.], DARK);
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });
        assert_eq!(units.len(), 1);
        let (_, clip_view) = &units[0];
        let frame = clip_view.frame();
        assert_eq!(
            [
                frame.origin.x,
                frame.origin.y,
                frame.size.width,
                frame.size.height
            ],
            [10., 45., 140., 250.]
        );
        let clips: Bool = unsafe { msg_send![&**clip_view, clipsToBounds] };
        assert!(clips.as_bool());
        let container = group_container(clip_view);
        let container_frame = container.frame();
        assert_eq!(
            [
                container_frame.origin.x,
                container_frame.origin.y,
                container_frame.size.width,
                container_frame.size.height
            ],
            [-10., 205., 170., 30.]
        );
        let slot = group_slot(clip_view);
        let members = slot
            .subviews()
            .iter()
            .map(|member| {
                let frame = member.frame();
                [
                    frame.origin.x,
                    frame.origin.y,
                    frame.size.width,
                    frame.size.height,
                ]
            })
            .collect::<Vec<_>>();
        assert_eq!(members, [[0., 0., 50., 30.], [120., 0., 50., 30.]]);
        fixture.glass.remove();
    }

    #[test]
    fn layout_groups_regions_and_orders_units_by_draw_order() {
        let regions = [
            region(1, 3, 0., Some(9)),
            region(2, 1, 200., None),
            region(3, 5, 400., Some(9)),
            region(4, 4, 600., None),
        ];
        let layout = GlassLayout::with_groups(&regions, [], 2., [0., 0., 800., 600.], DARK, true);
        let group_orders = layout
            .groups
            .iter()
            .map(|(key, order, _)| (*key, *order))
            .collect::<Vec<_>>();
        assert_eq!(group_orders, [(opaque_group(9, 0), 5)]);
        let views = ["one", "two", "three", "four"];
        assert_eq!(
            layout.units(&views, &["group"]),
            [(1, "two"), (4, "four"), (5, "group")]
        );

        let mut broken = region(5, 6, 0., None);
        broken.bounds.size.width = ScaledPixels(f32::NAN);
        let with_broken = [regions[1], broken];
        let layout_without_broken =
            GlassLayout::with_groups(&with_broken, [], 2., [0., 0., 800., 600.], DARK, true);
        assert_eq!(layout_without_broken.regions.len(), 1);

        let ungrouped =
            GlassLayout::with_groups(&regions, [], 2., [0., 0., 800., 600.], DARK, false);
        assert!(ungrouped.groups.is_empty());
        assert_eq!(
            ungrouped.units(&views, &[]),
            [(1, "two"), (3, "one"), (4, "four"), (5, "three")]
        );
    }

    #[test]
    fn glass_layout_rejects_non_finite_mask_and_non_positive_size() {
        let mut nan_mask = masked(region(1, 1, 0., Some(9)), sidebar_mask());
        nan_mask.content_mask.size.width = ScaledPixels(f32::NAN);

        let mut zero_width = region(2, 2, 0., None);
        zero_width.bounds.size.width = ScaledPixels(0.);

        let mut negative_height = region(3, 3, 0., None);
        negative_height.bounds.size.height = ScaledPixels(-10.);

        let mut negative_radius = region(4, 4, 0., None);
        negative_radius.corner_radius = ScaledPixels(-2.);

        let empty_clip = masked(
            region(5, 5, 500., None),
            Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                size: size(ScaledPixels(100.), ScaledPixels(100.)),
            },
        );

        let valid = region(6, 6, 20., None);
        let regions = [
            nan_mask,
            zero_width,
            negative_height,
            negative_radius,
            empty_clip,
            valid,
        ];
        let layout = GlassLayout::with_groups(&regions, [], 2., [0., 0., 800., 600.], DARK, true);
        assert_eq!(layout.regions.len(), 1);
        assert_eq!(layout.regions[0].0, 6);
    }

    #[test]
    fn a_glass_group_clipped_narrower_each_frame_is_never_laid_out_again() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let layout_at = |width: f32| {
            let mask = Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(10.)),
                size: size(ScaledPixels(width), ScaledPixels(500.)),
            };
            let regions = [
                masked(region(1, 1, 20., Some(9)), mask),
                masked(region(2, 2, 140., Some(9)), mask),
            ];
            GlassLayout::new(&regions, [], 2., [0., 0., 400., 300.], DARK)
        };
        let first = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout_at(300.), &fixture.host, &fixture.gpui_view)
        });
        assert_eq!(first.len(), 1);
        let clip_view = first[0].1.clone();
        let container = group_container(&clip_view);
        let container_size = container.frame().size;
        NATIVE_CALLS.take();
        let layouts_before = GROUP_LAYOUTS.with(std::cell::Cell::get);
        for step in 1..=10 {
            let width = 300. - 12. * step as f32;
            let units = with_disabled_actions(|| {
                fixture
                    .glass
                    .sync(&layout_at(width), &fixture.host, &fixture.gpui_view)
            });
            assert_eq!(units.len(), 1);
            assert_eq!(Retained::as_ptr(&units[0].1), Retained::as_ptr(&clip_view));
            assert_eq!(clip_view.frame().size.width, f64::from(width) / 2.);
            assert_eq!(container.frame().size, container_size);
        }
        let calls = NATIVE_CALLS.take();
        assert_eq!(
            GROUP_LAYOUTS.with(std::cell::Cell::get),
            layouts_before,
            "{calls:?}"
        );
        assert!(!calls.contains(&"group add"), "{calls:?}");
        assert!(!calls.contains(&"group show"), "{calls:?}");
        assert!(calls.contains(&"group frame"), "{calls:?}");
        fixture.glass.remove();
    }

    #[test]
    fn a_card_sweeping_over_grouped_tiles_column_by_column_never_lays_the_group_out() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let layout_at = |width: f32| {
            let mask = Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(10.)),
                size: size(ScaledPixels(width), ScaledPixels(500.)),
            };
            let regions = [
                masked(region(1, 1, 20., Some(9)), mask),
                masked(region(2, 2, 140., Some(9)), mask),
                masked(region(3, 3, 260., Some(9)), mask),
            ];
            GlassLayout::new(&regions, [], 2., [0., 0., 400., 300.], DARK)
        };
        let first = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout_at(380.), &fixture.host, &fixture.gpui_view)
        });
        assert_eq!(first.len(), 1);
        let clip_view = first[0].1.clone();
        let container = group_container(&clip_view);
        let container_size = container.frame().size;
        NATIVE_CALLS.take();
        let layouts_before = GROUP_LAYOUTS.with(std::cell::Cell::get);
        for width in [300., 250., 200., 150., 100., 50., 30.] {
            let units = with_disabled_actions(|| {
                fixture
                    .glass
                    .sync(&layout_at(width), &fixture.host, &fixture.gpui_view)
            });
            assert_eq!(units.len(), 1, "{width}");
            assert_eq!(Retained::as_ptr(&units[0].1), Retained::as_ptr(&clip_view));
            assert_eq!(container.frame().size, container_size, "{width}");
            assert_eq!(group_slot(&clip_view).subviews().len(), 3, "{width}");
        }
        let calls = NATIVE_CALLS.take();
        assert_eq!(
            GROUP_LAYOUTS.with(std::cell::Cell::get),
            layouts_before,
            "{calls:?}"
        );
        assert!(!calls.contains(&"hide"), "{calls:?}");
        fixture.glass.remove();
    }

    #[test]
    fn group_apply_respects_autolayout_managed_slot() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let regions = [
            masked(region(1, 1, 0., Some(9)), sidebar_mask()),
            masked(region(2, 2, 240., Some(9)), sidebar_mask()),
        ];
        let layout = GlassLayout::new(&regions, [], 2., [0., 0., 400., 300.], DARK);
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });
        assert_eq!(units.len(), 1);
        let (_, clip) = &units[0];
        let container = group_container(clip);
        let slot = group_slot(clip);
        let translates: Bool =
            unsafe { msg_send![&*slot, translatesAutoresizingMaskIntoConstraints] };
        assert!(!translates.as_bool());
        assert_ne!(slot.frame().size.width, container.bounds().size.width);

        let managed_frame = rect([0., 0., 140., 60.]);
        slot.setFrame(managed_frame);
        let moved_regions = regions.map(|mut region| {
            region.bounds.origin.x += ScaledPixels(10.);
            region
        });
        let moved_layout = GlassLayout::new(&moved_regions, [], 2., [0., 0., 400., 300.], DARK);
        with_disabled_actions(|| {
            fixture
                .glass
                .sync(&moved_layout, &fixture.host, &fixture.gpui_view)
        });
        assert_eq!(slot.frame(), managed_frame);

        let mut resized_regions = moved_regions;
        resized_regions[1].bounds.size.width += ScaledPixels(40.);
        let resized_layout = GlassLayout::new(&resized_regions, [], 2., [0., 0., 400., 300.], DARK);
        with_disabled_actions(|| {
            fixture
                .glass
                .sync(&resized_layout, &fixture.host, &fixture.gpui_view)
        });
        assert_eq!(slot.frame(), managed_frame);
        fixture.glass.remove();
    }

    #[test]
    fn layout_splits_a_group_around_what_is_painted_between_overlapping_members() {
        let frame = [0., 0., 800., 600.];
        let page = |x: f32| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(150.), ScaledPixels(600.)),
        };
        let regions = [region(1, 1, 0., Some(9)), region(2, 3, 120., Some(9))];
        let group_orders = |layout: &GlassLayout| {
            layout
                .groups
                .iter()
                .map(|(key, order, _)| (*key, *order))
                .collect::<Vec<_>>()
        };

        let split = GlassLayout::with_groups(&regions, [(2, page(50.))], 2., frame, DARK, true);
        assert_eq!(
            group_orders(&split),
            [(opaque_group(9, 0), 1), (opaque_group(9, 1), 3)]
        );
        assert_eq!(
            split.units(&["first", "second"], &["lower", "upper"]),
            [(1, "lower"), (3, "upper")]
        );

        let apart = GlassLayout::with_groups(&regions, [(2, page(400.))], 2., frame, DARK, true);
        assert_eq!(group_orders(&apart), [(opaque_group(9, 0), 3)]);

        let tied = GlassLayout::with_groups(&regions, [(3, page(50.))], 2., frame, DARK, true);
        assert_eq!(group_orders(&tied), [(opaque_group(9, 0), 3)]);

        let between = [
            region(1, 1, 0., Some(9)),
            region(3, 2, 40., None),
            region(2, 3, 120., Some(9)),
        ];
        let split_by_glass = GlassLayout::with_groups(&between, [], 2., frame, DARK, true);
        assert_eq!(
            group_orders(&split_by_glass),
            [(opaque_group(9, 0), 1), (opaque_group(9, 1), 3)]
        );
    }

    #[test]
    fn layout_keeps_differing_alphas_in_separate_groups() {
        let frame = [0., 0., 800., 600.];
        let faint = |id, order, x, group_id| LiquidGlassRegion {
            alpha: 0.5,
            ..region(id, order, x, group_id)
        };
        let regions = [
            region(1, 1, 0., Some(9)),
            faint(2, 2, 120., Some(9)),
            faint(3, 3, 240., Some(9)),
            faint(4, 4, 400., None),
            LiquidGlassRegion {
                alpha: f32::NAN,
                ..region(5, 5, 600., None)
            },
            LiquidGlassRegion {
                alpha: 3.,
                ..region(6, 6, 600., None)
            },
        ];
        let layout = GlassLayout::with_groups(&regions, [], 2., frame, DARK, true);
        let faint_group = group_key(9, 0.5, 0);
        let group_orders = layout
            .groups
            .iter()
            .map(|(key, order, _)| (*key, *order))
            .collect::<Vec<_>>();
        assert_eq!(group_orders, [(opaque_group(9, 0), 1), (faint_group, 3)]);
        let placed = layout
            .regions
            .iter()
            .map(|(_, _, placement)| (placement.group, placement.alpha))
            .collect::<Vec<_>>();
        assert_eq!(
            placed,
            [
                (Some(opaque_group(9, 0)), 1.),
                (Some(faint_group), 1.),
                (Some(faint_group), 1.),
                (None, 0.5),
                (None, 1.),
                (None, 1.),
            ]
        );

        let ungrouped = GlassLayout::with_groups(&regions, [], 2., frame, DARK, false);
        assert!(ungrouped.groups.is_empty());
        assert_eq!(
            ungrouped
                .regions
                .iter()
                .map(|(_, _, placement)| placement.alpha)
                .collect::<Vec<_>>(),
            [1., 0.5, 0.5, 0.5, 1., 1.]
        );
    }

    #[test]
    fn mask_paths_follow_geometry_and_are_shared_across_translations() {
        MASK_PATHS.with_borrow_mut(|paths| paths.clear());
        let layout = GlassLayout::new(
            &[region(1, 3, 40., None)],
            [],
            2.,
            [0., 0., 400., 300.],
            DARK,
        );
        let mut placement = layout.regions[0].2.clone();
        placement.holes.push([2., 3., 6., 7.]);
        let parent = unsafe { new_layer() };
        let mask = cutout_mask(&parent, &placement);
        unsafe {
            let _: () = msg_send![&*parent, setMask: &*mask];
        }
        placement.frame[0] += 3.;
        let next = cutout_mask(&parent, &placement);
        assert!(std::ptr::eq(&*mask, &*next));
        assert_eq!(MASK_PATHS.with_borrow(|paths| paths.len()), 1);
        placement.holes[0][0] += 1.;
        cutout_mask(&parent, &placement);
        placement.frame[2] += 1.;
        cutout_mask(&parent, &placement);
        placement.corner_radius += 1.;
        cutout_mask(&parent, &placement);
        assert_eq!(MASK_PATHS.with_borrow(|paths| paths.len()), 4);
        for _ in 0..20 {
            placement.frame[2] += 1.;
            cutout_mask(&parent, &placement);
        }
        assert_eq!(MASK_PATHS.with_borrow(|paths| paths.len()), SPARE_VIEWS);
    }

    #[test]
    fn opaque_holes_are_cut_out_of_a_glass_views_mask() {
        let glass = region(1, 3, 40., None);
        let left_half = Bounds {
            origin: point(ScaledPixels(40.), ScaledPixels(40.)),
            size: size(ScaledPixels(50.), ScaledPixels(60.)),
        };
        let layout = GlassLayout::new(&[glass], [], 2., [0., 0., 400., 300.], DARK).with_holes(
            &[(3, left_half), (9, left_half)],
            2.,
            [0., 0., 400., 300.],
        );
        let placement = layout.regions[0].2.clone();
        assert_eq!(placement.holes, vec![[0., 0., 25., 30.]]);

        let view: Retained<NSView> = unsafe {
            msg_send![
                msg_send![class!(NSView), alloc],
                initWithFrame: rect(placement.frame)
            ]
        };
        view.setWantsLayer(true);
        set_clip(&view, &placement);
        let layer = layer_of(&view).expect("a layer");
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("a mask");
        let path: *const CGPath = unsafe { msg_send![&*mask, path] };
        let shows = |x: f64, y: f64| unsafe {
            CGPath::contains_point(
                path.as_ref(),
                ptr::null(),
                objc2_core_foundation::CGPoint::new(x, y),
                false,
            )
        };
        assert!(
            !shows(12., 15.),
            "the glass is cut out under the opaque half"
        );
        assert!(shows(37., 15.), "the uncovered half keeps its glass");

        let clear = GlassLayout::new(&[glass], [], 2., [0., 0., 400., 300.], DARK);
        set_clip(&view, &clear.regions[0].2);
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        assert!(mask.is_none());
    }

    #[test]
    fn an_attached_pointer_and_panel_share_one_mask_above_and_below() {
        let frame = [0., 0., 400., 300.];
        let panel = region(1, 1, 20., None);
        for (above, radius) in [
            (false, panel.corner_radius),
            (true, panel.corner_radius),
            (false, ScaledPixels(0.)),
            (true, ScaledPixels(0.)),
        ] {
            let panel = LiquidGlassRegion {
                corner_radius: radius,
                ..panel
            };
            let mut pointer = region(2, 2, 50., None);
            pointer.corner_radius = ScaledPixels(0.);
            pointer.bounds.origin.y = ScaledPixels(if above { 20. } else { 100. });
            pointer.bounds.size = size(ScaledPixels(40.), ScaledPixels(20.));
            let base = if above { 1. } else { 0. };
            pointer.triangle = Some([[0., base], [0.5, 1. - base], [1., base]]);
            let layout = |pointer| {
                GlassLayout::new(&[panel, pointer], [], 2., frame, DARK).join_pointers(2.)
            };
            let joined = layout(pointer);
            assert_eq!(joined.regions.len(), 1);
            let (id, _, placement) = &joined.regions[0];
            assert_eq!(*id, panel.id);
            assert_eq!(
                placement.pointed_body,
                Some([0., if above { 0. } else { 10. }, 50., 30.])
            );
            let mask = triangle_mask(
                &*unsafe { new_layer() },
                placement,
                placement.triangle.unwrap(),
            );
            let layers: Retained<objc2_foundation::NSArray<AnyObject>> =
                unsafe { msg_send![&*mask, sublayers] };
            let shape = layers.firstObject().unwrap();
            let inside = |x, y| unsafe {
                let path: *const CGPath = msg_send![&*shape, path];
                CGPath::contains_point(
                    path.as_ref(),
                    ptr::null(),
                    objc2_core_foundation::CGPoint::new(x, y),
                    false,
                )
            };
            let y = if above { 30. } else { 10. };
            assert!(inside(25., y - 0.5) && inside(25., y + 0.5));
            assert!(inside(25., 20.));
            assert!(!inside(2., if above { 35. } else { 5. }));
            pointer.bounds.origin.y += ScaledPixels(0.5);
            assert_eq!(layout(pointer).regions.len(), 1);
            pointer.bounds.origin.y += ScaledPixels(2.);
            assert_eq!(layout(pointer).regions.len(), 2);
        }
    }

    #[test]
    fn a_triangular_glass_view_shows_its_glass_only_inside_the_triangle() {
        let mut caret = region(1, 3, 40., None);
        caret.triangle = Some([[0., 1.], [0.5, 0.], [1., 1.]]);
        let left_half = Bounds {
            origin: point(ScaledPixels(40.), ScaledPixels(40.)),
            size: size(ScaledPixels(50.), ScaledPixels(60.)),
        };
        let layout = GlassLayout::new(&[caret], [], 2., [0., 0., 400., 300.], DARK).with_holes(
            &[(3, left_half)],
            2.,
            [0., 0., 400., 300.],
        );
        let placement = layout.regions[0].2.clone();
        assert_eq!(
            placement.triangle,
            Some([[0., 0.], [25., 30.], [50., 0.]]),
            "the corners are flipped into the view's points"
        );

        let view: Retained<NSView> = unsafe {
            msg_send![
                msg_send![class!(NSView), alloc],
                initWithFrame: rect(placement.frame)
            ]
        };
        view.setWantsLayer(true);
        set_clip(&view, &placement);
        let layer = layer_of(&view).expect("a layer");
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("a triangular mask");
        let contains = |layer: &AnyObject, x: f64, y: f64| unsafe {
            let path: *const CGPath = msg_send![layer, path];
            CGPath::contains_point(
                path.as_ref(),
                ptr::null(),
                objc2_core_foundation::CGPoint::new(x, y),
                false,
            )
        };
        let sublayers: Retained<objc2_foundation::NSArray<AnyObject>> =
            unsafe { msg_send![&*mask, sublayers] };
        let shape = sublayers.firstObject().expect("the triangle");
        assert!(contains(&shape, 25., 5.), "glass near the wide edge");
        assert!(contains(&shape, 25., 28.), "glass near the tip");
        assert!(!contains(&shape, 3., 28.), "no glass beside the tip");
        assert!(!contains(&shape, 47., 28.), "no glass beside the tip");
        let cut: Option<Retained<AnyObject>> = unsafe { msg_send![&*shape, mask] };
        let cut = cut.expect("the opaque hole cuts the triangle too");
        assert!(!contains(&cut, 12., 5.), "no glass under the opaque half");
        assert!(contains(&cut, 37., 5.), "glass beside it");
    }

    fn mask_shows(placement: &GlassPlacement) -> impl Fn(f64, f64) -> bool {
        let view: Retained<NSView> = unsafe {
            msg_send![
                msg_send![class!(NSView), alloc],
                initWithFrame: rect(placement.frame)
            ]
        };
        view.setWantsLayer(true);
        set_clip(&view, placement);
        let layer = layer_of(&view).expect("a layer");
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("a mask");
        move |x, y| unsafe {
            let path: *const CGPath = msg_send![&*mask, path];
            CGPath::contains_point(
                path.as_ref(),
                ptr::null(),
                objc2_core_foundation::CGPoint::new(x, y),
                false,
            )
        }
    }

    fn scaled_rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        }
    }

    #[test]
    fn overlapping_holes_cut_their_exact_union_and_many_holes_all_cut() {
        let glass = region(1, 3, 40., None);
        let frame = [0., 0., 400., 300.];
        let l_shape = GlassLayout::new(&[glass], [], 2., frame, DARK).with_holes(
            &[
                (3, scaled_rect(40., 40., 40., 60.)),
                (3, scaled_rect(40., 40., 100., 20.)),
            ],
            2.,
            frame,
        );
        let shows = mask_shows(&l_shape.regions[0].2);
        assert!(!shows(10., 10.), "under the vertical bar");
        assert!(!shows(35., 25.), "under the top bar");
        assert!(
            shows(35., 10.),
            "the corner the L leaves open keeps its glass"
        );

        let strips = (0..5)
            .map(|index| (3, scaled_rect(40. + 20. * index as f32, 40., 8., 60.)))
            .collect::<Vec<_>>();
        let many = GlassLayout::new(&[glass], [], 2., frame, DARK).with_holes(&strips, 2., frame);
        let shows = mask_shows(&many.regions[0].2);
        for index in 0..5 {
            let x = 10. * index as f64;
            assert!(!shows(x + 2., 15.), "strip {index} is cut");
            assert!(
                shows(x + 7., 15.),
                "the gap after strip {index} keeps its glass"
            );
        }
    }

    #[test]
    fn a_glass_view_under_many_holes_cuts_each_and_keeps_every_gap() {
        let mut glass = region(1, 3, 40., None);
        glass.bounds.size.width = ScaledPixels(400.);
        glass.content_mask = glass.bounds;
        let frame = [0., 0., 400., 300.];
        let strips = (0..10)
            .map(|index| (3, scaled_rect(40. + 18. * index as f32, 40., 6., 60.)))
            .collect::<Vec<_>>();
        let many = GlassLayout::new(&[glass], [], 2., frame, DARK).with_holes(&strips, 2., frame);
        let shows = mask_shows(&many.regions[0].2);
        for index in 0..10 {
            let x = 9. * index as f64;
            assert!(!shows(x + 1.5, 15.), "strip {index} is cut");
            assert!(
                shows(x + 5., 15.),
                "the gap after strip {index} keeps its glass"
            );
        }
        assert!(shows(68., 15.) && shows(77., 15.));
    }

    #[test]
    fn glass_shape_and_material_changes_require_a_synchronized_frame() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let (host, gpui_view): (Retained<NSView>, Retained<NSView>) = unsafe {
            (
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
            )
        };
        host.addSubview(&gpui_view);
        let mut glass = GlassHost::default();
        let layout = |triangle| {
            let region = LiquidGlassRegion {
                triangle,
                ..region(1, 1, 0., None)
            };
            GlassLayout::new(&[region], [], 2., [0., 0., 400., 300.], DARK)
        };
        let up = Some([[0., 1.], [0.5, 0.], [1., 1.]]);
        let down = Some([[0., 0.], [0.5, 1.], [1., 0.]]);
        with_disabled_actions(|| glass.sync(&layout(up), &host, &gpui_view));
        assert!(!glass.changes_shown(&layout(up)));
        assert!(glass.changes_shown(&layout(down)));
        assert!(glass.changes_shown(&layout(None)));
        let changed = |region| {
            glass.changes_shown(&GlassLayout::new(
                &[region],
                [],
                2.,
                [0., 0., 400., 300.],
                DARK,
            ))
        };
        let initial = LiquidGlassRegion {
            triangle: up,
            ..region(1, 1, 0., None)
        };
        assert!(changed(LiquidGlassRegion {
            style: LiquidGlassStyle::InteractiveRegular,
            ..initial.clone()
        }));
        assert!(changed(LiquidGlassRegion {
            corner_radius: ScaledPixels(10.),
            ..initial.clone()
        }));
        assert!(changed(LiquidGlassRegion {
            tint: Some(gpui::rgb(0x555555)),
            ..initial.clone()
        }));
        assert!(!changed(LiquidGlassRegion {
            alpha: 0.7,
            ..initial
        }));
    }

    #[test]
    fn switching_the_pinned_side_changes_what_is_shown_for_glass_and_groups() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let (host, gpui_view): (Retained<NSView>, Retained<NSView>) = unsafe {
            (
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
            )
        };
        host.addSubview(&gpui_view);
        let layout = |regions: &[LiquidGlassRegion], side| {
            GlassLayout::new(regions, [], 2., [0., 0., 400., 300.], side)
        };
        let standalone = [region(1, 1, 0., None)];
        let grouped = [region(2, 2, 120., Some(9)), region(3, 3, 240., Some(9))];
        for regions in [&standalone[..], &grouped[..]] {
            let mut glass = GlassHost::default();
            with_disabled_actions(|| glass.sync(&layout(regions, DARK), &host, &gpui_view));
            assert!(!glass.changes_shown(&layout(regions, DARK)));
            assert!(glass.changes_shown(&layout(regions, BackdropAppearance::Light)));
            glass.remove();
        }
    }

    #[test]
    fn pooled_containers_reset_proximity_when_switching_to_batched_tiles() {
        if !glass_groups_available() {
            return;
        }
        let mut fixture = GlassFixture::new();
        for (style, expected) in [
            (LiquidGlassStyle::InteractiveRegular, 10.),
            (LiquidGlassStyle::InteractiveClear, 0.),
            (LiquidGlassStyle::Regular, 0.),
        ] {
            fixture.sync(&[
                LiquidGlassRegion {
                    style,
                    ..region(1, 1, 0., Some(7))
                },
                LiquidGlassRegion {
                    style,
                    ..region(2, 2, 108., Some(7))
                },
            ]);
            let group = &fixture.glass.groups.entries[0].view;
            let spacing: f64 = unsafe { msg_send![&*group.container, spacing] };
            assert_eq!(spacing, expected);
        }
        fixture.glass.remove();
    }

    #[test]
    fn pooled_glass_enables_interaction_only_for_controls() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let (host, gpui_view): (Retained<NSView>, Retained<NSView>) = unsafe {
            (
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
            )
        };
        host.addSubview(&gpui_view);
        let mut glass = GlassHost::default();
        for (style, expected, interactive) in [
            (LiquidGlassStyle::InteractiveClear, 1isize, true),
            (LiquidGlassStyle::Regular, 0, false),
            (LiquidGlassStyle::InteractiveRegular, 0, true),
            (LiquidGlassStyle::Clear, 1, false),
        ] {
            let tile = LiquidGlassRegion {
                style,
                ..region(1, 1, 0., None)
            };
            let layout = GlassLayout::new(&[tile], [], 2., [0., 0., 400., 300.], DARK);
            let units = with_disabled_actions(|| glass.sync(&layout, &host, &gpui_view));
            let view = &*units[0].1;
            if liquid_glass_available() {
                let actual: isize = unsafe { msg_send![view, style] };
                assert_eq!(actual, expected);
                let supported: bool =
                    unsafe { msg_send![view, respondsToSelector: sel!(effectIsInteractive)] };
                if supported {
                    let active: bool = unsafe { msg_send![view, effectIsInteractive] };
                    assert_eq!(active, interactive);
                }
            }
            assert!(view.hitTest(NSPoint::new(1., 1.)).is_none());
        }
        glass.remove();
    }

    #[test]
    fn native_glass_views_take_the_alpha_and_stay_real_glass() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let (host, gpui_view): (Retained<NSView>, Retained<NSView>) = unsafe {
            (
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
                msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
            )
        };
        host.addSubview(&gpui_view);
        let mut glass = GlassHost::default();
        let sync = |glass: &mut GlassHost, alpha: f32| {
            let regions = [
                LiquidGlassRegion {
                    alpha,
                    ..region(1, 1, 0., None)
                },
                LiquidGlassRegion {
                    alpha,
                    ..region(2, 2, 200., Some(9))
                },
                LiquidGlassRegion {
                    alpha,
                    ..region(3, 3, 400., Some(9))
                },
            ];
            let layout = GlassLayout::new(&regions, [], 2., [0., 0., 400., 300.], DARK);
            with_disabled_actions(|| glass.sync(&layout, &host, &gpui_view))
        };
        let real_glass = |view: &NSView| -> bool {
            let class = AnyClass::get(c"NSGlassEffectView").unwrap();
            unsafe { msg_send![view, isKindOfClass: class] }
        };
        let grouped = group_class().is_some();

        let units = sync(&mut glass, 1.);
        assert_eq!(units.len(), if grouped { 2 } else { 3 });
        assert!(units.iter().all(|(_, view)| view.alphaValue() == 1.));

        let layouts = glass.subtree_layouts;
        let units = sync(&mut glass, 0.5);
        assert_eq!(glass.subtree_layouts, layouts);
        let (_, single) = &units[0];
        assert_eq!(single.alphaValue(), 0.5);
        assert!(!single.isHidden());
        assert_eq!(real_glass(single), liquid_glass_available());
        assert_eq!(
            single.downcast_ref::<NSVisualEffectView>().is_some(),
            !liquid_glass_available()
        );
        if grouped {
            let (_, clip_view) = &units[1];
            let container = group_container(clip_view);
            assert_eq!(container.alphaValue(), 0.5);
            let slot = group_slot(clip_view);
            let members = slot.subviews();
            assert_eq!(members.len(), 2);
            for member in members.iter() {
                assert_eq!(member.alphaValue(), 1.);
                assert!(real_glass(&member));
            }
        } else {
            assert!(units.iter().all(|(_, view)| view.alphaValue() == 0.5));
        }

        let units = sync(&mut glass, 1.);
        assert_eq!(glass.subtree_layouts, layouts);
        if grouped {
            let (_, single) = &units[0];
            let (_, clip_view) = &units[1];
            assert_eq!(single.alphaValue(), 1.);
            assert_eq!(group_container(clip_view).alphaValue(), 1.);
        } else {
            assert!(units.iter().all(|(_, view)| view.alphaValue() == 1.));
        }
        assert!(units.iter().all(|(_, view)| !view.isHidden()));
        glass.remove();
    }

    struct GlassFixture {
        host: Retained<NSView>,
        gpui_view: Retained<NSView>,
        glass: GlassHost,
    }

    impl GlassFixture {
        fn new() -> Self {
            let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
            let (host, gpui_view): (Retained<NSView>, Retained<NSView>) = unsafe {
                (
                    msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
                    msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame],
                )
            };
            host.addSubview(&gpui_view);
            NATIVE_CALLS.take();
            Self {
                host,
                gpui_view,
                glass: GlassHost::default(),
            }
        }

        fn sync(&mut self, regions: &[LiquidGlassRegion]) -> Vec<&'static str> {
            let layout = GlassLayout::new(regions, [], 2., [0., 0., 400., 300.], DARK);
            with_disabled_actions(|| self.glass.sync(&layout, &self.host, &self.gpui_view));
            NATIVE_CALLS.take()
        }

        fn placed(&self) -> Vec<(*const NSView, Option<*const NSView>, usize)> {
            self.glass
                .owned_views()
                .map(|view| {
                    let parent = unsafe { view.superview() };
                    let index = parent
                        .as_ref()
                        .and_then(|parent| {
                            parent.subviews().iter().position(|subview| {
                                Retained::as_ptr(&subview) == Retained::as_ptr(view)
                            })
                        })
                        .unwrap_or(usize::MAX);
                    (
                        Retained::as_ptr(view),
                        parent.as_ref().map(Retained::as_ptr),
                        index,
                    )
                })
                .collect()
        }

        fn below_gpui_view(&self, view: &NSView) -> bool {
            let subviews = self.host.subviews();
            let position = |target: &NSView| {
                subviews
                    .iter()
                    .position(|subview| ptr::eq(&*subview, target))
            };
            position(view) < position(&self.gpui_view)
        }
    }

    fn count(calls: &[&str], call: &str) -> usize {
        calls.iter().filter(|recorded| **recorded == call).count()
    }

    #[test]
    fn glass_on_a_painted_card_is_backed_by_the_card_beyond_its_rim() {
        let card = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(600.), ScaledPixels(300.)),
        };
        let card_fill = gpui::hsla(0., 0., 0.17, 1.);
        let frame = [0., 0., 400., 300.];
        let mut scene = gpui::Scene::default();
        scene.insert_primitive(gpui::Quad {
            bounds: card,
            content_mask: gpui::ContentMask { bounds: card },
            background: card_fill.into(),
            ..gpui::Quad::default()
        });
        scene.insert_liquid_glass(region(1, 0, 200., None));
        scene.insert_liquid_glass(region(2, 0, 4., None));
        scene.insert_liquid_glass(region(3, 0, 700., None));
        scene.finish();
        let underlay = super::super::underlay::Underlay::over_window(&scene, 1.);
        let layout = GlassLayout::new(&scene.liquid_glass_regions, [], 2., frame, DARK)
            .with_backings(
                &underlay.glass_backings(&scene.liquid_glass_regions),
                2.,
                frame,
            );
        let backing = |id: u64| {
            layout
                .regions
                .iter()
                .find(|(region, ..)| *region == id)
                .and_then(|(_, _, placement)| placement.backing)
        };
        let inside = backing(1).expect("glass on the card is backed");
        assert_eq!(inside.frame, [-6., -6., 62., 42.]);
        let expected = Rgba::from(card_fill);
        assert!((inside.color.r - expected.r).abs() < 1e-4);
        assert_eq!(inside.color.a, 1.);
        let edge = backing(2).expect("glass at the card's edge is backed");
        assert_eq!(
            edge.frame,
            [-2., -6., 58., 42.],
            "the backing stops at the card"
        );
        assert_eq!(backing(3), None, "glass off the card samples what is there");

        if !liquid_glass_available() {
            return;
        }
        let mut fixture = GlassFixture::new();
        let backed_layer = |fixture: &GlassFixture| {
            fixture
                .glass
                .owned_views()
                .find(|view| view.frame() == rect([100., 250., 50., 30.]))
                .and_then(|view| {
                    let layer = layer_of(view)?;
                    let sublayers: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
                        unsafe { msg_send![&*layer, sublayers] };
                    let first = sublayers?.firstObject()?;
                    let name: Option<Retained<NSString>> = unsafe { msg_send![&*first, name] };
                    name.is_some_and(|name| name.to_string() == BACKING_LAYER)
                        .then_some(first)
                })
        };
        with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });
        let under = backed_layer(&fixture).expect("the backing is the glass view's bottom layer");
        let under_frame: NSRect = unsafe { msg_send![&*under, frame] };
        assert_eq!(under_frame, rect([-6., -6., 62., 42.]));
        let color: *const CGColor = unsafe { msg_send![&*under, backgroundColor] };
        assert!(!color.is_null());

        let bare = GlassLayout::new(&scene.liquid_glass_regions, [], 2., frame, DARK);
        with_disabled_actions(|| fixture.glass.sync(&bare, &fixture.host, &fixture.gpui_view));
        assert!(
            backed_layer(&fixture).is_none(),
            "an unbacked view drops it"
        );
        fixture.glass.remove();
    }

    #[test]
    fn glass_tracks_the_metal_top_edge_before_the_next_layout() {
        let mut fixture = GlassFixture::new();
        fixture
            .gpui_view
            .setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
        fixture.sync(&[region(1, 1, 0., None), region(2, 2, 120., Some(9))]);
        let roots = fixture
            .host
            .subviews()
            .iter()
            .filter(|view| !std::ptr::eq(&**view, &*fixture.gpui_view))
            .map(|view| (view.clone(), view.frame()))
            .collect::<Vec<_>>();
        assert_eq!(roots.len(), 2);
        for height in [432., 300.] {
            fixture.host.setFrameSize(NSSize::new(400., height));
            assert_eq!(fixture.gpui_view.frame().size.height, height);
            for (view, initial) in &roots {
                let mut expected = *initial;
                expected.origin.y += height - 300.;
                assert_eq!(view.frame(), expected);
            }
        }
        fixture.glass.remove();
    }

    #[test]
    fn reshowing_a_hidden_glass_view_only_unhides_it() {
        let mut fixture = GlassFixture::new();
        let regions = [region(1, 1, 0., None)];
        fixture.sync(&regions);
        let placed = fixture.placed();

        assert_eq!(fixture.sync(&[]), ["hide"]);
        assert_eq!(fixture.sync(&regions), ["show"]);
        assert_eq!(fixture.placed(), placed);
        fixture.glass.remove();
    }

    #[test]
    fn a_profile_switch_and_back_reparents_nothing() {
        let mut fixture = GlassFixture::new();
        let grouped = group_class().is_some();
        let profile = [
            region(1, 1, 0., None),
            region(2, 2, 120., Some(9)),
            region(3, 3, 240., Some(9)),
            region(4, 4, 600., None),
        ];
        let other = [region(1, 1, 0., None)];
        fixture.sync(&profile);
        let placed = fixture.placed();

        let switched = fixture.sync(&other);
        assert_eq!(count(&switched, "hide"), 3);
        assert_eq!(count(&switched, "group hide"), usize::from(grouped));

        let back = fixture.sync(&profile);
        assert_eq!(count(&back, "add"), 0, "{back:?}");
        assert_eq!(count(&back, "group add"), 0, "{back:?}");
        let mut expected = vec!["show"; 3];
        if grouped {
            expected.insert(0, "group show");
        }
        assert_eq!(back, expected);
        assert_eq!(fixture.placed(), placed);

        fixture.sync(&other);
        let moved = [
            region(1, 1, 0., None),
            region(3, 2, 240., Some(9)),
            region(2, 3, 120., Some(9)),
            LiquidGlassRegion {
                alpha: 0.5,
                ..region(4, 4, 650., None)
            },
        ];
        let calls = fixture.sync(&moved);
        assert_eq!(count(&calls, "add"), 0, "{calls:?}");
        assert_eq!(count(&calls, "frame"), 1, "{calls:?}");
        assert_eq!(count(&calls, "alpha"), 1, "{calls:?}");
        let units = with_disabled_actions(|| {
            fixture.glass.sync(
                &GlassLayout::new(&moved, [], 2., [0., 0., 400., 300.], DARK),
                &fixture.host,
                &fixture.gpui_view,
            )
        });
        assert!(NATIVE_CALLS.take().is_empty());
        assert!(units.iter().all(|(_, unit)| !unit.isHidden()));
        assert!(units.iter().all(|(_, unit)| fixture.below_gpui_view(unit)));
        if grouped {
            let (_, clip_view) = &units[1];
            let slot = group_slot(clip_view);
            let members = slot
                .subviews()
                .iter()
                .map(|member| member.frame().origin.x)
                .collect::<Vec<_>>();
            assert_eq!(members, [60., 0.]);
        }
        fixture.glass.remove();
    }

    #[test]
    fn a_reused_view_moves_to_its_new_group_and_keeps_the_slot_order() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        fixture.sync(&[region(1, 1, 0., Some(9)), region(2, 2, 200., None)]);
        fixture.sync(&[]);

        let calls = fixture.sync(&[region(1, 1, 0., Some(9)), region(2, 2, 200., Some(9))]);
        assert_eq!(count(&calls, "add"), 1, "{calls:?}");
        let units = with_disabled_actions(|| {
            fixture.glass.sync(
                &GlassLayout::new(
                    &[region(1, 1, 0., Some(9)), region(2, 2, 200., Some(9))],
                    [],
                    2.,
                    [0., 0., 400., 300.],
                    DARK,
                ),
                &fixture.host,
                &fixture.gpui_view,
            )
        });
        assert_eq!(units.len(), 1);
        let (_, clip_view) = &units[0];
        assert!(fixture.below_gpui_view(clip_view));
        let slot = group_slot(clip_view);
        let members = slot.subviews();
        assert_eq!(members.len(), 2);
        assert!(members.iter().all(|member| !member.isHidden()));
        assert_eq!(
            members
                .iter()
                .map(|member| member.frame().origin.x)
                .collect::<Vec<_>>(),
            [0., 100.]
        );
        fixture.glass.remove();
    }

    #[test]
    fn a_restored_member_follows_its_group_to_a_reassigned_container() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let first = region(1, 1, 0., Some(9));
        let second = region(2, 2, 200., Some(7));
        fixture.sync(&[first, region(2, 2, 200., None)]);
        fixture.sync(&[second]);

        let calls = fixture.sync(&[first, second]);
        assert_eq!(count(&calls, "add"), 1, "{calls:?}");
        let layout = GlassLayout::new(&[first, second], [], 2., [0., 0., 400., 300.], DARK);
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });
        assert!(NATIVE_CALLS.take().is_empty());
        let members = units
            .iter()
            .map(|(_, clip_view)| {
                let container = group_container(clip_view);
                let origin_x = clip_view.frame().origin.x + container.frame().origin.x;
                let slot = group_slot(clip_view);
                slot.subviews()
                    .iter()
                    .filter(|member| !member.isHidden())
                    .map(|member| origin_x + member.frame().origin.x)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(members, [vec![0.], vec![100.]]);
        fixture.glass.remove();
    }

    #[test]
    fn a_member_restored_into_the_same_container_is_not_reparented() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let regions = [region(1, 1, 0., Some(9)), region(2, 2, 200., Some(9))];
        fixture.sync(&regions);
        let placed = fixture.placed();
        fixture.sync(&regions[..1]);

        let calls = fixture.sync(&regions);
        assert_eq!(count(&calls, "add"), 0, "{calls:?}");
        assert_eq!(count(&calls, "show"), 1, "{calls:?}");
        assert_eq!(fixture.placed(), placed);
        fixture.glass.remove();
    }

    #[test]
    fn translating_a_glass_group_moves_only_the_container_and_keeps_full_member_size_under_narrow_clip()
     {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let tile = |x: f32, mask: Bounds<ScaledPixels>| {
            let mut r = region(1, 1, x, Some(9));
            r.bounds.size.width = ScaledPixels(400.);
            r.content_mask = mask;
            r
        };
        let wide_mask = scaled_rect(0., 0., 500., 600.);
        let narrow_mask = scaled_rect(0., 0., 240., 600.);
        fixture.sync(&[tile(20., wide_mask)]);
        NATIVE_CALLS.take();

        let calls = fixture.sync(&[tile(-100., wide_mask)]);
        assert_eq!(calls, ["group container"], "{calls:?}");

        let calls = fixture.sync(&[tile(-140., narrow_mask)]);
        assert_eq!(count(&calls, "add"), 0, "{calls:?}");
        assert_eq!(count(&calls, "frame"), 0, "{calls:?}");
        assert_eq!(count(&calls, "style"), 0, "{calls:?}");
        assert_eq!(count(&calls, "group add"), 0, "{calls:?}");
        let layout = GlassLayout::new(
            &[tile(-140., narrow_mask)],
            [],
            2.,
            [0., 0., 400., 300.],
            DARK,
        );
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });
        let (_, clip_view) = &units[0];
        assert_eq!(clip_view.frame().size.width, 120.);
        let container = group_container(clip_view);
        assert_eq!(container.frame().origin.x, -70.);
        assert_eq!(container.frame().size.width, 200.);
        fixture.glass.remove();
    }

    fn first_container_x(glass: &GlassHost) -> f64 {
        glass
            .groups
            .views()
            .next()
            .unwrap()
            .container
            .frame()
            .origin
            .x
    }

    #[test]
    fn a_translated_glass_group_moves_its_container_without_a_layout_pass() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let tiles = |x: f32| [region(1, 1, x, Some(9)), region(2, 2, x + 120., Some(9))];
        fixture.sync(&tiles(20.));
        let layouts = fixture.glass.subtree_layouts;
        assert_eq!(first_container_x(&fixture.glass), 10.);

        let calls = fixture.sync(&tiles(-30.));
        assert_eq!(calls, ["group container"], "{calls:?}");
        assert_eq!(fixture.glass.subtree_layouts, layouts);
        assert_eq!(first_container_x(&fixture.glass), -15.);

        let mut wider = tiles(-30.);
        wider[1].bounds.size.width = ScaledPixels(140.);
        fixture.sync(&wider);
        assert!(fixture.glass.subtree_layouts > layouts);
        fixture.glass.remove();
    }

    #[test]
    fn a_translated_standalone_glass_view_moves_without_a_layout_pass() {
        let mut fixture = GlassFixture::new();
        fixture.sync(&[region(5, 1, 20., None)]);
        let layouts = fixture.glass.subtree_layouts;
        let calls = fixture.sync(&[region(5, 1, 60., None)]);
        assert_eq!(calls, ["frame"], "{calls:?}");
        assert_eq!(fixture.glass.subtree_layouts, layouts);
        let view = fixture.glass.owned_views().next().unwrap().clone();
        assert_eq!(view.frame().origin.x, 30.);
        assert_eq!(view.frame().size.width, 50.);
        fixture.glass.remove();
    }

    #[test]
    fn translating_while_fading_reuses_glass_without_relayout() {
        let mut fixture = GlassFixture::new();
        let tiles = |x, alpha| {
            [
                region(1, 1, x, None),
                region(2, 2, x + 120., Some(9)),
                region(3, 3, x + 240., Some(9)),
            ]
            .map(|tile| LiquidGlassRegion { alpha, ..tile })
        };
        fixture.sync(&tiles(20., 1.));
        let layouts = fixture.glass.subtree_layouts;
        let placed = fixture.placed();
        for (x, alpha) in [(30., 0.75), (40., 0.5), (50., 0.25)] {
            fixture.sync(&tiles(x, alpha));
            assert_eq!(fixture.placed(), placed);
            assert_eq!(fixture.glass.subtree_layouts, layouts);
            let single = fixture.glass.views.views().next().unwrap();
            assert_eq!(single.frame().origin.x, f64::from(x) / 2.);
            assert_eq!(single.alphaValue(), f64::from(alpha));
            if group_class().is_some() {
                let group = fixture.glass.groups.views().next().unwrap();
                assert_eq!(group.container.frame().origin.x, f64::from(x + 120.) / 2.);
                assert_eq!(group.container.alphaValue(), f64::from(alpha));
            }
        }
        fixture.glass.remove();
    }

    #[test]
    fn moving_a_standalone_clip_updates_its_layer_without_relaying_out_glass() {
        let mut fixture = GlassFixture::new();
        let tile = region(5, 1, 20., None);
        fixture.sync(&[tile]);
        let layouts = fixture.glass.subtree_layouts;
        let view = fixture.glass.owned_views().next().unwrap().clone();
        let layer = layer_of(&view).unwrap();
        for width in [90., 32., 120.] {
            let clip = scaled_rect(0., 0., width, 600.);
            assert_eq!(fixture.sync(&[masked(tile, clip)]), ["clip"]);
            let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
            if width < 120. {
                let frame: NSRect = unsafe { msg_send![&*mask.unwrap(), frame] };
                assert_eq!(frame.size.width, (f64::from(width) - 20.) / 2.);
            } else {
                assert!(mask.is_none());
            }
            assert_eq!(fixture.glass.subtree_layouts, layouts);
        }
        fixture.glass.remove();
    }

    #[test]
    fn a_group_member_sliding_past_the_clip_keeps_its_place_in_the_group() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let clip = scaled_rect(0., 0., 240., 600.);
        let tiles = |x: f32| {
            [
                masked(region(1, 1, x, Some(9)), clip),
                masked(region(2, 2, x + 120., Some(9)), clip),
            ]
        };
        fixture.sync(&tiles(20.));
        let placed = fixture.placed();
        let layouts = fixture.glass.subtree_layouts;

        let calls = fixture.sync(&tiles(-110.));
        assert_eq!(calls, ["group container"], "{calls:?}");
        assert_eq!(fixture.placed(), placed);
        assert_eq!(fixture.glass.subtree_layouts, layouts);
        assert!(fixture.glass.owned_views().all(|view| !view.isHidden()));

        let calls = fixture.sync(&tiles(-400.));
        assert_eq!(count(&calls, "hide"), 2, "{calls:?}");
        assert_eq!(count(&calls, "group hide"), 1, "{calls:?}");
        fixture.glass.remove();
    }

    #[test]
    fn group_ops_replaces_when_host_changes_with_identical_placement() {
        let mut fixture = GlassFixture::new();
        if group_class().is_none() {
            return;
        }
        let tile = region(1, 1, 20., Some(9));
        let layout = GlassLayout::new(&[tile], [], 2., [0., 0., 400., 300.], DARK);
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });
        assert_eq!(units.len(), 1);
        assert!(is_below(&fixture.host, &units[0].1, &fixture.gpui_view));

        let new_host: Retained<NSView> = unsafe {
            msg_send![msg_send![class!(NSView), alloc], initWithFrame: rect([0., 0., 400., 300.])]
        };
        let new_gpui: Retained<NSView> = unsafe {
            msg_send![msg_send![class!(NSView), alloc], initWithFrame: rect([0., 0., 400., 300.])]
        };
        new_host.addSubview(&new_gpui);
        let units = with_disabled_actions(|| fixture.glass.sync(&layout, &new_host, &new_gpui));
        assert!(is_below(&new_host, &units[0].1, &new_gpui));
        fixture.glass.remove();
    }

    #[test]
    fn simultaneous_partitions_of_one_group_keep_distinct_containers() {
        let mask_a = scaled_rect(0., 0., 200., 600.);
        let mask_b = scaled_rect(220., 0., 200., 600.);
        let mut tile_a = region(1, 1, 20., Some(9));
        tile_a.content_mask = mask_a;
        let mut tile_b = region(2, 2, 240., Some(9));
        tile_b.content_mask = mask_b;
        let layout =
            GlassLayout::with_groups(&[tile_a, tile_b], [], 2., [0., 0., 400., 300.], DARK, true);
        assert_eq!(layout.groups.len(), 2);
        assert!(!layout.groups[0].0.same_view(&layout.groups[1].0));
    }

    #[test]
    fn occluder_advancing_one_group_does_not_split_sibling_partition() {
        let mask_a = scaled_rect(0., 0., 200., 600.);
        let mask_b = scaled_rect(220., 0., 200., 600.);
        let mut a1 = region(1, 1, 20., Some(9));
        a1.content_mask = mask_a;
        let mut b1 = region(2, 2, 240., Some(9));
        b1.content_mask = mask_b;
        let mut b2 = region(3, 4, 260., Some(9));
        b2.content_mask = mask_b;
        let occluder_on_a = (3, scaled_rect(20., 40., 100., 60.));
        let layout = GlassLayout::with_groups(
            &[a1, b1, b2],
            [occluder_on_a],
            2.,
            [0., 0., 400., 300.],
            DARK,
            true,
        );
        assert_eq!(layout.groups.len(), 2);
        assert_eq!(layout.regions[1].2.group, layout.regions[2].2.group);
    }

    #[test]
    fn pinned_side_resolves_explicit_and_inherited_appearances() {
        let dark_window = || BackdropAppearance::Dark;
        let light_window = || BackdropAppearance::Light;
        assert_eq!(
            pinned_side(Some(BackdropAppearance::Light), dark_window),
            BackdropAppearance::Light
        );
        assert_eq!(
            pinned_side(Some(BackdropAppearance::Dark), light_window),
            BackdropAppearance::Dark
        );
        assert_eq!(
            pinned_side(Some(BackdropAppearance::System), dark_window),
            BackdropAppearance::Dark
        );
        assert_eq!(
            pinned_side(Some(BackdropAppearance::System), light_window),
            BackdropAppearance::Light
        );
        assert_eq!(pinned_side(None, dark_window), BackdropAppearance::Dark);
        assert_eq!(pinned_side(None, light_window), BackdropAppearance::Light);
    }

    #[test]
    fn window_side_matches_aqua_and_dark_aqua() {
        let fixture = GlassFixture::new();
        let aqua = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameAqua) };
        let dark_aqua = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) };

        fixture.host.setAppearance(aqua.as_deref());
        assert_eq!(window_side(&fixture.host), BackdropAppearance::Light);

        fixture.host.setAppearance(dark_aqua.as_deref());
        assert_eq!(window_side(&fixture.host), BackdropAppearance::Dark);
    }

    #[test]
    fn every_glass_view_starts_with_adaptive_appearance_off() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(80., 40.));
        for class in [Some(glass_class()), system_glass_class()]
            .into_iter()
            .flatten()
        {
            assert_adaptive_appearance_off(&new_glass_view(class, frame));
        }
        let mut fixture = GlassFixture::new();
        fixture.sync(&[region(1, 1, 0., None), region(2, 2, 120., None)]);
        let views = fixture.glass.owned_views().cloned().collect::<Vec<_>>();
        assert!(!views.is_empty());
        for view in &views {
            assert_adaptive_appearance_off(view);
        }
        fixture.glass.remove();
    }

    #[test]
    fn glass_and_groups_pin_appearance_before_attachment_and_sizing() {
        let mut fixture = GlassFixture::new();
        let regions = [region(1, 1, 0., Some(9)), region(2, 2, 120., Some(9))];
        let layout = GlassLayout::with_groups(&regions, [], 2., [0., 0., 400., 300.], DARK, true);
        with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });
        let calls = NATIVE_CALLS.take();
        let index = |call| calls.iter().position(|&entry| entry == call).unwrap();
        assert!(index("appearance") < index("add"), "{calls:?}");
        assert!(index("appearance") < index("frame"), "{calls:?}");
        assert!(index("group appearance") < index("group add"), "{calls:?}");
        assert!(
            index("group appearance") < index("group frame"),
            "{calls:?}"
        );
        fixture.glass.remove();
    }

    #[test]
    fn placed_glass_and_group_containers_keep_explicit_appearance_when_superview_changes() {
        let mut fixture = GlassFixture::new();
        let aqua = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameAqua) };
        let dark_aqua = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) };
        fixture.host.setAppearance(dark_aqua.as_deref());

        let side = pinned_side(None, || window_side(&fixture.host));
        assert_eq!(side, BackdropAppearance::Dark);
        let regions = [
            region(1, 1, 0., None),
            region(2, 2, 120., Some(9)),
            region(3, 3, 240., Some(9)),
        ];
        let layout = GlassLayout::new(&regions, [], 2., [0., 0., 400., 300.], side);
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });

        fixture.host.setAppearance(aqua.as_deref());
        assert!(fixture.glass.owned_views().next().is_some());
        assert_pinned(&units, BackdropAppearance::Dark);

        let light_layout = GlassLayout::new(
            &regions,
            [],
            2.,
            [0., 0., 400., 300.],
            BackdropAppearance::Light,
        );
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&light_layout, &fixture.host, &fixture.gpui_view)
        });
        fixture.host.setAppearance(dark_aqua.as_deref());
        assert_pinned(&units, BackdropAppearance::Light);
        fixture.glass.remove();
    }

    #[test]
    fn system_appearance_in_glass_layout_still_pins_non_nil_appearance() {
        let mut fixture = GlassFixture::new();
        let aqua = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameAqua) };
        let dark_aqua = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) };
        fixture.host.setAppearance(dark_aqua.as_deref());

        let regions = [region(1, 1, 0., None), region(2, 2, 120., Some(9))];
        let layout = GlassLayout::new(
            &regions,
            [],
            2.,
            [0., 0., 400., 300.],
            BackdropAppearance::System,
        );
        let units = with_disabled_actions(|| {
            fixture
                .glass
                .sync(&layout, &fixture.host, &fixture.gpui_view)
        });

        fixture.host.setAppearance(aqua.as_deref());
        assert_pinned(&units, BackdropAppearance::Dark);
        fixture.glass.remove();
    }
}
