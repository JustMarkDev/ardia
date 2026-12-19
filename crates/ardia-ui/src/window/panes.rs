use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Weak};

use ardia_state::tabs::Tab;
use ardia_state::windows::BrowserWindow;
use ardia_state::{BrowserState, ProfileId, TabId};
use gpui::{
    AnyElement, App, Bounds, Context, Element, Entity, EntityId, FocusHandle, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, Render, StyleRefinement,
    Styled, Window, div, prelude::*,
};

use crate::host::UiHost;
use crate::look::Look;
use crate::msg::Emit;
use crate::primitives::text_input::TextInput;
use crate::sidebar::model::{Sections, shared_sections_for};
use crate::window::chrome::{Chrome, ChromeUi};
use crate::window::layout::{ChromeLayout, Rect};
use crate::window::parts::PaneParts;

mod draws;

pub use draws::{TabStripSpec, draw_card, draw_sidebar, draw_tab_strip};

pub struct ChromeProps {
    state: Arc<BrowserState>,
    window: Arc<BrowserWindow>,
    sections: Rc<Sections>,
    active: Option<Arc<Tab>>,
    source: Rc<DragSource>,
}

pub(crate) struct DragSource {
    window: Arc<BrowserWindow>,
    look: Look,
    layout: ChromeLayout,
    emit: Emit,
    host: Arc<dyn UiHost>,
    ui: ChromeUi,
    profile: Option<ProfileId>,
    rename_input: Entity<TextInput>,
    toast_focus: Option<[FocusHandle; 2]>,
}

type PageDetailsVerdict = (Weak<BrowserState>, Weak<BrowserState>, bool);

thread_local! {
    static PAGE_DETAILS_ONLY: RefCell<Option<PageDetailsVerdict>> = const { RefCell::new(None) };
}

pub(crate) fn page_details_only(before: &Arc<BrowserState>, after: &Arc<BrowserState>) -> bool {
    if Arc::ptr_eq(before, after) {
        return true;
    }
    let known = PAGE_DETAILS_ONLY.with_borrow(|verdict| {
        verdict.as_ref().and_then(|(old, new, same)| {
            (old.as_ptr() == Arc::as_ptr(before) && new.as_ptr() == Arc::as_ptr(after))
                .then_some(*same)
        })
    });
    if let Some(same) = known {
        return same;
    }
    let same = before.same_apart_from_library_and_tabs(after)
        && before.tabs_differ_only_in_page_details(after);
    PAGE_DETAILS_ONLY.with_borrow_mut(|verdict| {
        *verdict = Some((Arc::downgrade(before), Arc::downgrade(after), same));
    });
    same
}

impl Chrome<'_> {
    pub(crate) fn drag_source(&self) -> Rc<DragSource> {
        Rc::clone(
            self.drag_source
                .get_or_init(|| Rc::new(DragSource::of(self))),
        )
    }
}

impl DragSource {
    pub(crate) fn snapshot(self: &Rc<Self>) -> ChromeProps {
        let state = self.host.store().snapshot();
        let key = self.window.id.as_str();
        let sections = shared_sections_for(&state, key, self.profile.as_ref());
        let window = Arc::clone(state.window(key).unwrap_or(&self.window));
        let active =
            ardia_state::auto_clean_up::active_tab_in(&state, &window.id, self.profile.as_ref())
                .and_then(|id| state.tab(id.as_str()).cloned());
        ChromeProps {
            state,
            window,
            sections,
            active,
            source: Rc::clone(self),
        }
    }

    fn of(c: &Chrome) -> Self {
        Self {
            window: Arc::clone(c.window),
            look: c.look.clone(),
            layout: *c.layout,
            emit: c.emit.clone(),
            host: Arc::clone(c.host),
            ui: c.ui.clone(),
            profile: c
                .sections
                .profile
                .as_ref()
                .filter(|profile| *profile != &c.window.profile_id)
                .cloned(),
            rename_input: c.rename_input.clone(),
            toast_focus: c.toast_focus.cloned(),
        }
    }

    fn matches(&self, c: &Chrome) -> bool {
        Arc::ptr_eq(&self.window, c.window)
            && self.layout == *c.layout
            && self.ui == *c.ui
            && self.look.same(c.look)
    }

    fn matches_beside_a_moving_card(&self, c: &Chrome) -> bool {
        Arc::ptr_eq(&self.window, c.window)
            && self.layout.same_beside_a_moving_card(c.layout)
            && self.ui.same_beside_a_moving_card(c.ui)
            && self.look.same(c.look)
    }

    fn matches_apart_from_window(&self, other: &DragSource) -> bool {
        self.layout == other.layout && self.ui == other.ui && self.look.same(&other.look)
    }
}

impl ChromeProps {
    fn of(c: &Chrome) -> Self {
        Self {
            state: Arc::clone(c.state),
            window: Arc::clone(c.window),
            sections: Rc::clone(c.sections),
            active: c.active.cloned(),
            source: Rc::new(DragSource::of(c)),
        }
    }

    fn same_chrome(&self, c: &Chrome) -> bool {
        Rc::ptr_eq(&self.sections, c.sections)
            && match (&self.active, c.active) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.source.matches(c)
    }

    fn matches(&self, c: &Chrome) -> bool {
        Arc::ptr_eq(&self.state, c.state) && self.same_chrome(c)
    }

    fn matches_beside_a_moving_card(&self, c: &Chrome) -> bool {
        Arc::ptr_eq(&self.state, c.state)
            && Rc::ptr_eq(&self.sections, c.sections)
            && match (&self.active, c.active) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.source.matches_beside_a_moving_card(c)
    }

    pub(crate) fn same_for_parts(&self, other: &Self) -> bool {
        self.sections.structural_generation == other.sections.structural_generation
            && (self.same_page_for_parts(other) || self.switched_tab_for_parts(other))
    }

    fn same_page_for_parts(&self, other: &Self) -> bool {
        self.source.matches(&other.chrome())
            && self.active.as_ref().map(|tab| &tab.id) == other.active.as_ref().map(|tab| &tab.id)
            && page_details_only(&self.state, &other.state)
    }

    fn switched_tab_for_parts(&self, other: &Self) -> bool {
        self.source.matches_apart_from_window(&other.source)
            && crate::window::active_switch::active_tab_only(
                &self.state,
                &other.state,
                &self.window.id,
            )
    }

    pub fn chrome(&self) -> Chrome<'_> {
        let source = &self.source;
        Chrome {
            drag_source: Default::default(),
            memo: Default::default(),
            state: &self.state,
            window: &self.window,
            look: &source.look,
            p: &source.look.p,
            layout: &source.layout,
            emit: &source.emit,
            host: &source.host,
            ui: &source.ui,
            active: self.active.as_ref(),
            rename_input: &source.rename_input,
            sections: &self.sections,
            toast_focus: source.toast_focus.as_ref(),
        }
    }

    pub fn with_window<R>(
        &self,
        window: &mut Window,
        f: impl FnOnce(&Chrome<'_>, &mut Window) -> R,
    ) -> R {
        let mut ui = self.source.ui.clone();
        ui.scale_bits = window.scale_factor().to_bits();
        ui.snapshot_epoch = window.view_cache_epoch();
        ui.a11y_active = window.is_a11y_active();
        let chrome = Chrome {
            drag_source: std::cell::OnceCell::from(Rc::clone(&self.source)),
            ui: &ui,
            ..self.chrome()
        };
        f(&chrome, window)
    }
}

pub trait PaneSpec: PartialEq + Clone + 'static {}

impl<T: PartialEq + Clone + 'static> PaneSpec for T {}

struct Panes {
    parts: std::collections::HashMap<EntityId, Rc<PaneParts>>,
    _hot_reload: gpui::Subscription,
}

impl gpui::Global for Panes {}

fn panes(cx: &mut App) -> &mut Panes {
    if !cx.has_global::<Panes>() {
        let _hot_reload = cx.observe_global::<gpui::HotReloadGeneration>(invalidate_every_pane);
        cx.set_global(Panes {
            parts: Default::default(),
            _hot_reload,
        });
    }
    cx.global_mut::<Panes>()
}

fn invalidate_every_pane(cx: &mut App) {
    let Some(panes) = cx.try_global::<Panes>() else {
        return;
    };
    let every: Vec<_> = panes
        .parts
        .iter()
        .map(|(pane, parts)| (*pane, Rc::clone(parts)))
        .collect();
    for (pane, parts) in every {
        parts.invalidate(cx);
        cx.notify(pane);
    }
}

pub struct Pane<S: PaneSpec> {
    parts: Rc<PaneParts>,
    props: Option<(Rc<ChromeProps>, S)>,
    draw: fn(&Chrome, &S, &mut Window, &mut App) -> AnyElement,
    renders: u64,
}

impl<S: PaneSpec> Pane<S> {
    fn new(
        draw: fn(&Chrome, &S, &mut Window, &mut App) -> AnyElement,
        parts: Rc<PaneParts>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pane = cx.entity_id();
        panes(cx).parts.insert(pane, Rc::clone(&parts));
        cx.on_release(move |_, cx| {
            if cx.has_global::<Panes>() {
                cx.global_mut::<Panes>().parts.remove(&pane);
            }
            take_holed(pane);
        })
        .detach();
        Pane {
            parts,
            props: None,
            draw,
            renders: 0,
        }
    }

    fn accept(
        &mut self,
        source: &Chrome,
        spec: &S,
        keep: Keep,
        command: Option<(Weak<BrowserState>, Weak<BrowserState>)>,
    ) -> bool {
        let previous = self.props.as_ref().filter(|(_, old)| old == spec);
        if previous.is_some_and(|(props, _)| props.matches(source)) {
            return false;
        }
        if keep == Keep::BesideMovingCard
            && previous.is_some_and(|(props, _)| props.matches_beside_a_moving_card(source))
        {
            return false;
        }
        if let Some((before, after)) = command
            && after.as_ptr() == Arc::as_ptr(source.state)
            && previous.is_some_and(|(props, _)| {
                before.as_ptr() == Arc::as_ptr(&props.state)
                    && props.same_chrome(&Chrome {
                        drag_source: Default::default(),
                        memo: Default::default(),
                        window: &props.window,
                        ..*source
                    })
            })
        {
            self.props = Some((Rc::new(ChromeProps::of(source)), spec.clone()));
            return false;
        }
        let keep_background = keep == Keep::Background;
        let reusable = keep_background
            && previous.is_some_and(|(props, _)| {
                props.source.matches(source)
                    && page_details_only(&props.state, source.state)
                    && super::browser_window::shown_pages_unchanged(
                        &props.state,
                        source.state,
                        &source.window.id,
                    )
            });
        self.props = Some((Rc::new(ChromeProps::of(source)), spec.clone()));
        !reusable
    }
}

impl<S: PaneSpec> Render for Pane<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = cx.entity_id();
        self.renders += 1;
        let stamp = self.renders;
        let body = drawing_in(pane, || {
            self.props.as_ref().map(|(props, spec)| {
                crate::window::parts::building_in(&self.parts, props, stamp, || {
                    props.with_window(window, |chrome, window| {
                        let app: &mut App = cx;
                        gpui::call_hot_fn4(self.draw, chrome, spec, window, app)
                    })
                })
            })
        });
        PaneScope {
            pane,
            child: div().size_full().children(body).into_any_element(),
        }
    }
}

fn drawing_in<R>(pane: EntityId, f: impl FnOnce() -> R) -> R {
    let previous = DRAWING_PANE.with(|drawing| drawing.replace(Some(pane)));
    let result = f();
    DRAWING_PANE.with(|drawing| drawing.set(previous));
    result
}

struct PaneScope {
    pane: EntityId,
    child: AnyElement,
}

impl Element for PaneScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let child = &mut self.child;
        (
            drawing_in(self.pane, || child.request_layout(window, cx)),
            (),
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let child = &mut self.child;
        drawing_in(self.pane, || child.prepaint(window, cx));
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
        let child = &mut self.child;
        drawing_in(self.pane, || child.paint(window, cx));
    }
}

pub struct PaneSlot<S: PaneSpec> {
    parts: Rc<PaneParts>,
    entity: Entity<Pane<S>>,
    notified: bool,
    command: Option<(Weak<BrowserState>, Weak<BrowserState>)>,
    live: bool,
    _stir_watch: gpui::Subscription,
}

impl<S: PaneSpec> PaneSlot<S> {
    #[cfg(test)]
    pub(super) fn render_counts(&self, cx: &App) -> (u64, u64) {
        (self.entity.read(cx).renders, self.parts.renders(cx))
    }

    pub fn new<V: 'static>(
        draw: fn(&Chrome, &S, &mut Window, &mut App) -> AnyElement,
        cx: &mut Context<V>,
    ) -> Self {
        let parts = Rc::new(PaneParts::default());
        let entity = cx.new(|cx| Pane::new(draw, Rc::clone(&parts), cx));
        let watched = Rc::clone(&parts);
        let _stir_watch = cx.observe(&entity, move |_, _, _| watched.stirred.set(true));
        PaneSlot {
            parts,
            entity,
            notified: false,
            command: None,
            live: false,
            _stir_watch,
        }
    }

    pub(super) fn keep_for_command(
        &mut self,
        before: &Arc<BrowserState>,
        after: &Arc<BrowserState>,
    ) {
        self.command = Some((Arc::downgrade(before), Arc::downgrade(after)));
    }

    pub fn set_live(&mut self, live: bool) {
        self.live = live;
    }

    pub fn id(&self) -> EntityId {
        self.entity.entity_id()
    }

    pub fn redraw_keeping_parts(&mut self, cx: &mut App) {
        self.notified = true;
        cx.notify(self.entity.entity_id());
    }

    pub fn invalidate(&mut self, cx: &mut App) {
        self.notified = true;
        self.parts.invalidate(cx);
        cx.notify(self.entity.entity_id());
    }

    pub fn place(&mut self, source: &Chrome, spec: &S, cx: &mut App) -> AnyElement {
        self.place_inner(source, spec, Keep::Nothing, cx)
    }

    fn place_inner(&mut self, source: &Chrome, spec: &S, keep: Keep, cx: &mut App) -> AnyElement {
        let changed = self.entity.update(cx, |pane, _| {
            pane.accept(source, spec, keep, self.command.take())
        });
        let notified = std::mem::take(&mut self.notified);
        let live = self.parts.is_live(self.live);
        let stirred = self.parts.stirred.take();
        let fresh = draws_fresh_now(self.entity.entity_id(), live, stirred, changed, notified);
        let view = if keep == Keep::BesideMovingCard
            && let Some(clip) = source.layout.sidebar_clip
        {
            return draws::stationary(self.entity.clone().into(), clip, fresh);
        } else if fresh {
            self.entity.clone().into_any_element()
        } else {
            self.entity
                .clone()
                .cached(StyleRefinement::default().size_full())
                .into_any_element()
        };
        div().absolute().inset_0().child(view).into_any_element()
    }
}

thread_local! {
    static HOLED: RefCell<std::collections::HashSet<EntityId>> = RefCell::new(std::collections::HashSet::new());
}

pub fn drawing_pane() -> Option<EntityId> {
    DRAWING_PANE.with(Cell::get)
}

pub fn note_hole_in(pane: Option<EntityId>) {
    if let Some(pane) = pane.or_else(drawing_pane) {
        HOLED.with(|holed| holed.borrow_mut().insert(pane));
    }
}

fn take_holed(pane: EntityId) -> bool {
    HOLED.with(|holed| holed.borrow_mut().remove(&pane))
}

pub(crate) fn draws_fresh_now(
    pane: EntityId,
    live: bool,
    stirred: bool,
    changed: bool,
    notified: bool,
) -> bool {
    draws_fresh(live, stirred, take_holed(pane), changed, notified)
}

pub(crate) fn draws_fresh(
    live: bool,
    stirred: bool,
    holed: bool,
    changed: bool,
    notified: bool,
) -> bool {
    live || stirred || holed || (changed && !notified)
}

thread_local! {
    static DRAWING_PANE: Cell<Option<EntityId>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Redraw {
    pane: Option<EntityId>,
    part: Option<EntityId>,
    keeps_parts: bool,
}

#[cfg(test)]
pub(crate) fn in_pane_for_test<R>(pane: EntityId, f: impl FnOnce() -> R) -> R {
    let prev = DRAWING_PANE.with(|cell| cell.replace(Some(pane)));
    let out = f();
    DRAWING_PANE.with(|cell| cell.set(prev));
    out
}

pub fn redraw_here() -> Redraw {
    Redraw {
        pane: DRAWING_PANE.with(Cell::get),
        part: None,
        keeps_parts: false,
    }
}

pub fn redraw_here_keeping_parts() -> Redraw {
    Redraw {
        pane: DRAWING_PANE.with(Cell::get),
        part: None,
        keeps_parts: true,
    }
}

pub fn redraw_part() -> Redraw {
    Redraw {
        pane: DRAWING_PANE.with(Cell::get),
        part: crate::window::parts::drawing_part(),
        keeps_parts: true,
    }
}

impl Redraw {
    pub fn run(self, window: &mut Window, cx: &mut App) {
        let parts = self
            .pane
            .and_then(|pane| cx.try_global::<Panes>()?.parts.get(&pane).cloned());
        if let Some(parts) = &parts {
            parts.note_activity();
        }
        match (self.part, self.pane) {
            (Some(part), _) => cx.notify(part),
            (None, Some(pane)) => {
                if !self.keeps_parts
                    && let Some(parts) = parts
                {
                    parts.invalidate(cx);
                }
                cx.notify(pane)
            }
            (None, None) => window.refresh(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keep {
    Nothing,
    Background,
    BesideMovingCard,
}

#[derive(Clone, PartialEq)]
pub struct SidebarSpec {
    pub rect: Rect,
}

impl PaneSlot<SidebarSpec> {
    pub(super) fn place_sidebar(
        &mut self,
        source: &Chrome,
        spec: &SidebarSpec,
        card_moving: bool,
        cx: &mut App,
    ) -> AnyElement {
        let keep = if card_moving {
            Keep::BesideMovingCard
        } else {
            Keep::Nothing
        };
        self.place_inner(source, spec, keep, cx)
    }
}

#[derive(Clone, PartialEq)]
pub struct CardSpec {
    pub card: Rect,
    pub toolbar_row: f32,
    pub bookmarks_bar: f32,
    pub share_bar: f32,
    pub developer_bar: bool,
    pub collapsed_toolbar: bool,
    pub share_tab: Option<TabId>,
}

impl PaneSlot<CardSpec> {
    pub(super) fn place_card(
        &mut self,
        source: &Chrome,
        spec: &CardSpec,
        cx: &mut App,
    ) -> AnyElement {
        self.place_inner(source, spec, Keep::Background, cx)
    }
}

#[cfg(test)]
mod hole_tests {
    use super::*;

    #[gpui::test]
    fn a_pane_that_drew_a_page_hole_is_drawn_fresh_on_its_next_frame(
        cx: &mut gpui::TestAppContext,
    ) {
        let pane = cx.new(|_| ()).entity_id();
        note_hole_in(None);
        assert!(
            !take_holed(pane),
            "a hole drawn outside any pane marks none"
        );
        drawing_in(pane, || note_hole_in(None));
        let holed = take_holed(pane);
        assert!(
            draws_fresh(false, false, holed, false, false),
            "an idle, unchanged pane with a hole is drawn fresh instead of from its cache"
        );
        let holed = take_holed(pane);
        assert!(
            !draws_fresh(false, false, holed, false, false),
            "once it stops drawing a hole it can be cached again"
        );
        note_hole_in(Some(pane));
        assert!(
            take_holed(pane),
            "a hole drawn later, in the deferred pass, still marks the pane it was built in"
        );
    }
}
