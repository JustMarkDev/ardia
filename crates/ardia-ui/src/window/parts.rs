use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Context, Element, ElementId, Entity, EntityId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Render, SharedString, Size, StyleRefinement,
    Styled, Window, canvas, div, prelude::*,
};

use crate::window::chrome::Chrome;
use crate::window::panes::ChromeProps;

pub type Build = Box<dyn Fn(&Chrome) -> AnyElement>;
pub type ReuseHook = Rc<dyn Fn(&mut Window, &mut App)>;

const KEEP_RENDERS: u64 = 240;

struct Building {
    parts: Rc<PaneParts>,
    props: Rc<ChromeProps>,
    stamp: u64,
}

struct Slot {
    entity: Entity<Part>,
    used: u64,
    _stir_watch: gpui::Subscription,
}

#[derive(Default)]
pub(super) struct PaneParts {
    slots: RefCell<HashMap<SharedString, Slot>>,
    active: Cell<Option<Instant>>,
    live: Cell<bool>,
    pub(super) stirred: Cell<bool>,
}

thread_local! {
    static BUILDING: RefCell<Option<Building>> = const { RefCell::new(None) };
    static INLINE: Cell<bool> = const { Cell::new(false) };
    static DRAWING_PART: Cell<Option<EntityId>> = const { Cell::new(None) };
    static INLINE_PART: Cell<bool> = const { Cell::new(false) };
    static UNDER_MOVING_CLIP: Cell<bool> = const { Cell::new(false) };
    static HOOKS: RefCell<Vec<ReuseHook>> = const { RefCell::new(Vec::new()) };
    static COLLECTING: Cell<usize> = const { Cell::new(0) };
    static PART_STACK: RefCell<Vec<EntityId>> = const { RefCell::new(Vec::new()) };
    static HOLED_PARTS: RefCell<std::collections::HashSet<EntityId>> =
        RefCell::new(std::collections::HashSet::new());
}

const ACTIVE_FOR: Duration = Duration::from_millis(1000);

impl PaneParts {
    #[cfg(test)]
    pub(super) fn renders(&self, cx: &App) -> u64 {
        self.slots
            .borrow()
            .values()
            .map(|slot| slot.entity.read(cx).renders)
            .sum()
    }

    pub(super) fn note_activity(&self) {
        self.active.set(Some(crate::sidebar::motion_clock::now()));
    }

    pub(super) fn set_live(&self, live: bool) -> bool {
        let live = live
            && self
                .active
                .get()
                .is_some_and(|at| crate::sidebar::motion_clock::since(at) < ACTIVE_FOR);
        self.live.set(live);
        live
    }

    fn prune(&self, stamp: u64) {
        let mut removed_parts = Vec::new();
        self.slots.borrow_mut().retain(|_, slot| {
            let keep = slot.used + KEEP_RENDERS >= stamp;
            if !keep {
                removed_parts.push(slot.entity.entity_id());
            }
            keep
        });
        forget_holes(removed_parts);
    }

    pub(super) fn invalidate(&self, cx: &mut App) {
        for slot in self.slots.borrow().values() {
            cx.notify(slot.entity.entity_id());
        }
    }
}

impl Drop for PaneParts {
    fn drop(&mut self) {
        let removed_parts = self
            .slots
            .get_mut()
            .values()
            .map(|slot| slot.entity.entity_id())
            .collect();
        forget_holes(removed_parts);
    }
}

fn forget_holes(parts: Vec<EntityId>) {
    if parts.is_empty() {
        return;
    }
    let _ = HOLED_PARTS.try_with(|holed| {
        let mut holed = holed.borrow_mut();
        for part in parts {
            holed.remove(&part);
        }
    });
}

pub fn note_building_activity() {
    BUILDING.with_borrow(|building| {
        if let Some(building) = building {
            building.parts.note_activity();
        }
    });
}

pub(super) fn building_in<R>(
    parts: &Rc<PaneParts>,
    props: &Rc<ChromeProps>,
    stamp: u64,
    f: impl FnOnce() -> R,
) -> R {
    if stamp.is_multiple_of(KEEP_RENDERS) {
        parts.prune(stamp);
    }
    let previous = BUILDING.with(|cell| {
        cell.replace(Some(Building {
            parts: Rc::clone(parts),
            props: Rc::clone(props),
            stamp,
        }))
    });
    let result = f();
    BUILDING.with(|cell| *cell.borrow_mut() = previous);
    result
}

pub fn inline_while<R>(inline: bool, f: impl FnOnce() -> R) -> R {
    let previous = INLINE.with(|cell| cell.replace(inline || cell.get()));
    let result = f();
    INLINE.with(|cell| cell.set(previous));
    result
}

fn in_inline_part<R>(f: impl FnOnce() -> R) -> R {
    let previous = INLINE_PART.with(|cell| cell.replace(true));
    let result = f();
    INLINE_PART.with(|cell| cell.set(previous));
    result
}

fn in_part<R>(part: EntityId, f: impl FnOnce() -> R) -> R {
    let previous = DRAWING_PART.with(|cell| cell.replace(Some(part)));
    PART_STACK.with_borrow_mut(|stack| stack.push(part));
    let result = f();
    PART_STACK.with_borrow_mut(|stack| stack.pop());
    DRAWING_PART.with(|cell| cell.set(previous));
    result
}

pub fn enclosing_parts() -> Vec<EntityId> {
    PART_STACK.with_borrow(Clone::clone)
}

pub fn note_hole_in(parts: &[EntityId]) {
    HOLED_PARTS.with_borrow_mut(|holed| holed.extend(parts.iter().copied()));
}

pub(crate) fn reuse_size(
    part: EntityId,
    size: Option<gpui::Size<gpui::Pixels>>,
    reshaped: bool,
    live: bool,
    was_live: bool,
) -> Option<gpui::Size<gpui::Pixels>> {
    let holed = take_holed_part(part);
    size.filter(|_| reuses_cache(reshaped, live, was_live, holed))
}

pub(crate) fn reuses_cache(reshaped: bool, live: bool, was_live: bool, holed: bool) -> bool {
    !reshaped && !live && !was_live && !holed
}

fn take_holed_part(part: EntityId) -> bool {
    HOLED_PARTS.with_borrow_mut(|holed| holed.remove(&part))
}

pub fn paint_under_moving_clip<R>(paint: impl FnOnce() -> R) -> R {
    let previous = UNDER_MOVING_CLIP.with(|cell| cell.replace(true));
    let result = paint();
    UNDER_MOVING_CLIP.with(|cell| cell.set(previous));
    result
}

pub fn drawing_part() -> Option<EntityId> {
    DRAWING_PART.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn collecting_reuse_hooks(collect: impl FnOnce()) -> Vec<ReuseHook> {
    let mark = HOOKS.with(|hooks| hooks.borrow().len());
    COLLECTING.with(|depth| depth.set(depth.get() + 1));
    collect();
    COLLECTING.with(|depth| depth.set(depth.get() - 1));
    HOOKS.with(|hooks| hooks.borrow_mut().drain(mark..).collect())
}

pub fn on_reuse(hook: impl FnOnce() -> ReuseHook) {
    if COLLECTING.with(Cell::get) > 0 {
        let hook = hook();
        HOOKS.with(|hooks| hooks.borrow_mut().push(hook));
    }
}

pub(crate) fn sidebar_part(
    c: &Chrome,
    key: impl Into<SharedString>,
    deps: u64,
    live: bool,
    build: impl Fn(&Chrome) -> AnyElement + 'static,
) -> AnyElement {
    part_keyed_by(c, key, deps, false, live, build)
}

pub(crate) fn tab_keyed_part(
    c: &Chrome,
    key: impl Into<SharedString>,
    tab_deps: u64,
    live: bool,
    build: impl Fn(&Chrome) -> AnyElement + 'static,
) -> AnyElement {
    part_keyed_by(c, key, tab_deps, true, live, build)
}

pub(crate) fn tab_deps<'a>(
    tabs: impl IntoIterator<Item = &'a std::sync::Arc<ardia_state::tabs::Tab>>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for tab in tabs {
        std::sync::Arc::as_ptr(tab).hash(&mut hasher);
    }
    hasher.finish()
}

fn part_keyed_by(
    c: &Chrome,
    key: impl Into<SharedString>,
    deps: u64,
    tab_keyed: bool,
    live: bool,
    build: impl Fn(&Chrome) -> AnyElement + 'static,
) -> AnyElement {
    if INLINE_PART.with(Cell::get) || drawing_part().is_some() {
        return build(c);
    }
    let inline = INLINE.with(Cell::get);
    let target = BUILDING.with(|cell| {
        cell.borrow().as_ref().and_then(|b| {
            let built = b.props.chrome();
            let same_chrome = Rc::ptr_eq(c.sections, built.sections)
                && std::sync::Arc::ptr_eq(c.state, built.state)
                && std::sync::Arc::ptr_eq(c.window, built.window);
            same_chrome.then(|| (Rc::clone(&b.parts), Rc::clone(&b.props), b.stamp))
        })
    });
    let Some((parts, props, stamp)) = target else {
        return build(c);
    };
    PartElement {
        key: key.into(),
        parts,
        props,
        stamp,
        deps,
        tab_keyed,
        live,
        inline,
        build: Some(Box::new(build)),
        child: None,
    }
    .into_any_element()
}

pub struct Part {
    parts: Weak<PaneParts>,
    props: Option<Rc<ChromeProps>>,
    deps: u64,
    build: Option<Build>,
    renders: u64,
    size: Option<Size<Pixels>>,
    content: Rc<Cell<Option<Size<Pixels>>>>,
    hooks: Vec<ReuseHook>,
    live: bool,
}

impl Part {
    fn new(parts: Weak<PaneParts>) -> Self {
        Part {
            parts,
            props: None,
            deps: 0,
            build: None,
            renders: 0,
            size: None,
            content: Rc::new(Cell::new(None)),
            hooks: Vec::new(),
            live: false,
        }
    }
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        if let Some(parts) = self.parts.upgrade().filter(|parts| parts.live.get()) {
            parts.note_activity();
        }
        let (Some(props), Some(build)) = (self.props.clone(), self.build.as_ref()) else {
            return div().into_any_element();
        };
        let content = Rc::clone(&self.content);
        div()
            .w_full()
            .flex()
            .flex_col()
            .relative()
            .child(in_part(cx.entity_id(), || {
                props.with_window(window, |chrome, _| build(&chrome.ink()))
            }))
            .child(
                canvas(
                    move |bounds, _, _| content.set(Some(bounds.size)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }
}

struct Placed {
    entity: Entity<Part>,
    element: AnyElement,
    renders: u64,
    cached: bool,
}

struct PartElement {
    key: SharedString,
    parts: Rc<PaneParts>,
    props: Rc<ChromeProps>,
    stamp: u64,
    deps: u64,
    tab_keyed: bool,
    live: bool,
    inline: bool,
    build: Option<Build>,
    child: Option<Placed>,
}

impl PartElement {
    fn entity(&self, cx: &mut App) -> Entity<Part> {
        if let Some(slot) = self.parts.slots.borrow_mut().get_mut(&self.key) {
            slot.used = self.stamp;
            return slot.entity.clone();
        }
        let parts = Rc::downgrade(&self.parts);
        let entity = cx.new(|_| Part::new(parts.clone()));
        let _stir_watch = cx.observe(&entity, move |_, _| {
            if let Some(parts) = parts.upgrade() {
                parts.stirred.set(true);
            }
        });
        self.parts.slots.borrow_mut().insert(
            self.key.clone(),
            Slot {
                entity: entity.clone(),
                used: self.stamp,
                _stir_watch,
            },
        );
        entity
    }
}

impl Element for PartElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let entity = self.entity(cx);
        let props = Rc::clone(&self.props);
        if self.inline {
            entity.update(cx, |part, _| part.props = None);
            let build = self.build.take();
            let mut element = in_inline_part(|| {
                let contents = build.map(|build| props.with_window(window, |c, _| build(&c.ink())));
                div()
                    .id(ElementId::View(entity.entity_id()))
                    .w_full()
                    .flex()
                    .flex_col()
                    .relative()
                    .children(contents)
                    .into_any_element()
            });
            let layout = in_inline_part(|| element.request_layout(window, cx));
            self.child = Some(Placed {
                entity,
                element,
                renders: 0,
                cached: false,
            });
            return (layout, ());
        }
        let (deps, live, tab_keyed) = (self.deps, self.live, self.tab_keyed);
        let build = self.build.take();
        let part_id = entity.entity_id();
        let (cached_size, renders) = entity.update(cx, |part, _| {
            let reshaped = part.props.as_ref().is_none_or(|old| {
                !Rc::ptr_eq(old, &props)
                    && !if tab_keyed {
                        old.same_for_tab_keyed_parts(&props)
                    } else {
                        old.same_for_parts(&props)
                    }
            }) || part.deps != deps;
            part.props = Some(props);
            part.deps = deps;
            part.build = build;
            let was_live = std::mem::replace(&mut part.live, live);
            let cached_size = reuse_size(part_id, part.size, reshaped, live, was_live);
            (cached_size, part.renders)
        });
        let mut element = match cached_size {
            Some(size) => entity
                .clone()
                .cached(
                    StyleRefinement::default()
                        .flex_none()
                        .w(size.width)
                        .h(size.height),
                )
                .into_any_element(),
            None => entity.clone().into_any_element(),
        };
        let layout = in_part(entity.entity_id(), || element.request_layout(window, cx));
        self.child = Some(Placed {
            entity,
            element,
            renders,
            cached: cached_size.is_some(),
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let Some(placed) = self.child.as_mut() else {
            return;
        };
        if self.inline {
            let element = &mut placed.element;
            in_inline_part(|| element.prepaint(window, cx));
            return;
        }
        let mark = HOOKS.with(|hooks| hooks.borrow().len());
        COLLECTING.with(|depth| depth.set(depth.get() + 1));
        let element = &mut placed.element;
        in_part(placed.entity.entity_id(), || element.prepaint(window, cx));
        COLLECTING.with(|depth| depth.set(depth.get() - 1));
        let collected: Vec<ReuseHook> = HOOKS.with(|hooks| {
            let mut hooks = hooks.borrow_mut();
            if COLLECTING.with(Cell::get) > 0 {
                hooks[mark..].to_vec()
            } else {
                hooks.drain(mark..).collect()
            }
        });
        let (before, cached) = (placed.renders, placed.cached);
        let (replay, outgrown) = placed.entity.update(cx, |part, _| {
            if part.renders == before {
                return (Some(part.hooks.clone()), false);
            }
            part.hooks = collected;
            let content = part.content.get().unwrap_or(bounds.size);
            let outgrown = cached && content != bounds.size;
            part.size = Some(if cached { content } else { bounds.size });
            (None, outgrown)
        });
        if outgrown {
            let part = placed.entity.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(part));
        }
        if let Some(hooks) = replay {
            for hook in &hooks {
                hook(window, cx);
            }
            if COLLECTING.with(Cell::get) > 0 {
                HOOKS.with(|stack| stack.borrow_mut().extend(hooks));
            }
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(placed) = self.child.as_mut() {
            placed.element.paint(window, cx);
            if UNDER_MOVING_CLIP.with(Cell::get) {
                let part = placed.entity.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(part));
            }
        }
    }
}

#[cfg(test)]
mod hole_tests {
    use super::*;

    #[gpui::test]
    fn a_hole_marks_every_part_it_was_built_in_so_none_of_them_is_cached(
        cx: &mut gpui::TestAppContext,
    ) {
        let outer = cx.new(|_| ()).entity_id();
        let inner = cx.new(|_| ()).entity_id();
        let built_in = in_part(outer, || in_part(inner, enclosing_parts));
        assert_eq!(built_in, vec![outer, inner]);
        assert!(enclosing_parts().is_empty());
        note_hole_in(&built_in);
        assert!(take_holed_part(outer), "the outer part is drawn fresh");
        assert!(take_holed_part(inner), "and so is the inner one");
        assert!(
            !take_holed_part(inner),
            "until a later frame draws the hole again"
        );
        let parts = Rc::new(PaneParts::default());
        let slot = |used: u64, cx: &mut gpui::TestAppContext| {
            let entity = cx.new(|_| Part::new(Rc::downgrade(&parts)));
            let id = entity.entity_id();
            let _stir_watch = cx.update(|cx| cx.observe(&entity, |_, _| {}));
            let slot = Slot {
                entity,
                used,
                _stir_watch,
            };
            (id, slot)
        };
        let (stale, stale_slot) = slot(1, cx);
        let (fresh, fresh_slot) = slot(KEEP_RENDERS, cx);
        parts.slots.borrow_mut().insert("stale".into(), stale_slot);
        parts.slots.borrow_mut().insert("fresh".into(), fresh_slot);
        note_hole_in(&[stale, fresh, inner]);
        parts.prune(KEEP_RENDERS * 2);
        assert!(!take_holed_part(stale), "a pruned part leaves no hole mark");
        assert!(take_holed_part(fresh), "a kept part keeps its mark");
        note_hole_in(&[fresh]);
        drop(parts);
        assert!(!take_holed_part(fresh), "nor does a part of a dropped pane");
        assert!(take_holed_part(inner));
    }
}
