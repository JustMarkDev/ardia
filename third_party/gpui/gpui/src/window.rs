#[cfg(feature = "profiler")]
use crate::DebugFrameOverlayMode;
#[cfg(any(feature = "inspector", debug_assertions))]
use crate::Inspector;
#[cfg(feature = "profiler")]
use crate::profiler;
use crate::subscription::SingleSubscriberSet;
use crate::taffy::TaffyLayoutEngine;
use crate::{
    Action, AnyDrag, AnyElement, AnyImageCache, AnyTooltip, AnyView, App, AppContext, Arena, Asset,
    AsyncWindowContext, AtlasTile, AvailableSpace, BackdropLayerSpec, Background, BorderStyle,
    Bounds, BoxShadow, Capslock, Context, Corners, CursorHideMode, CursorStyle, Decorations,
    DevicePixels, DispatchActionListener, DispatchNodeId, DispatchTree, DisplayId, DrawPhases,
    Edges, Effect, Entity, EntityId, EventEmitter, FileDropEvent, FontId, Global, GlobalElementId,
    GlyphId, GpuSpecs, Hsla, InputHandler, InputLatencySample, InputPreference, IsZero, KeyBinding,
    KeyContext, KeyDownEvent, KeyEvent, Keystroke, KeystrokeEvent, LayoutId, LineLayoutIndex,
    Modifiers, ModifiersChangedEvent, MonochromeSprite, MouseButton, MouseEvent, MouseMoveEvent,
    MouseUpEvent, PaintedPath, Path, PathHash, Pixels, PlatformAtlas, PlatformDisplay,
    PlatformInput, PlatformInputHandler, PlatformWindow, Point, PolychromeSprite,
    PresentationHealth, Priority, PromptButton, PromptLevel, Quad, Radians, Render,
    RenderGlyphParams, RenderImage, RenderImageParams, RenderSvgParams, Replay, ResizeEdge,
    SMOOTH_SVG_SCALE_FACTOR, ScaledPixels, Scene, Shadow, SharedString, Size, SpriteAnimation,
    SpriteAnimationId, StrikethroughStyle, Style, SubpixelSprite, Subscription, SystemWindowTab,
    SystemWindowTabController, TabStopMap, Task, TextInputConfiguration, TextInputStateChange,
    TextRenderingMode, TextStyle, TextStyleRefinement, ThermalState, TransformationMatrix,
    Underline, UnderlineStyle, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowControls, WindowDecorations, WindowFrameTiming, WindowInsets, WindowOptions,
    WindowParams, WindowTextSystem, WindowVisibility, point, prelude::*, px, rems, size,
    transparent_black,
};

use crate::gestures::{GestureTuning, RecognizedTouchGesture, TouchGestureRecognizer};
use crate::interactive::TouchEvent;
use anyhow::{Context as _, Result, anyhow};
use collections::{FxHashMap, FxHashSet};
use derive_more::{Deref, DerefMut};
use futures::channel::oneshot;
use gpui_util::post_inc;
use gpui_util::{ResultExt, measure};
use itertools::FoldWhile::{Continue, Done};
use itertools::Itertools;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use objc2_core_foundation::CFRetained;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use objc2_core_video::CVPixelBuffer;
use parking_lot::{RwLock, RwLockUpgradableReadGuard};
use raw_window_handle::{HandleError, HasDisplayHandle, HasWindowHandle};
use scheduler::Instant;
use slotmap::SlotMap;
use smallvec::SmallVec;
use std::{
    any::{Any, TypeId},
    borrow::Cow,
    cell::{Cell, RefCell},
    cmp,
    fmt::{Debug, Display},
    hash::{Hash, Hasher},
    marker::PhantomData,
    mem,
    ops::Range,
    rc::Rc,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst},
    },
    thread::AccessError,
    time::Duration,
};
use uuid::Uuid;

pub(crate) mod a11y;
#[cfg(test)]
mod catch_panic_tests;
mod control_click;
#[cfg(test)]
mod drag_frame_tests;
#[cfg(test)]
mod input_frame_tests;
mod liquid_glass;
mod native_view;
#[cfg(test)]
mod paint_effects_tests;
#[cfg(test)]
mod press_style_tests;
mod prompts;
mod visual_effect;

pub use a11y::A11ySubtreeBuilder;
pub use control_click::ControlClick;
pub use liquid_glass::{PaintGlassSurface, PaintLiquidGlass};
pub use native_view::NativeViewInputStep;
use native_view::NativeViewState;
pub use native_view::{
    ForeignWindowShade, MAX_NATIVE_VIEW_WARP_GRID, NativeView, NativeViewDevicePlacement,
    NativeViewId, NativeViewUnderlay, NativeViewWarp,
};
pub use visual_effect::PaintVisualEffect;

use self::a11y::A11y;
#[cfg(not(target_family = "wasm"))]
use self::a11y::ROOT_NODE_ID;
use crate::util::{
    atomic_incr_if_not_zero, ceil_to_device_pixel, floor_to_device_pixel, round_half_toward_zero,
    round_half_toward_zero_f64, round_stroke_to_device_pixel, round_to_device_pixel,
};
pub use prompts::*;

/// Default window size used when no explicit size is provided.
pub const DEFAULT_WINDOW_SIZE: Size<Pixels> = size(px(1536.), px(1095.));

/// A 6:5 aspect ratio minimum window size to be used for functional,
/// additional-to-main-Zed windows, like the settings and rules library windows.
pub const DEFAULT_ADDITIONAL_WINDOW_SIZE: Size<Pixels> = Size {
    width: Pixels(900.),
    height: Pixels(750.),
};

/// Represents the two different phases when dispatching events.
#[derive(Default, Copy, Clone, Debug, Eq, PartialEq)]
pub enum DispatchPhase {
    /// After the capture phase comes the bubble phase, in which mouse event listeners are
    /// invoked front to back and keyboard event listeners are invoked from the focused element
    /// to the root of the element tree. This is the phase you'll most commonly want to use when
    /// registering event listeners.
    #[default]
    Bubble,
    /// During the initial capture phase, mouse event listeners are invoked back to front, and keyboard
    /// listeners are invoked from the root of the tree downward toward the focused element. This phase
    /// is used for special purposes such as clearing the "pressed" state for click events. If
    /// you stop event propagation during this phase, you need to know what you're doing. Handlers
    /// outside of the immediate region may rely on detecting non-local events during this phase.
    Capture,
}

impl DispatchPhase {
    /// Returns true if this represents the "bubble" phase.
    #[inline]
    pub fn bubble(self) -> bool {
        self == DispatchPhase::Bubble
    }

    /// Returns true if this represents the "capture" phase.
    #[inline]
    pub fn capture(self) -> bool {
        self == DispatchPhase::Capture
    }
}

pub(crate) struct WindowInvalidatorInner {
    #[cfg(feature = "profiler")]
    pub window_id: WindowId,
    pub dirty: bool,
    pub draw_phase: DrawPhase,
    pub dirty_views: FxHashSet<EntityId>,
    pub update_count: usize,
    pub next_frame_requests: usize,
    dispatch_input: Option<(&'static str, Instant)>,
    frame_input: Option<(&'static str, Instant)>,
    #[cfg(feature = "profiler")]
    pub frame_dirty: FrameDirtyAccumulator,
    pub platform_waker: Option<Rc<dyn Fn()>>,
}

/// Per-frame invalidation bookkeeping, drained at draw time and emitted to the
/// frame profiler. Tracks when the current frame first became dirty and how
/// many invalidations were coalesced into it, whenever the profiler is
/// compiled in. Retention of the resulting per-frame records is what
/// `profiler::trace_enabled()` controls, not this measurement.
#[cfg(feature = "profiler")]
#[derive(Default)]
pub(crate) struct FrameDirtyAccumulator {
    dirty_at: Option<Instant>,
    invalidations: u64,
}

impl WindowInvalidatorInner {
    fn attribute_frame_input(&mut self) {
        if let Some(input) = self.dispatch_input {
            self.frame_input = Some(input);
        }
    }
}

#[derive(Clone)]
pub(crate) struct WindowInvalidator {
    pub(crate) inner: Rc<RefCell<WindowInvalidatorInner>>,
}

impl WindowInvalidator {
    pub fn new(#[allow(unused_variables)] window_id: WindowId) -> Self {
        WindowInvalidator {
            inner: Rc::new(RefCell::new(WindowInvalidatorInner {
                #[cfg(feature = "profiler")]
                window_id,
                dirty: true,
                draw_phase: DrawPhase::None,
                dirty_views: FxHashSet::default(),
                update_count: 0,
                next_frame_requests: 0,
                dispatch_input: None,
                frame_input: None,
                #[cfg(feature = "profiler")]
                frame_dirty: FrameDirtyAccumulator::default(),
                platform_waker: None,
            })),
        }
    }

    pub fn invalidate_view(&self, entity: EntityId, cx: &mut App) -> bool {
        let mut inner = self.inner.borrow_mut();
        inner.update_count += 1;
        inner.attribute_frame_input();
        inner.dirty_views.insert(entity);
        if inner.draw_phase == DrawPhase::None {
            #[cfg(feature = "profiler")]
            let dirty_at = Self::record_frame_dirty(&mut inner);
            let became_dirty = !inner.dirty;
            inner.dirty = true;
            let waker = became_dirty.then(|| inner.platform_waker.clone()).flatten();
            #[cfg(feature = "profiler")]
            let window_id = inner.window_id;
            drop(inner);
            #[cfg(feature = "profiler")]
            if became_dirty {
                profiler::journal::record_frame_pending(window_id, dirty_at);
            }
            cx.push_effect(Effect::Notify { emitter: entity });
            if let Some(waker) = waker {
                waker();
            }
            true
        } else {
            false
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.inner.borrow().dirty
    }

    pub fn set_dirty(&self, dirty: bool) {
        let mut inner = self.inner.borrow_mut();
        let became_dirty = dirty && !inner.dirty;
        inner.dirty = dirty;
        if dirty {
            inner.update_count += 1;
            inner.attribute_frame_input();
        }
        #[cfg(feature = "profiler")]
        let dirty_at = dirty.then(|| Self::record_frame_dirty(&mut inner));
        let waker = became_dirty.then(|| inner.platform_waker.clone()).flatten();
        #[cfg(feature = "profiler")]
        let window_id = inner.window_id;
        drop(inner);
        #[cfg(feature = "profiler")]
        if became_dirty && let Some(dirty_at) = dirty_at {
            profiler::journal::record_frame_pending(window_id, dirty_at);
        }
        if let Some(waker) = waker {
            waker();
        }
    }

    pub fn set_platform_waker(&self, waker: Option<Rc<dyn Fn()>>) {
        let mut inner = self.inner.borrow_mut();
        inner.platform_waker = waker;
        let waker = inner.dirty.then(|| inner.platform_waker.clone()).flatten();
        drop(inner);
        if let Some(waker) = waker {
            waker();
        }
    }

    /// Wakes the platform's frame-request source so a frame request is
    /// delivered even if the platform stops requesting frames for idle
    /// windows. No-op on platforms without a frame waker.
    pub fn wake_platform(&self) {
        let waker = self.inner.borrow().platform_waker.clone();
        if let Some(waker) = waker {
            waker();
        }
    }

    pub fn set_phase(&self, phase: DrawPhase) {
        self.inner.borrow_mut().draw_phase = phase
    }

    pub fn request_next_frame(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.next_frame_requests += 1;
        inner.attribute_frame_input();
        drop(inner);
        self.wake_platform();
    }

    pub fn frame_demand(&self) -> usize {
        let inner = self.inner.borrow();
        inner.update_count.wrapping_add(inner.next_frame_requests)
    }

    fn scope_input(
        &self,
        event: &PlatformInput,
        observers: &SingleSubscriberSet<FramePresentedObserver>,
    ) -> Option<impl Drop + use<>> {
        if observers.is_empty() {
            return None;
        }
        let kind = match event {
            PlatformInput::MouseMove(event) if event.pressed_button.is_some() => "drag",
            _ => event.kind_name(),
        };
        let inner = self.inner.clone();
        let previous = inner
            .borrow_mut()
            .dispatch_input
            .replace((kind, Instant::now()));
        Some(gpui_util::defer(move || {
            inner.borrow_mut().dispatch_input = previous
        }))
    }

    #[cfg(feature = "profiler")]
    fn record_frame_dirty(inner: &mut WindowInvalidatorInner) -> Instant {
        let dirty_at = *inner.frame_dirty.dirty_at.get_or_insert_with(Instant::now);
        inner.frame_dirty.invalidations += 1;
        dirty_at
    }

    #[cfg(feature = "profiler")]
    fn take_frame_dirty(&self) -> FrameDirtyAccumulator {
        mem::take(&mut self.inner.borrow_mut().frame_dirty)
    }

    pub fn take_views(&self) -> FxHashSet<EntityId> {
        mem::take(&mut self.inner.borrow_mut().dirty_views)
    }

    pub fn replace_views(&self, views: FxHashSet<EntityId>) {
        self.inner.borrow_mut().dirty_views = views;
    }

    pub fn not_drawing(&self) -> bool {
        self.inner.borrow().draw_phase == DrawPhase::None
    }

    pub(crate) fn is_painting(&self) -> bool {
        self.inner.borrow().draw_phase == DrawPhase::Paint
    }

    #[track_caller]
    pub fn debug_assert_paint(&self) {
        debug_assert!(
            matches!(self.inner.borrow().draw_phase, DrawPhase::Paint),
            "this method can only be called during paint"
        );
    }

    #[track_caller]
    pub fn debug_assert_prepaint(&self) {
        debug_assert!(
            matches!(self.inner.borrow().draw_phase, DrawPhase::Prepaint),
            "this method can only be called during request_layout, or prepaint"
        );
    }

    #[track_caller]
    pub fn debug_assert_paint_or_prepaint(&self) {
        debug_assert!(
            matches!(
                self.inner.borrow().draw_phase,
                DrawPhase::Paint | DrawPhase::Prepaint
            ),
            "this method can only be called during request_layout, prepaint, or paint"
        );
    }
}

type AnyObserver = Box<dyn FnMut(&mut Window, &mut App) -> bool + 'static>;

pub(crate) type AnyWindowFocusListener =
    Box<dyn FnMut(&WindowFocusEvent, &mut Window, &mut App) -> bool + 'static>;

pub(crate) struct WindowFocusEvent {
    pub(crate) previous_focus_path: SmallVec<[FocusId; 8]>,
    pub(crate) current_focus_path: SmallVec<[FocusId; 8]>,
}

impl WindowFocusEvent {
    pub fn is_focus_in(&self, focus_id: FocusId) -> bool {
        !self.previous_focus_path.contains(&focus_id) && self.current_focus_path.contains(&focus_id)
    }

    pub fn is_focus_out(&self, focus_id: FocusId) -> bool {
        self.previous_focus_path.contains(&focus_id) && !self.current_focus_path.contains(&focus_id)
    }
}

/// This is provided when subscribing for `Context::on_focus_out` events.
pub struct FocusOutEvent {
    /// A weak focus handle representing what was blurred.
    pub blurred: WeakFocusHandle,
}

slotmap::new_key_type! {
    /// A globally unique identifier for a focusable element.
    pub struct FocusId;
}

thread_local! {
    static MOUSE_DOWN_SERIAL: Cell<u64> = const { Cell::new(0) };
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressMark {
    pub serial: u64,
    pub clicks: usize,
    pub target: &'static str,
}

thread_local! {
    /// Fallback arena used when no app-specific arena is active.
    /// In production, each window draw sets CURRENT_ELEMENT_ARENA to the app's arena.
    pub(crate) static ELEMENT_ARENA: RefCell<Arena> = RefCell::new(Arena::new(256 * 1024));

    /// Points to the current App's element arena during draw operations.
    /// This allows multiple test Apps to have isolated arenas, preventing
    /// cross-session corruption when the scheduler interleaves their tasks.
    static CURRENT_ELEMENT_ARENA: Cell<Option<*const RefCell<Arena>>> = const { Cell::new(None) };
}

/// Whether a window draw is currently in progress on this thread.
///
/// This holds exactly while an `ElementArenaScope` is active: nested scopes
/// restore the previous (still set) arena pointer, so `CURRENT_ELEMENT_ARENA`
/// is `Some` from the outermost draw's start to its end.
///
/// The `on_request_frame` callback uses this to defer draw requests that
/// arrive re-entrantly while a draw is already on the stack (e.g. via nested
/// message pumping in the Windows window procedure), instead of running a
/// nested draw or panicking on the already-borrowed App.
pub(crate) fn draw_in_progress() -> bool {
    CURRENT_ELEMENT_ARENA.with(|current| current.get().is_some())
}

/// Allocates an element in the current arena. Uses the app-specific arena if one
/// is active (during draw), otherwise falls back to the thread-local ELEMENT_ARENA.
#[inline(always)]
pub(crate) fn with_element_arena<R>(callback: impl FnOnce(&mut Arena) -> R) -> R {
    let mut callback = Some(callback);
    let mut result = None;
    let access = with_element_arena_erased(&mut |arena| {
        result = Some(callback.take().expect("arena callback runs once")(arena));
    });
    drop(callback);
    access.expect("cannot access a Thread Local Storage value during or after destruction");
    result.expect("arena callback produces a result")
}

/// Scope guard that sets CURRENT_ELEMENT_ARENA for the duration of a draw
/// operation and tracks the arena's scope depth, so that a nested draw's
/// `ArenaClearNeeded::clear` is deferred rather than freeing memory the outer
/// draw still references (see `Arena::clear`).
///
/// Call [`ElementArenaScope::exit`] with the same arena that was entered to
/// obtain the [`ArenaClearNeeded`] token the draw now owes; requiring `exit`
/// makes it impossible to request a clear before the scope has ended. The
/// scope's teardown — restoring the thread-local and balancing `begin_scope`
/// with `end_scope` — happens in `Drop`, so the arena's scope depth stays
/// balanced on every path, including when a panic unwinds a draw before `exit`
/// is reached. (If teardown lived only in `exit`, such a panic would leave the
/// scope depth permanently elevated and defer every future clear, leaking
/// memory unboundedly.)
pub(crate) struct ElementArenaScope {
    /// The entered arena: compared against the argument in `exit`, and
    /// dereferenced in `Drop` to end its scope (see the SAFETY note there).
    entered: *const RefCell<Arena>,
    previous: Option<*const RefCell<Arena>>,
    exited: bool,
}

impl ElementArenaScope {
    /// Enter a scope where element allocations use the given arena.
    pub(crate) fn enter(arena: &RefCell<Arena>) -> Self {
        arena.borrow_mut().begin_scope();
        let previous = CURRENT_ELEMENT_ARENA.with(|current| {
            let prev = current.get();
            current.set(Some(arena as *const RefCell<Arena>));
            prev
        });
        Self {
            entered: arena as *const RefCell<Arena>,
            previous,
            exited: false,
        }
    }

    /// End the scope: restores the previously-current arena and ends the
    /// arena's clear-deferral scope. Returns the token for the arena clear the
    /// draw now owes; producing it here makes it impossible to request a clear
    /// before the scope has ended (which would be silently deferred forever).
    ///
    /// Panics if passed a different arena than was entered: ending the scope
    /// of the wrong arena would unbalance two arenas' scope depths, allowing
    /// one of them to clear while a draw still references its memory.
    pub(crate) fn exit(mut self, arena: &RefCell<Arena>) -> ArenaClearNeeded {
        assert!(
            std::ptr::eq(self.entered, arena),
            "ElementArenaScope::exit called with a different arena than was entered"
        );
        self.exited = true;
        // Teardown (restoring the thread-local and ending the arena's
        // clear-deferral scope) runs in `Drop`, which fires both here — `self`
        // is dropped as `exit` returns, before the token reaches the caller —
        // and when a panic unwinds the draw before `exit` is reached.
        ArenaClearNeeded::new(arena)
    }
}

impl Drop for ElementArenaScope {
    fn drop(&mut self) {
        // Teardown lives here (rather than in `exit`) so it runs exactly once on
        // every path: `exit` consumes and drops the guard on the normal path,
        // and unwinding drops it on the panic path. Balancing `begin_scope` here
        // keeps the arena's scope depth correct even when a draw panics; if this
        // only happened in `exit`, a panic between `enter` and `exit` would leave
        // the depth elevated and defer every future clear.
        CURRENT_ELEMENT_ARENA.with(|current| {
            current.set(self.previous);
        });
        // SAFETY: `entered` came from a `&RefCell<Arena>` in `enter`, and the
        // arena (owned by the `App` being drawn) outlives this guard on both the
        // normal and unwinding paths, since the guard is a local of the draw.
        unsafe { &*self.entered }.borrow_mut().end_scope();
        if !self.exited && !std::thread::panicking() {
            debug_assert!(false, "ElementArenaScope dropped without calling exit()");
            log::error!(
                "ElementArenaScope dropped without calling exit(); \
                 the arena clear for this draw was never requested"
            );
        }
    }
}

#[allow(missing_docs)]
pub struct WindowFrameActivity {
    pub timing: Option<WindowFrameTiming>,
    pub started_at: Instant,
    pub submitted_at: Instant,
    pub work: Duration,
    pub minimum_interval: Option<Duration>,
    pub origin: Option<&'static std::panic::Location<'static>>,
}

type FramePresentedObserver =
    Box<dyn FnMut(Option<&WindowFrameActivity>, &mut Window, &mut App) -> bool>;

type InputLatencyObserver = Box<dyn FnMut(&InputLatencySample, &mut Window, &mut App) -> bool>;

#[derive(Clone, Copy)]
struct DrawnFrame {
    origin: Option<&'static std::panic::Location<'static>>,
    started_at: Instant,
    draw_start: Instant,
    layout_start: Instant,
    phases: DrawPhases,
    draw_end: Instant,
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static FRAME_REQUEST_SITES: RefCell<Vec<&'static std::panic::Location<'static>>> =
        const { RefCell::new(Vec::new()) };
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static ANIMATION_FRAME_REQUESTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn note_animation_frame_request(id: &ElementId) {
    let id = format!("{id:?}");
    ANIMATION_FRAME_REQUESTS.with(|ids| ids.borrow_mut().push(id));
}

#[cfg(any(test, feature = "test-support"))]
#[allow(missing_docs)]
pub fn take_animation_frame_requests() -> Vec<String> {
    ANIMATION_FRAME_REQUESTS.with(|ids| std::mem::take(&mut *ids.borrow_mut()))
}

#[cfg(any(test, feature = "test-support"))]
#[allow(missing_docs)]
pub fn take_frame_request_sites() -> Vec<&'static std::panic::Location<'static>> {
    FRAME_REQUEST_SITES.with(|sites| std::mem::take(&mut *sites.borrow_mut()))
}

#[cfg(any(test, feature = "test-support"))]
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingFrameDemand {
    pub dirty: bool,
    pub next_frame_callbacks: usize,
    pub scene_animation: bool,
    pub needs_present: bool,
    pub layout_nodes_last_frame: usize,
}

#[cfg(any(test, feature = "test-support"))]
#[allow(missing_docs)]
impl PendingFrameDemand {
    pub fn wants_frame(&self) -> bool {
        self.dirty || self.next_frame_callbacks > 0 || self.scene_animation || self.needs_present
    }
}

/// Returned when the element arena has been used and so must be cleared before the next draw.
#[must_use]
pub struct ArenaClearNeeded {
    /// Identity of the arena that was drawn into. Only ever compared against
    /// another pointer in `clear`; never dereferenced.
    arena: *const RefCell<Arena>,
    needed: bool,
}

impl ArenaClearNeeded {
    /// Create a new ArenaClearNeeded token for the App whose arena was drawn
    /// into. Private: the only way to obtain one is [`ElementArenaScope::exit`].
    fn new(arena: &RefCell<Arena>) -> Self {
        Self {
            arena: arena as *const RefCell<Arena>,
            needed: true,
        }
    }

    fn noop(arena: &RefCell<Arena>) -> Self {
        Self {
            arena: arena as *const RefCell<Arena>,
            needed: false,
        }
    }

    /// Clear the element arena of the App the draw ran against. If an enclosing
    /// draw is still in progress (this draw was nested inside it), the clear is
    /// deferred to the enclosing draw's own `ArenaClearNeeded` so that its live
    /// allocations aren't freed.
    ///
    /// Panics if passed a different App than the draw ran against, since
    /// clearing another App's arena could free memory its draws still
    /// reference.
    pub fn clear(self, cx: &mut App) {
        assert!(
            std::ptr::eq(self.arena, &*cx.element_arena),
            "ArenaClearNeeded::clear called with a different App than the draw ran against"
        );
        if self.needed {
            RefCell::borrow_mut(&cx.element_arena).clear();
        }
    }
}

#[derive(Default)]
pub(crate) struct FocusMap {
    pub(crate) handles: SlotMap<FocusId, FocusRef>,
    pub(crate) dropped_handles: Vec<FocusId>,
}

pub(crate) struct FocusRef {
    pub(crate) ref_count: AtomicUsize,
    pub(crate) tab_index: isize,
    pub(crate) tab_stop: bool,
}

impl FocusId {
    /// Obtains whether the element associated with this handle is currently focused.
    pub fn is_focused(&self, window: &Window) -> bool {
        window.retained_state.ambient_reads.note_focus(*self);
        window.focus == Some(*self)
    }

    /// Obtains whether the element associated with this handle contains the focused
    /// element or is itself focused.
    pub fn contains_focused(&self, window: &Window, cx: &App) -> bool {
        window
            .focused(cx)
            .is_some_and(|focused| self.contains(focused.id, window))
    }

    /// Obtains whether the element associated with this handle is contained within the
    /// focused element or is itself focused.
    pub fn within_focused(&self, window: &Window, cx: &App) -> bool {
        let focused = window.focused(cx);
        focused.is_some_and(|focused| focused.id.contains(*self, window))
    }

    /// Obtains whether this handle contains the given handle in the most recently rendered frame.
    pub(crate) fn contains(&self, other: Self, window: &Window) -> bool {
        window
            .rendered_frame
            .dispatch_tree
            .focus_contains(*self, other)
    }
}

/// A handle which can be used to track and manipulate the focused element in a window.
pub struct FocusHandle {
    pub(crate) id: FocusId,
    handles: Arc<RwLock<FocusMap>>,
    /// The index of this element in the tab order.
    pub tab_index: isize,
    /// Whether this element can be focused by tab navigation.
    pub tab_stop: bool,
}

impl std::fmt::Debug for FocusHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_fmt(format_args!("FocusHandle({:?})", self.id))
    }
}

impl FocusHandle {
    pub(crate) fn new(handles: &Arc<RwLock<FocusMap>>) -> Self {
        let id = handles.write().handles.insert(FocusRef {
            ref_count: AtomicUsize::new(1),
            tab_index: 0,
            tab_stop: false,
        });

        Self {
            id,
            tab_index: 0,
            tab_stop: false,
            handles: handles.clone(),
        }
    }

    pub(crate) fn for_id(id: FocusId, handles: &Arc<RwLock<FocusMap>>) -> Option<Self> {
        let lock = handles.read();
        let focus = lock.handles.get(id)?;
        if atomic_incr_if_not_zero(&focus.ref_count) == 0 {
            return None;
        }
        Some(Self {
            id,
            tab_index: focus.tab_index,
            tab_stop: focus.tab_stop,
            handles: handles.clone(),
        })
    }

    /// Sets the tab index of the element associated with this handle.
    pub fn tab_index(mut self, index: isize) -> Self {
        self.tab_index = index;
        if let Some(focus) = self.handles.write().handles.get_mut(self.id) {
            focus.tab_index = index;
        }
        self
    }

    /// Sets whether the element associated with this handle is a tab stop.
    ///
    /// When `false`, the element will not be included in the tab order.
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.tab_stop = tab_stop;
        if let Some(focus) = self.handles.write().handles.get_mut(self.id) {
            focus.tab_stop = tab_stop;
        }
        self
    }

    /// Converts this focus handle into a weak variant, which does not prevent it from being released.
    pub fn downgrade(&self) -> WeakFocusHandle {
        WeakFocusHandle {
            id: self.id,
            handles: Arc::downgrade(&self.handles),
        }
    }

    /// Moves the focus to the element associated with this handle.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(self, cx)
    }

    /// Obtains whether the element associated with this handle is currently focused.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.id.is_focused(window)
    }

    /// Obtains whether the element associated with this handle contains the focused
    /// element or is itself focused.
    pub fn contains_focused(&self, window: &Window, cx: &App) -> bool {
        self.id.contains_focused(window, cx)
    }

    /// Obtains whether the element associated with this handle is contained within the
    /// focused element or is itself focused.
    pub fn within_focused(&self, window: &Window, cx: &mut App) -> bool {
        self.id.within_focused(window, cx)
    }

    /// Obtains whether this handle contains the given handle in the most recently rendered frame.
    pub fn contains(&self, other: &Self, window: &Window) -> bool {
        self.id.contains(other.id, window)
    }

    /// Obtains whether the element associated with this handle is part of the most recently rendered frame.
    pub fn is_rendered(&self, window: &Window) -> bool {
        window
            .rendered_frame
            .dispatch_tree
            .focusable_node_id(self.id)
            .is_some()
    }

    /// Dispatch an action on the element that rendered this focus handle
    pub fn dispatch_action(&self, action: &dyn Action, window: &mut Window, cx: &mut App) {
        if let Some(node_id) = window
            .rendered_frame
            .dispatch_tree
            .focusable_node_id(self.id)
        {
            window.dispatch_action_on_node(node_id, action, cx)
        }
    }
}

impl Clone for FocusHandle {
    fn clone(&self) -> Self {
        Self::for_id(self.id, &self.handles).unwrap()
    }
}

impl PartialEq for FocusHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for FocusHandle {}

impl Drop for FocusHandle {
    fn drop(&mut self) {
        let handles = self.handles.upgradable_read();
        let focus = handles.handles.get(self.id).expect("focus handle missing");
        let previous_count = focus.ref_count.fetch_sub(1, SeqCst);
        assert_ne!(previous_count, 0, "over-released focus handle");
        if previous_count == 1 {
            RwLockUpgradableReadGuard::upgrade(handles)
                .dropped_handles
                .push(self.id);
        }
    }
}

/// A weak reference to a focus handle.
#[derive(Clone, Debug)]
pub struct WeakFocusHandle {
    pub(crate) id: FocusId,
    pub(crate) handles: Weak<RwLock<FocusMap>>,
}

impl WeakFocusHandle {
    /// Attempts to upgrade the [WeakFocusHandle] to a [FocusHandle].
    pub fn upgrade(&self) -> Option<FocusHandle> {
        let handles = self.handles.upgrade()?;
        FocusHandle::for_id(self.id, &handles)
    }
}

impl PartialEq for WeakFocusHandle {
    fn eq(&self, other: &WeakFocusHandle) -> bool {
        self.id == other.id
    }
}

impl Eq for WeakFocusHandle {}

impl PartialEq<FocusHandle> for WeakFocusHandle {
    fn eq(&self, other: &FocusHandle) -> bool {
        self.id == other.id
    }
}

impl PartialEq<WeakFocusHandle> for FocusHandle {
    fn eq(&self, other: &WeakFocusHandle) -> bool {
        self.id == other.id
    }
}

/// Focusable allows users of your view to easily
/// focus it (using window.focus_view(cx, view))
pub trait Focusable: 'static {
    /// Returns the focus handle associated with this view.
    fn focus_handle(&self, cx: &App) -> FocusHandle;
}

impl<V: Focusable> Focusable for Entity<V> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }
}

/// ManagedView is a view (like a Modal, Popover, Menu, etc.)
/// where the lifecycle of the view is handled by another view.
pub trait ManagedView: Focusable + EventEmitter<DismissEvent> + Render {}

impl<M: Focusable + EventEmitter<DismissEvent> + Render> ManagedView for M {}

/// Emitted by implementers of [`ManagedView`] to indicate the view should be dismissed, such as when a view is presented as a modal.
pub struct DismissEvent;

type FrameCallback = Box<dyn FnOnce(&mut Window, &mut App)>;

type MouseCallback = dyn FnMut(&dyn Any, DispatchPhase, &mut Window, &mut App);

pub(crate) struct AnyMouseListener {
    pub(crate) event_type: TypeId,
    callback: Box<dyn MouseSlot>,
}

trait MouseSlot: Any {
    fn get(&self) -> &MouseCallback;
    fn get_mut(&mut self) -> &mut MouseCallback;
    fn release(&mut self);
}

impl<F: FnMut(&dyn Any, DispatchPhase, &mut Window, &mut App) + 'static> MouseSlot for Option<F> {
    fn get(&self) -> &MouseCallback {
        self.as_ref().unwrap()
    }
    fn get_mut(&mut self) -> &mut MouseCallback {
        self.as_mut().unwrap()
    }
    fn release(&mut self) {
        self.take();
    }
}

impl std::ops::Deref for AnyMouseListener {
    type Target = MouseCallback;

    fn deref(&self) -> &Self::Target {
        self.callback.get()
    }
}

impl std::ops::DerefMut for AnyMouseListener {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.callback.get_mut()
    }
}

#[derive(Default)]
struct MouseSlots {
    free: FxHashMap<TypeId, Vec<Box<dyn MouseSlot>>>,
    bytes: usize,
}

impl MouseSlots {
    fn take<F: FnMut(&dyn Any, DispatchPhase, &mut Window, &mut App) + 'static>(
        &mut self,
        f: F,
    ) -> Box<dyn MouseSlot> {
        if let Some(mut slot) = self
            .free
            .get_mut(&TypeId::of::<Option<F>>())
            .and_then(Vec::pop)
        {
            self.bytes -= std::mem::size_of::<Option<F>>();
            let storage: &mut dyn Any = &mut *slot;
            *storage.downcast_mut::<Option<F>>().unwrap() = Some(f);
            slot
        } else {
            Box::new(Some(f))
        }
    }

    fn recycle(&mut self, mut slot: Box<dyn MouseSlot>) {
        let bytes = std::mem::size_of_val(&*slot);
        if self.bytes + bytes <= 512 * 1024 {
            slot.release();
            self.bytes += bytes;
            self.free.entry((*slot).type_id()).or_default().push(slot);
        }
    }
}

#[derive(Clone)]
pub(crate) struct CursorStyleRequest {
    pub(crate) hitbox_id: Option<HitboxId>,
    pub(crate) style: CursorStyle,
}

#[derive(Clone, Default, Eq, PartialEq)]
pub(crate) struct HitTest {
    pub(crate) ids: SmallVec<[HitboxId; 8]>,
    pub(crate) hover_hitbox_count: usize,
    /// The hitboxes of the elements holding the native view that took the
    /// position, which hear a pinch the platform forwards from the view.
    pub(crate) native_view_holder_ids: SmallVec<[HitboxId; 4]>,
}

/// A type of window control area that corresponds to the platform window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowControlArea {
    /// An area that allows dragging of the platform window.
    Drag,
    /// An area that allows closing of the platform window.
    Close,
    /// An area that allows maximizing of the platform window.
    Max,
    /// An area that allows minimizing of the platform window.
    Min,
}

/// An identifier for a [Hitbox] which also includes [HitboxBehavior].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub struct HitboxId(u64);

#[cfg(any(test, feature = "test-support"))]
impl HitboxId {
    /// A placeholder HitboxId exclusively for integration testing API's that
    /// need a hitbox but where the value of the hitbox does not matter. The
    /// alternative is to make the Hitbox optional but that complicates the
    /// implementation.
    pub const fn placeholder() -> Self {
        Self(0)
    }
}

impl HitboxId {
    pub(crate) const NONE: Self = Self(u64::MAX);

    /// Checks if the hitbox with this ID is currently hovered. Returns `false` during keyboard
    /// input modality so that keyboard navigation suppresses hover highlights. Except when handling
    /// `ScrollEvent`, this is typically what you want when determining whether to handle mouse
    /// events or paint hover styles.
    ///
    /// See [`Hitbox::is_hovered`] for details.
    pub fn is_hovered(self, window: &Window) -> bool {
        if let Some(hovered) = crate::fast::retained::note_hover_read(window, self) {
            return hovered;
        }
        // If this hitbox has captured the pointer, it's always considered hovered
        if window.captured_hitbox == Some(self) {
            return true;
        }
        if crate::fast::layers::hover_freeze::hides_hover(window) {
            return false;
        }
        self.hit_test(window)
    }

    /// Checks if the hitbox with this ID is currently hovered, regardless of the last
    /// input modality used.
    ///
    /// See [`HitboxId::is_hovered`] for more details.
    pub(crate) fn is_hovered_ignoring_last_input(self, window: &Window) -> bool {
        // If this hitbox has captured the pointer, it's always considered hovered
        if window.captured_hitbox == Some(self) {
            return true;
        }
        self.hit_test(window)
    }

    pub(crate) fn hit_test(self, window: &Window) -> bool {
        let hit_test = &window.mouse_hit_test;
        for id in hit_test.ids.iter().take(hit_test.hover_hitbox_count) {
            if self == *id {
                return true;
            }
        }
        false
    }

    /// Checks if the hitbox with this ID contains the mouse and should handle scroll events.
    /// Typically this should only be used when handling `ScrollEvent`, and otherwise
    /// `is_hovered` should be used. See the documentation of `Hitbox::is_hovered` for details about
    /// this distinction.
    pub fn should_handle_scroll(self, window: &Window) -> bool {
        window.mouse_hit_test.ids.contains(&self)
    }

    /// Checks if the hitbox with this ID contains the mouse and should handle pinch events.
    ///
    /// See [`Hitbox::should_handle_pinch`] for details.
    pub fn should_handle_pinch(self, window: &Window) -> bool {
        self.is_hovered_ignoring_last_input(window)
            || window.mouse_hit_test.native_view_holder_ids.contains(&self)
    }

    pub(crate) fn next(self) -> HitboxId {
        HitboxId(self.0.wrapping_add(1))
    }
}

/// A rectangular region that potentially blocks hitboxes inserted prior.
/// See [Window::insert_hitbox] for more details.
#[derive(Clone, Debug, Deref)]
pub struct Hitbox {
    /// A unique identifier for the hitbox.
    pub id: HitboxId,
    /// The bounds of the hitbox.
    #[deref]
    pub bounds: Bounds<Pixels>,
    /// The content mask when the hitbox was inserted.
    pub content_mask: ContentMask<Pixels>,
    /// Flags that specify hitbox behavior.
    pub behavior: HitboxBehavior,
    /// The hitbox of the element holding the one that inserted this, even
    /// when it was drawn deferred or reused from an earlier frame.
    pub(crate) parent: Option<HitboxId>,
}

impl Hitbox {
    /// Checks if the hitbox is currently hovered. Returns `false` during keyboard input modality
    /// so that keyboard navigation suppresses hover highlights. Except when handling
    /// `ScrollEvent`, this is typically what you want when determining whether to handle mouse
    /// events or paint hover styles.
    ///
    /// This can return `false` even when the hitbox contains the mouse, if a hitbox in front of
    /// this sets `HitboxBehavior::BlockMouse` (`InteractiveElement::occlude`) or
    /// `HitboxBehavior::BlockMouseExceptScroll` (`InteractiveElement::block_mouse_except_scroll`),
    /// or if the current input modality is keyboard (see [`Window::last_input_was_keyboard`]).
    ///
    /// Handling of `ScrollEvent` should typically use `should_handle_scroll` instead.
    /// Concretely, this is due to use-cases like overlays that cause the elements under to be
    /// non-interactive while still allowing scrolling. More abstractly, this is because
    /// `is_hovered` is about element interactions directly under the mouse - mouse moves, clicks,
    /// hover styling, etc. In contrast, scrolling is about finding the current outer scrollable
    /// container.
    pub fn is_hovered(&self, window: &Window) -> bool {
        self.id.is_hovered(window)
    }

    /// Checks whether this hitbox would be hovered at `position`, regardless of the current input
    /// modality or mouse position.
    pub fn is_hovered_at(&self, position: Point<Pixels>, window: &Window) -> bool {
        window
            .rendered_frame
            .hit_test_contains_hover(position, self.id)
    }

    /// Checks if the hitbox contains the mouse and should handle scroll events. Typically this
    /// should only be used when handling `ScrollEvent`, and otherwise `is_hovered` should be
    /// used. See the documentation of `Hitbox::is_hovered` for details about this distinction.
    ///
    /// This can return `false` even when the hitbox contains the mouse, if a hitbox in front of
    /// this sets `HitboxBehavior::BlockMouse` (`InteractiveElement::occlude`).
    pub fn should_handle_scroll(&self, window: &Window) -> bool {
        self.id.should_handle_scroll(window)
    }

    /// Checks if the hitbox contains the mouse and should handle pinch events, whatever the last
    /// input modality was.
    ///
    /// This is `is_hovered`, except over a [`crate::NativeView`]: the platform hands a pinch over
    /// the view on to the window, and the elements that hold the view handle it, while the
    /// elements behind the view stay unhovered.
    pub fn should_handle_pinch(&self, window: &Window) -> bool {
        self.id.should_handle_pinch(window)
    }
}

#[allow(missing_docs)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct HitboxLayer {
    marker: HitboxId,
    window: WindowId,
}

impl HitboxLayer {
    #[allow(missing_docs)]
    pub fn is_hovered_at(&self, position: Point<Pixels>, window: &Window) -> bool {
        if window.handle.id != self.window {
            return false;
        }
        let frame = &window.rendered_frame;
        let Some(marker) = frame
            .hitboxes
            .iter()
            .rposition(|hitbox| hitbox.id == self.marker)
        else {
            return false;
        };
        let start = marker + 1;
        !frame.hitboxes[start..]
            .iter()
            .enumerate()
            .any(|(offset, hitbox)| {
                hitbox.behavior != HitboxBehavior::Normal
                    && !frame.drag_preview_hitboxes.contains(&(start + offset))
                    && hitbox
                        .bounds
                        .intersect(&hitbox.content_mask.bounds)
                        .contains(&position)
            })
    }
}

/// How the hitbox affects mouse behavior.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum HitboxBehavior {
    /// Normal hitbox mouse behavior, doesn't affect mouse handling for other hitboxes.
    #[default]
    Normal,

    /// All hitboxes behind this hitbox will be ignored and so will have `hitbox.is_hovered() ==
    /// false` and `hitbox.should_handle_scroll() == false`. Typically for elements this causes
    /// skipping of all mouse events, hover styles, and tooltips. This flag is set by
    /// [`InteractiveElement::occlude`].
    ///
    /// For mouse handlers that check those hitboxes, this behaves the same as registering a
    /// bubble-phase handler for every mouse event type:
    ///
    /// ```ignore
    /// window.on_mouse_event(move |_: &EveryMouseEventTypeHere, phase, window, cx| {
    ///     if phase == DispatchPhase::Capture && hitbox.is_hovered(window) {
    ///         cx.stop_propagation();
    ///     }
    /// })
    /// ```
    ///
    /// This has effects beyond event handling - any use of hitbox checking, such as hover
    /// styles and tooltips. These other behaviors are the main point of this mechanism. An
    /// alternative might be to not affect mouse event handling - but this would allow
    /// inconsistent UI where clicks and moves interact with elements that are not considered to
    /// be hovered.
    BlockMouse,

    /// All hitboxes behind this hitbox will have `hitbox.is_hovered() == false`, even when
    /// `hitbox.should_handle_scroll() == true`. Typically for elements this causes all mouse
    /// interaction except scroll events to be ignored - see the documentation of
    /// [`Hitbox::is_hovered`] for details. This flag is set by
    /// [`InteractiveElement::block_mouse_except_scroll`].
    ///
    /// For mouse handlers that check those hitboxes, this behaves the same as registering a
    /// bubble-phase handler for every mouse event type **except** `ScrollEvent`:
    ///
    /// ```ignore
    /// window.on_mouse_event(move |_: &EveryMouseEventTypeExceptScroll, phase, window, cx| {
    ///     if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
    ///         cx.stop_propagation();
    ///     }
    /// })
    /// ```
    ///
    /// See the documentation of [`Hitbox::is_hovered`] for details of why `ScrollEvent` is
    /// handled differently than other mouse events. If also blocking these scroll events is
    /// desired, then a `cx.stop_propagation()` handler like the one above can be used.
    ///
    /// This has effects beyond event handling - this affects any use of `is_hovered`, such as
    /// hover styles and tooltips. These other behaviors are the main point of this mechanism.
    /// An alternative might be to not affect mouse event handling - but this would allow
    /// inconsistent UI where clicks and moves interact with elements that are not considered to
    /// be hovered.
    BlockMouseExceptScroll,
}

/// An identifier for a tooltip.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct TooltipId(usize);

impl TooltipId {
    /// Checks if the tooltip is currently hovered.
    pub fn is_hovered(&self, window: &Window) -> bool {
        window
            .tooltip_bounds
            .as_ref()
            .is_some_and(|tooltip_bounds| {
                tooltip_bounds.id == *self
                    && !window.pointer_exited
                    && tooltip_bounds.bounds.contains(&window.mouse_position())
            })
    }
}

pub(crate) struct TooltipBounds {
    id: TooltipId,
    bounds: Bounds<Pixels>,
}

#[derive(Clone)]
pub(crate) struct TooltipRequest {
    id: TooltipId,
    tooltip: AnyTooltip,
}

/// The ids of the elements being drawn, root first, with the hash of every
/// prefix alongside: a [`GlobalElementId`] for the current element is then
/// the ids cloned out and the hash on top of the stack, without walking the
/// path — the ids of every ancestor, string names byte by byte — for each
/// element on every frame.
#[derive(Clone, Default)]
pub(crate) struct ElementIdStack {
    ids: SmallVec<[ElementId; 32]>,
    hashes: SmallVec<[PathHash; 32]>,
}

impl ElementIdStack {
    pub(crate) fn push(&mut self, id: ElementId) {
        self.hashes.push(self.hash().extend(&id));
        self.ids.push(id);
    }

    pub(crate) fn pop(&mut self) -> Option<ElementId> {
        self.hashes.pop();
        self.ids.pop()
    }

    pub(crate) fn clear(&mut self) {
        self.ids.clear();
        self.hashes.clear();
    }

    /// The hash of the whole path on the stack.
    pub(crate) fn hash(&self) -> PathHash {
        self.hashes.last().copied().unwrap_or(PathHash::EMPTY)
    }

    pub(crate) fn global_id(&self) -> GlobalElementId {
        GlobalElementId::with_hash(&self.ids, self.hash())
    }
}

impl std::ops::Deref for ElementIdStack {
    type Target = [ElementId];

    fn deref(&self) -> &Self::Target {
        &self.ids
    }
}

pub(crate) type DeferredPaintHook = Rc<dyn Fn(&Window, usize)>;

pub(crate) struct DeferredDraw {
    pub(crate) current_view: EntityId,
    pub(crate) priority: usize,
    pub(crate) parent_node: DispatchNodeId,
    pub(crate) element_id_stack: ElementIdStack,
    pub(crate) text_style_stack: crate::fast::text_style::TextStyleStack,
    pub(crate) content_mask: Option<ContentMask<Pixels>>,
    pub(crate) rem_size: Pixels,
    pub(crate) element: Option<AnyElement>,
    pub(crate) absolute_offset: Point<Pixels>,
    pub(crate) paint_transform: Option<crate::PaintTransform>,
    pub(crate) hitbox_parent: Option<HitboxId>,
    pub(crate) prepaint_range: Range<PrepaintStateIndex>,
    pub(crate) paint_range: Range<PaintIndex>,
    /// The entities the deferred element accessed while it was last drawn, in
    /// any phase, restored when its prepaint is reused.
    pub(crate) accessed_entities: FxHashSet<EntityId>,
    pub(crate) rem_dependent: bool,
    pub(crate) enclosing_retained: crate::fast::retained::EnclosingRetained,
    pub(crate) retained_records: crate::fast::retained::DeferredRecords,
    pub(crate) fast_beyond_window: crate::fast::beyond_window::DeferredBeyond,
    pub(crate) a11y_ids: Vec<accesskit::NodeId>,
    pub(crate) guard: Option<Rc<std::cell::Cell<bool>>>,
    pub(crate) caught_token: Option<CaughtPrepaintToken>,
    pub(crate) paint_hook: Option<DeferredPaintHook>,
}

pub(crate) struct Frame {
    pub(crate) focus: Option<FocusId>,
    pub(crate) window_active: bool,
    pub(crate) element_states: FxHashMap<(GlobalElementId, TypeId), ElementStateBox>,
    pub(crate) accessed_element_states: Vec<(GlobalElementId, TypeId)>,
    pub(crate) mouse_listeners: Vec<Option<AnyMouseListener>>,
    mouse_slots: MouseSlots,
    pub(crate) dispatch_tree: DispatchTree,
    pub(crate) scene: Scene,
    pub(crate) fast_composition_starts: crate::fast::composition::SurfaceStarts,
    pub(crate) fast_composition_input: crate::fast::composition::SurfaceInput,
    pub(crate) hitboxes: Vec<Hitbox>,
    pub(crate) drag_preview_hitboxes: Range<usize>,
    pub(crate) window_control_hitboxes: Vec<(WindowControlArea, Hitbox)>,
    pub(crate) deferred_draws: Vec<DeferredDraw>,
    pub(crate) input_handlers: Vec<Option<PlatformInputHandler>>,
    pub(crate) tooltip_requests: Vec<Option<TooltipRequest>>,
    pub(crate) cursor_styles: Vec<CursorStyleRequest>,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) debug_bounds: FxHashMap<String, Bounds<Pixels>>,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) debug_bounds_records: Vec<(String, Bounds<Pixels>)>,
    #[cfg(any(feature = "inspector", debug_assertions))]
    pub(crate) next_inspector_instance_ids: FxHashMap<Rc<crate::InspectorElementPath>, usize>,
    #[cfg(any(feature = "inspector", debug_assertions))]
    pub(crate) inspector_hitboxes: FxHashMap<HitboxId, crate::InspectorElementId>,
    pub(crate) tab_stops: TabStopMap,
    pub(crate) viewport_size: Size<Pixels>,
    pub(crate) retained: crate::fast::retained::RetainedSubtrees,
    pub(crate) direct_ascii_layouts: Vec<crate::DirectAsciiLayout>,
    caught_prepaints: Vec<CaughtPrepaint>,
    next_caught_prepaint: usize,
    hit_cache: HitCacheFast,
    hit_index: RefCell<HitIndex>,
}

const HIT_GRID_COLS: usize = 16;
const HIT_GRID_ROWS: usize = 16;
const HIT_GRID_CELLS: usize = HIT_GRID_COLS * HIT_GRID_ROWS;
const HIT_BEHAVIOR_NORMAL: u8 = 0;
const HIT_BEHAVIOR_BLOCK_MOUSE: u8 = 1;
const HIT_BEHAVIOR_BLOCK_EXCEPT_SCROLL: u8 = 2;
const HIT_FLAG_NATIVE_VIEW: u8 = 1;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct HitRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct HitRect4 {
    x0: [f32; 4],
    y0: [f32; 4],
    x1: [f32; 4],
    y1: [f32; 4],
}

impl HitRect4 {
    const EMPTY: Self = Self {
        x0: [f32::INFINITY; 4],
        y0: [f32::INFINITY; 4],
        x1: [f32::INFINITY; 4],
        y1: [f32::INFINITY; 4],
    };
}

#[derive(Clone, Copy)]
struct HitMeta {
    id: HitboxId,
    behavior: u8,
    flags: u8,
    frame_index: u32,
}

impl HitMeta {
    const EMPTY: Self = Self {
        id: HitboxId::NONE,
        behavior: HIT_BEHAVIOR_NORMAL,
        flags: 0,
        frame_index: 0,
    };
}

struct HitCacheFast {
    x0: Cell<f32>,
    y0: Cell<f32>,
    x1: Cell<f32>,
    y1: Cell<f32>,
    count: Cell<u32>,
    hover_count: Cell<u32>,
    has_overflow: Cell<bool>,
    inline_ids: Cell<[HitboxId; 8]>,
}

impl HitCacheFast {
    fn new() -> Self {
        Self {
            x0: Cell::new(f32::INFINITY),
            y0: Cell::new(f32::INFINITY),
            x1: Cell::new(f32::NEG_INFINITY),
            y1: Cell::new(f32::NEG_INFINITY),
            count: Cell::new(0),
            hover_count: Cell::new(0),
            has_overflow: Cell::new(false),
            inline_ids: Cell::new([HitboxId::NONE; 8]),
        }
    }

    #[inline(always)]
    fn invalidate(&self) {
        self.x0.set(f32::INFINITY);
        self.x1.set(f32::NEG_INFINITY);
    }

    #[inline(always)]
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x0.get() && px < self.x1.get() && py >= self.y0.get() && py < self.y1.get()
    }

    #[inline]
    fn store(&self, x0: f32, y0: f32, x1: f32, y1: f32, hit_test: &HitTest) {
        self.x0.set(x0);
        self.y0.set(y0);
        self.x1.set(x1);
        self.y1.set(y1);
        let len = hit_test.ids.len();
        self.count.set(len as u32);
        self.hover_count.set(hit_test.hover_hitbox_count as u32);
        if len <= 8 {
            let mut buf = [HitboxId::NONE; 8];
            buf[..len].copy_from_slice(&hit_test.ids);
            self.inline_ids.set(buf);
            self.has_overflow.set(false);
        } else {
            self.has_overflow.set(true);
        }
    }
}

struct HitGrid {
    x_edges: [f32; HIT_GRID_COLS + 1],
    y_edges: [f32; HIT_GRID_ROWS + 1],
    origin_x: f32,
    origin_y: f32,
    inv_cell_w: f32,
    inv_cell_h: f32,
    cell_chunk_offsets: [u32; HIT_GRID_CELLS + 1],
    cell_meta_offsets: [u32; HIT_GRID_CELLS + 1],
    chunks: Vec<HitRect4>,
    metas: Vec<HitMeta>,
    scratch_counts: [u32; HIT_GRID_CELLS],
    scratch_rects: Vec<HitRect>,
    scratch_metas: Vec<HitMeta>,
    scratch_spans: Vec<(u8, u8, u8, u8)>,
}

impl HitGrid {
    fn new() -> Self {
        Self {
            x_edges: [0.0; HIT_GRID_COLS + 1],
            y_edges: [0.0; HIT_GRID_ROWS + 1],
            origin_x: 0.0,
            origin_y: 0.0,
            inv_cell_w: 0.0,
            inv_cell_h: 0.0,
            cell_chunk_offsets: [0; HIT_GRID_CELLS + 1],
            cell_meta_offsets: [0; HIT_GRID_CELLS + 1],
            chunks: Vec::new(),
            metas: Vec::new(),
            scratch_counts: [0; HIT_GRID_CELLS],
            scratch_rects: Vec::new(),
            scratch_metas: Vec::new(),
            scratch_spans: Vec::new(),
        }
    }

    #[inline(always)]
    fn col_for(v: f32, origin: f32, inv_step: f32, edges: &[f32; HIT_GRID_COLS + 1]) -> usize {
        let raw = ((v - origin) * inv_step) as isize;
        let mut c = raw.clamp(0, (HIT_GRID_COLS - 1) as isize) as usize;
        while c > 0 && v < edges[c] {
            c -= 1;
        }
        while c + 1 < HIT_GRID_COLS && v >= edges[c + 1] {
            c += 1;
        }
        c
    }

    fn build(&mut self, frame: &Frame) -> bool {
        const MAX_HIT_GRID_ENTRIES: usize = 65_536;
        self.scratch_rects.clear();
        self.scratch_metas.clear();
        self.scratch_spans.clear();
        self.scratch_counts = [0; HIT_GRID_CELLS];

        let has_native_views = !frame.scene.native_views.is_empty();
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        for (frame_index, hitbox) in frame.hitboxes.iter().enumerate().rev() {
            if frame.drag_preview_hitboxes.contains(&frame_index) {
                continue;
            }
            let clipped = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            let x0 = clipped.origin.x.0;
            let y0 = clipped.origin.y.0;
            let x1 = (clipped.origin.x + clipped.size.width).0;
            let y1 = (clipped.origin.y + clipped.size.height).0;
            if !(x0 < x1 && y0 < y1) {
                continue;
            }
            if x0.is_finite() {
                min_x = min_x.min(x0);
                max_x = max_x.max(x0);
            }
            if x1.is_finite() {
                min_x = min_x.min(x1);
                max_x = max_x.max(x1);
            }
            if y0.is_finite() {
                min_y = min_y.min(y0);
                max_y = max_y.max(y0);
            }
            if y1.is_finite() {
                min_y = min_y.min(y1);
                max_y = max_y.max(y1);
            }
            let behavior = match hitbox.behavior {
                HitboxBehavior::Normal => HIT_BEHAVIOR_NORMAL,
                HitboxBehavior::BlockMouse => HIT_BEHAVIOR_BLOCK_MOUSE,
                HitboxBehavior::BlockMouseExceptScroll => HIT_BEHAVIOR_BLOCK_EXCEPT_SCROLL,
            };
            let flags = if behavior == HIT_BEHAVIOR_BLOCK_MOUSE
                && has_native_views
                && frame
                    .scene
                    .native_views
                    .iter()
                    .any(|nv| nv.hitbox_id == hitbox.id)
            {
                HIT_FLAG_NATIVE_VIEW
            } else {
                0
            };
            self.scratch_rects.push(HitRect { x0, y0, x1, y1 });
            self.scratch_metas.push(HitMeta {
                id: hitbox.id,
                behavior,
                flags,
                frame_index: frame_index as u32,
            });
        }

        let vp_w = frame.viewport_size.width.0;
        let vp_h = frame.viewport_size.height.0;
        let (ox, span_x) = if vp_w.is_finite() && vp_w > 0.0 {
            (0.0, vp_w)
        } else if min_x.is_finite() && max_x.is_finite() && max_x > min_x {
            (min_x, max_x - min_x)
        } else {
            (0.0, 0.0)
        };
        let (oy, span_y) = if vp_h.is_finite() && vp_h > 0.0 {
            (0.0, vp_h)
        } else if min_y.is_finite() && max_y.is_finite() && max_y > min_y {
            (min_y, max_y - min_y)
        } else {
            (0.0, 0.0)
        };

        self.origin_x = ox;
        self.origin_y = oy;
        self.x_edges[0] = f32::NEG_INFINITY;
        self.x_edges[HIT_GRID_COLS] = f32::INFINITY;
        if span_x > 0.0 && span_x.is_finite() && (ox + span_x).is_finite() {
            self.inv_cell_w = HIT_GRID_COLS as f32 / span_x;
            for k in 1..HIT_GRID_COLS {
                self.x_edges[k] = ox + span_x * (k as f32 / HIT_GRID_COLS as f32);
            }
        } else {
            self.inv_cell_w = 0.0;
            for k in 1..HIT_GRID_COLS {
                self.x_edges[k] = f32::INFINITY;
            }
        }

        self.y_edges[0] = f32::NEG_INFINITY;
        self.y_edges[HIT_GRID_ROWS] = f32::INFINITY;
        if span_y > 0.0 && span_y.is_finite() && (oy + span_y).is_finite() {
            self.inv_cell_h = HIT_GRID_ROWS as f32 / span_y;
            for k in 1..HIT_GRID_ROWS {
                self.y_edges[k] = oy + span_y * (k as f32 / HIT_GRID_ROWS as f32);
            }
        } else {
            self.inv_cell_h = 0.0;
            for k in 1..HIT_GRID_ROWS {
                self.y_edges[k] = f32::INFINITY;
            }
        }

        self.scratch_spans.reserve(self.scratch_rects.len());
        let mut total_entries = 0usize;
        for rect in &self.scratch_rects {
            let c0 = Self::col_for(rect.x0, self.origin_x, self.inv_cell_w, &self.x_edges);
            let mut c1 = Self::col_for(rect.x1, self.origin_x, self.inv_cell_w, &self.x_edges);
            while c1 > c0 && rect.x1 <= self.x_edges[c1] {
                c1 -= 1;
            }
            let r0 = Self::col_for(rect.y0, self.origin_y, self.inv_cell_h, &self.y_edges);
            let mut r1 = Self::col_for(rect.y1, self.origin_y, self.inv_cell_h, &self.y_edges);
            while r1 > r0 && rect.y1 <= self.y_edges[r1] {
                r1 -= 1;
            }
            total_entries += (c1 - c0 + 1) * (r1 - r0 + 1);
            if total_entries > MAX_HIT_GRID_ENTRIES {
                self.scratch_counts = [0; HIT_GRID_CELLS];
                return false;
            }
            self.scratch_spans
                .push((c0 as u8, c1 as u8, r0 as u8, r1 as u8));
            for r in r0..=r1 {
                let row_base = r * HIT_GRID_COLS;
                for c in c0..=c1 {
                    self.scratch_counts[row_base + c] += 1;
                }
            }
        }

        self.cell_meta_offsets[0] = 0;
        self.cell_chunk_offsets[0] = 0;
        for cell in 0..HIT_GRID_CELLS {
            let cnt = self.scratch_counts[cell];
            self.cell_meta_offsets[cell + 1] = self.cell_meta_offsets[cell] + cnt;
            self.cell_chunk_offsets[cell + 1] = self.cell_chunk_offsets[cell] + cnt.div_ceil(4);
        }

        let total_metas = self.cell_meta_offsets[HIT_GRID_CELLS] as usize;
        let total_chunks = self.cell_chunk_offsets[HIT_GRID_CELLS] as usize;
        self.metas.clear();
        self.metas.resize(total_metas, HitMeta::EMPTY);
        self.chunks.clear();
        self.chunks.resize(total_chunks, HitRect4::EMPTY);
        self.scratch_counts = [0; HIT_GRID_CELLS];

        for i in 0..self.scratch_rects.len() {
            let rect = self.scratch_rects[i];
            let meta = self.scratch_metas[i];
            let (c0, c1, r0, r1) = self.scratch_spans[i];
            for r in r0 as usize..=r1 as usize {
                let row_base = r * HIT_GRID_COLS;
                for c in c0 as usize..=c1 as usize {
                    let cell = row_base + c;
                    let local = self.scratch_counts[cell] as usize;
                    self.scratch_counts[cell] = (local + 1) as u32;
                    let meta_idx = self.cell_meta_offsets[cell] as usize + local;
                    self.metas[meta_idx] = meta;
                    let chunk_idx = self.cell_chunk_offsets[cell] as usize + (local >> 2);
                    let lane = local & 3;
                    let chunk = &mut self.chunks[chunk_idx];
                    chunk.x0[lane] = rect.x0;
                    chunk.y0[lane] = rect.y0;
                    chunk.x1[lane] = rect.x1;
                    chunk.y1[lane] = rect.y1;
                }
            }
        }
        true
    }
}

struct HitIndex {
    built: bool,
    too_dense: bool,
    misses: u32,
    grid: Option<Box<HitGrid>>,
    overflow_hit: HitTest,
}

impl HitIndex {
    fn new() -> Self {
        Self {
            built: false,
            too_dense: false,
            misses: 0,
            grid: None,
            overflow_hit: HitTest::default(),
        }
    }

    #[inline]
    fn invalidate(&mut self) {
        self.built = false;
        self.too_dense = false;
        self.misses = 0;
    }
}

#[inline(always)]
fn shrink_safe_rect_miss(
    px: f32,
    py: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    sx0: &mut f32,
    sy0: &mut f32,
    sx1: &mut f32,
    sy1: &mut f32,
) {
    let dx = if px < x0 {
        x0 - px
    } else if px >= x1 {
        px - x1
    } else {
        -1.0
    };
    let dy = if py < y0 {
        y0 - py
    } else if py >= y1 {
        py - y1
    } else {
        -1.0
    };
    if dx > dy {
        if px < x0 {
            *sx1 = (*sx1).min(x0);
        } else {
            *sx0 = (*sx0).max(x1);
        }
    } else if py < y0 {
        *sy1 = (*sy1).min(y0);
    } else {
        *sy0 = (*sy0).max(y1);
    }
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaughtPrepaintToken(usize);

#[derive(Clone)]
struct CaughtPrepaint {
    token: CaughtPrepaintToken,
    range: Range<PrepaintStateIndex>,
    a11y_ids: Vec<accesskit::NodeId>,
}

struct PreparedTooltip {
    request_index: usize,
    prepaint: CaughtPrepaint,
    element: AnyElement,
}

struct DrawCheckpoint {
    prepaint: PrepaintStateIndex,
    paint: PaintIndex,
    scene: crate::scene::SceneMark,
    dispatch: crate::key_dispatch::DispatchMark,
    a11y: a11y::A11yMark,
    a11y_finished: usize,
    retained: usize,
    retained_subtrees: usize,
    retained_open_paints: usize,
    fast_layout: crate::fast::layout_key::LayoutKeyCheckpoint,
    hitbox_owners: SmallVec<[Option<HitboxId>; 32]>,
    caught_prepaints: usize,
    guards: usize,
    deferred_paint_hooks: usize,
    active_deferred_priority: Option<usize>,
    active_deferred_depth: usize,
    focus: Option<FocusId>,
    rem_sizes: usize,
    element_ids: usize,
    text_styles: usize,
    rendered: usize,
    offsets: usize,
    opacity: f32,
    masks: usize,
    image_caches: usize,
    refreshing: bool,
    view_cache_disabled: usize,
    access: usize,
}

/// For each element being prepainted, from the outermost, the first hitbox
/// it inserted, which holds the hitboxes inserted after it.
#[derive(Clone, Default)]
pub(crate) struct HitboxOwners(Rc<RefCell<SmallVec<[Option<HitboxId>; 32]>>>);

impl HitboxOwners {
    /// Opens a frame for an element, closed when the returned guard drops,
    /// even while unwinding.
    pub(crate) fn push(&self, owner: Option<HitboxId>) -> HitboxOwnerFrame {
        let mut owners = self.0.borrow_mut();
        let depth = owners.len();
        owners.push(owner);
        HitboxOwnerFrame {
            owners: self.clone(),
            depth,
        }
    }

    fn claim(&self, id: HitboxId) {
        if let Some(owner @ None) = self.0.borrow_mut().last_mut() {
            *owner = Some(id);
        }
    }

    fn parent(&self) -> Option<HitboxId> {
        self.0.borrow().iter().rev().find_map(|owner| *owner)
    }

    fn snapshot(&self) -> SmallVec<[Option<HitboxId>; 32]> {
        self.0.borrow().clone()
    }

    fn restore(&self, owners: SmallVec<[Option<HitboxId>; 32]>) {
        *self.0.borrow_mut() = owners;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

pub(crate) struct HitboxOwnerFrame {
    owners: HitboxOwners,
    depth: usize,
}

impl Drop for HitboxOwnerFrame {
    fn drop(&mut self) {
        self.owners.0.borrow_mut().truncate(self.depth);
    }
}

#[derive(Clone, Default)]
pub(crate) struct PrepaintStateIndex {
    pub(crate) hitboxes_index: usize,
    pub(crate) tooltips_index: usize,
    pub(crate) deferred_draws_index: usize,
    pub(crate) dispatch_tree_index: usize,
    pub(crate) accessed_element_states_index: usize,
    pub(crate) line_layout_index: LineLayoutIndex,
    pub(crate) fast_a11y_index: usize,
}

#[derive(Clone, Default)]
pub(crate) struct PaintIndex {
    pub(crate) scene_index: usize,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) debug_bounds_index: usize,
    pub(crate) fast: crate::fast::retained::FastPaintIndex,
    pub(crate) mouse_listeners_index: usize,
    pub(crate) input_handlers_index: usize,
    pub(crate) cursor_styles_index: usize,
    pub(crate) accessed_element_states_index: usize,
    pub(crate) tab_handle_index: usize,
    pub(crate) line_layout_index: LineLayoutIndex,
}

impl Frame {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn record_debug_bounds(&mut self, selector: String, bounds: Bounds<Pixels>) {
        self.debug_bounds.insert(selector.clone(), bounds);
        self.debug_bounds_records.push((selector, bounds));
    }

    #[cfg(any(test, feature = "test-support"))]
    fn truncate_debug_bounds(&mut self, index: usize) {
        if self.debug_bounds_records.len() <= index {
            return;
        }
        let dropped = self
            .debug_bounds_records
            .drain(index..)
            .map(|(selector, _)| selector)
            .collect::<FxHashSet<_>>();
        for selector in dropped {
            let earlier = self
                .debug_bounds_records
                .iter()
                .rev()
                .find(|(recorded, _)| *recorded == selector)
                .map(|(_, bounds)| *bounds);
            match earlier {
                Some(bounds) => {
                    self.debug_bounds.insert(selector, bounds);
                }
                None => {
                    self.debug_bounds.remove(&selector);
                }
            }
        }
    }

    pub(crate) fn new(dispatch_tree: DispatchTree) -> Self {
        Frame {
            focus: None,
            window_active: false,
            element_states: FxHashMap::default(),
            accessed_element_states: Vec::new(),
            mouse_listeners: Vec::new(),
            mouse_slots: MouseSlots::default(),
            dispatch_tree,
            scene: Scene::default(),
            fast_composition_starts: crate::fast::composition::SurfaceStarts::default(),
            fast_composition_input: crate::fast::composition::SurfaceInput::default(),
            hitboxes: Vec::new(),
            drag_preview_hitboxes: 0..0,
            window_control_hitboxes: Vec::new(),
            deferred_draws: Vec::new(),
            input_handlers: Vec::new(),
            tooltip_requests: Vec::new(),
            cursor_styles: Vec::new(),

            #[cfg(any(test, feature = "test-support"))]
            debug_bounds: FxHashMap::default(),
            #[cfg(any(test, feature = "test-support"))]
            debug_bounds_records: Vec::new(),

            #[cfg(any(feature = "inspector", debug_assertions))]
            next_inspector_instance_ids: FxHashMap::default(),

            #[cfg(any(feature = "inspector", debug_assertions))]
            inspector_hitboxes: FxHashMap::default(),
            tab_stops: TabStopMap::default(),
            viewport_size: Size::default(),
            retained: crate::fast::retained::RetainedSubtrees::default(),
            direct_ascii_layouts: Vec::new(),
            caught_prepaints: Vec::new(),
            next_caught_prepaint: 0,
            hit_cache: HitCacheFast::new(),
            hit_index: RefCell::new(HitIndex::new()),
        }
    }

    #[inline]
    pub(crate) fn invalidate_hit_index(&self) {
        self.hit_cache.invalidate();
        self.hit_index.borrow_mut().invalidate();
    }

    pub(crate) fn clear(&mut self) {
        self.element_states.clear();
        self.accessed_element_states.clear();
        for listener in self.mouse_listeners.drain(..).flatten() {
            self.mouse_slots.recycle(listener.callback);
        }
        self.dispatch_tree.clear();
        self.scene.clear();
        crate::fast::composition::SurfaceStarts::clear(&mut self.fast_composition_starts);
        self.input_handlers.clear();
        self.tooltip_requests.clear();
        self.cursor_styles.clear();
        self.hitboxes.clear();
        self.drag_preview_hitboxes = 0..0;
        self.invalidate_hit_index();
        crate::fast::composition::SurfaceInput::clear(&mut self.fast_composition_input);
        self.window_control_hitboxes.clear();
        self.deferred_draws.clear();
        self.tab_stops.clear();
        crate::fast::retained::RetainedSubtrees::clear(&mut self.retained);
        self.direct_ascii_layouts.clear();
        self.caught_prepaints.clear();
        self.next_caught_prepaint = 0;
        self.focus = None;

        #[cfg(any(test, feature = "test-support"))]
        {
            self.debug_bounds.clear();
            self.debug_bounds_records.clear();
        }

        #[cfg(any(feature = "inspector", debug_assertions))]
        {
            self.next_inspector_instance_ids.clear();
            self.inspector_hitboxes.clear();
        }
    }

    fn trim_idle_memory(&mut self) {
        fn trim_vec<T>(vec: &mut Vec<T>) {
            let keep = vec.len().max(128) * 2;
            if vec.capacity() > keep * 2 {
                vec.shrink_to(keep);
            }
        }
        fn trim_map<K, V>(map: &mut collections::FxHashMap<K, V>)
        where
            K: Eq + std::hash::Hash,
        {
            let keep = map.len().max(128) * 2;
            if map.capacity() > keep * 2 {
                map.shrink_to(keep);
            }
        }
        trim_map(&mut self.element_states);
        trim_vec(&mut self.accessed_element_states);
        trim_vec(&mut self.mouse_listeners);
        trim_vec(&mut self.hitboxes);
        trim_vec(&mut self.window_control_hitboxes);
        trim_vec(&mut self.deferred_draws);
        trim_vec(&mut self.input_handlers);
        trim_vec(&mut self.tooltip_requests);
        trim_vec(&mut self.cursor_styles);
        trim_vec(&mut self.direct_ascii_layouts);
        trim_vec(&mut self.caught_prepaints);
        self.scene.trim_idle_memory();
    }

    pub(crate) fn cursor_style(&self, window: &Window) -> Option<CursorStyle> {
        self.cursor_styles
            .iter()
            .rev()
            .fold_while(None, |style, request| match request.hitbox_id {
                None => Done(Some(request.style)),
                Some(hitbox_id) => Continue(style.or_else(|| {
                    hitbox_id
                        .is_hovered_ignoring_last_input(window)
                        .then_some(request.style)
                })),
            })
            .into_inner()
    }

    #[inline]
    pub(crate) fn hit_test(&self, position: Point<Pixels>) -> HitTest {
        let px = position.x.0;
        let py = position.y.0;
        if self.hit_cache.contains(px, py) {
            if !self.hit_cache.has_overflow.get() {
                let count = self.hit_cache.count.get() as usize;
                let ids = self.hit_cache.inline_ids.get();
                return HitTest {
                    ids: SmallVec::from_buf_and_len(ids, count),
                    hover_hitbox_count: self.hit_cache.hover_count.get() as usize,
                    native_view_holder_ids: SmallVec::new(),
                };
            }
            return self.hit_index.borrow().overflow_hit.clone();
        }
        self.hit_test_slow(position)
    }

    #[cfg(any(test, feature = "test-support", feature = "bench-support"))]
    #[inline]
    pub(crate) fn hit_test_count(&self, position: Point<Pixels>) -> usize {
        let px = position.x.0;
        let py = position.y.0;
        if self.hit_cache.contains(px, py) {
            return self.hit_cache.count.get() as usize;
        }
        self.hit_test_slow(position).ids.len()
    }

    #[inline]
    pub(crate) fn hit_test_contains_hover(&self, position: Point<Pixels>, id: HitboxId) -> bool {
        let px = position.x.0;
        let py = position.y.0;
        if self.hit_cache.contains(px, py) && !self.hit_cache.has_overflow.get() {
            let hover_count = self.hit_cache.hover_count.get() as usize;
            let ids = self.hit_cache.inline_ids.get();
            return ids[..hover_count].contains(&id);
        }
        let hit_test = self.hit_test(position);
        hit_test
            .ids
            .iter()
            .take(hit_test.hover_hitbox_count)
            .any(|hit_id| id == *hit_id)
    }

    #[cold]
    #[inline(never)]
    fn hit_test_slow(&self, position: Point<Pixels>) -> HitTest {
        if let Some(hit_test) = crate::fast::composition::hit_test(self, position) {
            return hit_test;
        }
        let px = position.x.0;
        let py = position.y.0;
        if !px.is_finite() || !py.is_finite() {
            return self.hit_test_direct_uncached(position);
        }

        let mut index = self.hit_index.borrow_mut();
        if !index.built {
            if index.too_dense || index.misses == 0 || self.hitboxes.len() < 16 {
                index.misses = index.misses.saturating_add(1);
                let (hit_test, sx0, sy0, sx1, sy1, cacheable) =
                    self.hit_test_scan_with_safe_rect(position, px, py);
                if cacheable {
                    if hit_test.ids.len() > 8 {
                        index.overflow_hit = hit_test.clone();
                    }
                    self.hit_cache.store(sx0, sy0, sx1, sy1, &hit_test);
                }
                return hit_test;
            }
            let grid = index.grid.get_or_insert_with(|| Box::new(HitGrid::new()));
            if !grid.build(self) {
                index.too_dense = true;
                let (hit_test, sx0, sy0, sx1, sy1, cacheable) =
                    self.hit_test_scan_with_safe_rect(position, px, py);
                if cacheable {
                    if hit_test.ids.len() > 8 {
                        index.overflow_hit = hit_test.clone();
                    }
                    self.hit_cache.store(sx0, sy0, sx1, sy1, &hit_test);
                }
                return hit_test;
            }
            index.built = true;
        }

        let grid = index.grid.as_ref().unwrap();
        let (hit_test, sx0, sy0, sx1, sy1, cacheable) = self.hit_test_grid(grid, position, px, py);
        if cacheable {
            if hit_test.ids.len() > 8 {
                index.overflow_hit = hit_test.clone();
            }
            self.hit_cache.store(sx0, sy0, sx1, sy1, &hit_test);
        }
        hit_test
    }

    fn hit_test_direct_uncached(&self, position: Point<Pixels>) -> HitTest {
        let mut set_hover_hitbox_count = false;
        let mut hit_test = HitTest::default();
        for (index, hitbox) in self.hitboxes.iter().enumerate().rev() {
            if self.drag_preview_hitboxes.contains(&index) {
                continue;
            }
            let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            if bounds.contains(&position) {
                hit_test.ids.push(hitbox.id);
                if !set_hover_hitbox_count
                    && hitbox.behavior == HitboxBehavior::BlockMouseExceptScroll
                {
                    hit_test.hover_hitbox_count = hit_test.ids.len();
                    set_hover_hitbox_count = true;
                }
                if hitbox.behavior == HitboxBehavior::BlockMouse {
                    if self
                        .scene
                        .native_views
                        .iter()
                        .any(|native_view| native_view.hitbox_id == hitbox.id)
                    {
                        let holders = self.holder_ids(index, position);
                        let covered = hit_test.ids[..hit_test.ids.len() - 1]
                            .iter()
                            .any(|id| !holders.contains(id));
                        if !covered {
                            hit_test.native_view_holder_ids = holders;
                        }
                    }
                    break;
                }
            }
        }
        if !set_hover_hitbox_count {
            hit_test.hover_hitbox_count = hit_test.ids.len();
        }
        hit_test
    }

    fn hit_test_scan_with_safe_rect(
        &self,
        position: Point<Pixels>,
        px: f32,
        py: f32,
    ) -> (HitTest, f32, f32, f32, f32, bool) {
        let mut set_hover_hitbox_count = false;
        let mut hit_test = HitTest::default();
        let mut sx0 = f32::NEG_INFINITY;
        let mut sy0 = f32::NEG_INFINITY;
        let mut sx1 = f32::INFINITY;
        let mut sy1 = f32::INFINITY;
        let mut cacheable = true;
        let has_native_views = !self.scene.native_views.is_empty();

        for (index, hitbox) in self.hitboxes.iter().enumerate().rev() {
            if self.drag_preview_hitboxes.contains(&index) {
                continue;
            }
            let clipped = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            let x0 = clipped.origin.x.0;
            let y0 = clipped.origin.y.0;
            let x1 = (clipped.origin.x + clipped.size.width).0;
            let y1 = (clipped.origin.y + clipped.size.height).0;
            if !(x0 < x1 && y0 < y1) {
                continue;
            }
            if px >= x0 && px < x1 && py >= y0 && py < y1 {
                sx0 = sx0.max(x0);
                sx1 = sx1.min(x1);
                sy0 = sy0.max(y0);
                sy1 = sy1.min(y1);
                hit_test.ids.push(hitbox.id);
                if !set_hover_hitbox_count
                    && hitbox.behavior == HitboxBehavior::BlockMouseExceptScroll
                {
                    hit_test.hover_hitbox_count = hit_test.ids.len();
                    set_hover_hitbox_count = true;
                }
                if hitbox.behavior == HitboxBehavior::BlockMouse {
                    if has_native_views
                        && self
                            .scene
                            .native_views
                            .iter()
                            .any(|native_view| native_view.hitbox_id == hitbox.id)
                    {
                        cacheable = false;
                        let holders = self.holder_ids(index, position);
                        let covered = hit_test.ids[..hit_test.ids.len() - 1]
                            .iter()
                            .any(|id| !holders.contains(id));
                        if !covered {
                            hit_test.native_view_holder_ids = holders;
                        }
                    }
                    break;
                }
            } else {
                shrink_safe_rect_miss(
                    px, py, x0, y0, x1, y1, &mut sx0, &mut sy0, &mut sx1, &mut sy1,
                );
            }
        }
        if !set_hover_hitbox_count {
            hit_test.hover_hitbox_count = hit_test.ids.len();
        }
        (hit_test, sx0, sy0, sx1, sy1, cacheable)
    }

    fn hit_test_grid(
        &self,
        grid: &HitGrid,
        position: Point<Pixels>,
        px: f32,
        py: f32,
    ) -> (HitTest, f32, f32, f32, f32, bool) {
        let gx = HitGrid::col_for(px, grid.origin_x, grid.inv_cell_w, &grid.x_edges);
        let gy = HitGrid::col_for(py, grid.origin_y, grid.inv_cell_h, &grid.y_edges);
        let cell = gy * HIT_GRID_COLS + gx;
        let mut sx0 = grid.x_edges[gx];
        let mut sx1 = grid.x_edges[gx + 1];
        let mut sy0 = grid.y_edges[gy];
        let mut sy1 = grid.y_edges[gy + 1];
        let mut set_hover_hitbox_count = false;
        let mut hit_test = HitTest::default();
        let mut cacheable = true;

        let chunk_start = grid.cell_chunk_offsets[cell] as usize;
        let chunk_end = grid.cell_chunk_offsets[cell + 1] as usize;
        let meta_base = grid.cell_meta_offsets[cell] as usize;
        let meta_end = grid.cell_meta_offsets[cell + 1] as usize;

        #[cfg(target_arch = "aarch64")]
        {
            use std::arch::aarch64::*;
            unsafe {
                let vpx = vdupq_n_f32(px);
                let vpy = vdupq_n_f32(py);
                let vneg1 = vdupq_n_f32(-1.0);
                let vpos_inf = vdupq_n_f32(f32::INFINITY);
                let vneg_inf = vdupq_n_f32(f32::NEG_INFINITY);
                let mut vsx0 = vdupq_n_f32(sx0);
                let mut vsy0 = vdupq_n_f32(sy0);
                let mut vsx1 = vdupq_n_f32(sx1);
                let mut vsy1 = vdupq_n_f32(sy1);

                'chunks: for (chunk_offset, chunk) in
                    grid.chunks[chunk_start..chunk_end].iter().enumerate()
                {
                    let vx0 = vld1q_f32(chunk.x0.as_ptr());
                    let vy0 = vld1q_f32(chunk.y0.as_ptr());
                    let vx1 = vld1q_f32(chunk.x1.as_ptr());
                    let vy1 = vld1q_f32(chunk.y1.as_ptr());

                    let hit = vandq_u32(
                        vandq_u32(vcgeq_f32(vpx, vx0), vcltq_f32(vpx, vx1)),
                        vandq_u32(vcgeq_f32(vpy, vy0), vcltq_f32(vpy, vy1)),
                    );

                    if vmaxvq_u32(hit) == 0 {
                        let left_of = vcltq_f32(vpx, vx0);
                        let right_of = vcgeq_f32(vpx, vx1);
                        let above = vcltq_f32(vpy, vy0);
                        let below = vcgeq_f32(vpy, vy1);

                        let dx = vbslq_f32(
                            left_of,
                            vsubq_f32(vx0, vpx),
                            vbslq_f32(right_of, vsubq_f32(vpx, vx1), vneg1),
                        );
                        let dy = vbslq_f32(
                            above,
                            vsubq_f32(vy0, vpy),
                            vbslq_f32(below, vsubq_f32(vpy, vy1), vneg1),
                        );
                        let use_x = vcgtq_f32(dx, dy);

                        vsx1 = vminq_f32(vsx1, vbslq_f32(vandq_u32(use_x, left_of), vx0, vpos_inf));
                        vsx0 =
                            vmaxq_f32(vsx0, vbslq_f32(vandq_u32(use_x, right_of), vx1, vneg_inf));
                        vsy1 = vminq_f32(vsy1, vbslq_f32(vbicq_u32(above, use_x), vy0, vpos_inf));
                        vsy0 = vmaxq_f32(vsy0, vbslq_f32(vbicq_u32(below, use_x), vy1, vneg_inf));
                        continue;
                    }

                    let base = meta_base + chunk_offset * 4;
                    let lanes = (meta_end - base).min(4);
                    for lane in 0..lanes {
                        let x0 = chunk.x0[lane];
                        let y0 = chunk.y0[lane];
                        let x1 = chunk.x1[lane];
                        let y1 = chunk.y1[lane];
                        if px >= x0 && px < x1 && py >= y0 && py < y1 {
                            sx0 = sx0.max(x0);
                            sx1 = sx1.min(x1);
                            sy0 = sy0.max(y0);
                            sy1 = sy1.min(y1);
                            let meta = grid.metas[base + lane];
                            hit_test.ids.push(meta.id);
                            if !set_hover_hitbox_count
                                && meta.behavior == HIT_BEHAVIOR_BLOCK_EXCEPT_SCROLL
                            {
                                hit_test.hover_hitbox_count = hit_test.ids.len();
                                set_hover_hitbox_count = true;
                            }
                            if meta.behavior == HIT_BEHAVIOR_BLOCK_MOUSE {
                                if meta.flags & HIT_FLAG_NATIVE_VIEW != 0 {
                                    cacheable = false;
                                    let holders =
                                        self.holder_ids(meta.frame_index as usize, position);
                                    let covered = hit_test.ids[..hit_test.ids.len() - 1]
                                        .iter()
                                        .any(|id| !holders.contains(id));
                                    if !covered {
                                        hit_test.native_view_holder_ids = holders;
                                    }
                                }
                                break 'chunks;
                            }
                        } else {
                            shrink_safe_rect_miss(
                                px, py, x0, y0, x1, y1, &mut sx0, &mut sy0, &mut sx1, &mut sy1,
                            );
                        }
                    }
                }

                sx0 = sx0.max(vmaxvq_f32(vsx0));
                sy0 = sy0.max(vmaxvq_f32(vsy0));
                sx1 = sx1.min(vminvq_f32(vsx1));
                sy1 = sy1.min(vminvq_f32(vsy1));
            }
        }

        #[cfg(not(target_arch = "aarch64"))]
        {
            'chunks: for (chunk_offset, chunk) in
                grid.chunks[chunk_start..chunk_end].iter().enumerate()
            {
                let base = meta_base + chunk_offset * 4;
                let lanes = (meta_end - base).min(4);
                for lane in 0..lanes {
                    let x0 = chunk.x0[lane];
                    let y0 = chunk.y0[lane];
                    let x1 = chunk.x1[lane];
                    let y1 = chunk.y1[lane];
                    if px >= x0 && px < x1 && py >= y0 && py < y1 {
                        sx0 = sx0.max(x0);
                        sx1 = sx1.min(x1);
                        sy0 = sy0.max(y0);
                        sy1 = sy1.min(y1);
                        let meta = grid.metas[base + lane];
                        hit_test.ids.push(meta.id);
                        if !set_hover_hitbox_count
                            && meta.behavior == HIT_BEHAVIOR_BLOCK_EXCEPT_SCROLL
                        {
                            hit_test.hover_hitbox_count = hit_test.ids.len();
                            set_hover_hitbox_count = true;
                        }
                        if meta.behavior == HIT_BEHAVIOR_BLOCK_MOUSE {
                            if meta.flags & HIT_FLAG_NATIVE_VIEW != 0 {
                                cacheable = false;
                                let holders = self.holder_ids(meta.frame_index as usize, position);
                                let covered = hit_test.ids[..hit_test.ids.len() - 1]
                                    .iter()
                                    .any(|id| !holders.contains(id));
                                if !covered {
                                    hit_test.native_view_holder_ids = holders;
                                }
                            }
                            break 'chunks;
                        }
                    } else {
                        shrink_safe_rect_miss(
                            px, py, x0, y0, x1, y1, &mut sx0, &mut sy0, &mut sx1, &mut sy1,
                        );
                    }
                }
            }
        }

        if !set_hover_hitbox_count {
            hit_test.hover_hitbox_count = hit_test.ids.len();
        }
        (hit_test, sx0, sy0, sx1, sy1, cacheable)
    }

    /// The hitboxes at `position` of the elements that hold the one at
    /// `index`, from the innermost, as far as one that blocks the mouse.
    fn holder_ids(&self, index: usize, position: Point<Pixels>) -> SmallVec<[HitboxId; 4]> {
        let mut ids = SmallVec::new();
        let mut parent = self.hitboxes[index].parent;
        for holder in self.hitboxes[..index].iter().rev() {
            if parent.is_none() {
                break;
            }
            if Some(holder.id) != parent {
                continue;
            }
            parent = holder.parent;
            let bounds = holder.bounds.intersect(&holder.content_mask.bounds);
            if !bounds.contains(&position) {
                continue;
            }
            ids.push(holder.id);
            if holder.behavior != HitboxBehavior::Normal {
                break;
            }
        }
        ids
    }

    pub(crate) fn focus_path(&self) -> SmallVec<[FocusId; 8]> {
        self.focus
            .map(|focus_id| self.dispatch_tree.focus_path(focus_id))
            .unwrap_or_default()
    }

    pub(crate) fn finish(&mut self, prev_frame: &mut Self) {
        if !prev_frame.element_states.is_empty() {
            let states = &mut prev_frame.element_states;
            for key in &self.accessed_element_states {
                if let Some(state) = states.get_mut(key) {
                    state.kept = true;
                }
            }
            states.retain(|_, state| mem::take(&mut state.kept));
            if states.len() > self.element_states.len() {
                mem::swap(states, &mut self.element_states);
            }
            self.element_states.extend(states.drain());
        }

        self.scene.finish();
        if !self.scene.native_views.is_empty() {
            self.invalidate_hit_index();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub(crate) enum InputModality {
    Mouse,
    Keyboard,
    Touch,
}

#[derive(Default)]
struct AtlasSweep {
    live_tiles: FxHashSet<(crate::AtlasTextureId, u32)>,
    visited_scenes: FxHashSet<*const crate::Scene>,
    layer_count: usize,
    skipped_draws: u8,
}

struct UploadedAtlasEntry {
    image: std::sync::Weak<RenderImage>,
    tiles: SmallVec<[(crate::AtlasKey, crate::AtlasTextureId, crate::TileId); 2]>,
}

#[allow(missing_docs)]
pub fn native_view_area(bounds: Bounds<Pixels>, radii: Corners<Pixels>) -> Bounds<Pixels> {
    let clearance = |a: Pixels, b: Pixels| {
        px((f32::from(a.max(b)) * (1. - std::f32::consts::FRAC_1_SQRT_2)).ceil())
    };
    Bounds::from_corners(
        crate::point(
            bounds.left() + clearance(radii.top_left, radii.bottom_left),
            bounds.top() + clearance(radii.top_left, radii.top_right),
        ),
        crate::point(
            bounds.right() - clearance(radii.top_right, radii.bottom_right),
            bounds.bottom() - clearance(radii.bottom_left, radii.bottom_right),
        ),
    )
}

/// Holds the state for a specific window.
pub struct Window {
    pub(crate) handle: AnyWindowHandle,
    pub(crate) invalidator: WindowInvalidator,
    pub(crate) removed: bool,
    pub(crate) icon_generation: u64,
    pub(crate) platform_window: Box<dyn PlatformWindow>,
    pub(crate) display_id: Option<DisplayId>,
    pub(crate) display_observers: SingleSubscriberSet<AnyObserver>,
    is_resizable: bool,
    is_minimizable: bool,
    last_window_bounds: WindowBounds,
    pub(crate) sprite_atlas: Arc<dyn PlatformAtlas>,
    pub(crate) atlas_instance_id: u64,
    uploaded_images: FxHashMap<crate::ImageId, UploadedAtlasEntry>,
    pub(crate) pending_atlas_sweep: bool,
    pub(crate) has_deferred_atlas_drops: bool,
    atlas_sweep: AtlasSweep,
    #[cfg(test)]
    pub(crate) atlas_scene_scans: usize,
    pub(crate) text_system: Rc<WindowTextSystem>,
    text_rendering_mode: Rc<Cell<TextRenderingMode>>,
    rem_size: Pixels,
    /// The stack of override values for the window's rem size.
    ///
    /// This is used by `with_rem_size` to allow rendering an element tree with
    /// a given rem size.
    pub(crate) rem_size_override_stack: SmallVec<[Pixels; 8]>,
    pub(crate) viewport_size: Size<Pixels>,
    pub(crate) layout_engine: Option<TaffyLayoutEngine>,
    prepaint_layout_id: Option<LayoutId>,
    frame_stall: crate::fast::misc::frame_stall::FrameStall,
    presents_submitted: u64,
    owes_present: bool,
    pub(crate) fast_layout: crate::fast::layout_key::WindowLayout,
    pub(crate) root: Option<AnyView>,
    pub(crate) element_id_stack: ElementIdStack,
    pub(crate) global_ids: crate::fast::global_id::GlobalIdCache,
    reused_hitbox_ids: FxHashSet<HitboxId>,
    pub(crate) splice_scratch: crate::fast::splice::SpliceScratch,
    pub(crate) retained_state: crate::fast::retained::RetainedState,
    pub(crate) text_style_stack: crate::fast::text_style::TextStyleStack,
    pub(crate) fast_glyph_bounds: crate::fast::glyphs::GlyphBoundsCache,
    pub(crate) fast_glyph_transformation: crate::fast::glyph_transform::GlyphTransformation,
    pub(crate) fast_layers: crate::fast::layers::WindowLayers,
    pub(crate) fast_composition: crate::fast::composition::WindowCompositionHandle,
    pub(crate) fast_popups: crate::fast::beyond_window::WindowPopups,
    foreign_window_shades: Vec<ForeignWindowShade>,
    pub(crate) rendered_entity_stack: Vec<EntityId>,
    pub(crate) element_offset_stack: Vec<Point<Pixels>>,
    pub(crate) element_opacity: f32,
    pub(crate) content_mask_stack: Vec<ContentMask<Pixels>>,
    pub(crate) requested_autoscroll: Option<Bounds<Pixels>>,
    /// The [`TextInputConfiguration`] most recently forwarded to the platform
    /// window, so that only actual changes are forwarded (reconfiguring a live
    /// input session can restart the IME connection).
    last_text_input_configuration: Option<TextInputConfiguration>,
    focused_text_input: Option<FocusId>,
    pub(crate) image_cache_stack: Vec<AnyImageCache>,
    pub(crate) rendered_frame: Frame,
    pub(crate) next_frame: Frame,
    next_hitbox_id: HitboxId,
    /// For each element being prepainted, from the outermost, the first
    /// hitbox it inserted, which holds the hitboxes inserted after it.
    pub(crate) hitbox_owners: HitboxOwners,
    native_views: Vec<std::rc::Weak<NativeViewState>>,
    next_native_view_id: u64,
    pub(crate) next_tooltip_id: TooltipId,
    pub(crate) tooltip_bounds: Option<TooltipBounds>,
    pub(crate) next_frame_callbacks: Rc<RefCell<Vec<FrameCallback>>>,
    pub(crate) dirty_views: FxHashSet<EntityId>,
    pub(crate) guard_stack: Vec<Rc<std::cell::Cell<bool>>>,
    pub(crate) deferred_paint_stack: Vec<DeferredPaintHook>,
    pub(crate) active_deferred_priority: Option<usize>,
    active_deferred_depth: usize,
    pub(crate) scene_replay_drift: Vec<(usize, isize)>,
    pub(crate) view_cache_hits: FxHashSet<EntityId>,
    pub(crate) view_cache_hit_log: Vec<(EntityId, bool)>,
    focus_listeners: SingleSubscriberSet<AnyWindowFocusListener>,
    pub(crate) focus_lost_listeners: SingleSubscriberSet<AnyObserver>,
    focus_lost_path: SmallVec<[FocusId; 8]>,
    pub(crate) default_prevented: bool,
    pub(crate) mouse_position: Point<Pixels>,
    pub(crate) mouse_hit_test: HitTest,
    pointer_exited: bool,
    press_mark: Option<PressMark>,
    pointer_exits: u64,
    last_drag_move: Option<(Point<Pixels>, MouseButton, Modifiers)>,
    modifiers: Modifiers,
    capslock: Capslock,
    scale_factor: f32,
    pub(crate) bounds_observers: SingleSubscriberSet<AnyObserver>,
    appearance: WindowAppearance,
    pub(crate) appearance_observers: SingleSubscriberSet<AnyObserver>,
    pub(crate) button_layout_observers: SingleSubscriberSet<AnyObserver>,
    pub(crate) active: Rc<Cell<bool>>,
    visibility: WindowVisibility,
    pub(crate) visibility_observers:
        SingleSubscriberSet<Box<dyn FnMut(WindowVisibility, &mut Window, &mut App) -> bool>>,
    frame_presented_observers: SingleSubscriberSet<FramePresentedObserver>,
    next_frame_origin: Cell<Option<&'static std::panic::Location<'static>>>,
    input_latency_observers: SingleSubscriberSet<InputLatencyObserver>,
    control_clicks: std::cell::OnceCell<Box<control_click::ControlClicks>>,
    input_latency_wired: Cell<bool>,
    draw_phases: Option<(Instant, DrawPhases)>,
    unpresented_frame: Option<DrawnFrame>,
    presentation_retry: Option<(Instant, Duration)>,
    pub(crate) hovered: Rc<Cell<bool>>,
    pub(crate) needs_present: Rc<Cell<bool>>,
    /// The rendered scene's [`Scene::animation_frame_interval`]. While it is
    /// `Some`, the scene must keep being presented even when nothing is redrawn.
    scene_animation_interval: Rc<Cell<Option<Duration>>>,
    /// Tracks recent input event timestamps to determine if input is arriving at a high rate.
    /// Used to selectively enable VRR optimization only when input rate exceeds 60fps.
    pub(crate) input_rate_tracker: Rc<RefCell<InputRateTracker>>,
    #[cfg(feature = "profiler")]
    pub(crate) window_profiler: profiler::WindowProfiler,
    pub(crate) last_input_modality: InputModality,
    touch_gestures: TouchGestureRecognizer,
    touch_prediction_enabled: bool,
    long_press_timer: Option<Task<()>>,
    long_press_capture: Option<EntityId>,
    drag_outlived_activation: Option<EntityId>,
    pub(crate) refreshing: bool,
    pub(crate) view_cache_disabled: usize,
    force_render_epoch: u64,
    pending_asset_loads: u64,
    pub(crate) activation_observers: SingleSubscriberSet<AnyObserver>,
    pub(crate) focus: Option<FocusId>,
    focus_enabled: bool,
    /// Incremented every time focus moves. Used to invalidate a
    /// pending keyboard activation state when focus changes.
    pub(crate) focus_generation: u64,
    pending_input: Option<PendingInput>,
    pending_modifier: ModifierState,
    last_key_down_held: Option<bool>,
    pub(crate) pending_input_observers: SingleSubscriberSet<AnyObserver>,
    key_sequence_interruptions: SingleSubscriberSet<AnyObserver>,
    prompt: Option<RenderablePromptHandle>,
    pub(crate) client_inset: Option<Pixels>,
    pub(crate) client_corner_radii: Corners<Pixels>,
    /// The hitbox that has captured the pointer, if any.
    /// While captured, mouse events route to this hitbox regardless of hit testing.
    pub(crate) captured_hitbox: Option<HitboxId>,
    #[cfg(any(feature = "inspector", debug_assertions))]
    pub(crate) inspector: Option<Entity<Inspector>>,
    #[cfg(feature = "profiler")]
    debug_frame_overlay: crate::debug_overlay::DebugFrameOverlay,
    pub(crate) a11y: A11y,
    clean_frame: Option<CleanFrameSnapshot>,
}

struct CleanFrameSnapshot {
    root_entity: EntityId,
    change_count: u64,
    invalidator_updates: usize,
    layout_changes: u64,
    viewport_size: Size<Pixels>,
    scale_factor_bits: u32,
    rem_size_bits: u32,
    appearance: WindowAppearance,
    window_active: bool,
    focus: Option<FocusId>,
    focus_generation: u64,
    mouse_position: Point<Pixels>,
    pointer_exited: bool,
    pointer_exits: u64,
    captured_hitbox: Option<HitboxId>,
    last_input_modality: InputModality,
    modifiers: Modifiers,
    capslock: Capslock,
    client_corner_radii: Corners<Pixels>,
    client_inset: Option<Pixels>,
    font_generation: usize,
    force_render_epoch: u64,
    icon_generation: u64,
    pending_asset_loads: u64,
    text_rendering_mode: TextRenderingMode,
    hover_frozen: bool,
    surfaces_placed: u64,
    retained_node_count: u64,
    cached_entities: SmallVec<[EntityId; 4]>,
}

#[derive(Clone, Debug, Default)]
struct ModifierState {
    modifiers: Modifiers,
    saw_other_input: bool,
}

/// Tracks input event timestamps to determine if input is arriving at a high rate.
/// Used for selective VRR (Variable Refresh Rate) optimization.
#[derive(Clone)]
pub(crate) struct InputRateTracker {
    timestamps: Vec<Instant>,
    window: Duration,
    inputs_per_second: u32,
    sustain_until: Instant,
    sustain_duration: Duration,
    interactive_until: Option<Instant>,
    interactive_clock: Rc<dyn Fn() -> Instant>,
}

const FRAME_INTERVAL_TOLERANCE: Duration = Duration::from_millis(1);

const INTERACTIVE_MOTION_HOLD: Duration = Duration::from_millis(100);

const INTERACTIVE_INPUT_HOLD: Duration = Duration::from_millis(250);

const MIN_PAINT_SCALE: f32 = 1e-3;

/// Where [`Window::paint_image_mask`] keeps the alpha of an image's frame in
/// the monochrome atlas.
fn image_atlas_params(
    image: &RenderImage,
    frame_index: usize,
    accepts_half_floats: bool,
) -> RenderImageParams {
    RenderImageParams {
        image_id: image.id,
        frame_index,
        half_float: accepts_half_floats && image.is_half_float(),
    }
}

fn image_mask_params(image: &RenderImage, frame_index: usize) -> RenderSvgParams {
    RenderSvgParams {
        path: format!("gpui-image-mask/{}/{frame_index}", image.id.0).into(),
        size: image.size(frame_index),
    }
}

/// What [`Window::push_transform`] changed, for [`Window::pop_transform`] to restore.
#[must_use]
pub(crate) struct PushedScale(Option<Option<crate::PaintTransform>>);

/// Keeps throttled frames on a stable cadence despite callback delivery jitter.
#[derive(Default)]
struct FramePacer {
    last_frame: Option<Instant>,
}

impl FramePacer {
    fn should_defer(&mut self, now: Instant, minimum_interval: Option<Duration>) -> bool {
        if let Some(interval) = minimum_interval
            && let Some(last_frame) = self.last_frame
        {
            let deadline = last_frame + interval;
            if now + FRAME_INTERVAL_TOLERANCE < deadline {
                return true;
            }
            // Correct small dispatch delays without shifting subsequent deadlines,
            // but bound the correction to a quarter interval. Larger delays restart
            // the cadence so recovery cannot produce closely spaced catch-up frames.
            self.last_frame = Some(if now.saturating_duration_since(deadline) <= interval / 4 {
                deadline
            } else {
                now
            });
        } else {
            self.last_frame = Some(now);
        }
        false
    }
}

fn minimum_frame_interval(
    should_throttle: bool,
    inactive_without_high_rate_input: bool,
    interactive: bool,
    inactive_frame_interval: Option<Duration>,
    low_power_frame_interval: Option<Duration>,
    thermal_frame_interval: Option<Duration>,
    thermal_state: ThermalState,
    power_mode: crate::PowerMode,
) -> Option<Duration> {
    if !should_throttle {
        return None;
    }

    [
        inactive_frame_interval.filter(|_| inactive_without_high_rate_input && !interactive),
        low_power_frame_interval
            .filter(|_| power_mode == crate::PowerMode::LowPower && !interactive),
        thermal_frame_interval.filter(|_| {
            matches!(
                thermal_state,
                ThermalState::Critical | ThermalState::Serious
            )
        }),
    ]
    .into_iter()
    .flatten()
    .max()
}

fn drives_interactive_motion(event: &PlatformInput) -> bool {
    match event {
        PlatformInput::Scroll(_)
        | PlatformInput::Pinch(_)
        | PlatformInput::TouchDrag(_)
        | PlatformInput::Touch(_) => true,
        PlatformInput::MouseMove(event) => event.pressed_button.is_some(),
        PlatformInput::FileDrop(
            FileDropEvent::Entered { .. }
            | FileDropEvent::ItemsEntered { .. }
            | FileDropEvent::Pending { .. },
        ) => true,
        _ => false,
    }
}

impl Default for InputRateTracker {
    fn default() -> Self {
        Self {
            timestamps: Vec::new(),
            window: Duration::from_millis(100),
            inputs_per_second: 60,
            sustain_until: Instant::now(),
            sustain_duration: Duration::from_millis(150),
            interactive_until: None,
            interactive_clock: Rc::new(Instant::now),
        }
    }
}

impl InputRateTracker {
    pub fn record_input(&mut self) {
        let now = Instant::now();
        self.timestamps.push(now);
        self.prune_old_timestamps(now);

        let min_events = self.inputs_per_second as u128 * self.window.as_millis() / 1000;
        if self.timestamps.len() as u128 >= min_events {
            self.sustain_until = now + self.sustain_duration;
        }
    }

    pub fn is_high_rate(&self) -> bool {
        Instant::now() < self.sustain_until
    }

    pub(crate) fn hold_interactive(&mut self, until: Instant) {
        if self.interactive_until.is_none_or(|held| held < until) {
            self.interactive_until = Some(until);
        }
    }

    pub(crate) fn is_interactive_at(&self, now: Instant) -> bool {
        self.interactive_until.is_some_and(|until| now < until)
    }

    pub(crate) fn with_interactive_clock(clock: Rc<dyn Fn() -> Instant>) -> Self {
        Self {
            interactive_clock: clock,
            ..Self::default()
        }
    }

    pub(crate) fn hold_interactive_for(&mut self, hold: Duration) {
        let until = (self.interactive_clock)() + hold;
        self.hold_interactive(until);
    }

    pub(crate) fn is_interactive(&self) -> bool {
        self.is_interactive_at((self.interactive_clock)())
    }

    fn prune_old_timestamps(&mut self, now: Instant) {
        self.timestamps
            .retain(|&t| now.duration_since(t) <= self.window);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DrawPhase {
    None,
    Prepaint,
    Paint,
    Focus,
}

pub(crate) const PENDING_INPUT_TIMEOUT: Duration = Duration::from_secs(1);

/// Pending input for a potential multi-stroke key binding.
pub struct PendingInputStatus<'a> {
    keystrokes: &'a [Keystroke],
    timeout: Option<PendingInputTimeoutStatus>,
}

impl<'a> PendingInputStatus<'a> {
    /// Returns the keystrokes entered so far.
    pub fn keystrokes(&self) -> &'a [Keystroke] {
        self.keystrokes
    }

    /// Returns the timeout state for flushing this input, if it needs a timeout.
    pub fn timeout(&self) -> Option<PendingInputTimeoutStatus> {
        self.timeout
    }
}

/// The timeout state for pending input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PendingInputTimeoutStatus {
    duration: Duration,
    remaining: Duration,
    started_at: Option<Instant>,
    paused: bool,
}

impl PendingInputTimeoutStatus {
    /// Returns the full timeout duration.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Returns the duration remaining before pending input is flushed.
    pub fn remaining(&self, cx: &App) -> Duration {
        self.started_at
            .map(|started_at| {
                self.remaining
                    .saturating_sub(cx.background_executor().now() - started_at)
            })
            .unwrap_or(self.remaining)
    }

    /// Returns whether the timeout is paused.
    pub fn is_paused(&self) -> bool {
        self.paused
    }
}

#[derive(Debug)]
struct PendingInputTimeout {
    duration: Duration,
    remaining: Duration,
    state: PendingInputTimeoutState,
}

#[derive(Debug)]
enum PendingInputTimeoutState {
    Running { started_at: Instant, task: Task<()> },
    Paused { pause: PendingInputTimeoutPause },
}

#[derive(Debug)]
struct PendingInputTimeoutPause {
    owner_id: EntityId,
    _release_subscription: Subscription,
}

impl PendingInputTimeout {
    fn is_paused(&self) -> bool {
        matches!(&self.state, PendingInputTimeoutState::Paused { .. })
    }

    fn pause(&mut self, pause: PendingInputTimeoutPause, now: Instant) -> bool {
        match std::mem::replace(&mut self.state, PendingInputTimeoutState::Paused { pause }) {
            PendingInputTimeoutState::Running { started_at, task } => {
                self.remaining = self.remaining.saturating_sub(now - started_at);
                drop(task);
                true
            }
            previous_state @ PendingInputTimeoutState::Paused { .. } => {
                self.state = previous_state;
                false
            }
        }
    }

    fn pause_owner_id(&self) -> Option<EntityId> {
        match &self.state {
            PendingInputTimeoutState::Running { .. } => None,
            PendingInputTimeoutState::Paused { pause } => Some(pause.owner_id),
        }
    }

    fn resume(&mut self, owner_id: EntityId, started_at: Instant, task: Task<()>) -> bool {
        match std::mem::replace(
            &mut self.state,
            PendingInputTimeoutState::Running { started_at, task },
        ) {
            PendingInputTimeoutState::Paused { pause } if pause.owner_id == owner_id => true,
            previous_state => {
                self.state = previous_state;
                false
            }
        }
    }

    fn reset_duration(&mut self, duration: Duration) {
        self.duration = duration;
        self.remaining = duration;
    }

    fn status(&self) -> PendingInputTimeoutStatus {
        let (started_at, paused) = match &self.state {
            PendingInputTimeoutState::Running { started_at, .. } => (Some(*started_at), false),
            PendingInputTimeoutState::Paused { .. } => (None, true),
        };
        PendingInputTimeoutStatus {
            duration: self.duration,
            remaining: self.remaining,
            started_at,
            paused,
        }
    }
}

#[derive(Default, Debug)]
struct PendingInput {
    keystrokes: SmallVec<[Keystroke; 1]>,
    focus: Option<FocusId>,
    timeout: Option<PendingInputTimeout>,
}

pub(crate) struct ElementStateBox {
    kept: bool,
    pub(crate) inner: Box<dyn Any>,
    #[cfg(debug_assertions)]
    pub(crate) type_name: &'static str,
}

fn default_bounds(
    active_window_bounds: Option<WindowBounds>,
    display: Option<&dyn PlatformDisplay>,
) -> WindowBounds {
    const CASCADE_OFFSET: f32 = 25.0;

    let default_placement = || Bounds::new(point(px(0.), px(0.)), DEFAULT_WINDOW_SIZE);

    // Use visible_bounds to exclude taskbar/dock areas
    let display_bounds = display
        .map(|d| d.visible_bounds())
        .unwrap_or_else(default_placement);

    let (
        Bounds {
            origin: base_origin,
            size: base_size,
        },
        window_bounds_ctor,
    ): (_, fn(Bounds<Pixels>) -> WindowBounds) = match active_window_bounds {
        Some(bounds) => match bounds {
            WindowBounds::Windowed(bounds) => (bounds, WindowBounds::Windowed),
            WindowBounds::Maximized(bounds) => (bounds, WindowBounds::Maximized),
            WindowBounds::Fullscreen(bounds) => (bounds, WindowBounds::Fullscreen),
        },
        None => (
            display
                .map(|d| d.default_bounds())
                .unwrap_or_else(default_placement),
            WindowBounds::Windowed,
        ),
    };

    let cascade_offset = point(px(CASCADE_OFFSET), px(CASCADE_OFFSET));
    let proposed_origin = base_origin + cascade_offset;
    let proposed_bounds = Bounds::new(proposed_origin, base_size);

    let display_right = display_bounds.origin.x + display_bounds.size.width;
    let display_bottom = display_bounds.origin.y + display_bounds.size.height;
    let window_right = proposed_bounds.origin.x + proposed_bounds.size.width;
    let window_bottom = proposed_bounds.origin.y + proposed_bounds.size.height;

    let fits_horizontally = window_right <= display_right;
    let fits_vertically = window_bottom <= display_bottom;

    let final_origin = match (fits_horizontally, fits_vertically) {
        (true, true) => proposed_origin,
        (false, true) => point(display_bounds.origin.x, base_origin.y),
        (true, false) => point(base_origin.x, display_bounds.origin.y),
        (false, false) => display_bounds.origin,
    };
    window_bounds_ctor(Bounds::new(final_origin, base_size))
}

impl Window {
    pub(crate) fn new(
        handle: AnyWindowHandle,
        options: WindowOptions,
        cx: &mut App,
    ) -> Result<Self> {
        let WindowOptions {
            window_bounds,
            titlebar,
            focus,
            show,
            kind,
            is_movable,
            app_owns_titlebar_drag,
            inactive_frame_interval,
            low_power_frame_interval,
            thermal_frame_interval,
            is_resizable,
            is_minimizable,
            display_id,
            window_background,
            app_id,
            window_min_size,
            window_decorations,
            icon,
            #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
            tabbing_identifier,
            #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
            use_display_p3,
            #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
            deep_color,
            host_window,
            keeps_key_appearance,
        } = options;

        let initial_window_title = titlebar
            .as_ref()
            .and_then(|titlebar| titlebar.title.clone());

        let active_window_placement = cx.active_window_placement();
        // Explicit bounds only make sense on the display they were computed for.
        let target_display_id = display_id.or_else(|| {
            active_window_placement
                .filter(|_| window_bounds.is_none())
                .and_then(|(display_id, _)| display_id)
        });
        let display = target_display_id
            .and_then(|display_id| cx.find_display(display_id))
            .or_else(|| cx.primary_display());
        let display_id = display
            .as_ref()
            .map(|display| display.id())
            .or(target_display_id);
        let active_window_bounds = active_window_placement
            .filter(|(active_display_id, _)| *active_display_id == display_id)
            .map(|(_, bounds)| bounds);
        let window_bounds = window_bounds
            .unwrap_or_else(|| default_bounds(active_window_bounds, display.as_deref()));
        let mut platform_window = cx.platform.open_window(
            handle,
            WindowParams {
                bounds: window_bounds.get_bounds(),
                titlebar,
                kind,
                is_movable,
                app_owns_titlebar_drag,
                is_resizable,
                is_minimizable,
                focus,
                show,
                display_id,
                window_min_size,
                app_id: app_id.clone(),
                icon: icon.or_else(|| cx.window_icon.clone()),
                #[cfg(target_os = "macos")]
                tabbing_identifier,
                #[cfg(target_os = "macos")]
                use_display_p3,
                #[cfg(target_os = "macos")]
                deep_color,
                host_window,
            },
        )?;
        if keeps_key_appearance {
            platform_window.set_keeps_key_appearance(true);
        }

        let tab_bar_visible = platform_window.tab_bar_visible();
        SystemWindowTabController::init_visible(cx, tab_bar_visible);
        if let Some(tabs) = platform_window.tabbed_windows() {
            SystemWindowTabController::add_tab(cx, handle.window_id(), tabs);
        }

        let display_id = platform_window.display().map(|display| display.id());
        let sprite_atlas = platform_window.sprite_atlas();
        let mouse_position = platform_window.mouse_position();
        let modifiers = platform_window.modifiers();
        let capslock = platform_window.capslock();
        let content_size = platform_window.content_size();
        let scale_factor = platform_window.scale_factor();
        let appearance = platform_window.appearance();
        let text_system = Rc::new(WindowTextSystem::new(cx.text_system().clone()));
        let invalidator = WindowInvalidator::new(handle.window_id());
        let active = Rc::new(Cell::new(platform_window.is_active()));
        let visibility = platform_window.visibility();
        #[cfg(feature = "profiler")]
        profiler::journal::record_window_visibility(handle.window_id(), visibility);
        let hovered = Rc::new(Cell::new(platform_window.is_hovered()));
        let needs_present = Rc::new(Cell::new(false));
        let scene_animation_interval = Rc::new(Cell::new(None::<Duration>));
        let next_frame_callbacks: Rc<RefCell<Vec<FrameCallback>>> = Default::default();
        let input_rate_tracker = Rc::new(RefCell::new(InputRateTracker::with_interactive_clock({
            let executor = cx.background_executor().clone();
            Rc::new(move || executor.now())
        })));

        platform_window
            .request_decorations(window_decorations.unwrap_or(WindowDecorations::Server));
        platform_window.set_background_appearance(window_background);

        match window_bounds {
            WindowBounds::Fullscreen(_) => platform_window.toggle_fullscreen(),
            WindowBounds::Maximized(_) => platform_window.zoom(),
            WindowBounds::Windowed(_) => {}
        }

        let accessibility_force_disabled = cx.accessibility_force_disabled;
        let a11y_active_flag = Arc::new(AtomicBool::new(false));

        #[cfg(not(target_family = "wasm"))]
        if !accessibility_force_disabled {
            let mut initial_root_node = accesskit::Node::new(accesskit::Role::Window);
            if let Some(title) = &initial_window_title {
                initial_root_node.set_label(title.to_string());
            }
            let initial_tree = accesskit::TreeUpdate {
                nodes: vec![(ROOT_NODE_ID, initial_root_node)],
                tree: Some(accesskit::Tree::new(ROOT_NODE_ID)),
                tree_id: accesskit::TreeId::ROOT,
                focus: ROOT_NODE_ID,
            };
            let (activation_sender, activation_receiver) = async_channel::unbounded::<()>();
            let (deactivation_sender, deactivation_receiver) = async_channel::unbounded::<()>();
            let (action_sender, action_receiver) =
                async_channel::unbounded::<accesskit::ActionRequest>();

            platform_window.a11y_init(crate::A11yCallbacks {
                activation: {
                    let active_flag = a11y_active_flag.clone();
                    Box::new(move || {
                        log::info!("Accessibility activated");
                        active_flag.store(true, SeqCst);
                        activation_sender
                            .send_blocking(())
                            .with_context(|| {
                                format!(
                                    "queuing accessibility activation for window {:?}",
                                    handle.window_id()
                                )
                            })
                            .log_err();
                        Some(initial_tree.clone())
                    })
                },
                action: Box::new(move |request| {
                    action_sender
                        .send_blocking(request)
                        .with_context(|| {
                            format!(
                                "queuing accessibility action for window {:?}",
                                handle.window_id()
                            )
                        })
                        .log_err();
                }),
                deactivation: {
                    let active_flag = a11y_active_flag.clone();
                    Box::new(move || {
                        log::info!("Accessibility deactivated");
                        active_flag.store(false, SeqCst);
                        deactivation_sender
                            .send_blocking(())
                            .with_context(|| {
                                format!(
                                    "queuing accessibility deactivation for window {:?}",
                                    handle.window_id()
                                )
                            })
                            .log_err();
                    })
                },
            });

            // A11y can be activated at any time, and so we cannot compute a
            // correct `TreeUpdate` on-demand. When this happens, we return a
            // default empty `TreeUpdate`.
            //
            // So we force a new frame, which will then send a correct `TreeUpdate`.
            cx.spawn(async move |cx| {
                while activation_receiver.recv().await.is_ok() {
                    handle
                        .update(cx, |_, window, _| window.refresh())
                        .with_context(|| {
                            format!(
                                "handling accessibility activation for window {:?}",
                                handle.window_id()
                            )
                        })
                        .log_err();
                }
            })
            .detach();

            cx.spawn(async move |cx| {
                while deactivation_receiver.recv().await.is_ok() {
                    handle
                        .update(cx, |_, window, _| window.refresh())
                        .with_context(|| {
                            format!(
                                "handling accessibility deactivation for window {:?}",
                                handle.window_id()
                            )
                        })
                        .log_err();
                }
            })
            .detach();

            cx.spawn(async move |cx| {
                while let Ok(request) = action_receiver.recv().await {
                    handle
                        .update(cx, |_, window, cx| {
                            window.handle_a11y_action(request, cx);
                        })
                        .with_context(|| {
                            format!(
                                "handling accessibility action for window {:?}",
                                handle.window_id()
                            )
                        })
                        .log_err();
                }
            })
            .detach();
        }

        platform_window.on_close(Box::new({
            let window_id = handle.window_id();
            let cx = cx.to_async();
            move || {
                // Native destruction can re-enter while the app is borrowed.
                // Schedule both operations without borrowing the app here.
                cx.spawn(async move |cx| {
                    cx.update(|cx| {
                        // App-driven closure may already have removed the window.
                        if cx.windows.contains_key(window_id) {
                            handle
                                .update(cx, |_, window, _| window.remove_window())
                                .with_context(|| format!("handling close for window {window_id:?}"))
                                .log_err();
                        }
                        SystemWindowTabController::remove_tab(cx, window_id);
                    });
                })
                .detach();
            }
        }));
        platform_window.on_request_frame(Box::new({
            let mut cx = cx.to_async();
            let invalidator = invalidator.clone();
            let active = active.clone();
            let needs_present = needs_present.clone();
            let scene_animation_interval = scene_animation_interval.clone();
            let next_frame_callbacks = next_frame_callbacks.clone();
            let input_rate_tracker = input_rate_tracker.clone();
            let mut deferred_force_render = false;
            let mut frame_pacer = FramePacer::default();
            move |request_frame_options| {
                #[cfg(feature = "profiler")]
                let (_foreground_turn, window_id) = {
                    let foreground_turn = profiler::journal::foreground_turn();
                    let window_id = handle.window_id();
                    profiler::journal::record_platform_signal(profiler::journal::PlatformSignal {
                        window_id,
                        signal_at: request_frame_options.signal_at,
                        handled_at: Instant::now(),
                        source: request_frame_options.signal_source,
                    });
                    (foreground_turn, window_id)
                };
                // This must be checked before accessing App: if this request
                // arrived re-entrantly while a draw is on this thread's stack
                // (e.g. via a nested message pump in the Windows window
                // procedure), drawing would nest draws, and even touching the
                // App would panic on its already-mutable borrow. Skip instead;
                // the platform leaves the window invalidated (or re-invalidates
                // it), so a fresh request arrives once the in-progress draw
                // unwinds. Remember force_render so the deferred frame still
                // bypasses the view cache.
                //
                // Returning here skips `complete_frame`, which on Wayland would
                // stall the window's frame callbacks (no `surface.commit()`) —
                // but calling it would hit the App borrow panic above, and this
                // branch is unreachable there in practice: only Windows pumps
                // platform events (and thus requests frames) mid-draw.
                if crate::fast::misc::reentrant_window::defer_frame_request(handle, &cx) {
                    log::debug!("deferring re-entrant window draw request");
                    deferred_force_render |= request_frame_options.force_render;
                    #[cfg(feature = "profiler")]
                    profiler::journal::record_reentrant_frame_skipped(window_id, Instant::now());
                    return;
                }
                // Take the deferred flag first: `||` short-circuits, and leaving
                // the flag set when this request already forces a render would
                // force a second, redundant render on the next frame.
                let force_render =
                    mem::take(&mut deferred_force_render) || request_frame_options.force_render;

                // Keep presenting briefly after high-rate input to prevent display
                // underclocking, but subject to the same power limits as redraws.
                let (high_rate_input, interactive_motion) = {
                    let tracker = input_rate_tracker.borrow();
                    (tracker.is_high_rate(), tracker.is_interactive())
                };
                let has_next_frame_callbacks = !next_frame_callbacks.borrow().is_empty();
                let has_demand_besides_animation = invalidator.is_dirty()
                    || force_render
                    || has_next_frame_callbacks
                    || request_frame_options.require_presentation
                    || needs_present.get()
                    || high_rate_input;
                let has_frame_demand =
                    has_demand_besides_animation || scene_animation_interval.get().is_some();

                let power_state = crate::fast::misc::idle_frame_power::power_state(
                    has_frame_demand,
                    handle,
                    &mut cx,
                );

                let should_throttle = !request_frame_options.require_presentation;
                let (thermal_state, power_mode, films_while_hidden) = power_state.unwrap_or((
                    ThermalState::Nominal,
                    crate::PowerMode::Unknown,
                    false,
                ));
                let inactive_without_high_rate_input =
                    should_throttle && !active.get() && !high_rate_input && !films_while_hidden;
                let min_frame_interval = minimum_frame_interval(
                    should_throttle,
                    inactive_without_high_rate_input,
                    interactive_motion,
                    inactive_frame_interval,
                    low_power_frame_interval,
                    thermal_frame_interval,
                    thermal_state,
                    power_mode,
                );
                let animation_frame_interval = scene_animation_interval
                    .get()
                    .filter(|interval| !has_demand_besides_animation && !interval.is_zero());
                let min_frame_interval = min_frame_interval.max(animation_frame_interval);

                let now = Instant::now();
                // Idle display-link ticks must neither consume a frame slot nor
                // wake a demand-driven frame source.
                if has_frame_demand && frame_pacer.should_defer(now, min_frame_interval) {
                    // Don't lose a pending forced render to throttling.
                    deferred_force_render |= force_render;
                    // Deferred by throttling: ask demand-driven platforms to retry.
                    handle
                        .update(&mut cx, |_, window, _| {
                            // Animation limits only apply without other demand,
                            // so no input or invalidation waits on them.
                            #[cfg(feature = "profiler")]
                            if animation_frame_interval.is_none()
                                || animation_frame_interval != min_frame_interval
                            {
                                window.window_profiler.record_frame_throttled();
                            }
                            window.platform_window.schedule_frame();
                        })
                        .with_context(|| {
                            format!(
                                "rescheduling throttled frame for window {:?}",
                                handle.window_id()
                            )
                        })
                        .log_err();
                    // The demand is still unserved; platforms that stop
                    // requesting frames for idle windows need a wakeup to retry.
                    invalidator.wake_platform();
                    #[cfg(feature = "profiler")]
                    profiler::journal::record_frame_skipped(
                        window_id,
                        Instant::now(),
                        if animation_frame_interval.is_some()
                            && animation_frame_interval == min_frame_interval
                        {
                            profiler::journal::FrameSkipReason::AnimationFrameRateLimit
                        } else if inactive_without_high_rate_input
                            && !interactive_motion
                            && inactive_frame_interval == min_frame_interval
                        {
                            profiler::journal::FrameSkipReason::InactiveFrameRateLimit
                        } else if power_mode == crate::PowerMode::LowPower
                            && !interactive_motion
                            && low_power_frame_interval == min_frame_interval
                        {
                            profiler::journal::FrameSkipReason::LowPowerFrameRateLimit
                        } else {
                            profiler::journal::FrameSkipReason::ThermalFrameRateLimit
                        },
                    );
                    return;
                }

                let pending_next_frame_callbacks = next_frame_callbacks.take();
                let mut origin = None;
                if !pending_next_frame_callbacks.is_empty() {
                    handle
                        .update(&mut cx, |_, window, cx| {
                            origin = window.next_frame_origin.take();
                            for callback in pending_next_frame_callbacks {
                                callback(window, cx);
                            }
                            if let Some(frame) = &mut window.unpresented_frame
                                && frame.draw_start >= now
                            {
                                frame.origin = origin;
                                frame.started_at = now;
                            }
                        })
                        .with_context(|| {
                            format!(
                                "running next-frame callbacks for window {:?}",
                                handle.window_id()
                            )
                        })
                        .log_err();
                }

                let mut reported = false;
                let report = |window: &mut Window, submitted: bool, cx: &mut App| {
                    (submitted
                        || window.unpresented_frame.is_some()
                        || scene_animation_interval.get().is_some())
                        && window.report_frame_attempt(
                            submitted,
                            request_frame_options.target_presented_at,
                            now..Instant::now(),
                            min_frame_interval,
                            cx,
                        )
                };
                let should_draw = invalidator.is_dirty() || force_render;
                let awaiting_present = needs_present.get();
                let present_due = request_frame_options.require_presentation
                    || awaiting_present
                    || scene_animation_interval.get().is_some()
                    || high_rate_input;
                if should_draw {
                    measure("frame duration", || {
                        handle
                            .update(&mut cx, |_, window, cx| {
                                #[cfg(feature = "profiler")]
                                window
                                    .window_profiler
                                    .record_frame_signal(request_frame_options.signal_at);
                                if force_render {
                                    // Bypass cached view reuse so we don't replay stale
                                    // atlas tile references after a GPU device recovery.
                                    window.force_render_epoch =
                                        window.force_render_epoch.wrapping_add(1);
                                    window.refresh();
                                }
                                let arena_clear_needed = window.draw(cx);
                                if let Some(frame) = &mut window.unpresented_frame {
                                    frame.origin = origin;
                                    frame.started_at = now;
                                }
                                window.advance_scene_animations(cx);
                                let submitted = window.present();
                                arena_clear_needed.clear(cx);
                                reported = report(window, submitted, cx);
                            })
                            .with_context(|| {
                                format!(
                                    "drawing and presenting frame for window {:?}",
                                    handle.window_id()
                                )
                            })
                            .log_err();
                    })
                } else if present_due {
                    handle
                        .update(&mut cx, |_, window, cx| {
                            window.advance_scene_animations(cx);
                            let submitted = window.present();
                            reported = report(window, submitted, cx);
                        })
                        .with_context(|| {
                            format!("presenting frame for window {:?}", handle.window_id())
                        })
                        .log_err();
                }

                handle
                    .update(&mut cx, |_, window, cx| {
                        if window.wants_frame() {
                            window.platform_window.schedule_frame();
                        } else if !reported
                            && (has_next_frame_callbacks || awaiting_present || should_draw)
                        {
                            window.notify_frame_activity(None, cx);
                        }
                    })
                    .with_context(|| {
                        format!(
                            "scheduling follow-up frame for window {:?}",
                            handle.window_id()
                        )
                    })
                    .log_err();

                // Platforms that stop requesting frames for idle windows only
                // deliver another request after a wakeup. If demand remains
                // after this frame (the window was re-invalidated mid-draw, or
                // animations scheduled next-frame callbacks), re-arm the frame
                // source explicitly.
                if invalidator.is_dirty()
                    || !next_frame_callbacks.borrow().is_empty()
                    || scene_animation_interval.get().is_some()
                    || needs_present.get()
                {
                    invalidator.wake_platform();
                }
                #[cfg(feature = "profiler")]
                if !should_draw {
                    profiler::journal::record_frame_skipped(
                        window_id,
                        Instant::now(),
                        profiler::journal::FrameSkipReason::NoRenderNeeded,
                    );
                }
            }
        }));
        invalidator.set_platform_waker(Some({
            let platform_waker = platform_window.frame_waker();
            let listener = cx.frame_demand_listener.clone();
            Rc::new(move || {
                if let Some(platform_waker) = &platform_waker {
                    platform_waker();
                }
                let listener = listener.borrow().clone();
                if let Some(listener) = listener {
                    listener(handle);
                }
            })
        }));
        platform_window.on_visual_viewport_changed(Box::new({
            let mut cx = cx.to_async();
            move || {
                handle
                    .update(&mut cx, |_, window, _| window.refresh())
                    .with_context(|| {
                        format!(
                            "handling visual viewport change for window {:?}",
                            handle.window_id()
                        )
                    })
                    .log_err();
            }
        }));
        platform_window.on_insets_changed(Box::new({
            let mut cx = cx.to_async();
            move |_| {
                handle
                    .update(&mut cx, |_, window, _| window.refresh())
                    .with_context(|| {
                        format!("handling insets change for window {:?}", handle.window_id())
                    })
                    .log_err();
            }
        }));
        platform_window.on_appearance_changed(Box::new({
            let cx = cx.to_async();
            move || {
                // Defer the update because changing the AppKit appearance may
                // synchronously invoke this callback while App is already borrowed.
                cx.spawn(async move |cx| {
                    handle
                        .update(cx, |_, window, cx| window.appearance_changed(cx))
                        .with_context(|| {
                            format!(
                                "handling appearance change for window {:?}",
                                handle.window_id()
                            )
                        })
                        .log_err();
                })
                .detach();
            }
        }));
        platform_window.on_button_layout_changed(Box::new({
            let mut cx = cx.to_async();
            move || {
                handle
                    .update(&mut cx, |_, window, cx| window.button_layout_changed(cx))
                    .with_context(|| {
                        format!(
                            "handling button layout change for window {:?}",
                            handle.window_id()
                        )
                    })
                    .log_err();
            }
        }));
        platform_window.on_active_status_change(Box::new({
            let mut cx = cx.to_async();
            move |active| {
                handle
                    .update(&mut cx, |_, window, cx| {
                        window.active.set(active);
                        if !active {
                            window.cancel_control_click(cx);
                        }
                        let keys = crate::fast::dependencies::AmbientInput::of(window);
                        window.modifiers = window.platform_window.modifiers();
                        window.capslock = window.platform_window.capslock();
                        keys.stamp_changes(window, cx);
                        window.hand_drag_to_platform_on_activation_change(active, cx);
                        window
                            .activation_observers
                            .clone()
                            .retain(|callback| callback(window, cx));

                        cx.ambient_changed::<crate::fast::dependencies::ambient::WindowActive>();
                        cx.ambient_changed::<crate::fast::dependencies::ambient::WindowHovered>();
                        window.bounds_changed(cx);
                        window.request_redraw();

                        SystemWindowTabController::update_last_active(cx, window.handle.id);
                    })
                    .with_context(|| {
                        format!(
                            "handling active status change for window {:?}",
                            handle.window_id()
                        )
                    })
                    .log_err();
            }
        }));
        platform_window.on_visibility_change(Box::new({
            let mut cx = cx.to_async();
            move |_| {
                handle
                    .update(&mut cx, |_, window, cx| {
                        window.refresh_visibility(cx);
                    })
                    .with_context(|| {
                        format!(
                            "handling visibility change for window {:?}",
                            handle.window_id()
                        )
                    })
                    .log_err();
            }
        }));
        platform_window.on_idle_park(Box::new({
            let mut cx = cx.to_async();
            move || {
                handle
                    .update(&mut cx, |_, window, cx| window.trim_idle_memory_now(cx))
                    .log_err();
            }
        }));
        platform_window.on_hover_status_change(Box::new({
            let mut cx = cx.to_async();
            move |active| {
                handle
                    .update(&mut cx, |_, window, cx| {
                        window.hovered.set(active);
                        cx.ambient_changed::<crate::fast::dependencies::ambient::WindowHovered>();
                        window.request_redraw();
                    })
                    .with_context(|| {
                        format!(
                            "handling hover status change for window {:?}",
                            handle.window_id()
                        )
                    })
                    .log_err();
            }
        }));
        let frame_presented_observers = SingleSubscriberSet::new();
        crate::fast::misc::reentrant_window::register(
            &*platform_window,
            handle,
            cx.to_async(),
            Rc::new({
                let invalidator = invalidator.clone();
                let input_rate_tracker = input_rate_tracker.clone();
                let observers = frame_presented_observers.clone();
                move |event, dispatch: &mut dyn FnMut(PlatformInput) -> DispatchEventResult| {
                    let _input = invalidator.scope_input(&event, &observers);
                    let frame_demand_before = invalidator.frame_demand();
                    let interactive_input = drives_interactive_motion(&event);
                    let mut result = dispatch(event);
                    if !result.invalidated && invalidator.frame_demand() != frame_demand_before {
                        result.invalidated = true;
                        if interactive_input {
                            let mut tracker = input_rate_tracker.borrow_mut();
                            tracker.record_input();
                            tracker.hold_interactive_for(INTERACTIVE_INPUT_HOLD);
                        }
                    }
                    result
                }
            }),
        );
        platform_window.on_hit_test_native_view({
            let cx = cx.to_async();
            Box::new(move |position| {
                cx.peek_window(handle, |window| window.hit_test_native_view(position))
                    .flatten()
            })
        });
        platform_window.on_key_down_before_native_view({
            let mut cx = cx.to_async();
            Box::new(move |event| {
                handle
                    .update(&mut cx, |_, window, cx| {
                        window.dispatch_key_down_before_native_view(event, cx)
                    })
                    .unwrap_or(false)
            })
        });
        platform_window.on_native_view_focused({
            let mut cx = cx.to_async();
            Box::new(move |id| {
                handle
                    .update(&mut cx, |_, window, cx| window.focus_native_view(id, cx))
                    .with_context(|| {
                        format!("focusing a native view in window {:?}", handle.window_id())
                    })
                    .log_err();
            })
        });
        platform_window.on_move_tab_to_new_window({
            let mut cx = cx.to_async();
            Box::new(move || {
                handle
                    .update(&mut cx, |_, _window, cx| {
                        SystemWindowTabController::move_tab_to_new_window(cx, handle.window_id());
                    })
                    .with_context(|| {
                        format!(
                            "moving tab to new window from window {:?}",
                            handle.window_id()
                        )
                    })
                    .log_err();
            })
        });
        platform_window.on_merge_all_windows({
            let mut cx = cx.to_async();
            Box::new(move || {
                handle
                    .update(&mut cx, |_, _window, cx| {
                        SystemWindowTabController::merge_all_windows(cx, handle.window_id());
                    })
                    .with_context(|| {
                        format!("merging all windows into window {:?}", handle.window_id())
                    })
                    .log_err();
            })
        });
        platform_window.on_select_next_tab({
            let mut cx = cx.to_async();
            Box::new(move || {
                handle
                    .update(&mut cx, |_, _window, cx| {
                        SystemWindowTabController::select_next_tab(cx, handle.window_id());
                    })
                    .with_context(|| {
                        format!("selecting next tab for window {:?}", handle.window_id())
                    })
                    .log_err();
            })
        });
        platform_window.on_select_previous_tab({
            let mut cx = cx.to_async();
            Box::new(move || {
                handle
                    .update(&mut cx, |_, _window, cx| {
                        SystemWindowTabController::select_previous_tab(cx, handle.window_id())
                    })
                    .with_context(|| {
                        format!("selecting previous tab for window {:?}", handle.window_id())
                    })
                    .log_err();
            })
        });
        platform_window.on_toggle_tab_bar({
            let mut cx = cx.to_async();
            Box::new(move || {
                handle
                    .update(&mut cx, |_, window, cx| {
                        let tab_bar_visible = window.platform_window.tab_bar_visible();
                        SystemWindowTabController::set_visible(cx, tab_bar_visible);
                    })
                    .with_context(|| {
                        format!("toggling tab bar for window {:?}", handle.window_id())
                    })
                    .log_err();
            })
        });

        if let Some(app_id) = app_id {
            platform_window.set_app_id(&app_id);
        }

        platform_window.map_window().unwrap();

        Ok(Window {
            handle,
            invalidator,
            removed: false,
            icon_generation: cx.window_icon_generation,
            platform_window,
            display_id,
            display_observers: SingleSubscriberSet::new(),
            is_resizable,
            is_minimizable,
            last_window_bounds: window_bounds,
            sprite_atlas,
            atlas_instance_id: {
                static NEXT_ATLAS_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);
                NEXT_ATLAS_INSTANCE_ID.fetch_add(1, Relaxed)
            },
            uploaded_images: FxHashMap::default(),
            pending_atlas_sweep: false,
            has_deferred_atlas_drops: false,
            atlas_sweep: AtlasSweep::default(),
            #[cfg(test)]
            atlas_scene_scans: 0,
            text_system,
            text_rendering_mode: cx.text_rendering_mode.clone(),
            rem_size: px(16.),
            rem_size_override_stack: SmallVec::new(),
            viewport_size: content_size,
            layout_engine: Some(TaffyLayoutEngine::new()),
            prepaint_layout_id: None,
            frame_stall: Default::default(),
            presents_submitted: 0,
            owes_present: false,
            fast_layout: crate::fast::layout_key::WindowLayout::default(),
            root: None,
            element_id_stack: ElementIdStack::default(),
            global_ids: crate::fast::global_id::GlobalIdCache::default(),
            reused_hitbox_ids: FxHashSet::default(),
            splice_scratch: Default::default(),
            retained_state: crate::fast::retained::RetainedState::new(cx),
            text_style_stack: crate::fast::text_style::TextStyleStack::default(),
            fast_glyph_bounds: crate::fast::glyphs::GlyphBoundsCache::default(),
            fast_glyph_transformation: crate::fast::glyph_transform::GlyphTransformation::default(),
            fast_layers: {
                let mut layers = crate::fast::layers::WindowLayers::default();
                if cx.is_test() {
                    layers.hover_freeze.disable();
                }
                layers
            },
            fast_composition: crate::fast::composition::WindowCompositionHandle::default(),
            fast_popups: Default::default(),
            foreign_window_shades: Vec::new(),
            rendered_entity_stack: Vec::new(),
            element_offset_stack: Vec::new(),
            content_mask_stack: Vec::new(),
            element_opacity: 1.0,
            requested_autoscroll: None,
            last_text_input_configuration: None,
            focused_text_input: None,
            rendered_frame: Frame::new(DispatchTree::new(cx.keymap.clone(), cx.actions.clone())),
            next_frame: Frame::new(DispatchTree::new(cx.keymap.clone(), cx.actions.clone())),
            next_frame_callbacks,
            next_hitbox_id: HitboxId(0),
            hitbox_owners: HitboxOwners::default(),
            native_views: Vec::new(),
            next_native_view_id: 0,
            next_tooltip_id: TooltipId::default(),
            tooltip_bounds: None,
            dirty_views: FxHashSet::default(),
            guard_stack: Vec::new(),
            deferred_paint_stack: Vec::new(),
            active_deferred_priority: None,
            active_deferred_depth: 0,
            scene_replay_drift: Vec::new(),
            view_cache_hits: FxHashSet::default(),
            view_cache_hit_log: Vec::new(),
            focus_listeners: SingleSubscriberSet::new(),
            focus_lost_listeners: SingleSubscriberSet::new(),
            focus_lost_path: SmallVec::new(),
            default_prevented: true,
            mouse_position,
            mouse_hit_test: HitTest::default(),
            pointer_exited: false,
            press_mark: None,
            pointer_exits: 0,
            last_drag_move: None,
            modifiers,
            capslock,
            scale_factor,
            bounds_observers: SingleSubscriberSet::new(),
            appearance,
            appearance_observers: SingleSubscriberSet::new(),
            button_layout_observers: SingleSubscriberSet::new(),
            active,
            visibility,
            visibility_observers: SingleSubscriberSet::new(),
            frame_presented_observers,
            next_frame_origin: Cell::new(None),
            input_latency_observers: SingleSubscriberSet::new(),
            control_clicks: Default::default(),
            input_latency_wired: Cell::new(false),
            draw_phases: None,
            unpresented_frame: None,
            presentation_retry: None,
            hovered,
            needs_present,
            scene_animation_interval,
            input_rate_tracker,
            #[cfg(feature = "profiler")]
            window_profiler: profiler::WindowProfiler::new(handle.window_id())?,
            last_input_modality: InputModality::Mouse,
            touch_gestures: TouchGestureRecognizer::new(
                cx.platform
                    .gestures()
                    .map_or_else(GestureTuning::default, |gestures| gestures.tuning()),
            ),
            touch_prediction_enabled: true,
            long_press_timer: None,
            long_press_capture: None,
            drag_outlived_activation: None,
            refreshing: false,
            view_cache_disabled: 0,
            force_render_epoch: 0,
            pending_asset_loads: 0,
            activation_observers: SingleSubscriberSet::new(),
            focus: None,
            focus_enabled: true,
            focus_generation: 0,
            pending_input: None,
            pending_modifier: ModifierState::default(),
            last_key_down_held: None,
            pending_input_observers: SingleSubscriberSet::new(),
            key_sequence_interruptions: SingleSubscriberSet::new(),
            prompt: None,
            client_inset: None,
            client_corner_radii: Corners::default(),
            image_cache_stack: Vec::new(),
            captured_hitbox: None,
            #[cfg(any(feature = "inspector", debug_assertions))]
            inspector: None,
            #[cfg(feature = "profiler")]
            debug_frame_overlay: crate::debug_overlay::DebugFrameOverlay::new(),
            a11y: A11y::new(
                a11y_active_flag,
                accessibility_force_disabled,
                initial_window_title,
            ),
            clean_frame: None,
        })
    }

    pub(crate) fn new_focus_listener(
        &self,
        value: AnyWindowFocusListener,
    ) -> (Subscription, impl FnOnce() + use<>) {
        self.focus_listeners.insert_pending(value)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(missing_docs)]
pub struct DispatchEventResult {
    pub propagate: bool,
    pub default_prevented: bool,
    pub invalidated: bool,
}

/// Indicates which region of the window is visible. Content falling outside of this mask will not be
/// rendered. Currently, only rectangular content masks are supported, but we give the mask its own type
/// to leave room to support more complex shapes in the future.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct ContentMask<P: Clone + Debug + Default + PartialEq> {
    /// The bounds
    pub bounds: Bounds<P>,
}

impl ContentMask<Pixels> {
    /// Scale the content mask's pixel units by the given scaling factor.
    pub fn scale(&self, factor: f32) -> ContentMask<ScaledPixels> {
        ContentMask {
            bounds: self.bounds.scale(factor),
        }
    }

    /// Intersect the content mask with the given content mask.
    pub fn intersect(&self, other: &Self) -> Self {
        let bounds = self.bounds.intersect(&other.bounds);
        ContentMask { bounds }
    }
}

impl Window {
    pub(crate) fn mark_view_dirty(&mut self, view_id: EntityId) {
        let mut pending = SmallVec::<[EntityId; 8]>::new();
        pending.push(view_id);
        while let Some(view_id) = pending.pop() {
            if self.dirty_views.insert(view_id) {
                pending.extend(self.rendered_frame.dispatch_tree.parent_views(view_id));
            }
        }
    }

    pub(crate) fn refresh_visibility(&mut self, cx: &mut App) {
        let visibility = self.platform_window.visibility();
        if self.visibility != visibility {
            self.visibility = visibility;
            self.presentation_retry = None;
            #[cfg(feature = "profiler")]
            profiler::journal::record_window_visibility(self.handle.window_id(), visibility);
            self.visibility_observers
                .clone()
                .retain(|callback| callback(visibility, self, cx));
        }
        #[cfg(feature = "profiler")]
        if self.invalidator.is_dirty() || self.needs_present.get() {
            profiler::journal::record_frame_pending(self.handle.window_id(), Instant::now());
        }
    }

    /// This window's part of [`App::debug_state`].
    ///
    /// Values GPUI caches are reported next to what the platform reports now,
    /// so a stale cache shows up as a mismatch.
    pub(crate) fn debug_state(&self) -> serde_json::Value {
        let platform_window = &self.platform_window;
        serde_json::json!({
            "id": self.handle.window_id().as_u64(),
            "title": platform_window.get_title(),
            "bounds": platform_window.bounds(),
            "window_bounds": format!("{:?}", platform_window.window_bounds()),
            "content_size": platform_window.content_size(),
            "viewport_size": self.viewport_size,
            "scale_factor": {
                "cached": self.scale_factor,
                "platform": platform_window.scale_factor(),
            },
            "display_id": {
                "cached": self.display_id.map(u64::from),
                "platform": platform_window.display().map(|display| u64::from(display.id())),
            },
            "active": {
                "cached": self.active.get(),
                "platform": platform_window.is_active(),
            },
            "hovered": {
                "cached": self.hovered.get(),
                "platform": platform_window.is_hovered(),
            },
            "visibility": {
                "cached": format!("{:?}", self.visibility),
                "platform": format!("{:?}", platform_window.visibility()),
            },
            "appearance": {
                "cached": format!("{:?}", self.appearance),
                "platform": format!("{:?}", platform_window.appearance()),
            },
            "is_fullscreen": platform_window.is_fullscreen(),
            "is_maximized": platform_window.is_maximized(),
            "mouse_position": {
                "cached": self.mouse_position,
                "platform": platform_window.mouse_position(),
            },
            "modifiers": {
                "cached": self.modifiers,
                "platform": platform_window.modifiers(),
            },
            "cursor_style": self.rendered_frame.cursor_style(self),
            "frame": {
                "dirty": self.invalidator.is_dirty(),
                "needs_present": self.needs_present.get(),
                "refreshing": self.refreshing,
                "next_frame_callbacks": self.next_frame_callbacks.borrow().len(),
            },
            "gpu": platform_window.gpu_specs(),
            "platform": platform_window.debug_state(),
        })
    }

    /// Whether the platform is presenting this window's frames (see
    /// [`WindowVisibility`]).
    pub fn visibility(&self) -> WindowVisibility {
        self.visibility
    }

    /// Whether frames drawn for this window will be shown.
    ///
    /// This is not the window's shown/hidden state: a shown window that is
    /// fully behind another window, minimized, or on a sleeping display is not
    /// visible here.
    pub fn is_visible(&self) -> bool {
        self.visibility.is_visible()
    }

    #[allow(missing_docs)]
    pub fn presentation_health(&self) -> PresentationHealth {
        self.platform_window.presentation_health()
    }

    /// Registers a callback to be invoked when the window's visibility changes.
    pub fn observe_window_visibility(
        &self,
        mut callback: impl FnMut(WindowVisibility, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.visibility_observers
            .insert(Box::new(move |visibility, window, cx| {
                callback(visibility, window, cx);
                true
            }))
    }

    /// Registers a callback invoked with the timing of each drawn frame once
    /// it was handed to the platform. Frames that only re-present an earlier
    /// draw (scene animations) aren't reported, and a draw replaced by another
    /// before it was presented is never reported.
    ///
    /// Available without the `profiler` feature. While no callback is
    /// registered, draws take no timestamps for it.
    pub fn on_frame_presented(
        &self,
        mut callback: impl FnMut(&WindowFrameTiming, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.on_frame_activity(move |activity, window, cx| {
            if let Some(timing) = activity.and_then(|event| event.timing.as_ref()) {
                callback(timing, window, cx);
            }
        })
    }

    #[allow(missing_docs)]
    pub fn on_frame_activity(
        &self,
        mut callback: impl FnMut(Option<&WindowFrameActivity>, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.frame_presented_observers
            .insert(Box::new(move |activity, window, cx| {
                callback(activity, window, cx);
                true
            }))
    }

    /// Registers a callback invoked on the main thread with each input's
    /// latency to the display, as the platform measures it: on macOS 14 and
    /// later, scrolls and pinches drawn by the window's `CAMetalDisplayLink`.
    /// Elsewhere the callback is never invoked.
    ///
    /// The platform only measures once a callback was registered for the
    /// window, and samples arrive shortly after their frame reaches the
    /// display.
    pub fn on_input_latency(
        &self,
        cx: &App,
        mut callback: impl FnMut(&InputLatencySample, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        let subscription =
            self.input_latency_observers
                .insert(Box::new(move |sample, window, cx| {
                    callback(sample, window, cx);
                    true
                }));
        if !self.input_latency_wired.replace(true) {
            let mut cx = self.to_async(cx);
            self.platform_window
                .on_input_latency(Some(Box::new(move |sample| {
                    cx.update(|window, cx| {
                        window
                            .input_latency_observers
                            .clone()
                            .retain(|callback| callback(&sample, window, cx));
                    })
                    .ok();
                })));
        }
        subscription
    }

    #[allow(missing_docs)]
    pub fn on_display_time(
        &self,
        callback: Arc<dyn Fn(usize, Duration) + Send + Sync>,
    ) -> Option<Rc<Cell<Option<usize>>>> {
        self.platform_window.on_display_time(callback)
    }

    fn measures_frames(&self) -> bool {
        cfg!(feature = "profiler") || !self.frame_presented_observers.is_empty()
    }

    fn report_frame_attempt(
        &mut self,
        submitted: bool,
        target_presented_at: Option<Instant>,
        attempt: Range<Instant>,
        minimum_interval: Option<Duration>,
        cx: &mut App,
    ) -> bool {
        let retry = self.presentation_retry.take();
        let frame = self.unpresented_frame.as_ref();
        if frame.is_none()
            && (self.scene_animation_interval.get().is_none()
                || self.frame_presented_observers.is_empty())
        {
            return false;
        }
        let (started_at, previous_work) = retry.unwrap_or_else(|| match frame {
            Some(frame) => (
                frame.started_at,
                frame.draw_end.saturating_duration_since(frame.started_at),
            ),
            None => (attempt.start, Duration::ZERO),
        });
        let from = frame.map_or(attempt.start, |frame| attempt.start.max(frame.draw_end));
        let work = previous_work + attempt.end.saturating_duration_since(from);
        if !submitted {
            self.presentation_retry = Some((started_at, work));
            return false;
        }
        let frame = self.unpresented_frame.take();
        if self.frame_presented_observers.is_empty() {
            return false;
        }
        let timing = frame.map(|frame| WindowFrameTiming {
            draw_start: frame.draw_start,
            layout_start: frame.layout_start,
            phases: frame.phases,
            draw_end: frame.draw_end,
            submitted_at: attempt.end,
            target_presented_at,
        });
        let activity = WindowFrameActivity {
            timing,
            started_at,
            submitted_at: attempt.end,
            work,
            origin: frame.and_then(|frame| frame.origin),
            minimum_interval,
        };
        self.notify_frame_activity(Some(&activity), cx);
        true
    }

    fn notify_frame_activity(&mut self, activity: Option<&WindowFrameActivity>, cx: &mut App) {
        if activity.is_none() {
            self.presentation_retry = None;
        }
        self.frame_presented_observers
            .clone()
            .retain(|callback| callback(activity, self, cx));
    }

    /// Registers a callback to be invoked when the window appearance changes.
    pub fn observe_window_appearance(
        &self,
        mut callback: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.appearance_observers
            .insert(Box::new(move |window, cx| {
                callback(window, cx);
                true
            }))
    }

    /// Registers a callback to be invoked when the window button layout changes.
    pub fn observe_button_layout_changed(
        &self,
        mut callback: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.button_layout_observers
            .insert(Box::new(move |window, cx| {
                callback(window, cx);
                true
            }))
    }

    /// Replaces the root entity of the window with a new one.
    pub fn replace_root<E>(
        &mut self,
        cx: &mut App,
        build_view: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Entity<E>
    where
        E: 'static + Render,
    {
        let view = cx.new(|cx| build_view(self, cx));
        self.root = Some(view.clone().into());
        self.refresh();
        view
    }

    /// Returns the root entity of the window, if it has one.
    pub fn root<E>(&self) -> Option<Option<Entity<E>>>
    where
        E: 'static + Render,
    {
        self.root
            .as_ref()
            .map(|view| view.clone().downcast::<E>().ok())
    }

    /// Obtain a handle to the window that belongs to this context.
    pub fn window_handle(&self) -> AnyWindowHandle {
        self.handle
    }

    /// Mark the window as dirty, scheduling it to be redrawn on the next frame.
    pub fn refresh(&mut self) {
        if self.invalidator.not_drawing() {
            self.refreshing = true;
            self.invalidator.set_dirty(true);
        }
    }

    #[allow(missing_docs)]
    pub fn hot_reload(&mut self) {
        self.fast_layers.layers.clear();
        self.fast_layers.direct.clear();
        self.retained_state.dirty_subtrees.clear();
        self.retained_state.subtrees_dirty_next_frame.clear();
        self.retained_state.prebuilt.clear();
        self.clean_frame = None;
        self.refreshing = true;
        self.invalidator.set_dirty(true);
    }

    #[allow(missing_docs)]
    pub fn request_redraw(&mut self) {
        if self.invalidator.not_drawing() {
            self.invalidator.set_dirty(true);
        }
    }

    fn trim_idle_memory_now(&mut self, cx: &mut App) {
        cx.sweep_unused_images(None);
        self.sweep_atlas_images_outside_draw(false);
        self.trim_idle_memory();
    }

    #[allow(missing_docs)]
    pub fn trim_idle_memory(&mut self) {
        if !self.invalidator.not_drawing() {
            return;
        }
        self.next_frame.trim_idle_memory();
        self.rendered_frame.scene.release_sort_scratch();
        self.text_system.trim_idle_memory();
        if let Some(layout_engine) = self.layout_engine.as_mut() {
            crate::fast::layout::release_lingering_nodes(layout_engine);
        }
    }

    /// Close this window.
    pub fn remove_window(&mut self) {
        self.removed = true;
    }

    /// Obtain the currently focused [`FocusHandle`]. If no elements are focused, returns `None`.
    pub fn focused(&self, cx: &App) -> Option<FocusHandle> {
        crate::fast::dependencies::read_focus(self);
        self.focus
            .and_then(|id| FocusHandle::for_id(id, &cx.focus_handles))
    }

    /// While focus-lost listeners are being dispatched, returns the closest ancestor of the
    /// previously focused element that can still receive focus, making it a suitable target
    /// for focus restoration. Returns `None` at all other times, or when no such ancestor exists.
    pub fn focus_lost_restore_target(&self, cx: &App) -> Option<FocusHandle> {
        let (_leaf, ancestors) = self.focus_lost_path.split_last()?;
        ancestors.iter().rev().find_map(|id| {
            self.rendered_frame.dispatch_tree.focusable_node_id(*id)?;
            FocusHandle::for_id(*id, &cx.focus_handles)
        })
    }

    /// Move focus to the element associated with the given [`FocusHandle`].
    pub fn focus(&mut self, handle: &FocusHandle, cx: &mut App) {
        if !self.focus_enabled || self.focus == Some(handle.id) {
            return;
        }

        self.end_composition_before_focusing_native_view(handle.id, cx);
        if let Some(previous) = self.focus.replace(handle.id) {
            self.retained_state.ambient_reads.focus_changed(previous);
        }
        self.retained_state.ambient_reads.focus_changed(handle.id);
        self.sync_native_view_focus();
        self.focus_generation = self.focus_generation.wrapping_add(1);
        self.cancel_control_click(cx);
        self.clear_pending_keystrokes(cx);

        cx.ambient_changed::<crate::fast::dependencies::ambient::Focus>();
        self.request_redraw();
    }

    /// Remove focus from all elements within this context's window.
    pub fn blur(&mut self, cx: &mut App) {
        self.clear_pending_keystrokes(cx);

        if !self.focus_enabled {
            return;
        }

        if let Some(previous) = self.focus.take() {
            self.retained_state.ambient_reads.focus_changed(previous);
            self.focus_generation = self.focus_generation.wrapping_add(1);
            self.cancel_control_click(cx);
        }
        self.sync_native_view_focus();
        cx.ambient_changed::<crate::fast::dependencies::ambient::Focus>();
        self.request_redraw();
    }

    /// Blur the window and don't allow anything in it to be focused again.
    pub fn disable_focus(&mut self, cx: &mut App) {
        self.blur(cx);
        self.focus_enabled = false;
    }

    /// Move focus to next tab stop.
    pub fn focus_next(&mut self, cx: &mut App) {
        if !self.focus_enabled {
            return;
        }

        if let Some(handle) = self.rendered_frame.tab_stops.next(self.focus.as_ref()) {
            self.focus(&handle, cx)
        }
    }

    /// Move focus to previous tab stop.
    pub fn focus_prev(&mut self, cx: &mut App) {
        if !self.focus_enabled {
            return;
        }

        if let Some(handle) = self.rendered_frame.tab_stops.prev(self.focus.as_ref()) {
            self.focus(&handle, cx)
        }
    }

    pub fn focus_next_in(&mut self, scope: &FocusHandle, cx: &mut App) {
        self.focus_in_scope(scope, false, cx)
    }

    pub fn focus_prev_in(&mut self, scope: &FocusHandle, cx: &mut App) {
        self.focus_in_scope(scope, true, cx)
    }

    fn focus_in_scope(&mut self, scope: &FocusHandle, back: bool, cx: &mut App) {
        if !self.focus_enabled {
            return;
        }
        let frame = &mut self.rendered_frame;
        let tree = &frame.dispatch_tree;
        let inside = |handle: &FocusHandle| tree.focus_contains(scope.id, handle.id);
        let target = if back {
            frame.tab_stops.prev_where(self.focus.as_ref(), inside)
        } else {
            frame.tab_stops.next_where(self.focus.as_ref(), inside)
        };
        if let Some(handle) = target {
            self.focus(&handle, cx)
        }
    }

    /// Accessor for the text system.
    pub fn text_system(&self) -> &Rc<WindowTextSystem> {
        &self.text_system
    }

    /// The current text style. Which is composed of all the style refinements provided to `with_text_style`.
    pub fn text_style(&self) -> TextStyle {
        (*crate::fast::text_style::text_style(self)).clone()
    }

    /// Check if the platform window is maximized.
    ///
    /// On some platforms (namely Windows) this is different than the bounds being the size of the display
    pub fn is_maximized(&self) -> bool {
        self.platform_window.is_maximized()
    }

    /// request a certain window decoration (Wayland)
    pub fn request_decorations(&self, decorations: WindowDecorations) {
        self.platform_window.request_decorations(decorations);
    }

    /// Set the exclusive zone for a layer-shell surface: how much screen space it
    /// reserves so other surfaces avoid occluding it (e.g. a panel reserving space).
    /// Positive values reserve that distance from the anchored edge, 0 lets the
    /// surface be moved out of others' exclusive zones, and -1 ignores reserved
    /// space and may extend under other surfaces. (Wayland layer-shell windows only)
    pub fn set_exclusive_zone(&self, zone: Pixels) {
        self.platform_window.set_exclusive_zone(zone);
    }

    /// Set which anchored edge a layer-shell surface's exclusive zone applies to.
    /// This is only needed to disambiguate a corner-anchored surface; otherwise the
    /// edge is deduced from the anchor. The edge must be a single edge the surface
    /// is anchored to, or it is ignored. (Wayland layer-shell windows only)
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    pub fn set_exclusive_edge(&self, edge: crate::layer_shell::Anchor) {
        self.platform_window.set_exclusive_edge(edge);
    }

    /// Start an interactive window resize operation if this window is resizable.
    pub fn start_window_resize(&self, edge: ResizeEdge) {
        if self.is_resizable {
            self.platform_window.start_window_resize(edge);
        }
    }

    /// Linux (wayland) only: Set the window's input region, the area that receives pointer
    /// and touch input. Events outside it pass through to whatever is below the window.
    ///
    /// - `Some(rects)` restricts input to the union of `rects`, in window coordinates.
    /// - `Some(&[])` is an empty region, so the window receives no pointer or touch input.
    /// - `None` resets the region to the default, so the whole window receives input again.
    pub fn set_input_region(&self, region: Option<&[Bounds<Pixels>]>) {
        self.platform_window.set_input_region(region);
    }

    /// Return the `WindowBounds` to indicate that how a window should be opened
    /// after it has been closed
    pub fn window_bounds(&self) -> WindowBounds {
        self.platform_window.window_bounds()
    }

    pub(crate) fn last_window_bounds(&self) -> WindowBounds {
        self.last_window_bounds
    }

    pub(crate) fn display_id(&self) -> Option<DisplayId> {
        self.display_id
    }

    /// Return the `WindowBounds` excluding insets (Wayland and X11)
    pub fn inner_window_bounds(&self) -> WindowBounds {
        self.platform_window.inner_window_bounds()
    }

    /// Encode the window's native restorable state into an opaque blob.
    /// Returns `None` on platforms without native state restoration or if encoding fails.
    pub fn native_window_state(&self) -> Option<Vec<u8>> {
        self.platform_window.native_window_state()
    }

    /// Restore the window's native state from a blob previously produced
    /// by [`Window::native_window_state`]. A no-op on platforms without native state restoration.
    pub fn restore_native_window_state(&self, state: &[u8]) {
        self.platform_window.restore_native_window_state(state);
    }

    /// Dispatch the given action on the currently focused element.
    pub fn dispatch_action(&mut self, action: Box<dyn Action>, cx: &mut App) {
        let focus_id = self.focused(cx).map(|handle| handle.id);

        let window = self.handle;
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    let node_id = window.focus_node_id_in_rendered_frame(focus_id);
                    window.dispatch_action_on_node(node_id, action.as_ref(), cx);
                })
                .with_context(|| format!("dispatching action for window {:?}", window.window_id()))
                .log_err();
        })
    }

    pub(crate) fn dispatch_keystroke_observers(
        &mut self,
        keystroke: &Keystroke,
        input_preference: InputPreference,
        action: Option<&dyn Action>,
        context_stack: Vec<KeyContext>,
        cx: &mut App,
    ) {
        cx.keystroke_observers.clone().retain(move |callback| {
            (callback)(
                &KeystrokeEvent {
                    keystroke: keystroke.clone(),
                    input_preference,
                    action: action.map(|action| action.boxed_clone()),
                    context_stack: context_stack.clone(),
                    is_held: false,
                },
                self,
                cx,
            )
        });
    }

    pub(crate) fn dispatch_keystroke_interceptors(
        &mut self,
        keystroke: &Keystroke,
        input_preference: InputPreference,
        context_stack: Vec<KeyContext>,
        is_held: bool,
        cx: &mut App,
    ) {
        cx.keystroke_interceptors.clone().retain(move |callback| {
            (callback)(
                &KeystrokeEvent {
                    keystroke: keystroke.clone(),
                    input_preference,
                    action: None,
                    context_stack: context_stack.clone(),
                    is_held,
                },
                self,
                cx,
            )
        });
    }

    /// Schedules the given function to be run at the end of the current effect cycle, allowing entities
    /// that are currently on the stack to be returned to the app.
    pub fn defer(&self, cx: &mut App, f: impl FnOnce(&mut Window, &mut App) + 'static) {
        let handle = self.handle;
        cx.defer(move |cx| {
            handle.update(cx, |_, window, cx| f(window, cx)).ok();
        });
    }

    /// Subscribe to events emitted by a entity.
    /// The entity to which you're subscribing must implement the [`EventEmitter`] trait.
    /// The callback will be invoked a handle to the emitting entity, the event, and a window context for the current window.
    pub fn observe<T: 'static>(
        &mut self,
        observed: &Entity<T>,
        cx: &mut App,
        mut on_notify: impl FnMut(Entity<T>, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        let entity_id = observed.entity_id();
        let observed = observed.downgrade();
        let window_handle = self.handle;
        cx.new_observer(
            entity_id,
            Box::new(move |cx| {
                window_handle
                    .update(cx, |_, window, cx| {
                        if let Some(handle) = observed.upgrade() {
                            on_notify(handle, window, cx);
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false)
            }),
        )
    }

    /// Subscribe to events emitted by a entity.
    /// The entity to which you're subscribing must implement the [`EventEmitter`] trait.
    /// The callback will be invoked a handle to the emitting entity, the event, and a window context for the current window.
    pub fn subscribe<Emitter, Evt>(
        &mut self,
        entity: &Entity<Emitter>,
        cx: &mut App,
        mut on_event: impl FnMut(Entity<Emitter>, &Evt, &mut Window, &mut App) + 'static,
    ) -> Subscription
    where
        Emitter: EventEmitter<Evt>,
        Evt: 'static,
    {
        let entity_id = entity.entity_id();
        let handle = entity.downgrade();
        let window_handle = self.handle;
        cx.new_subscription(
            entity_id,
            (
                TypeId::of::<Evt>(),
                Box::new(move |event, cx| {
                    window_handle
                        .update(cx, |_, window, cx| {
                            if let Some(entity) = handle.upgrade() {
                                let event = event.downcast_ref().expect("invalid event type");
                                on_event(entity, event, window, cx);
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false)
                }),
            ),
        )
    }

    /// Register a callback to be invoked when the given `Entity` is released.
    pub fn observe_release<T>(
        &self,
        entity: &Entity<T>,
        cx: &mut App,
        on_release: impl FnOnce(&mut T, &mut Window, &mut App) + 'static,
    ) -> Subscription
    where
        T: 'static,
    {
        let entity_id = entity.entity_id();
        let window_handle = self.handle;
        cx.release_listeners.insert(
            entity_id,
            Box::new(move |entity, cx| {
                let entity = entity.downcast_mut().expect("invalid entity type");
                let _ = window_handle.update(cx, |_, window, cx| on_release(entity, window, cx));
            }),
        )
    }

    /// Creates an [`AsyncWindowContext`], which has a static lifetime and can be held across
    /// await points in async code.
    pub fn to_async(&self, cx: &App) -> AsyncWindowContext {
        AsyncWindowContext::new_context(cx.to_async(), self.handle)
    }

    /// Schedule the given closure to be run directly after the current frame is rendered.
    #[track_caller]
    pub fn on_next_frame(&self, callback: impl FnOnce(&mut Window, &mut App) + 'static) {
        if self.next_frame_origin.get().is_none() && !self.frame_presented_observers.is_empty() {
            self.next_frame_origin
                .set(Some(std::panic::Location::caller()));
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            let site = std::panic::Location::caller();
            FRAME_REQUEST_SITES.with(|sites| sites.borrow_mut().push(site));
        }
        RefCell::borrow_mut(&self.next_frame_callbacks).push(Box::new(callback));
        self.platform_window.schedule_frame();
        // Next-frame callbacks create frame demand without dirtying the
        // window, so the platform's frame source must be woken explicitly.
        self.invalidator.request_next_frame();
    }

    #[allow(missing_docs)]
    pub fn wants_frame(&self) -> bool {
        self.invalidator.is_dirty() || self.has_pending_animation() || self.needs_present.get()
    }

    #[allow(missing_docs)]
    pub fn take_frame_input(&mut self) -> Option<(&'static str, Instant)> {
        self.invalidator.inner.borrow_mut().frame_input.take()
    }

    #[allow(missing_docs)]
    pub fn has_pending_animation(&self) -> bool {
        !self.next_frame_callbacks.borrow().is_empty()
            || self.scene_animation_interval.get().is_some()
    }

    #[allow(missing_docs)]
    pub fn draw_this_turn(&mut self) {
        self.refresh();
        self.platform_window.draw_with_next_commit();
    }

    #[allow(missing_docs)]
    pub fn native_view_frame_shown(&self, id: NativeViewId) -> Option<bool> {
        self.platform_window.native_view_frame_shown(id)
    }

    #[allow(missing_docs)]
    pub fn redraw_this_turn(&mut self) {
        self.request_redraw();
        self.platform_window.draw_with_next_commit();
    }

    #[allow(missing_docs)]
    pub fn native_view_placements_shown(&self) -> bool {
        self.platform_window.native_view_placements_shown()
    }

    #[allow(missing_docs)]
    pub fn shades_foreign_windows(&self) -> bool {
        self.platform_window.shades_foreign_windows()
    }

    #[allow(missing_docs)]
    pub fn supports_native_view_warp(&self) -> bool {
        self.platform_window.supports_native_view_warp()
    }

    #[allow(missing_docs)]
    pub fn render_scene_snapshot_to_image(
        &self,
        snapshot: &crate::SceneSnapshot,
        crop: Bounds<Pixels>,
    ) -> anyhow::Result<image::RgbaImage> {
        let scale = self.scale_factor();
        let window = Bounds::new(Point::default(), self.viewport_size()).scale(scale);
        let mut scene = Scene::default();
        scene.replay_snapshot_translated(snapshot, Point::default(), window);
        scene.finish();
        let full = self.platform_window.render_to_image(&scene, 1.)?;
        native_view::padded_crop(&full, crop.scale(scale))
    }

    #[allow(missing_docs)]
    pub fn set_foreign_window_shades(&mut self, shades: Vec<ForeignWindowShade>) {
        if self.foreign_window_shades == shades {
            return;
        }
        self.platform_window.set_foreign_window_shades(&shades);
        self.foreign_window_shades = shades;
    }

    #[allow(missing_docs)]
    pub fn foreign_window_shades(&self) -> &[ForeignWindowShade] {
        &self.foreign_window_shades
    }

    #[allow(missing_docs)]
    pub fn take_native_view_waits_gave_up(&self) -> u32 {
        self.platform_window.take_native_view_waits_gave_up()
    }

    #[allow(missing_docs)]
    pub fn wake_native_view_behind(&self, view: &NativeView, behind: &NativeView) -> bool {
        self.platform_window
            .wake_native_view_behind(view.id(), behind.id())
    }

    #[allow(missing_docs)]
    pub fn reveal_native_view_immediately(&self, view: &NativeView) -> bool {
        view.window_handle() == self.handle && self.platform_window.reveal_native_view(view.id())
    }

    /// Schedule a frame to be drawn on the next animation frame.
    ///
    /// This is useful for elements that need to animate continuously, such as a video player or an animated GIF.
    /// It will cause the window to redraw on the next frame, even if no other changes have occurred.
    ///
    /// If called from within a view, it will notify that view on the next frame. Otherwise, it will refresh the entire window.
    ///
    /// Callers driving purely decorative animations (spinners, pulses, and the
    /// like) should prefer [`AnimationExt::with_animation`](crate::AnimationExt::with_animation),
    /// which automatically respects [`App::reduce_motion`]. When using this
    /// method directly for decorative motion, check [`App::reduce_motion`]
    /// and skip the frame request when it is set.
    #[track_caller]
    pub fn request_animation_frame(&self) {
        let entity = self.current_view();
        crate::fast::layers::invalidate::note_animation_frame(self, entity);
        self.on_next_frame(move |_, cx| cx.notify(entity));
    }

    #[allow(missing_docs)]
    pub fn begin_material_motion(&self) {
        self.platform_window.begin_material_motion();
    }

    #[allow(missing_docs)]
    #[track_caller]
    pub fn request_interactive_frame(&self) {
        self.platform_window.continue_gesture_motion();
        self.hold_interactive_motion();
        self.request_animation_frame();
    }

    #[allow(missing_docs)]
    pub fn hold_interactive_motion(&self) {
        self.input_rate_tracker
            .borrow_mut()
            .hold_interactive_for(INTERACTIVE_MOTION_HOLD);
    }

    pub(crate) fn advance_scene_animations(&mut self, cx: &App) {
        let elapsed = cx.background_executor().now() - cx.synced_animation_epoch;
        self.rendered_frame.scene.advance_animations(elapsed);
    }

    /// Runs all callbacks scheduled via [`Self::on_next_frame`], returning how many ran.
    ///
    /// Tests have no platform frame loop, so this simulates the delivery of the
    /// next frame.
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_next_frame(&mut self, cx: &mut App) -> usize {
        let callbacks = self.next_frame_callbacks.take();
        self.next_frame_origin.take();
        let count = callbacks.len();
        for callback in callbacks {
            callback(self, cx);
        }
        count
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(missing_docs)]
    pub fn pending_frame_demand(&self) -> PendingFrameDemand {
        PendingFrameDemand {
            dirty: self.invalidator.is_dirty(),
            next_frame_callbacks: self.next_frame_callbacks.borrow().len(),
            scene_animation: self.scene_animation_interval.get().is_some(),
            needs_present: self.needs_present.get(),
            layout_nodes_last_frame: self
                .layout_engine
                .as_ref()
                .map_or(0, TaffyLayoutEngine::nodes_requested_last_frame),
        }
    }

    /// Spawn the future returned by the given closure on the application thread pool.
    /// The closure is provided a handle to the current window and an `AsyncWindowContext` for
    /// use within your future.
    #[track_caller]
    pub fn spawn<AsyncFn, R>(&self, cx: &App, f: AsyncFn) -> Task<R>
    where
        R: 'static,
        AsyncFn: AsyncFnOnce(&mut AsyncWindowContext) -> R + 'static,
    {
        let handle = self.handle;
        cx.spawn(async move |app| {
            let mut async_window_cx = AsyncWindowContext::new_context(app.clone(), handle);
            f(&mut async_window_cx).await
        })
    }

    /// Spawn the future returned by the given closure on the application thread
    /// pool, with the given priority. The closure is provided a handle to the
    /// current window and an `AsyncWindowContext` for use within your future.
    #[track_caller]
    pub fn spawn_with_priority<AsyncFn, R>(
        &self,
        priority: Priority,
        cx: &App,
        f: AsyncFn,
    ) -> Task<R>
    where
        R: 'static,
        AsyncFn: AsyncFnOnce(&mut AsyncWindowContext) -> R + 'static,
    {
        let handle = self.handle;
        cx.spawn_with_priority(priority, async move |app| {
            let mut async_window_cx = AsyncWindowContext::new_context(app.clone(), handle);
            f(&mut async_window_cx).await
        })
    }

    /// Notify the window that its bounds have changed.
    ///
    /// This updates internal state like `viewport_size` and `scale_factor` from
    /// the platform window, then notifies observers. Normally called automatically
    /// by the platform's resize callback, but exposed publicly for test infrastructure.
    pub fn bounds_changed(&mut self, cx: &mut App) {
        let scale_factor = self.platform_window.scale_factor();
        let mut geometry_changed = false;
        if self.scale_factor != scale_factor {
            self.scale_factor = scale_factor;
            geometry_changed = true;
            if let Some(layout_engine) = self.layout_engine.as_mut() {
                layout_engine.clear_layout_cache();
            }
        }
        let viewport_size = self.platform_window.content_size();
        let window_bounds = self.platform_window.window_bounds();
        geometry_changed |=
            self.viewport_size != viewport_size || self.last_window_bounds != window_bounds;
        self.viewport_size = viewport_size;
        self.last_window_bounds = window_bounds;
        cx.sync_window_update_entry(self);
        let mouse_position = self.platform_window.mouse_position();
        if self.mouse_position != mouse_position {
            self.mouse_position = mouse_position;
            cx.ambient_changed::<crate::fast::dependencies::ambient::Pointer>();
        }

        if geometry_changed {
            self.refresh();
        } else {
            self.request_redraw();
        }

        self.bounds_observers
            .clone()
            .retain(|callback| callback(self, cx));
    }

    pub(crate) fn display_changed(handle: AnyWindowHandle, cx: &mut App) {
        let moved_to = handle
            .update(cx, |_, window, _| {
                let display_id = window.platform_window.display().map(|display| display.id());
                let moved = display_id != window.display_id;
                window.display_id = display_id;
                moved.then_some(display_id)
            })
            .with_context(|| {
                format!(
                    "handling display change for window {:?}",
                    handle.window_id()
                )
            })
            .log_err()
            .flatten();
        let Some(display_id) = moved_to else {
            return;
        };
        // The platform's notifications about the window and about displays
        // arrive in no guaranteed order, so make sure App knows the display
        // before the window's observers read its state.
        if let Some(display_id) = display_id
            && !cx.knows_display(display_id)
        {
            cx.displays_changed();
        }
        handle
            .update(cx, |_, window, cx| window.notify_display_observers(cx))
            .with_context(|| {
                format!(
                    "notifying display observers for window {:?}",
                    handle.window_id()
                )
            })
            .log_err();
    }

    pub(crate) fn notify_display_observers(&mut self, cx: &mut App) {
        self.display_observers
            .clone()
            .retain(|callback| callback(self, cx));
    }

    /// The time between refreshes of the display the window is on, as of the
    /// platform's last display change notification. Variable refresh rate
    /// displays report their maximum rate. Returns `None` when the platform
    /// doesn't report it.
    pub fn refresh_interval(&self, cx: &App) -> Option<Duration> {
        cx.display_refresh_interval(self.display_id?)
    }

    /// Registers a callback invoked when the window moves to another display
    /// or its display's properties change, for example its refresh
    /// interval. [`Self::refresh_interval`] already returns the new value
    /// when the callback runs.
    pub fn observe_window_display(
        &self,
        mut callback: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.display_observers.insert(Box::new(move |window, cx| {
            callback(window, cx);
            true
        }))
    }

    /// Returns the bounds of the current window in the global coordinate space, which could span across multiple displays.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.platform_window.bounds()
    }

    /// Returns the regions of this window obscured by system UI and the keyboard.
    pub fn insets(&self) -> WindowInsets {
        self.platform_window.insets()
    }

    /// Renders the last drawn frame's scene to a texture and returns the pixel data as an RGBA
    /// image, without presenting it or touching what the window shows.
    ///
    /// `scale` is relative to the window's device pixels and must be in `(0, 1]`: 1.0 renders at
    /// the window's drawable size and 0.5 at half of it, each side rounded down. Native views
    /// and system materials are not part of the scene, so they are not in the image. Returns an
    /// error on platforms that cannot render a window offscreen.
    pub fn render_to_image(&self, scale: f32) -> anyhow::Result<image::RgbaImage> {
        anyhow::ensure!(
            scale.is_finite() && scale > 0. && scale <= 1.,
            "render_to_image scale must be in (0, 1], got {scale}"
        );
        self.platform_window
            .render_to_image(&self.rendered_frame.scene, scale)
    }

    #[allow(missing_docs)]
    pub fn render_to_float_image(&self, scale: f32) -> anyhow::Result<image::Rgba32FImage> {
        anyhow::ensure!(
            scale.is_finite() && scale > 0. && scale <= 1.,
            "render_to_float_image scale must be in (0, 1], got {scale}"
        );
        self.platform_window
            .render_to_float_image(&self.rendered_frame.scene, scale)
    }

    /// Borrows the most recently rendered frame's scene, so benchmarks can validate their
    /// output and report batch counts without cloning it.
    #[cfg(any(test, feature = "test-support", feature = "bench-support"))]
    pub fn rendered_scene(&self) -> &Scene {
        &self.rendered_frame.scene
    }

    #[cfg(any(test, feature = "test-support", feature = "bench-support"))]
    #[allow(missing_docs)]
    pub fn hit_test_point(&self, position: Point<Pixels>) -> usize {
        self.rendered_frame.hit_test_count(position)
    }

    #[allow(missing_docs)]
    pub fn holds_interactive_motion(&self) -> bool {
        self.input_rate_tracker.borrow().is_interactive()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(missing_docs)]
    pub fn end_interactive_motion(&self) {
        self.input_rate_tracker.borrow_mut().interactive_until = None;
    }

    /// Returns the quads in the most recently rendered frame's scene, so tests can assert on
    /// painted output without rasterizing the frame. Quad bounds are in scaled pixels and are
    /// not clipped; each quad carries the content mask it will be clipped to when drawn. Quads
    /// whose bounds don't intersect their content mask are culled at paint time and won't appear.
    #[cfg(any(test, feature = "test-support"))]
    pub fn painted_quads(&self) -> Vec<Quad> {
        self.rendered_frame.scene.flatten_groups().quads
    }

    /// Returns the underlines in the most recently rendered frame's scene.
    #[cfg(any(test, feature = "test-support"))]
    pub fn painted_underlines(&self) -> Vec<Underline> {
        self.rendered_frame.scene.flatten_groups().underlines
    }

    /// Set the content size of the window.
    pub fn resize(&mut self, size: Size<Pixels>) {
        self.clean_frame = None;
        self.platform_window.resize(size);
    }

    /// Returns whether or not the window is currently fullscreen
    pub fn is_fullscreen(&self) -> bool {
        self.platform_window.is_fullscreen()
    }

    pub fn set_keep_on_top(&self, on: bool) -> bool {
        self.platform_window.set_keep_on_top(on)
    }

    pub fn is_kept_on_top(&self) -> bool {
        self.platform_window.is_kept_on_top()
    }

    /// Returns whether the window is currently in simple (borderless) fullscreen,
    /// where it covers the entire screen including the menu bar and notch area.
    /// Always `false` on platforms other than macOS.
    pub fn is_simple_fullscreen(&self) -> bool {
        self.platform_window.is_simple_fullscreen()
    }

    pub(crate) fn appearance_changed(&mut self, cx: &mut App) {
        let appearance = self.platform_window.appearance();
        if self.appearance != appearance {
            self.appearance = appearance;
            self.refresh();
        }

        self.appearance_observers
            .clone()
            .retain(|callback| callback(self, cx));
    }

    pub(crate) fn button_layout_changed(&mut self, cx: &mut App) {
        self.button_layout_observers
            .clone()
            .retain(|callback| callback(self, cx));
    }

    /// Returns the appearance of the current window.
    pub fn appearance(&self) -> WindowAppearance {
        self.appearance
    }

    /// Returns the size of the drawable area within the window.
    pub fn viewport_size(&self) -> Size<Pixels> {
        self.viewport_size
    }

    /// Returns the platform's visible viewport in window-local logical pixels.
    ///
    /// Unlike `viewport_size`, this can shrink or move when the keyboard opens.
    /// During drawing this is a consistent frame snapshot. Outside drawing it
    /// reflects the latest platform sample, not a synchronous geometry query.
    pub fn visual_viewport_bounds(&self) -> Bounds<Pixels> {
        self.platform_window.visual_viewport_bounds()
    }

    /// Returns a conservative rectangle avoiding platform-known obscured content.
    ///
    /// Intersects the visual viewport with the full layout area inset by system
    /// safe areas and keyboard occlusion. Unknown overlays cannot be excluded.
    pub fn fully_visible_bounds(&self) -> Bounds<Pixels> {
        let insets = self.platform_window.insets().effective();
        let viewport = self.viewport_size();
        let left = insets.left.max(Pixels::ZERO).min(viewport.width);
        let top = insets.top.max(Pixels::ZERO).min(viewport.height);
        let right = (viewport.width - insets.right.max(Pixels::ZERO)).max(left);
        let bottom = (viewport.height - insets.bottom.max(Pixels::ZERO)).max(top);
        let safe_bounds = Bounds::from_corners(point(left, top), point(right, bottom));
        let mut visible = safe_bounds.intersect(&self.visual_viewport_bounds());
        visible.size.width = visible.size.width.max(Pixels::ZERO);
        visible.size.height = visible.size.height.max(Pixels::ZERO);
        visible
    }

    /// Requests the virtual keyboard for the currently focused text input.
    ///
    /// Call from a user gesture on platforms that require one. The platform may
    /// decline the request; this does not change focus or the layout viewport.
    pub fn request_virtual_keyboard(&self) {
        self.platform_window.show_soft_keyboard();
    }

    /// Requests dismissal of the virtual keyboard without changing GPUI focus.
    pub fn dismiss_virtual_keyboard(&self) {
        self.platform_window.hide_soft_keyboard();
    }

    /// Returns whether this window is focused by the operating system (receiving key events).
    pub fn is_window_active(&self) -> bool {
        crate::fast::dependencies::read_window_active(self);
        self.active.get()
    }

    /// Returns whether this window is considered to be the window
    /// that currently owns the mouse cursor.
    /// On mac, this is equivalent to `is_window_active`.
    pub fn is_window_hovered(&self) -> bool {
        crate::fast::dependencies::read_window_hovered(self);
        if cfg!(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )) {
            self.hovered.get()
        } else {
            self.is_window_active()
        }
    }

    /// Toggle zoom on the window.
    pub fn zoom_window(&self) {
        self.platform_window.zoom();
    }

    /// Opens the native title bar context menu, useful when implementing client side decorations (Wayland and X11)
    pub fn show_window_menu(&self, position: Point<Pixels>) {
        self.platform_window.show_window_menu(position)
    }

    /// Handle window movement for Linux and macOS.
    /// Tells the compositor to take control of window movement (Wayland and X11)
    ///
    /// Events may not be received during a move operation.
    pub fn start_window_move(&self) {
        self.platform_window.start_window_move()
    }

    #[allow(missing_docs)]
    pub fn start_held_window_move(&self) {
        self.platform_window.start_held_window_move()
    }

    /// When using client side decorations, set this to the width of the invisible decorations (Wayland and X11)
    pub fn set_client_inset(&mut self, inset: Pixels) {
        self.client_inset = Some(inset);
        self.platform_window.set_client_inset(inset);
    }

    /// Sets the client-drawn corner radii so platform effects can match the window's shape.
    pub fn set_client_corner_radii(&mut self, radii: Corners<Pixels>) {
        self.client_corner_radii = radii;
        self.platform_window.set_client_corner_radii(radii);
    }

    /// Returns the client_inset value by [`Self::set_client_inset`].
    pub fn client_inset(&self) -> Option<Pixels> {
        self.client_inset
    }

    /// Returns whether the title bar window controls need to be rendered by the application (Wayland and X11)
    pub fn window_decorations(&self) -> Decorations {
        self.platform_window.window_decorations()
    }

    /// Returns whether this window is resizable.
    pub fn is_resizable(&self) -> bool {
        self.is_resizable
    }

    /// Returns whether this window is minimizable.
    pub fn is_minimizable(&self) -> bool {
        self.is_minimizable
    }

    /// Returns the controls supported by the platform.
    pub fn window_controls(&self) -> WindowControls {
        self.platform_window.window_controls()
    }

    /// Updates the window's title at the platform level.
    pub fn set_window_title(&mut self, title: &str) {
        self.platform_window.set_title(title);
        self.a11y.set_window_title(title.to_string());
    }

    /// Sets the position of the macOS traffic light buttons.
    #[cfg(target_os = "macos")]
    pub fn set_traffic_light_position(&self, position: Point<Pixels>) {
        self.platform_window.set_traffic_light_position(position);
    }

    /// Shows or hides the native macOS titlebar, including the traffic light buttons.
    #[cfg(target_os = "macos")]
    pub fn set_native_titlebar_visibility(&self, visible: bool) {
        self.platform_window.set_native_titlebar_visibility(visible);
    }

    /// Sets the application identifier.
    pub fn set_app_id(&mut self, app_id: &str) {
        self.platform_window.set_app_id(app_id);
    }

    #[allow(missing_docs)]
    pub fn set_icon(&mut self, icon: Option<Arc<image::RgbaImage>>) -> bool {
        self.platform_window.set_icon(icon)
    }

    /// Sets the window background appearance.
    pub fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        self.platform_window
            .set_background_appearance(background_appearance);
    }

    #[allow(missing_docs)]
    pub fn set_backdrop_layer(&self, spec: Option<BackdropLayerSpec>) {
        self.platform_window
            .set_backdrop_layer(spec.map(BackdropLayerSpec::sanitized));
    }

    /// Sets the gradients the backdrop layer draws above its base tint and
    /// below its grain. A `base` gradient replaces the spec's three-stop one.
    pub fn set_backdrop_gradients(&self, gradients: crate::BackdropGradients) {
        self.platform_window
            .set_backdrop_gradients(gradients.sanitized());
    }

    #[allow(missing_docs)]
    pub fn set_backdrop_with_gradients(
        &self,
        spec: Option<BackdropLayerSpec>,
        gradients: crate::BackdropGradients,
    ) {
        self.platform_window.set_backdrop_layer_and_gradients(
            spec.map(BackdropLayerSpec::sanitized),
            gradients.sanitized(),
        );
    }

    /// Keeps the window's key appearance (active traffic lights and vibrancy)
    /// while the application is inactive, if it was the key or main window.
    /// Only macOS honors this.
    pub fn set_keeps_key_appearance(&self, keeps: bool) {
        self.platform_window.set_keeps_key_appearance(keeps);
    }

    #[allow(missing_docs)]
    pub fn set_frame_traffic_lights(&mut self, origin: Point<Pixels>, alpha: f32) {
        self.next_frame.scene.traffic_lights = Some((origin, alpha.clamp(0., 1.)));
    }

    #[allow(missing_docs)]
    pub fn set_traffic_light_origin(&self, origin: Point<Pixels>) {
        self.platform_window.set_traffic_light_origin(origin);
    }

    #[allow(missing_docs)]
    pub fn set_traffic_light_alpha(&self, alpha: f32) {
        self.platform_window.set_traffic_light_alpha(alpha);
    }

    #[allow(missing_docs)]
    pub fn set_deep_color(&self, deep_color: bool) {
        self.platform_window.set_deep_color(deep_color);
    }

    /// Mark the window as dirty at the platform level.
    pub fn set_window_edited(&mut self, edited: bool) {
        self.platform_window.set_edited(edited);
    }

    /// Set the path of the file this window represents.
    /// On macOS, this sets the window's accessibility document property (AXDocument).
    pub fn set_document_path(&self, path: Option<&std::path::Path>) {
        self.platform_window.set_document_path(path);
    }

    /// Determine the display on which the window is visible.
    pub fn display(&self, cx: &App) -> Option<Rc<dyn PlatformDisplay>> {
        cx.platform
            .displays()
            .into_iter()
            .find(|display| Some(display.id()) == self.display_id)
    }

    /// Show the platform character palette.
    pub fn show_character_palette(&self) {
        self.platform_window.show_character_palette();
    }

    /// The scale factor of the display associated with the window. For example, it could
    /// return 2.0 for a "retina" display, indicating that each logical pixel should actually
    /// be rendered as two pixels on screen.
    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Overrides the display scale factor for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_scale_factor(&mut self, scale_factor: f32) {
        if self.scale_factor != scale_factor {
            self.scale_factor = scale_factor;
            if let Some(layout_engine) = self.layout_engine.as_mut() {
                layout_engine.clear_layout_cache();
            }
        }
        self.refresh();
    }

    /// The size of an em for the base font of the application. Adjusting this value allows the
    /// UI to scale, just like zooming a web page.
    pub fn rem_size(&self) -> Pixels {
        crate::geometry::note_rems_read();
        self.current_rem_size()
    }

    pub(crate) fn current_rem_size(&self) -> Pixels {
        self.rem_size_override_stack
            .last()
            .copied()
            .unwrap_or(self.rem_size)
    }

    /// Sets the size of an em for the base font of the application. Adjusting this value allows the
    /// UI to scale, just like zooming a web page.
    pub fn set_rem_size(&mut self, rem_size: impl Into<Pixels>) {
        self.rem_size = rem_size.into();
    }

    /// Acquire a globally unique identifier for the given ElementId.
    /// Only valid for the duration of the provided closure.
    pub fn with_global_id<R>(
        &mut self,
        element_id: ElementId,
        f: impl FnOnce(&GlobalElementId, &mut Self) -> R,
    ) -> R {
        self.with_id(element_id, |this| {
            let global_id = crate::fast::global_id::current(this);

            f(&global_id, this)
        })
    }

    /// Calls the provided closure with the element ID pushed on the stack.
    #[inline]
    pub fn with_id<R>(
        &mut self,
        element_id: impl Into<ElementId>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.element_id_stack.push(element_id.into());
        let result = f(self);
        self.element_id_stack.pop();
        result
    }

    /// Executes the provided function with the specified rem size.
    ///
    /// This method must only be called as part of element drawing.
    // This function is called in a highly recursive manner in editor
    // prepainting, make sure its inlined to reduce the stack burden
    #[inline]
    pub fn with_rem_size<F, R>(&mut self, rem_size: Option<impl Into<Pixels>>, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        self.invalidator.debug_assert_paint_or_prepaint();

        if let Some(rem_size) = rem_size {
            self.rem_size_override_stack.push(rem_size.into());
            let result = f(self);
            self.rem_size_override_stack.pop();
            result
        } else {
            f(self)
        }
    }

    /// The line height associated with the current text style.
    pub fn line_height(&self) -> Pixels {
        self.text_style()
            .line_height_in_pixels(self.current_rem_size())
    }

    /// Rounds a logical value to the nearest device pixel.
    #[inline]
    pub fn pixel_snap(&self, value: Pixels) -> Pixels {
        px(round_to_device_pixel(value.0, self.scale_factor()) / self.scale_factor())
    }

    /// f64 variant of [`Self::pixel_snap`].
    #[inline]
    pub fn pixel_snap_f64(&self, value: f64) -> f64 {
        let scale_factor = f64::from(self.scale_factor());
        round_half_toward_zero_f64(value * scale_factor) / scale_factor
    }

    /// Snaps a bounds' origin and size to the nearest device pixel.
    #[inline]
    pub fn pixel_snap_bounds(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        bounds.map(|c| self.pixel_snap(c))
    }

    /// Snaps a point's coordinates to the nearest device pixel.
    #[inline]
    pub fn pixel_snap_point(&self, position: Point<Pixels>) -> Point<Pixels> {
        position.map(|c| self.pixel_snap(c))
    }

    /// Returns the snapped device-space bounds used to paint an underline.
    pub fn underline_bounds(
        &self,
        origin: Point<Pixels>,
        width: Pixels,
        style: &UnderlineStyle,
    ) -> Bounds<ScaledPixels> {
        let scale_factor = self.scale_factor();
        let thickness = self.snap_stroke(style.thickness);
        let height = if style.wavy {
            ScaledPixels(thickness.0 * 3.)
        } else {
            thickness
        };
        Bounds {
            origin: origin.map(|c| ScaledPixels(round_to_device_pixel(c.0, scale_factor))),
            size: size(self.snap_stroke(width), height),
        }
    }

    /// Paints an underline excluding absolute device-space horizontal spans.
    pub fn paint_underline_with_exclusions(
        &mut self,
        origin: Point<Pixels>,
        width: Pixels,
        style: &UnderlineStyle,
        exclusions: &[Range<ScaledPixels>],
    ) {
        self.invalidator.debug_assert_paint();
        let underline = self.underline(origin, width, style);
        if exclusions.is_empty() {
            self.next_frame.scene.insert_primitive(underline);
            return;
        }

        let bounds = underline.bounds.intersect(&underline.content_mask.bounds);
        if bounds.is_empty() {
            return;
        }

        let mut exclusions = exclusions
            .iter()
            .filter_map(|span| {
                let start = span.start.max(bounds.left());
                let end = span.end.min(bounds.right());
                (start < end).then_some(start..end)
            })
            .collect::<SmallVec<[_; 4]>>();
        if exclusions.is_empty() {
            self.next_frame.scene.insert_primitive(underline);
            return;
        }
        exclusions.sort_unstable_by_key(|span| span.start);

        let mut paint_span = |start, end| {
            self.next_frame.scene.insert_primitive(Underline {
                content_mask: ContentMask {
                    bounds: Bounds::from_corners(
                        point(start, bounds.top()),
                        point(end, bounds.bottom()),
                    ),
                },
                ..underline
            });
        };
        let mut start = bounds.left();
        for exclusion in exclusions {
            if start < exclusion.start {
                paint_span(start, exclusion.start);
            }
            start = start.max(exclusion.end);
        }
        if start < bounds.right() {
            paint_span(start, bounds.right());
        }
    }

    fn underline(&self, origin: Point<Pixels>, width: Pixels, style: &UnderlineStyle) -> Underline {
        Underline {
            order: 0,
            pad: 0,
            bounds: self.underline_bounds(origin, width, style),
            content_mask: self.snapped_content_mask(),
            color: style
                .color
                .unwrap_or_default()
                .opacity(self.element_opacity()),
            thickness: self.snap_stroke(style.thickness),
            wavy: style.wavy.into(),
        }
    }

    #[inline]
    pub(crate) fn snap_bounds(&self, bounds: Bounds<Pixels>) -> Bounds<ScaledPixels> {
        let scale_factor = self.scale_factor();
        let left = round_to_device_pixel(bounds.left().0, scale_factor);
        let top = round_to_device_pixel(bounds.top().0, scale_factor);
        let right = round_to_device_pixel(bounds.right().0, scale_factor).max(left);
        let bottom = round_to_device_pixel(bounds.bottom().0, scale_factor).max(top);
        Bounds::from_corners(
            point(ScaledPixels(left), ScaledPixels(top)),
            point(ScaledPixels(right), ScaledPixels(bottom)),
        )
    }

    /// Rounds half-to-zero but clamps any non-zero input up to 1 dp so thin strokes do not disappear.
    #[inline]
    fn snap_stroke(&self, value: Pixels) -> ScaledPixels {
        ScaledPixels(round_stroke_to_device_pixel(value.0, self.scale_factor()))
    }

    #[inline]
    fn snap_border_widths(&self, edges: Edges<Pixels>) -> Edges<ScaledPixels> {
        edges.map(|e| self.snap_stroke(*e))
    }

    /// Floors the near edge and ceils the far edge, producing a strict superset of the raw region.
    #[inline]
    pub(crate) fn cover_bounds(&self, bounds: Bounds<Pixels>) -> Bounds<ScaledPixels> {
        let scale_factor = self.scale_factor();
        let left = floor_to_device_pixel(bounds.left().0, scale_factor);
        let top = floor_to_device_pixel(bounds.top().0, scale_factor);
        // Rounding outward would turn an empty region into a 1px strip at
        // fractional positions, so return a zero size instead. Negative
        // sizes become zero too, because the blurred shadow shader draws a
        // negative-size hole the same as a positive one.
        if bounds.is_empty() {
            return Bounds::new(
                point(ScaledPixels(left), ScaledPixels(top)),
                Size::default(),
            );
        }
        let right = ceil_to_device_pixel(bounds.right().0, scale_factor).max(left);
        let bottom = ceil_to_device_pixel(bounds.bottom().0, scale_factor).max(top);
        Bounds::from_corners(
            point(ScaledPixels(left), ScaledPixels(top)),
            point(ScaledPixels(right), ScaledPixels(bottom)),
        )
    }

    #[inline]
    pub(crate) fn snapped_content_mask(&self) -> ContentMask<ScaledPixels> {
        ContentMask {
            bounds: self.cover_bounds(self.content_mask().bounds),
        }
    }

    /// Call to prevent the default action of an event. Currently only used to prevent
    /// parent elements from becoming focused on mouse down.
    pub fn prevent_default(&mut self) {
        self.default_prevented = true;
    }

    /// Obtain whether default has been prevented for the event currently being dispatched.
    pub fn default_prevented(&self) -> bool {
        self.default_prevented
    }

    /// Determine whether the given action is available along the dispatch path to the currently focused element.
    pub fn is_action_available(&self, action: &dyn Action, cx: &App) -> bool {
        let node_id =
            self.focus_node_id_in_rendered_frame(self.focused(cx).map(|handle| handle.id));
        self.is_action_available_on_node(action, node_id, cx)
    }

    /// Determine whether the given action is available along the dispatch path to the given focus_handle.
    pub fn is_action_available_in(
        &self,
        action: &dyn Action,
        focus_handle: &FocusHandle,
        cx: &App,
    ) -> bool {
        self.rendered_frame
            .dispatch_tree
            .focusable_node_id(focus_handle.id)
            .is_some_and(|node_id| self.is_action_available_on_node(action, node_id, cx))
    }

    fn is_action_available_on_node(
        &self,
        action: &dyn Action,
        node_id: DispatchNodeId,
        cx: &App,
    ) -> bool {
        self.rendered_frame
            .dispatch_tree
            .is_action_available(action, node_id)
            || cx
                .global_action_listeners
                .contains_key(&action.as_any().type_id())
    }

    /// The position of the mouse relative to the window.
    pub fn mouse_position(&self) -> Point<Pixels> {
        crate::fast::dependencies::read_pointer(self);
        self.mouse_position
    }

    #[allow(missing_docs)]
    pub fn start_tab_drag(&self) -> Option<oneshot::Receiver<Option<crate::PointerTarget>>> {
        self.platform_window.start_tab_drag()
    }

    #[allow(missing_docs)]
    pub fn pointer_exited(&self) -> bool {
        self.pointer_exited
    }

    pub(crate) fn pointer_exits(&self) -> u64 {
        self.pointer_exits
    }

    fn replays_last_drag(&self, event: &PlatformInput) -> bool {
        let PlatformInput::MouseMove(mouse_move) = event else {
            return false;
        };
        mouse_move.pressed_button.is_some_and(|button| {
            self.last_drag_move == Some((mouse_move.position, button, mouse_move.modifiers))
        })
    }

    fn note_drag_move(&mut self, event: &PlatformInput) {
        match event {
            PlatformInput::MouseMove(mouse_move) => {
                self.last_drag_move = mouse_move
                    .pressed_button
                    .map(|button| (mouse_move.position, button, mouse_move.modifiers));
            }
            PlatformInput::MouseDown(_) | PlatformInput::MouseUp(_) => self.last_drag_move = None,
            _ => {}
        }
    }

    fn keep_pointer_out(&mut self) {
        self.pointer_exited = true;
        self.mouse_hit_test = HitTest::default();
    }

    fn track_pointer(&mut self, position: Point<Pixels>) {
        self.mouse_position = position;
        if self.pointer_exited {
            self.pointer_exited = false;
            self.refresh();
        }
    }

    fn pointer_hit_test(&self, frame: &Frame) -> HitTest {
        if self.pointer_exited {
            HitTest::default()
        } else {
            frame.hit_test(self.mouse_position)
        }
    }

    fn leave_pointer(&mut self) {
        self.keep_pointer_out();
        self.refresh();
    }

    /// Captures the pointer for the given hitbox. While captured, all mouse move and mouse up
    /// events will be routed to listeners that check this hitbox's `is_hovered` status,
    /// regardless of actual hit testing. This enables drag operations that continue
    /// even when the pointer moves outside the element's bounds.
    ///
    /// The capture is automatically released on mouse up.
    pub fn capture_pointer(&mut self, hitbox_id: HitboxId) {
        self.captured_hitbox = Some(hitbox_id);
    }

    /// Releases any active pointer capture.
    pub fn release_pointer(&mut self) {
        self.captured_hitbox = None;
    }

    /// Returns the hitbox that has captured the pointer, if any.
    pub fn captured_hitbox(&self) -> Option<HitboxId> {
        self.captured_hitbox
    }

    /// Captures the current long press for the given entity.
    ///
    /// The capture is released when the gesture ends or is cancelled, or when
    /// a replacement touch begins. A listener must also call
    /// [`Self::prevent_default`] on the started event to claim the gesture.
    pub fn capture_long_press<T: 'static>(&mut self, entity: &Entity<T>) {
        self.long_press_capture = Some(entity.entity_id());
    }

    /// Returns whether the given entity has captured the current long press.
    pub fn has_long_press_capture<T: 'static>(&self, entity: &Entity<T>) -> bool {
        self.long_press_capture == Some(entity.entity_id())
    }

    /// The current state of the keyboard's modifiers
    pub fn modifiers(&self) -> Modifiers {
        crate::fast::dependencies::read_keys(self);
        self.modifiers
    }

    #[allow(missing_docs)]
    pub fn mouse_down_serial(&self) -> u64 {
        MOUSE_DOWN_SERIAL.with(Cell::get)
    }

    #[allow(missing_docs)]
    pub fn mark_press(&mut self, target: &'static str, clicks: usize) -> Option<PressMark> {
        let mark = PressMark {
            serial: self.mouse_down_serial(),
            clicks,
            target,
        };
        self.press_mark.replace(mark)
    }

    /// Returns true if the last input event was keyboard-based (key press, tab navigation, etc.)
    /// This is used for focus-visible styling to show focus indicators only for keyboard navigation.
    pub fn last_input_was_keyboard(&self) -> bool {
        crate::fast::dependencies::read_input_modality(self);
        self.last_input_modality == InputModality::Keyboard
    }

    /// Returns whether the last input event came from a touch screen.
    pub fn last_input_was_touch(&self) -> bool {
        crate::fast::dependencies::read_input_modality(self);
        self.last_input_modality == InputModality::Touch
    }

    /// The current state of the keyboard's capslock
    pub fn capslock(&self) -> Capslock {
        crate::fast::dependencies::read_keys(self);
        self.capslock
    }

    /// Produces a new frame and assigns it to `rendered_frame`. To actually show
    /// the contents of the new [`Scene`], use [`Self::present`].
    #[profiling::function]
    pub fn draw(&mut self, cx: &mut App) -> ArenaClearNeeded {
        let draw_start = self.measures_frames().then(Instant::now);
        self.draw_phases = None;
        cx.note_dropped_images();
        // Drain every draw in profiler builds so a previous frame's
        // first-invalidation timestamp can't be attributed to this one.
        #[cfg(feature = "profiler")]
        let frame_dirty = self.invalidator.take_frame_dirty();
        #[cfg(feature = "profiler")]
        self.window_profiler.begin_draw();

        if self.platform_window.prepare_frame() {
            self.refresh();
        }
        if !cx.mode.skip_drawing() && crate::fast::layers::direct::present(self, cx) {
            self.clean_frame = None;
            self.rendered_frame.invalidate_hit_index();
            self.mouse_hit_test = self.pointer_hit_test(&self.rendered_frame);
            self.reset_cursor_style(cx);
            self.finish_draw(
                cx,
                draw_start,
                #[cfg(feature = "profiler")]
                frame_dirty,
            );
            return ArenaClearNeeded::noop(&cx.element_arena);
        }
        if !cx.mode.skip_drawing() && self.try_reuse_clean_frame(cx) {
            self.reset_cursor_style(cx);
            self.finish_draw(
                cx,
                draw_start,
                #[cfg(feature = "profiler")]
                frame_dirty,
            );
            return ArenaClearNeeded::noop(&cx.element_arena);
        }
        self.clean_frame = None;
        let arena_scope = ElementArenaScope::enter(&cx.element_arena);
        self.fast_layers.direct.clear();
        self.invalidate_entities();
        self.view_cache_hits.clear();
        self.view_cache_hit_log.clear();
        cx.entities.clear_accessed();
        debug_assert!(self.rendered_entity_stack.is_empty());
        self.invalidator.set_dirty(false);
        self.requested_autoscroll = None;

        // Restore the previously-used input handler.
        // Place it back into a None slot (left by a previous .take()) so that
        // cached paint_range indices in reuse_paint find the handler at the
        // expected position.
        if let Some(input_handler) = self.platform_window.take_input_handler() {
            crate::fast::retained::note_restored_input_handler(self, &input_handler);
            if let Some(slot) = self
                .rendered_frame
                .input_handlers
                .iter_mut()
                .rev()
                .find(|h| h.is_none())
            {
                *slot = Some(input_handler);
            } else {
                self.rendered_frame.input_handlers.push(Some(input_handler));
            }
        }
        if !cx.mode.skip_drawing() {
            self.layout_engine
                .as_mut()
                .unwrap()
                .clear_if_scale_factor_changed(self.scale_factor);
            self.draw_roots(cx);
            #[cfg(feature = "profiler")]
            {
                let viewport_size = self.viewport_size;
                let scale_factor = self.scale_factor();
                self.debug_frame_overlay.paint(
                    &mut self.next_frame.scene,
                    viewport_size,
                    scale_factor,
                );
            }
        }
        self.dirty_views.clear();
        self.next_frame.window_active = self.active.get();

        // Register requested input handler with the platform window.
        // Use .take() instead of .pop() to preserve Vec length, so that cached
        // paint_range indices remain valid for reuse_paint on the next frame.
        // Search backwards to find the last Some entry, since reuse_paint may
        // have copied None slots from the previous frame. (Fixes #50456)
        let focused_text_input = if let Some(mut input_handler) = self
            .next_frame
            .input_handlers
            .iter_mut()
            .rev()
            .find_map(|h| h.take())
        {
            let accepts_text_input = input_handler.accepts_text_input(self, cx);
            crate::fast::retained::note_installed_input_handler(self, &input_handler);
            self.platform_window.set_input_handler(input_handler);
            self.focus.filter(|_| accepts_text_input)
        } else {
            None
        };
        self.apply_text_input_configuration(cx);
        let previous = mem::replace(&mut self.focused_text_input, focused_text_input);
        if previous.is_some() != focused_text_input.is_some() {
            self.platform_window
                .text_input_state_changed(if focused_text_input.is_some() {
                    TextInputStateChange::FocusGained
                } else {
                    TextInputStateChange::FocusLost
                });
        }

        self.layout_engine.as_mut().unwrap().clear();
        crate::fast::layout_key::WindowLayout::end_frame(&mut self.fast_layout);
        self.text_system().finish_frame();
        crate::fast::global_id::GlobalIdCache::finish_frame(&mut self.global_ids);
        crate::fast::retained::finish_retained_frame(self);
        self.next_frame.finish(&mut self.rendered_frame);
        self.next_frame.scene.client_corner_radii = self
            .client_corner_radii
            .map(|radius| radius.scale(self.scale_factor));

        self.invalidator.set_phase(DrawPhase::Focus);
        let previous_focus_path = self.rendered_frame.focus_path();
        let previous_window_active = self.rendered_frame.window_active;
        mem::swap(&mut self.rendered_frame, &mut self.next_frame);
        self.scene_animation_interval
            .set(self.rendered_frame.scene.animation_frame_interval());
        self.next_frame.clear();
        crate::fast::layers::direct::prepare(self, cx);
        cx.sweep_unused_images(Some(self));
        let current_focus_path = self.rendered_frame.focus_path();
        let current_window_active = self.rendered_frame.window_active;
        let mut focus_before_listeners = self.focus;

        if previous_focus_path != current_focus_path
            || previous_window_active != current_window_active
        {
            if !previous_focus_path.is_empty() && current_focus_path.is_empty() {
                self.focus_lost_path = previous_focus_path.clone();
                self.focus_lost_listeners
                    .clone()
                    .retain(|listener| listener(self, cx));
                self.focus_lost_path = SmallVec::new();
                // The focus-lost fallback (e.g. a workspace refocusing itself) may target
                // an element that isn't part of the element tree, in which case scheduling
                // a redraw below would dispatch focus-lost again, looping forever. Only
                // track focus movement caused by the focus listeners.
                focus_before_listeners = self.focus;
            }

            let event = WindowFocusEvent {
                previous_focus_path: if previous_window_active {
                    previous_focus_path
                } else {
                    Default::default()
                },
                current_focus_path: if current_window_active {
                    current_focus_path
                } else {
                    Default::default()
                },
            };
            self.focus_listeners
                .clone()
                .retain(|listener| listener(&event, self, cx));
        }

        debug_assert!(self.rendered_entity_stack.is_empty());
        self.record_entities_accessed(cx);
        self.reset_cursor_style(cx);
        self.refreshing = false;
        self.invalidator.set_phase(DrawPhase::None);
        crate::fast::layers::hover_freeze::release_unhovered(self, cx);
        // Focus listeners may move focus (e.g. a dock forwarding focus to its active
        // panel). `Window::focus` suppresses `refresh` while a draw is in progress, so
        // schedule another frame here to render the new focus state and dispatch the
        // resulting focus events.
        if self.focus != focus_before_listeners {
            self.request_redraw();
        }
        self.record_clean_frame(cx);
        self.finish_draw(
            cx,
            draw_start,
            #[cfg(feature = "profiler")]
            frame_dirty,
        );

        arena_scope.exit(&cx.element_arena)
    }

    fn record_clean_frame(&mut self, cx: &App) {
        self.clean_frame = None;
        if cx.mode.skip_drawing()
            || self.removed
            || self.refreshing
            || !self.retained_state.view_retention
            || self.is_view_caching_disabled()
            || cx.has_active_drag()
            || self.prompt.is_some()
            || self.tooltip_bounds.is_some()
            || self.requested_autoscroll.is_some()
            || !self.foreign_window_shades.is_empty()
            || !self.native_views.is_empty()
            || !self.dirty_views.is_empty()
            || !self.retained_state.dirty_subtrees.is_empty()
            || !self.retained_state.subtrees_dirty_next_frame.is_empty()
            || !self.rem_size_override_stack.is_empty()
            || self.a11y.is_active()
            || crate::fast::a11y::stale(&self.a11y)
            || self.fast_layers.texture_dependencies.is_some()
            || self.focused_text_input.is_some()
            || self.retained_state.installed_input_focus.is_some()
            || self.scene_animation_interval.get().is_some()
            || !self.next_frame_callbacks.borrow().is_empty()
        {
            return;
        }
        #[cfg(any(feature = "inspector", debug_assertions))]
        if self.inspector.is_some() {
            return;
        }
        #[cfg(feature = "profiler")]
        if !matches!(
            self.debug_frame_overlay.mode(),
            DebugFrameOverlayMode::Hidden
        ) {
            return;
        }
        #[cfg(any(test, feature = "test-support"))]
        if self.fast_layers.forced_decision.is_some() {
            return;
        }
        let Some(root_entity) = self.root.as_ref().map(|r| r.entity_id()) else {
            return;
        };
        let frame = &self.rendered_frame;
        if !frame.deferred_draws.is_empty()
            || !frame.tooltip_requests.is_empty()
            || !frame.input_handlers.is_empty()
            || !frame.scene.native_views.is_empty()
            || !frame.scene.fast_popups.operations.is_empty()
            || !frame.scene.animations.is_empty()
            || frame
                .scene
                .source_animations
                .as_ref()
                .is_some_and(|animations| !animations.is_empty())
        {
            return;
        }
        let Some(root_record) = frame.retained.records.first() else {
            return;
        };
        let Some(retained_node_count) = root_record
            .layout
            .as_ref()
            .filter(|layout| !layout.keys.is_empty())
            .map(|layout| layout.keys.len() as u64)
        else {
            return;
        };
        if crate::fast::splice::view_entity(&root_record.id) != Some(root_entity)
            || !matches!(
                root_record.paint,
                crate::fast::retained::PaintStatus::Painted { .. }
            )
            || frame.retained.records.len() != 1 + root_record.nested
            || root_record.context.composition_surface.is_some()
        {
            return;
        }
        let invalidator_updates = {
            let invalidator = self.invalidator.inner.borrow();
            if invalidator.dirty || !invalidator.dirty_views.is_empty() {
                return;
            }
            invalidator.update_count
        };
        let notified_until = cx.entities.access_log.update_generation();
        if frame.retained.records.iter().any(|record| {
            if record.cached {
                cx.notified_dependencies_changed(&record.dependencies, notified_until)
            } else {
                cx.dependencies_changed(&record.dependencies, false)
            }
        }) {
            return;
        }
        let mut cached_entities = SmallVec::new();
        for record in &frame.retained.records {
            if record.cached
                && let Some(entity) = crate::fast::splice::view_entity(&record.id)
            {
                cached_entities.push(entity);
            }
        }
        self.clean_frame = Some(CleanFrameSnapshot {
            root_entity,
            change_count: crate::fast::dependencies::change_count(cx),
            invalidator_updates,
            layout_changes: self.layout_changes(),
            viewport_size: self.viewport_size,
            scale_factor_bits: self.scale_factor.to_bits(),
            rem_size_bits: self.rem_size.0.to_bits(),
            appearance: self.appearance,
            window_active: self.active.get(),
            focus: self.focus,
            focus_generation: self.focus_generation,
            mouse_position: self.mouse_position,
            pointer_exited: self.pointer_exited,
            pointer_exits: self.pointer_exits,
            captured_hitbox: self.captured_hitbox,
            last_input_modality: self.last_input_modality,
            modifiers: self.modifiers,
            capslock: self.capslock,
            client_corner_radii: self.client_corner_radii,
            client_inset: self.client_inset,
            font_generation: self.text_system.layout_index().font_generation,
            force_render_epoch: self.force_render_epoch,
            icon_generation: self.icon_generation,
            pending_asset_loads: self.pending_asset_loads,
            text_rendering_mode: self.text_rendering_mode.get(),
            hover_frozen: crate::fast::layers::hover_freeze::frozen(self),
            surfaces_placed: crate::fast::composition::surfaces_placed(self),
            retained_node_count,
            cached_entities,
        });
    }

    fn try_reuse_clean_frame(&mut self, cx: &mut App) -> bool {
        let Some(snap) = self.clean_frame.as_ref() else {
            return false;
        };
        if self.removed
            || self.refreshing
            || !self.retained_state.view_retention
            || self.is_view_caching_disabled()
            || cx.has_active_drag()
            || self.prompt.is_some()
            || self.tooltip_bounds.is_some()
            || self.requested_autoscroll.is_some()
            || !self.foreign_window_shades.is_empty()
            || !self.native_views.is_empty()
            || !self.dirty_views.is_empty()
            || !self.retained_state.dirty_subtrees.is_empty()
            || !self.retained_state.subtrees_dirty_next_frame.is_empty()
            || !self.rem_size_override_stack.is_empty()
            || self.fast_layers.texture_dependencies.is_some()
            || self.scene_animation_interval.get().is_some()
            || self.root.as_ref().map(|r| r.entity_id()) != Some(snap.root_entity)
            || self.viewport_size != snap.viewport_size
            || self.scale_factor.to_bits() != snap.scale_factor_bits
            || self.rem_size.0.to_bits() != snap.rem_size_bits
            || self.appearance != snap.appearance
            || self.active.get() != snap.window_active
            || self.focus != snap.focus
            || self.focus_generation != snap.focus_generation
            || self.mouse_position != snap.mouse_position
            || self.pointer_exited != snap.pointer_exited
            || self.pointer_exits != snap.pointer_exits
            || self.captured_hitbox != snap.captured_hitbox
            || self.last_input_modality != snap.last_input_modality
            || self.modifiers != snap.modifiers
            || self.capslock != snap.capslock
            || self.client_corner_radii != snap.client_corner_radii
            || self.client_inset != snap.client_inset
            || self.icon_generation != snap.icon_generation
            || self.force_render_epoch != snap.force_render_epoch
            || self.pending_asset_loads != snap.pending_asset_loads
            || self.text_rendering_mode.get() != snap.text_rendering_mode
            || self.text_system.layout_index().font_generation != snap.font_generation
            || crate::fast::dependencies::change_count(cx) != snap.change_count
            || self.layout_changes() != snap.layout_changes
            || crate::fast::layers::hover_freeze::frozen(self) != snap.hover_frozen
            || crate::fast::composition::surfaces_placed(self) != snap.surfaces_placed
            || !self.next_frame_callbacks.borrow().is_empty()
        {
            return false;
        }
        #[cfg(any(feature = "inspector", debug_assertions))]
        if self.inspector.is_some() {
            return false;
        }
        #[cfg(feature = "profiler")]
        if !matches!(
            self.debug_frame_overlay.mode(),
            DebugFrameOverlayMode::Hidden
        ) {
            return false;
        }
        #[cfg(any(test, feature = "test-support"))]
        if self.fast_layers.forced_decision.is_some() {
            return false;
        }
        {
            let invalidator = self.invalidator.inner.borrow();
            if invalidator.dirty
                || !invalidator.dirty_views.is_empty()
                || invalidator.update_count != snap.invalidator_updates
            {
                return false;
            }
        }
        self.a11y.sync_active_flag();
        if self.a11y.is_active() || crate::fast::a11y::stale(&self.a11y) {
            return false;
        }
        self.fast_layers.scrolls.take_offsets_set();
        if !self.fast_layers.scrolls.scrolled.is_empty()
            || !self.fast_layers.scrolls.scroll_notifies.is_empty()
            || !self.fast_layers.scrolls.anchored.is_empty()
        {
            return false;
        }
        let Some(root_record) = self.rendered_frame.retained.records.first() else {
            return false;
        };
        if root_record
            .dependencies
            .states
            .iter()
            .any(|(version, read_at)| version.get() != *read_at)
            || crate::fast::layers::invalidate::offset_read_changed(self, &root_record.dependencies)
            || !self.hovers_unchanged(&root_record.hover_dependencies)
        {
            return false;
        }
        crate::fast::composition::begin_overlay_prepaint(self);
        let composition_enabled = crate::fast::composition::input_surface(self).is_some();
        crate::fast::composition::begin_base(self);
        self.next_frame.fast_composition_starts.clear();
        self.next_frame.fast_composition_input.clear();
        if composition_enabled {
            return false;
        }
        if let Some(input_handler) = self.platform_window.take_input_handler() {
            crate::fast::retained::note_restored_input_handler(self, &input_handler);
            self.rendered_frame.input_handlers.push(Some(input_handler));
            self.clean_frame = None;
            return false;
        }

        self.rendered_frame.retained.reused_any = true;
        if let Some(snap) = self.clean_frame.as_ref()
            && !snap.cached_entities.is_empty()
            && self.view_cache_hits.len() < snap.cached_entities.len()
        {
            for &entity in &snap.cached_entities {
                self.view_cache_hits.insert(entity);
            }
        }
        if cx.windows.len() > 1 {
            let window_id = self.handle.id;
            for &entity in self.rendered_frame.retained.records[0]
                .dependencies
                .entities
                .iter()
            {
                cx.current_window_by_entity.insert(entity, window_id);
            }
        }
        let retained_node_count = self.clean_frame.as_ref().unwrap().retained_node_count;
        if let Some(engine) = self.layout_engine.as_mut() {
            engine.retention.stats.frames += 1;
            engine.retention.stats.views_reused += 1;
            engine.retention.stats.nodes_reused += retained_node_count;
        }
        let layers_before = self.fast_layers.layers.len();
        if layers_before != 0 {
            let frame = self.fast_layers.frame;
            for layer in self.fast_layers.layers.values_mut() {
                if layer.rows.list
                    && layer.record.is_some()
                    && layer.input.ranges_frame == frame.checked_sub(1)
                {
                    layer.input.ranges_frame = Some(frame);
                }
            }
        }
        crate::fast::layers::finish_frame(self);
        if self.fast_layers.layers.len() != layers_before {
            self.fast_layers.direct.clear();
            self.clean_frame = None;
        }
        cx.sweep_unused_images(Some(self));
        crate::fast::layers::hover_freeze::release_unhovered(self, cx);
        true
    }

    fn finish_draw(
        &mut self,
        _cx: &App,
        draw_start: Option<Instant>,
        #[cfg(feature = "profiler")] frame_dirty: FrameDirtyAccumulator,
    ) {
        self.needs_present.set(true);
        self.owes_present = true;
        self.presentation_retry = None;

        #[cfg(feature = "profiler")]
        {
            self.window_profiler
                .set_refresh_interval(self.refresh_interval(_cx));
            let draw_duration = self
                .window_profiler
                .end_draw(frame_dirty.dirty_at, frame_dirty.invalidations);
            self.debug_frame_overlay.record_frame(draw_duration);
        }

        if let Some(draw_start) = draw_start {
            let (layout_start, phases) = self
                .draw_phases
                .take()
                .unwrap_or((draw_start, DrawPhases::default()));
            self.unpresented_frame = Some(DrawnFrame {
                origin: None,
                started_at: draw_start,
                draw_start,
                layout_start,
                phases,
                draw_end: Instant::now(),
            });
        }
    }

    fn record_entities_accessed(&mut self, cx: &mut App) {
        let entities = cx.entities.take_accessed();
        let handle = self.handle;
        cx.record_entities_accessed(
            handle,
            // Try moving window invalidator into the Window
            self.invalidator.clone(),
            &entities,
        );
        cx.entities.restore_accessed(entities);
    }

    fn invalidate_entities(&mut self) {
        let mut views = self.invalidator.take_views();
        crate::fast::retained::RetainedState::note_notified(&mut self.retained_state, &views);
        for entity in views.drain() {
            self.mark_view_dirty(entity);
        }
        self.invalidator.replace_views(views);
    }

    #[profiling::function]
    fn present(&mut self) -> bool {
        #[cfg(feature = "profiler")]
        let _foreground_turn = profiler::journal::foreground_turn();
        #[cfg(feature = "profiler")]
        let present_start = Instant::now();
        if self.platform_window.routes_native_view_input() {
            self.platform_window
                .set_native_view_input(&self.native_view_input_steps());
        }
        let submitted = crate::fast::composition::present(self);
        if submitted {
            self.note_submitted();
        }
        #[cfg(feature = "profiler")]
        self.window_profiler.record_present(
            present_start,
            Instant::now(),
            self.active.get(),
            !self.next_frame_callbacks.borrow().is_empty()
                || self.scene_animation_interval.get().is_some(),
            self.scene_animation_interval.get().is_some(),
        );
        self.needs_present.set(
            (!submitted && self.platform_window.awaits_presentation())
                || (submitted && self.platform_window.presented_stale_format()),
        );
        profiling::finish_frame!();
        submitted
    }

    /// Presents a new window's first drawn frame while it opens, if the
    /// platform can, so the window doesn't wait for its first frame request.
    /// Frame observers hear about it once the current update completes, after
    /// the caller has the window's handle.
    pub(crate) fn present_first_frame(&mut self, cx: &mut App) {
        if !self.needs_present.get() {
            return;
        }
        let started_at = Instant::now();
        let submitted = self
            .platform_window
            .draw_first_frame(&self.rendered_frame.scene);
        self.finish_first_presentation(submitted, started_at..Instant::now(), cx);
    }

    fn finish_first_presentation(
        &mut self,
        submitted: bool,
        attempt: Range<Instant>,
        cx: &mut App,
    ) {
        if !submitted {
            self.report_frame_attempt(false, None, attempt, None, cx);
            return;
        }
        self.needs_present.set(false);
        self.note_submitted();
        self.defer(cx, move |window, cx| {
            window.report_frame_attempt(true, None, attempt, None, cx);
        });
    }

    /// Presents the most recently drawn frame if it hasn't been presented yet.
    #[cfg(all(test, feature = "profiler"))]
    pub fn present_if_needed(&mut self) {
        if self.needs_present.get() {
            self.present();
        }
    }

    /// Returns a snapshot of the current input-latency histograms.
    #[cfg(feature = "profiler")]
    pub fn input_latency_snapshot(&self) -> profiler::InputLatencySnapshot {
        self.window_profiler.input_latency_snapshot()
    }

    /// Returns a snapshot of the current frame-duration histograms.
    #[cfg(feature = "profiler")]
    pub fn frame_duration_snapshot(&self) -> profiler::FrameDurationSnapshot {
        self.window_profiler.frame_duration_snapshot()
    }

    /// Returns the current mode of the debug frame overlay.
    #[cfg(feature = "profiler")]
    pub fn debug_frame_overlay_mode(&self) -> DebugFrameOverlayMode {
        self.debug_frame_overlay.mode()
    }

    /// Sets the mode of the debug frame overlay and schedules a redraw.
    #[cfg(feature = "profiler")]
    pub fn set_debug_frame_overlay_mode(&mut self, mode: DebugFrameOverlayMode) {
        self.debug_frame_overlay.set_mode(mode);
        self.refresh();
    }

    /// Advances the debug frame overlay through its hidden, frame-time-only,
    /// and detailed modes.
    #[cfg(feature = "profiler")]
    pub fn cycle_debug_frame_overlay_mode(&mut self) {
        self.set_debug_frame_overlay_mode(self.debug_frame_overlay.mode().next());
    }

    /// Clears the debug frame overlay's frame-time statistics, except for the
    /// total frame count, and schedules a redraw.
    #[cfg(feature = "profiler")]
    pub fn reset_debug_frame_overlay_stats(&mut self) {
        self.debug_frame_overlay.reset_stats();
        self.refresh();
    }

    fn draw_roots(&mut self, cx: &mut App) {
        crate::fast::retained::begin_frame(self, cx);
        self.invalidator.set_phase(DrawPhase::Prepaint);
        self.tooltip_bounds.take();
        self.next_frame.viewport_size = self.viewport_size;

        self.a11y.sync_active_flag();
        if self.a11y.is_active() {
            let scale = self.scale_factor();
            self.a11y.begin_frame(accesskit::Rect {
                x0: 0.0,
                y0: 0.0,
                x1: (self.viewport_size.width.0 * scale) as f64,
                y1: (self.viewport_size.height.0 * scale) as f64,
            });
        }

        let _inspector_width: Pixels = rems(30.0).to_pixels(self.current_rem_size());
        let root_size = {
            #[cfg(any(feature = "inspector", debug_assertions))]
            {
                if self.inspector.is_some() {
                    let mut size = self.viewport_size;
                    size.width = (size.width - _inspector_width).max(px(0.0));
                    size
                } else {
                    self.viewport_size
                }
            }
            #[cfg(not(any(feature = "inspector", debug_assertions)))]
            {
                self.viewport_size
            }
        };

        // Layout all root elements. Like the root element on the web, which
        // stretches to fill the viewport unless explicitly sized, window roots
        // fill the window when their size is `auto`.
        let scale_factor = self.scale_factor();
        let measures_frames = self.measures_frames();
        let request_layout_start = measures_frames.then(Instant::now);
        let mut root_element = self.root.as_ref().unwrap().clone().into_any_element();
        let root_layout_id = root_element.request_layout(self, cx);
        crate::fast::stats::FramePhaseTimes::end_build(&mut self.fast_layout.phase_times);
        let prepaint_start = measures_frames.then(Instant::now);
        self.layout_engine
            .as_mut()
            .unwrap()
            .stretch_auto_size_to_fill(root_layout_id, root_size, scale_factor);
        crate::fast::composition::begin_base_prepaint(self);
        root_element.prepaint_as_root(Point::default(), root_size.into(), self, cx);

        #[cfg(any(feature = "inspector", debug_assertions))]
        let inspector_element = self.prepaint_inspector(_inspector_width, cx);

        crate::fast::composition::begin_overlay_prepaint(self);
        self.prepaint_deferred_draws(cx);

        let mut prompt_element = None;
        let mut active_drag_element = None;
        let mut tooltip_element = None;
        if let Some(prompt) = self.prompt.take() {
            let mut element = prompt.view.any_view().into_any_element();
            let prompt_layout_id = element.request_layout(self, cx);
            self.layout_engine
                .as_mut()
                .unwrap()
                .stretch_auto_size_to_fill(prompt_layout_id, root_size, scale_factor);
            element.prepaint_as_root(Point::default(), root_size.into(), self, cx);
            prompt_element = Some(element);
            self.prompt = Some(prompt);
        } else if let Some(active_drag) = cx.active_drag.take() {
            let mut element = active_drag.view.clone().into_any_element();
            let offset = self.mouse_position() - active_drag.cursor_offset;
            let preview_hitboxes_start = self.next_frame.hitboxes.len();
            element.prepaint_as_root(offset, AvailableSpace::min_size(), self, cx);
            self.next_frame.drag_preview_hitboxes =
                preview_hitboxes_start..self.next_frame.hitboxes.len();
            active_drag_element = Some(element);
            cx.active_drag = Some(active_drag);
        } else {
            tooltip_element = self.prepaint_tooltip(cx);
        }

        crate::fast::stats::FramePhaseTimes::end_prepaint(&mut self.fast_layout.phase_times);
        crate::fast::composition::finish_input(self);
        self.mouse_hit_test = self.pointer_hit_test(&self.next_frame);

        // Now actually paint the elements.
        let paint_start = measures_frames.then(Instant::now);
        self.invalidator.set_phase(DrawPhase::Paint);
        crate::fast::composition::begin_base(self);
        root_element.paint(self, cx);

        #[cfg(any(feature = "inspector", debug_assertions))]
        self.paint_inspector(inspector_element, cx);

        crate::fast::composition::begin_overlay(self);
        self.paint_deferred_draws(cx);

        if let Some(mut prompt_element) = prompt_element {
            prompt_element.paint(self, cx);
        } else if let Some(mut drag_element) = active_drag_element {
            drag_element.paint(self, cx);
        } else if let Some(mut prepared) = tooltip_element {
            if self
                .next_frame
                .tooltip_requests
                .get(prepared.request_index)
                .is_some_and(Option::is_some)
            {
                prepared.element.paint(self, cx);
            } else {
                self.discard_prepainted(prepared.prepaint);
                self.tooltip_bounds = None;
            }
        }

        #[cfg(any(feature = "inspector", debug_assertions))]
        self.paint_inspector_hitbox(cx);
        crate::fast::stats::FramePhaseTimes::end_paint(&mut self.fast_layout.phase_times);

        if let (Some(request_layout_start), Some(prepaint_start), Some(paint_start)) =
            (request_layout_start, prepaint_start, paint_start)
        {
            let phases = DrawPhases {
                request_layout: prepaint_start.duration_since(request_layout_start),
                prepaint: paint_start.duration_since(prepaint_start),
                paint: Instant::now().duration_since(paint_start),
            };
            #[cfg(feature = "profiler")]
            self.window_profiler.record_draw_phases(phases);
            self.draw_phases = Some((request_layout_start, phases));
        }

        // a11y may have been activated/deactivated halfway through the frame
        let a11y_active_start_of_frame = self.a11y.is_active();
        self.a11y.sync_active_flag();
        let a11y_active_end_of_frame = self.a11y.is_active();

        let should_send_a11y_update = a11y_active_start_of_frame && a11y_active_end_of_frame;

        if a11y_active_start_of_frame {
            // Harvest frame metadata for the debug dump while the live window
            // and frame are still in scope.
            let frame_info = crate::window::a11y::debug::FrameDebugInfo {
                viewport_size: self.viewport_size,
                scale_factor: self.scale_factor,
            };
            // clear the builder state regardless
            let tree_update = self.a11y.end_frame(frame_info);

            if should_send_a11y_update {
                log::debug!(
                    "Sending a11y tree update: {} nodes",
                    tree_update.nodes.len()
                );
                self.platform_window.a11y_tree_update(tree_update);
            }
        }
    }

    fn prepaint_tooltip(&mut self, cx: &mut App) -> Option<PreparedTooltip> {
        // Use indexing instead of iteration to avoid borrowing self for the duration of the loop.
        for tooltip_request_index in (0..self.next_frame.tooltip_requests.len()).rev() {
            let Some(Some(tooltip_request)) = self
                .next_frame
                .tooltip_requests
                .get(tooltip_request_index)
                .cloned()
            else {
                log::error!("Unexpectedly absent TooltipRequest");
                continue;
            };
            let mut element = tooltip_request.tooltip.view.clone().into_any_element();
            let mouse_position = tooltip_request.tooltip.mouse_position;
            let tooltip_size = element.layout_as_root(AvailableSpace::min_size(), self, cx);

            let mut tooltip_bounds =
                Bounds::new(mouse_position + point(px(1.), px(1.)), tooltip_size);
            let window_bounds = Bounds {
                origin: Point::default(),
                size: self.viewport_size(),
            };

            if tooltip_bounds.right() > window_bounds.right() {
                let new_x = mouse_position.x - tooltip_bounds.size.width - px(1.);
                if new_x >= Pixels::ZERO {
                    tooltip_bounds.origin.x = new_x;
                } else {
                    tooltip_bounds.origin.x = cmp::max(
                        Pixels::ZERO,
                        tooltip_bounds.origin.x - tooltip_bounds.right() - window_bounds.right(),
                    );
                }
            }

            if tooltip_bounds.bottom() > window_bounds.bottom() {
                let new_y = mouse_position.y - tooltip_bounds.size.height - px(1.);
                if new_y >= Pixels::ZERO {
                    tooltip_bounds.origin.y = new_y;
                } else {
                    tooltip_bounds.origin.y = cmp::max(
                        Pixels::ZERO,
                        tooltip_bounds.origin.y - tooltip_bounds.bottom() - window_bounds.bottom(),
                    );
                }
            }

            // It's possible for an element to have an active tooltip while not being painted (e.g.
            // via the `visible_on_hover` method). Since mouse listeners are not active in this
            // case, instead update the tooltip's visibility here.
            let is_visible =
                (tooltip_request.tooltip.check_visible_and_update)(tooltip_bounds, self, cx);
            if !is_visible {
                continue;
            }

            let start = self.prepaint_index();
            let a11y_start = self.a11y.finished_node_count();
            self.with_absolute_element_offset(tooltip_bounds.origin, |window| {
                element.prepaint(window, cx)
            });
            let end = self.prepaint_index();
            let a11y_ids = self.a11y.finished_ids_since(a11y_start);

            self.tooltip_bounds = Some(TooltipBounds {
                id: tooltip_request.id,
                bounds: tooltip_bounds,
            });
            return Some(PreparedTooltip {
                request_index: tooltip_request_index,
                prepaint: CaughtPrepaint {
                    token: CaughtPrepaintToken(usize::MAX),
                    range: start..end,
                    a11y_ids,
                },
                element,
            });
        }
        None
    }

    fn prepaint_deferred_draws(&mut self, cx: &mut App) {
        assert_eq!(self.element_id_stack.len(), 0);

        // Process deferred draws in multiple rounds to support nesting.
        // Each round processes all current deferred draws, which may push new ones.
        //
        // The draws are processed in place rather than being moved out of
        // `next_frame.deferred_draws`: `prepaint_index` snapshots that vector's
        // length, so any prepaint range recorded during a round (view caches,
        // nested deferred draws) must index the same vector `reuse_prepaint`
        // slices on the next frame. Moving the draws out and re-appending them
        // shifts the indices of nested draws, causing reused subtrees to graft
        // the wrong deferred draws and panic in the dispatch tree.
        let mut round_start = 0;
        let mut depth = 0;
        loop {
            let round_end = self.next_frame.deferred_draws.len();
            if round_start == round_end {
                break;
            }
            if depth >= 10 {
                let all_guarded = (round_start..round_end)
                    .all(|ix| self.next_frame.deferred_draws[ix].guard.is_some());
                if all_guarded {
                    for ix in round_start..round_end {
                        let deferred_draw = &mut self.next_frame.deferred_draws[ix];
                        if let Some(flag) = deferred_draw.guard.as_ref() {
                            flag.set(true);
                        }
                        deferred_draw.element = None;
                        deferred_draw.a11y_ids.clear();
                        deferred_draw.caught_token = None;
                        deferred_draw.paint_hook = None;
                    }
                    break;
                }
                assert!(depth < 10, "Exceeded maximum (10) deferred depth");
            }
            depth += 1;
            self.active_deferred_depth = depth;

            // Sort this round by priority.
            let mut traversal_order = (round_start..round_end).collect::<SmallVec<[usize; 8]>>();
            traversal_order.sort_by_key(|ix| self.next_frame.deferred_draws[*ix].priority);

            for deferred_draw_ix in traversal_order {
                let (element, parent_node, current_view, rem_size, absolute_offset, prepaint_range) = {
                    let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                    self.element_id_stack
                        .clone_from(&deferred_draw.element_id_stack);
                    self.text_style_stack
                        .clone_from(&deferred_draw.text_style_stack);
                    (
                        deferred_draw.element.take(),
                        deferred_draw.parent_node,
                        deferred_draw.current_view,
                        deferred_draw.rem_size,
                        deferred_draw.absolute_offset,
                        deferred_draw.prepaint_range.clone(),
                    )
                };
                self.next_frame.dispatch_tree.set_active_node(parent_node);
                let hitbox_owner = self
                    .hitbox_owners
                    .push(self.next_frame.deferred_draws[deferred_draw_ix].hitbox_parent);

                let prepaint_start = self.prepaint_index();
                let a11y_start = self.a11y.finished_node_count();
                let guard = self.next_frame.deferred_draws[deferred_draw_ix]
                    .guard
                    .clone();
                let paint_hook = self.next_frame.deferred_draws[deferred_draw_ix]
                    .paint_hook
                    .clone();
                let records = crate::fast::retained::DeferredRecording::start(self);
                if guard.as_ref().is_some_and(|flag| flag.get()) {
                    let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                    deferred_draw.element = None;
                    deferred_draw.a11y_ids.clear();
                    deferred_draw.caught_token = None;
                    deferred_draw.paint_hook = None;
                    deferred_draw.retained_records = Default::default();
                } else if let Some(mut element) = element {
                    let content_mask =
                        self.next_frame.deferred_draws[deferred_draw_ix].content_mask;
                    let paint_transform =
                        self.next_frame.deferred_draws[deferred_draw_ix].paint_transform;
                    let recording =
                        crate::fast::retained::begin_deferred_prepaint(self, deferred_draw_ix, cx);
                    let previous_hooks = self.deferred_paint_stack.len();
                    if let Some(hook) = paint_hook {
                        self.deferred_paint_stack.push(hook);
                    }
                    let mut run_prepaint = |window: &mut Window, cx: &mut App| {
                        let rems_outside = crate::geometry::take_rems_read();
                        let ((), accessed_entities) = cx.detect_accessed_entities(|cx| {
                            window.with_rendered_view(current_view, |window| {
                                window.with_rem_size(Some(rem_size), |window| {
                                    window.with_absolute_element_offset(
                                        absolute_offset,
                                        |window| {
                                            window.with_paint_transform(
                                                paint_transform,
                                                |window| {
                                                    window.with_content_mask(
                                                        content_mask,
                                                        |window| {
                                                            element.prepaint(window, cx);
                                                        },
                                                    );
                                                },
                                            );
                                        },
                                    );
                                });
                            });
                        });
                        let rem_dependent = crate::geometry::take_rems_read();
                        crate::geometry::restore_rems_read(rems_outside);
                        (accessed_entities, rem_dependent)
                    };
                    let outcome = match guard {
                        Some(flag) => {
                            let previous_priority = self.active_deferred_priority;
                            let draw_priority =
                                self.next_frame.deferred_draws[deferred_draw_ix].priority;
                            self.active_deferred_priority = Some(
                                previous_priority
                                    .map_or(draw_priority, |prev| prev.max(draw_priority)),
                            );
                            let outcome = self.catch_prepaint_guarded(Some(flag), cx, run_prepaint);
                            self.active_deferred_priority = previous_priority;
                            outcome
                        }
                        None => Some((run_prepaint(self, cx), None)),
                    };
                    self.deferred_paint_stack.truncate(previous_hooks);
                    if let Some(((accessed_entities, rem_dependent), token)) = outcome {
                        crate::fast::retained::note_deferred_rems(
                            self,
                            deferred_draw_ix,
                            rem_dependent,
                        );
                        crate::fast::retained::finish_deferred(self, recording, cx);
                        let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                        deferred_draw.accessed_entities = accessed_entities;
                        deferred_draw.element = Some(element);
                        deferred_draw.rem_dependent = rem_dependent;
                        deferred_draw.a11y_ids = self.a11y.finished_ids_since(a11y_start);
                        deferred_draw.caught_token = token;
                    } else {
                        crate::fast::retained::finish_deferred(self, recording, cx);
                        let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                        deferred_draw.element = None;
                        deferred_draw.a11y_ids.clear();
                        deferred_draw.caught_token = None;
                        deferred_draw.paint_hook = None;
                        deferred_draw.retained_records = Default::default();
                    }
                } else {
                    cx.entities.extend_accessed(
                        self.next_frame.deferred_draws[deferred_draw_ix]
                            .accessed_entities
                            .iter()
                            .copied(),
                    );
                    crate::geometry::restore_rems_read(
                        self.next_frame.deferred_draws[deferred_draw_ix].rem_dependent,
                    );
                    let previous_priority = self.active_deferred_priority;
                    let previous_guards = self.guard_stack.len();
                    let previous_hooks = self.deferred_paint_stack.len();
                    if let Some(flag) = guard {
                        let draw_priority =
                            self.next_frame.deferred_draws[deferred_draw_ix].priority;
                        self.guard_stack.push(flag);
                        self.active_deferred_priority = Some(
                            previous_priority.map_or(draw_priority, |prev| prev.max(draw_priority)),
                        );
                    }
                    if let Some(hook) = paint_hook {
                        self.deferred_paint_stack.push(hook);
                    }
                    self.reuse_prepaint(prepaint_range);
                    self.active_deferred_priority = previous_priority;
                    self.guard_stack.truncate(previous_guards);
                    self.deferred_paint_stack.truncate(previous_hooks);
                }
                crate::fast::retained::end_deferred_records(records, self, deferred_draw_ix, cx);
                drop(hitbox_owner);
                let prepaint_end = self.prepaint_index();
                self.next_frame.deferred_draws[deferred_draw_ix].prepaint_range =
                    prepaint_start..prepaint_end;
            }

            self.element_id_stack.clear();
            self.text_style_stack.clear();
            round_start = round_end;
        }
        self.active_deferred_depth = 0;
    }

    fn paint_deferred_draws(&mut self, cx: &mut App) {
        assert_eq!(self.element_id_stack.len(), 0);

        // Paint all deferred draws in priority order.
        // Since prepaint has already processed nested deferreds, we just paint them all.
        if self.next_frame.deferred_draws.len() == 0 {
            return;
        }

        let traversal_order = self.deferred_draw_traversal_order();
        for deferred_draw_ix in traversal_order {
            let (parent_node, content_mask, paint_transform, guard, paint_hook) = {
                let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                self.element_id_stack
                    .clone_from(&deferred_draw.element_id_stack);
                (
                    deferred_draw.parent_node,
                    deferred_draw.content_mask,
                    deferred_draw.paint_transform,
                    deferred_draw.guard.clone(),
                    deferred_draw.paint_hook.clone(),
                )
            };
            self.next_frame.dispatch_tree.set_active_node(parent_node);

            let paint_start = self.paint_index();
            let painted_start = self.painted_count();
            if guard.as_ref().is_some_and(|flag| flag.get()) {
                let (a11y_ids, token) = {
                    let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                    deferred_draw.element = None;
                    deferred_draw.paint_range = PaintIndex::default()..PaintIndex::default();
                    deferred_draw.paint_hook = None;
                    deferred_draw.retained_records = Default::default();
                    (
                        mem::take(&mut deferred_draw.a11y_ids),
                        deferred_draw.caught_token.take(),
                    )
                };
                self.a11y.discard_finished_ids(&a11y_ids);
                if let Some(token) = token
                    && let Some(caught) = self.take_caught_prepaint(token)
                {
                    let _ = self.discard_prepainted(caught);
                }
                continue;
            }
            let (
                element,
                current_view,
                rem_size,
                token,
                paint_range,
                enclosing_retained,
                fast_beyond_window,
            ) = {
                let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                (
                    deferred_draw.element.take(),
                    deferred_draw.current_view,
                    deferred_draw.rem_size,
                    deferred_draw.caught_token.take(),
                    deferred_draw.paint_range.clone(),
                    deferred_draw.enclosing_retained.clone(),
                    deferred_draw.fast_beyond_window,
                )
            };
            if let Some(mut element) = element {
                crate::fast::beyond_window::begin_paint(self, fast_beyond_window);
                let recording =
                    crate::fast::retained::begin_deferred_paint(self, &enclosing_retained, cx);
                let mut run_paint = |window: &mut Window, cx: &mut App| {
                    let rems_outside = crate::geometry::take_rems_read();
                    let ((), accessed_entities) = cx.detect_accessed_entities(|cx| {
                        window.with_rendered_view(current_view, |window| {
                            window.with_paint_transform(paint_transform, |window| {
                                window.with_content_mask(content_mask, |window| {
                                    window.with_rem_size(Some(rem_size), |window| {
                                        element.paint(window, cx);
                                    });
                                })
                            })
                        })
                    });
                    let rem_dependent = crate::geometry::take_rems_read();
                    crate::geometry::restore_rems_read(rems_outside);
                    (rem_dependent, accessed_entities)
                };
                let painted = match &guard {
                    Some(_) => self.catch_paint(token, cx, run_paint),
                    None => Some(run_paint(self, cx)),
                };
                let Some((rem_dependent, accessed_entities)) = painted else {
                    crate::fast::retained::finish_deferred(self, recording, cx);
                    if let Some(flag) = &guard {
                        flag.set(true);
                    }
                    let a11y_ids = {
                        let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                        deferred_draw.paint_range = PaintIndex::default()..PaintIndex::default();
                        deferred_draw.retained_records = Default::default();
                        mem::take(&mut deferred_draw.a11y_ids)
                    };
                    self.a11y.discard_finished_ids(&a11y_ids);
                    continue;
                };
                crate::fast::retained::note_enclosing_rems(
                    self,
                    &enclosing_retained,
                    rem_dependent,
                );
                crate::fast::retained::finish_deferred(self, recording, cx);
                let deferred_draw = &mut self.next_frame.deferred_draws[deferred_draw_ix];
                deferred_draw.rem_dependent |= rem_dependent;
                deferred_draw.accessed_entities.extend(accessed_entities);
                deferred_draw.element = Some(element);
            } else {
                self.reuse_paint(paint_range);
                crate::fast::retained::reuse_deferred_paint(self, deferred_draw_ix, &paint_start);
            }
            let paint_end = self.paint_index();
            self.next_frame.deferred_draws[deferred_draw_ix].paint_range = paint_start..paint_end;
            if let Some(hook) = paint_hook {
                hook(self, painted_start);
            }
        }
        self.element_id_stack.clear();
    }

    fn deferred_draw_traversal_order(&mut self) -> SmallVec<[usize; 8]> {
        let deferred_count = self.next_frame.deferred_draws.len();
        let mut sorted_indices = (0..deferred_count).collect::<SmallVec<[_; 8]>>();
        sorted_indices.sort_by_key(|ix| self.next_frame.deferred_draws[*ix].priority);
        sorted_indices
    }

    pub(crate) fn prepaint_index(&self) -> PrepaintStateIndex {
        PrepaintStateIndex {
            hitboxes_index: self.next_frame.hitboxes.len(),
            tooltips_index: self.next_frame.tooltip_requests.len(),
            deferred_draws_index: self.next_frame.deferred_draws.len(),
            dispatch_tree_index: self.next_frame.dispatch_tree.len(),
            accessed_element_states_index: self.next_frame.accessed_element_states.len(),
            line_layout_index: self.text_system.layout_index(),
            fast_a11y_index: crate::fast::a11y::ops_index(self),
        }
    }

    pub(crate) fn reuse_prepaint(&mut self, range: Range<PrepaintStateIndex>) {
        crate::fast::a11y::reuse_prepaint(self, &range);
        crate::fast::beyond_window::bands::reuse_prepaint(self, &range);
        let reused_hitboxes =
            &self.rendered_frame.hitboxes[range.start.hitboxes_index..range.end.hitboxes_index];
        let hitbox_parent = self.hitbox_parent();
        let reused_ids = &mut self.reused_hitbox_ids;
        reused_ids.clear();
        reused_ids.extend(reused_hitboxes.iter().map(|hitbox| hitbox.id));
        let reparent = |parent: Option<HitboxId>| {
            parent
                .filter(|parent| reused_ids.contains(parent))
                .or(hitbox_parent)
        };
        self.next_frame
            .hitboxes
            .extend(reused_hitboxes.iter().map(|hitbox| Hitbox {
                parent: reparent(hitbox.parent),
                ..hitbox.clone()
            }));
        self.next_frame.tooltip_requests.extend(
            self.rendered_frame.tooltip_requests
                [range.start.tooltips_index..range.end.tooltips_index]
                .iter_mut()
                .map(|request| request.take()),
        );
        self.next_frame.accessed_element_states.extend(
            self.rendered_frame.accessed_element_states[range.start.accessed_element_states_index
                ..range.end.accessed_element_states_index]
                .iter()
                .map(|(id, type_id)| (id.clone(), *type_id)),
        );
        self.text_system
            .reuse_layouts(range.start.line_layout_index..range.end.line_layout_index);

        let reused_subtree = self.next_frame.dispatch_tree.reuse_subtree(
            range.start.dispatch_tree_index..range.end.dispatch_tree_index,
            &mut self.rendered_frame.dispatch_tree,
            self.focus,
        );

        if reused_subtree.contains_focus() {
            self.next_frame.focus = self.focus;
        }

        self.next_frame.deferred_draws.extend(
            self.rendered_frame.deferred_draws
                [range.start.deferred_draws_index..range.end.deferred_draws_index]
                .iter()
                .map(|deferred_draw| DeferredDraw {
                    current_view: deferred_draw.current_view,
                    parent_node: reused_subtree.refresh_node_id(deferred_draw.parent_node),
                    element_id_stack: deferred_draw.element_id_stack.clone(),
                    text_style_stack: deferred_draw.text_style_stack.clone(),
                    content_mask: deferred_draw.content_mask,
                    rem_size: deferred_draw.rem_size,
                    priority: self
                        .active_deferred_priority
                        .map_or(deferred_draw.priority, |min| {
                            deferred_draw.priority.max(min)
                        }),
                    element: None,
                    absolute_offset: deferred_draw.absolute_offset,
                    paint_transform: deferred_draw.paint_transform,
                    hitbox_parent: reparent(deferred_draw.hitbox_parent),
                    prepaint_range: deferred_draw.prepaint_range.clone(),
                    paint_range: deferred_draw.paint_range.clone(),
                    accessed_entities: deferred_draw.accessed_entities.clone(),
                    rem_dependent: deferred_draw.rem_dependent,
                    enclosing_retained: crate::fast::retained::EnclosingRetained::default(),
                    retained_records: deferred_draw.retained_records.clone(),
                    fast_beyond_window: deferred_draw.fast_beyond_window,
                    a11y_ids: Vec::new(),
                    guard: self
                        .guard_stack
                        .last()
                        .cloned()
                        .or_else(|| deferred_draw.guard.clone()),
                    caught_token: None,
                    paint_hook: self
                        .deferred_paint_stack
                        .last()
                        .cloned()
                        .or_else(|| deferred_draw.paint_hook.clone()),
                }),
        );
    }

    #[allow(missing_docs)]
    pub fn catch_panic<R>(
        &mut self,
        cx: &mut App,
        f: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> Option<R> {
        let checkpoint = self.draw_checkpoint(cx);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self, cx))) {
            Ok(value) => Some(value),
            Err(_) => {
                self.roll_back_to(checkpoint, None, cx);
                None
            }
        }
    }

    #[allow(missing_docs)]
    pub fn catch_prepaint_guarded<R>(
        &mut self,
        guard: Option<Rc<std::cell::Cell<bool>>>,
        cx: &mut App,
        f: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> Option<(R, Option<CaughtPrepaintToken>)> {
        let checkpoint = self.draw_checkpoint(cx);
        if let Some(flag) = guard.clone() {
            self.guard_stack.push(flag);
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self, cx))) {
            Ok(value) => {
                self.guard_stack.truncate(checkpoint.guards);
                let token = self.note_caught_prepaint(&checkpoint);
                Some((value, token))
            }
            Err(_) => {
                if let Some(flag) = guard {
                    flag.set(true);
                }
                self.roll_back_to(checkpoint, None, cx);
                None
            }
        }
    }

    #[allow(missing_docs)]
    pub fn catch_paint<R>(
        &mut self,
        token: Option<CaughtPrepaintToken>,
        cx: &mut App,
        f: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> Option<R> {
        let checkpoint = self.draw_checkpoint(cx);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self, cx))) {
            Ok(value) => {
                if let Some(token) = token {
                    self.take_caught_prepaint(token);
                }
                Some(value)
            }
            Err(_) => {
                let _ = self.roll_back_to(checkpoint, token, cx);
                None
            }
        }
    }

    fn draw_checkpoint(&self, cx: &mut App) -> DrawCheckpoint {
        DrawCheckpoint {
            prepaint: self.prepaint_index(),
            paint: self.paint_index(),
            scene: self.next_frame.scene.mark(),
            dispatch: self.next_frame.dispatch_tree.mark(),
            a11y: self.a11y.mark(),
            a11y_finished: self.a11y.finished_node_count(),
            retained: crate::fast::retained::checkpoint(self),
            retained_subtrees: self.retained_state.subtree_stack.len(),
            retained_open_paints: self.retained_state.open_paints.len(),
            fast_layout: self.fast_layout.checkpoint(),
            hitbox_owners: self.hitbox_owners.snapshot(),
            caught_prepaints: self.next_frame.caught_prepaints.len(),
            guards: self.guard_stack.len(),
            deferred_paint_hooks: self.deferred_paint_stack.len(),
            active_deferred_priority: self.active_deferred_priority,
            active_deferred_depth: self.active_deferred_depth,
            focus: self.next_frame.focus,
            rem_sizes: self.rem_size_override_stack.len(),
            element_ids: self.element_id_stack.ids.len(),
            text_styles: self.text_style_stack.len(),
            rendered: self.rendered_entity_stack.len(),
            offsets: self.element_offset_stack.len(),
            opacity: self.element_opacity,
            masks: self.content_mask_stack.len(),
            image_caches: self.image_cache_stack.len(),
            refreshing: self.refreshing,
            view_cache_disabled: self.view_cache_disabled,
            access: cx.entities.access_depth(),
        }
    }

    fn note_caught_prepaint(&mut self, checkpoint: &DrawCheckpoint) -> Option<CaughtPrepaintToken> {
        let end = self.prepaint_index();
        let start = &checkpoint.prepaint;
        let a11y_ids = self.a11y.finished_ids_since(checkpoint.a11y_finished);
        let prepainted = end.hitboxes_index > start.hitboxes_index
            || end.tooltips_index > start.tooltips_index
            || end.deferred_draws_index > start.deferred_draws_index
            || end.dispatch_tree_index > start.dispatch_tree_index
            || !a11y_ids.is_empty();
        if !prepainted || self.invalidator.is_painting() {
            return None;
        }
        let token = CaughtPrepaintToken(self.next_frame.next_caught_prepaint);
        self.next_frame.next_caught_prepaint += 1;
        self.next_frame.caught_prepaints.push(CaughtPrepaint {
            token,
            range: start.clone()..end,
            a11y_ids,
        });
        Some(token)
    }

    fn take_caught_prepaint(&mut self, token: CaughtPrepaintToken) -> Option<CaughtPrepaint> {
        let at = self
            .next_frame
            .caught_prepaints
            .iter()
            .position(|caught| caught.token == token)?;
        Some(self.next_frame.caught_prepaints.swap_remove(at))
    }

    fn roll_back_to(
        &mut self,
        checkpoint: DrawCheckpoint,
        token: Option<CaughtPrepaintToken>,
        cx: &mut App,
    ) -> FxHashSet<usize> {
        let DrawCheckpoint {
            prepaint,
            paint,
            scene,
            dispatch,
            a11y,
            retained,
            retained_subtrees,
            retained_open_paints,
            fast_layout,
            hitbox_owners,
            caught_prepaints,
            guards,
            deferred_paint_hooks,
            active_deferred_priority,
            active_deferred_depth,
            focus,
            rem_sizes,
            element_ids,
            text_styles,
            rendered,
            offsets,
            opacity,
            masks,
            image_caches,
            refreshing,
            view_cache_disabled,
            access,
            ..
        } = checkpoint;
        self.rem_size_override_stack.truncate(rem_sizes);
        self.element_id_stack.ids.truncate(element_ids);
        self.element_id_stack.hashes.truncate(element_ids);
        self.text_style_stack.truncate(text_styles);
        self.rendered_entity_stack.truncate(rendered);
        self.element_offset_stack.truncate(offsets);
        self.element_opacity = opacity;
        self.content_mask_stack.truncate(masks);
        self.image_cache_stack.truncate(image_caches);
        self.guard_stack.truncate(guards);
        self.deferred_paint_stack.truncate(deferred_paint_hooks);
        self.active_deferred_priority = active_deferred_priority;
        self.active_deferred_depth = active_deferred_depth;
        self.refreshing = refreshing;
        self.view_cache_disabled = view_cache_disabled;
        cx.entities.close_access_scopes_to(access);

        let frame = &mut self.next_frame;
        frame.hitboxes.truncate(prepaint.hitboxes_index);
        frame.invalidate_hit_index();
        frame.tooltip_requests.truncate(prepaint.tooltips_index);
        frame.deferred_draws.truncate(prepaint.deferred_draws_index);
        frame.accessed_element_states.truncate(
            prepaint
                .accessed_element_states_index
                .min(paint.accessed_element_states_index),
        );
        frame.mouse_listeners.truncate(paint.mouse_listeners_index);
        frame.input_handlers.truncate(paint.input_handlers_index);
        frame.cursor_styles.truncate(paint.cursor_styles_index);
        frame
            .window_control_hitboxes
            .truncate(paint.fast.window_control_hitboxes);
        frame.tab_stops.truncate(paint.tab_handle_index);
        #[cfg(any(test, feature = "test-support"))]
        frame.truncate_debug_bounds(paint.debug_bounds_index);
        frame.dispatch_tree.rollback(&dispatch);
        frame.scene.rollback(&scene);
        frame.focus = focus;
        if !self.invalidator.is_painting() {
            frame.caught_prepaints.truncate(caught_prepaints);
        }
        crate::fast::retained::rollback(self, retained);
        self.retained_state
            .subtree_stack
            .truncate(retained_subtrees);
        self.retained_state
            .open_paints
            .truncate(retained_open_paints);
        self.fast_layout.restore(fast_layout);
        self.hitbox_owners.restore(hitbox_owners);
        self.a11y.rollback(&a11y);
        crate::fast::a11y::truncate_logs(self, prepaint.fast_a11y_index, paint.fast.a11y_actions);
        self.text_system.truncate_layouts(paint.line_layout_index);

        if self.invalidator.is_painting()
            && let Some(token) = token
            && let Some(caught) = self.take_caught_prepaint(token)
        {
            return self.discard_prepainted(caught);
        }
        FxHashSet::default()
    }

    fn discard_prepainted(&mut self, caught: CaughtPrepaint) -> FxHashSet<usize> {
        let mut a11y_ids = caught.a11y_ids;
        let mut drop_tokens = Vec::new();
        let frame = &mut self.next_frame;
        let mut pending = vec![caught.range];
        let mut discarded_draws = FxHashSet::default();
        while let Some(range) = pending.pop() {
            let hitboxes =
                range.start.hitboxes_index..range.end.hitboxes_index.min(frame.hitboxes.len());
            if let Some(hitboxes) = frame.hitboxes.get_mut(hitboxes) {
                for hitbox in hitboxes {
                    hitbox.bounds = Bounds::default();
                    hitbox.content_mask = ContentMask::default();
                }
                frame.invalidate_hit_index();
            }
            let tooltips = range.start.tooltips_index
                ..range.end.tooltips_index.min(frame.tooltip_requests.len());
            if let Some(requests) = frame.tooltip_requests.get_mut(tooltips) {
                requests.fill_with(|| None);
            }
            frame
                .dispatch_tree
                .discard_listeners(range.start.dispatch_tree_index..range.end.dispatch_tree_index);
            let draws = range.start.deferred_draws_index
                ..range
                    .end
                    .deferred_draws_index
                    .min(frame.deferred_draws.len());
            for index in draws {
                if !discarded_draws.insert(index) {
                    continue;
                }
                let draw = &mut frame.deferred_draws[index];
                draw.element = None;
                if let Some(token) = draw.caught_token.take() {
                    drop_tokens.push(token);
                }
                draw.paint_range = PaintIndex::default()..PaintIndex::default();
                draw.paint_hook = None;
                draw.retained_records = Default::default();
                a11y_ids.extend(draw.a11y_ids.drain(..));
                pending.push(draw.prepaint_range.clone());
            }
        }
        for token in drop_tokens {
            let _ = self.take_caught_prepaint(token);
        }
        self.a11y.discard_finished_ids(&a11y_ids);
        if self.invalidator.is_painting() {
            self.mouse_hit_test = self.next_frame.hit_test(self.mouse_position);
        }
        discarded_draws
    }

    #[allow(missing_docs)]
    pub fn with_deferred_paint_hook<R>(
        &mut self,
        hook: Rc<dyn Fn(&Window, usize)>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.deferred_paint_stack.push(hook);
        let result = f(self);
        self.deferred_paint_stack.pop();
        result
    }

    #[allow(missing_docs)]
    pub fn painted_count(&self) -> usize {
        self.next_frame.scene.len()
    }

    #[allow(missing_docs)]
    pub fn painted_surfaces_since(&self, start: usize) -> Vec<(Bounds<Pixels>, Pixels)> {
        let scale = self.scale_factor();
        self.next_frame
            .scene
            .painted_surfaces_since(start)
            .into_iter()
            .map(|(bounds, radius)| {
                (
                    Bounds {
                        origin: point(px(bounds.origin.x.0 / scale), px(bounds.origin.y.0 / scale)),
                        size: size(
                            px(bounds.size.width.0 / scale),
                            px(bounds.size.height.0 / scale),
                        ),
                    },
                    px(radius.0 / scale),
                )
            })
            .collect()
    }

    pub(crate) fn paint_index(&self) -> PaintIndex {
        PaintIndex {
            scene_index: self.next_frame.scene.len(),
            #[cfg(any(test, feature = "test-support"))]
            debug_bounds_index: self.next_frame.debug_bounds_records.len(),
            fast: crate::fast::retained::FastPaintIndex::new(self),
            mouse_listeners_index: self.next_frame.mouse_listeners.len(),
            input_handlers_index: self.next_frame.input_handlers.len(),
            cursor_styles_index: self.next_frame.cursor_styles.len(),
            accessed_element_states_index: self.next_frame.accessed_element_states.len(),
            tab_handle_index: self.next_frame.tab_stops.paint_index(),
            line_layout_index: self.text_system.layout_index(),
        }
    }

    pub(crate) fn reuse_paint(&mut self, range: Range<PaintIndex>) {
        let operations = range.start.scene_index..range.end.scene_index;
        self.reuse_paint_metadata(range);
        self.scene_replay_drift.clear();
        self.next_frame.scene.replay_tracking_drift(
            operations,
            &self.rendered_frame.scene,
            &mut self.scene_replay_drift,
        );
    }

    pub(crate) fn reuse_paint_metadata(&mut self, range: Range<PaintIndex>) {
        crate::fast::retained::reuse_paint_records(self, &range);
        crate::fast::composition::reuse_starts(self, &range);
        // Cached elements still exist in the frame even when their paint methods don't run.
        #[cfg(any(test, feature = "test-support"))]
        for (selector, bounds) in &self.rendered_frame.debug_bounds_records
            [range.start.debug_bounds_index..range.end.debug_bounds_index]
        {
            self.next_frame
                .record_debug_bounds(selector.clone(), *bounds);
        }
        self.next_frame.cursor_styles.extend(
            self.rendered_frame.cursor_styles
                [range.start.cursor_styles_index..range.end.cursor_styles_index]
                .iter()
                .cloned(),
        );
        self.next_frame.input_handlers.extend(
            self.rendered_frame.input_handlers
                [range.start.input_handlers_index..range.end.input_handlers_index]
                .iter_mut()
                .map(|handler| handler.take()),
        );
        self.next_frame.mouse_listeners.extend(
            self.rendered_frame.mouse_listeners
                [range.start.mouse_listeners_index..range.end.mouse_listeners_index]
                .iter_mut()
                .map(|listener| listener.take()),
        );
        self.next_frame.accessed_element_states.extend(
            self.rendered_frame.accessed_element_states[range.start.accessed_element_states_index
                ..range.end.accessed_element_states_index]
                .iter()
                .map(|(id, type_id)| (id.clone(), *type_id)),
        );
        self.next_frame.tab_stops.replay(
            &self.rendered_frame.tab_stops.insertion_history
                [range.start.tab_handle_index..range.end.tab_handle_index],
        );

        self.text_system
            .reuse_layouts(range.start.line_layout_index..range.end.line_layout_index);
    }

    /// Push a text style onto the stack, and call a function with that style active.
    /// Use [`Window::text_style`] to get the current, combined text style. This method
    /// should only be called as part of element drawing.
    pub fn with_text_style<F, R>(&mut self, style: Option<TextStyleRefinement>, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        self.invalidator.debug_assert_paint_or_prepaint();
        if let Some(style) = style {
            self.text_style_stack.push(style);
            let result = f(self);
            self.text_style_stack.pop();
            result
        } else {
            f(self)
        }
    }

    #[inline]
    pub(crate) fn with_fast_font_size<F, R>(
        &mut self,
        font_size: Option<crate::AbsoluteLength>,
        f: F,
    ) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        self.invalidator.debug_assert_paint_or_prepaint();
        if let Some(font_size) = font_size {
            self.text_style_stack.push_font_size(font_size);
            let result = f(self);
            self.text_style_stack.pop();
            result
        } else {
            f(self)
        }
    }

    /// Updates the cursor style at the platform level. This method should only be called
    /// during the paint phase of element drawing.
    pub fn set_cursor_style(&mut self, style: CursorStyle, hitbox: &Hitbox) {
        self.invalidator.debug_assert_paint();
        self.next_frame.cursor_styles.push(CursorStyleRequest {
            hitbox_id: Some(hitbox.id),
            style,
        });
    }

    /// Updates the cursor style for the entire window at the platform level. A cursor
    /// style using this method will have precedence over any cursor style set using
    /// `set_cursor_style`. This method should only be called during the paint
    /// phase of element drawing.
    pub fn set_window_cursor_style(&mut self, style: CursorStyle) {
        self.invalidator.debug_assert_paint();
        self.next_frame.cursor_styles.push(CursorStyleRequest {
            hitbox_id: None,
            style,
        })
    }

    /// Sets a tooltip to be rendered for the upcoming frame. This method should only be called
    /// during the paint phase of element drawing.
    pub fn set_tooltip(&mut self, tooltip: AnyTooltip) -> TooltipId {
        self.invalidator.debug_assert_prepaint();
        let id = TooltipId(post_inc(&mut self.next_tooltip_id.0));
        self.next_frame
            .tooltip_requests
            .push(Some(TooltipRequest { id, tooltip }));
        id
    }

    /// Invoke the given function with the given content mask after intersecting it
    /// with the current mask. This method should only be called during element drawing.
    // This function is called in a highly recursive manner in editor
    // prepainting, make sure its inlined to reduce the stack burden
    #[inline]
    pub fn with_content_mask<R>(
        &mut self,
        mask: Option<ContentMask<Pixels>>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint_or_prepaint();
        if let Some(mask) = mask {
            let mask = mask.intersect(&self.content_mask());
            self.content_mask_stack.push(mask);
            let result = f(self);
            self.content_mask_stack.pop();
            result
        } else {
            f(self)
        }
    }

    /// Updates the global element offset relative to the current offset. This is used to implement
    /// scrolling. This method should only be called during the prepaint phase of element drawing.
    pub fn with_element_offset<R>(
        &mut self,
        offset: Point<Pixels>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_prepaint();

        if offset.is_zero() {
            return f(self);
        };

        let abs_offset = self.element_offset() + offset;
        self.with_absolute_element_offset(abs_offset, f)
    }

    /// Updates the global element offset based on the given offset. This is used to implement
    /// drag handles and other manual painting of elements. This method should only be called during
    /// the prepaint phase of element drawing.
    pub fn with_absolute_element_offset<R>(
        &mut self,
        offset: Point<Pixels>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_prepaint();
        self.element_offset_stack.push(offset);
        let result = f(self);
        self.element_offset_stack.pop();
        result
    }

    /// Draws what `f` paints, and the hitboxes it inserts, scaled by `scale`
    /// about `origin`, during both prepaint and paint. Scales nest: one
    /// inside another scales about its origin as the outer scale moved it.
    ///
    /// Inside, [`Self::content_mask`] and element bounds stay in the
    /// unscaled layout space, and the content mask in effect when the scale
    /// began still clips in window space. Native views are scaled as a
    /// whole by the platform (see [`crate::NativeView`]); liquid glass and
    /// visual effect regions are platform layers that move and scale with
    /// the transform unless it turns.
    pub fn with_scale<R>(
        &mut self,
        origin: Point<Pixels>,
        scale: f32,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.with_transform(origin, scale, Radians(0.), f)
    }

    /// Like [`Self::with_scale`], scaling by `scale_x` horizontally and
    /// `scale_y` vertically. See [`Self::with_transform_xy`] for how each
    /// kind of primitive stretches.
    pub fn with_scale_xy<R>(
        &mut self,
        origin: Point<Pixels>,
        scale_x: f32,
        scale_y: f32,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.with_transform_xy(origin, scale_x, scale_y, Radians(0.), f)
    }

    /// Like [`Self::with_scale`], turning what `f` paints clockwise by
    /// `angle` about `origin` instead. See [`Self::with_transform`].
    pub fn with_rotation<R>(
        &mut self,
        origin: Point<Pixels>,
        angle: impl Into<Radians>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.with_transform(origin, 1., angle, f)
    }

    /// Draws what `f` paints, and the hitboxes it inserts, scaled by `scale`
    /// and then turned clockwise by `angle` about `origin`, during both
    /// prepaint and paint. Transforms nest like [`Self::with_scale`].
    ///
    /// Under a turn, monochrome and subpixel sprites (glyphs, SVGs and
    /// [`Self::paint_image_mask`]) turn exactly through their matrix, and
    /// paths turn exactly. Quads and straight underlines become path fills
    /// of their turned shapes: dashed borders draw solid, a linear gradient
    /// turns with the shape but spans the bounds of the turned shape, and
    /// a wavy underline draws as a straight line. Shadows, polychrome
    /// sprites (images and emoji) and surfaces can't turn on the GPU, so
    /// they stay upright, scaled about where their center moves to.
    ///
    /// Hitboxes, content masks and fade masks are axis-aligned: a turned
    /// element is hit within the bounds of its turned shape, and an overflow
    /// mask inside a turn clips to the bounds of the turned mask. Native
    /// views don't turn either: like polychrome sprites they stay upright,
    /// scaled by how much the transform stretches each of their axes, so
    /// they are hit exactly where they show (see [`crate::NativeView`]).
    /// Liquid glass and visual effect regions are not transformed.
    pub fn with_transform<R>(
        &mut self,
        origin: Point<Pixels>,
        scale: f32,
        angle: impl Into<Radians>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.with_transform_xy(origin, scale, scale, angle, f)
    }

    /// Like [`Self::with_transform`], scaling by `scale_x` horizontally and
    /// `scale_y` vertically before the turn.
    ///
    /// Scaled unevenly, what `f` paints stretches along each axis: quads
    /// with square corners stay quads, their left and right borders scaled
    /// by `scale_x` and their top and bottom borders by `scale_y`, while
    /// rounded quads become path fills of their elliptical corners, drawn
    /// like turned quads. Underlines thicken by `scale_y`. Monochrome and
    /// subpixel sprites stretch through their matrix, and paths stretch
    /// exactly. Shadows, polychrome sprites and surfaces stretch their
    /// bounds, keeping circular corners and blur scaled by the smaller of
    /// the two scales. Hitboxes and content masks stretch with their
    /// bounds. Native views stretch as a whole through their bounds.
    pub fn with_transform_xy<R>(
        &mut self,
        origin: Point<Pixels>,
        scale_x: f32,
        scale_y: f32,
        angle: impl Into<Radians>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let pushed = self.push_transform(origin, (scale_x, scale_y), Some(angle.into()));
        let result = f(self);
        self.pop_transform(pushed);
        result
    }

    /// Begins what [`Self::with_transform_xy`] does, until the matching
    /// [`Self::pop_transform`].
    pub(crate) fn push_transform(
        &mut self,
        origin: Point<Pixels>,
        (scale_x, scale_y): (f32, f32),
        rotation: Option<Radians>,
    ) -> PushedScale {
        self.invalidator.debug_assert_paint_or_prepaint();
        let finite_or_one = |scale: f32| if scale.is_finite() { scale } else { 1. };
        let scale = point(finite_or_one(scale_x), finite_or_one(scale_y));
        let rotation = rotation
            .map(|angle| angle.0 % std::f32::consts::TAU)
            .filter(|angle| angle.is_finite() && *angle != 0.)
            .unwrap_or(0.);
        if (scale == point(1., 1.) && rotation == 0.)
            || !origin.x.0.is_finite()
            || !origin.y.0.is_finite()
        {
            return PushedScale(None);
        }
        let scale_factor = self.scale_factor();
        let current = self.next_frame.scene.paint_transform();
        let clip = self.window_content_mask().scale(scale_factor).bounds;
        let transform = crate::PaintTransform::about(
            origin.scale(scale_factor),
            point(scale.x.max(MIN_PAINT_SCALE), scale.y.max(MIN_PAINT_SCALE)),
            Radians(rotation),
            clip,
            current,
        );
        self.push_paint_transform(Some(transform))
    }

    pub(crate) fn pop_transform(&mut self, pushed: PushedScale) {
        if let PushedScale(Some(previous)) = pushed {
            self.content_mask_stack.pop();
            self.next_frame.scene.set_paint_transform(previous);
        }
    }

    /// The scale of [`Self::with_scale`] in effect, relative to the window:
    /// the larger of its horizontal and vertical scales, which
    /// [`Self::paint_scale_xy`] gives apart.
    pub fn paint_scale(&self) -> f32 {
        let (scale_x, scale_y) = self.paint_scale_xy();
        scale_x.max(scale_y)
    }

    /// The horizontal and vertical scales of [`Self::with_scale_xy`] in
    /// effect, relative to the window.
    pub fn paint_scale_xy(&self) -> (f32, f32) {
        self.next_frame
            .scene
            .paint_transform()
            .map_or((1., 1.), |transform| {
                let scale = transform.scale();
                (scale.x, scale.y)
            })
    }

    /// Fades what `f` paints out toward an edge of `mask.bounds`, smoothly
    /// per device pixel, without changing how it is laid out or hit.
    ///
    /// Sprites that cross the fade, such as glyphs, are cut into strips of
    /// atlas texels that each take the fade at that column; other primitives
    /// are clipped into device pixel strips. What lies past the edge is
    /// dropped. Surfaces can't fade, and native views are left as they are.
    pub fn with_fade_mask<R>(
        &mut self,
        mask: crate::FadeMask,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint_or_prepaint();
        let Some(ramp) = crate::FadeRamp::new(
            mask,
            self.scale_factor(),
            self.next_frame.scene.paint_transform(),
        ) else {
            return f(self);
        };
        self.next_frame.scene.push_fade_ramp(ramp);
        let result = f(self);
        self.next_frame.scene.pop_fade_ramp();
        result
    }

    #[allow(missing_docs)]
    pub fn local_content_mask_from_window_bounds(
        &self,
        bounds: Bounds<Pixels>,
    ) -> ContentMask<Pixels> {
        match self.next_frame.scene.paint_transform() {
            Some(transform) => ContentMask {
                bounds: transform.inverse_logical_bounds(bounds, self.scale_factor()),
            },
            None => ContentMask { bounds },
        }
    }

    fn window_content_mask(&self) -> ContentMask<Pixels> {
        let mask = self.content_mask();
        match self.next_frame.scene.paint_transform() {
            Some(transform) => transform.logical_content_mask(mask, self.scale_factor()),
            None => mask,
        }
    }

    pub(crate) fn with_paint_transform<R>(
        &mut self,
        transform: Option<crate::PaintTransform>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let pushed = self.push_paint_transform(transform);
        let result = f(self);
        self.pop_transform(pushed);
        result
    }

    pub(crate) fn is_view_caching_disabled(&self) -> bool {
        self.view_cache_disabled > 0
    }

    #[allow(missing_docs)]
    pub fn view_cache_epoch(&self) -> (u64, u64) {
        (
            self.force_render_epoch,
            self.sprite_atlas.full_clear_generation(),
        )
    }

    #[allow(missing_docs)]
    pub fn scene_snapshot_epoch(&self) -> (u64, u64) {
        (
            self.force_render_epoch,
            self.sprite_atlas.eviction_generation(),
        )
    }

    #[allow(missing_docs)]
    pub fn pending_asset_loads(&self) -> u64 {
        self.pending_asset_loads
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(missing_docs)]
    pub fn debug_bounds(&self, selector: &str) -> Option<Bounds<Pixels>> {
        self.rendered_frame.debug_bounds.get(selector).copied()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(missing_docs)]
    pub fn debug_bounds_count(&self, selector: &str) -> usize {
        self.rendered_frame
            .debug_bounds_records
            .iter()
            .filter(|(name, _)| name == selector)
            .count()
    }

    #[allow(missing_docs)]
    pub fn capture_debug_bounds<R>(
        &mut self,
        f: impl FnOnce(&mut Self) -> R,
    ) -> (R, Vec<(String, Bounds<Pixels>)>) {
        #[cfg(any(test, feature = "test-support"))]
        {
            struct Guard<'a> {
                window: &'a mut Window,
                saved_bounds: FxHashMap<String, Bounds<Pixels>>,
                saved_records: Vec<(String, Bounds<Pixels>)>,
            }
            impl Drop for Guard<'_> {
                fn drop(&mut self) {
                    std::mem::swap(
                        &mut self.window.next_frame.debug_bounds,
                        &mut self.saved_bounds,
                    );
                    std::mem::swap(
                        &mut self.window.next_frame.debug_bounds_records,
                        &mut self.saved_records,
                    );
                }
            }
            let mut saved_bounds = FxHashMap::default();
            let mut saved_records = Vec::new();
            std::mem::swap(&mut self.next_frame.debug_bounds, &mut saved_bounds);
            std::mem::swap(
                &mut self.next_frame.debug_bounds_records,
                &mut saved_records,
            );
            let guard = Guard {
                window: self,
                saved_bounds,
                saved_records,
            };
            let result = f(guard.window);
            let captured = std::mem::take(&mut guard.window.next_frame.debug_bounds_records);
            drop(guard);
            (result, captured)
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            (f(self), Vec::new())
        }
    }

    #[allow(missing_docs)]
    pub fn replay_debug_bounds_translated(
        &mut self,
        records: &[(String, Bounds<Pixels>)],
        offset: Point<Pixels>,
    ) {
        #[cfg(any(test, feature = "test-support"))]
        {
            for (selector, bounds) in records {
                let translated = Bounds {
                    origin: bounds.origin + offset,
                    size: bounds.size,
                };
                self.next_frame
                    .record_debug_bounds(selector.clone(), translated);
            }
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            let _ = (records, offset);
        }
    }

    #[allow(missing_docs)]
    pub fn prepaint_inert_for_snapshot<R>(
        &mut self,
        bounds: Bounds<Pixels>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> (R, bool) {
        self.invalidator.debug_assert_prepaint();
        struct Guard<'a> {
            window: &'a mut Window,
            saved_transform: Option<crate::PaintTransform>,
            saved_tab_stops: TabStopMap,
            hitboxes_len: usize,
            window_controls_len: usize,
            tooltips_len: usize,
            cursor_styles_len: usize,
            deferred_draws_len: usize,
        }
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.window.next_frame.hitboxes.truncate(self.hitboxes_len);
                self.window.next_frame.invalidate_hit_index();
                self.window
                    .next_frame
                    .window_control_hitboxes
                    .truncate(self.window_controls_len);
                self.window
                    .next_frame
                    .tooltip_requests
                    .truncate(self.tooltips_len);
                self.window
                    .next_frame
                    .cursor_styles
                    .truncate(self.cursor_styles_len);
                self.window
                    .next_frame
                    .deferred_draws
                    .truncate(self.deferred_draws_len);
                std::mem::swap(
                    &mut self.window.next_frame.tab_stops,
                    &mut self.saved_tab_stops,
                );
                self.window
                    .next_frame
                    .scene
                    .set_paint_transform(self.saved_transform);
                self.window.content_mask_stack.pop();
                self.window.view_cache_disabled -= 1;
            }
        }
        let hitboxes_len = self.next_frame.hitboxes.len();
        let window_controls_len = self.next_frame.window_control_hitboxes.len();
        let tooltips_len = self.next_frame.tooltip_requests.len();
        let cursor_styles_len = self.next_frame.cursor_styles.len();
        let deferred_draws_len = self.next_frame.deferred_draws.len();
        let saved_transform = self.next_frame.scene.set_paint_transform(None);
        let mut saved_tab_stops = TabStopMap::default();
        std::mem::swap(&mut self.next_frame.tab_stops, &mut saved_tab_stops);
        self.view_cache_disabled += 1;
        self.content_mask_stack.push(ContentMask { bounds });
        let guard = Guard {
            window: self,
            saved_transform,
            saved_tab_stops,
            hitboxes_len,
            window_controls_len,
            tooltips_len,
            cursor_styles_len,
            deferred_draws_len,
        };
        let result = f(guard.window);
        let dropped_deferred =
            guard.window.next_frame.deferred_draws.len() > guard.deferred_draws_len;
        drop(guard);
        (result, dropped_deferred)
    }

    #[allow(missing_docs)]
    pub fn capture_scene_snapshot(
        &mut self,
        bounds: Bounds<Pixels>,
        f: impl FnOnce(&mut Self),
    ) -> crate::SceneSnapshot {
        self.invalidator.debug_assert_paint();
        struct Guard<'a> {
            window: &'a mut Window,
            saved_scene: Scene,
            saved_tab_stops: TabStopMap,
            mouse_listeners_len: usize,
            input_handlers_len: usize,
            cursor_styles_len: usize,
        }
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.window
                    .next_frame
                    .mouse_listeners
                    .truncate(self.mouse_listeners_len);
                self.window
                    .next_frame
                    .input_handlers
                    .truncate(self.input_handlers_len);
                self.window
                    .next_frame
                    .cursor_styles
                    .truncate(self.cursor_styles_len);
                std::mem::swap(
                    &mut self.window.next_frame.tab_stops,
                    &mut self.saved_tab_stops,
                );
                self.window.content_mask_stack.pop();
                std::mem::swap(&mut self.window.next_frame.scene, &mut self.saved_scene);
                self.window.view_cache_disabled -= 1;
            }
        }
        let mouse_listeners_len = self.next_frame.mouse_listeners.len();
        let input_handlers_len = self.next_frame.input_handlers.len();
        let cursor_styles_len = self.next_frame.cursor_styles.len();
        let mut saved_scene = Scene::default();
        let mut saved_tab_stops = TabStopMap::default();
        self.view_cache_disabled += 1;
        std::mem::swap(&mut self.next_frame.scene, &mut saved_scene);
        std::mem::swap(&mut self.next_frame.tab_stops, &mut saved_tab_stops);
        self.content_mask_stack.push(ContentMask { bounds });
        let guard = Guard {
            window: self,
            saved_scene,
            saved_tab_stops,
            mouse_listeners_len,
            input_handlers_len,
            cursor_styles_len,
        };
        f(guard.window);
        let captured = std::mem::take(&mut guard.window.next_frame.scene);
        drop(guard);
        captured.into_snapshot()
    }

    #[allow(missing_docs)]
    pub fn replay_scene_snapshot_translated(
        &mut self,
        snapshot: &crate::SceneSnapshot,
        offset: Point<Pixels>,
        clip: Bounds<Pixels>,
    ) {
        self.invalidator.debug_assert_paint();
        let scale = self.scale_factor();
        let offset = offset.scale(scale);
        let clip = match self.next_frame.scene.paint_transform() {
            Some(parent) => {
                parent
                    .content_mask(ContentMask {
                        bounds: clip.scale(scale),
                    })
                    .bounds
            }
            None => clip.scale(scale),
        };
        self.next_frame
            .scene
            .replay_snapshot_translated(snapshot, offset, clip);
    }

    fn push_paint_transform(&mut self, transform: Option<crate::PaintTransform>) -> PushedScale {
        if transform == self.next_frame.scene.paint_transform() {
            return PushedScale(None);
        }
        let window_mask = self.window_content_mask();
        let local_mask = match transform {
            Some(transform) => ContentMask {
                bounds: transform.inverse_logical_bounds(window_mask.bounds, self.scale_factor()),
            },
            None => window_mask,
        };
        let previous = self.next_frame.scene.set_paint_transform(transform);
        self.content_mask_stack.push(local_mask);
        PushedScale(Some(previous))
    }

    fn composites_group(&self, opacity: Option<f32>, group: bool) -> bool {
        group
            && opacity.is_some_and(|opacity| opacity < 1.)
            && self.platform_window.composites_opacity_groups()
    }

    pub(crate) fn children_opacity(&self, opacity: Option<f32>, group: bool) -> Option<f32> {
        if self.composites_group(opacity, group) {
            None
        } else {
            opacity
        }
    }

    #[allow(missing_docs)]
    pub fn with_opacity<R>(
        &mut self,
        opacity: Option<f32>,
        group: bool,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint_or_prepaint();
        if !self.composites_group(opacity, group) || self.next_frame.scene.is_capturing() {
            return self.with_element_opacity(opacity, f);
        }
        self.next_frame
            .scene
            .push_group(opacity.unwrap_or(1.).max(0.));
        let result = f(self);
        self.next_frame.scene.pop_group();
        result
    }

    #[allow(missing_docs)]
    pub fn with_scroll_blur<R>(
        &mut self,
        bounds: Bounds<Pixels>,
        top: Pixels,
        bottom: Pixels,
        radius: Pixels,
        paint: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint();
        if (top <= Pixels::ZERO && bottom <= Pixels::ZERO)
            || radius <= Pixels::ZERO
            || !self.platform_window.composites_opacity_groups()
            || self.next_frame.scene.is_capturing()
        {
            return paint(self);
        }
        let scale = self.scale_factor();
        self.next_frame.scene.push_scroll_blur(crate::ScrollBlur {
            bounds: bounds.scale(scale),
            top: top.scale(scale),
            bottom: bottom.scale(scale),
            radius: radius.scale(scale),
        });
        let result = paint(self);
        self.next_frame.scene.pop_group();
        result
    }

    pub(crate) fn with_element_opacity<R>(
        &mut self,
        opacity: Option<f32>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint_or_prepaint();

        let Some(opacity) = opacity else {
            return f(self);
        };

        let previous_opacity = self.element_opacity;
        self.element_opacity = previous_opacity * opacity;
        let result = f(self);
        self.element_opacity = previous_opacity;
        result
    }

    /// Perform prepaint on child elements in a "retryable" manner, so that any side effects
    /// of prepaints can be discarded before prepainting again. This is used to support autoscroll
    /// where we need to prepaint children to detect the autoscroll bounds, then adjust the
    /// element offset and prepaint again. See [`crate::List`] for an example. This method should only be
    /// called during the prepaint phase of element drawing.
    pub fn transact<T, U>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, U>) -> Result<T, U> {
        self.invalidator.debug_assert_prepaint();
        let index = self.prepaint_index();
        let a11y = crate::fast::a11y::checkpoint(self);
        let retained = crate::fast::retained::checkpoint(self);
        let hitbox_owners = self.hitbox_owners.snapshot();
        let hit_log_len = self.view_cache_hit_log.len();
        let rems_read = crate::geometry::rems_read();
        let result = f(self);
        if result.is_err() {
            crate::fast::a11y::rollback(self, a11y, index.fast_a11y_index);
            crate::fast::retained::rollback(self, retained);
            crate::geometry::set_rems_read(rems_read);
            self.hitbox_owners.restore(hitbox_owners);
            for (view, first_hit) in self.view_cache_hit_log.drain(hit_log_len..).rev() {
                if first_hit {
                    self.view_cache_hits.remove(&view);
                }
            }
            self.next_frame.hitboxes.truncate(index.hitboxes_index);
            self.next_frame.invalidate_hit_index();
            self.next_frame
                .tooltip_requests
                .truncate(index.tooltips_index);
            self.next_frame
                .deferred_draws
                .truncate(index.deferred_draws_index);
            self.next_frame
                .dispatch_tree
                .truncate(index.dispatch_tree_index);
            self.next_frame
                .accessed_element_states
                .truncate(index.accessed_element_states_index);
            self.text_system.truncate_layouts(index.line_layout_index);
        }
        result
    }

    /// When you call this method during [`Element::prepaint`], containing elements will attempt to
    /// scroll to cause the specified bounds to become visible. When they decide to autoscroll, they will call
    /// [`Element::prepaint`] again with a new set of bounds. See [`crate::List`] for an example of an element
    /// that supports this method being called on the elements it contains. This method should only be
    /// called during the prepaint phase of element drawing.
    pub fn request_autoscroll(&mut self, bounds: Bounds<Pixels>) {
        self.invalidator.debug_assert_prepaint();
        self.requested_autoscroll = Some(bounds);
    }

    /// This method can be called from a containing element such as [`crate::List`] to support the autoscroll behavior
    /// described in [`Self::request_autoscroll`].
    pub fn take_autoscroll(&mut self) -> Option<Bounds<Pixels>> {
        self.invalidator.debug_assert_prepaint();
        self.requested_autoscroll.take()
    }

    /// Asynchronously load an asset, if the asset hasn't finished loading this will return None.
    /// Your view will be re-drawn once the asset has finished loading.
    ///
    /// Note that the multiple calls to this method will only result in one `Asset::load` call at a
    /// time.
    pub fn use_asset<A: Asset>(&mut self, source: &A::Source, cx: &mut App) -> Option<A::Output> {
        let output = cx.asset_entry::<A>(source).use_by(self.current_view());
        if output.is_none() {
            self.pending_asset_loads = self.pending_asset_loads.wrapping_add(1);
        }
        output
    }

    /// Asynchronously load an asset, if the asset hasn't finished loading or doesn't exist this will return None.
    /// Your view will not be re-drawn once the asset has finished loading.
    ///
    /// Note that the multiple calls to this method will only result in one `Asset::load` call at a
    /// time.
    pub fn get_asset<A: Asset>(&mut self, source: &A::Source, cx: &mut App) -> Option<A::Output> {
        let output = cx.fetch_asset::<A>(source);
        if output.is_none() {
            self.pending_asset_loads = self.pending_asset_loads.wrapping_add(1);
        }
        output
    }
    /// Obtain the current element offset. This method should only be called during the
    /// prepaint phase of element drawing.
    pub fn element_offset(&self) -> Point<Pixels> {
        self.invalidator.debug_assert_prepaint();
        self.element_offset_stack
            .last()
            .copied()
            .unwrap_or_default()
    }

    /// Obtain the current element opacity. This method should only be called during the
    /// prepaint phase of element drawing.
    #[inline]
    pub(crate) fn element_opacity(&self) -> f32 {
        self.invalidator.debug_assert_paint_or_prepaint();
        self.element_opacity
    }

    /// Obtain the current content mask. This method should only be called during element drawing.
    pub fn content_mask(&self) -> ContentMask<Pixels> {
        self.invalidator.debug_assert_paint_or_prepaint();
        self.content_mask_stack
            .last()
            .cloned()
            .unwrap_or_else(|| ContentMask {
                bounds: Bounds {
                    origin: Point::default(),
                    size: self.viewport_size,
                },
            })
    }

    /// Provide elements in the called function with a new namespace in which their identifiers must be unique.
    /// This can be used within a custom element to distinguish multiple sets of child elements.
    pub fn with_element_namespace<R>(
        &mut self,
        element_id: impl Into<ElementId>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.element_id_stack.push(element_id.into());
        let result = f(self);
        self.element_id_stack.pop();
        result
    }

    /// Use a piece of state that exists as long this element is being rendered in consecutive frames.
    pub fn use_keyed_state<S: 'static>(
        &mut self,
        key: impl Into<ElementId>,
        cx: &mut App,
        init: impl FnOnce(&mut Self, &mut Context<S>) -> S,
    ) -> Entity<S> {
        let current_view = self.current_view();
        self.with_global_id(key.into(), |global_id, window| {
            window.with_element_state_mut(global_id, |state, window| {
                state
                    .get_or_insert_with(|| {
                        let state = cx.new(|cx| init(window, cx));
                        Self::observe_keyed_state(&state, current_view, cx);
                        state
                    })
                    .clone()
            })
        })
    }

    /// Use a piece of state that exists as long this element is being rendered in consecutive frames, without needing to specify a key
    ///
    /// NOTE: This method uses the location of the caller to generate an ID for this state.
    ///       If this is not sufficient to identify your state (e.g. you're rendering a list item),
    ///       you can provide a custom ElementID using the `use_keyed_state` method.
    #[track_caller]
    pub fn use_state<S: 'static>(
        &mut self,
        cx: &mut App,
        init: impl FnOnce(&mut Self, &mut Context<S>) -> S,
    ) -> Entity<S> {
        self.use_keyed_state(
            ElementId::CodeLocation(*core::panic::Location::caller()),
            cx,
            init,
        )
    }

    /// Updates or initializes state for an element with the given id that lives across multiple
    /// frames. If an element with this ID existed in the rendered frame, its state will be passed
    /// to the given closure. The state returned by the closure will be stored so it can be referenced
    /// when drawing the next frame. This method should only be called as part of element drawing.
    #[inline(always)]
    pub fn with_element_state<S, R>(
        &mut self,
        global_id: &GlobalElementId,
        f: impl FnOnce(Option<S>, &mut Self) -> (R, S),
    ) -> R
    where
        S: 'static,
    {
        self.with_element_state_mut(global_id, |slot, window| {
            let (result, state) = f(slot.take(), window);
            *slot = Some(state);
            result
        })
    }

    /// Borrows an element's state during drawing without moving it out of storage.
    /// The slot is `None` on first use. Initialize it with [`Option::get_or_insert_with`]
    /// or [`Option::get_or_insert_default`] to reuse the value across frames.
    ///
    /// # Panics
    ///
    /// Panics if the callback leaves the slot empty.
    #[inline(always)]
    pub fn with_element_state_mut<S: 'static, R>(
        &mut self,
        global_id: &GlobalElementId,
        f: impl FnOnce(&mut Option<S>, &mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint_or_prepaint();

        let (key, state) = self.take_element_state(global_id, TypeId::of::<S>());
        let mut state = state.unwrap_or_else(|| ElementStateBox {
            kept: false,
            inner: Box::new(None::<S>),
            #[cfg(debug_assertions)]
            type_name: std::any::type_name::<S>(),
        });
        state.kept = false;
        let Some(slot) = state.inner.downcast_mut::<Option<S>>() else {
            #[cfg(debug_assertions)]
            panic!(
                "invalid element state type for id, requested {:?}, actual: {:?}",
                std::any::type_name::<S>(),
                state.type_name
            );
            #[cfg(not(debug_assertions))]
            panic!(
                "invalid element state type for id, requested {:?}",
                std::any::type_name::<S>()
            );
        };
        let result = f(slot, self);
        assert!(
            slot.is_some(),
            "element state must be initialized before returning"
        );
        self.insert_element_state(key, state);
        result
    }

    #[inline(always)]
    pub(crate) fn with_optional_state_mut<S: Default + 'static, R>(
        &mut self,
        global_id: Option<&GlobalElementId>,
        f: impl FnOnce(Option<&mut S>, &mut Self) -> R,
    ) -> R {
        self.invalidator.debug_assert_paint_or_prepaint();
        match global_id {
            Some(id) => self.with_element_state_mut(id, |state, window| {
                f(Some(state.get_or_insert_default()), window)
            }),
            None => f(None, self),
        }
    }

    /// A variant of `with_element_state` that allows the element's id to be optional. This is a convenience
    /// method for elements where the element id may or may not be assigned. Prefer using `with_element_state`
    /// when the element is guaranteed to have an id.
    ///
    /// The first option means 'no ID provided'
    /// The second option means 'not yet initialized'
    pub fn with_optional_element_state<S, R>(
        &mut self,
        global_id: Option<&GlobalElementId>,
        f: impl FnOnce(Option<Option<S>>, &mut Self) -> (R, Option<S>),
    ) -> R
    where
        S: 'static,
    {
        self.invalidator.debug_assert_paint_or_prepaint();

        if let Some(global_id) = global_id {
            self.with_element_state_mut(global_id, |slot, window| {
                let (result, state) = f(Some(slot.take()), window);
                *slot =
                    Some(state.expect("you must return some state when you pass some element id"));
                result
            })
        } else {
            let (result, state) = f(None, self);
            debug_assert!(
                state.is_none(),
                "you must not return an element state when passing None for the global id"
            );
            result
        }
    }

    /// Executes the given closure within the context of a tab group.
    #[inline]
    pub fn with_tab_group<R>(&mut self, index: Option<isize>, f: impl FnOnce(&mut Self) -> R) -> R {
        if let Some(index) = index {
            self.next_frame.tab_stops.begin_group(index);
            let result = f(self);
            self.next_frame.tab_stops.end_group();
            result
        } else {
            f(self)
        }
    }

    /// Defers the drawing of the given element, scheduling it to be painted on top of the currently-drawn tree
    /// at a later time. The `priority` parameter determines the drawing order relative to other deferred elements,
    /// with higher values being drawn on top.
    ///
    /// When `content_mask` is provided, the deferred element will be clipped to that region during
    /// both prepaint and paint. When `None`, no additional clipping is applied.
    ///
    /// This method should only be called as part of the prepaint phase of element drawing.
    pub fn defer_draw(
        &mut self,
        element: AnyElement,
        absolute_offset: Point<Pixels>,
        priority: usize,
        content_mask: Option<ContentMask<Pixels>>,
    ) {
        self.invalidator.debug_assert_prepaint();
        if self.active_deferred_depth >= 10 && !self.guard_stack.is_empty() {
            panic!("Exceeded maximum (10) deferred depth");
        }
        let priority = match self.active_deferred_priority {
            Some(min_priority) => priority.max(min_priority),
            None => priority,
        };
        let parent_node = self.next_frame.dispatch_tree.active_node_id().unwrap();
        self.next_frame.deferred_draws.push(DeferredDraw {
            current_view: self.current_view(),
            parent_node,
            element_id_stack: self.element_id_stack.clone(),
            text_style_stack: self.text_style_stack.clone(),
            content_mask,
            rem_size: self.current_rem_size(),
            priority,
            element: Some(element),
            absolute_offset,
            paint_transform: self.next_frame.scene.paint_transform(),
            hitbox_parent: self.hitbox_parent(),
            prepaint_range: PrepaintStateIndex::default()..PrepaintStateIndex::default(),
            paint_range: PaintIndex::default()..PaintIndex::default(),
            accessed_entities: FxHashSet::default(),
            rem_dependent: false,
            enclosing_retained: crate::fast::retained::enclosing_retained(self),
            retained_records: crate::fast::retained::DeferredRecords::default(),
            fast_beyond_window: Default::default(),
            a11y_ids: Vec::new(),
            guard: self.guard_stack.last().cloned(),
            caught_token: None,
            paint_hook: self.deferred_paint_stack.last().cloned(),
        });
    }

    /// Creates a new painting layer. A "layer" is a batch of geometry that are
    /// non-overlapping and have the same draw order. This is typically used
    /// for performance reasons.
    ///
    /// Layers painted inside `f` are drawn above this layer, including above
    /// what `f` paints after them.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_layer<R>(&mut self, bounds: Bounds<Pixels>, f: impl FnOnce(&mut Self) -> R) -> R {
        // Upstream's layer has no bounds; crate::fast::layers records scroll layers by them.
        self.invalidator.debug_assert_paint();
        let clipped = bounds.intersect(&self.content_mask().bounds);
        let cover = (!clipped.is_empty()).then(|| self.cover_bounds(clipped));
        crate::fast::layers::paint_layer(self, cover, f)
    }

    /// Paint the drop (non-inset) shadows from `shadows` into the scene at the current
    /// z-index. Inset shadows are skipped; paint those with [`Self::paint_inset_shadows`]
    /// after the element's background so they layer on top of the fill.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_drop_shadows(
        &mut self,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        shadows: &[BoxShadow],
    ) {
        self.paint_drop_shadows_knocking_out(bounds, corner_radii, shadows, false);
    }

    #[allow(missing_docs)]
    pub fn paint_drop_shadows_outside(
        &mut self,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        shadows: &[BoxShadow],
    ) {
        let knocks_out = self.platform_window.knocks_out_shadows();
        self.paint_drop_shadows_knocking_out(bounds, corner_radii, shadows, knocks_out);
    }

    fn paint_drop_shadows_knocking_out(
        &mut self,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        shadows: &[BoxShadow],
        knocks_out: bool,
    ) {
        self.invalidator.debug_assert_paint();

        let scale_factor = self.scale_factor();
        let content_mask = self.snapped_content_mask();
        let opacity = self.element_opacity();
        for shadow in shadows {
            if shadow.inset {
                continue;
            }
            let knocked_out = (knocks_out && shadow.spread_radius == Pixels::ZERO).then(|| {
                let element = self.snap_bounds(bounds);
                let offset = point(
                    ScaledPixels((shadow.offset.x.0 * scale_factor).round()),
                    ScaledPixels((shadow.offset.y.0 * scale_factor).round()),
                );
                (element, offset)
            });
            let shape_bounds = match knocked_out {
                Some((element, offset)) => Bounds {
                    origin: point(element.origin.x + offset.x, element.origin.y + offset.y),
                    size: element.size,
                },
                None => self.cover_bounds((bounds + shadow.offset).dilate(shadow.spread_radius)),
            };
            if shape_bounds.is_empty() {
                continue;
            }
            let blur_radius = shadow.blur_radius.scale(scale_factor);
            let knockout = knocked_out.map_or(0, |(_, offset)| Shadow::knockout_from_shape(offset));
            self.next_frame.scene.insert_primitive(Shadow {
                order: 0,
                blur_radius,
                // Leave room for the tail of the blur.
                bounds: shape_bounds.dilate(blur_radius * 3.),
                content_mask,
                corner_radii: Corners::default(),
                color: shadow.color.opacity(opacity),
                shape_bounds,
                shape_corner_radii: corner_radii.scale(scale_factor),
                inset: false.into(),
                knockout,
            });
        }
    }

    /// Paint the inset shadows from `shadows` into the scene at the current z-index. Should
    /// be called after the element's background so the shadow layers on top of the fill.
    /// Drop shadows are skipped; paint those with [`Self::paint_drop_shadows`] before the background.
    pub fn paint_inset_shadows(
        &mut self,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        shadows: &[BoxShadow],
    ) {
        self.invalidator.debug_assert_paint();

        let scale_factor = self.scale_factor();
        let content_mask = self.snapped_content_mask();
        let opacity = self.element_opacity();
        let element_bounds = self.cover_bounds(bounds);
        let element_corner_radii = corner_radii.scale(scale_factor);
        for shadow in shadows {
            if !shadow.inset {
                continue;
            }
            let hole = (bounds + shadow.offset).dilate(-shadow.spread_radius);
            // Clamp at zero so a large spread can't produce negative radii, which would
            // break the SDF in the shader.
            let zero = Pixels::ZERO;
            let hole_corner_radii = Corners {
                top_left: (corner_radii.top_left - shadow.spread_radius).max(zero),
                top_right: (corner_radii.top_right - shadow.spread_radius).max(zero),
                bottom_right: (corner_radii.bottom_right - shadow.spread_radius).max(zero),
                bottom_left: (corner_radii.bottom_left - shadow.spread_radius).max(zero),
            };
            self.next_frame.scene.insert_primitive(Shadow {
                order: 0,
                blur_radius: shadow.blur_radius.scale(scale_factor),
                bounds: element_bounds,
                content_mask,
                corner_radii: element_corner_radii,
                color: shadow.color.opacity(opacity),
                shape_bounds: self.cover_bounds(hole),
                shape_corner_radii: hole_corner_radii.scale(scale_factor),
                inset: true.into(),
                knockout: 0,
            });
        }
    }

    fn largest_border_interior(quad: &Quad) -> Bounds<ScaledPixels> {
        let size = quad.bounds.size;
        let diagonal = (size.width.0 * size.width.0 + size.height.0 * size.height.0).sqrt();
        if diagonal == 0. {
            return Bounds::default();
        }
        // The interior's corners sit on the corner arcs. Taking the angle along
        // the arc whose tangent is the quad's aspect ratio stays within 1% of
        // the largest interior.
        let cos = size.height.0 / diagonal;
        let sin = size.width.0 / diagonal;

        // A corner's inner border edge is a quarter ellipse around the
        // corner's center, with the border widths taken off its radius.
        let corner_inset = |radius: ScaledPixels, width_x: ScaledPixels, width_y: ScaledPixels| {
            point(
                width_x.max(radius - (radius - width_x) * cos),
                width_y.max(radius - (radius - width_y) * sin),
            )
        };

        let radii = &quad.corner_radii;
        let widths = &quad.border_widths;
        let top_left = corner_inset(radii.top_left, widths.left, widths.top);
        let top_right = corner_inset(radii.top_right, widths.right, widths.top);
        let bottom_right = corner_inset(radii.bottom_right, widths.right, widths.bottom);
        let bottom_left = corner_inset(radii.bottom_left, widths.left, widths.bottom);

        let antialias_inset = point(ScaledPixels(1.0), ScaledPixels(1.0));
        Bounds::from_corners(
            quad.bounds.origin
                + point(top_left.x.max(bottom_left.x), top_left.y.max(top_right.y))
                + antialias_inset,
            quad.bounds.bottom_right()
                - point(
                    top_right.x.max(bottom_right.x),
                    bottom_left.y.max(bottom_right.y),
                )
                - antialias_inset,
        )
    }

    /// Paint one or more quads into the scene for the next frame at the current stacking context.
    /// Quads are colored rectangular regions with an optional background, border, and corner radius.
    /// see [`fill`], [`outline`], and [`quad`] to construct this type.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    ///
    /// Note that the `quad.corner_radii` are allowed to exceed the bounds, creating sharp corners
    /// where the circular arcs meet. This will not display well when combined with dashed borders.
    /// Use `Corners::clamp_radii_for_quad_size` if the radii should fit within the bounds.
    pub fn paint_quad(&mut self, quad: PaintQuad) {
        self.invalidator.debug_assert_paint();

        let opacity = self.element_opacity();
        let snapped_bounds = self.snap_bounds(quad.bounds);
        let snapped_border_widths = self.snap_border_widths(quad.border_widths);
        let (corner_radii, border_style) =
            continuous_corners(quad.bounds.size, quad.corner_radii, quad.border_style);
        let quad = Quad {
            order: 0,
            bounds: snapped_bounds,
            content_mask: self.snapped_content_mask(),
            background: quad.background.opacity(opacity),
            border_color: quad.border_color.opacity(opacity),
            corner_radii: corner_radii.scale(self.scale_factor()),
            border_widths: snapped_border_widths,
            border_style,
        };
        self.insert_quad(quad);
    }

    fn insert_quad(&mut self, quad: Quad) {
        let has_background = !quad.background.is_transparent();
        let has_border =
            quad.border_widths != Edges::default() && !quad.border_color.is_transparent();
        if !has_background && !has_border {
            return;
        }

        let is_rectangle =
            quad.border_widths == Edges::default() && quad.corner_radii == Corners::default();
        let is_filled_as_paths = self
            .next_frame
            .scene
            .paint_transform()
            .is_some_and(|transform| transform.fills_quad_as_paths(&quad));
        if (has_background && is_rectangle)
            || is_filled_as_paths
            || (quad.bounds.size.width.0 * quad.bounds.size.height.0) < (96. * 96.)
        {
            self.next_frame.scene.insert_primitive(quad);
            return;
        }

        let plain_border = quad.corner_radii == Corners::default()
            && quad.border_style == BorderStyle::Solid
            && (!has_background || quad.border_color.is_opaque());

        // Splitting off the interior leaves only the strips around it for the
        // border and corner shading.
        let outer_bounds = quad.bounds;
        let inner_bounds = if plain_border {
            quad.bounds.extend(quad.border_widths.map(|width| -*width))
        } else {
            Self::largest_border_interior(&quad)
        };
        // fast: on a grid, so a quad moved into a scroll layer splits as it would where it is.
        let inner_bounds = crate::fast::layers::paint::snap_inside(inner_bounds);

        // A plain border's strips can be plain rectangles of the border color.
        // Otherwise, each strip is the whole quad masked to the strip, so the
        // border, corners and gradients are still shaded relative to the full quad.
        let strip_quad = if plain_border {
            Quad {
                background: quad.border_color.into(),
                border_widths: Edges::default(),
                ..quad
            }
        } else {
            quad
        };

        if inner_bounds.is_empty() {
            self.next_frame.scene.insert_primitive(strip_quad);
            return;
        }

        crate::fast::scene::begin_quad_pieces(&mut self.next_frame.scene);
        if has_background {
            self.next_frame.scene.insert_primitive(Quad {
                content_mask: ContentMask {
                    bounds: quad.content_mask.bounds.intersect(&inner_bounds),
                },
                border_widths: Edges::default(),
                corner_radii: Corners::default(),
                ..quad
            });
        }

        let strips = [
            // Top
            Bounds::from_corners(
                outer_bounds.origin,
                point(outer_bounds.right(), inner_bounds.top()),
            ),
            // Bottom
            Bounds::from_corners(
                point(outer_bounds.left(), inner_bounds.bottom()),
                outer_bounds.bottom_right(),
            ),
            // Left
            Bounds::from_corners(
                point(outer_bounds.left(), inner_bounds.top()),
                inner_bounds.bottom_left(),
            ),
            // Right
            Bounds::from_corners(
                inner_bounds.top_right(),
                point(outer_bounds.right(), inner_bounds.bottom()),
            ),
        ];

        for strip in strips {
            self.next_frame.scene.insert_primitive(Quad {
                content_mask: ContentMask {
                    bounds: quad.content_mask.bounds.intersect(&strip),
                },
                ..strip_quad
            });
        }
        crate::fast::scene::end_quad_pieces(&mut self.next_frame.scene);
    }

    /// Paint the given `Path` into the scene for the next frame at the current z-index.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_path(&mut self, path: Path, color: impl Into<Background>) {
        self.invalidator.debug_assert_paint();

        let scale_factor = self.scale_factor();
        let mut content_mask = self.content_mask();
        let mut path = path;
        if let Some(transform) = self.next_frame.scene.paint_transform() {
            path = if transform.rotates() || !transform.is_uniform() {
                path.transformed(
                    transform.linear(),
                    transform.logical_translation(scale_factor),
                )
            } else {
                path.scaled(
                    transform.scale().x,
                    transform.logical_translation(scale_factor),
                )
            };
            content_mask = transform.logical_content_mask(content_mask, scale_factor);
        }
        let opacity = self.element_opacity();
        let color: Background = color.into();
        self.next_frame.scene.insert_primitive(PaintedPath::new(
            path,
            scale_factor,
            content_mask,
            color.opacity(opacity),
        ));
    }

    /// Paint an underline into the scene for the next frame at the current z-index.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_underline(
        &mut self,
        origin: Point<Pixels>,
        width: Pixels,
        style: &UnderlineStyle,
    ) {
        self.invalidator.debug_assert_paint();
        let underline = self.underline(origin, width, style);
        self.next_frame.scene.insert_primitive(underline);
    }

    /// Paint a strikethrough into the scene for the next frame at the current z-index.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_strikethrough(
        &mut self,
        origin: Point<Pixels>,
        width: Pixels,
        style: &StrikethroughStyle,
    ) {
        self.invalidator.debug_assert_paint();

        let scale_factor = self.scale_factor();
        let height = style.thickness;
        let bounds = Bounds {
            origin: origin.map(|c| ScaledPixels(round_to_device_pixel(c.0, scale_factor))),
            size: size(self.snap_stroke(width), self.snap_stroke(height)),
        };
        let opacity = self.element_opacity();

        self.next_frame.scene.insert_primitive(Underline {
            order: 0,
            pad: 0,
            bounds,
            content_mask: self.snapped_content_mask(),
            thickness: self.snap_stroke(style.thickness),
            color: style.color.unwrap_or_default().opacity(opacity),
            wavy: false.into(),
        });
    }

    /// Paints a monochrome (non-emoji) glyph into the scene for the next frame at the current z-index.
    ///
    /// The y component of the origin is the baseline of the glyph.
    /// You should generally prefer to use the [`ShapedLine::paint`](crate::ShapedLine::paint) or
    /// [`WrappedLine::paint`](crate::WrappedLine::paint) methods in the [`TextSystem`](crate::TextSystem).
    /// This method is only useful if you need to paint a single glyph that has already been shaped.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_glyph(
        &mut self,
        origin: Point<Pixels>,
        font_id: FontId,
        glyph_id: GlyphId,
        font_size: Pixels,
        color: Hsla,
    ) -> Result<()> {
        self.invalidator.debug_assert_paint();

        let element_opacity = self.element_opacity();
        let scale_factor = self.scale_factor();
        let glyph_origin = origin.scale(scale_factor);

        let (integer_origin, subpixel_variant) = crate::fast::glyphs::quantize_origin(glyph_origin);
        let subpixel_rendering = crate::fast::glyph_transform::subpixel(self, font_id, font_size);
        let dilation = self.text_system().glyph_dilation_for_color(color);
        let params = RenderGlyphParams {
            font_id,
            glyph_id,
            font_size,
            subpixel_variant,
            scale_factor,
            is_emoji: false,
            subpixel_rendering,
            dilation,
        };

        let raster_bounds = self.text_system().raster_bounds(&params)?;
        if !raster_bounds.is_zero() {
            let tile = self
                .sprite_atlas
                .get_or_insert_with(params.clone().into(), &mut || {
                    let (size, bytes) = self.text_system().rasterize_glyph(&params)?;
                    Ok(Some((size, Cow::Owned(bytes))))
                })?
                .expect("Callback above only errors or returns Some");
            let bounds = Bounds {
                origin: integer_origin + raster_bounds.origin.map(Into::into),
                size: tile.bounds.size.map(Into::into),
            };
            let content_mask = self.snapped_content_mask();

            if subpixel_rendering {
                self.next_frame.scene.insert_primitive(SubpixelSprite {
                    order: 0,
                    pad: 0,
                    bounds,
                    content_mask,
                    color: color.opacity(element_opacity),
                    tile,
                    transformation: crate::fast::glyph_transform::current(self),
                });
            } else {
                self.next_frame.scene.insert_primitive(MonochromeSprite {
                    order: 0,
                    animation: SpriteAnimationId::NONE,
                    bounds,
                    content_mask,
                    color: color.opacity(element_opacity),
                    tile,
                    transformation: crate::fast::glyph_transform::current(self),
                });
            }
        }
        Ok(())
    }

    pub(crate) fn should_use_subpixel_rendering(&self, font_id: FontId, font_size: Pixels) -> bool {
        // Checked first because it's cheap, while some platforms lock the window to read its
        // background appearance, and this runs for every glyph.
        if !self.platform_window.is_subpixel_rendering_supported() {
            return false;
        }

        if self.platform_window.background_appearance() != WindowBackgroundAppearance::Opaque {
            return false;
        }

        let mode = match self.text_rendering_mode.get() {
            TextRenderingMode::PlatformDefault => self
                .text_system()
                .recommended_rendering_mode(font_id, font_size),
            mode => mode,
        };

        mode == TextRenderingMode::Subpixel
    }

    /// Paints an emoji glyph into the scene for the next frame at the current z-index.
    ///
    /// The y component of the origin is the baseline of the glyph.
    /// You should generally prefer to use the [`ShapedLine::paint`](crate::ShapedLine::paint) or
    /// [`WrappedLine::paint`](crate::WrappedLine::paint) methods in the [`TextSystem`](crate::TextSystem).
    /// This method is only useful if you need to paint a single emoji that has already been shaped.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_emoji(
        &mut self,
        origin: Point<Pixels>,
        font_id: FontId,
        glyph_id: GlyphId,
        font_size: Pixels,
    ) -> Result<()> {
        self.invalidator.debug_assert_paint();

        let scale_factor = self.scale_factor();
        let glyph_origin = origin.scale(scale_factor);
        let integer_origin = crate::fast::glyphs::quantize_emoji_origin(glyph_origin);
        let params = RenderGlyphParams {
            font_id,
            glyph_id,
            font_size,
            subpixel_variant: Default::default(),
            scale_factor,
            is_emoji: true,
            subpixel_rendering: false,
            dilation: 0,
        };

        let raster_bounds = self.text_system().raster_bounds(&params)?;
        if !raster_bounds.is_zero() {
            let tile = self
                .sprite_atlas
                .get_or_insert_with(params.clone().into(), &mut || {
                    let (size, bytes) = self.text_system().rasterize_glyph(&params)?;
                    Ok(Some((size, Cow::Owned(bytes))))
                })?
                .expect("Callback above only errors or returns Some");

            let bounds = Bounds {
                origin: integer_origin + raster_bounds.origin.map(Into::into),
                size: tile.bounds.size.map(Into::into),
            };
            let content_mask = self.snapped_content_mask();
            let opacity = self.element_opacity();

            self.next_frame.scene.insert_primitive(PolychromeSprite {
                order: 0,
                pad: 0,
                grayscale: false.into(),
                bounds,
                corner_radii: Default::default(),
                content_mask,
                tile,
                opacity,
            });
        }
        Ok(())
    }

    /// Paint a monochrome SVG into the scene for the next frame at the current stacking context.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_svg(
        &mut self,
        bounds: Bounds<Pixels>,
        path: SharedString,
        data: Option<&[u8]>,
        transformation: TransformationMatrix,
        color: Hsla,
        cx: &App,
    ) -> Result<()> {
        self.paint_animated_svg(bounds, path, data, transformation, None, color, cx)
    }

    /// Like [`Self::paint_svg`], with an `animation` the window applies before every
    /// present, so the view isn't re-rendered to advance it.
    pub(crate) fn paint_animated_svg(
        &mut self,
        bounds: Bounds<Pixels>,
        path: SharedString,
        data: Option<&[u8]>,
        transformation: TransformationMatrix,
        animation: Option<SpriteAnimation>,
        color: Hsla,
        cx: &App,
    ) -> Result<()> {
        self.invalidator.debug_assert_paint();

        let element_opacity = self.element_opacity();
        let bounds = self.snap_bounds(bounds);

        let params = RenderSvgParams {
            path,
            size: bounds.size.map(|pixels| {
                DevicePixels::from((pixels.0 * SMOOTH_SVG_SCALE_FACTOR).ceil() as i32)
            }),
        };

        let Some(tile) =
            self.sprite_atlas
                .get_or_insert_with(params.clone().into(), &mut || {
                    let Some((size, bytes)) = cx.svg_renderer.render_alpha_mask(&params, data)?
                    else {
                        return Ok(None);
                    };
                    Ok(Some((size, Cow::Owned(bytes))))
                })?
        else {
            return Ok(());
        };
        let content_mask = self.snapped_content_mask();
        let svg_bounds = Bounds {
            origin: bounds.center()
                - Point::new(
                    ScaledPixels(tile.bounds.size.width.0 as f32 / SMOOTH_SVG_SCALE_FACTOR / 2.),
                    ScaledPixels(tile.bounds.size.height.0 as f32 / SMOOTH_SVG_SCALE_FACTOR / 2.),
                ),
            size: tile
                .bounds
                .size
                .map(|value| ScaledPixels(value.0 as f32 / SMOOTH_SVG_SCALE_FACTOR)),
        };
        let final_bounds = svg_bounds
            .map_origin(|value| ScaledPixels(round_half_toward_zero(value.0)))
            .map_size(|size| size.ceil());

        let sprite = MonochromeSprite {
            order: 0,
            animation: SpriteAnimationId::NONE,
            bounds: final_bounds,
            content_mask,
            color: color.opacity(element_opacity),
            tile,
            transformation,
        };
        match animation {
            Some(animation) => self
                .next_frame
                .scene
                .insert_animated_sprite(sprite, animation),
            None => self.next_frame.scene.insert_primitive(sprite),
        }

        Ok(())
    }

    /// Paint an image into the scene for the next frame at the current z-index.
    /// This method will panic if the frame_index is not valid
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    /// Paint an image into `bounds`, positioning and scaling it according to `image_bounds`.
    ///
    /// The visible region rendered is `bounds.intersect(&image_bounds)`, with `corner_radii`
    /// applied to `bounds`.
    pub fn paint_image(
        &mut self,
        bounds: Bounds<Pixels>,
        image_bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        data: Arc<RenderImage>,
        frame_index: usize,
        grayscale: bool,
    ) -> Result<()> {
        self.invalidator.debug_assert_paint();

        let visible_bounds = bounds.intersect(&image_bounds);
        if visible_bounds.size.width <= Pixels::ZERO || visible_bounds.size.height <= Pixels::ZERO {
            return Ok(());
        }
        if image_bounds.size.width <= Pixels::ZERO || image_bounds.size.height <= Pixels::ZERO {
            return Ok(());
        }

        let visible_bounds_snapped = self.snap_bounds(visible_bounds);
        let content_mask = self.snapped_content_mask();
        let (effective_bounds, effective_mask) = match self.next_frame.scene.paint_transform() {
            Some(transform) => (
                if transform.rotates() {
                    transform.upright_bounds(visible_bounds_snapped)
                } else {
                    transform.bounds(visible_bounds_snapped)
                },
                transform.content_mask(content_mask).bounds,
            ),
            None => (visible_bounds_snapped, content_mask.bounds),
        };
        if effective_bounds.intersect(&effective_mask).is_empty() {
            return Ok(());
        }

        let accepts_half_floats = self.sprite_atlas.accepts_half_float_images();
        let params = image_atlas_params(&data, frame_index, accepts_half_floats);
        let atlas_key: crate::AtlasKey = params.into();
        let tile = data.clone().with_gpu_upload(|image| {
            self.sprite_atlas
                .get_or_insert_with(atlas_key.clone(), &mut || {
                    let bytes = if accepts_half_floats {
                        image.as_bytes(frame_index).map(Cow::Borrowed)
                    } else {
                        image.bgra8_bytes(frame_index)
                    };
                    Ok(Some((
                        image.size(frame_index),
                        bytes.expect("It's the caller's job to pass a valid frame index"),
                    )))
                })
        })?;
        let Some(tile) = tile else {
            return Ok(());
        };
        self.record_uploaded_image(&data, atlas_key, tile.texture_id, tile.tile_id);

        let sub_tile = if visible_bounds == image_bounds {
            tile
        } else {
            let x_offset_ratio =
                (visible_bounds.origin.x - image_bounds.origin.x) / image_bounds.size.width;
            let y_offset_ratio =
                (visible_bounds.origin.y - image_bounds.origin.y) / image_bounds.size.height;
            let width_ratio = visible_bounds.size.width / image_bounds.size.width;
            let height_ratio = visible_bounds.size.height / image_bounds.size.height;

            let tile_origin_x = tile.bounds.origin.x.0;
            let tile_origin_y = tile.bounds.origin.y.0;
            let tile_width = tile.bounds.size.width.0;
            let tile_height = tile.bounds.size.height.0;

            let sub_origin_x = tile_origin_x + (x_offset_ratio * tile_width as f32).round() as i32;
            let sub_origin_y = tile_origin_y + (y_offset_ratio * tile_height as f32).round() as i32;
            let sub_width = (width_ratio * tile_width as f32).round() as i32;
            let sub_height = (height_ratio * tile_height as f32).round() as i32;

            let max_x = tile_origin_x + tile_width;
            let max_y = tile_origin_y + tile_height;

            let clamped_origin_x = sub_origin_x.clamp(tile_origin_x, max_x);
            let clamped_origin_y = sub_origin_y.clamp(tile_origin_y, max_y);
            let clamped_width = sub_width.min(max_x - clamped_origin_x).max(0);
            let clamped_height = sub_height.min(max_y - clamped_origin_y).max(0);

            AtlasTile {
                bounds: Bounds {
                    origin: point(
                        DevicePixels(clamped_origin_x),
                        DevicePixels(clamped_origin_y),
                    ),
                    size: size(DevicePixels(clamped_width), DevicePixels(clamped_height)),
                },
                ..tile
            }
        };

        let corner_radii = corner_radii
            .clamp_radii_for_quad_size(visible_bounds.size)
            .scale(self.scale_factor());
        let opacity = self.element_opacity();

        self.next_frame.scene.insert_primitive(PolychromeSprite {
            order: 0,
            pad: 0,
            grayscale: grayscale.into(),
            bounds: visible_bounds_snapped,
            content_mask,
            corner_radii,
            tile: sub_tile,
            opacity,
        });
        Ok(())
    }

    /// Paints the alpha of an image into `bounds` in `color`, as a monochrome
    /// sprite that `transformation` moves, the way [`Self::paint_svg`] paints
    /// an SVG. Unlike [`Self::paint_image`], what this paints turns exactly
    /// under [`Self::with_transform`], so it suits a single-color icon
    /// rendered to an image, such as a system symbol, that has to spin.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_image_mask(
        &mut self,
        bounds: Bounds<Pixels>,
        data: Arc<RenderImage>,
        frame_index: usize,
        transformation: TransformationMatrix,
        color: Hsla,
    ) -> Result<()> {
        self.paint_image_mask_sprite(bounds, data, frame_index, transformation, None, color)
    }

    /// Like [`Self::paint_image_mask`], moved by `animation` about the
    /// center of `bounds`, which the window advances before every present
    /// without the view being drawn again, as for
    /// [`crate::Svg::with_timed_transformation`]. With reduced motion, the
    /// mask is drawn still, as `animation` starts.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_animated_image_mask(
        &mut self,
        bounds: Bounds<Pixels>,
        data: Arc<RenderImage>,
        frame_index: usize,
        animation: crate::TimedTransformation,
        color: Hsla,
        cx: &App,
    ) -> Result<()> {
        let center = bounds.center();
        let scale_factor = self.scale_factor();
        let pose = animation.start();
        let animation = (animation.is_animated() && !cx.reduce_motion())
            .then(|| SpriteAnimation::new(animation, center, scale_factor));
        let alpha = match animation {
            Some(_) => 1.,
            None => pose.alpha_factor(),
        };
        self.paint_image_mask_sprite(
            bounds,
            data,
            frame_index,
            pose.into_matrix(center, scale_factor),
            animation,
            color.opacity(alpha),
        )
    }

    fn paint_image_mask_sprite(
        &mut self,
        bounds: Bounds<Pixels>,
        data: Arc<RenderImage>,
        frame_index: usize,
        transformation: TransformationMatrix,
        animation: Option<SpriteAnimation>,
        color: Hsla,
    ) -> Result<()> {
        self.invalidator.debug_assert_paint();
        let size = data.size(frame_index);
        if size.width.0 <= 0
            || size.height.0 <= 0
            || bounds.size.width <= Pixels::ZERO
            || bounds.size.height <= Pixels::ZERO
        {
            return Ok(());
        }
        let atlas_key: crate::AtlasKey = image_mask_params(&data, frame_index).into();
        let Some(tile) = self
            .sprite_atlas
            .get_or_insert_with(atlas_key.clone(), &mut || {
                let Some(bytes) = data.bgra8_bytes(frame_index) else {
                    return Ok(None);
                };
                let alpha = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| pixel[3])
                    .collect();
                Ok(Some((size, Cow::Owned(alpha))))
            })?
        else {
            return Ok(());
        };
        self.record_uploaded_image(&data, atlas_key, tile.texture_id, tile.tile_id);
        let sprite = MonochromeSprite {
            order: 0,
            animation: SpriteAnimationId::NONE,
            bounds: self.snap_bounds(bounds),
            content_mask: self.snapped_content_mask(),
            color: color.opacity(self.element_opacity()),
            tile,
            transformation,
        };
        match animation {
            Some(animation) => self
                .next_frame
                .scene
                .insert_animated_sprite(sprite, animation),
            None => self.next_frame.scene.insert_primitive(sprite),
        }
        Ok(())
    }

    /// Paint a surface into the scene for the next frame at the current z-index.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn paint_surface(
        &mut self,
        bounds: Bounds<Pixels>,
        image_buffer: CFRetained<CVPixelBuffer>,
    ) {
        use crate::PaintSurface;

        self.invalidator.debug_assert_paint();

        let bounds = self.snap_bounds(bounds);
        let content_mask = self.snapped_content_mask();
        self.next_frame.scene.insert_primitive(PaintSurface {
            order: 0,
            bounds,
            content_mask,
            image_buffer,
        });
    }

    fn record_uploaded_image(
        &mut self,
        data: &Arc<RenderImage>,
        key: crate::AtlasKey,
        texture_id: crate::AtlasTextureId,
        tile_id: crate::TileId,
    ) {
        let entry = self
            .uploaded_images
            .entry(data.id)
            .or_insert_with(|| UploadedAtlasEntry {
                image: Arc::downgrade(data),
                tiles: SmallVec::new(),
            });
        if let Some(existing) = entry.tiles.iter_mut().find(|(k, _, _)| *k == key) {
            existing.1 = texture_id;
            existing.2 = tile_id;
        } else {
            entry.tiles.push((key, texture_id, tile_id));
        }
    }

    pub(crate) fn note_atlas_drops(&mut self, dropped: Option<&[crate::ImageId]>) {
        if !self.pending_atlas_sweep && !self.uploaded_images.is_empty() {
            self.pending_atlas_sweep = dropped
                .is_none_or(|ids| ids.iter().any(|id| self.uploaded_images.contains_key(id)));
        }
    }

    pub(crate) fn sweep_pending_atlas_images(&mut self) {
        if !self.pending_atlas_sweep {
            if !self.has_deferred_atlas_drops {
                return;
            }
            if self.atlas_sweep.layer_count == self.fast_layers.layers.len()
                && self.atlas_sweep.skipped_draws < 15
            {
                self.atlas_sweep.skipped_draws += 1;
                return;
            }
        }
        self.sweep_unused_atlas_images();
    }

    pub(crate) fn sweep_unused_atlas_images(&mut self) {
        self.pending_atlas_sweep = false;
        self.atlas_sweep.skipped_draws = 0;
        self.atlas_sweep.layer_count = self.fast_layers.layers.len();
        self.has_deferred_atlas_drops = self.release_dead_atlas_uploads();
    }

    pub(crate) fn sweep_atlas_images_outside_draw(&mut self, only_if_pending: bool) {
        if only_if_pending && !self.pending_atlas_sweep {
            return;
        }
        if self.release_dead_atlas_uploads() {
            self.pending_atlas_sweep = true;
        } else {
            self.pending_atlas_sweep = false;
            self.has_deferred_atlas_drops = false;
        }
    }

    fn release_dead_atlas_uploads(&mut self) -> bool {
        if self.uploaded_images.is_empty() {
            return false;
        }
        let has_dead = self
            .uploaded_images
            .values()
            .any(|entry| entry.image.strong_count() == 0);
        if !has_dead {
            return false;
        }
        #[cfg(test)]
        {
            self.atlas_scene_scans += 1;
        }
        let live_tiles = &mut self.atlas_sweep.live_tiles;
        let visited_scenes = &mut self.atlas_sweep.visited_scenes;
        live_tiles.clear();
        visited_scenes.clear();
        self.rendered_frame
            .scene
            .collect_live_atlas_tiles(live_tiles, visited_scenes);
        self.fast_layers
            .collect_live_atlas_tiles(live_tiles, visited_scenes);
        let mut deferred = false;
        self.uploaded_images.retain(|_, entry| {
            if entry.image.strong_count() > 0 {
                return true;
            }
            let in_scene = entry
                .tiles
                .iter()
                .any(|(_, texture_id, tile_id)| live_tiles.contains(&(*texture_id, tile_id.0)));
            if in_scene {
                deferred = true;
                return true;
            }
            for (key, _, _) in &entry.tiles {
                self.sprite_atlas.remove(key);
            }
            false
        });
        deferred
    }

    /// Removes an image from the sprite atlas.
    pub fn drop_image(&mut self, data: Arc<RenderImage>) -> Result<()> {
        if self.uploaded_images.remove(&data.id).is_some() {
            self.force_render_epoch = self.force_render_epoch.wrapping_add(1);
        }
        let accepts_half_floats = self.sprite_atlas.accepts_half_float_images();
        for frame_index in 0..data.frame_count() {
            let params = image_atlas_params(&data, frame_index, accepts_half_floats);

            self.sprite_atlas.remove(&params.into());
            self.sprite_atlas
                .remove(&image_mask_params(&data, frame_index).into());
        }

        Ok(())
    }

    /// Returns whether every frame of an image is present in the sprite atlas.
    #[cfg(any(test, feature = "test-support"))]
    pub fn has_image_atlas_entry(&self, data: &RenderImage) -> bool {
        let accepts_half_floats = self.sprite_atlas.accepts_half_float_images();
        data.frame_count() > 0
            && (0..data.frame_count()).all(|frame_index| {
                self.sprite_atlas
                    .contains(&image_atlas_params(data, frame_index, accepts_half_floats).into())
            })
    }

    /// Add a node to the layout tree for the current frame. Takes the `Style` of the element for which
    /// layout is being requested, along with the layout ids of any children. This method is called during
    /// calls to the [`Element::request_layout`] trait method and enables any element to participate in layout.
    ///
    /// This method should only be called as part of the request_layout or prepaint phase of element drawing.
    #[must_use]
    pub fn request_layout(
        &mut self,
        style: Style,
        children: impl IntoIterator<Item = LayoutId>,
        cx: &mut App,
    ) -> LayoutId {
        self.invalidator.debug_assert_prepaint();

        cx.layout_id_buffer.clear();
        cx.layout_id_buffer.extend(children);
        let rem_size = self.current_rem_size();
        let scale_factor = self.scale_factor();

        let fast_key = crate::fast::layout_key::layout_key(self);
        self.layout_engine.as_mut().unwrap().request_layout(
            fast_key,
            &style,
            rem_size,
            scale_factor,
            &cx.layout_id_buffer,
        )
    }

    /// Add a node to the layout tree for the current frame. Instead of taking a `Style` and children,
    /// this variant takes a function that is invoked during layout so you can use arbitrary logic to
    /// determine the element's size.
    ///
    /// The given closure is invoked at layout time with the known dimensions and available space and
    /// returns a `Size`. It is invoked every frame; see [`Self::request_keyed_measured_layout`] to
    /// keep the measured sizes while what they depend on is unchanged.
    ///
    /// This method should only be called as part of the request_layout or prepaint phase of element drawing.
    pub fn request_measured_layout<F>(&mut self, style: Style, measure: F) -> LayoutId
    where
        F: Fn(Size<Option<Pixels>>, Size<AvailableSpace>, &mut Window, &mut App) -> Size<Pixels>
            + 'static,
    {
        self.request_keyed_measure(
            &style,
            (),
            |_, _| false,
            move |_, known_dimensions, available_space, _, window, cx| {
                measure(known_dimensions, available_space, window, cx)
            },
        )
    }

    /// Like [`Self::request_measured_layout`], but `key` must describe everything the size depends
    /// on besides the known dimensions and available space: while it equals the key the element's
    /// node was last measured with, the sizes measured then can be used without calling `measure`
    /// again, and the node doesn't need to be laid out again.
    ///
    /// Do not pass a constant key such as `()` unless the measure function's result truly never
    /// changes for a given available space; use [`Self::request_measured_layout`] instead.
    ///
    /// This method should only be called as part of the request_layout or prepaint phase of element drawing.
    pub fn request_keyed_measured_layout<K, F>(
        &mut self,
        style: Style,
        key: K,
        measure: F,
    ) -> LayoutId
    where
        K: PartialEq + 'static,
        F: Fn(Size<Option<Pixels>>, Size<AvailableSpace>, &mut Window, &mut App) -> Size<Pixels>
            + 'static,
    {
        self.request_keyed_measure(
            &style,
            key,
            |key, previous| key == previous,
            move |_, known_dimensions, available_space, _, window, cx| {
                measure(known_dimensions, available_space, window, cx)
            },
        )
    }

    /// Like [`Self::request_keyed_measured_layout`], but `reuse` decides whether a key measures
    /// the same as the previous one, and `measure` is given the key and whether this is
    /// the node's final measurement rather than a sizing probe.
    pub(crate) fn request_keyed_measure<K, F>(
        &mut self,
        style: &Style,
        key: K,
        reuse: fn(&mut K, &mut K) -> bool,
        measure: F,
    ) -> LayoutId
    where
        K: 'static,
        F: FnMut(
                &K,
                Size<Option<Pixels>>,
                Size<AvailableSpace>,
                bool,
                &mut Window,
                &mut App,
            ) -> Size<Pixels>
            + 'static,
    {
        self.invalidator.debug_assert_prepaint();

        let rem_size = self.current_rem_size();
        let scale_factor = self.scale_factor();
        let fast_key = crate::fast::layout_key::layout_key(self);
        self.layout_engine.as_mut().unwrap().request_keyed_measure(
            fast_key,
            style,
            rem_size,
            scale_factor,
            key,
            reuse,
            measure,
        )
    }

    /// Drops the layout nodes kept from earlier frames, so the next frame builds its
    /// layout tree from scratch.
    #[cfg(test)]
    pub(crate) fn clear_layout_cache(&mut self) {
        self.layout_engine.as_mut().unwrap().clear_layout_cache();
    }

    /// Compute the layout for the given id within the given available space.
    /// This method is called for its side effect, typically by the framework prior to painting.
    /// After calling it, you can request the bounds of the given layout node id or any descendant.
    ///
    /// This method should only be called as part of the prepaint phase of element drawing.
    pub fn compute_layout(
        &mut self,
        layout_id: LayoutId,
        available_space: Size<AvailableSpace>,
        cx: &mut App,
    ) {
        self.invalidator.debug_assert_prepaint();

        let mut layout_engine = self.layout_engine.take().unwrap();
        layout_engine.compute_layout(layout_id, available_space, self, cx);
        self.layout_engine = Some(layout_engine);
    }

    pub(crate) fn element_padding(&mut self) -> Edges<Pixels> {
        let layout_id = self
            .prepaint_layout_id
            .expect("element padding requires prepaint");
        let scale_factor = self.scale_factor();
        self.layout_engine
            .as_mut()
            .unwrap()
            .snapped_padding(layout_id, scale_factor)
    }

    pub(crate) fn replace_prepaint_layout_id(
        &mut self,
        layout_id: Option<LayoutId>,
    ) -> Option<LayoutId> {
        mem::replace(&mut self.prepaint_layout_id, layout_id)
    }

    /// Obtain the bounds computed for the given LayoutId relative to the window. This method will usually be invoked by
    /// GPUI itself automatically in order to pass your element its `Bounds` automatically.
    ///
    /// This method should only be called as part of element drawing.
    pub fn layout_bounds(&mut self, layout_id: LayoutId) -> Bounds<Pixels> {
        self.invalidator.debug_assert_prepaint();

        let scale_factor = self.scale_factor();
        let mut bounds = self
            .layout_engine
            .as_mut()
            .unwrap()
            .layout_bounds(layout_id, scale_factor)
            .map(Into::into);
        let snapped_offset = self.pixel_snap_point(self.element_offset());
        bounds.origin += snapped_offset;
        bounds
    }

    /// This method should be called during `prepaint`. You can use
    /// the returned [Hitbox] during `paint` or in an event handler
    /// to determine whether the inserted hitbox was the topmost.
    ///
    /// This method should only be called as part of the prepaint phase of element drawing.
    pub fn insert_hitbox(&mut self, bounds: Bounds<Pixels>, behavior: HitboxBehavior) -> Hitbox {
        self.invalidator.debug_assert_prepaint();

        let content_mask = crate::fast::layers::input::hitbox_mask(self);
        let (bounds, content_mask) = self.hitbox_geometry(bounds, content_mask);
        let id = self.next_hitbox_id;
        self.next_hitbox_id = self.next_hitbox_id.next();
        let hitbox = Hitbox {
            id,
            bounds,
            content_mask,
            behavior,
            parent: self.hitbox_parent(),
        };
        self.hitbox_owners.claim(id);
        self.next_frame.hitboxes.push(hitbox.clone());
        crate::fast::composition::record_input(self, id);
        hitbox
    }

    #[allow(missing_docs)]
    pub fn hitbox_layer(&mut self) -> HitboxLayer {
        self.invalidator.debug_assert_prepaint();
        let marker = self.next_hitbox_id;
        self.next_hitbox_id = self.next_hitbox_id.next();
        self.next_frame.hitboxes.push(Hitbox {
            id: marker,
            bounds: Bounds::default(),
            content_mask: ContentMask::default(),
            behavior: HitboxBehavior::Normal,
            parent: self.hitbox_parent(),
        });
        HitboxLayer {
            marker,
            window: self.handle.id,
        }
    }

    fn hitbox_parent(&self) -> Option<HitboxId> {
        self.hitbox_owners.parent()
    }

    fn hitbox_geometry(
        &self,
        bounds: Bounds<Pixels>,
        content_mask: ContentMask<Pixels>,
    ) -> (Bounds<Pixels>, ContentMask<Pixels>) {
        match self.next_frame.scene.paint_transform() {
            Some(transform) => {
                let scale_factor = self.scale_factor();
                (
                    transform.logical_bounds(bounds, scale_factor),
                    transform.logical_content_mask(content_mask, scale_factor),
                )
            }
            None => (bounds, content_mask),
        }
    }

    /// Set a hitbox which will act as a control area of the platform window.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn insert_window_control_hitbox(&mut self, area: WindowControlArea, hitbox: Hitbox) {
        self.invalidator.debug_assert_paint();
        self.next_frame.window_control_hitboxes.push((area, hitbox));
    }

    /// Sets the key context for the current element. This context will be used to translate
    /// keybindings into actions.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn set_key_context(&mut self, context: KeyContext) {
        self.invalidator.debug_assert_paint();
        self.next_frame.dispatch_tree.set_key_context(context);
    }

    /// Sets the focus handle for the current element. This handle will be used to manage focus state
    /// and keyboard event dispatch for the element.
    ///
    /// This method should only be called as part of the prepaint phase of element drawing.
    pub fn set_focus_handle(&mut self, focus_handle: &FocusHandle, _: &App) {
        self.invalidator.debug_assert_prepaint();
        if focus_handle.is_focused(self) {
            self.next_frame.focus = Some(focus_handle.id);
        }
        self.next_frame.dispatch_tree.set_focus_id(focus_handle.id);
    }

    /// Sets the view id for the current element, which will be used to manage view caching.
    ///
    /// This method should only be called as part of element prepaint. We plan on removing this
    /// method eventually when we solve some issues that require us to construct editor elements
    /// directly instead of always using editors via views.
    pub fn set_view_id(&mut self, view_id: EntityId) {
        self.invalidator.debug_assert_prepaint();
        self.next_frame.dispatch_tree.set_view_id(view_id);
    }

    /// Get the entity ID for the currently rendering view
    pub fn current_view(&self) -> EntityId {
        self.invalidator.debug_assert_paint_or_prepaint();
        self.rendered_entity_stack.last().copied().unwrap()
    }

    #[inline]
    pub(crate) fn with_rendered_view<R>(
        &mut self,
        id: EntityId,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.rendered_entity_stack.push(id);
        let result = f(self);
        self.rendered_entity_stack.pop();
        result
    }

    /// Executes the provided function with the specified image cache.
    pub fn with_image_cache<F, R>(&mut self, image_cache: Option<AnyImageCache>, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        if let Some(image_cache) = image_cache {
            self.image_cache_stack.push(image_cache);
            let result = f(self);
            self.image_cache_stack.pop();
            result
        } else {
            f(self)
        }
    }

    /// Sets an input handler, such as [`ElementInputHandler`][element_input_handler], which interfaces with the
    /// platform to receive textual input with proper integration with concerns such
    /// as IME interactions. This handler will be active for the upcoming frame until the following frame is
    /// rendered.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    ///
    /// [element_input_handler]: crate::ElementInputHandler
    pub fn handle_input(
        &mut self,
        focus_handle: &FocusHandle,
        input_handler: impl InputHandler,
        cx: &App,
    ) {
        self.invalidator.debug_assert_paint();

        if focus_handle.is_focused(self) {
            let cx = self.to_async(cx);
            self.next_frame.input_handlers.push(Some(
                PlatformInputHandler::new(cx, Box::new(input_handler)).with_focus(focus_handle.id),
            ));
        }
    }

    /// Notifies native text services that the focused component's text changed.
    ///
    /// Text components should call this after application-driven edits, in addition
    /// to notifying GPUI to redraw. Unfocused or unregistered components are ignored.
    pub fn notify_text_input_changed(&self, focus_handle: &FocusHandle) {
        if self.focused_text_input == Some(focus_handle.id) && focus_handle.is_focused(self) {
            self.platform_window
                .text_input_state_changed(TextInputStateChange::ContentChanged);
        }
    }

    /// Notifies native text services that the focused component's selection changed.
    ///
    /// Text components should call this after application-driven selection changes,
    /// in addition to notifying GPUI to redraw.
    pub fn notify_text_selection_changed(&self, focus_handle: &FocusHandle) {
        if self.focused_text_input == Some(focus_handle.id) && focus_handle.is_focused(self) {
            self.platform_window
                .text_input_state_changed(TextInputStateChange::SelectionChanged);
        }
    }

    /// Forwards the focused input handler's [`TextInputConfiguration`] to the
    /// platform window when it differs from the last forwarded value. With no
    /// input handler the default configuration applies, so a field's
    /// preferences don't outlive its focus.
    fn apply_text_input_configuration(&mut self, cx: &mut App) {
        let configuration = match self.platform_window.take_input_handler() {
            Some(mut input_handler) => {
                let configuration = input_handler.text_input_configuration(self, cx);
                self.platform_window.set_input_handler(input_handler);
                configuration
            }
            None => TextInputConfiguration::default(),
        };
        if self.last_text_input_configuration.as_ref() != Some(&configuration) {
            self.platform_window
                .set_text_input_configuration(configuration.clone());
            self.last_text_input_configuration = Some(configuration);
        }
    }

    /// Register a mouse event listener on the window for the next frame. The type of event
    /// is determined by the first parameter of the given listener. When the next frame is rendered
    /// the listener will be cleared.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn on_mouse_event<Event: MouseEvent>(
        &mut self,
        mut listener: impl FnMut(&Event, DispatchPhase, &mut Window, &mut App) + 'static,
    ) {
        self.invalidator.debug_assert_paint();

        self.next_frame.mouse_listeners.push(Some(AnyMouseListener {
            event_type: TypeId::of::<Event>(),
            callback: self.next_frame.mouse_slots.take(
                move |event: &dyn Any, phase: DispatchPhase, window: &mut Window, cx: &mut App| {
                    if let Some(event) = event.downcast_ref() {
                        listener(event, phase, window, cx)
                    }
                },
            ),
        }));
    }

    /// Register a key event listener on this node for the next frame. The type of event
    /// is determined by the first parameter of the given listener. When the next frame is rendered
    /// the listener will be cleared.
    ///
    /// This is a fairly low-level method, so prefer using event handlers on elements unless you have
    /// a specific need to register a listener yourself.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn on_key_event<Event: KeyEvent>(
        &mut self,
        listener: impl Fn(&Event, DispatchPhase, &mut Window, &mut App) + 'static,
    ) {
        self.invalidator.debug_assert_paint();

        self.next_frame.dispatch_tree.on_key_event(Rc::new(
            move |event: &dyn Any, phase, window: &mut Window, cx: &mut App| {
                if let Some(event) = event.downcast_ref::<Event>() {
                    listener(event, phase, window, cx)
                }
            },
        ));
    }

    /// Register a modifiers changed event listener on the window for the next frame.
    ///
    /// This is a fairly low-level method, so prefer using event handlers on elements unless you have
    /// a specific need to register a global listener.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn on_modifiers_changed(
        &mut self,
        listener: impl Fn(&ModifiersChangedEvent, &mut Window, &mut App) + 'static,
    ) {
        self.invalidator.debug_assert_paint();

        self.next_frame.dispatch_tree.on_modifiers_changed(Rc::new(
            move |event: &ModifiersChangedEvent, window: &mut Window, cx: &mut App| {
                listener(event, window, cx)
            },
        ));
    }

    /// Register a listener to be called when the given focus handle or one of its descendants receives focus.
    /// This does not fire if the given focus handle - or one of its descendants - was previously focused.
    /// Returns a subscription and persists until the subscription is dropped.
    pub fn on_focus_in(
        &mut self,
        handle: &FocusHandle,
        cx: &mut App,
        mut listener: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Subscription {
        let focus_id = handle.id;
        let (subscription, activate) =
            self.new_focus_listener(Box::new(move |event, window, cx| {
                if event.is_focus_in(focus_id) {
                    listener(window, cx);
                }
                true
            }));
        cx.defer(move |_| activate());
        subscription
    }

    /// Register a listener to be called when the given focus handle or one of its descendants loses focus.
    /// Returns a subscription and persists until the subscription is dropped.
    pub fn on_focus_out(
        &mut self,
        handle: &FocusHandle,
        cx: &mut App,
        mut listener: impl FnMut(FocusOutEvent, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        let focus_id = handle.id;
        let (subscription, activate) =
            self.new_focus_listener(Box::new(move |event, window, cx| {
                if let Some(blurred_id) = event.previous_focus_path.last().copied()
                    && event.is_focus_out(focus_id)
                {
                    let event = FocusOutEvent {
                        blurred: WeakFocusHandle {
                            id: blurred_id,
                            handles: Arc::downgrade(&cx.focus_handles),
                        },
                    };
                    listener(event, window, cx)
                }
                true
            }));
        cx.defer(move |_| activate());
        subscription
    }

    fn reset_cursor_style(&self, cx: &mut App) {
        // Set the cursor only if we're the active window.
        if self.is_window_hovered() {
            // A drag can start before the next paint records its cursor in the frame.
            let style = cx
                .active_drag_cursor_style()
                .or_else(|| self.rendered_frame.cursor_style(self))
                .unwrap_or(CursorStyle::Arrow);
            cx.platform.set_cursor_style(style);
        }
    }

    /// Dispatch a given keystroke as though the user had typed it.
    /// You can create a keystroke with Keystroke::parse("").
    pub fn dispatch_keystroke(&mut self, keystroke: Keystroke, cx: &mut App) -> bool {
        let keystroke = keystroke.with_simulated_ime();
        let result = self.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        if !result.propagate {
            return true;
        }

        if let Some(input) = keystroke.key_char
            && let Some(mut input_handler) = self.platform_window.take_input_handler()
        {
            input_handler.dispatch_input(&input, self, cx);
            self.platform_window.set_input_handler(input_handler);
            return true;
        }

        false
    }

    /// Return a key binding string for an action, to display in the UI. Uses the highest precedence
    /// binding for the action (last binding added to the keymap).
    pub fn keystroke_text_for(&self, action: &dyn Action, cx: &App) -> String {
        self.highest_precedence_binding_for_action(action)
            .map(|binding| {
                binding
                    .keystrokes()
                    .iter()
                    .map(|keystroke| keystroke.display(cx.platform_info().os).to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_else(|| action.name().to_string())
    }

    /// Dispatch a mouse, keyboard, or touch event on the window.
    pub fn dispatch_event(&mut self, event: PlatformInput, cx: &mut App) -> DispatchEventResult {
        let _input = self
            .invalidator
            .scope_input(&event, &self.frame_presented_observers);
        let result = self.dispatch_scoped_event(event, cx);
        self.recover_stalled_frames(cx);
        result
    }

    fn owed_present(&self) -> Option<u64> {
        (self.invalidator.is_dirty() || self.owes_present).then_some(self.presents_submitted)
    }

    pub(crate) fn recover_stalled_frames(&mut self, cx: &App) {
        let owed = self.owed_present();
        let now = cx.background_executor().now();
        let threshold = crate::fast::misc::frame_stall::threshold(self.refresh_interval(cx));
        if self.frame_stall.decide(owed, now, threshold)
            != crate::fast::misc::frame_stall::Decision::Restart
        {
            return;
        }
        let restarted = self.platform_window.recover_frame_source();
        self.frame_stall.restarted(restarted, now);
        if restarted {
            self.refresh();
            self.invalidator.wake_platform();
        }
    }

    fn note_submitted(&mut self) {
        self.presents_submitted = self.presents_submitted.wrapping_add(1);
        self.owes_present = false;
    }

    #[profiling::function]
    fn dispatch_scoped_event(&mut self, event: PlatformInput, cx: &mut App) -> DispatchEventResult {
        if matches!(event, PlatformInput::MouseDown(_)) {
            MOUSE_DOWN_SERIAL.with(|serial| serial.set(serial.get().wrapping_add(1)));
        }
        if let Some(result) = crate::fast::beyond_window::outside_press::dispatch(self, &event, cx)
        {
            return result;
        }
        #[cfg(feature = "profiler")]
        self.window_profiler.begin_input(event.kind_name());
        let frame_demand_before = self.invalidator.frame_demand();
        let interactive_input = drives_interactive_motion(&event)
            || (cx.active_drag.is_some() && matches!(event, PlatformInput::MouseMove(_)));
        // Track input modality for focus-visible styling and hover suppression.
        // Hover is suppressed during keyboard modality so that keyboard navigation
        // doesn't show hover highlights on the item under the mouse cursor.
        let old_modality = self.last_input_modality;
        self.last_input_modality = match &event {
            PlatformInput::KeyDown(_) => InputModality::Keyboard,
            PlatformInput::MouseMove(_)
            | PlatformInput::MouseDown(_)
            | PlatformInput::FileDrop(_) => InputModality::Mouse,
            PlatformInput::Touch(_) => InputModality::Touch,
            _ => self.last_input_modality,
        };
        if self.last_input_modality != old_modality {
            cx.ambient_changed::<crate::fast::dependencies::ambient::InputModality>();
            self.request_redraw();
        }

        let ambient = crate::fast::dependencies::AmbientInput::of(self);
        // Handlers may set this to false by calling `stop_propagation`.
        cx.propagate_event = true;
        // Handlers may set this to true by calling `prevent_default`.
        self.default_prevented = false;

        let replayed_drag = self.pointer_exited && self.replays_last_drag(&event);
        self.note_drag_move(&event);

        let event = match event {
            // Track the mouse position with our own state, since accessing the platform
            // API for the mouse position can only occur on the main thread.
            PlatformInput::MouseMove(mouse_move) => {
                if !replayed_drag {
                    self.track_pointer(mouse_move.position);
                }
                self.modifiers = mouse_move.modifiers;
                PlatformInput::MouseMove(mouse_move)
            }
            PlatformInput::MouseDown(mouse_down) => {
                self.track_pointer(mouse_down.position);
                self.modifiers = mouse_down.modifiers;
                PlatformInput::MouseDown(mouse_down)
            }
            PlatformInput::MouseUp(mouse_up) => {
                self.track_pointer(mouse_up.position);
                self.modifiers = mouse_up.modifiers;
                PlatformInput::MouseUp(mouse_up)
            }
            PlatformInput::MousePressure(mouse_pressure) => {
                self.track_pointer(mouse_pressure.position);
                self.modifiers = mouse_pressure.modifiers;
                PlatformInput::MousePressure(mouse_pressure)
            }
            PlatformInput::MouseExited(mouse_exited) => {
                self.modifiers = mouse_exited.modifiers;
                self.pointer_exits = self.pointer_exits.wrapping_add(1);
                PlatformInput::MouseExited(mouse_exited)
            }
            PlatformInput::ModifiersChanged(modifiers_changed) => {
                self.modifiers = modifiers_changed.modifiers;
                self.capslock = modifiers_changed.capslock;
                PlatformInput::ModifiersChanged(modifiers_changed)
            }
            PlatformInput::Scroll(scroll_wheel) => {
                self.track_pointer(scroll_wheel.position);
                self.modifiers = scroll_wheel.modifiers;
                PlatformInput::Scroll(scroll_wheel)
            }
            PlatformInput::Pinch(pinch) => {
                self.track_pointer(pinch.position);
                self.modifiers = pinch.modifiers;
                PlatformInput::Pinch(pinch)
            }
            // Translate dragging and dropping of external files from the operating system
            // to internal drag and drop events.
            PlatformInput::FileDrop(file_drop) => match file_drop {
                FileDropEvent::Entered { position, paths } => {
                    self.track_pointer(position);
                    let source_window = self.handle.window_id();
                    if !cx.restore_platform_drag(source_window) && cx.active_drag.is_none() {
                        cx.active_drag = Some(AnyDrag {
                            value: Arc::new(paths.clone()),
                            view: cx.new(|_| paths).into(),
                            cursor_offset: position,
                            cursor_style: None,
                            external_payload_source: None,
                            external_payload_over_native_views: false,
                            source_window: None,
                        });
                    }
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    })
                }
                FileDropEvent::ItemsEntered { position, items } => {
                    self.track_pointer(position);
                    let source_window = self.handle.window_id();
                    if !cx.restore_platform_drag(source_window) && cx.active_drag.is_none() {
                        cx.active_drag = Some(items.into_drag(position, cx));
                    }
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    })
                }
                FileDropEvent::Pending { position } => {
                    self.track_pointer(position);
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    })
                }
                FileDropEvent::Submit { position } => {
                    cx.activate(true);
                    self.track_pointer(position);
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    })
                }
                FileDropEvent::Exited => {
                    if !cx.hand_restored_drag_to_platform(self.handle.window_id()) {
                        cx.active_drag.take();
                    }
                    self.refresh();
                    PlatformInput::FileDrop(FileDropEvent::Exited)
                }
                FileDropEvent::Ended => {
                    cx.end_platform_drag(self.handle.window_id());
                    self.refresh();
                    PlatformInput::FileDrop(FileDropEvent::Ended)
                }
            },
            PlatformInput::Touch(touch) => PlatformInput::Touch(touch),
            PlatformInput::LongPress(long_press) => {
                self.track_pointer(if long_press.phase == crate::TouchPhase::Started {
                    long_press.start_position
                } else {
                    long_press.position
                });
                if long_press.phase == crate::TouchPhase::Started {
                    self.long_press_capture = None;
                }
                PlatformInput::LongPress(long_press)
            }
            PlatformInput::TouchDrag(touch_drag) => {
                self.track_pointer(touch_drag.start_position);
                PlatformInput::TouchDrag(touch_drag)
            }
            PlatformInput::BackGesture(back) => {
                self.track_pointer(back.start_position);
                PlatformInput::BackGesture(back)
            }
            PlatformInput::KeySequenceInterrupted => {
                self.pending_modifier.saw_other_input = true;
                self.clear_pending_keystrokes(cx);
                self.key_sequence_interruptions
                    .clone()
                    .retain(|callback| callback(self, cx));
                event
            }
            PlatformInput::KeyDown(_) | PlatformInput::KeyUp(_) => event,
        };
        crate::fast::dependencies::AmbientInput::stamp_changes(ambient, self, cx);
        crate::fast::layers::input::before_dispatch(self, cx, &event);

        let native_target = crate::fast::composition::event_target(self, &event);
        if native_target.is_some()
            && matches!(
                event,
                PlatformInput::MouseDown(_) | PlatformInput::MouseUp(_)
            )
        {
            self.cancel_control_click(cx);
        }
        if let Some(any_mouse_event) = event.mouse_event() {
            if any_mouse_event.is::<crate::MouseDownEvent>() {
                self.last_key_down_held = None;
            }
            self.dispatch_mouse_event(any_mouse_event, cx);
            if any_mouse_event.is::<crate::MouseExitEvent>() {
                self.leave_pointer();
            }
        } else if let Some(any_key_event) = event.keyboard_event() {
            if let Some(key_down) = any_key_event.downcast_ref::<KeyDownEvent>() {
                self.last_key_down_held = Some(key_down.is_held);
            }
            self.dispatch_key_event(any_key_event, cx);
        } else if let Some(touch_event) = event.touch_event() {
            self.dispatch_touch_event(touch_event, cx);
        }
        crate::fast::composition::dispatch_native(
            self,
            &event,
            native_target,
            &mut cx.propagate_event,
        );
        crate::fast::layers::wheel::end_dispatch(self, cx);
        if let PlatformInput::LongPress(long_press) = &event {
            match long_press.phase {
                crate::TouchPhase::Started if !self.default_prevented => {
                    self.long_press_capture = None;
                }
                crate::TouchPhase::Ended | crate::TouchPhase::Cancelled => {
                    self.long_press_capture = None;
                }
                crate::TouchPhase::Started | crate::TouchPhase::Moved => {}
            }
        }

        // Must run after the move is dispatched: the platform owns the gesture afterwards, so this
        // is the last chance for drag listeners to see the pointer leave and reset their state.
        self.promote_external_drag_to_platform(&event, cx);

        let caused_invalidation = self.invalidator.frame_demand() != frame_demand_before;
        if caused_invalidation && interactive_input {
            let mut tracker = self.input_rate_tracker.borrow_mut();
            tracker.record_input();
            tracker.hold_interactive_for(INTERACTIVE_INPUT_HOLD);
        }
        #[cfg(feature = "profiler")]
        self.window_profiler.end_input(caused_invalidation);

        DispatchEventResult {
            propagate: cx.propagate_event,
            default_prevented: self.default_prevented,
            invalidated: caused_invalidation,
        }
    }

    fn promote_external_drag_to_platform(&mut self, event: &PlatformInput, cx: &mut App) {
        let PlatformInput::MouseMove(mouse_move) = event else {
            return;
        };
        if mouse_move.pressed_button != Some(MouseButton::Left) {
            return;
        }
        self.offer_drag_to_platform_at(mouse_move.position, cx);
    }

    /// Offers the active drag to the platform again where the pointer is now, as a mouse move
    /// there would. A drag registered with
    /// [`crate::Interactivity::external_file_drag_payload`] whose files weren't ready when the
    /// pointer left the window or reached a native view calls this once they are, so it is handed
    /// over without waiting for the pointer to move.
    pub fn offer_active_drag_to_platform(&mut self, cx: &mut App) {
        let position = self.mouse_position();
        self.offer_drag_to_platform_at(position, cx);
    }

    fn hand_drag_to_platform_on_activation_change(&mut self, active: bool, cx: &mut App) {
        let source_window = self.handle.window_id();
        if active {
            let owns_active_drag = cx
                .active_drag
                .as_ref()
                .is_some_and(|drag| drag.source_window == Some(source_window));
            if !owns_active_drag {
                self.drag_outlived_activation = None;
            } else if !self.platform_window.primary_mouse_button_held() {
                self.drag_outlived_activation = None;
                cx.stop_active_drag(self);
            }
            return;
        }
        self.drag_outlived_activation = None;
        let Some(drag) = cx.active_drag.as_ref().filter(|drag| {
            drag.external_payload_source.is_some() && drag.source_window == Some(source_window)
        }) else {
            return;
        };
        self.drag_outlived_activation = Some(drag.view.entity_id());
        self.offer_active_drag_to_platform(cx);
    }

    fn offer_drag_to_platform_at(&mut self, position: Point<Pixels>, cx: &mut App) {
        let Some(drag) = cx
            .active_drag
            .as_ref()
            .filter(|drag| drag.external_payload_source.is_some())
        else {
            return;
        };
        let leaves_over_native_views = drag.external_payload_over_native_views;
        let outlived_activation = self.drag_outlived_activation == Some(drag.view.entity_id());
        let leaves_anywhere = outlived_activation && !self.active.get();
        if !self.platform_window.can_start_external_drag() {
            return;
        }
        if outlived_activation && !self.platform_window.primary_mouse_button_held() {
            self.drag_outlived_activation = None;
            cx.stop_active_drag(self);
            return;
        }
        if !leaves_anywhere
            && Bounds::new(Point::default(), self.viewport_size).contains(&position)
            && !(leaves_over_native_views && self.hit_test_native_view(position).is_some())
        {
            return;
        }
        let Some(mut payload_source) = cx
            .active_drag
            .as_mut()
            .and_then(|drag| drag.external_payload_source.take())
        else {
            return;
        };
        let Some(payload) = payload_source(self, cx) else {
            if leaves_over_native_views && let Some(drag) = cx.active_drag.as_mut() {
                drag.external_payload_source = Some(payload_source);
            } else if leaves_anywhere {
                self.drag_outlived_activation = None;
                cx.stop_active_drag(self);
            }
            return;
        };
        if !self.platform_window.start_external_drag(&payload) {
            if leaves_anywhere {
                self.drag_outlived_activation = None;
                cx.stop_active_drag(self);
            }
            return;
        }
        if cx.hand_active_drag_to_platform(self.handle.window_id()) {
            self.refresh();
        }
    }

    /// Whether recognized touch pans may use the platform's predicted touch
    /// positions ([`TouchEvent::predicted_position`]) to compensate for input
    /// latency. Defaults to true.
    pub fn touch_prediction_enabled(&self) -> bool {
        self.touch_prediction_enabled
    }

    /// Sets whether recognized touch pans may use the platform's predicted
    /// touch positions. Disabling drops [`TouchEvent::predicted_position`]
    /// before gesture recognition, so pans track only raw touch positions.
    pub fn set_touch_prediction_enabled(&mut self, enabled: bool) {
        self.touch_prediction_enabled = enabled;
    }

    /// Runs the portable gesture recognizer over a raw touch event and
    /// dispatches whatever it resolves (scroll steps, synthesized taps)
    /// through the ordinary mouse-event path.
    fn dispatch_touch_event(&mut self, event: &TouchEvent, cx: &mut App) {
        let mut event = event.clone();
        if !self.touch_prediction_enabled {
            event.predicted_position = None;
        }
        let now = cx.background_executor().now();
        let recognized_gestures = self.touch_gestures.handle_event(&event, now);
        if event.phase == crate::TouchPhase::Started
            && let Some(touch_drag) = self.touch_gestures.offer_touch_drag(event.id)
        {
            self.dispatch_recognized_touch_gesture(touch_drag, cx);
        }
        if event.phase == crate::TouchPhase::Started
            && self.touch_gestures.pending_long_press(now).is_some()
        {
            self.long_press_capture = None;
        }
        let mut tapped = false;
        for gesture in recognized_gestures {
            tapped |= matches!(gesture, RecognizedTouchGesture::Tap { .. });
            self.dispatch_recognized_touch_gesture(gesture, cx);
        }
        if event.phase == crate::TouchPhase::Started {
            self.schedule_long_press_timer(cx);
        } else if self.touch_gestures.pending_long_press(now).is_none() {
            self.long_press_timer.take();
        }
        // The platform's touch-release handler may inspect the input handler
        // as soon as this dispatch returns (the web platform decides virtual
        // keyboard visibility there, inside the user gesture). Input handlers
        // are registered during draw, so draw now to make them reflect any
        // focus change the tap just caused.
        if tapped && self.invalidator.is_dirty() {
            self.draw(cx).clear(cx);
        }
        if self.touch_gestures.has_momentum() {
            self.schedule_touch_momentum_tick();
        }
    }

    fn dispatch_momentum_gesture(&mut self, gesture: RecognizedTouchGesture, cx: &mut App) {
        let stays_out = self.pointer_exited;
        self.dispatch_recognized_touch_gesture(gesture, cx);
        if stays_out {
            self.keep_pointer_out();
        }
    }

    fn dispatch_recognized_touch_gesture(&mut self, gesture: RecognizedTouchGesture, cx: &mut App) {
        match gesture {
            RecognizedTouchGesture::Scroll(scroll_wheel) => {
                self.track_pointer(scroll_wheel.position);
                cx.propagate_event = true;
                self.dispatch_mouse_event(&scroll_wheel, cx);
            }
            RecognizedTouchGesture::Tap { down, up } => {
                self.track_pointer(up.position);
                cx.propagate_event = true;
                self.dispatch_mouse_event(&down, cx);
                cx.propagate_event = true;
                self.dispatch_mouse_event(&up, cx);
            }
            RecognizedTouchGesture::TouchDrag(touch_drag) => {
                self.track_pointer(touch_drag.start_position);
                cx.propagate_event = true;
                self.default_prevented = false;
                let started = touch_drag.phase == crate::TouchPhase::Started;
                self.dispatch_mouse_event(&touch_drag, cx);
                if started {
                    self.touch_gestures
                        .resolve_touch_drag(self.default_prevented);
                }
            }
            RecognizedTouchGesture::LongPress(long_press) => {
                self.track_pointer(if long_press.phase == crate::TouchPhase::Started {
                    long_press.start_position
                } else {
                    long_press.position
                });
                cx.propagate_event = true;
                self.default_prevented = false;
                let started = long_press.phase == crate::TouchPhase::Started;
                let ended = matches!(
                    long_press.phase,
                    crate::TouchPhase::Ended | crate::TouchPhase::Cancelled
                );
                self.dispatch_mouse_event(&long_press, cx);
                if started {
                    let claimed = self.default_prevented;
                    self.touch_gestures.resolve_long_press(claimed);
                    if !claimed {
                        self.long_press_capture = None;
                    }
                }
                if ended {
                    self.long_press_capture = None;
                }
            }
        }
    }

    fn schedule_long_press_timer(&mut self, cx: &mut App) {
        self.long_press_timer.take();
        let Some((touch_id, duration)) = self
            .touch_gestures
            .pending_long_press(cx.background_executor().now())
        else {
            return;
        };
        self.long_press_timer = Some(self.spawn(cx, async move |cx| {
            cx.background_executor.timer(duration).await;
            cx.update(move |window, cx| {
                window.long_press_timer.take();
                if let Some(gesture) = window.touch_gestures.offer_long_press(touch_id) {
                    window.dispatch_recognized_touch_gesture(gesture, cx);
                }
            })
            .with_context(|| {
                format!(
                    "handling long-press timer for window {:?}",
                    cx.window_handle().window_id()
                )
            })
            .log_err();
        }));
    }

    fn schedule_touch_momentum_tick(&mut self) {
        self.on_next_frame(|window, cx| {
            if let Some(gesture) = window
                .touch_gestures
                .tick_momentum(cx.background_executor().now())
            {
                window.dispatch_momentum_gesture(gesture, cx);
            }
            if window.touch_gestures.has_momentum() {
                window.schedule_touch_momentum_tick();
            }
        });
    }

    fn dispatch_mouse_event(&mut self, event: &dyn Any, cx: &mut App) {
        crate::fast::dependencies::read_pointer(self);
        self.mouse_hit_test = self.pointer_hit_test(&self.rendered_frame);
        let drag_frame_owed = cx.active_drag.is_some()
            && (event.is::<MouseMoveEvent>() || event.is::<MouseUpEvent>())
            && self.invalidator.is_dirty();

        #[cfg(any(feature = "inspector", debug_assertions))]
        if self.is_inspector_picking(cx) {
            self.reset_cursor_style(cx);
            self.handle_inspector_mouse_event(event, cx);
            // When inspector is picking, all other mouse handling is skipped.
            return;
        }

        let mut mouse_listeners = mem::take(&mut self.rendered_frame.mouse_listeners);
        let event_type = event.type_id();

        // Capture phase, events bubble from back to front. Handlers for this phase are used for
        // special purposes, such as detecting events outside of a given Bounds.
        for listener in &mut mouse_listeners {
            let listener = listener.as_mut().unwrap();
            if listener.event_type != event_type {
                continue;
            }
            listener(event, DispatchPhase::Capture, self, cx);
            if !cx.propagate_event {
                break;
            }
        }

        // Bubble phase, where most normal handlers do their work.
        if crate::fast::composition::bubble_mouse(self, event, cx) {
            for listener in mouse_listeners.iter_mut().rev() {
                let listener = listener.as_mut().unwrap();
                if listener.event_type != event_type {
                    continue;
                }
                listener(event, DispatchPhase::Bubble, self, cx);
                if !cx.propagate_event {
                    break;
                }
            }
        }

        self.rendered_frame.mouse_listeners = mouse_listeners;

        if cx.active_drag.is_some() {
            if event.is::<MouseMoveEvent>() {
                self.request_redraw();
            } else if event.is::<MouseUpEvent>() {
                cx.active_drag = None;
                cx.ambient_changed::<crate::fast::dependencies::ambient::ActiveDrag>();
                self.request_redraw();
            }
        }
        if drag_frame_owed {
            self.invalidator.wake_platform();
        }

        // Auto-release pointer capture on mouse up
        if event.is::<MouseUpEvent>() && self.captured_hitbox.is_some() {
            self.captured_hitbox = None;
        }

        // Runs after the listeners so that a drag they start takes effect in this event. Resolving
        // the cursor any earlier would briefly select whatever is under the pointer instead.
        self.reset_cursor_style(cx);
    }

    // If modifiers are not excessive (e.g. AltGr), and the input handler is accepting text input,
    // we prefer the text input over bindings.
    fn input_preference(&mut self, event: &dyn Any, cx: &mut App) -> InputPreference {
        let prefer_character_input = event
            .downcast_ref::<KeyDownEvent>()
            .is_some_and(|key_down_event| key_down_event.prefer_character_input);
        if !prefer_character_input {
            return InputPreference::KeyBindings;
        }
        let Some(mut input_handler) = self.platform_window.take_input_handler() else {
            return InputPreference::KeyBindings;
        };
        let accepts_text_input = input_handler.accepts_text_input(self, cx);
        self.platform_window.set_input_handler(input_handler);
        if accepts_text_input {
            InputPreference::CharacterInput
        } else {
            InputPreference::KeyBindings
        }
    }

    #[allow(missing_docs)]
    pub fn last_key_down_held(&self) -> Option<bool> {
        self.last_key_down_held
    }

    fn dispatch_key_event(&mut self, event: &dyn Any, cx: &mut App) {
        if self.invalidator.is_dirty() {
            self.draw(cx).clear(cx);
        }

        let node_id = self.focus_node_id_in_rendered_frame(self.focus);
        let dispatch_path = self.rendered_frame.dispatch_tree.dispatch_path(node_id);

        let mut keystroke: Option<Keystroke> = None;

        if let Some(event) = event.downcast_ref::<ModifiersChangedEvent>() {
            if event.modifiers.number_of_modifiers() == 0
                && self.pending_modifier.modifiers.number_of_modifiers() == 1
                && !self.pending_modifier.saw_other_input
            {
                let key = match self.pending_modifier.modifiers {
                    modifiers if modifiers.shift => Some("shift"),
                    modifiers if modifiers.control => Some("control"),
                    modifiers if modifiers.alt => Some("alt"),
                    modifiers if modifiers.platform => Some("platform"),
                    modifiers if modifiers.function => Some("function"),
                    _ => None,
                };
                if let Some(key) = key {
                    keystroke = Some(Keystroke {
                        key: key.to_string(),
                        key_char: None,
                        modifiers: Modifiers::default(),
                        shift_consumed: false,
                    });
                }
            }

            if self.pending_modifier.modifiers.number_of_modifiers() == 0
                && event.modifiers.number_of_modifiers() == 1
            {
                self.pending_modifier.saw_other_input = false
            } else if event.modifiers.number_of_modifiers() > 1 {
                self.pending_modifier.saw_other_input = true
            }
            self.pending_modifier.modifiers = event.modifiers
        } else if let Some(key_down_event) = event.downcast_ref::<KeyDownEvent>() {
            self.pending_modifier.saw_other_input = true;
            keystroke = Some(key_down_event.keystroke.clone());
            if key_down_event.keystroke.key_char.is_some()
                && matches!(
                    cx.cursor_hide_mode,
                    CursorHideMode::OnTyping | CursorHideMode::OnTypingAndAction
                )
            {
                cx.platform.hide_cursor_until_mouse_moves();
            }
        }

        let Some(keystroke) = keystroke else {
            self.finish_dispatch_key_event(
                event,
                None,
                InputPreference::KeyBindings,
                dispatch_path,
                self.context_stack(),
                cx,
            );
            return;
        };

        let input_preference = self.input_preference(event, cx);

        let is_held = event
            .downcast_ref::<KeyDownEvent>()
            .is_some_and(|key_down| key_down.is_held);
        cx.propagate_event = true;
        self.dispatch_keystroke_interceptors(
            &keystroke,
            input_preference,
            self.context_stack(),
            is_held,
            cx,
        );
        if !cx.propagate_event {
            self.finish_dispatch_key_event(
                event,
                Some(&keystroke),
                input_preference,
                dispatch_path,
                self.context_stack(),
                cx,
            );
            return;
        }

        let mut currently_pending = self.pending_input.take().unwrap_or_default();
        if currently_pending.focus.is_some() && currently_pending.focus != self.focus {
            currently_pending = PendingInput::default();
        }

        let match_result = self.rendered_frame.dispatch_tree.dispatch_key(
            currently_pending.keystrokes,
            keystroke.clone(),
            &dispatch_path,
        );

        if !match_result.to_replay.is_empty() {
            self.replay_pending_input(match_result.to_replay, cx);
            cx.propagate_event = true;
        }

        if !match_result.pending.is_empty() {
            let previous_timeout = currently_pending.timeout.take();
            currently_pending.keystrokes = match_result.pending;
            currently_pending.focus = self.focus;

            let text_input_requires_timeout = event
                .downcast_ref::<KeyDownEvent>()
                .filter(|key_down| key_down.keystroke.key_char.is_some())
                .and_then(|_| self.platform_window.take_input_handler())
                .map_or(false, |mut input_handler| {
                    let accepts = input_handler.accepts_text_input(self, cx);
                    self.platform_window.set_input_handler(input_handler);
                    accepts
                });

            let standalone_modifier = matches!(currently_pending.keystrokes.as_slice(), [keystroke] if keystroke.is_modifier_key());
            let needs_timeout = previous_timeout.is_some()
                || match_result.pending_has_binding
                || text_input_requires_timeout
                || standalone_modifier;
            currently_pending.timeout = if needs_timeout {
                match previous_timeout {
                    Some(mut timeout) if timeout.is_paused() => {
                        timeout.reset_duration(PENDING_INPUT_TIMEOUT);
                        Some(timeout)
                    }
                    previous_timeout => {
                        drop(previous_timeout);
                        Some(self.new_pending_input_timeout(PENDING_INPUT_TIMEOUT, cx))
                    }
                }
            } else {
                None
            };
            self.pending_input = Some(currently_pending);
            self.pending_input_changed(cx);
            cx.propagate_event = false;
            return;
        }

        // Interceptors or replayed actions may have changed whether the input handler accepts text.
        let input_preference = self.input_preference(event, cx);
        if input_preference == InputPreference::KeyBindings {
            for binding in match_result.bindings {
                self.dispatch_action_on_node(node_id, binding.action.as_ref(), cx);
                if !cx.propagate_event {
                    self.dispatch_keystroke_observers(
                        &keystroke,
                        input_preference,
                        Some(binding.action.as_ref()),
                        match_result.context_stack,
                        cx,
                    );
                    self.pending_input_changed(cx);
                    return;
                }
            }
        }

        self.finish_dispatch_key_event(
            event,
            Some(&keystroke),
            input_preference,
            dispatch_path,
            match_result.context_stack,
            cx,
        );
        self.pending_input_changed(cx);
    }

    fn new_pending_input_timeout(&self, duration: Duration, cx: &App) -> PendingInputTimeout {
        let (started_at, task) = self.start_pending_input_timeout(duration, cx);
        PendingInputTimeout {
            duration,
            remaining: duration,
            state: PendingInputTimeoutState::Running { started_at, task },
        }
    }

    fn start_pending_input_timeout(&self, remaining: Duration, cx: &App) -> (Instant, Task<()>) {
        let started_at = cx.background_executor().now();
        let task = self.spawn(cx, async move |cx| {
            cx.background_executor.timer(remaining).await;
            cx.update(move |window, cx| window.flush_pending_input(cx))
                .with_context(|| {
                    format!(
                        "handling pending input timeout for window {:?}",
                        cx.window_handle().window_id()
                    )
                })
                .log_err();
        });
        (started_at, task)
    }

    /// Ends a pending multi-key binding as its timeout does, dispatching what
    /// the keys pressed so far are bound to on their own.
    fn flush_pending_input(&mut self, cx: &mut App) {
        let Some(currently_pending) = self
            .pending_input
            .take()
            .filter(|pending| pending.focus == self.focus)
        else {
            return;
        };

        let node_id = self.focus_node_id_in_rendered_frame(self.focus);
        let dispatch_path = self.rendered_frame.dispatch_tree.dispatch_path(node_id);

        let to_replay = self
            .rendered_frame
            .dispatch_tree
            .flush_dispatch(currently_pending.keystrokes, &dispatch_path);

        self.pending_input_changed(cx);
        self.replay_pending_input(to_replay, cx)
    }

    fn finish_dispatch_key_event(
        &mut self,
        event: &dyn Any,
        recognized_keystroke: Option<&Keystroke>,
        input_preference: InputPreference,
        dispatch_path: SmallVec<[DispatchNodeId; 32]>,
        context_stack: Vec<KeyContext>,
        cx: &mut App,
    ) {
        self.dispatch_key_down_up_event(event, &dispatch_path, cx);
        if !cx.propagate_event {
            return;
        }

        self.dispatch_modifiers_changed_event(event, &dispatch_path, cx);
        if !cx.propagate_event {
            return;
        }

        if let Some(keystroke) = recognized_keystroke {
            self.dispatch_keystroke_observers(keystroke, input_preference, None, context_stack, cx);
        }
    }

    pub(crate) fn pending_input_changed(&mut self, cx: &mut App) {
        self.pending_input_observers
            .clone()
            .retain(|callback| callback(self, cx));
    }

    fn defer_pending_input_changed(&self, cx: &mut App) {
        // Avoid re-entrant entity updates by deferring observer notifications to the end of the
        // current effect cycle, and only for this window.
        let window_handle = self.handle;
        cx.defer(move |cx| {
            window_handle
                .update(cx, |_, window, cx| {
                    window.pending_input_changed(cx);
                })
                .ok();
        });
    }

    fn dispatch_key_down_up_event(
        &mut self,
        event: &dyn Any,
        dispatch_path: &SmallVec<[DispatchNodeId; 32]>,
        cx: &mut App,
    ) {
        // Capture phase
        for node_id in dispatch_path {
            let node = self.rendered_frame.dispatch_tree.node(*node_id);

            for key_listener in node.key_listeners.clone() {
                key_listener(event, DispatchPhase::Capture, self, cx);
                if !cx.propagate_event {
                    return;
                }
            }
        }

        // Bubble phase
        for node_id in dispatch_path.iter().rev() {
            // Handle low level key events
            let node = self.rendered_frame.dispatch_tree.node(*node_id);
            for key_listener in node.key_listeners.clone() {
                key_listener(event, DispatchPhase::Bubble, self, cx);
                if !cx.propagate_event {
                    return;
                }
            }
        }
    }

    fn dispatch_modifiers_changed_event(
        &mut self,
        event: &dyn Any,
        dispatch_path: &SmallVec<[DispatchNodeId; 32]>,
        cx: &mut App,
    ) {
        let Some(event) = event.downcast_ref::<ModifiersChangedEvent>() else {
            return;
        };
        for node_id in dispatch_path.iter().rev() {
            let node = self.rendered_frame.dispatch_tree.node(*node_id);
            for listener in node.modifiers_changed_listeners.clone() {
                listener(event, self, cx);
                if !cx.propagate_event {
                    return;
                }
            }
        }
    }

    /// Determine whether a potential multi-stroke key binding is in progress on this window.
    pub fn has_pending_keystrokes(&self) -> bool {
        self.pending_input().is_some()
    }

    #[cfg(test)]
    pub(crate) fn pending_input_is_none(&self) -> bool {
        self.pending_input.is_none()
    }

    pub(crate) fn clear_pending_keystrokes(&mut self, cx: &mut App) {
        if self.pending_input.take().is_some() {
            self.defer_pending_input_changed(cx);
        }
    }

    #[allow(missing_docs)]
    pub fn on_key_sequence_interrupted(
        &self,
        mut callback: impl FnMut(&mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.key_sequence_interruptions
            .insert(Box::new(move |window, cx| {
                callback(window, cx);
                true
            }))
    }

    /// Returns pending input that can still complete a multi-stroke key binding. Input left over
    /// from a previous focus can never complete one.
    pub fn pending_input(&self) -> Option<PendingInputStatus<'_>> {
        self.pending_input
            .as_ref()
            .filter(|pending_input| pending_input.focus == self.focus)
            .map(|pending_input| PendingInputStatus {
                keystrokes: pending_input.keystrokes.as_slice(),
                timeout: pending_input
                    .timeout
                    .as_ref()
                    .map(PendingInputTimeout::status),
            })
    }

    /// Pauses or resumes the current pending input timeout on behalf of `owner`.
    ///
    /// A paused timeout resumes automatically if `owner` is released. Returns whether the timeout
    /// state changed. A timeout paused by one owner cannot be resumed by another.
    pub fn set_pending_input_timeout_paused<T: 'static>(
        &mut self,
        owner: &Entity<T>,
        paused: bool,
        cx: &mut App,
    ) -> bool {
        let owner_id = owner.entity_id();
        if !paused {
            return self.resume_pending_input_timeout(owner_id, cx);
        }

        let timeout = self
            .pending_input
            .as_ref()
            .filter(|pending_input| pending_input.focus == self.focus)
            .and_then(|pending_input| pending_input.timeout.as_ref());
        let Some(timeout) = timeout else {
            return false;
        };
        if timeout.is_paused() {
            return false;
        }

        let release_subscription = self.observe_release(owner, cx, move |_, window, cx| {
            window.resume_pending_input_timeout(owner_id, cx);
        });
        let now = cx.background_executor().now();
        let changed = self
            .pending_input
            .as_mut()
            .filter(|pending_input| pending_input.focus == self.focus)
            .and_then(|pending_input| pending_input.timeout.as_mut())
            .is_some_and(|timeout| {
                timeout.pause(
                    PendingInputTimeoutPause {
                        owner_id,
                        _release_subscription: release_subscription,
                    },
                    now,
                )
            });

        if changed {
            self.defer_pending_input_changed(cx);
        }
        changed
    }

    fn resume_pending_input_timeout(&mut self, owner_id: EntityId, cx: &mut App) -> bool {
        let Some(remaining) = self
            .pending_input
            .as_ref()
            .and_then(|pending_input| pending_input.timeout.as_ref())
            .filter(|timeout| timeout.pause_owner_id() == Some(owner_id))
            .map(|timeout| timeout.remaining)
        else {
            return false;
        };

        let (started_at, task) = self.start_pending_input_timeout(remaining, cx);
        let changed = self
            .pending_input
            .as_mut()
            .and_then(|pending_input| pending_input.timeout.as_mut())
            .is_some_and(|timeout| timeout.resume(owner_id, started_at, task));

        if changed {
            self.defer_pending_input_changed(cx);
        }
        changed
    }

    /// Returns the currently pending input keystrokes that might result in a multi-stroke key binding.
    pub fn pending_input_keystrokes(&self) -> Option<&[Keystroke]> {
        self.pending_input()
            .map(|pending_input| pending_input.keystrokes())
    }

    fn replay_pending_input(&mut self, replays: SmallVec<[Replay; 1]>, cx: &mut App) {
        let node_id = self.focus_node_id_in_rendered_frame(self.focus);
        let dispatch_path = self.rendered_frame.dispatch_tree.dispatch_path(node_id);

        'replay: for replay in replays {
            let event = KeyDownEvent {
                keystroke: replay.keystroke.clone(),
                is_held: false,
                prefer_character_input: true,
            };

            cx.propagate_event = true;
            for binding in replay.bindings {
                self.dispatch_action_on_node(node_id, binding.action.as_ref(), cx);
                if !cx.propagate_event {
                    self.dispatch_keystroke_observers(
                        &replay.keystroke,
                        InputPreference::KeyBindings,
                        Some(binding.action.as_ref()),
                        Vec::default(),
                        cx,
                    );
                    continue 'replay;
                }
            }

            self.dispatch_key_down_up_event(&event, &dispatch_path, cx);
            if !cx.propagate_event {
                continue 'replay;
            }
            if let Some(input) = replay.keystroke.key_char.as_ref().cloned()
                && let Some(mut input_handler) = self.platform_window.take_input_handler()
            {
                input_handler.dispatch_input(&input, self, cx);
                self.platform_window.set_input_handler(input_handler)
            }
        }
    }

    fn focus_node_id_in_rendered_frame(&self, focus_id: Option<FocusId>) -> DispatchNodeId {
        focus_id
            .and_then(|focus_id| {
                self.rendered_frame
                    .dispatch_tree
                    .focusable_node_id(focus_id)
            })
            .unwrap_or_else(|| self.rendered_frame.dispatch_tree.root_node_id())
    }

    fn dispatch_action_on_node(
        &mut self,
        node_id: DispatchNodeId,
        action: &dyn Action,
        cx: &mut App,
    ) {
        self.dispatch_action_on_node_inner(node_id, action, cx);

        if !cx.propagate_event
            && cx.cursor_hide_mode == CursorHideMode::OnTypingAndAction
            && self.last_input_was_keyboard()
        {
            cx.platform.hide_cursor_until_mouse_moves();
        }
    }

    fn dispatch_action_on_node_inner(
        &mut self,
        node_id: DispatchNodeId,
        action: &dyn Action,
        cx: &mut App,
    ) {
        let dispatch_path = self.rendered_frame.dispatch_tree.dispatch_path(node_id);

        // Capture phase for global actions.
        cx.propagate_event = true;
        if let Some(mut global_listeners) = cx
            .global_action_listeners
            .remove(&action.as_any().type_id())
        {
            for listener in &global_listeners {
                #[cfg(feature = "profiler")]
                self.window_profiler.begin_action_handler(action, cx);
                listener(action.as_any(), DispatchPhase::Capture, cx);
                #[cfg(feature = "profiler")]
                self.window_profiler.end_action_handler();
                if !cx.propagate_event {
                    break;
                }
            }

            global_listeners.extend(
                cx.global_action_listeners
                    .remove(&action.as_any().type_id())
                    .unwrap_or_default(),
            );

            cx.global_action_listeners
                .insert(action.as_any().type_id(), global_listeners);
        }

        if !cx.propagate_event {
            return;
        }

        // Capture phase for window actions.
        for node_id in &dispatch_path {
            let node = self.rendered_frame.dispatch_tree.node(*node_id);
            for DispatchActionListener {
                action_type,
                listener,
            } in node.action_listeners.clone()
            {
                let any_action = action.as_any();
                if action_type == any_action.type_id() {
                    #[cfg(feature = "profiler")]
                    self.window_profiler.begin_action_handler(action, cx);
                    listener(any_action, DispatchPhase::Capture, self, cx);
                    #[cfg(feature = "profiler")]
                    self.window_profiler.end_action_handler();

                    if !cx.propagate_event {
                        return;
                    }
                }
            }
        }

        // Bubble phase for window actions.
        for node_id in dispatch_path.iter().rev() {
            let node = self.rendered_frame.dispatch_tree.node(*node_id);
            for DispatchActionListener {
                action_type,
                listener,
            } in node.action_listeners.clone()
            {
                let any_action = action.as_any();
                if action_type == any_action.type_id() {
                    cx.propagate_event = false; // Actions stop propagation by default during the bubble phase
                    #[cfg(feature = "profiler")]
                    self.window_profiler.begin_action_handler(action, cx);
                    listener(any_action, DispatchPhase::Bubble, self, cx);
                    #[cfg(feature = "profiler")]
                    self.window_profiler.end_action_handler();

                    if !cx.propagate_event {
                        return;
                    }
                }
            }
        }

        // Bubble phase for global actions.
        if let Some(mut global_listeners) = cx
            .global_action_listeners
            .remove(&action.as_any().type_id())
        {
            for listener in global_listeners.iter().rev() {
                cx.propagate_event = false; // Actions stop propagation by default during the bubble phase

                #[cfg(feature = "profiler")]
                self.window_profiler.begin_action_handler(action, cx);
                listener(action.as_any(), DispatchPhase::Bubble, cx);
                #[cfg(feature = "profiler")]
                self.window_profiler.end_action_handler();
                if !cx.propagate_event {
                    break;
                }
            }

            global_listeners.extend(
                cx.global_action_listeners
                    .remove(&action.as_any().type_id())
                    .unwrap_or_default(),
            );

            cx.global_action_listeners
                .insert(action.as_any().type_id(), global_listeners);
        }
    }

    /// Register the given handler to be invoked whenever the global of the given type
    /// is updated.
    pub fn observe_global<G: Global>(
        &mut self,
        cx: &mut App,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Subscription {
        let window_handle = self.handle;
        let subscription = crate::fast::observers::observe_global(
            cx,
            TypeId::of::<G>(),
            Box::new(move |cx| {
                window_handle
                    .update(cx, |_, window, cx| f(window, cx))
                    .is_ok()
            }),
        );
        subscription
    }

    /// Focus the current window and bring it to the foreground at the platform level.
    pub fn activate_window(&self) {
        self.platform_window.activate();
    }

    #[allow(missing_docs)]
    pub fn activate_window_with_token(&self, token: Option<&str>) {
        if let Some(token) = token {
            self.platform_window.activate_with_token(token);
        } else {
            self.activate_window();
        }
    }

    /// Requests that the operating system draw attention to this window.
    pub fn request_attention(&self) {
        self.platform_window.request_attention();
    }

    /// Minimize the current window at the platform level.
    pub fn minimize_window(&self) {
        self.platform_window.minimize();
    }

    /// Toggle full screen status on the current window at the platform level.
    pub fn toggle_fullscreen(&self) {
        self.platform_window.toggle_fullscreen();
    }

    /// Toggle simple (borderless) fullscreen, where the window covers the entire
    /// screen including the menu bar and, on notched displays, the area around the
    /// notch. Unlike [`Window::toggle_fullscreen`], this does not move the window
    /// into its own Mission Control space. Only has an effect on macOS.
    pub fn toggle_simple_fullscreen(&self) {
        self.platform_window.toggle_simple_fullscreen();
    }

    /// Updates the IME panel position suggestions for languages like japanese, chinese.
    pub fn invalidate_character_coordinates(&self) {
        self.on_next_frame(|window, cx| {
            if let Some(mut input_handler) = window.platform_window.take_input_handler() {
                if let Some(bounds) = input_handler.selected_bounds(window, cx) {
                    window.platform_window.update_ime_position(bounds);
                }
                window.platform_window.set_input_handler(input_handler);
            }
        });
    }

    /// Present a platform dialog.
    /// The provided message will be presented, along with buttons for each answer.
    /// When a button is clicked, the returned Receiver will receive the index of the clicked button.
    pub fn prompt<T>(
        &mut self,
        level: PromptLevel,
        message: &str,
        detail: Option<&str>,
        answers: &[T],
        cx: &mut App,
    ) -> oneshot::Receiver<usize>
    where
        T: Clone + Into<PromptButton>,
    {
        let prompt_builder = cx.prompt_builder.take();
        let Some(prompt_builder) = prompt_builder else {
            unreachable!("Re-entrant window prompting is not supported by GPUI");
        };

        let answers = answers
            .iter()
            .map(|answer| answer.clone().into())
            .collect::<Vec<_>>();

        let receiver = match &prompt_builder {
            PromptBuilder::Default => self
                .platform_window
                .prompt(level, message, detail, &answers)
                .unwrap_or_else(|| {
                    self.build_custom_prompt(&prompt_builder, level, message, detail, &answers, cx)
                }),
            PromptBuilder::Custom(_) => {
                self.build_custom_prompt(&prompt_builder, level, message, detail, &answers, cx)
            }
        };

        cx.prompt_builder = Some(prompt_builder);

        receiver
    }

    fn build_custom_prompt(
        &mut self,
        prompt_builder: &PromptBuilder,
        level: PromptLevel,
        message: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
        cx: &mut App,
    ) -> oneshot::Receiver<usize> {
        let (sender, receiver) = oneshot::channel();
        let handle = PromptHandle::new(sender);
        let handle = (prompt_builder)(level, message, detail, answers, handle, self, cx);
        self.prompt = Some(handle);
        receiver
    }

    #[allow(missing_docs)]
    pub fn prompt_with_view<V: Prompt + Render>(
        &mut self,
        view: Entity<V>,
        cx: &mut App,
    ) -> oneshot::Receiver<usize> {
        let (sender, receiver) = oneshot::channel();
        let handle = PromptHandle::new(sender).with_view(view, self, cx);
        self.prompt = Some(handle);
        receiver
    }

    /// Returns whether a prompt rendered by GPUI is currently active in this window.
    ///
    /// This is only true for prompts rendered in the window (see
    /// [`App::set_prompt_builder`]), not for platform-native prompt dialogs.
    pub fn has_active_prompt(&self) -> bool {
        self.prompt.is_some()
    }

    #[allow(missing_docs)]
    pub fn active_prompt_id(&self) -> Option<EntityId> {
        self.prompt
            .as_ref()
            .map(|prompt| prompt.view.any_view().entity_id())
    }

    #[allow(missing_docs)]
    pub fn dismiss_prompt(&mut self, id: EntityId, cx: &mut App) {
        if self.active_prompt_id() == Some(id)
            && let Some(prompt) = self.prompt.take()
        {
            if let Some(previous) = prompt.previous_focus {
                self.focus(&previous, cx);
            }
            self.refresh();
        }
    }

    /// Returns the current context stack.
    pub fn context_stack(&self) -> Vec<KeyContext> {
        let node_id = self.focus_node_id_in_rendered_frame(self.focus);
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        dispatch_tree
            .dispatch_path(node_id)
            .iter()
            .filter_map(move |&node_id| dispatch_tree.node(node_id).context.clone())
            .collect()
    }

    /// Returns all available actions for the focused element.
    pub fn available_actions(&self, cx: &App) -> Vec<Box<dyn Action>> {
        let node_id = self.focus_node_id_in_rendered_frame(self.focus);
        let mut actions = self.rendered_frame.dispatch_tree.available_actions(node_id);
        for action_type in cx.global_action_listeners.keys() {
            if let Err(ix) = actions.binary_search_by_key(action_type, |a| a.as_any().type_id()) {
                let action = cx.actions.build_action_type(action_type).ok();
                if let Some(action) = action {
                    actions.insert(ix, action);
                }
            }
        }
        actions
    }

    /// Returns key bindings that invoke an action on the currently focused element. Bindings are
    /// returned in the order they were added. For display, the last binding should take precedence.
    pub fn bindings_for_action(&self, action: &dyn Action) -> Vec<KeyBinding> {
        self.rendered_frame
            .dispatch_tree
            .bindings_for_action(action, &self.rendered_frame.dispatch_tree.context_stack)
    }

    /// Returns the highest precedence key binding that invokes an action on the currently focused
    /// element. This is more efficient than getting the last result of `bindings_for_action`.
    pub fn highest_precedence_binding_for_action(&self, action: &dyn Action) -> Option<KeyBinding> {
        self.rendered_frame
            .dispatch_tree
            .highest_precedence_binding_for_action(
                action,
                &self.rendered_frame.dispatch_tree.context_stack,
            )
    }

    /// Returns the key bindings for an action in a context.
    pub fn bindings_for_action_in_context(
        &self,
        action: &dyn Action,
        context: KeyContext,
    ) -> Vec<KeyBinding> {
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        dispatch_tree.bindings_for_action(action, &[context])
    }

    /// Returns the highest precedence key binding for an action in a context. This is more
    /// efficient than getting the last result of `bindings_for_action_in_context`.
    pub fn highest_precedence_binding_for_action_in_context(
        &self,
        action: &dyn Action,
        context: KeyContext,
    ) -> Option<KeyBinding> {
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        dispatch_tree.highest_precedence_binding_for_action(action, &[context])
    }

    /// Returns any bindings that would invoke an action on the given focus handle if it were
    /// focused. Bindings are returned in the order they were added. For display, the last binding
    /// should take precedence.
    pub fn bindings_for_action_in(
        &self,
        action: &dyn Action,
        focus_handle: &FocusHandle,
    ) -> Vec<KeyBinding> {
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        let Some(context_stack) = self.context_stack_for_focus_handle(focus_handle) else {
            return vec![];
        };
        dispatch_tree.bindings_for_action(action, &context_stack)
    }

    /// Returns the highest precedence key binding that would invoke an action on the given focus
    /// handle if it were focused. This is more efficient than getting the last result of
    /// `bindings_for_action_in`.
    pub fn highest_precedence_binding_for_action_in(
        &self,
        action: &dyn Action,
        focus_handle: &FocusHandle,
    ) -> Option<KeyBinding> {
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        let context_stack = self.context_stack_for_focus_handle(focus_handle)?;
        dispatch_tree.highest_precedence_binding_for_action(action, &context_stack)
    }

    /// Find the bindings that can follow the current input sequence for the current context stack.
    pub fn possible_bindings_for_input(&self, input: &[Keystroke]) -> Vec<KeyBinding> {
        self.rendered_frame
            .dispatch_tree
            .possible_next_bindings_for_input(input, &self.context_stack())
    }

    fn context_stack_for_focus_handle(
        &self,
        focus_handle: &FocusHandle,
    ) -> Option<Vec<KeyContext>> {
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        let node_id = dispatch_tree.focusable_node_id(focus_handle.id)?;
        let context_stack: Vec<_> = dispatch_tree
            .dispatch_path(node_id)
            .into_iter()
            .filter_map(|node_id| dispatch_tree.node(node_id).context.clone())
            .collect();
        Some(context_stack)
    }

    /// Returns a generic event listener that invokes the given listener with the view and context associated with the given view handle.
    pub fn listener_for<T: 'static, E>(
        &self,
        view: &Entity<T>,
        f: impl Fn(&mut T, &E, &mut Window, &mut Context<T>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let view = view.downgrade();
        move |e: &E, window: &mut Window, cx: &mut App| {
            view.update(cx, |view, cx| f(view, e, window, cx)).ok();
        }
    }

    /// Returns a generic handler that invokes the given handler with the view and context associated with the given view handle.
    pub fn handler_for<E: 'static, Callback: Fn(&mut E, &mut Window, &mut Context<E>) + 'static>(
        &self,
        entity: &Entity<E>,
        f: Callback,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let entity = entity.downgrade();
        move |window: &mut Window, cx: &mut App| {
            entity.update(cx, |entity, cx| f(entity, window, cx)).ok();
        }
    }

    /// Register a callback that can interrupt the closing of the current window based the returned boolean.
    /// If the callback returns false, the window won't be closed.
    pub fn on_window_should_close(
        &self,
        cx: &App,
        f: impl Fn(&mut Window, &mut App) -> bool + 'static,
    ) {
        let mut cx = self.to_async(cx);
        self.platform_window.on_should_close(Box::new(move || {
            cx.update(|window, cx| f(window, cx)).unwrap_or(true)
        }))
    }

    /// Register an action listener on this node for the next frame. The type of action
    /// is determined by the first parameter of the given listener. When the next frame is rendered
    /// the listener will be cleared.
    ///
    /// This is a fairly low-level method, so prefer using action handlers on elements unless you have
    /// a specific need to register a listener yourself.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn on_action(
        &mut self,
        action_type: TypeId,
        listener: impl Fn(&dyn Any, DispatchPhase, &mut Window, &mut App) + 'static,
    ) {
        self.invalidator.debug_assert_paint();

        self.next_frame
            .dispatch_tree
            .on_action(action_type, Rc::new(listener));
    }

    /// Register a capturing action listener on this node for the next frame if the condition is true.
    /// The type of action is determined by the first parameter of the given listener. When the next
    /// frame is rendered the listener will be cleared.
    ///
    /// This is a fairly low-level method, so prefer using action handlers on elements unless you have
    /// a specific need to register a listener yourself.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn on_action_when(
        &mut self,
        condition: bool,
        action_type: TypeId,
        listener: impl Fn(&dyn Any, DispatchPhase, &mut Window, &mut App) + 'static,
    ) {
        self.invalidator.debug_assert_paint();

        if condition {
            self.next_frame
                .dispatch_tree
                .on_action(action_type, Rc::new(listener));
        }
    }

    /// Read information about the GPU backing this window.
    /// Currently returns None on Mac and Windows.
    pub fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.platform_window.gpu_specs()
    }

    /// Perform titlebar double-click action.
    /// This is macOS specific.
    pub fn titlebar_double_click(&self) {
        self.platform_window
            .titlebar_double_click(self.is_resizable, self.is_minimizable);
    }

    /// Gets the window's title at the platform level.
    /// This is macOS specific.
    pub fn window_title(&self) -> String {
        self.platform_window.get_title()
    }

    /// Returns a list of all tabbed windows and their titles.
    /// This is macOS specific.
    pub fn tabbed_windows(&self) -> Option<Vec<SystemWindowTab>> {
        self.platform_window.tabbed_windows()
    }

    /// Returns the tab bar visibility.
    /// This is macOS specific.
    pub fn tab_bar_visible(&self) -> bool {
        self.platform_window.tab_bar_visible()
    }

    /// Merges all open windows into a single tabbed window.
    /// This is macOS specific.
    pub fn merge_all_windows(&self) {
        self.platform_window.merge_all_windows()
    }

    /// Moves the tab to a new containing window.
    /// This is macOS specific.
    pub fn move_tab_to_new_window(&self) {
        self.platform_window.move_tab_to_new_window()
    }

    /// Shows or hides the window tab overview.
    /// This is macOS specific.
    pub fn toggle_window_tab_overview(&self) {
        self.platform_window.toggle_window_tab_overview()
    }

    /// Sets the tabbing identifier for the window.
    /// This is macOS specific.
    pub fn set_tabbing_identifier(&self, tabbing_identifier: Option<String>) {
        self.platform_window
            .set_tabbing_identifier(tabbing_identifier)
    }

    /// Request the OS to play an alert sound. On some platforms this is associated
    /// with the window, for others it's just a simple global function call.
    pub fn play_system_bell(&self) {
        self.platform_window.play_system_bell()
    }

    /// Returns whether accessibility support is enabled for this window.
    ///
    /// This is false when the app was created with [`crate::Application::new_inaccessible`].
    /// Unlike [`Self::is_a11y_active`], this does not depend on whether assistive
    /// technology is currently connected, so it can be used to gate subscriptions
    /// that are only needed for accessibility.
    pub fn is_a11y_enabled(&self) -> bool {
        self.a11y.is_enabled()
    }

    /// Returns whether accessibility features are active for this frame,
    /// i.e. whether assistive technology (such as a screen reader) is
    /// connected and an accessibility tree is being built.
    ///
    /// Use this to skip computing data during rendering that is only
    /// observable through the accessibility tree. When accessibility is
    /// activated, a redraw is forced, so gated work is recomputed before the
    /// next tree update is sent to the platform.
    ///
    /// See the [accessibility guide](crate::_accessibility) for an overview.
    pub fn is_a11y_active(&self) -> bool {
        self.a11y.is_active()
    }

    /// Debug representation of the last frame's accessibility information.
    pub fn debug_a11y_tree_json(&self) -> Option<String> {
        crate::fast::a11y::debug_tree_json(self)
    }

    /// Turns the accessibility tree on for this window as if assistive
    /// technology had connected, so tests can read what it would see.
    #[cfg(any(test, feature = "test-support"))]
    pub fn activate_a11y_for_tests(&mut self) {
        self.a11y.activate_for_tests();
        self.refresh();
    }

    /// Clickable elements in the last frame that have no accessibility node,
    /// with where they were built.
    #[cfg(any(test, feature = "test-support"))]
    pub fn a11y_unspoken_clickables_for_tests(&self) -> Vec<String> {
        self.a11y.unspoken_clickables().to_vec()
    }

    /// The last accessibility tree update sent for this window.
    #[cfg(any(test, feature = "test-support"))]
    pub fn a11y_tree_for_tests(&self) -> Option<accesskit::TreeUpdate> {
        self.a11y.last_tree_update().cloned()
    }

    /// Performs an accessibility action on a node, as assistive technology would.
    #[cfg(all(any(test, feature = "test-support"), not(target_family = "wasm")))]
    pub fn perform_a11y_action_for_tests(
        &mut self,
        node: accesskit::NodeId,
        action: accesskit::Action,
        cx: &mut App,
    ) {
        self.handle_a11y_action(
            accesskit::ActionRequest {
                action,
                target_tree: accesskit::TreeId::ROOT,
                target_node: node,
                data: None,
            },
            cx,
        );
    }

    /// Register a listener for an accessibility action on a specific node.
    /// The listener will be called when a screen reader requests the given
    /// action on the node identified by `node_id`.
    ///
    /// See the [accessibility guide](crate::_accessibility) for an overview.
    pub fn on_a11y_action(
        &mut self,
        node_id: accesskit::NodeId,
        action: accesskit::Action,
        listener: impl FnMut(Option<&accesskit::ActionData>, &mut Window, &mut App) + 'static,
    ) {
        crate::fast::a11y::A11yLog::action(&mut self.a11y.nodes.fast, node_id, action);
        self.a11y
            .action_listeners
            .entry(node_id)
            .or_default()
            .push((action, Box::new(listener)));
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn handle_a11y_action(&mut self, request: accesskit::ActionRequest, cx: &mut App) {
        // Take listeners out temporarily so the closures can borrow Window
        // mutably, then restore them afterward.
        if let Some(mut listeners) = self.a11y.action_listeners.remove(&request.target_node) {
            let extra_data = request.data.as_ref();
            let mut matched = false;
            for (action, listener) in &mut listeners {
                if *action == request.action {
                    listener(extra_data, self, cx);
                    matched = true;
                }
            }
            self.a11y
                .action_listeners
                .insert(request.target_node, listeners);
            if matched {
                return;
            }
        }

        if let Some(owner) = self.a11y.owner_of_synthetic(request.target_node) {
            self.handle_a11y_action(
                accesskit::ActionRequest {
                    target_node: owner,
                    ..request
                },
                cx,
            );
            return;
        }

        // Fall back to built-in action handling.
        match request.action {
            accesskit::Action::Click => {
                if let Some(center) = crate::fast::a11y::click_position(self, request.target_node) {
                    let mouse_down = PlatformInput::MouseDown(crate::MouseDownEvent {
                        button: MouseButton::Left,
                        position: center,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                        first_mouse: false,
                    });
                    let mouse_up = PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: center,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    });
                    self.dispatch_event(mouse_down, cx);
                    self.dispatch_event(mouse_up, cx);
                }
            }
            accesskit::Action::Focus => {
                if let Some(focus_id) = self.a11y.focus_ids.get(&request.target_node).copied()
                    && let Some(handle) = FocusHandle::for_id(focus_id, &cx.focus_handles)
                {
                    self.focus(&handle, cx);
                }
            }
            accesskit::Action::Blur => {
                self.blur(cx);
            }
            _ => {
                log::debug!(
                    "Unhandled a11y action: {:?} on {:?}",
                    request.action,
                    request.target_node
                );
            }
        }
    }

    /// Toggles the inspector mode on this window.
    #[cfg(any(feature = "inspector", debug_assertions))]
    pub fn toggle_inspector(&mut self, cx: &mut App) {
        self.inspector = match self.inspector {
            None => Some(cx.new(|_| Inspector::new())),
            Some(_) => {
                self.rendered_frame.next_inspector_instance_ids = FxHashMap::default();
                self.rendered_frame.inspector_hitboxes = FxHashMap::default();
                self.next_frame.next_inspector_instance_ids = FxHashMap::default();
                self.next_frame.inspector_hitboxes = FxHashMap::default();
                None
            }
        };
        self.refresh();
    }

    /// Returns true if the window is in inspector mode.
    pub fn is_inspector_picking(&self, _cx: &App) -> bool {
        #[cfg(any(feature = "inspector", debug_assertions))]
        {
            if let Some(inspector) = &self.inspector {
                return inspector.read(_cx).is_picking();
            }
        }
        false
    }

    /// Executes the provided function with mutable access to an inspector state.
    #[cfg(any(feature = "inspector", debug_assertions))]
    pub fn with_inspector_state<T: 'static, R>(
        &mut self,
        inspector_id: Option<&crate::InspectorElementId>,
        cx: &mut App,
        f: impl FnOnce(&mut Option<T>, &mut Self) -> R,
    ) -> Option<R> {
        let inspector_id = inspector_id?;
        let inspector = self.inspector.as_ref()?;
        if inspector.read(cx).active_element_id() != Some(inspector_id) {
            return None;
        }
        let inspector = inspector.clone();
        Some(inspector.update(cx, |inspector, _cx| {
            inspector.with_active_element_state(self, f)
        }))
    }

    #[cfg(any(feature = "inspector", debug_assertions))]
    pub(crate) fn inspector_enabled(&self) -> bool {
        self.inspector.is_some()
    }

    #[cfg(any(feature = "inspector", debug_assertions))]
    pub(crate) fn build_inspector_element_id(
        &mut self,
        path: crate::InspectorElementPath,
    ) -> crate::InspectorElementId {
        self.invalidator.debug_assert_paint_or_prepaint();
        let path = Rc::new(path);
        let next_instance_id = self
            .next_frame
            .next_inspector_instance_ids
            .entry(path.clone())
            .or_insert(0);
        let instance_id = *next_instance_id;
        *next_instance_id += 1;
        crate::InspectorElementId { path, instance_id }
    }

    #[cfg(any(feature = "inspector", debug_assertions))]
    fn prepaint_inspector(&mut self, inspector_width: Pixels, cx: &mut App) -> Option<AnyElement> {
        if let Some(inspector) = self.inspector.take() {
            let mut inspector_element = AnyView::from(inspector.clone()).into_any_element();
            inspector_element.prepaint_as_root(
                point(self.viewport_size.width - inspector_width, px(0.0)),
                size(inspector_width, self.viewport_size.height).into(),
                self,
                cx,
            );
            self.inspector = Some(inspector);
            Some(inspector_element)
        } else {
            None
        }
    }

    #[cfg(any(feature = "inspector", debug_assertions))]
    fn paint_inspector(&mut self, inspector_element: Option<AnyElement>, cx: &mut App) {
        if let Some(mut inspector_element) = inspector_element {
            inspector_element.paint(self, cx);
        };
    }

    /// Registers a hitbox that can be used for inspector picking mode, allowing users to select and
    /// inspect UI elements by clicking on them.
    #[cfg(any(feature = "inspector", debug_assertions))]
    pub fn insert_inspector_hitbox(
        &mut self,
        hitbox_id: HitboxId,
        inspector_id: Option<&crate::InspectorElementId>,
        cx: &App,
    ) {
        self.invalidator.debug_assert_paint_or_prepaint();
        if !self.is_inspector_picking(cx) {
            return;
        }
        if let Some(inspector_id) = inspector_id {
            self.next_frame
                .inspector_hitboxes
                .insert(hitbox_id, inspector_id.clone());
        }
    }

    #[cfg(any(feature = "inspector", debug_assertions))]
    fn paint_inspector_hitbox(&mut self, cx: &App) {
        if let Some(inspector) = self.inspector.as_ref() {
            let inspector = inspector.read(cx);
            if let Some((hitbox_id, _)) = self.hovered_inspector_hitbox(inspector, &self.next_frame)
                && let Some(hitbox) = self
                    .next_frame
                    .hitboxes
                    .iter()
                    .find(|hitbox| hitbox.id == hitbox_id)
            {
                self.paint_quad(crate::fill(hitbox.bounds, crate::rgba(0x61afef4d)));
            }
        }
    }

    #[cfg(any(feature = "inspector", debug_assertions))]
    fn handle_inspector_mouse_event(&mut self, event: &dyn Any, cx: &mut App) {
        let Some(inspector) = self.inspector.clone() else {
            return;
        };
        if event.downcast_ref::<MouseMoveEvent>().is_some() {
            inspector.update(cx, |inspector, _cx| {
                if let Some((_, inspector_id)) =
                    self.hovered_inspector_hitbox(inspector, &self.rendered_frame)
                {
                    inspector.hover(inspector_id, self);
                }
            });
        } else if event.downcast_ref::<crate::MouseDownEvent>().is_some() {
            inspector.update(cx, |inspector, _cx| {
                if let Some((_, inspector_id)) =
                    self.hovered_inspector_hitbox(inspector, &self.rendered_frame)
                {
                    inspector.select(inspector_id, self);
                }
            });
        } else if let Some(event) = event.downcast_ref::<crate::ScrollEvent>() {
            // This should be kept in sync with SCROLL_LINES in x11 platform.
            const SCROLL_LINES: f32 = 3.0;
            const SCROLL_PIXELS_PER_LAYER: f32 = 36.0;
            let delta_y = event
                .delta
                .pixel_delta(px(SCROLL_PIXELS_PER_LAYER / SCROLL_LINES))
                .y;
            inspector.update(cx, |inspector, _cx| {
                if let Some(depth) = inspector.pick_depth.as_mut() {
                    *depth += f32::from(delta_y) / SCROLL_PIXELS_PER_LAYER;
                    let max_depth = self.mouse_hit_test.ids.len() as f32 - 0.5;
                    if *depth < 0.0 {
                        *depth = 0.0;
                    } else if *depth > max_depth {
                        *depth = max_depth;
                    }
                    if let Some((_, inspector_id)) =
                        self.hovered_inspector_hitbox(inspector, &self.rendered_frame)
                    {
                        inspector.set_active_element_id(inspector_id, self);
                    }
                }
            });
        }
    }

    #[cfg(any(feature = "inspector", debug_assertions))]
    fn hovered_inspector_hitbox(
        &self,
        inspector: &Inspector,
        frame: &Frame,
    ) -> Option<(HitboxId, crate::InspectorElementId)> {
        if let Some(pick_depth) = inspector.pick_depth {
            let depth = (pick_depth as i64).try_into().unwrap_or(0);
            let max_skipped = self.mouse_hit_test.ids.len().saturating_sub(1);
            let skip_count = (depth as usize).min(max_skipped);
            for hitbox_id in self.mouse_hit_test.ids.iter().skip(skip_count) {
                if let Some(inspector_id) = frame.inspector_hitboxes.get(hitbox_id) {
                    return Some((*hitbox_id, inspector_id.clone()));
                }
            }
        }
        None
    }

    /// For testing: set the current modifier keys state.
    /// This does not generate any events.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_modifiers(&mut self, modifiers: Modifiers) {
        self.modifiers = modifiers;
    }

    /// For testing: simulate a mouse move event to the given position.
    /// This dispatches the event through the normal event handling path,
    /// which will trigger hover states and tooltips.
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_mouse_move(&mut self, position: Point<Pixels>, cx: &mut App) {
        let event = PlatformInput::MouseMove(MouseMoveEvent {
            position,
            modifiers: self.modifiers,
            pressed_button: None,
        });
        let _ = self.dispatch_event(event, cx);
    }

    #[inline(never)]
    fn take_element_state(
        &mut self,
        global_id: &GlobalElementId,
        state_type: TypeId,
    ) -> ((GlobalElementId, TypeId), Option<ElementStateBox>) {
        let key = (global_id.clone(), state_type);
        self.next_frame.accessed_element_states.push(key.clone());
        let state = self
            .next_frame
            .element_states
            .remove(&key)
            .or_else(|| self.rendered_frame.element_states.remove(&key));
        (key, state)
    }

    #[inline(never)]
    fn insert_element_state(
        &mut self,
        key: (GlobalElementId, TypeId),
        state: ElementStateBox,
    ) -> Option<ElementStateBox> {
        self.next_frame.element_states.insert(key, state)
    }

    #[inline(never)]
    fn observe_keyed_state<S: 'static>(state: &Entity<S>, current_view: EntityId, cx: &mut App) {
        cx.observe(state, move |_, cx| {
            cx.notify(current_view);
        })
        .detach();
    }
}

// #[derive(Clone, Copy, Eq, PartialEq, Hash)]
slotmap::new_key_type! {
    /// A unique identifier for a window.
    pub struct WindowId;
}

impl WindowId {
    /// Converts this window ID to a `u64`.
    pub fn as_u64(&self) -> u64 {
        self.0.as_ffi()
    }
}

impl From<u64> for WindowId {
    fn from(value: u64) -> Self {
        WindowId(slotmap::KeyData::from_ffi(value))
    }
}

/// A handle to a window with a specific root view type.
/// Note that this does not keep the window alive on its own.
#[derive(Deref, DerefMut)]
pub struct WindowHandle<V> {
    #[deref]
    #[deref_mut]
    pub(crate) any_handle: AnyWindowHandle,
    state_type: PhantomData<fn(V) -> V>,
}

impl<V> Debug for WindowHandle<V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowHandle")
            .field("any_handle", &self.any_handle.id.as_u64())
            .finish()
    }
}

impl<V: 'static + Render> WindowHandle<V> {
    /// Creates a new handle from a window ID.
    /// This does not check if the root type of the window is `V`.
    pub fn new(id: WindowId) -> Self {
        WindowHandle {
            any_handle: AnyWindowHandle {
                id,
                state_type: TypeId::of::<V>(),
                root_entity_type_name: std::any::type_name::<V>(),
            },
            state_type: PhantomData,
        }
    }

    /// Get the root view out of this window.
    ///
    /// This will fail if the window is closed or if the root view's type does not match `V`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn root<C>(&self, cx: &mut C) -> Result<Entity<V>>
    where
        C: AppContext,
    {
        cx.update_window(self.any_handle, |root_view, _, _| {
            root_view
                .downcast::<V>()
                .map_err(|_| anyhow!("the type of the window's root view has changed"))
        })?
    }

    /// Updates the root view of this window.
    ///
    /// This will fail if the window has been closed or if the root view's type does not match
    #[track_caller]
    pub fn update<C, R>(
        &self,
        cx: &mut C,
        update: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
    ) -> Result<R>
    where
        C: AppContext,
    {
        cx.update_window(self.any_handle, |root_view, window, cx| {
            let view = root_view
                .downcast::<V>()
                .map_err(|_| anyhow!("the type of the window's root view has changed"))?;

            Ok(view.update(cx, |view, cx| update(view, window, cx)))
        })?
    }

    /// Read the root view out of this window.
    ///
    /// This will fail if the window is closed or if the root view's type does not match `V`.
    pub fn read<'a>(&self, cx: &'a App) -> Result<&'a V> {
        let x = cx
            .windows
            .get(self.id)
            .and_then(|window| {
                window
                    .as_deref()
                    .and_then(|window| window.root.clone())
                    .map(|root_view| root_view.downcast::<V>())
            })
            .context("window not found")?
            .map_err(|_| anyhow!("the type of the window's root view has changed"))?;

        Ok(x.read(cx))
    }

    /// Read the root view out of this window, with a callback
    ///
    /// This will fail if the window is closed or if the root view's type does not match `V`.
    pub fn read_with<C, R>(&self, cx: &C, read_with: impl FnOnce(&V, &App) -> R) -> Result<R>
    where
        C: AppContext,
    {
        cx.read_window(self, |root_view, cx| read_with(root_view.read(cx), cx))
    }

    /// Read the root view pointer off of this window.
    ///
    /// This will fail if the window is closed or if the root view's type does not match `V`.
    pub fn entity<C>(&self, cx: &C) -> Result<Entity<V>>
    where
        C: AppContext,
    {
        cx.read_window(self, |root_view, _cx| root_view)
    }

    /// Check if this window is 'active'.
    ///
    /// Will return `None` if the window is closed or currently
    /// borrowed.
    pub fn is_active(&self, cx: &mut App) -> Option<bool> {
        cx.update_window(self.any_handle, |_, window, _| window.is_window_active())
            .ok()
    }
}

impl<V> Copy for WindowHandle<V> {}

impl<V> Clone for WindowHandle<V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<V> PartialEq for WindowHandle<V> {
    fn eq(&self, other: &Self) -> bool {
        self.any_handle == other.any_handle
    }
}

impl<V> Eq for WindowHandle<V> {}

impl<V> Hash for WindowHandle<V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.any_handle.hash(state);
    }
}

impl<V: 'static> From<WindowHandle<V>> for AnyWindowHandle {
    fn from(val: WindowHandle<V>) -> Self {
        val.any_handle
    }
}

/// A handle to a window with any root view type, which can be downcast to a window with a specific root view type.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct AnyWindowHandle {
    pub(crate) id: WindowId,
    state_type: TypeId,
    root_entity_type_name: &'static str,
}

impl AnyWindowHandle {
    /// Get the ID of this window.
    pub fn window_id(&self) -> WindowId {
        self.id
    }

    /// Returns the name of the window's declared root entity type.
    pub fn root_entity_type_name(&self) -> &'static str {
        self.root_entity_type_name
    }

    /// Attempt to convert this handle to a window handle with a specific root view type.
    /// If the types do not match, this will return `None`.
    pub fn downcast<T: 'static>(&self) -> Option<WindowHandle<T>> {
        if TypeId::of::<T>() == self.state_type {
            Some(WindowHandle {
                any_handle: *self,
                state_type: PhantomData,
            })
        } else {
            None
        }
    }

    /// Updates the state of the root view of this window.
    ///
    /// This will fail if the window has been closed.
    #[track_caller]
    pub fn update<C, R>(
        self,
        cx: &mut C,
        update: impl FnOnce(AnyView, &mut Window, &mut App) -> R,
    ) -> Result<R>
    where
        C: AppContext,
    {
        cx.update_window(self, update)
    }

    /// Read the state of the root view of this window.
    ///
    /// This will fail if the window has been closed.
    pub fn read<T, C, R>(self, cx: &C, read: impl FnOnce(Entity<T>, &App) -> R) -> Result<R>
    where
        C: AppContext,
        T: 'static,
    {
        let view = self
            .downcast::<T>()
            .context("the type of the window's root view has changed")?;

        cx.read_window(&view, read)
    }
}

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, HandleError> {
        self.platform_window.window_handle()
    }
}

impl HasDisplayHandle for Window {
    fn display_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, HandleError> {
        self.platform_window.display_handle()
    }
}

/// An identifier for an [`Element`].
///
/// Can be constructed with a string, a number, or both, as well
/// as other internal representations.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum ElementId {
    /// The ID of a View element
    View(EntityId),
    /// An integer ID.
    Integer(u64),
    /// A string based ID.
    Name(SharedString),
    /// A UUID.
    Uuid(Uuid),
    /// An ID that's equated with a focus handle.
    FocusHandle(FocusId),
    /// A combination of a name and an integer.
    NamedInteger(SharedString, u64),
    /// A path.
    Path(Arc<std::path::Path>),
    /// A code location.
    CodeLocation(core::panic::Location<'static>),
    /// A labeled child of an element.
    NamedChild(Arc<ElementId>, SharedString),
    /// A byte array ID (used for text-anchors)
    OpaqueId([u8; 20]),
}

impl ElementId {
    /// Constructs an `ElementId::NamedInteger` from a name and `usize`.
    pub fn named_usize(name: impl Into<SharedString>, integer: usize) -> ElementId {
        Self::NamedInteger(name.into(), integer as u64)
    }
}

impl Display for ElementId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ElementId::View(entity_id) => write!(f, "view-{}", entity_id)?,
            ElementId::Integer(ix) => write!(f, "{}", ix)?,
            ElementId::Name(name) => write!(f, "{}", name)?,
            ElementId::FocusHandle(_) => write!(f, "FocusHandle")?,
            ElementId::NamedInteger(s, i) => write!(f, "{}-{}", s, i)?,
            ElementId::Uuid(uuid) => write!(f, "{}", uuid)?,
            ElementId::Path(path) => write!(f, "{}", path.display())?,
            ElementId::CodeLocation(location) => write!(f, "{}", location)?,
            ElementId::NamedChild(id, name) => write!(f, "{}-{}", id, name)?,
            ElementId::OpaqueId(opaque_id) => write!(f, "{:x?}", opaque_id)?,
        }

        Ok(())
    }
}

impl TryInto<SharedString> for ElementId {
    type Error = anyhow::Error;

    fn try_into(self) -> anyhow::Result<SharedString> {
        if let ElementId::Name(name) = self {
            Ok(name)
        } else {
            anyhow::bail!("element id is not string")
        }
    }
}

impl From<u64> for ElementId {
    fn from(id: u64) -> Self {
        ElementId::Integer(id)
    }
}

impl From<usize> for ElementId {
    fn from(id: usize) -> Self {
        ElementId::Integer(id as u64)
    }
}

impl From<i32> for ElementId {
    fn from(id: i32) -> Self {
        Self::Integer(id as u64)
    }
}

impl From<SharedString> for ElementId {
    fn from(name: SharedString) -> Self {
        ElementId::Name(name)
    }
}

impl From<String> for ElementId {
    fn from(name: String) -> Self {
        ElementId::Name(name.into())
    }
}

impl From<Arc<str>> for ElementId {
    fn from(name: Arc<str>) -> Self {
        ElementId::Name(name.into())
    }
}

impl From<Arc<std::path::Path>> for ElementId {
    fn from(path: Arc<std::path::Path>) -> Self {
        ElementId::Path(path)
    }
}

impl From<&'static str> for ElementId {
    fn from(name: &'static str) -> Self {
        ElementId::Name(SharedString::new_static(name))
    }
}

impl<'a> From<&'a FocusHandle> for ElementId {
    fn from(handle: &'a FocusHandle) -> Self {
        ElementId::FocusHandle(handle.id)
    }
}

impl From<(&'static str, EntityId)> for ElementId {
    fn from((name, id): (&'static str, EntityId)) -> Self {
        ElementId::NamedInteger(SharedString::new_static(name), id.as_u64())
    }
}

impl From<(&'static str, usize)> for ElementId {
    fn from((name, id): (&'static str, usize)) -> Self {
        ElementId::NamedInteger(SharedString::new_static(name), id as u64)
    }
}

impl From<(SharedString, usize)> for ElementId {
    fn from((name, id): (SharedString, usize)) -> Self {
        ElementId::NamedInteger(name, id as u64)
    }
}

impl From<(&'static str, u64)> for ElementId {
    fn from((name, id): (&'static str, u64)) -> Self {
        ElementId::NamedInteger(SharedString::new_static(name), id)
    }
}

impl From<Uuid> for ElementId {
    fn from(value: Uuid) -> Self {
        Self::Uuid(value)
    }
}

impl From<(&'static str, u32)> for ElementId {
    fn from((name, id): (&'static str, u32)) -> Self {
        ElementId::NamedInteger(SharedString::new_static(name), u64::from(id))
    }
}

impl<T: Into<SharedString>> From<(ElementId, T)> for ElementId {
    fn from((id, name): (ElementId, T)) -> Self {
        ElementId::NamedChild(Arc::new(id), name.into())
    }
}

impl From<&'static core::panic::Location<'static>> for ElementId {
    fn from(location: &'static core::panic::Location<'static>) -> Self {
        ElementId::CodeLocation(*location)
    }
}

impl From<[u8; 20]> for ElementId {
    fn from(opaque_id: [u8; 20]) -> Self {
        ElementId::OpaqueId(opaque_id)
    }
}

/// A rectangle to be rendered in the window at the given position and size.
/// Passed as an argument [`Window::paint_quad`].
#[derive(Clone)]
pub struct PaintQuad {
    /// The bounds of the quad within the window.
    pub bounds: Bounds<Pixels>,
    /// The radii of the quad's corners.
    pub corner_radii: Corners<Pixels>,
    /// The background color of the quad.
    pub background: Background,
    /// The widths of the quad's borders.
    pub border_widths: Edges<Pixels>,
    /// The color of the quad's borders.
    pub border_color: Hsla,
    /// The style of the quad's borders.
    pub border_style: BorderStyle,
}

impl PaintQuad {
    /// Sets the corner radii of the quad.
    pub fn corner_radii(self, corner_radii: impl Into<Corners<Pixels>>) -> Self {
        PaintQuad {
            corner_radii: corner_radii.into(),
            ..self
        }
    }

    /// Sets the border widths of the quad.
    pub fn border_widths(self, border_widths: impl Into<Edges<Pixels>>) -> Self {
        PaintQuad {
            border_widths: border_widths.into(),
            ..self
        }
    }

    /// Sets the border color of the quad.
    pub fn border_color(self, border_color: impl Into<Hsla>) -> Self {
        PaintQuad {
            border_color: border_color.into(),
            ..self
        }
    }

    /// Sets the background color of the quad.
    pub fn background(self, background: impl Into<Background>) -> Self {
        PaintQuad {
            background: background.into(),
            ..self
        }
    }
}

pub(crate) fn continuous_corners(
    size: Size<Pixels>,
    radii: Corners<Pixels>,
    style: BorderStyle,
) -> (Corners<Pixels>, BorderStyle) {
    if style != BorderStyle::Continuous {
        return (radii, style);
    }
    if !cfg!(target_vendor = "apple") {
        return (radii, BorderStyle::Solid);
    }
    let room = size.width.min(size.height) / 2.;
    let extended = radii.map(|radius| (*radius * BorderStyle::CONTINUOUS_EXTENT).min(room));
    (extended, style)
}

/// Creates a quad with the given parameters.
pub fn quad(
    bounds: Bounds<Pixels>,
    corner_radii: impl Into<Corners<Pixels>>,
    background: impl Into<Background>,
    border_widths: impl Into<Edges<Pixels>>,
    border_color: impl Into<Hsla>,
    border_style: BorderStyle,
) -> PaintQuad {
    PaintQuad {
        bounds,
        corner_radii: corner_radii.into(),
        background: background.into(),
        border_widths: border_widths.into(),
        border_color: border_color.into(),
        border_style,
    }
}

/// Creates a filled quad with the given bounds and background color.
pub fn fill(bounds: impl Into<Bounds<Pixels>>, background: impl Into<Background>) -> PaintQuad {
    PaintQuad {
        bounds: bounds.into(),
        corner_radii: (0.).into(),
        background: background.into(),
        border_widths: (0.).into(),
        border_color: transparent_black(),
        border_style: BorderStyle::default(),
    }
}

/// Creates a rectangle outline with the given bounds, border color, and a 1px border width
pub fn outline(
    bounds: impl Into<Bounds<Pixels>>,
    border_color: impl Into<Hsla>,
    border_style: BorderStyle,
) -> PaintQuad {
    PaintQuad {
        bounds: bounds.into(),
        corner_radii: (0.).into(),
        background: transparent_black().into(),
        border_widths: (1.).into(),
        border_color: border_color.into(),
        border_style,
    }
}

#[inline(never)]
fn with_element_arena_erased(callback: &mut dyn FnMut(&mut Arena)) -> Result<(), AccessError> {
    if let Some(arena_pointer) = CURRENT_ELEMENT_ARENA.try_with(Cell::get)? {
        // SAFETY: The pointer is valid for the duration of the draw operation
        // that set it, and we're being called during that same draw.
        let arena_cell = unsafe { &*arena_pointer };
        callback(&mut arena_cell.borrow_mut());
        Ok(())
    } else {
        ELEMENT_ARENA.try_with(|arena| callback(&mut arena.borrow_mut()))
    }
}

#[cfg(test)]
mod tests {

    use std::{
        cell::{Cell, RefCell},
        path::PathBuf,
        rc::Rc,
        time::Duration,
    };

    use crate::{
        AnyWindowHandle, AppContext as _, BackGestureEvent, BackGesturePhase, Bounds, ContentMask,
        Context, CursorStyle, DispatchPhase, DragMoveEvent, Empty, ExternalDragPayload,
        ExternalPaths, FileDragPaths, FileDropEvent, FocusHandle, InputEvent as _,
        InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, LongPressEvent, Modifiers,
        ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        ParentElement, PinchEvent, Pixels, PlatformInput, Point, Render, RequestFrameOptions,
        ScaledPixels, ScrollEvent, StatefulInteractiveElement as _, Styled, TestAppContext,
        ThermalState, TouchDragEvent, TouchEvent, TouchId, TouchPhase, Underline, UnderlineStyle,
        Window, WindowAppearance, WindowOptions, canvas, div, hsla, point, px, size,
    };

    #[test]
    fn recycling_mouse_callbacks_drops_captures_and_reuses_storage() {
        let mut slots = super::MouseSlots::default();
        let captures = Rc::new(());
        let callback = |capture: Rc<()>| {
            move |_: &dyn std::any::Any, _: DispatchPhase, _: &mut Window, _: &mut crate::App| {
                let _ = Rc::strong_count(&capture);
            }
        };
        let first = slots.take(callback(captures.clone()));
        let address = std::ptr::from_ref(&*first);
        assert_eq!(Rc::strong_count(&captures), 2);
        slots.recycle(first);
        assert_eq!(Rc::strong_count(&captures), 1);
        let second = slots.take(callback(captures.clone()));
        assert!(std::ptr::eq(address, &*second));
        assert_eq!(slots.bytes, 0);
    }

    #[gpui::test]
    fn fallback_prompts_dismiss_by_identity_and_escape_selects_cancel(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_prompt_builder(crate::fallback_prompt_renderer));
        let handle = cx.add_window(|_, _| Empty);
        let mut answer = cx
            .update_window(handle.into(), |_, window, cx| {
                let buttons = [
                    crate::PromptButton::new("Allow"),
                    crate::PromptButton::cancel("Cancel"),
                ];
                let _old = window.prompt(crate::PromptLevel::Warning, "old", None, &buttons, cx);
                let old_id = window.active_prompt_id().unwrap();
                let answer = window.prompt(crate::PromptLevel::Warning, "new", None, &buttons, cx);
                let new_id = window.active_prompt_id().unwrap();
                window.dismiss_prompt(old_id, cx);
                assert_eq!(window.active_prompt_id(), Some(new_id));
                window.draw(cx).clear(cx);
                answer
            })
            .unwrap();

        cx.simulate_keystrokes(handle.into(), "escape");
        assert_eq!(answer.try_recv().unwrap(), Some(1));
        cx.update_window(handle.into(), |_, window, cx| {
            assert!(!window.has_active_prompt());
            let _answer = window.prompt(
                crate::PromptLevel::Warning,
                "dismiss",
                None,
                &[crate::PromptButton::cancel("Cancel")],
                cx,
            );
            let id = window.active_prompt_id().unwrap();
            window.dismiss_prompt(id, cx);
            assert!(!window.has_active_prompt());
        })
        .unwrap();
    }

    struct CountsMouseDowns {
        mouse_downs: Rc<Cell<usize>>,
    }

    impl Render for CountsMouseDowns {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let mouse_downs = self.mouse_downs.clone();
            div()
                .size_full()
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    mouse_downs.set(mouse_downs.get() + 1)
                })
        }
    }

    #[gpui::test]
    fn fallback_prompt_backdrop_keeps_clicks_from_the_view_beneath(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_prompt_builder(crate::fallback_prompt_renderer));
        let mouse_downs = Rc::new(Cell::new(0));
        let handle = cx.add_window({
            let mouse_downs = mouse_downs.clone();
            move |_, _| CountsMouseDowns { mouse_downs }
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            let click = MouseDownEvent {
                position: point(px(2.), px(2.)),
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            };
            window.dispatch_event(click.clone().to_platform_input(), cx);
            assert_eq!(mouse_downs.get(), 1);

            let mut answer = window.prompt(
                crate::PromptLevel::Warning,
                "modal",
                None,
                &[
                    crate::PromptButton::new("Allow"),
                    crate::PromptButton::cancel("Cancel"),
                ],
                cx,
            );
            window.draw(cx).clear(cx);
            window.dispatch_event(click.to_platform_input(), cx);
            assert_eq!(mouse_downs.get(), 1);
            assert!(window.has_active_prompt());
            assert_eq!(answer.try_recv().unwrap(), None);
        })
        .unwrap();
    }

    fn open_fallback_prompt(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        level: crate::PromptLevel,
    ) -> futures::channel::oneshot::Receiver<usize> {
        cx.update_window(handle, |_, window, cx| {
            let answer = window.prompt(
                level,
                "choose",
                None,
                &[
                    crate::PromptButton::new("Save"),
                    crate::PromptButton::new("Discard"),
                    crate::PromptButton::cancel("Cancel"),
                ],
                cx,
            );
            window.draw(cx).clear(cx);
            answer
        })
        .unwrap()
    }

    #[gpui::test]
    fn fallback_prompt_buttons_move_focus_by_keyboard_and_answer_with_enter_or_space(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_prompt_builder(crate::fallback_prompt_renderer));
        let handle: AnyWindowHandle = cx.add_window(|_, _| Empty).into();

        for (keys, expected) in [
            ("enter", 0),
            ("tab enter", 1),
            ("tab tab space", 2),
            ("tab tab tab enter", 0),
            ("shift-tab space", 2),
            ("right down enter", 2),
            ("left up space", 1),
        ] {
            let mut answer = open_fallback_prompt(cx, handle, crate::PromptLevel::Warning);
            cx.simulate_keystrokes(handle, keys);
            assert_eq!(answer.try_recv().unwrap(), Some(expected), "{keys}");
            cx.update_window(handle, |_, window, _| assert!(!window.has_active_prompt()))
                .unwrap();
        }
    }

    #[gpui::test]
    fn critical_fallback_prompt_focuses_cancel_first(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_prompt_builder(crate::fallback_prompt_renderer));
        let handle: AnyWindowHandle = cx.add_window(|_, _| Empty).into();

        let mut answer = open_fallback_prompt(cx, handle, crate::PromptLevel::Critical);
        cx.simulate_keystrokes(handle, "enter");
        assert_eq!(answer.try_recv().unwrap(), Some(2));

        let mut answer = open_fallback_prompt(cx, handle, crate::PromptLevel::Critical);
        cx.simulate_keystrokes(handle, "tab space");
        assert_eq!(answer.try_recv().unwrap(), Some(0));
    }

    fn fallback_prompt_accessibility_tree(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
    ) -> accesskit::TreeUpdate {
        cx.update_window(handle, |_, window, _| window.a11y_tree_for_tests())
            .unwrap()
            .expect("an accessibility tree update")
    }

    fn fallback_prompt_button_node(tree: &accesskit::TreeUpdate, label: &str) -> accesskit::Node {
        tree.nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| node.role() == accesskit::Role::Button && node.label() == Some(label))
            .unwrap_or_else(|| panic!("no {label} button in the accessibility tree"))
            .clone()
    }

    #[gpui::test]
    fn fallback_prompt_actions_are_buttons_assistive_technology_can_focus(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_prompt_builder(crate::fallback_prompt_renderer));
        let handle: AnyWindowHandle = cx.add_window(|_, _| Empty).into();
        cx.update_window(handle, |_, window, _| window.activate_a11y_for_tests())
            .unwrap();

        let _answer = open_fallback_prompt(cx, handle, crate::PromptLevel::Warning);
        let tree = fallback_prompt_accessibility_tree(cx, handle);
        for label in ["Save", "Discard", "Cancel"] {
            fallback_prompt_button_node(&tree, label);
        }
        let focused = tree
            .nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .map(|(_, node)| node)
            .expect("the focused node in the accessibility tree");
        assert_eq!(focused.role(), accesskit::Role::Button);
        assert_eq!(focused.label(), Some("Save"));
    }

    #[gpui::test]
    fn clicking_the_fallback_prompt_message_keeps_the_focused_button(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_prompt_builder(crate::fallback_prompt_renderer));
        let handle: AnyWindowHandle = cx.add_window(|_, _| Empty).into();
        cx.update_window(handle, |_, window, _| window.activate_a11y_for_tests())
            .unwrap();

        let mut answer = open_fallback_prompt(cx, handle, crate::PromptLevel::Warning);
        cx.simulate_keystrokes(handle, "tab");
        let save =
            fallback_prompt_button_node(&fallback_prompt_accessibility_tree(cx, handle), "Save")
                .bounds()
                .expect("Save button bounds");
        cx.update_window(handle, |_, window, cx| {
            let scale = window.scale_factor() as f64;
            let position = point(
                px(((save.x0 + save.x1) / 2. / scale) as f32),
                px((save.y0 / scale - 8.) as f32),
            );
            window.dispatch_event(
                MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(answer.try_recv().unwrap(), None);
        cx.simulate_keystrokes(handle, "enter");
        assert_eq!(answer.try_recv().unwrap(), Some(1));
    }

    #[gpui::test]
    async fn test_focus_handle_release(cx: &mut TestAppContext) {
        let (handle, survivor) = cx.update(|cx| (cx.focus_handle(), cx.focus_handle()));
        let handle_id = handle.id;
        let weak_handle = handle.downgrade();
        let retained = handle.clone();
        drop(handle);

        cx.update(|_| {});
        cx.read(|cx| {
            let handles = cx.focus_handles.read();
            assert_eq!(handles.handles.len(), 2);
            assert!(handles.dropped_handles.is_empty());
        });
        assert_eq!(weak_handle.upgrade().as_ref(), Some(&retained));

        cx.background_spawn(async move { drop(retained) }).await;
        assert_eq!(weak_handle.upgrade(), None);
        cx.read(|cx| {
            assert_eq!(cx.focus_handles.read().dropped_handles, [handle_id]);
        });
        cx.update(|_| {});
        cx.read(|cx| {
            let handles = cx.focus_handles.read();
            assert_eq!(handles.handles.keys().collect::<Vec<_>>(), [survivor.id]);
            assert!(handles.dropped_handles.is_empty());
        });

        let replacements = cx.update(|cx| [cx.focus_handle(), cx.focus_handle()]);
        assert_eq!(weak_handle.upgrade(), None);
        cx.update(|cx| {
            drop(replacements);
            cx.defer(move |_| drop(survivor));
        });
        cx.read(|cx| {
            let handles = cx.focus_handles.read();
            assert_eq!(handles.handles.len(), 0);
            assert!(handles.dropped_handles.is_empty());
        });
    }

    #[gpui::test]
    fn test_dropped_focus_handle_blurs_only_its_windows(cx: &mut TestAppContext) {
        let windows = [
            cx.add_window(|_, _| EmptyView),
            cx.add_window(|_, _| EmptyView),
            cx.add_window(|_, _| EmptyView),
            cx.add_window(|_, _| EmptyView),
            cx.add_window(|_, _| EmptyView),
        ];
        let (handle, other_handle, survivor) =
            cx.update(|cx| (cx.focus_handle(), cx.focus_handle(), cx.focus_handle()));
        for window in &windows[..2] {
            window
                .update(cx, |_, window, cx| window.focus(&handle, cx))
                .expect("window exists");
        }
        windows[2]
            .update(cx, |_, window, cx| window.focus(&other_handle, cx))
            .expect("window exists");
        windows[3]
            .update(cx, |_, window, cx| window.focus(&survivor, cx))
            .expect("window exists");

        cx.update(|cx| {
            for _ in 0..1_000 {
                drop(cx.focus_handle());
            }
            drop((handle, other_handle));
        });
        for window in &windows[..3] {
            window
                .update(cx, |_, window, _| assert_eq!(window.focus, None))
                .expect("window exists");
        }
        windows[3]
            .update(cx, |_, window, cx| {
                assert_eq!(window.focused(cx).as_ref(), Some(&survivor));
                assert_eq!(window.focus_generation, 1);
            })
            .expect("window exists");
        windows[4]
            .update(cx, |_, window, _| {
                assert_eq!(window.focus, None);
                assert_eq!(window.focus_generation, 0);
            })
            .expect("window exists");
    }

    #[gpui::test]
    fn test_native_close_defers_app_access(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        let platform_window = cx.test_window(window.into());
        {
            let app = cx.app.borrow_mut();
            platform_window.simulate_close();
            assert!(app.windows.contains_key(window.window_id()));
        }
        cx.run_until_parked();
        assert!(!cx.app.borrow().windows.contains_key(window.window_id()));
    }

    #[gpui::test]
    fn test_frame_presented_observers_see_each_drawn_frame(cx: &mut TestAppContext) {
        use scheduler::Instant;

        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx.add_window(|_, _| EmptyView);
        let platform_window = cx.test_window(window.into());
        let presenting = RequestFrameOptions {
            require_presentation: true,
            ..Default::default()
        };
        platform_window.simulate_frame_request(presenting);

        let frames = Rc::new(RefCell::new(Vec::new()));
        let subscription = window
            .update(cx, |_, window, _| {
                assert!(
                    cfg!(feature = "profiler") || window.unpresented_frame.is_none(),
                    "draws take no timestamps for the hook until it is observed"
                );
                let frames = frames.clone();
                window.on_frame_presented(move |timing, _, _| frames.borrow_mut().push(*timing))
            })
            .expect("window");

        platform_window.simulate_frame_request(presenting);
        assert!(
            frames.borrow().is_empty(),
            "re-presenting an earlier draw isn't a drawn frame"
        );

        let target = Instant::now() + Duration::from_millis(16);
        for target_presented_at in [None, Some(target)] {
            let before = Instant::now();
            window
                .update(cx, |_, window, _| window.refresh())
                .expect("window");
            platform_window.simulate_frame_request(RequestFrameOptions {
                target_presented_at,
                ..presenting
            });
            let frames = frames.borrow();
            let timing = frames.last().expect("a drawn frame is reported");
            assert!(before <= timing.draw_start);
            assert!(timing.draw_start <= timing.layout_start);
            let phases =
                timing.phases.request_layout + timing.phases.prepaint + timing.phases.paint;
            assert!(timing.layout_start + phases <= timing.draw_end);
            assert!(timing.draw_end <= timing.submitted_at);
            assert!(timing.submitted_at <= Instant::now());
            assert_eq!(timing.target_presented_at, target_presented_at);
        }
        assert_eq!(frames.borrow().len(), 2, "one report per drawn frame");

        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
        })
        .expect("window");
        platform_window.simulate_frame_request(presenting);
        assert_eq!(
            frames.borrow().len(),
            3,
            "a draw replaced before it was presented isn't reported"
        );

        drop(subscription);
        window
            .update(cx, |_, window, _| window.refresh())
            .expect("window");
        platform_window.simulate_frame_request(presenting);
        assert_eq!(frames.borrow().len(), 3);
        #[cfg(not(feature = "profiler"))]
        window
            .update(cx, |_, window, _| {
                assert!(window.unpresented_frame.is_none());
                assert!(window.draw_phases.is_none());
            })
            .expect("window");
    }

    fn inactive_frames_presented(cx: &mut TestAppContext, films_while_hidden: bool) -> usize {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx
            .app
            .borrow_mut()
            .open_window(
                WindowOptions {
                    inactive_frame_interval: Some(Duration::from_secs(3600)),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| EmptyView),
            )
            .expect("open inactive test window");
        let platform_window = cx.test_window(window.into());
        platform_window.set_films_while_hidden(films_while_hidden);
        platform_window.simulate_active_status_change(false);
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        let frames = Rc::new(RefCell::new(Vec::new()));
        let _subscription = window
            .update(cx, |_, window, _| {
                let frames = frames.clone();
                window.on_frame_presented(move |timing, _, _| frames.borrow_mut().push(*timing))
            })
            .expect("window");
        for _ in 0..3 {
            window
                .update(cx, |_, window, _| window.refresh())
                .expect("window");
            platform_window.simulate_frame_request(RequestFrameOptions::default());
        }
        frames.borrow().len()
    }

    #[gpui::test]
    fn test_an_inactive_window_stays_throttled_unless_it_films_while_hidden(
        cx: &mut TestAppContext,
    ) {
        assert_eq!(
            inactive_frames_presented(cx, false),
            0,
            "an inactive window waits out its frame interval"
        );
        assert_eq!(
            inactive_frames_presented(cx, true),
            3,
            "a window filmed while hidden presents every frame it is asked for"
        );
    }

    #[gpui::test]
    fn test_frame_presented_observers_skip_frames_the_platform_did_not_submit(
        cx: &mut TestAppContext,
    ) {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx.add_window(|_, _| EmptyView);
        let platform_window = cx.test_window(window.into());
        let presenting = RequestFrameOptions {
            require_presentation: true,
            ..Default::default()
        };
        platform_window.simulate_frame_request(presenting);
        let frames = Rc::new(RefCell::new(Vec::new()));
        let _subscription = window
            .update(cx, |_, window, _| {
                let frames = frames.clone();
                window.on_frame_presented(move |timing, _, _| frames.borrow_mut().push(*timing))
            })
            .expect("window");

        platform_window.set_skips_draws(true);
        window
            .update(cx, |_, window, _| window.refresh())
            .expect("window");
        platform_window.simulate_frame_request(presenting);
        assert!(
            frames.borrow().is_empty(),
            "a frame the platform skipped was never submitted"
        );

        platform_window.set_skips_draws(false);
        platform_window.simulate_frame_request(presenting);
        assert_eq!(
            frames.borrow().len(),
            1,
            "the frame is reported once it is submitted"
        );
    }

    #[gpui::test]
    fn test_a_skipped_frame_the_platform_awaits_is_presented_on_the_next_request(
        cx: &mut TestAppContext,
    ) {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx.add_window(|_, _| EmptyView);
        let platform_window = cx.test_window(window.into());
        platform_window.simulate_active_status_change(true);
        let presenting = RequestFrameOptions {
            require_presentation: true,
            ..Default::default()
        };
        platform_window.simulate_frame_request(presenting);
        let frames = Rc::new(RefCell::new(Vec::new()));
        let _subscription = window
            .update(cx, |_, window, _| {
                let frames = frames.clone();
                window.on_frame_presented(move |timing, _, _| frames.borrow_mut().push(*timing))
            })
            .expect("window");

        platform_window.set_awaits_skipped_frames(true);
        platform_window.set_skips_draws(true);
        window
            .update(cx, |_, window, _| window.refresh())
            .expect("window");
        platform_window.simulate_frame_request(presenting);
        assert!(frames.borrow().is_empty());

        platform_window.set_skips_draws(false);
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        assert_eq!(
            frames.borrow().len(),
            1,
            "a frame the platform awaits is presented without new demand"
        );
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        assert_eq!(frames.borrow().len(), 1, "and only until it is presented");
    }

    #[gpui::test]
    fn display_time_fallback_distinguishes_animation_from_redraw(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        window
            .update(cx, |_, window, cx| {
                assert!(
                    window
                        .on_display_time(std::sync::Arc::new(|_, _| unreachable!()))
                        .is_none()
                );
                window.request_redraw();
                assert!(window.wants_frame());
                assert!(!window.has_pending_animation());
                window.on_next_frame(|_, _| {});
                assert!(window.has_pending_animation());
                assert_eq!(window.simulate_next_frame(cx), 1);
                assert!(!window.has_pending_animation());
                window
                    .scene_animation_interval
                    .set(Some(Duration::from_millis(8)));
                assert!(window.has_pending_animation());
                window.scene_animation_interval.set(None);
            })
            .expect("window");
    }

    #[gpui::test]
    fn frame_activity_tracks_the_consumed_batch_and_its_pacing(cx: &mut TestAppContext) {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx.add_window(|_, _| EmptyView);
        let platform = cx.test_window(window.into());
        platform.simulate_active_status_change(false);
        let frames = Rc::new(RefCell::new(Vec::new()));
        let ends = Rc::new(Cell::new(0));
        let callback_at = Rc::new(Cell::new(None));
        let _subscription = window
            .update(cx, |_, window, _| {
                let frames = frames.clone();
                let ends = ends.clone();
                let callback_at = callback_at.clone();
                window.refresh();
                window.on_frame_activity(move |event, _, _| {
                    let Some(event) = event else {
                        ends.set(ends.get() + 1);
                        return;
                    };
                    let timing = event.timing.expect("a redraw");
                    if let Some(at) = callback_at.take() {
                        assert!(event.started_at <= at && at <= timing.draw_start);
                    }
                    assert!(event.started_at <= timing.draw_start);
                    assert_eq!(event.submitted_at, timing.submitted_at);
                    frames
                        .borrow_mut()
                        .push((event.minimum_interval, event.origin));
                })
            })
            .expect("window");
        platform.simulate_frame_request(RequestFrameOptions::default());
        assert_eq!(
            frames.borrow().as_slice(),
            &[(WindowOptions::default().inactive_frame_interval, None)]
        );

        let present = RequestFrameOptions {
            require_presentation: true,
            ..Default::default()
        };
        let no_draw = window
            .update(cx, |_, window, _| {
                window.on_next_frame(|window, _| window.on_next_frame(|_, _| {}));
                window.on_frame_presented(|_, _, _| panic!("no redraw occurred"))
            })
            .expect("window");
        platform.simulate_frame_request(present);
        assert_eq!(ends.get(), 0);
        platform.simulate_frame_request(present);
        assert_eq!(ends.get(), 1);
        platform.simulate_frame_request(present);
        assert_eq!(ends.get(), 1);
        drop(no_draw);
        window
            .update(cx, |_, window, _| window.refresh())
            .expect("window");
        platform.simulate_frame_request(present);
        assert_eq!(frames.borrow()[1], (None, None));
        window
            .update(cx, |_, window, _| {
                window.on_next_frame(move |window, _| {
                    callback_at.set(Some(super::Instant::now()));
                    window.refresh();
                    window.on_next_frame(move |window, cx| {
                        callback_at.set(Some(super::Instant::now()));
                        window.draw(cx).clear(cx);
                    });
                });
            })
            .expect("window");
        platform.simulate_frame_request(present);
        platform.simulate_frame_request(present);
        let frames = frames.borrow();
        assert_eq!(frames.len(), 4);
        assert_eq!(ends.get(), 1);
        assert!(frames[2].1.unwrap().line() < frames[3].1.unwrap().line());
    }

    #[gpui::test]
    fn frame_activity_ends_once_when_the_platform_stops_retrying(cx: &mut TestAppContext) {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx.add_window(|_, _| EmptyView);
        let platform = cx.test_window(window.into());
        platform.simulate_frame_request(RequestFrameOptions::default());
        let ends = Rc::new(Cell::new(0));
        let _subscription = window
            .update(cx, |_, window, _| {
                let ends = ends.clone();
                window.on_next_frame(|window, _| window.refresh());
                window.on_frame_activity(move |activity, _, _| {
                    assert!(activity.is_none());
                    ends.set(ends.get() + 1);
                })
            })
            .expect("window");
        let present = RequestFrameOptions {
            require_presentation: true,
            ..Default::default()
        };
        platform.set_skips_draws(true);
        platform.set_awaits_skipped_frames(true);
        platform.simulate_frame_request(present);
        platform.simulate_frame_request(present);
        assert_eq!(ends.get(), 0);
        platform.set_awaits_skipped_frames(false);
        platform.simulate_frame_request(present);
        assert_eq!(ends.get(), 1);
        platform.simulate_frame_request(present);
        assert_eq!(ends.get(), 1);
    }

    #[gpui::test]
    fn frame_work_includes_callbacks_and_excludes_waiting_to_present(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        window
            .update(cx, |_, window, cx| {
                let start = super::Instant::now();
                let at = |ms| start + Duration::from_millis(ms);
                let draw = super::DrawnFrame {
                    origin: None,
                    started_at: start,
                    draw_start: at(40),
                    layout_start: at(40),
                    phases: Default::default(),
                    draw_end: at(42),
                };
                let measurements = Rc::new(RefCell::new(Vec::new()));
                let observed = measurements.clone();
                let _subscription = window.on_frame_activity(move |event, _, _| {
                    let event = event.expect("submitted");
                    assert_eq!(event.started_at, start);
                    let timing = event.timing.unwrap();
                    observed.borrow_mut().push((
                        timing.draw_start,
                        timing.draw_end,
                        event.submitted_at,
                        event.work,
                    ));
                });
                window.unpresented_frame = Some(draw);
                window.report_frame_attempt(true, None, start..at(42), None, cx);
                window.unpresented_frame = Some(draw);
                window.report_frame_attempt(true, None, at(142)..at(143), None, cx);
                window.unpresented_frame = Some(super::DrawnFrame {
                    draw_start: at(1),
                    layout_start: at(1),
                    draw_end: at(3),
                    ..draw
                });
                assert!(!window.report_frame_attempt(false, None, start..at(43), None, cx));
                assert!(!window.report_frame_attempt(false, None, at(143)..at(146), None, cx));
                window.report_frame_attempt(true, None, at(246)..at(247), None, cx);
                window.unpresented_frame = Some(draw);
                window.needs_present.set(true);
                window.finish_first_presentation(false, at(44)..at(53), cx);
                assert!(window.needs_present.get());
                window.report_frame_attempt(true, None, at(153)..at(155), None, cx);
                assert_eq!(
                    measurements.borrow().as_slice(),
                    &[
                        (at(40), at(42), at(42), Duration::from_millis(42)),
                        (at(40), at(42), at(143), Duration::from_millis(43)),
                        (at(1), at(3), at(247), Duration::from_millis(47)),
                        (at(40), at(42), at(155), Duration::from_millis(53))
                    ]
                );
            })
            .expect("window");
    }

    #[gpui::test]
    fn scene_animation_presentations_preserve_draw_counts_and_ignore_static_repeats(
        cx: &mut TestAppContext,
    ) {
        let window = cx.add_window(|_, _| EmptyView);
        window
            .update(cx, |_, window, cx| {
                let observed = std::rc::Rc::new(std::cell::Cell::new(0));
                let count = observed.clone();
                let _draw = window.on_frame_presented(|_, _, _| panic!("no redraw occurred"));
                let started_at = super::Instant::now();
                let at = |ms| started_at + Duration::from_millis(ms);
                let limit = Some(Duration::from_millis(33));
                let _activity = window.on_frame_activity(move |activity, _, _| {
                    let activity = activity.expect("scene presentation");
                    assert!(activity.timing.is_none());
                    assert_eq!(activity.started_at, started_at);
                    assert_eq!(
                        activity.submitted_at,
                        started_at + Duration::from_millis(247)
                    );
                    assert_eq!(activity.work, Duration::from_millis(47));
                    assert_eq!(activity.minimum_interval, limit);
                    count.set(count.get() + 1);
                });
                window.unpresented_frame.take();
                window.scene_animation_interval.set(None);
                window.report_frame_attempt(true, None, started_at..started_at, None, cx);
                assert_eq!(observed.get(), 0);
                window.scene_animation_interval.set(limit);
                assert!(!window.report_frame_attempt(false, None, started_at..at(43), limit, cx));
                assert!(!window.report_frame_attempt(false, None, at(143)..at(146), limit, cx));
                window.report_frame_attempt(true, None, at(246)..at(247), limit, cx);
                assert_eq!(observed.get(), 1);
                assert!(window.presentation_retry.is_none());
                window.scene_animation_interval.set(None);
            })
            .expect("window");
    }

    #[gpui::test]
    fn scene_retry_work_ends_with_demand_or_a_replacement_draw(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        window
            .update(cx, |_, window, cx| {
                let _activity = window.on_frame_activity(|event, _, _| assert!(event.is_none()));
                window.unpresented_frame.take();
                window.scene_animation_interval.set(Some(Duration::ZERO));
                let at = super::Instant::now();
                let attempt = at..at + Duration::from_millis(12);
                window.report_frame_attempt(false, None, attempt.clone(), None, cx);
                assert!(window.presentation_retry.is_some());
                window.notify_frame_activity(None, cx);
                assert!(window.presentation_retry.is_none());
                window.report_frame_attempt(false, None, attempt, None, cx);
                assert!(window.presentation_retry.is_some());
                window.draw(cx).clear(cx);
                assert!(window.presentation_retry.is_none());
            })
            .expect("window");
    }

    #[gpui::test]
    fn test_input_latency_observers_receive_platform_samples(cx: &mut TestAppContext) {
        use crate::{InputLatencyKind, InputLatencySample};
        use scheduler::Instant;

        let window = cx.add_window(|_, _| EmptyView);
        let platform_window = cx.test_window(window.into());
        let event_time = Instant::now();
        let sample = InputLatencySample {
            kind: InputLatencyKind::Scroll,
            event_time,
            received_time: event_time + Duration::from_millis(1),
            frame_start: event_time + Duration::from_millis(2),
            target_presented_time: Some(event_time + Duration::from_millis(12)),
            presented_time: event_time + Duration::from_millis(13),
            late: Some(false),
        };
        assert!(
            !platform_window.simulate_input_latency(sample),
            "the platform isn't asked to measure before a callback is registered"
        );

        let samples = Rc::new(RefCell::new(Vec::new()));
        let subscriptions = window
            .update(cx, |_, window, cx| {
                [0, 1].map(|_| {
                    let samples = samples.clone();
                    window.on_input_latency(cx, move |sample, _, _| {
                        samples.borrow_mut().push(*sample)
                    })
                })
            })
            .expect("window");
        assert!(platform_window.simulate_input_latency(sample));
        assert_eq!(*samples.borrow(), [sample, sample]);
        assert_eq!(sample.latency(), Duration::from_millis(13));

        drop(subscriptions);
        assert!(platform_window.simulate_input_latency(sample));
        assert_eq!(samples.borrow().len(), 2);
    }

    #[cfg(feature = "profiler")]
    #[gpui::test]
    fn test_frame_requests_and_skips_are_journaled(cx: &mut TestAppContext) {
        use crate::FrameRequestSource;
        use crate::profiler::journal::{
            self, ForegroundJournalEntry, FrameSkipReason, IntervalBoundary,
        };
        use scheduler::Instant;

        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx.add_window(|_, _| EmptyView);
        let platform_window = cx.test_window(window.into());
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        let (journal, _guard) = journal::install_test_foreground_journal(64, 4);
        let mut collector = journal.collector();

        for (signal_at, source) in [
            (Some(Instant::now()), FrameRequestSource::NativeCallback),
            (Some(Instant::now()), FrameRequestSource::LocalSchedule),
            (None, FrameRequestSource::NativeCallback),
        ] {
            platform_window.simulate_frame_request(RequestFrameOptions {
                signal_at,
                signal_source: source,
                require_presentation: true,
                ..Default::default()
            });
            let entries = collector.collect_unseen().entries;
            let signal_index = entries
                .iter()
                .position(|entry| {
                    matches!(
                        entry,
                        ForegroundJournalEntry::PlatformSignal(signal)
                            if signal.window_id == window.window_id()
                                && signal.signal_at == signal_at
                                && signal.source == source
                                && signal_at.is_none_or(|at| signal.handled_at >= at)
                    )
                })
                .expect("frame request metadata");
            let skip_index = entries
                .iter()
                .position(|entry| {
                    matches!(
                        entry,
                        ForegroundJournalEntry::Boundary(IntervalBoundary::FrameSkipped(skipped))
                            if skipped.window_id == window.window_id()
                                && skipped.reason == FrameSkipReason::NoRenderNeeded
                    )
                })
                .expect("completed no-render boundary");
            assert!(signal_index < skip_index);
        }
    }

    fn stall_test_window(
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, crate::platform::TestWindow) {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx
            .app
            .borrow_mut()
            .open_window(WindowOptions::default(), |_, cx| cx.new(|_| EmptyView))
            .expect("open test window");
        let platform_window = cx.test_window(window.into());
        platform_window.simulate_active_status_change(true);
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        while platform_window.simulate_scheduled_frame() {}
        assert!(
            platform_window.take_presents() > 0,
            "the window drew its first frame"
        );
        (window.into(), platform_window)
    }

    struct TextTarget;

    impl crate::InputHandler for TextTarget {
        fn selected_text_range(
            &mut self,
            _: bool,
            _: &mut Window,
            _: &mut crate::App,
        ) -> Option<crate::UTF16Selection> {
            None
        }

        fn marked_text_range(
            &mut self,
            _: &mut Window,
            _: &mut crate::App,
        ) -> Option<std::ops::Range<usize>> {
            None
        }

        fn text_for_range(
            &mut self,
            _: std::ops::Range<usize>,
            _: &mut Option<std::ops::Range<usize>>,
            _: &mut Window,
            _: &mut crate::App,
        ) -> Option<String> {
            None
        }

        fn replace_text_in_range(
            &mut self,
            _: Option<std::ops::Range<usize>>,
            _: &str,
            _: &mut Window,
            _: &mut crate::App,
        ) {
        }

        fn replace_and_mark_text_in_range(
            &mut self,
            _: Option<std::ops::Range<usize>>,
            _: &str,
            _: Option<std::ops::Range<usize>>,
            _: &mut Window,
            _: &mut crate::App,
        ) {
        }

        fn unmark_text(&mut self, _: &mut Window, _: &mut crate::App) {}

        fn bounds_for_range(
            &mut self,
            _: std::ops::Range<usize>,
            _: &mut Window,
            _: &mut crate::App,
        ) -> Option<Bounds<Pixels>> {
            None
        }

        fn character_index_for_point(
            &mut self,
            _: Point<Pixels>,
            _: &mut Window,
            _: &mut crate::App,
        ) -> Option<usize> {
            None
        }
    }

    #[derive(Clone, Copy)]
    enum Typing {
        PlatformKeys,
        InputMethodText,
    }

    fn type_for(
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        platform_window: &mut crate::platform::TestWindow,
        typing: Typing,
        keys: u32,
    ) {
        let mut text = match typing {
            Typing::PlatformKeys => None,
            Typing::InputMethodText => Some(
                cx.update_window(window, |_, window, cx| {
                    crate::PlatformInputHandler::new(window.to_async(cx), Box::new(TextTarget))
                })
                .expect("an input handler"),
            ),
        };
        for _ in 0..keys {
            cx.executor().advance_clock(Duration::from_millis(16));
            match &mut text {
                Some(handler) => handler.replace_text_in_range(None, "a"),
                None => {
                    platform_window
                        .simulate_dispatch(PlatformInput::KeyDown(KeyDownEvent {
                            keystroke: Keystroke::parse("a").expect("a keystroke"),
                            is_held: false,
                            prefer_character_input: false,
                        }))
                        .expect("the window takes input");
                }
            }
        }
    }

    fn recovers_once_then_presents(
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        platform_window: &mut crate::platform::TestWindow,
        typing: Typing,
    ) {
        type_for(cx, window, platform_window, typing, 10);
        assert_eq!(
            platform_window.frame_source_recoveries(),
            0,
            "input inside the threshold doesn't restart the frame source"
        );
        type_for(cx, window, platform_window, typing, 8);
        assert_eq!(
            platform_window.frame_source_recoveries(),
            1,
            "a window owing a present for the threshold while input arrives restarts its frame source"
        );
        type_for(cx, window, platform_window, typing, 60);
        assert_eq!(
            platform_window.frame_source_recoveries(),
            1,
            "no second restart inside the 2 s gap"
        );
        assert!(
            platform_window.simulate_scheduled_frame(),
            "the restarted frame source delivers a frame"
        );
        for _ in 0..8 {
            if !platform_window.simulate_scheduled_frame() {
                break;
            }
        }
        assert!(
            platform_window.take_presents() > 0,
            "the window presents again"
        );
        type_for(cx, window, platform_window, typing, 60);
        assert_eq!(
            platform_window.frame_source_recoveries(),
            1,
            "a window that presented again is no longer stalled"
        );
    }

    fn swallowed_requests_recover(cx: &mut TestAppContext, typing: Typing) {
        let (window, mut platform_window) = stall_test_window(cx);
        platform_window.swallow_frame_requests();
        cx.update_window(window, |_, window, _| window.refresh())
            .expect("dirty the window");
        assert!(
            !platform_window.frame_scheduled(),
            "the platform swallowed the request"
        );
        recovers_once_then_presents(cx, window, &mut platform_window, typing);
    }

    fn given_up_presents_recover(cx: &mut TestAppContext, typing: Typing) {
        let (window, mut platform_window) = stall_test_window(cx);
        platform_window.set_skips_draws(true);
        cx.update_window(window, |_, window, _| window.refresh())
            .expect("dirty the window");
        while platform_window.simulate_scheduled_frame() {}
        cx.update_window(window, |_, window, _| {
            assert!(!window.invalidator.is_dirty(), "the frame was drawn");
            assert!(
                !window.needs_present.get(),
                "GPUI stopped retrying the present the platform refused"
            );
        })
        .expect("inspect the window");
        assert_eq!(
            platform_window.take_presents(),
            0,
            "nothing reached the screen"
        );
        recovers_once_then_presents(cx, window, &mut platform_window, typing);
    }

    #[gpui::test]
    fn a_window_whose_frame_requests_are_swallowed_recovers_once_platform_keys_keep_arriving(
        cx: &mut TestAppContext,
    ) {
        swallowed_requests_recover(cx, Typing::PlatformKeys);
    }

    #[gpui::test]
    fn a_window_whose_frame_requests_are_swallowed_recovers_once_input_method_text_keeps_arriving(
        cx: &mut TestAppContext,
    ) {
        swallowed_requests_recover(cx, Typing::InputMethodText);
    }

    #[gpui::test]
    fn a_window_whose_presents_were_given_up_recovers_once_platform_keys_keep_arriving(
        cx: &mut TestAppContext,
    ) {
        given_up_presents_recover(cx, Typing::PlatformKeys);
    }

    #[gpui::test]
    fn a_window_whose_presents_were_given_up_recovers_once_input_method_text_keeps_arriving(
        cx: &mut TestAppContext,
    ) {
        given_up_presents_recover(cx, Typing::InputMethodText);
    }

    #[gpui::test]
    fn a_replacement_frame_the_platform_also_refuses_is_recovered_again(cx: &mut TestAppContext) {
        let (window, mut platform_window) = stall_test_window(cx);
        platform_window.set_skips_draws(true);
        cx.update_window(window, |_, window, _| window.refresh())
            .expect("dirty the window");
        while platform_window.simulate_scheduled_frame() {}
        type_for(cx, window, &mut platform_window, Typing::PlatformKeys, 18);
        assert_eq!(platform_window.frame_source_recoveries(), 1);
        platform_window.set_skips_draws(true);
        while platform_window.simulate_scheduled_frame() {}
        assert_eq!(
            platform_window.take_presents(),
            0,
            "the redraw the recovery asked for was refused too"
        );
        type_for(cx, window, &mut platform_window, Typing::PlatformKeys, 100);
        assert_eq!(
            platform_window.frame_source_recoveries(),
            1,
            "a second restart waits out the 2 s gap"
        );
        type_for(cx, window, &mut platform_window, Typing::PlatformKeys, 40);
        assert_eq!(
            platform_window.frame_source_recoveries(),
            2,
            "the stall is recovered again while input keeps arriving"
        );
        while platform_window.simulate_scheduled_frame() {}
        assert!(
            platform_window.take_presents() > 0,
            "and the window presents the redrawn frame"
        );
    }

    #[gpui::test]
    fn a_hidden_window_never_restarts_its_frame_source(cx: &mut TestAppContext) {
        let (window, mut platform_window) = stall_test_window(cx);
        platform_window.simulate_visibility_change(crate::WindowVisibility::Hidden);
        platform_window.swallow_frame_requests();
        cx.update_window(window, |_, window, _| window.refresh())
            .expect("dirty the window");
        type_for(cx, window, &mut platform_window, Typing::PlatformKeys, 120);
        type_for(
            cx,
            window,
            &mut platform_window,
            Typing::InputMethodText,
            120,
        );
        assert_eq!(platform_window.frame_source_recoveries(), 0);
    }

    #[cfg(feature = "profiler")]
    #[gpui::test]
    fn test_frame_demand_survives_throttling(cx: &mut TestAppContext) {
        use crate::profiler::journal::{
            self, ForegroundJournalEntry, FrameSkipReason, IntervalBoundary,
        };
        use scheduler::Instant;

        // Test mode draws during effect flushing, bypassing platform frame throttling.
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let (journal, _guard) = journal::install_test_foreground_journal(256, 4);
        let mut collector = journal.collector();
        for (initially_dirty, schedule_callback) in [(true, false), (false, true)] {
            // Keep the throttle closed without depending on short wall-clock deadlines.
            let window = cx
                .app
                .borrow_mut()
                .open_window(
                    WindowOptions {
                        inactive_frame_interval: Some(Duration::from_secs(3600)),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| EmptyView),
                )
                .expect("open inactive test window");
            let platform_window = cx.test_window(window.into());
            platform_window.simulate_active_status_change(false);
            platform_window.simulate_frame_request(RequestFrameOptions::default());
            let callback_ran = Rc::new(Cell::new(false));
            let draws_before = window
                .update(cx, |_, window, _| {
                    let draws_before = window
                        .frame_duration_snapshot()
                        .draw_duration_histogram
                        .len();
                    if initially_dirty {
                        window.refresh();
                    }
                    if schedule_callback {
                        window.on_next_frame({
                            let callback_ran = callback_ran.clone();
                            move |window, _| {
                                callback_ran.set(true);
                                window.refresh();
                            }
                        });
                    }
                    draws_before
                })
                .expect("schedule throttled frame");
            // Skips only seal retained work, so give the throttled skip some.
            let input_at = Instant::now();
            journal::record_input(journal::InputTiming {
                kind: "test",
                start: input_at,
                end: input_at,
                caused_invalidation: false,
            });
            collector.collect_unseen();
            let wakes_before = platform_window.frame_wake_count();
            platform_window.simulate_frame_request(RequestFrameOptions {
                signal_at: Some(Instant::now()),
                ..Default::default()
            });
            window
                .update(cx, |_, window, _| {
                    assert_eq!(
                        window
                            .frame_duration_snapshot()
                            .draw_duration_histogram
                            .len(),
                        draws_before,
                    );
                })
                .expect("inspect deferred frame");
            assert!(!callback_ran.get());
            assert!(platform_window.frame_scheduled());
            assert!(platform_window.frame_wake_count() > wakes_before);
            assert!(collector.collect_unseen().entries.iter().any(|entry| {
                matches!(
                    entry,
                    ForegroundJournalEntry::Boundary(IntervalBoundary::FrameSkipped(skipped))
                        if skipped.window_id == window.window_id()
                            && skipped.reason == FrameSkipReason::InactiveFrameRateLimit
                )
            }));
            platform_window.simulate_frame_request(RequestFrameOptions {
                signal_at: Some(Instant::now()),
                require_presentation: true,
                ..Default::default()
            });
            window
                .update(cx, |_, window, _| {
                    assert_eq!(
                        window
                            .frame_duration_snapshot()
                            .draw_duration_histogram
                            .len(),
                        draws_before + 1,
                    );
                })
                .expect("inspect presented frame");
            assert_eq!(callback_ran.get(), schedule_callback);
        }
    }

    #[cfg(feature = "profiler")]
    #[gpui::test]
    fn test_throttled_input_records_no_input_latency(cx: &mut TestAppContext) {
        struct NotifiesOnMouseMove;

        impl Render for NotifiesOnMouseMove {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            }
        }

        // Test mode draws during effect flushing, bypassing platform frame throttling.
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx
            .app
            .borrow_mut()
            .open_window(
                WindowOptions {
                    // Keep the throttle closed without depending on short
                    // wall-clock deadlines.
                    inactive_frame_interval: Some(Duration::from_secs(3600)),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| NotifiesOnMouseMove),
            )
            .expect("open test window");
        let mut platform_window = cx.test_window(window.into());
        let unthrottled_frame = RequestFrameOptions {
            require_presentation: true,
            ..Default::default()
        };
        let move_mouse = |platform_window: &mut crate::platform::TestWindow, x| {
            platform_window.simulate_input(PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(10.)),
                pressed_button: None,
                modifiers: Default::default(),
            }));
        };
        // Input latency, dirty-to-present and draw sample counts.
        let samples = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, _| {
                    let frames = window.frame_duration_snapshot();
                    (
                        window.input_latency_snapshot().latency_histogram.len(),
                        frames.dirty_to_present_histogram.len(),
                        frames.draw_duration_histogram.len(),
                    )
                })
                .expect("read window profiler")
        };

        platform_window.simulate_active_status_change(false);
        platform_window.simulate_frame_request(unthrottled_frame);
        let (_, dirty_before, draws_before) = samples(cx);

        move_mouse(&mut platform_window, 10.);
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        assert_eq!(
            samples(cx),
            (0, dirty_before, draws_before),
            "the inactive window's frame should be throttled"
        );
        move_mouse(&mut platform_window, 20.);
        platform_window.simulate_frame_request(unthrottled_frame);
        assert_eq!(samples(cx), (0, dirty_before, draws_before + 1));

        platform_window.simulate_active_status_change(true);
        platform_window.simulate_frame_request(unthrottled_frame);
        move_mouse(&mut platform_window, 30.);
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        let (input_samples, dirty_samples, _) = samples(cx);
        assert_eq!(input_samples, 1);
        assert!(dirty_samples > dirty_before);
    }

    /// A stale cache is only visible if the snapshot reports GPUI's cached
    /// value separately from what the platform reports now.
    #[gpui::test]
    fn test_debug_state_reports_cached_and_platform_values(cx: &mut TestAppContext) {
        use crate::WindowVisibility;

        let window = cx.add_window(|_, _| EmptyView);
        let window_id = window.window_id().as_u64();
        let window_state = |cx: &mut TestAppContext| {
            let state = cx.update(|cx| cx.debug_state());
            state["windows"]
                .as_array()
                .and_then(|windows| windows.iter().find(|window| window["id"] == window_id))
                .cloned()
                .expect("the open window is listed")
        };

        let state = window_state(cx);
        assert_eq!(state["visibility"]["cached"], "Visible");
        assert_eq!(state["visibility"]["platform"], "Visible");

        cx.test_window(window.into())
            .simulate_visibility_change(WindowVisibility::Hidden);
        let state = window_state(cx);
        assert_eq!(state["visibility"]["cached"], "Hidden");
        assert_eq!(state["visibility"]["platform"], "Hidden");
    }

    #[gpui::test]
    fn frame_demand_reaches_the_app_listener_only_when_a_window_wants_a_frame(
        cx: &mut TestAppContext,
    ) {
        let heard = Rc::new(RefCell::new(Vec::new()));
        cx.update({
            let heard = heard.clone();
            move |cx| cx.on_frame_demand(move |window| heard.borrow_mut().push(window))
        });
        let window = cx.add_window(|_, _| EmptyView);
        let any: AnyWindowHandle = window.into();
        cx.run_until_parked();
        cx.update_window(any, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        heard.borrow_mut().clear();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
        assert!(heard.borrow().is_empty(), "an idle window asked for frames");
        cx.update_window(any, |_, window, _| window.refresh())
            .unwrap();
        assert_eq!(*heard.borrow(), [any]);
    }

    /// Visibility transitions reach observers exactly once each, with the new
    /// state already stored on the window, and never wake the platform for a
    /// frame: the platform requests one itself when it resumes presenting.
    #[gpui::test]
    fn redraw_this_turn_draws_with_the_next_commit_and_keeps_retained_views(
        cx: &mut TestAppContext,
    ) {
        let window = cx.add_window(|_, _| EmptyView);
        let any: AnyWindowHandle = window.into();
        cx.update_window(any, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.test_window(any).take_commit_draw_requests();

        let (dirty, refreshing) = cx
            .update_window(any, |_, window, _| {
                window.redraw_this_turn();
                (window.invalidator.is_dirty(), window.refreshing)
            })
            .unwrap();
        assert!(dirty, "the window is marked for a draw");
        assert!(!refreshing, "retained views stay drawable from last frame");
        let test_window = cx.test_window(any);
        assert_eq!(test_window.take_commit_draw_requests(), 1);
        assert!(test_window.frame_scheduled());

        cx.update_window(any, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let refreshing = cx
            .update_window(any, |_, window, _| {
                window.draw_this_turn();
                window.refreshing
            })
            .unwrap();
        assert!(refreshing, "draw_this_turn still refreshes every view");
    }

    #[gpui::test]
    fn test_window_visibility(cx: &mut TestAppContext) {
        use crate::WindowVisibility;

        let window = cx.add_window(|_, _| EmptyView);
        let observed = Rc::new(RefCell::new(Vec::new()));
        let _subscription = window
            .update(cx, {
                let observed = observed.clone();
                move |_, window, _| {
                    assert_eq!(window.visibility(), WindowVisibility::Visible);
                    assert!(window.is_visible());
                    window.observe_window_visibility(move |visibility, window, _| {
                        assert_eq!(window.visibility(), visibility);
                        observed.borrow_mut().push(visibility);
                    })
                }
            })
            .unwrap();
        let test_window = cx.test_window(window.into());
        let frame_wake_count = test_window.frame_wake_count();

        test_window.simulate_visibility_change(WindowVisibility::Hidden);
        assert_eq!(*observed.borrow(), [WindowVisibility::Hidden]);
        window
            .update(cx, |_, window, _| assert!(!window.is_visible()))
            .unwrap();

        // Platforms may report the same state again; observers only see changes.
        test_window.simulate_visibility_change(WindowVisibility::Hidden);
        assert_eq!(observed.borrow().len(), 1);

        test_window.simulate_visibility_change(WindowVisibility::Visible);
        assert_eq!(
            *observed.borrow(),
            [WindowVisibility::Hidden, WindowVisibility::Visible]
        );
        window
            .update(cx, |_, window, _| assert!(window.is_visible()))
            .unwrap();
        assert_eq!(test_window.frame_wake_count(), frame_wake_count);
    }

    /// App learns display state from the platform's display notifications,
    /// and a window from the platform's report of which display it is on.
    #[gpui::test]
    fn test_display_tracking(cx: &mut TestAppContext) {
        use crate::{DisplayChanges, DisplayEvent, DisplayId, Subscription};

        let sixty_hertz = Duration::from_secs(1) / 60;
        let one_hundred_twenty_hertz = Duration::from_secs(1) / 120;
        let one_hundred_forty_four_hertz = Duration::from_secs(1) / 144;

        let display_events = Rc::new(RefCell::new(Vec::new()));
        let _display_subscription = cx.update({
            let display_events = display_events.clone();
            move |cx| cx.observe_displays(move |event, _| display_events.borrow_mut().push(event))
        });

        let window = cx.add_window(|window, cx| DisplayTracker {
            refresh_intervals: Vec::new(),
            _subscription: cx.observe_window_display(
                window,
                |tracker: &mut DisplayTracker, window, cx| {
                    tracker.refresh_intervals.push(window.refresh_interval(cx));
                },
            ),
        });
        let window_notifications = Rc::new(RefCell::new(Vec::new()));
        let _window_subscription = window
            .update(cx, {
                let window_notifications = window_notifications.clone();
                move |_, window, cx| {
                    assert_eq!(window.refresh_interval(cx), Some(sixty_hertz));
                    window.observe_window_display(move |window, cx| {
                        window_notifications
                            .borrow_mut()
                            .push((window.display_id, window.refresh_interval(cx)));
                    })
                }
            })
            .unwrap();
        let test_window = cx.test_window(window.into());

        // The window may hear that it moved before App hears the display was
        // connected. App learns about the display before the window's
        // observers run, and the platform's later notification changes
        // nothing.
        cx.test_platform()
            .connect_display(DisplayId(2), Some(one_hundred_twenty_hertz));
        test_window.simulate_move_to_display(DisplayId(2));
        assert_eq!(
            window_notifications.take(),
            [(Some(DisplayId(2)), Some(one_hundred_twenty_hertz))]
        );
        assert_eq!(display_events.take(), [DisplayEvent::Added(DisplayId(2))]);
        cx.simulate_display_refresh_interval_change(DisplayId(2), Some(one_hundred_twenty_hertz));
        assert!(window_notifications.borrow().is_empty());

        // Platforms may report a move that isn't one.
        test_window.simulate_move_to_display(DisplayId(2));
        assert!(window_notifications.borrow().is_empty());

        cx.simulate_display_refresh_interval_change(
            DisplayId(2),
            Some(one_hundred_forty_four_hertz),
        );
        assert_eq!(
            window_notifications.take(),
            [(Some(DisplayId(2)), Some(one_hundred_forty_four_hertz))]
        );

        // Changes to a display the window isn't on don't notify it.
        cx.simulate_display_refresh_interval_change(DisplayId(1), Some(one_hundred_twenty_hertz));
        cx.simulate_display_removed(DisplayId(1));
        assert!(window_notifications.borrow().is_empty());

        assert_eq!(
            display_events.take(),
            [
                DisplayEvent::Changed {
                    id: DisplayId(2),
                    changes: DisplayChanges::REFRESH_INTERVAL,
                },
                DisplayEvent::Changed {
                    id: DisplayId(1),
                    changes: DisplayChanges::REFRESH_INTERVAL,
                },
                DisplayEvent::Removed(DisplayId(1)),
            ]
        );
        window
            .update(cx, |tracker, _, _| {
                assert_eq!(
                    tracker.refresh_intervals,
                    [
                        Some(one_hundred_twenty_hertz),
                        Some(one_hundred_forty_four_hertz)
                    ]
                );
            })
            .unwrap();

        struct DisplayTracker {
            refresh_intervals: Vec<Option<Duration>>,
            _subscription: Subscription,
        }

        impl Render for DisplayTracker {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                Empty
            }
        }
    }

    #[gpui::test]
    fn test_window_opened_from_bounds_observer_uses_new_bounds(cx: &mut TestAppContext) {
        use crate::Subscription;

        struct BoundsObserver {
            _subscription: Subscription,
        }

        impl Render for BoundsObserver {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                Empty
            }
        }

        let opened_window = Rc::new(Cell::new(None));
        let window = cx.add_window({
            let opened_window = opened_window.clone();
            move |window, cx| BoundsObserver {
                _subscription: cx.observe_window_bounds(window, move |_, _, cx| {
                    let handle = cx
                        .open_window(WindowOptions::default(), |_, cx| cx.new(|_| EmptyView))
                        .unwrap();
                    opened_window.set(Some(AnyWindowHandle::from(handle)));
                }),
            }
        });
        window
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();

        let new_size = size(px(400.), px(300.));
        cx.simulate_window_resize(window.into(), new_size);

        let opened_window = opened_window
            .take()
            .expect("bounds observer should have opened a window");
        let opened_size = opened_window
            .update(cx, |_, window, _| window.bounds().size)
            .unwrap();
        assert_eq!(opened_size, new_size);
    }

    #[gpui::test]
    fn test_fully_visible_bounds_preserve_layout_viewport(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        let mut platform_window = cx.test_window(window.into());
        platform_window.simulate_resize(size(px(400.), px(800.)));
        window
            .update(cx, |_, window, _| {
                assert_eq!(
                    window.visual_viewport_bounds(),
                    Bounds::new(Point::default(), size(px(400.), px(800.)))
                );
                assert_eq!(
                    window.fully_visible_bounds(),
                    window.visual_viewport_bounds()
                );
            })
            .unwrap();

        platform_window.simulate_frame_request(RequestFrameOptions::default());
        let wakes = platform_window.frame_wake_count();
        let visual_bounds = Bounds::new(point(px(10.), px(40.)), size(px(380.), px(460.)));
        platform_window.simulate_visual_viewport_change(visual_bounds);
        assert!(platform_window.frame_wake_count() > wakes);
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        let wakes = platform_window.frame_wake_count();
        let insets = crate::WindowInsets {
            safe_area: crate::Edges {
                top: px(60.),
                right: px(20.),
                bottom: px(30.),
                left: px(-10.),
            },
            ime: crate::Edges {
                bottom: px(350.),
                ..Default::default()
            },
            ..Default::default()
        };
        platform_window.simulate_insets_change(insets.clone());
        assert!(platform_window.frame_wake_count() > wakes);
        window
            .update(cx, |_, window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                assert_eq!(window.insets(), insets);
                assert_eq!(window.viewport_size(), size(px(400.), px(800.)));
                assert_eq!(window.visual_viewport_bounds(), visual_bounds);
                assert_eq!(
                    window.fully_visible_bounds(),
                    Bounds::new(point(px(10.), px(60.)), size(px(370.), px(390.)))
                );
                window.request_virtual_keyboard();
                window.dismiss_virtual_keyboard();
                assert!(focus.is_focused(window));
                assert_eq!(window.viewport_size(), size(px(400.), px(800.)));
            })
            .unwrap();
        assert_eq!(platform_window.virtual_keyboard_requests(), 1);
        assert_eq!(platform_window.virtual_keyboard_dismissals(), 1);

        platform_window.simulate_insets_change(crate::WindowInsets {
            safe_area: crate::Edges {
                top: px(900.),
                left: px(500.),
                ..Default::default()
            },
            ..Default::default()
        });
        window
            .update(cx, |_, window, _| {
                assert_eq!(
                    window.fully_visible_bounds().size,
                    size(Pixels::ZERO, Pixels::ZERO)
                );
            })
            .unwrap();

        // Some backends update geometry snapshots without delivering inset callbacks.
        use crate::PlatformWindow as _;
        platform_window.on_insets_changed(Box::new(|_| {}));
        platform_window.simulate_insets_change(crate::WindowInsets::default());
        window
            .update(cx, |_, window, _| {
                assert_eq!(window.insets(), crate::WindowInsets::default());
            })
            .unwrap();
    }

    #[test]
    fn frame_throttle_tracks_display_refreshes() {
        let start = super::Instant::now();
        for (elapsed, interval) in [
            (Duration::from_micros(16_666), Duration::from_micros(16_667)),
            (Duration::from_micros(33_332), Duration::from_micros(33_333)),
        ] {
            let mut pacer = super::FramePacer::default();
            assert!(!pacer.should_defer(start, Some(interval)));
            assert!(pacer.should_defer(start + elapsed / 2, Some(interval)));
            assert!(!pacer.should_defer(start + elapsed, Some(interval)));
        }
    }

    #[test]
    fn frame_throttle_preserves_cadence_without_catching_up_after_stalls() {
        let start = super::Instant::now();
        let interval = Duration::from_micros(33_333);
        let mut pacer = super::FramePacer::default();
        assert!(!pacer.should_defer(start, Some(interval)));
        let delayed_frame = start + interval + Duration::from_millis(5);
        assert!(!pacer.should_defer(delayed_frame, Some(interval)));
        assert!(pacer.should_defer(start + interval + interval / 2, Some(interval)));
        assert!(!pacer.should_defer(start + interval * 2, Some(interval)));

        // Even a stall just short of another full interval must not cause a burst.
        let after_stall = start + interval * 4 - Duration::from_millis(1);
        assert!(!pacer.should_defer(after_stall, Some(interval)));
        assert!(pacer.should_defer(after_stall + interval / 2, Some(interval)));
        assert!(!pacer.should_defer(after_stall + interval, Some(interval)));
        // Mandatory presentation bypasses the limit and establishes a fresh cadence.
        let mandatory_frame = after_stall + interval + Duration::from_millis(2);
        assert!(!pacer.should_defer(mandatory_frame, None));
        assert!(pacer.should_defer(mandatory_frame + interval / 2, Some(interval)));
    }

    #[test]
    fn power_modes_preserve_frame_limits() {
        let options = WindowOptions::default();
        for (power_mode, active_interval, thermal_interval) in [
            (
                crate::PowerMode::LowPower,
                Some(Duration::from_micros(33_333)),
                Duration::from_micros(33_333),
            ),
            (
                crate::PowerMode::Unknown,
                None,
                Duration::from_micros(16_667),
            ),
            (
                crate::PowerMode::Balanced,
                None,
                Duration::from_micros(16_667),
            ),
            (
                crate::PowerMode::HighPower,
                None,
                Duration::from_micros(16_667),
            ),
        ] {
            assert_eq!(
                super::minimum_frame_interval(
                    true,
                    false,
                    false,
                    options.inactive_frame_interval,
                    options.low_power_frame_interval,
                    options.thermal_frame_interval,
                    ThermalState::Nominal,
                    power_mode,
                ),
                active_interval,
            );
            assert_eq!(
                super::minimum_frame_interval(
                    true,
                    false,
                    false,
                    options.inactive_frame_interval,
                    options.low_power_frame_interval,
                    options.thermal_frame_interval,
                    ThermalState::Serious,
                    power_mode,
                ),
                Some(thermal_interval),
            );
        }
    }

    #[test]
    fn frame_limits_combine_enabled_intervals() {
        let short = Some(Duration::from_millis(10));
        let long = Some(Duration::from_millis(100));
        for (inactive, low_power, thermal, expected) in [
            (long, short, short, long),
            (short, long, short, long),
            (short, short, long, long),
            (long, None, None, long),
            (None, long, None, long),
            (None, None, long, long),
            (None, None, None, None),
        ] {
            assert_eq!(
                super::minimum_frame_interval(
                    true,
                    true,
                    false,
                    inactive,
                    low_power,
                    thermal,
                    ThermalState::Critical,
                    crate::PowerMode::LowPower,
                ),
                expected,
            );
        }
        assert_eq!(
            super::minimum_frame_interval(
                false,
                true,
                false,
                long,
                long,
                long,
                ThermalState::Critical,
                crate::PowerMode::LowPower,
            ),
            None,
        );
    }

    #[test]
    fn interactive_motion_lifts_the_inactive_and_low_power_limits_but_not_the_thermal_one() {
        let options = WindowOptions::default();
        let limit = |inactive: bool, interactive: bool, thermal_state, power_mode| {
            super::minimum_frame_interval(
                true,
                inactive,
                interactive,
                options.inactive_frame_interval,
                options.low_power_frame_interval,
                options.thermal_frame_interval,
                thermal_state,
                power_mode,
            )
        };
        let low_power = crate::PowerMode::LowPower;
        let balanced = crate::PowerMode::Balanced;
        assert_eq!(
            limit(false, false, ThermalState::Nominal, low_power),
            options.low_power_frame_interval
        );
        assert_eq!(limit(false, true, ThermalState::Nominal, low_power), None);
        assert_eq!(
            limit(true, false, ThermalState::Nominal, balanced),
            options.inactive_frame_interval
        );
        assert_eq!(limit(true, true, ThermalState::Nominal, balanced), None);
        assert_eq!(limit(true, true, ThermalState::Nominal, low_power), None);
        assert_eq!(
            limit(true, true, ThermalState::Serious, low_power),
            options.thermal_frame_interval
        );
        assert_eq!(
            limit(false, true, ThermalState::Critical, balanced),
            options.thermal_frame_interval
        );
    }

    #[test]
    fn an_interactive_hold_lasts_until_its_latest_deadline() {
        let mut tracker = super::InputRateTracker::default();
        let start = super::Instant::now();
        assert!(!tracker.is_interactive_at(start));
        tracker.hold_interactive(start + Duration::from_millis(250));
        tracker.hold_interactive(start + Duration::from_millis(100));
        assert!(tracker.is_interactive_at(start + Duration::from_millis(249)));
        assert!(!tracker.is_interactive_at(start + Duration::from_millis(250)));
    }

    #[test]
    fn scrolls_drags_and_pinches_drive_interactive_motion_and_plain_pointer_moves_do_not() {
        let moved = |pressed_button| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(1.), px(1.)),
                pressed_button,
                modifiers: Modifiers::default(),
            })
        };
        assert!(super::drives_interactive_motion(&PlatformInput::Scroll(
            ScrollEvent::default()
        )));
        assert!(super::drives_interactive_motion(&PlatformInput::Pinch(
            PinchEvent::default()
        )));
        assert!(super::drives_interactive_motion(&moved(Some(
            MouseButton::Left
        ))));
        assert!(super::drives_interactive_motion(&PlatformInput::FileDrop(
            FileDropEvent::Pending {
                position: point(px(1.), px(1.)),
            }
        )));
        assert!(!super::drives_interactive_motion(&moved(None)));
        assert!(!super::drives_interactive_motion(
            &PlatformInput::ModifiersChanged(ModifiersChangedEvent::default())
        ));
    }

    struct AnimatesWhileRendering {
        interactive: bool,
    }

    impl Render for AnimatesWhileRendering {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            if self.interactive {
                window.request_interactive_frame();
            } else {
                window.request_animation_frame();
            }
            div()
        }
    }

    fn animation_frames_presented(
        cx: &mut TestAppContext,
        interactive: bool,
        active: bool,
        power_mode: crate::PowerMode,
    ) -> usize {
        animation_frames_presented_after(cx, interactive, active, power_mode, 0)
    }

    fn animation_frames_presented_after(
        cx: &mut TestAppContext,
        interactive: bool,
        active: bool,
        power_mode: crate::PowerMode,
        inputs_before: usize,
    ) -> usize {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        cx.app.borrow_mut().set_power_mode_for_tests(power_mode);
        let window = cx
            .app
            .borrow_mut()
            .open_window(
                WindowOptions {
                    inactive_frame_interval: Some(Duration::from_secs(3600)),
                    low_power_frame_interval: Some(Duration::from_secs(3600)),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| AnimatesWhileRendering { interactive }),
            )
            .expect("open animating test window");
        let platform_window = cx.test_window(window.into());
        platform_window.simulate_active_status_change(active);
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        let frames = Rc::new(RefCell::new(Vec::new()));
        let _subscription = window
            .update(cx, |_, window, _| {
                let frames = frames.clone();
                window.on_frame_presented(move |timing, _, _| frames.borrow_mut().push(*timing))
            })
            .expect("window");
        window
            .update(cx, |_, window, _| {
                for _ in 0..inputs_before {
                    window.input_rate_tracker.borrow_mut().record_input();
                }
            })
            .expect("window");
        for _ in 0..3 {
            platform_window.simulate_frame_request(RequestFrameOptions::default());
        }
        cx.app
            .borrow_mut()
            .set_power_mode_for_tests(crate::PowerMode::Unknown);
        frames.borrow().len()
    }

    #[gpui::test]
    fn test_interactive_motion_draws_every_frame_in_an_inactive_window(cx: &mut TestAppContext) {
        let balanced = crate::PowerMode::Balanced;
        assert_eq!(
            animation_frames_presented(cx, false, false, balanced),
            0,
            "an ambient animation in an inactive window waits out its frame interval"
        );
        assert_eq!(
            animation_frames_presented(cx, true, false, balanced),
            3,
            "interactive motion in an inactive window presents every frame"
        );
    }

    #[gpui::test]
    fn test_high_rate_input_keeps_the_low_power_limit_on_ambient_animation(
        cx: &mut TestAppContext,
    ) {
        assert_eq!(
            animation_frames_presented_after(cx, false, true, crate::PowerMode::LowPower, 12),
            0,
            "pointer input alone does not lift the Low Power limit from an ambient animation"
        );
    }

    struct RefreshOnScroll {
        deferred: bool,
    }

    impl Render for RefreshOnScroll {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let deferred = self.deferred;
            div()
                .id("scrolls")
                .size_full()
                .on_scroll(move |_, window, cx| {
                    let nested = window.dispatch_event(
                        PlatformInput::KeyUp(crate::KeyUpEvent {
                            keystroke: Default::default(),
                        }),
                        cx,
                    );
                    assert!(!nested.invalidated);
                    if deferred {
                        window.defer(cx, |window, _| window.refresh());
                    } else {
                        window.refresh();
                    }
                })
        }
    }

    struct ScrollsList {
        content_height: Pixels,
        handle: crate::ScrollHandle,
    }

    impl Render for ScrollsList {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("list")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.handle)
                .child(div().w_full().h(self.content_height))
        }
    }

    fn scroll_list(
        platform_window: &mut crate::platform::TestWindow,
        dy: f32,
    ) -> crate::DispatchEventResult {
        let result = platform_window
            .simulate_dispatch(PlatformInput::Scroll(ScrollEvent {
                position: point(px(10.), px(10.)),
                delta: crate::ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            }))
            .expect("dispatch scroll");
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        result
    }

    fn holds_interactive_motion(
        cx: &mut TestAppContext,
        window: crate::WindowHandle<ScrollsList>,
    ) -> bool {
        window
            .update(cx, |_, window, _| {
                window.input_rate_tracker.borrow().is_interactive()
            })
            .expect("window")
    }

    fn end_interactive_hold(cx: &mut TestAppContext, window: crate::WindowHandle<ScrollsList>) {
        window
            .update(cx, |_, window, _| {
                window.input_rate_tracker.borrow_mut().interactive_until = None
            })
            .expect("window");
    }

    fn open_list(
        cx: &mut TestAppContext,
        content_height: Pixels,
    ) -> (
        crate::WindowHandle<ScrollsList>,
        crate::platform::TestWindow,
    ) {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx
            .app
            .borrow_mut()
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|_| ScrollsList {
                    content_height,
                    handle: crate::ScrollHandle::new(),
                })
            })
            .expect("open list window");
        let platform_window = cx.test_window(window.into());
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        (window, platform_window)
    }

    fn list_handle(
        cx: &mut TestAppContext,
        window: crate::WindowHandle<ScrollsList>,
    ) -> crate::ScrollHandle {
        window
            .update(cx, |list, _, _| list.handle.clone())
            .expect("window")
    }

    fn set_content(
        cx: &mut TestAppContext,
        window: crate::WindowHandle<ScrollsList>,
        content_height: Pixels,
        relayout: Option<&crate::platform::TestWindow>,
    ) {
        window
            .update(cx, |list, _, cx| {
                list.content_height = content_height;
                if relayout.is_some() {
                    cx.notify();
                }
            })
            .expect("window");
        if let Some(platform_window) = relayout {
            platform_window.simulate_frame_request(RequestFrameOptions {
                require_presentation: true,
                ..Default::default()
            });
        }
    }

    fn list_scrolling_past(
        cx: &mut TestAppContext,
        range: Pixels,
    ) -> (
        crate::WindowHandle<ScrollsList>,
        crate::platform::TestWindow,
        crate::ScrollHandle,
        Pixels,
    ) {
        let (window, platform_window) = open_list(cx, px(100_000.));
        let handle = list_handle(cx, window);
        let viewport = handle.bounds().size.height;
        set_content(cx, window, viewport + range, Some(&platform_window));
        assert_eq!(handle.max_offset().y, range);
        (window, platform_window, handle, viewport)
    }

    #[gpui::test]
    fn test_a_scroll_that_moves_nothing_neither_redraws_nor_holds_interactive_motion(
        cx: &mut TestAppContext,
    ) {
        let (fitting, mut fitting_window) = open_list(cx, px(10.));
        let result = scroll_list(&mut fitting_window, -40.);
        assert!(
            !result.invalidated,
            "a scroll over a list that fits redraws nothing"
        );
        assert!(
            !holds_interactive_motion(cx, fitting),
            "a scroll over a list that fits holds no interactive motion"
        );

        let (long, mut long_window) = open_list(cx, px(100_000.));
        let moved = scroll_list(&mut long_window, -40.);
        assert!(moved.invalidated, "a scroll that moves the list redraws it");
        assert!(
            holds_interactive_motion(cx, long),
            "a scroll that moves the list holds interactive motion"
        );
        scroll_list(&mut long_window, -1_000_000.);
        end_interactive_hold(cx, long);
        let pinned = scroll_list(&mut long_window, -40.);
        assert!(
            !pinned.invalidated,
            "a scroll past the end of a list pinned there redraws nothing"
        );
        assert!(
            !holds_interactive_motion(cx, long),
            "a scroll past the end of a list pinned there holds no interactive motion"
        );
        let back = scroll_list(&mut long_window, 40.);
        assert!(
            back.invalidated,
            "a scroll back from the end moves the list at once"
        );
    }

    #[gpui::test]
    fn test_a_saved_offset_set_before_its_layout_survives_a_scroll_in_the_same_frame(
        cx: &mut TestAppContext,
    ) {
        let (window, mut platform_window, handle, viewport) = list_scrolling_past(cx, px(100.));
        set_content(cx, window, viewport + px(1_000.), None);
        handle.set_offset(point(px(0.), px(-600.)));
        let result = scroll_list(&mut platform_window, -10.);
        assert!(result.invalidated);
        assert_eq!(
            handle.offset().y,
            px(-610.),
            "a pane's restored offset outside the last layout's range keeps the scroll on top of it"
        );
    }

    #[gpui::test]
    fn test_a_programmatic_scroll_and_a_wheel_event_in_one_frame_both_land(
        cx: &mut TestAppContext,
    ) {
        let (_, mut platform_window, handle, _) = list_scrolling_past(cx, px(1_000.));
        handle.set_offset(point(px(0.), px(-50.)));
        let result = scroll_list(&mut platform_window, -10.);
        assert!(result.invalidated);
        assert_eq!(handle.offset().y, px(-60.));
    }

    #[gpui::test]
    fn test_a_pinned_list_with_a_queued_layout_keeps_the_first_wheel_event(
        cx: &mut TestAppContext,
    ) {
        let mut offsets = Vec::new();
        for range in [px(100.), px(300.)] {
            for next_frame in [false, true] {
                let (window, mut platform_window, handle, viewport) =
                    list_scrolling_past(cx, px(100.));
                scroll_list(&mut platform_window, -1_000.);
                assert_eq!(handle.offset().y, px(-100.));
                end_interactive_hold(cx, window);
                let settled = window
                    .update(cx, |_, window, _| window.pending_frame_demand())
                    .expect("window");
                assert!(!settled.dirty);
                assert_eq!(settled.next_frame_callbacks, 0);
                set_content(cx, window, viewport + range, None);
                window
                    .update(cx, |_, window, cx| {
                        if next_frame {
                            let entity = cx.entity().entity_id();
                            window.on_next_frame(move |_, cx| cx.notify(entity));
                        } else {
                            cx.notify();
                        }
                    })
                    .expect("queue layout");
                let pending = window
                    .update(cx, |_, window, _| window.pending_frame_demand())
                    .expect("window");
                assert_eq!(pending.dirty, !next_frame);
                assert_eq!(pending.next_frame_callbacks, usize::from(next_frame));
                platform_window
                    .simulate_dispatch(PlatformInput::Scroll(ScrollEvent {
                        position: point(px(10.), px(10.)),
                        delta: crate::ScrollDelta::Pixels(point(px(0.), px(-10.))),
                        ..Default::default()
                    }))
                    .expect("one wheel event before layout");
                platform_window.simulate_frame_request(RequestFrameOptions {
                    require_presentation: true,
                    ..Default::default()
                });
                assert_eq!(handle.max_offset().y, range);
                offsets.push(handle.offset().y);
            }
        }
        assert_eq!(
            offsets,
            vec![px(-100.), px(-100.), px(-110.), px(-110.)],
            "queued layouts preserve one wheel event within the new range and clamp it when the range stays pinned"
        );
    }

    #[gpui::test]
    fn test_a_scroll_whose_redraw_is_deferred_still_holds_interactive_motion(
        cx: &mut TestAppContext,
    ) {
        assert_scroll_after_nested_input(cx, true);
    }

    #[gpui::test]
    fn a_nested_key_up_cannot_relabel_a_scroll_refresh(cx: &mut TestAppContext) {
        assert_scroll_after_nested_input(cx, false);
    }

    fn assert_scroll_after_nested_input(cx: &mut TestAppContext, deferred: bool) {
        cx.app.borrow_mut().mode = crate::app::GpuiMode::Production;
        let window = cx
            .app
            .borrow_mut()
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|_| RefreshOnScroll { deferred })
            })
            .expect("open scrolling test window");
        let mut platform_window = cx.test_window(window.into());
        platform_window.simulate_frame_request(RequestFrameOptions::default());
        let _subscription = window
            .update(cx, |_, window, _| window.on_frame_activity(|_, _, _| {}))
            .expect("window");
        let result = platform_window
            .simulate_dispatch(PlatformInput::Scroll(ScrollEvent {
                position: point(px(10.), px(10.)),
                ..Default::default()
            }))
            .expect("dispatch scroll");
        assert!(
            result.invalidated,
            "the refresh counts as the scroll's redraw"
        );
        let key_up = platform_window
            .simulate_dispatch(PlatformInput::KeyUp(crate::KeyUpEvent {
                keystroke: Default::default(),
            }))
            .expect("dispatch key up");
        assert!(!key_up.invalidated);
        let held = window
            .update(cx, |_, window, _| {
                assert_eq!(
                    window.take_frame_input().map(|(kind, _)| kind),
                    Some("scroll")
                );
                window.refresh();
                assert!(window.take_frame_input().is_none());
                window.input_rate_tracker.borrow().is_interactive()
            })
            .expect("window");
        assert!(held, "a scroll that redraws holds interactive motion");
    }

    #[gpui::test]
    fn test_interactive_motion_draws_every_frame_in_low_power_mode(cx: &mut TestAppContext) {
        let low_power = crate::PowerMode::LowPower;
        assert_eq!(
            animation_frames_presented(cx, false, true, low_power),
            0,
            "an ambient animation in Low Power Mode waits out its frame interval"
        );
        assert_eq!(
            animation_frames_presented(cx, true, true, low_power),
            3,
            "interactive motion in Low Power Mode presents every frame"
        );
    }

    struct EmptyView;

    impl Render for EmptyView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct OpensWindowOnPaint {
        opened: Rc<Cell<bool>>,
    }

    impl Render for OpensWindowOnPaint {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let opened = self.opened.clone();
            div()
                .size_full()
                .child(canvas(
                    |_, _, _| {},
                    move |_, _, _window, cx| {
                        if !opened.replace(true) {
                            cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| EmptyView))
                                .unwrap();
                        }
                    },
                ))
                // Siblings painted after the canvas: their elements were
                // allocated in the arena before the nested draw, so they detect
                // a mid-draw arena clear when painted afterwards.
                .child(div().child("after"))
        }
    }

    /// Opening a window synchronously draws it and requests an element arena
    /// clear. When that happens from within another window's draw (here: from
    /// an element's paint), the clear must be deferred until the outer draw
    /// finishes, or the outer draw's arena-allocated elements would be freed
    /// out from under it.
    #[test]
    fn test_window_opened_during_draw_defers_arena_clear() {
        let mut cx = TestAppContext::single();

        let opened = Rc::new(Cell::new(false));
        // add_window draws once, which runs the nested open_window mid-draw.
        let window = cx.add_window({
            let opened = opened.clone();
            move |_, _| OpensWindowOnPaint { opened }
        });

        assert!(opened.get());
        assert_eq!(cx.windows().len(), 2);

        // The deferred clear must actually run once the outer draw unwinds:
        // subsequent draws of both windows work against a fresh arena.
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }

    #[test]
    fn test_scale_factor_change_preserves_bounds_and_survives_resize() {
        let mut cx = TestAppContext::single();
        let window = cx.add_window(|_, _| EmptyView);
        let handle: AnyWindowHandle = window.into();
        let window_state = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, _| {
                (
                    window.scale_factor(),
                    window.bounds(),
                    window.viewport_size(),
                )
            })
            .unwrap()
        };

        let (scale_factor, mut expected_bounds, _) = window_state(&mut cx);
        assert_eq!(scale_factor, 2.0);

        for (scale_factor, resized_size) in [
            (1.0, size(px(800.), px(600.))),
            (1.25, size(px(640.), px(480.))),
            (2.0, size(px(1024.), px(768.))),
        ] {
            cx.simulate_window_scale_factor_change(handle, scale_factor);
            assert_eq!(
                window_state(&mut cx),
                (scale_factor, expected_bounds, expected_bounds.size)
            );

            cx.simulate_window_resize(handle, resized_size);
            expected_bounds.size = resized_size;
            assert_eq!(
                window_state(&mut cx),
                (scale_factor, expected_bounds, resized_size)
            );
        }
    }

    #[gpui::test]
    fn test_fullscreen_toggle_reports_current_bounds(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        let handle = AnyWindowHandle::from(window);
        let notifications = Rc::new(Cell::new(0));
        window
            .update(cx, {
                let notifications = notifications.clone();
                |_, window, cx| {
                    cx.observe_window_bounds(window, move |_, _, _| {
                        notifications.set(notifications.get() + 1)
                    })
                    .detach();
                }
            })
            .unwrap();
        let window_state = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, _| {
                (
                    window.is_fullscreen(),
                    window.bounds().size,
                    window.viewport_size(),
                )
            })
            .unwrap()
        };
        let initial_size = window_state(cx).1;

        window
            .update(cx, |_, window, _| window.toggle_fullscreen())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(window_state(cx), (true, initial_size, initial_size));
        assert_eq!(notifications.get(), 1);

        let resized_size = size(px(800.), px(600.));
        window
            .update(cx, |_, window, _| window.toggle_fullscreen())
            .unwrap();
        cx.simulate_window_resize(handle, resized_size);
        cx.run_until_parked();
        assert_eq!(window_state(cx), (false, resized_size, resized_size));
    }

    /// Platforms that stop requesting frames for idle windows (currently web)
    /// rely on the frame waker firing whenever frame demand arises; a demand
    /// source that skips the waker shows up there as a window that silently
    /// stops repainting until unrelated activity wakes it.
    #[gpui::test]
    fn test_frame_waker_fires_on_frame_demand(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        let test_window = cx.test_window(window.into());
        // This test exercises idle wakeups, not the inactive-window frame limit.
        test_window.simulate_active_status_change(true);

        // Windows start dirty, and that can predate waker installation;
        // installing the waker must deliver the pending wake or the first
        // frame would never be requested.
        assert!(
            test_window.frame_wake_count() >= 1,
            "opening a window must wake the frame source for the initial frame"
        );

        // Serve outstanding demand (present the frame drawn by `add_window`).
        test_window.simulate_frame_request(RequestFrameOptions::default());

        // An idle window must not wake on clean frames or plain updates, or
        // the frame source could never stop.
        let baseline = test_window.frame_wake_count();
        test_window.simulate_frame_request(RequestFrameOptions::default());
        window.update(cx, |_, _, _| {}).unwrap();
        assert_eq!(
            test_window.frame_wake_count(),
            baseline,
            "clean frames and non-notifying updates must not wake the frame source"
        );

        // Notifying a view in an idle window is the core demand signal.
        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        assert!(
            test_window.frame_wake_count() > baseline,
            "notifying a view in an idle window must wake the frame source"
        );

        // Serving that demand returns to idle without further wakes.
        test_window.simulate_frame_request(RequestFrameOptions::default());
        let baseline = test_window.frame_wake_count();
        test_window.simulate_frame_request(RequestFrameOptions::default());
        assert_eq!(
            test_window.frame_wake_count(),
            baseline,
            "serving demand must return the window to idle"
        );

        // Next-frame callbacks create demand without dirtying the window.
        window
            .update(cx, |_, window, _| window.on_next_frame(|_, _| {}))
            .unwrap();
        assert!(
            test_window.frame_wake_count() > baseline,
            "scheduling a next-frame callback in an idle window must wake the frame source"
        );
    }

    /// A frame request that arrives while next-frame callbacks are pending
    /// must never strand them: either the frame runs them, or (when the
    /// inactive-window frame-rate throttle defers the frame) the waker fires
    /// so another request is delivered.
    #[gpui::test]
    fn test_pending_next_frame_callbacks_are_not_stranded(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        let test_window = cx.test_window(window.into());
        // Establish a recent last-frame time so the inactive-window throttle
        // can engage on the next request.
        test_window.simulate_frame_request(RequestFrameOptions::default());

        let callback_ran = Rc::new(Cell::new(false));
        window
            .update(cx, {
                let callback_ran = callback_ran.clone();
                move |_, window, _| {
                    window.on_next_frame(move |_, _| callback_ran.set(true));
                }
            })
            .unwrap();

        let baseline = test_window.frame_wake_count();
        test_window.simulate_frame_request(RequestFrameOptions::default());
        // The test window is inactive, so this request throttles to ~30fps
        // when it lands within the throttle interval of the previous frame
        // (the common case here, but timing-dependent): the callback is
        // deferred and the waker must re-arm the frame source. On a slow run
        // the request instead lands outside the interval and runs the
        // callback directly.
        assert!(
            test_window.frame_wake_count() > baseline || callback_ran.get(),
            "a frame request with pending next-frame callbacks must either run them or re-arm the frame source"
        );
    }

    #[gpui::test]
    fn test_window_reports_no_raw_handle_instead_of_panicking(cx: &mut TestAppContext) {
        use raw_window_handle::{HandleError, HasDisplayHandle as _, HasWindowHandle as _};

        let window = cx.add_window(|_, _| EmptyView);
        window
            .update(cx, |_, window, _| {
                assert!(matches!(
                    window.window_handle(),
                    Err(HandleError::NotSupported)
                ));
                assert!(matches!(
                    window.display_handle(),
                    Err(HandleError::NotSupported)
                ));
            })
            .unwrap();
    }

    #[gpui::test]
    fn test_appearance_change_runs_after_app_update(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        let observed_appearance = Rc::new(Cell::new(None));
        let _subscription = window
            .update(cx, {
                let observed_appearance = observed_appearance.clone();
                move |_, window, _| {
                    window.observe_window_appearance(move |window, _| {
                        observed_appearance.set(Some(window.appearance()));
                    })
                }
            })
            .unwrap();
        let test_window = cx.test_window(window.into());

        cx.update(|_| {
            test_window.simulate_appearance_change(WindowAppearance::Dark);
            assert_eq!(observed_appearance.get(), None);
        });
        cx.run_until_parked();

        assert_eq!(observed_appearance.get(), Some(WindowAppearance::Dark));
    }

    #[gpui::test]
    fn appearance_change_redraws_only_when_the_appearance_differs(cx: &mut TestAppContext) {
        struct CountsRenders(Rc<Cell<usize>>);

        impl Render for CountsRenders {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.0.set(self.0.get() + 1);
                div()
            }
        }

        let renders = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let renders = renders.clone();
            move |_, _| CountsRenders(renders)
        });
        let notices = Rc::new(Cell::new(0));
        let _subscription = window
            .update(cx, {
                let notices = notices.clone();
                move |_, window, _| {
                    window.observe_window_appearance(move |_, _| notices.set(notices.get() + 1))
                }
            })
            .unwrap();
        cx.run_until_parked();
        let test_window = cx.test_window(window.into());
        let change_to = |appearance, cx: &mut TestAppContext| {
            let before = renders.get();
            cx.update(|_| test_window.simulate_appearance_change(appearance));
            cx.run_until_parked();
            renders.get() - before
        };

        assert_eq!(change_to(WindowAppearance::Dark, cx), 1);
        assert_eq!(change_to(WindowAppearance::Dark, cx), 0);
        assert_eq!(change_to(WindowAppearance::Light, cx), 1);
        assert_eq!(notices.get(), 3);
        assert_eq!(
            window
                .update(cx, |_, window, _| window.appearance())
                .unwrap(),
            WindowAppearance::Light
        );
    }

    #[gpui::test]
    fn resize_inside_app_update_reaches_the_window_once_after_it(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        let bounds_changes = Rc::new(Cell::new(0));
        let _subscription = window
            .update(cx, {
                let bounds_changes = bounds_changes.clone();
                move |_, window, cx| {
                    cx.observe_window_bounds(window, move |_, _, _| {
                        bounds_changes.set(bounds_changes.get() + 1);
                    })
                }
            })
            .unwrap();
        let mut test_window = cx.test_window(window.into());
        let viewport = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, _| window.viewport_size())
                .unwrap()
        };

        cx.update(|_| {
            test_window.simulate_resize(size(px(1000.), px(700.)));
            test_window.simulate_scale_factor_change(1.);
            test_window.simulate_resize(size(px(800.), px(600.)));
            assert_eq!(bounds_changes.get(), 0);
        });
        cx.run_until_parked();

        assert_eq!(bounds_changes.get(), 1);
        assert_eq!(viewport(cx), size(px(800.), px(600.)));

        test_window.simulate_resize(size(px(1200.), px(900.)));
        assert_eq!(bounds_changes.get(), 2);
        assert_eq!(viewport(cx), size(px(1200.), px(900.)));
        cx.run_until_parked();
        assert_eq!(bounds_changes.get(), 2);
    }

    #[gpui::test]
    fn queued_frame_callback_wakes_a_parked_render_loop(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Empty);
        let test_window = cx.test_window(window.into());

        assert!(test_window.simulate_scheduled_frame());
        assert!(test_window.simulate_scheduled_frame());
        assert!(!test_window.frame_scheduled());

        cx.update_window(window.into(), |_, window, _| {
            window.active.set(true);
            window.on_next_frame(|_, _| {});
        })
        .unwrap();
        assert!(
            test_window.frame_scheduled(),
            "queuing work on a parked window must wake the render loop"
        );

        assert!(test_window.simulate_scheduled_frame());
        assert!(
            test_window.frame_scheduled(),
            "presenting the frame must await one compositor callback"
        );
        assert!(test_window.simulate_scheduled_frame());
        assert!(!test_window.frame_scheduled());
    }

    #[gpui::test]
    fn pending_presentation_wakes_a_parked_render_loop(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Empty);
        let test_window = cx.test_window(window.into());

        assert!(test_window.simulate_scheduled_frame());
        assert!(test_window.simulate_scheduled_frame());
        assert!(!test_window.frame_scheduled());

        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        assert!(
            test_window.frame_scheduled(),
            "a rendered scene awaiting presentation must wake the render loop"
        );
    }

    #[gpui::test]
    fn callback_queued_during_a_frame_requests_a_follow_up(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Empty);
        let test_window = cx.test_window(window.into());

        let callback_ran = Rc::new(Cell::new(false));
        cx.update_window(window.into(), |_, window, _| {
            // Inactive windows are frame-rate throttled, which would defer the
            // ticks this test drives manually.
            window.active.set(true);
            let callback_ran = callback_ran.clone();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |_, _| callback_ran.set(true));
            });
        })
        .unwrap();

        assert!(test_window.simulate_scheduled_frame());
        assert!(!callback_ran.get());
        assert!(
            test_window.frame_scheduled(),
            "a callback queued mid-frame must schedule a follow-up before the loop parks"
        );

        assert!(test_window.simulate_scheduled_frame());
        assert!(callback_ran.get());
    }

    struct RootView {
        explicit_size: bool,
        child_bounds: Rc<Cell<Bounds<Pixels>>>,
    }

    impl Render for RootView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let child_bounds = self.child_bounds.clone();
            let root = div().flex().flex_col().child(
                canvas(
                    move |bounds, _, _| child_bounds.set(bounds),
                    |_, _, _, _| {},
                )
                .size_full(),
            );
            if self.explicit_size {
                root.w(px(300.)).h(px(200.))
            } else {
                root
            }
        }
    }

    #[test]
    fn auto_sized_window_root_fills_the_window() {
        let mut cx = TestAppContext::single();
        let child_bounds = Rc::new(Cell::new(Bounds::default()));
        let window = cx.add_window({
            let child_bounds = child_bounds.clone();
            move |_, _| RootView {
                explicit_size: false,
                child_bounds,
            }
        });

        let viewport_size = cx
            .update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                window.viewport_size()
            })
            .unwrap();

        assert_eq!(child_bounds.get().size, viewport_size);
    }

    #[test]
    fn explicitly_sized_window_root_keeps_its_size() {
        let mut cx = TestAppContext::single();
        let child_bounds = Rc::new(Cell::new(Bounds::default()));
        let window = cx.add_window({
            let child_bounds = child_bounds.clone();
            move |_, _| RootView {
                explicit_size: true,
                child_bounds,
            }
        });

        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();

        assert_eq!(child_bounds.get().size, size(px(300.), px(200.)));
    }

    struct TextDragView;

    impl Render for TextDragView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("text-drag")
                .size_full()
                .on_drag("dragged text".to_string(), |_, _, _, cx| cx.new(|_| Empty))
                .external_drag_payload(|text: &String, _, _| {
                    Some(ExternalDragPayload::Text(text.clone()))
                })
        }
    }

    #[gpui::test]
    fn text_drag_is_offered_to_the_platform_when_it_leaves_the_window(cx: &mut TestAppContext) {
        let window: AnyWindowHandle = cx.add_window(|_, _| TextDragView).into();
        cx.test_window(window).set_start_external_drag_result(true);
        let update_result = cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            for event in [
                MouseDownEvent {
                    position: point(px(10.), px(10.)),
                    button: MouseButton::Left,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                MouseMoveEvent {
                    position: point(px(20.), px(20.)),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }
                .to_platform_input(),
            ] {
                window.dispatch_event(event, cx);
            }
            assert!(cx.active_drag.is_some());
            window.dispatch_event(
                MouseMoveEvent {
                    position: point(px(-1.), px(20.)),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(cx.active_drag.is_none());
        });
        assert!(update_result.is_ok(), "{update_result:?}");
        assert_eq!(
            cx.test_window(window).external_drag_texts(),
            ["dragged text"]
        );
        assert!(cx.test_window(window).external_drag_files().is_empty());
    }

    #[gpui::test]
    fn a11y_root_node_covers_the_window(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| crate::EmptyView);
        cx.update(|window, _| window.activate_a11y_for_tests());

        for window_size in [size(px(400.), px(300.)), size(px(250.), px(500.))] {
            cx.simulate_resize(window_size);
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let update = window.a11y_tree_for_tests().unwrap();
                let (_, root) = update
                    .nodes
                    .iter()
                    .find(|(id, _)| *id == super::a11y::ROOT_NODE_ID)
                    .unwrap();
                let scale_factor = window.scale_factor();
                assert_eq!(
                    root.bounds(),
                    Some(accesskit::Rect {
                        x0: 0.,
                        y0: 0.,
                        x1: f64::from(window_size.width.0 * scale_factor),
                        y1: f64::from(window_size.height.0 * scale_factor),
                    })
                );
            });
        }
    }

    struct FileDragView {
        path: PathBuf,
        observed_drag_moves: Rc<RefCell<Vec<Point<Pixels>>>>,
        observed_drops: Rc<RefCell<Vec<PathBuf>>>,
    }

    struct FileDropExitView(Rc<Cell<usize>>);

    impl Render for FileDropExitView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().on_file_drop_exit({
                let observed_file_drop_exit = self.0.clone();
                move |_, _, _| observed_file_drop_exit.set(observed_file_drop_exit.get() + 1)
            })
        }
    }

    impl Render for FileDragView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("file-drag")
                .size_full()
                .on_drag(self.path.clone(), |_, _, _, cx| cx.new(|_| Empty))
                .external_drag_payload(|path: &PathBuf, _, _| {
                    Some(ExternalDragPayload::Files(FileDragPaths::new([(
                        path.clone(),
                        true,
                    )])))
                })
                .on_drag_move({
                    let observed_drag_moves = self.observed_drag_moves.clone();
                    move |event: &DragMoveEvent<PathBuf>, _, _| {
                        observed_drag_moves.borrow_mut().push(event.event.position);
                    }
                })
                .on_drop({
                    let observed_drops = self.observed_drops.clone();
                    move |path: &PathBuf, _, _| observed_drops.borrow_mut().push(path.clone())
                })
        }
    }

    #[gpui::test]
    fn file_drag_is_promoted_once_and_restored_in_source_window(cx: &mut TestAppContext) {
        struct Drag {
            window: AnyWindowHandle,
            observed_drag_moves: Rc<RefCell<Vec<Point<Pixels>>>>,
            observed_drops: Rc<RefCell<Vec<PathBuf>>>,
        }

        fn start_drag(cx: &mut TestAppContext, path: PathBuf, platform_result: bool) -> Drag {
            let observed_drag_moves = Rc::new(RefCell::new(Vec::new()));
            let observed_drops = Rc::new(RefCell::new(Vec::new()));
            let window: AnyWindowHandle = cx
                .add_window({
                    let observed_drag_moves = observed_drag_moves.clone();
                    let observed_drops = observed_drops.clone();
                    move |_, _| FileDragView {
                        path,
                        observed_drag_moves,
                        observed_drops,
                    }
                })
                .into();
            cx.test_window(window)
                .set_start_external_drag_result(platform_result);

            let update_result = cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_event(
                    MouseDownEvent {
                        position: point(px(10.), px(10.)),
                        button: MouseButton::Left,
                        modifiers: Default::default(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseMoveEvent {
                        position: point(px(20.), px(20.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Default::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
                assert!(cx.active_drag.is_some());
            });
            assert!(
                update_result.is_ok(),
                "failed to start drag: {update_result:?}"
            );

            assert!(cx.test_window(window).external_drag_files().is_empty());
            Drag {
                window,
                observed_drag_moves,
                observed_drops,
            }
        }

        let successful_path = PathBuf::from("/tmp/successful-drag");
        let successful = start_drag(cx, successful_path.clone(), true);
        let outside_position = point(px(-1.), px(20.));
        let update_result = cx.update_window(successful.window, |_, window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position: outside_position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(cx.active_drag.is_none());
        });
        assert!(
            update_result.is_ok(),
            "failed to promote drag: {update_result:?}"
        );
        assert_eq!(
            cx.test_window(successful.window).external_drag_files(),
            [(successful_path.clone(), true)]
        );
        // Views must still see the move that leaves the window, otherwise they never learn to tear
        // down the drag state they built up while the pointer was inside.
        assert_eq!(
            successful.observed_drag_moves.borrow().last(),
            Some(&outside_position)
        );

        let first_destination_exit_count = Rc::new(Cell::new(0));
        let first_destination: AnyWindowHandle = cx
            .add_window({
                let first_destination_exit_count = first_destination_exit_count.clone();
                move |_, _| FileDropExitView(first_destination_exit_count)
            })
            .into();
        let second_destination_exit_count = Rc::new(Cell::new(0));
        let second_destination: AnyWindowHandle = cx
            .add_window({
                let second_destination_exit_count = second_destination_exit_count.clone();
                move |_, _| FileDropExitView(second_destination_exit_count)
            })
            .into();
        let reentry_position = point(px(30.), px(30.));
        let external_paths = || ExternalPaths([successful_path.clone()].into_iter().collect());
        let update_result = cx.update_window(first_destination, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_event(
                FileDropEvent::Entered {
                    position: reentry_position,
                    paths: external_paths(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(
                cx.active_drag
                    .as_ref()
                    .is_some_and(|drag| drag.value.downcast_ref::<ExternalPaths>().is_some())
            );
            window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
            assert!(cx.active_drag.is_none());
            assert_eq!(first_destination_exit_count.get(), 1);
            assert_eq!(second_destination_exit_count.get(), 0);
        });
        assert!(
            update_result.is_ok(),
            "failed to handle drag in first destination window: {update_result:?}"
        );

        let update_result = cx.update_window(second_destination, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse("down").expect("valid keystroke"),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(
                FileDropEvent::Entered {
                    position: reentry_position,
                    paths: external_paths(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(
                cx.active_drag
                    .as_ref()
                    .is_some_and(|drag| drag.value.downcast_ref::<ExternalPaths>().is_some())
            );
            assert_eq!(first_destination_exit_count.get(), 1);
            assert_eq!(second_destination_exit_count.get(), 0);

            window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
            assert!(cx.active_drag.is_none());
            assert_eq!(first_destination_exit_count.get(), 1);
            assert_eq!(second_destination_exit_count.get(), 1);
        });
        assert!(
            update_result.is_ok(),
            "failed to handle drag in second destination window: {update_result:?}"
        );

        let update_result = cx.update_window(successful.window, |_, window, cx| {
            window.dispatch_event(
                FileDropEvent::Entered {
                    position: reentry_position,
                    paths: external_paths(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(
                cx.active_drag
                    .as_ref()
                    .is_some_and(|drag| drag.value.downcast_ref::<PathBuf>().is_some())
            );
            assert_eq!(
                successful.observed_drag_moves.borrow().last(),
                Some(&reentry_position)
            );

            window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
            assert!(cx.active_drag.is_none());

            window.dispatch_event(
                FileDropEvent::Entered {
                    position: reentry_position,
                    paths: external_paths(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(
                cx.active_drag
                    .as_ref()
                    .is_some_and(|drag| drag.value.downcast_ref::<PathBuf>().is_some())
            );

            window.dispatch_event(
                FileDropEvent::Submit {
                    position: reentry_position,
                }
                .to_platform_input(),
                cx,
            );
            assert_eq!(
                successful.observed_drops.borrow().as_slice(),
                std::slice::from_ref(&successful_path)
            );
            assert!(cx.active_drag.is_none());

            window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
            assert!(cx.active_drag.is_none());
            window.dispatch_event(FileDropEvent::Ended.to_platform_input(), cx);
            assert!(cx.active_drag.is_none());

            window.dispatch_event(
                FileDropEvent::Entered {
                    position: reentry_position,
                    paths: external_paths(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(
                cx.active_drag
                    .as_ref()
                    .is_some_and(|drag| drag.value.downcast_ref::<ExternalPaths>().is_some())
            );
            window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
        });
        assert!(
            update_result.is_ok(),
            "failed to restore drag in source window: {update_result:?}"
        );

        let cancelled_path = PathBuf::from("/tmp/cancelled-drag");
        let cancelled = start_drag(cx, cancelled_path.clone(), true);
        let update_result = cx.update_window(cancelled.window, |_, window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position: outside_position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(cx.active_drag.is_none());

            window.dispatch_event(
                FileDropEvent::Entered {
                    position: reentry_position,
                    paths: ExternalPaths([cancelled_path].into_iter().collect()),
                }
                .to_platform_input(),
                cx,
            );
            assert!(
                cx.active_drag
                    .as_ref()
                    .is_some_and(|drag| drag.value.downcast_ref::<PathBuf>().is_some())
            );
            assert!(cx.stop_active_drag(window));
            assert!(cx.active_drag.is_none());
        });
        assert!(
            update_result.is_ok(),
            "failed to cancel restored drag: {update_result:?}"
        );
        assert!(!cx.update(|cx| cx.end_platform_drag(cancelled.window.window_id())));

        let removed_path = PathBuf::from("/tmp/removed-window-drag");
        let removed = start_drag(cx, removed_path, true);
        let removed_window_id = removed.window.window_id();
        let update_result = cx.update_window(removed.window, |_, window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position: outside_position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(cx.active_drag.is_none());
            window.remove_window();
        });
        assert!(
            update_result.is_ok(),
            "failed to remove drag source window: {update_result:?}"
        );
        assert!(!cx.update(|cx| cx.end_platform_drag(removed_window_id)));

        let failed_path = PathBuf::from("/tmp/failed-drag");
        let failed = start_drag(cx, failed_path.clone(), false);
        let update_result = cx.update_window(failed.window, |_, window, cx| {
            for x_position in [-1., -2.] {
                window.dispatch_event(
                    MouseMoveEvent {
                        position: point(px(x_position), px(20.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Default::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
            }
            assert!(cx.active_drag.is_some());
        });
        assert!(
            update_result.is_ok(),
            "failed to retain drag after platform failure: {update_result:?}"
        );
        assert_eq!(
            cx.test_window(failed.window).external_drag_files(),
            [(failed_path, true)]
        );
    }

    struct FocusForwarder {
        a: FocusHandle,
        b: FocusHandle,
    }

    impl Render for FocusForwarder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(div().w(px(50.)).h(px(50.)).track_focus(&self.a))
                .child(div().w(px(50.)).h(px(50.)).track_focus(&self.b))
        }
    }

    /// When a focus listener moves focus again (e.g. a dock forwarding focus to its
    /// active panel), the resulting focus events must be dispatched without waiting
    /// for an unrelated redraw of the window.
    #[gpui::test]
    fn test_focus_moved_by_focus_listener_is_dispatched(cx: &mut TestAppContext) {
        let b_focus_count = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let b_focus_count = b_focus_count.clone();
            move |window, cx| {
                let a = cx.focus_handle();
                let b = cx.focus_handle();
                cx.on_focus(&a, window, |this: &mut FocusForwarder, window, cx| {
                    let b = this.b.clone();
                    window.focus(&b, cx);
                })
                .detach();
                cx.on_focus(&b, window, move |_, _, _| {
                    b_focus_count.set(b_focus_count.get() + 1);
                })
                .detach();
                FocusForwarder { a, b }
            }
        });

        window
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.executor().run_until_parked();

        window
            .update(cx, |this, window, cx| {
                let a = this.a.clone();
                window.focus(&a, cx);
            })
            .unwrap();
        cx.executor().run_until_parked();

        window
            .update(cx, |this, window, _| {
                assert!(this.b.is_focused(window));
            })
            .unwrap();
        assert_eq!(b_focus_count.get(), 1);
    }

    #[gpui::test]
    fn claimed_touch_drag_receives_movement_and_release(cx: &mut TestAppContext) {
        let events = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let events = events.clone();
            move |_, _| TouchDragListener { events }
        });
        let touch = TouchId(1);

        dispatch_touch(window, cx, touch, TouchPhase::Started, 10.);
        dispatch_touch(window, cx, touch, TouchPhase::Moved, 30.);
        dispatch_touch(window, cx, touch, TouchPhase::Ended, 40.);

        assert_eq!(
            events.borrow().as_slice(),
            [
                (TouchPhase::Started, px(10.)),
                (TouchPhase::Moved, px(30.)),
                (TouchPhase::Ended, px(40.)),
            ]
        );
    }

    #[gpui::test]
    fn back_gesture_is_claimed_by_the_innermost_listener(cx: &mut TestAppContext) {
        let claims = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let claims = claims.clone();
            move |_, _| BackListeners { claims }
        });
        let dispatch_back = |cx: &mut TestAppContext, x: f32| {
            window
                .update(cx, |_, window, cx| {
                    window
                        .dispatch_event(
                            BackGestureEvent {
                                phase: BackGesturePhase::Started,
                                start_position: point(px(x), px(10.)),
                                progress: 0.,
                            }
                            .to_platform_input(),
                            cx,
                        )
                        .default_prevented
                })
                .unwrap()
        };
        assert!(dispatch_back(cx, 10.));
        assert!(dispatch_back(cx, 80.));
        assert!(!dispatch_back(cx, 150.));
        assert_eq!(claims.borrow().as_slice(), ["inner", "outer"]);
    }

    struct BackListeners {
        claims: Rc<RefCell<Vec<&'static str>>>,
    }

    impl Render for BackListeners {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let claim = |name: &'static str| {
                let claims = self.claims.clone();
                move |_: &BackGestureEvent, _: &mut Window, _: &mut crate::App| {
                    claims.borrow_mut().push(name)
                }
            };
            div().size_full().child(
                div()
                    .w(px(100.))
                    .h_full()
                    .on_back_gesture(claim("outer"))
                    .child(div().w(px(50.)).h_full().on_back_gesture(claim("inner"))),
            )
        }
    }

    struct TouchDragListener {
        events: Rc<RefCell<Vec<(TouchPhase, Pixels)>>>,
    }

    impl Render for TouchDragListener {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let events = self.events.clone();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &TouchDragEvent, phase, window, _cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        events.borrow_mut().push((event.phase, event.position.x));
                        if event.phase == TouchPhase::Started {
                            window.prevent_default();
                        }
                    });
                },
            )
        }
    }

    #[gpui::test]
    fn long_press_is_claimed_only_when_started_prevents_default(cx: &mut TestAppContext) {
        for response in [
            LongPressResponse::PreventDefault,
            LongPressResponse::StopPropagation,
            LongPressResponse::None,
        ] {
            let phases = Rc::new(RefCell::new(Vec::new()));
            let window = cx.add_window({
                let phases = phases.clone();
                move |_, _| LongPressListener { phases, response }
            });
            dispatch_touch(window, cx, TouchId(1), TouchPhase::Started, 0.);
            cx.executor().advance_clock(Duration::from_millis(501));
            cx.executor().run_until_parked();
            window
                .update(cx, |_, window, _| {
                    assert_eq!(
                        window.long_press_capture.is_some(),
                        response == LongPressResponse::PreventDefault
                    );
                })
                .unwrap();
            dispatch_touch(window, cx, TouchId(1), TouchPhase::Moved, 2.);
            dispatch_touch(window, cx, TouchId(1), TouchPhase::Ended, 2.);
            window
                .update(cx, |_, window, _| {
                    assert!(window.long_press_capture.is_none());
                })
                .unwrap();

            let phases = phases.borrow();
            if response == LongPressResponse::PreventDefault {
                assert_eq!(
                    phases.as_slice(),
                    [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended]
                );
            } else {
                assert_eq!(phases.as_slice(), [TouchPhase::Started]);
            }
        }
    }

    #[gpui::test]
    fn stale_default_prevention_does_not_claim_long_press(cx: &mut TestAppContext) {
        let phases = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let phases = phases.clone();
            move |_, _| LongPressListener {
                phases,
                response: LongPressResponse::None,
            }
        });
        window
            .update(cx, |_, window, _| {
                window.prevent_default();
            })
            .unwrap();

        dispatch_touch(window, cx, TouchId(1), TouchPhase::Started, 0.);
        cx.executor().advance_clock(Duration::from_millis(501));
        cx.executor().run_until_parked();
        dispatch_touch(window, cx, TouchId(1), TouchPhase::Moved, 2.);

        assert_eq!(phases.borrow().as_slice(), [TouchPhase::Started]);
    }

    #[gpui::test]
    fn resolved_touch_cancels_scheduled_long_press(cx: &mut TestAppContext) {
        for (phase, position) in [
            (TouchPhase::Ended, 0.),
            (TouchPhase::Cancelled, 0.),
            (TouchPhase::Moved, 20.),
        ] {
            let phases = Rc::new(RefCell::new(Vec::new()));
            let window = cx.add_window({
                let phases = phases.clone();
                move |_, _| LongPressListener {
                    phases,
                    response: LongPressResponse::PreventDefault,
                }
            });
            dispatch_touch(window, cx, TouchId(1), TouchPhase::Started, 0.);
            dispatch_touch(window, cx, TouchId(1), phase, position);
            cx.executor().advance_clock(Duration::from_millis(501));
            cx.executor().run_until_parked();

            assert!(phases.borrow().is_empty(), "{phase:?} allowed long press");
        }
    }

    #[gpui::test]
    fn stale_long_press_timer_cannot_affect_replacement_touch(cx: &mut TestAppContext) {
        let phases = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let phases = phases.clone();
            move |_, _| LongPressListener {
                phases,
                response: LongPressResponse::PreventDefault,
            }
        });
        let first_touch = TouchId(1);
        dispatch_touch(window, cx, first_touch, TouchPhase::Started, 0.);
        cx.executor().advance_clock(Duration::from_millis(250));
        dispatch_touch(window, cx, first_touch, TouchPhase::Cancelled, 0.);
        dispatch_touch(window, cx, TouchId(2), TouchPhase::Started, 10.);

        cx.executor().advance_clock(Duration::from_millis(251));
        cx.executor().run_until_parked();
        assert!(phases.borrow().is_empty());

        cx.executor().advance_clock(Duration::from_millis(250));
        cx.executor().run_until_parked();
        assert_eq!(phases.borrow().as_slice(), [TouchPhase::Started]);
    }

    #[gpui::test]
    fn test_underline_exclusions_preserve_device_geometry(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            let (numerator, denominator) = match window.scale_factor() {
                1.0 => (1, 1),
                1.25 => (5, 4),
                1.5 => (3, 2),
                2.0 => (2, 1),
                3.0 => (3, 1),
                scale => panic!("unexpected scale {scale}"),
            };
            let snap = |quarters: i32| {
                let scaled = quarters * numerator;
                let divisor = 4 * denominator;
                let rounded =
                    scaled.abs() / divisor + i32::from(2 * (scaled.abs() % divisor) > divisor);
                ScaledPixels((scaled.signum() * rounded) as f32)
            };
            let stroke = |quarters| {
                if quarters == 0 {
                    ScaledPixels(0.)
                } else {
                    snap(quarters).max(ScaledPixels(1.))
                }
            };

            for origin in [-101, -3, -2, -1, 0, 1, 2, 3, 101] {
                for width in [0, 1, 3, 84] {
                    for thickness in [0, 1, 4, 7] {
                        for wavy in [false, true] {
                            let style = UnderlineStyle {
                                thickness: px(thickness as f32 / 4.),
                                color: Some(hsla(0.25, 0.5, 0.75, 0.5)),
                                wavy,
                            };
                            let bounds = Bounds::new(
                                point(snap(origin), snap(-origin)),
                                size(
                                    stroke(width),
                                    stroke(thickness) * if wavy { 3. } else { 1. },
                                ),
                            );
                            let origin = point(px(origin as f32 / 4.), px(-origin as f32 / 4.));
                            let width = px(width as f32 / 4.);
                            assert_eq!(window.underline_bounds(origin, width, &style), bounds);
                            let original = paint_test_underlines(window, |window| {
                                window.paint_underline(origin, width, &style);
                            })
                            .to_vec();
                            assert_eq!(original.len(), usize::from(!bounds.is_empty()));
                            if let Some(underline) = original.first() {
                                assert_eq!(underline.bounds, bounds);
                                assert_eq!(underline.thickness, stroke(thickness));
                                assert_eq!(underline.wavy, wavy.into());
                                assert_eq!(underline.color, hsla(0.25, 0.5, 0.75, 0.5));
                            }

                            let underlines = paint_test_underlines(window, |window| {
                                window.paint_underline_with_exclusions(origin, width, &style, &[]);
                            });
                            assert_eq!(underlines.len(), original.len());
                            for (actual, original) in underlines.iter().zip(&original) {
                                assert_same_underline_geometry(actual, original);
                                assert_eq!(actual.content_mask, original.content_mask);
                            }

                            let left = bounds.left().0 as i32;
                            let right = bounds.right().0 as i32;
                            let exclusions = [
                                (15, 25),
                                (3, 7),
                                (5, 10),
                                (10, 12),
                                (0, 0),
                                (4, 2),
                                (-50, -1),
                                (70, 100),
                            ]
                            .map(|(start, end)| {
                                ScaledPixels((left + start) as f32)
                                    ..ScaledPixels((left + end) as f32)
                            });
                            let underlines = paint_test_underlines(window, |window| {
                                window.paint_underline_with_exclusions(
                                    origin,
                                    width,
                                    &style,
                                    &exclusions,
                                );
                            });
                            let expected = (left..right)
                                .filter(|column| {
                                    !bounds.is_empty()
                                        && !exclusions.iter().any(|span| {
                                            span.contains(&ScaledPixels(*column as f32))
                                        })
                                })
                                .collect::<Vec<_>>();
                            assert_eq!(underline_device_columns(underlines), expected);
                            for underline in underlines {
                                assert_same_underline_geometry(underline, &original[0]);
                            }
                        }
                    }
                }
            }
        });
    }

    #[gpui::test]
    fn test_underline_exclusions_preserve_helvetica_warning_edge(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            if window.scale_factor() != 2.0 {
                return;
            }
            let style = UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: true,
            };
            let origin = point(px(2.888_183_8), px(15.357_917));
            let width = px(23.848_145) - origin.x;
            let original = paint_test_underlines(window, |window| {
                window.paint_underline(origin, width, &style);
            })[0];
            assert_eq!(original.bounds.left(), ScaledPixels(6.));
            assert_eq!(original.bounds.right(), ScaledPixels(48.));
            let point_bounds = window.underline_bounds(origin, px(10.829_102), &style);
            assert_eq!(point_bounds.left(), ScaledPixels(6.));
            assert_eq!(point_bounds.right(), ScaledPixels(28.));

            let underlines = paint_test_underlines(window, |window| {
                window.paint_underline_with_exclusions(
                    origin,
                    width,
                    &style,
                    &[point_bounds.left()..point_bounds.right()],
                );
            });
            assert_eq!(underlines.len(), 1);
            assert_same_underline_geometry(&underlines[0], &original);
            assert_eq!(
                underline_device_columns(underlines),
                (28..48).collect::<Vec<_>>()
            );
        });
    }

    #[gpui::test]
    fn test_underline_exclusions_preserve_content_mask_and_opacity(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            let scale = window.scale_factor();
            let original_mask = window.content_mask();
            let original_opacity = window.element_opacity();
            let mask = ContentMask {
                bounds: Bounds::from_corners(point(px(4.), px(10.)), point(px(16.), px(12.))),
            };
            let style = UnderlineStyle {
                thickness: px(2.),
                color: Some(hsla(0.25, 0.5, 0.75, 0.5)),
                wavy: true,
            };
            let origin = point(px(-1.25), px(9.25));
            let width = px(24.);
            window.with_content_mask(Some(mask), |window| {
                window.with_element_opacity(Some(0.5), |window| {
                    window.with_element_opacity(Some(0.5), |window| {
                        let original = paint_test_underlines(window, |window| {
                            window.paint_underline(origin, width, &style);
                        })[0];
                        assert_eq!(original.color, hsla(0.25, 0.5, 0.75, 0.125));
                        let underlines = paint_test_underlines(window, |window| {
                            window.paint_underline_with_exclusions(
                                origin,
                                width,
                                &style,
                                &[ScaledPixels(6. * scale)..ScaledPixels(8. * scale)],
                            );
                        });
                        assert_eq!(underlines.len(), 2);
                        let expected = [(4. * scale, 6. * scale), (8. * scale, 16. * scale)].map(
                            |(left, right)| {
                                Bounds::from_corners(
                                    point(ScaledPixels(left), ScaledPixels((10. * scale).floor())),
                                    point(ScaledPixels(right), ScaledPixels((12. * scale).ceil())),
                                )
                            },
                        );
                        assert_eq!(
                            underlines
                                .iter()
                                .map(|underline| underline.content_mask.bounds)
                                .collect::<Vec<_>>(),
                            expected
                        );
                        for underline in underlines {
                            assert_same_underline_geometry(underline, &original);
                        }
                    });
                });
            });
            assert_eq!(window.content_mask(), original_mask);
            assert_eq!(window.element_opacity(), original_opacity);
        });
    }

    #[gpui::test]
    fn test_underline_exclusions_adversarial_permutations(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            let style = UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: true,
            };
            let origin = point(px(-4.), px(-1.));
            let width = px(8.);
            let left = (-4. * window.scale_factor()) as i32;
            let right = (4. * window.scale_factor()) as i32;
            let endpoints = [-16, -8, -1, 0, 1, 8, 16];
            for first_start in endpoints {
                for first_end in endpoints {
                    for second_start in endpoints {
                        for second_end in endpoints {
                            let exclusions = [first_start..first_end, second_start..second_end];
                            let expected = (left..right)
                                .filter(|column| {
                                    !exclusions.iter().any(|span| span.contains(column))
                                })
                                .collect::<Vec<_>>();
                            let exclusions = exclusions.map(|span| {
                                ScaledPixels(span.start as f32)..ScaledPixels(span.end as f32)
                            });
                            let underlines = paint_test_underlines(window, |window| {
                                window.paint_underline_with_exclusions(
                                    origin,
                                    width,
                                    &style,
                                    &exclusions,
                                );
                            });
                            assert_eq!(
                                underline_device_columns(underlines),
                                expected,
                                "{exclusions:?}"
                            );
                        }
                    }
                }
            }
        });
    }

    #[gpui::test]
    fn test_empty_content_masks_remain_empty_when_snapped(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            let viewport = ContentMask {
                bounds: Bounds::from_corners(point(px(20.), px(20.)), point(px(100.), px(100.))),
            };
            for fraction in [0., 0.25, 0.5, 0.75] {
                for bounds in [
                    Bounds::new(point(px(30.), px(120. + fraction)), size(px(40.), px(20.))),
                    Bounds::new(point(px(120. + fraction), px(30.)), size(px(20.), px(40.))),
                    Bounds::new(
                        point(px(120. + fraction), px(120. + fraction)),
                        size(px(20.), px(20.)),
                    ),
                    Bounds::new(
                        point(px(30. + fraction), px(40. + fraction)),
                        size(px(0.), px(20.)),
                    ),
                    Bounds::new(
                        point(px(30. + fraction), px(40. + fraction)),
                        size(px(20.), px(0.)),
                    ),
                ] {
                    window.with_content_mask(Some(viewport), |window| {
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            assert!(window.content_mask().bounds.is_empty());
                            assert!(
                                window.snapped_content_mask().bounds.is_empty(),
                                "scale={}, bounds={bounds:?}",
                                window.scale_factor(),
                            );
                            let count = window.next_frame.scene.len();
                            window.paint_quad(crate::fill(bounds, crate::red()));
                            window.paint_quad(crate::outline(
                                bounds,
                                crate::red(),
                                Default::default(),
                            ));
                            assert_eq!(window.next_frame.scene.len(), count);
                        });
                    });
                }
            }
        });
    }

    #[gpui::test]
    fn test_nonempty_content_masks_keep_covering_fractional_edges(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            let bounds = Bounds::new(point(px(30.25), px(40.25)), size(px(0.125), px(0.125)));
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let snapped = window.snapped_content_mask().bounds;
                let scale = window.scale_factor();
                assert_eq!(snapped, window.cover_bounds(bounds));
                assert!(!snapped.is_empty());
                assert_eq!(snapped.left().0, (30.25 * scale).floor());
                assert_eq!(snapped.top().0, (40.25 * scale).floor());
                assert_eq!(snapped.right().0, (30.375 * scale).ceil());
                assert_eq!(snapped.bottom().0, (40.375 * scale).ceil());
            });
        });
    }

    #[gpui::test]
    fn test_empty_shadow_bounds_are_not_painted(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            let shadow = crate::BoxShadow::new(px(0.25), px(0.5), crate::red()).blur_radius(px(4.));
            for origin in [point(px(30.25), px(40.25)), point(px(-30.25), px(-40.25))] {
                for size in [
                    size(px(20.), px(0.)),
                    size(px(0.), px(20.)),
                    size(px(0.), px(0.)),
                ] {
                    let bounds = Bounds::new(origin, size);
                    let count = window.next_frame.scene.len();
                    window.paint_drop_shadows(
                        bounds,
                        Default::default(),
                        std::slice::from_ref(&shadow),
                    );
                    assert_eq!(
                        window.next_frame.scene.len(),
                        count,
                        "scale={}, bounds={bounds:?}",
                        window.scale_factor()
                    );
                    assert!(window.cover_bounds(bounds).is_empty());
                }
            }
            let bounds = Bounds::new(point(px(30.25), px(40.25)), size(px(20.), px(20.)));
            let collapsed_shadow = shadow.clone().spread_radius(px(-10.));
            let shape_bounds =
                (bounds + collapsed_shadow.offset).dilate(collapsed_shadow.spread_radius);
            let count = window.next_frame.scene.len();
            window.paint_drop_shadows(bounds, Default::default(), &[collapsed_shadow]);
            assert_eq!(window.next_frame.scene.len(), count);
            assert!(window.cover_bounds(shape_bounds).is_empty());

            window.paint_drop_shadows(bounds, Default::default(), &[shadow]);
            assert_eq!(window.next_frame.scene.len(), count + 1);
        });
    }

    #[gpui::test]
    fn test_shadows_painted_outside_knock_out_their_own_box_only(cx: &mut TestAppContext) {
        test_paint_at_scales(cx, |window| {
            let bounds = Bounds::new(point(px(30.25), px(10.875)), size(px(20.5), px(19.75)));
            let radii = crate::Corners::all(px(6.));
            let shadow =
                crate::BoxShadow::new(px(0.), px(1.25), crate::black()).blur_radius(px(8.));
            window.next_frame.scene.clear();
            window.paint_drop_shadows(bounds, radii, std::slice::from_ref(&shadow));
            window.paint_drop_shadows_outside(bounds, radii, std::slice::from_ref(&shadow));
            window.paint_drop_shadows_outside(
                bounds,
                radii,
                &[shadow.clone().spread_radius(px(1.))],
            );
            let shadows = &window.next_frame.scene.shadows;
            assert_eq!(shadows.len(), 3);
            assert_eq!(shadows[0].knocked_out_box(), None);
            let hole = shadows[1].knocked_out_box().expect("a knocked out box");
            let message = format!("scale={}", window.scale_factor());
            assert_eq!(hole, window.snap_bounds(bounds), "{message}");
            assert_eq!(hole.size, shadows[1].shape_bounds.size, "{message}");
            assert_eq!(
                shadows[1].shape_corner_radii,
                radii.scale(window.scale_factor())
            );
            assert_eq!(
                shadows[2].knocked_out_box(),
                None,
                "a spread shadow is not knocked out"
            );
        });
    }

    #[test]
    fn a_knockout_offset_round_trips_and_is_never_zero() {
        for (x, y) in [(0., 0.), (0., 2.), (-3.25, 4.5), (511., -511.)] {
            let bits = crate::Shadow::knockout_from_shape(point(ScaledPixels(x), ScaledPixels(y)));
            assert_ne!(bits, 0);
            let shadow = crate::Shadow {
                order: 0,
                blur_radius: ScaledPixels(4.),
                bounds: Bounds::default(),
                corner_radii: crate::Corners::default(),
                content_mask: ContentMask::default(),
                color: crate::black(),
                shape_bounds: Bounds::new(
                    point(ScaledPixels(100.), ScaledPixels(50.)),
                    size(ScaledPixels(10.), ScaledPixels(8.)),
                ),
                shape_corner_radii: crate::Corners::default(),
                inset: false.into(),
                knockout: bits,
            };
            let hole = shadow.knocked_out_box().expect("knocked out");
            assert_eq!(hole.origin.x.0, 100. - x);
            assert_eq!(hole.origin.y.0, 50. - y);
        }
        let nan =
            crate::Shadow::knockout_from_shape(point(ScaledPixels(f32::NAN), ScaledPixels(0.)));
        assert_eq!(nan, 0);
    }

    #[gpui::test]
    fn test_collapsed_inset_shadow_hole_is_an_empty_point_on_the_pixel_grid(
        cx: &mut TestAppContext,
    ) {
        test_paint_at_scales(cx, |window| {
            let bounds = Bounds::new(point(px(30.25), px(40.25)), size(px(20.), px(20.)));
            for blur_radius in [px(0.), px(4.)] {
                for spread_radius in [px(10.), px(12.3), px(15.), px(30.)] {
                    let shadow = crate::BoxShadow::new(px(0.), px(0.), crate::red())
                        .blur_radius(blur_radius)
                        .spread_radius(spread_radius)
                        .inset();
                    window.next_frame.scene.clear();
                    window.paint_inset_shadows(bounds, Default::default(), &[shadow]);
                    let shadows = &window.next_frame.scene.shadows;
                    assert_eq!(shadows.len(), 1);
                    let hole = shadows[0].shape_bounds;
                    let message = format!(
                        "scale={}, blur={blur_radius:?}, spread={spread_radius:?}, hole={hole:?}",
                        window.scale_factor()
                    );
                    assert_eq!(hole.size, crate::Size::default(), "{message}");
                    assert_eq!(hole.origin.x.0.fract(), 0., "{message}");
                    assert_eq!(hole.origin.y.0.fract(), 0., "{message}");
                }
            }
        });
    }

    struct PaintTestView(Rc<dyn Fn(&mut Window)>);

    impl Render for PaintTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let paint = self.0.clone();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.content_mask_stack.push(ContentMask {
                        bounds: Bounds::from_corners(
                            point(px(-1000.), px(-1000.)),
                            point(px(1000.), px(1000.)),
                        ),
                    });
                    paint(window);
                    window.content_mask_stack.pop();
                },
            )
            .size_full()
        }
    }

    fn test_paint_at_scales(cx: &mut TestAppContext, paint: impl Fn(&mut Window) + 'static) {
        let window = cx.add_window(move |_, _| PaintTestView(Rc::new(paint)));
        for scale in [1., 1.25, 1.5, 2., 3.] {
            cx.simulate_window_scale_factor_change(window.into(), scale);
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum LongPressResponse {
        PreventDefault,
        StopPropagation,
        None,
    }

    struct LongPressListener {
        phases: Rc<RefCell<Vec<TouchPhase>>>,
        response: LongPressResponse,
    }

    impl Render for LongPressListener {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let entity = cx.entity();
            let phases = self.phases.clone();
            let response = self.response;
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        phases.borrow_mut().push(event.phase);
                        match response {
                            LongPressResponse::PreventDefault => {
                                window.capture_long_press(&entity);
                                window.prevent_default();
                            }
                            LongPressResponse::StopPropagation => cx.stop_propagation(),
                            LongPressResponse::None => {}
                        }
                    });
                },
            )
        }
    }

    fn paint_test_underlines(window: &mut Window, paint: impl FnOnce(&mut Window)) -> &[Underline] {
        window.next_frame.scene.clear();
        paint(window);
        &window.next_frame.scene.underlines
    }

    fn assert_same_underline_geometry(actual: &Underline, expected: &Underline) {
        assert_eq!(actual.bounds, expected.bounds);
        assert_eq!(actual.thickness, expected.thickness);
        assert_eq!(actual.wavy, expected.wavy);
        assert_eq!(actual.color, expected.color);
        assert_eq!(actual.pad, expected.pad);
    }

    fn underline_device_columns(underlines: &[Underline]) -> Vec<i32> {
        underlines
            .iter()
            .flat_map(|underline| {
                let bounds = underline.bounds.intersect(&underline.content_mask.bounds);
                bounds.left().0 as i32..bounds.right().0 as i32
            })
            .collect()
    }

    actions!(window_test, [StandaloneModifierAction]);

    struct StandaloneModifierView {
        focus_handle: FocusHandle,
        action_count: usize,
    }

    impl Render for StandaloneModifierView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .key_context("StandaloneModifier")
                .track_focus(&self.focus_handle)
                .on_action(cx.listener(|this, _: &StandaloneModifierAction, _, _| {
                    this.action_count += 1;
                }))
        }
    }

    #[gpui::test]
    fn test_action_availability_includes_global_listeners(cx: &mut TestAppContext) {
        actions!(window_test, [GlobalListenerAction]);

        let window = cx.add_window(|_, cx| StandaloneModifierView {
            focus_handle: cx.focus_handle(),
            action_count: 0,
        });
        window
            .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
            .expect("window exists");
        cx.run_until_parked();

        let assert_available = |expected: bool, cx: &mut TestAppContext| {
            window
                .update(cx, |view, window, cx| {
                    assert_eq!(
                        window.is_action_available(&GlobalListenerAction, cx),
                        expected
                    );
                    assert_eq!(
                        window.is_action_available_in(
                            &GlobalListenerAction,
                            &view.focus_handle,
                            cx
                        ),
                        expected
                    );
                })
                .expect("window exists");
        };
        assert_available(false, cx);

        let handled = std::rc::Rc::new(std::cell::Cell::new(0));
        cx.update(|cx| {
            let handled = handled.clone();
            cx.on_action(move |_: &GlobalListenerAction, _| handled.set(handled.get() + 1));
        });
        assert_available(true, cx);

        let unrendered_handle = cx.update(|cx| cx.focus_handle());
        window
            .update(cx, |_, window, cx| {
                assert!(!window.is_action_available_in(
                    &GlobalListenerAction,
                    &unrendered_handle,
                    cx
                ));
            })
            .expect("window exists");

        window
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(GlobalListenerAction), cx)
            })
            .expect("window exists");
        cx.run_until_parked();
        assert_eq!(handled.get(), 1);
    }

    #[gpui::test]
    fn test_standalone_modifier_sequence_timeout_and_recovery(cx: &mut TestAppContext) {
        use crate::{KeyBinding, Modifiers};

        cx.update(|cx| {
            cx.bind_keys([KeyBinding::new(
                "shift shift",
                StandaloneModifierAction,
                Some("StandaloneModifier"),
            )]);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            let focus_handle = cx.focus_handle();
            window.focus(&focus_handle, cx);
            StandaloneModifierView {
                focus_handle,
                action_count: 0,
            }
        });
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        cx.simulate_modifiers_change(shift);
        cx.simulate_modifiers_change(Modifiers::default());
        cx.update(|window, _| {
            assert_eq!(
                window.pending_input_keystrokes(),
                Some([Keystroke::parse("shift").expect("valid keystroke")].as_slice())
            );
        });
        cx.background_executor.advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(!window.has_pending_keystrokes());
            assert_eq!(view.read(cx).action_count, 0);
        });

        cx.simulate_modifiers_change(shift);
        cx.simulate_modifiers_change(Modifiers::default());
        cx.update(|window, cx| {
            assert!(window.has_pending_keystrokes());
            assert_eq!(view.read(cx).action_count, 0);
        });

        cx.simulate_modifiers_change(shift);
        cx.simulate_modifiers_change(Modifiers::default());
        cx.update(|window, cx| {
            assert!(!window.has_pending_keystrokes());
            assert_eq!(view.read(cx).action_count, 1);
        });
    }

    #[gpui::test]
    fn test_standalone_modifier_sequence_dispatches_before_timeout(cx: &mut TestAppContext) {
        use crate::{KeyBinding, Modifiers};

        cx.update(|cx| {
            cx.bind_keys([KeyBinding::new(
                "shift shift",
                StandaloneModifierAction,
                Some("StandaloneModifier"),
            )]);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            let focus_handle = cx.focus_handle();
            window.focus(&focus_handle, cx);
            StandaloneModifierView {
                focus_handle,
                action_count: 0,
            }
        });
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        cx.simulate_modifiers_change(shift);
        cx.simulate_modifiers_change(Modifiers::default());
        cx.background_executor
            .advance_clock(Duration::from_millis(500));
        cx.update(|window, cx| {
            assert!(window.has_pending_keystrokes());
            assert_eq!(view.read(cx).action_count, 0);
        });
        cx.simulate_modifiers_change(shift);
        cx.simulate_modifiers_change(Modifiers::default());
        cx.update(|window, cx| {
            assert!(!window.has_pending_keystrokes());
            assert_eq!(view.read(cx).action_count, 1);
        });
        cx.background_executor.advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(!window.has_pending_keystrokes());
            assert_eq!(view.read(cx).action_count, 1);
        });
    }

    fn dispatch_touch<T: 'static>(
        window: crate::WindowHandle<T>,
        cx: &mut TestAppContext,
        id: TouchId,
        phase: TouchPhase,
        x: f32,
    ) {
        window
            .update(cx, |_, window, cx| {
                window.dispatch_event(
                    TouchEvent {
                        id,
                        phase,
                        position: point(px(x), px(0.)),
                        predicted_position: None,
                        force: None,
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn cached_view_follows_inherited_opacity(cx: &mut TestAppContext) {
        struct Child {
            renders: usize,
        }

        impl Render for Child {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.renders += 1;
                div().size_full().bg(crate::rgb(0xff0000))
            }
        }

        struct Root {
            opacity: f32,
            width: Pixels,
            child: crate::Entity<Child>,
        }

        impl Render for Root {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(self.width)
                    .h(px(200.))
                    .opacity(self.opacity)
                    .hover(|style| style.opacity(1.))
                    .child(
                        self.child
                            .clone()
                            .cached(crate::StyleRefinement::default().size(px(100.))),
                    )
            }
        }

        /// Updates the root, draws until no more frames are requested, and returns the
        /// child's painted alpha and how many times it has rendered.
        fn update_and_draw(
            window: crate::WindowHandle<Root>,
            child: &crate::Entity<Child>,
            cx: &mut TestAppContext,
            update: impl FnOnce(&mut Root, &mut Window, &mut Context<Root>),
        ) -> (f32, usize) {
            window
                .update(cx, |root, window, cx| {
                    update(root, window, cx);
                    cx.notify();
                })
                .expect("update root");
            for _ in 0..3 {
                let (alpha, renders, requested_frames) = cx
                    .update_window(window.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                        let quads = &window.rendered_frame.scene.quads;
                        assert_eq!(quads.len(), 1);
                        let alpha = quads.first().expect("child quad").background.solid.a;
                        (
                            alpha,
                            child.read(cx).renders,
                            window.simulate_next_frame(cx),
                        )
                    })
                    .expect("draw window");
                if requested_frames == 0 {
                    return (alpha, renders);
                }
            }
            panic!("cached child kept requesting frames");
        }

        let child = cx.new(|_| Child { renders: 0 });
        let window = cx.add_window(|_, _| Root {
            opacity: 1.,
            width: px(200.),
            child: child.clone(),
        });
        let outside = point(px(500.), px(500.));
        let inside = point(px(50.), px(50.));
        let beside = point(px(250.), px(50.));

        // Changing the wrapper's opacity redraws the child; unchanged opacity reuses it.
        let move_outside = |_: &mut Root, window: &mut Window, cx: &mut Context<Root>| {
            window.simulate_mouse_move(outside, cx)
        };
        assert_eq!(update_and_draw(window, &child, cx, move_outside), (1., 1));
        assert_eq!(update_and_draw(window, &child, cx, |_, _, _| {}), (1., 1));
        let fade = |root: &mut Root, _: &mut Window, _: &mut Context<Root>| root.opacity = 0.5;
        assert_eq!(update_and_draw(window, &child, cx, fade), (0.5, 2));
        assert_eq!(update_and_draw(window, &child, cx, |_, _, _| {}), (0.5, 2));

        // Hover opacity applies when the mouse enters and leaves.
        let move_inside = |_: &mut Root, window: &mut Window, cx: &mut Context<Root>| {
            window.simulate_mouse_move(inside, cx)
        };
        assert_eq!(update_and_draw(window, &child, cx, move_inside).0, 1.);
        let move_beside = |_: &mut Root, window: &mut Window, cx: &mut Context<Root>| {
            window.simulate_mouse_move(beside, cx)
        };
        assert_eq!(update_and_draw(window, &child, cx, move_beside).0, 0.5);

        // Widening the wrapper puts it under a still mouse, so only paint's hit test sees
        // the hover.
        let widen = |root: &mut Root, _: &mut Window, _: &mut Context<Root>| root.width = px(300.);
        assert_eq!(update_and_draw(window, &child, cx, widen).0, 1.);
    }

    #[gpui::test]
    fn notifying_a_shared_view_refreshes_every_cached_copy(cx: &mut TestAppContext) {
        struct SharedChild {
            renders: usize,
        }

        impl Render for SharedChild {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.renders += 1;
                div().size_full().bg(crate::rgb(0x00ff00))
            }
        }

        struct SharedParent {
            child: crate::Entity<SharedChild>,
        }

        impl Render for SharedParent {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.child.clone())
            }
        }

        struct IdleSibling {
            renders: usize,
        }

        impl Render for IdleSibling {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.renders += 1;
                div().size_full().bg(crate::rgb(0x0000ff))
            }
        }

        struct SharedViewRoot {
            first: crate::Entity<SharedParent>,
            second: crate::Entity<SharedParent>,
            sibling: crate::Entity<IdleSibling>,
        }

        impl Render for SharedViewRoot {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        self.first
                            .clone()
                            .cached(crate::StyleRefinement::default().size(px(100.))),
                    )
                    .child(
                        self.second
                            .clone()
                            .cached(crate::StyleRefinement::default().size(px(100.))),
                    )
                    .child(
                        self.sibling
                            .clone()
                            .cached(crate::StyleRefinement::default().size(px(100.))),
                    )
            }
        }

        let child = cx.new(|_| SharedChild { renders: 0 });
        let sibling = cx.new(|_| IdleSibling { renders: 0 });
        let window = cx.add_window(|_, cx| SharedViewRoot {
            first: cx.new(|_| SharedParent {
                child: child.clone(),
            }),
            second: cx.new(|_| SharedParent {
                child: child.clone(),
            }),
            sibling: sibling.clone(),
        });

        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(child.read(cx).renders, 2, "both copies render once");
            assert_eq!(sibling.read(cx).renders, 1);
        })
        .unwrap();

        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(child.read(cx).renders, 2, "root notify replays both caches");
            assert_eq!(sibling.read(cx).renders, 1);
        })
        .unwrap();

        cx.update(|cx| child.update(cx, |_, cx| cx.notify()));
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(
                child.read(cx).renders,
                4,
                "notifying the shared view must refresh every copy"
            );
            assert_eq!(
                sibling.read(cx).renders,
                1,
                "the unrelated sibling must stay cached"
            );
        })
        .unwrap();
    }

    #[gpui::test]
    fn test_drag_cursor_applies_before_next_paint(cx: &mut TestAppContext) {
        struct ResizeHandle;

        impl Render for ResizeHandle {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().cursor_text().child(
                    div()
                        .id("resize-handle")
                        .w(px(4.))
                        .h_full()
                        .cursor_col_resize()
                        .on_drag((), |_, _, _, cx| cx.new(|_| Empty)),
                )
            }
        }

        let window = cx.add_window(|_, _| ResizeHandle);
        let handle_position = point(px(1.), px(10.));
        let drag_position = point(px(20.), px(10.));
        let cursor_observer = cx.clone();

        let update_result = cx.update_window(window.into(), |_, window, cx| {
            window.hovered.set(true);
            window.active.set(true);
            window.draw(cx).clear(cx);
            window.dispatch_event(
                MouseMoveEvent {
                    position: handle_position,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseDownEvent {
                    position: handle_position,
                    button: MouseButton::Left,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseMoveEvent {
                    position: drag_position,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            assert!(cx.has_active_drag());
            // Asserted here because leaving this update flushes effects, which paints a frame.
            assert_eq!(
                cursor_observer.test_platform().cursor_style(),
                CursorStyle::ResizeColumn
            );

            window.draw(cx).clear(cx);
            window.dispatch_event(
                MouseUpEvent {
                    position: drag_position,
                    button: MouseButton::Left,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.draw(cx).clear(cx);
        });
        assert!(
            update_result.is_ok(),
            "failed to run drag: {update_result:?}"
        );
        assert_eq!(
            cursor_observer.test_platform().cursor_style(),
            CursorStyle::IBeam
        );
    }
}

#[cfg(all(test, any(feature = "inspector", debug_assertions)))]
mod inspector_tests {
    use super::*;
    use crate::{
        DivInspectorState, InspectorElementId, MouseDownEvent, StyleRefinement, TestAppContext, div,
    };

    #[gpui::test]
    fn inspector_only_tracks_its_open_window(cx: &mut TestAppContext) {
        let windows = [
            cx.add_window(|_, cx| InspectorTestRoot {
                child: cx.new(|_| InspectorTestView::default()),
            }),
            cx.add_window(|_, cx| InspectorTestRoot {
                child: cx.new(|_| InspectorTestView::default()),
            }),
        ];
        for window in windows {
            assert_closed_inspector(window.into(), cx);
        }
        for _ in 0..2 {
            cx.update_window(windows[0].into(), |root, window, cx| {
                let root = root.downcast::<InspectorTestRoot>().expect("test root");
                let child_widths = root.read(cx).child.read(cx).child_widths.clone();
                window.toggle_inspector(cx);
                window.draw(cx).clear(cx);
                assert_eq!(child_widths.borrow().as_slice(), &[px(10.); 3]);
                let path = window
                    .rendered_frame
                    .next_inspector_instance_ids
                    .iter()
                    .find_map(|(path, count)| (*count == 3).then(|| path.clone()))
                    .expect("anonymous siblings share an inspector path");
                let selected_id = InspectorElementId {
                    path,
                    instance_id: 1,
                };
                let position = window
                    .rendered_frame
                    .hitboxes
                    .iter()
                    .find(|hitbox| {
                        window.rendered_frame.inspector_hitboxes.get(&hitbox.id)
                            == Some(&selected_id)
                    })
                    .expect("middle sibling is pickable")
                    .bounds
                    .center();
                window.simulate_mouse_move(position, cx);
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        position,
                        button: MouseButton::Left,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position,
                        button: MouseButton::Left,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }),
                    cx,
                );
                assert!(!window.is_inspector_picking(cx));
                assert_eq!(
                    window
                        .inspector
                        .as_ref()
                        .expect("open inspector")
                        .read(cx)
                        .active_element_id(),
                    Some(&selected_id)
                );
                window.draw(cx).clear(cx);
                window.with_inspector_state::<DivInspectorState, _>(
                    Some(&selected_id),
                    cx,
                    |state, _| {
                        let state = state.as_mut().expect("selected div has style state");
                        assert_eq!(
                            state.base_style.size.width,
                            Some(crate::Length::from(px(10.)))
                        );
                        state.base_style.size.width = Some(crate::Length::from(px(25.)));
                    },
                );
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(
                    child_widths.borrow().as_slice(),
                    &[px(10.), px(25.), px(10.)]
                );
            })
            .expect("pick and edit a cached child");
            assert_closed_inspector(windows[1].into(), cx);
            windows[0]
                .update(cx, |_, window, cx| window.toggle_inspector(cx))
                .expect("close inspector");
            assert_closed_inspector(windows[0].into(), cx);
        }
    }

    struct InspectorTestRoot {
        child: Entity<InspectorTestView>,
    }

    impl Render for InspectorTestRoot {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.child
                .clone()
                .cached(StyleRefinement::default().size(px(100.)))
        }
    }

    #[derive(Default)]
    struct InspectorTestView {
        child_widths: Rc<RefCell<Vec<Pixels>>>,
    }

    impl Render for InspectorTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let child_widths = self.child_widths.clone();
            div()
                .on_children_prepainted(move |bounds, _, _| {
                    *child_widths.borrow_mut() =
                        bounds.iter().map(|bounds| bounds.size.width).collect();
                })
                .with_dynamic_prepaint_order(|_, _| SmallVec::from_iter([2, 0, 1]))
                .id("inspector-root")
                .flex()
                .children((0..3).map(|_| div().size(px(10.)).flex_shrink_0()))
        }
    }

    fn assert_closed_inspector(window: AnyWindowHandle, cx: &mut TestAppContext) {
        cx.update_window(window, |root, window, cx| {
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            let root = root.downcast::<InspectorTestRoot>().expect("test root");
            assert_eq!(
                root.read(cx)
                    .child
                    .read(cx)
                    .child_widths
                    .borrow()
                    .as_slice(),
                &[px(10.); 3]
            );
            for frame in [&window.rendered_frame, &window.next_frame] {
                assert_eq!(frame.next_inspector_instance_ids.capacity(), 0);
                assert_eq!(frame.inspector_hitboxes.capacity(), 0);
            }
        })
        .expect("closed inspector has no bookkeeping and no style overrides");
    }
}

#[cfg(test)]
mod pointer_exit_tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use crate::{
        AnyWindowHandle, AppContext as _, Bounds, Context, DispatchPhase, ExternalPaths,
        FileDropEvent, InputEvent as _, InteractiveElement as _, IntoElement, Modifiers,
        MouseButton, MouseDownEvent, MouseMoveEvent, MousePressureEvent, MouseUpEvent,
        ParentElement, PinchEvent, Pixels, PlatformInput, Point, Render, ScrollEvent,
        StatefulInteractiveElement as _, Styled, TestAppContext, Window, canvas, div,
        gestures::RecognizedTouchGesture, point, px, size,
    };

    #[derive(Clone, Default)]
    struct Leaving {
        transitions: Rc<RefCell<Vec<bool>>>,
        exits: Rc<Cell<usize>>,
        moves: Rc<Cell<usize>>,
        scrolls: Rc<Cell<usize>>,
        hitbox: Rc<RefCell<Option<super::Hitbox>>>,
    }

    impl Leaving {
        fn hitbox(&self) -> super::Hitbox {
            self.hitbox
                .borrow()
                .clone()
                .expect("the canvas painted its hitbox")
        }

        fn hovered(&self, window: &Window) -> bool {
            self.hitbox().id.is_hovered_ignoring_last_input(window)
        }
    }

    struct LeavesWindowView(Leaving);

    impl Render for LeavesWindowView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let Leaving {
                transitions,
                exits,
                moves,
                scrolls,
                hitbox,
            } = self.0.clone();
            div().size_full().child(
                div()
                    .id("left-behind")
                    .size(px(40.))
                    .on_hover(move |hovered, _, _| transitions.borrow_mut().push(*hovered))
                    .on_mouse_exit(move |_, _, _| exits.set(exits.get() + 1))
                    .on_scroll_wheel(move |_, _, _| scrolls.set(scrolls.get() + 1))
                    .child(
                        canvas(
                            |bounds, window, _| {
                                window.insert_hitbox(bounds, super::HitboxBehavior::Normal)
                            },
                            move |_, inserted, window, _| {
                                *hitbox.borrow_mut() = Some(inserted);
                                let moves = moves.clone();
                                window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, _| {
                                    if phase == DispatchPhase::Bubble {
                                        moves.set(moves.get() + 1);
                                    }
                                });
                            },
                        )
                        .size_full(),
                    ),
            )
        }
    }

    fn leaves_window(cx: &mut TestAppContext) -> (AnyWindowHandle, Leaving) {
        let leaving = Leaving::default();
        let window = cx.add_window({
            let leaving = leaving.clone();
            move |_, _| LeavesWindowView(leaving)
        });
        (window.into(), leaving)
    }

    fn leave_at(position: Point<Pixels>) -> PlatformInput {
        crate::MouseExitEvent {
            position,
            ..Default::default()
        }
        .to_platform_input()
    }

    fn drag_to(position: Point<Pixels>) -> PlatformInput {
        MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }
        .to_platform_input()
    }

    fn tooltip_over(position: Point<Pixels>, window: &mut Window) -> super::TooltipId {
        let id = super::TooltipId(7);
        window.tooltip_bounds = Some(super::TooltipBounds {
            id,
            bounds: Bounds::new(position - point(px(1.), px(1.)), size(px(4.), px(4.))),
        });
        id
    }

    #[gpui::test]
    fn hover_stays_off_across_paints_after_the_pointer_leaves_the_window(cx: &mut TestAppContext) {
        let (handle, leaving) = leaves_window(cx);
        let inside = point(px(10.), px(10.));
        let hovered = |window: &Window| {
            let hitbox = leaving.hitbox();
            (
                hitbox.is_hovered(window),
                hitbox.id.is_hovered_ignoring_last_input(window),
                hitbox.should_handle_scroll(window),
            )
        };

        cx.update_window(handle, |_, window, cx| {
            window.simulate_mouse_move(inside, cx);
            window.draw(cx).clear(cx);
            assert_eq!(hovered(window), (true, true, true));
            assert!(tooltip_over(inside, window).is_hovered(window));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*leaving.transitions.borrow(), [true]);

        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(leave_at(inside), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            leaving.exits.get(),
            1,
            "the element under the pointer hears it leave"
        );
        assert_eq!(*leaving.transitions.borrow(), [true, false]);

        for _ in 0..3 {
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(hovered(window), (false, false, false));
                assert!(!tooltip_over(inside, window).is_hovered(window));
            })
            .unwrap();
            cx.run_until_parked();
        }
        assert_eq!(
            *leaving.transitions.borrow(),
            [true, false],
            "a paint after the pointer left must not hover the element under its last position"
        );

        cx.update_window(handle, |_, window, cx| {
            window.simulate_mouse_move(inside, cx);
            window.draw(cx).clear(cx);
            assert_eq!(hovered(window), (true, true, true));
            assert!(tooltip_over(inside, window).is_hovered(window));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            *leaving.transitions.borrow(),
            [true, false, true],
            "moving again over the same pixel hovers it again"
        );
    }

    #[gpui::test]
    fn pointer_events_that_carry_a_position_bring_hover_back_after_the_pointer_left(
        cx: &mut TestAppContext,
    ) {
        let (handle, leaving) = leaves_window(cx);
        let inside = point(px(10.), px(10.));
        let returns: [(&str, PlatformInput); 6] = [
            (
                "mouse down",
                MouseDownEvent {
                    position: inside,
                    button: MouseButton::Left,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
            ),
            (
                "mouse up",
                MouseUpEvent {
                    position: inside,
                    button: MouseButton::Left,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                }
                .to_platform_input(),
            ),
            (
                "mouse pressure",
                MousePressureEvent {
                    position: inside,
                    ..Default::default()
                }
                .to_platform_input(),
            ),
            (
                "scroll",
                ScrollEvent {
                    position: inside,
                    ..Default::default()
                }
                .to_platform_input(),
            ),
            (
                "pinch",
                PinchEvent {
                    position: inside,
                    ..Default::default()
                }
                .to_platform_input(),
            ),
            (
                "file drag entering",
                PlatformInput::FileDrop(FileDropEvent::Entered {
                    position: inside,
                    paths: ExternalPaths(Default::default()),
                }),
            ),
        ];
        for (name, event) in returns {
            cx.update_window(handle, |_, window, cx| {
                window.simulate_mouse_move(inside, cx);
                window.draw(cx).clear(cx);
                window.dispatch_event(leave_at(inside), cx);
                window.draw(cx).clear(cx);
                assert!(!leaving.hovered(window), "{name}");
                window.dispatch_event(event, cx);
                window.draw(cx).clear(cx);
                assert!(leaving.hovered(window), "{name}");
                window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Exited), cx);
                cx.active_drag = None;
            })
            .unwrap();
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn a_replayed_drag_move_reaches_listeners_without_bringing_hover_back(cx: &mut TestAppContext) {
        let (handle, leaving) = leaves_window(cx);
        let held = point(px(12.), px(10.));
        cx.update_window(handle, |_, window, cx| {
            window.simulate_mouse_move(point(px(10.), px(10.)), cx);
            window.dispatch_event(drag_to(held), cx);
            window.draw(cx).clear(cx);
            assert!(leaving.hovered(window));
            window.dispatch_event(leave_at(held), cx);
            window.draw(cx).clear(cx);
            assert!(!leaving.hovered(window));

            let moves = leaving.moves.get();
            for _ in 0..3 {
                window.dispatch_event(drag_to(held), cx);
                window.draw(cx).clear(cx);
                assert!(
                    !leaving.hovered(window),
                    "a replay of the last drag move is not the pointer coming back"
                );
            }
            assert_eq!(
                leaving.moves.get(),
                moves + 3,
                "replays still reach move listeners"
            );

            window.dispatch_event(drag_to(point(px(13.), px(10.))), cx);
            window.draw(cx).clear(cx);
            assert!(leaving.hovered(window), "a real drag move comes back");
        })
        .unwrap();
    }

    #[gpui::test]
    fn touch_momentum_scrolls_without_bringing_hover_back(cx: &mut TestAppContext) {
        let (handle, leaving) = leaves_window(cx);
        let inside = point(px(10.), px(10.));
        cx.update_window(handle, |_, window, cx| {
            window.simulate_mouse_move(inside, cx);
            window.draw(cx).clear(cx);
            window.dispatch_event(leave_at(inside), cx);
            window.draw(cx).clear(cx);

            let scrolls = leaving.scrolls.get();
            window.dispatch_momentum_gesture(
                RecognizedTouchGesture::Scroll(ScrollEvent {
                    position: inside,
                    ..Default::default()
                }),
                cx,
            );
            assert_eq!(
                leaving.scrolls.get(),
                scrolls + 1,
                "momentum keeps scrolling"
            );
            window.draw(cx).clear(cx);
            assert!(
                !leaving.hovered(window),
                "a momentum step is not the pointer coming back"
            );

            window.dispatch_event(
                ScrollEvent {
                    position: inside,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.draw(cx).clear(cx);
            assert!(leaving.hovered(window), "a real scroll comes back");
        })
        .unwrap();
    }

    #[gpui::test]
    fn the_pointer_coming_back_repaints_without_another_event(cx: &mut TestAppContext) {
        let (handle, _) = leaves_window(cx);
        let inside = point(px(10.), px(10.));
        let pinch = || {
            PinchEvent {
                position: inside,
                ..Default::default()
            }
            .to_platform_input()
        };
        cx.update_window(handle, |_, window, cx| {
            window.simulate_mouse_move(inside, cx);
            window.draw(cx).clear(cx);
            window.dispatch_event(pinch(), cx);
            assert!(
                !window.invalidator.is_dirty(),
                "an ordinary pinch nobody handles leaves the frame alone"
            );
            window.dispatch_event(leave_at(inside), cx);
            window.draw(cx).clear(cx);
            window.dispatch_event(pinch(), cx);
            assert!(
                window.invalidator.is_dirty(),
                "the pointer coming back asks for a paint so hover returns"
            );
        })
        .unwrap();
    }

    #[gpui::test]
    fn a_captured_hitbox_stays_hovered_after_the_pointer_leaves_the_window(
        cx: &mut TestAppContext,
    ) {
        let (handle, leaving) = leaves_window(cx);
        let inside = point(px(10.), px(10.));
        cx.update_window(handle, |_, window, cx| {
            window.simulate_mouse_move(inside, cx);
            window.draw(cx).clear(cx);
            let hitbox = leaving.hitbox();
            window.capture_pointer(hitbox.id);
            window.dispatch_event(leave_at(inside), cx);
            window.draw(cx).clear(cx);
            assert!(hitbox.is_hovered(window), "the drag keeps its pointer");
            window.release_pointer();
            assert!(!hitbox.is_hovered(window));
        })
        .unwrap();
    }

    #[test]
    fn hit_test_spatial_index_and_safe_cache_match_brute_force() {
        use super::{ContentMask, DispatchTree, Frame, Hitbox, HitboxBehavior, HitboxId};
        use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

        let mut rng = StdRng::seed_from_u64(0x5eed_cafe);
        for &count in &[0usize, 5, 24, 180] {
            let mut frame = Frame::new(DispatchTree::new(Default::default(), Default::default()));
            frame.viewport_size = size(px(1200.0), px(720.0));
            for i in 0..count {
                let (x, y, w, h) = if i < 12 && count >= 24 {
                    (200.0, 150.0, 120.0, 80.0)
                } else {
                    (
                        rng.random_range(-60.0..1260.0),
                        rng.random_range(-40.0..760.0),
                        rng.random_range(0.0..260.0),
                        rng.random_range(0.0..180.0),
                    )
                };
                let mask_bounds = if i % 11 == 0 {
                    Bounds {
                        origin: point(px(f32::NEG_INFINITY), px(f32::NEG_INFINITY)),
                        size: size(px(f32::INFINITY), px(f32::INFINITY)),
                    }
                } else {
                    Bounds {
                        origin: point(
                            px(rng.random_range(-80.0..400.0)),
                            px(rng.random_range(-80.0..300.0)),
                        ),
                        size: size(
                            px(rng.random_range(200.0..1400.0)),
                            px(rng.random_range(200.0..900.0)),
                        ),
                    }
                };
                let behavior = match rng.random_range(0..12) {
                    0 => HitboxBehavior::BlockMouse,
                    1..=2 => HitboxBehavior::BlockMouseExceptScroll,
                    _ => HitboxBehavior::Normal,
                };
                frame.hitboxes.push(Hitbox {
                    id: HitboxId(i as u64 + 1),
                    bounds: Bounds {
                        origin: point(px(x), px(y)),
                        size: size(px(w), px(h)),
                    },
                    content_mask: ContentMask {
                        bounds: mask_bounds,
                    },
                    behavior,
                    parent: None,
                });
            }
            if count >= 20 {
                frame.drag_preview_hitboxes = (count - 3)..count;
            }

            let mut queries = vec![
                point(px(210.0), px(160.0)),
                point(px(211.0), px(161.0)),
                point(px(212.0), px(162.0)),
                point(px(0.0), px(0.0)),
                point(px(1200.0), px(720.0)),
                point(px(-100.0), px(-100.0)),
                point(px(1500.0), px(1000.0)),
                point(px(f32::NAN), px(10.0)),
                point(px(10.0), px(f32::INFINITY)),
                point(px(f32::NEG_INFINITY), px(10.0)),
            ];
            for hitbox in frame.hitboxes.iter().take(16) {
                let c = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
                queries.push(c.origin);
                queries.push(point(c.origin.x + c.size.width, c.origin.y + c.size.height));
            }
            for _ in 0..300 {
                let bx = rng.random_range(-100.0..1300.0);
                let by = rng.random_range(-80.0..800.0);
                queries.push(point(px(bx), px(by)));
                queries.push(point(px(bx + 1.0), px(by + 1.0)));
                queries.push(point(px(bx + 2.0), px(by + 0.5)));
            }

            for pt in queries {
                let expected = frame.hit_test_direct_uncached(pt);
                let actual = frame.hit_test(pt);
                assert_eq!(actual.ids, expected.ids, "count={count} pt={pt:?}");
                assert_eq!(
                    actual.hover_hitbox_count, expected.hover_hitbox_count,
                    "count={count} pt={pt:?}"
                );
                assert_eq!(
                    actual.native_view_holder_ids, expected.native_view_holder_ids,
                    "count={count} pt={pt:?}"
                );
                assert_eq!(
                    frame.hit_test_count(pt),
                    expected.ids.len(),
                    "count={count} pt={pt:?}"
                );
                if let Some(&first_id) = expected.ids.first() {
                    assert_eq!(
                        frame.hit_test_contains_hover(pt, first_id),
                        expected.hover_hitbox_count > 0
                    );
                }
            }
        }
    }

    #[gpui::test]
    fn clean_frame_fast_path_reuses_and_invalidates_on_mutations(cx: &mut TestAppContext) {
        struct GlobalVal(usize);
        impl crate::Global for GlobalVal {}

        struct CleanView {
            renders: Rc<Cell<usize>>,
            value: usize,
            handle: crate::ScrollHandle,
        }

        impl Render for CleanView {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.renders.set(self.renders.get() + 1);
                let g = cx.global::<GlobalVal>().0;
                let rem = window.rem_size().0 as usize;
                let offset_y = self.handle.offset().y.0 as i32;
                div()
                    .id("clean-root")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.handle)
                    .child(format!("v={} g={} r={} y={}", self.value, g, rem, offset_y))
            }
        }

        cx.update(|cx| cx.set_global(GlobalVal(1)));
        let renders = Rc::new(Cell::new(0));
        let renders_view = renders.clone();
        let scroll_handle = crate::ScrollHandle::new();
        let scroll_view = scroll_handle.clone();
        let window = cx.add_window(move |_, _| CleanView {
            renders: renders_view,
            value: 0,
            handle: scroll_view,
        });

        cx.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(renders.get(), 1);

        for _ in 0..5 {
            cx.update_window(window.into(), |_, w, cx| {
                w.draw(cx).clear(cx);
                assert!(w.rendered_frame.retained.reused_any());
            })
            .unwrap();
        }
        assert_eq!(renders.get(), 1);

        let _ = window.update(cx, |v, _, cx| {
            v.value = 1;
            cx.notify();
        });
        cx.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(renders.get(), 2);

        cx.update(|cx| cx.set_global(GlobalVal(2)));
        cx.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(renders.get(), 3);

        cx.update_window(window.into(), |_, w, cx| {
            w.set_rem_size(px(20.0));
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(renders.get(), 4);

        scroll_handle.set_offset(point(px(0.0), px(-12.0)));
        cx.update_window(window.into(), |_, w, cx| {
            assert!(w.clean_frame.is_some());
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(renders.get(), 5);

        cx.update_window(window.into(), |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(renders.get(), 6);

        cx.update_window(window.into(), |_, w, cx| {
            w.set_view_retention(false);
            w.draw(cx).clear(cx);
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(renders.get(), 8);
    }

    #[gpui::test]
    fn paint_image_enters_gpu_upload_scope_and_releases_cpu_pixels(cx: &mut TestAppContext) {
        use crate::{AtlasKey, AtlasTile, Corners, DevicePixels, PlatformAtlas, RenderImage, Size};
        use anyhow::Result;
        use std::borrow::Cow;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct ScopeAtlas {
            inner: Arc<dyn PlatformAtlas>,
            saw_scope: Arc<AtomicBool>,
        }

        impl PlatformAtlas for ScopeAtlas {
            fn get_or_insert_with<'a>(
                &self,
                key: AtlasKey,
                build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
            ) -> Result<Option<AtlasTile>> {
                if let AtlasKey::Image(params) = &key
                    && let Some(image) = RenderImage::uploading(params)
                {
                    self.saw_scope.store(true, Ordering::SeqCst);
                    let mut uploaded = None;
                    let _ = image.release_cpu_pixels_after_upload(params.frame_index, |bytes| {
                        let copy = bytes.to_vec();
                        uploaded = Some(copy.clone());
                        Ok(((), Box::new(move || copy.clone())))
                    })?;
                    if let Some(bytes) = uploaded {
                        let size = image.size(params.frame_index);
                        return self.inner.get_or_insert_with(key, &mut || {
                            Ok(Some((size, Cow::Owned(bytes.clone()))))
                        });
                    }
                }
                self.inner.get_or_insert_with(key, build)
            }

            fn remove(&self, key: &AtlasKey) {
                self.inner.remove(key);
            }
        }

        let saw_scope = Arc::new(AtomicBool::new(false));
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::from_pixel(4, 4, image::Rgba([11, 22, 33, 255])),
        )]));
        let painted_image = image.clone();
        let view_window = cx.add_window(|window, _| {
            window.sprite_atlas = Arc::new(ScopeAtlas {
                inner: window.sprite_atlas.clone(),
                saw_scope: saw_scope.clone(),
            });
            struct PaintImageView(Arc<RenderImage>);
            impl Render for PaintImageView {
                fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                    let image = self.0.clone();
                    crate::canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            window
                                .paint_image(
                                    bounds,
                                    bounds,
                                    Corners::default(),
                                    image.clone(),
                                    0,
                                    false,
                                )
                                .unwrap();
                        },
                    )
                    .size_full()
                }
            }
            PaintImageView(painted_image)
        });
        cx.update_window(view_window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        if cfg!(target_vendor = "apple") {
            assert!(saw_scope.load(Ordering::SeqCst));
            assert!(!image.has_cpu_pixels(0));
        } else {
            assert!(!saw_scope.load(Ordering::SeqCst));
            assert!(image.has_cpu_pixels(0));
        }
    }
}
