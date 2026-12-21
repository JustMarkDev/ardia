//! Div is the central, reusable element that most GPUI trees will be built from.
//! It functions as a container for other elements, and provides a number of
//! useful features for laying out and styling its children as well as binding
//! mouse events and action handlers. It is meant to be similar to the HTML `<div>`
//! element, but for GPUI.
//!
//! # Build your own div
//!
//! GPUI does not directly provide APIs for stateful, multi step events like `click`
//! and `drag`. We want GPUI users to be able to build their own abstractions for
//! their own needs. However, as a UI framework, we're also obliged to provide some
//! building blocks to make the process of building your own elements easier.
//! For this we have the [`Interactivity`] and the [`StyleRefinement`] structs, as well
//! as several associated traits. Together, these provide the full suite of Dom-like events
//! and Tailwind-like styling that you can use to build your own custom elements. Div is
//! constructed by combining these two systems into an all-in-one element.

use crate::{
    AbsoluteLength, Action, AlignItems, AnyDrag, AnyElement, AnyTooltip, AnyView, App,
    BackGestureEvent, BackgroundTag, BorderStyle, Bounds, ClickEvent, ContentMask, Corners,
    DefiniteLength, DispatchPhase, Display, Edges, Element, ElementId, Entity, EntityId,
    ExternalDragPayload, ExternalDragPayloadSource, FileDragPaths, FileDropEvent, Fill,
    FlexDirection, FlexWrap, FocusHandle, Global, GlobalElementId, Hitbox, HitboxBehavior,
    HitboxId, InspectorElementId, IsZero, JustifyContent, KeyContext, KeyDownEvent, KeyUpEvent,
    KeyboardButton, KeyboardClickEvent, LayoutId, Length, LongPressEvent, ModifiersChangedEvent,
    MouseButton, MouseClickEvent, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MousePressureEvent, MouseUpEvent, OngoingScroll, Overflow, ParentElement, PinchEvent, Pixels,
    Point, Render, ScrollEvent, SharedString, Size, Style, StyleRefinement, Styled, Task,
    TooltipId, TouchPhase, Visibility, Window, WindowControlArea, point, px, quad, relative, rems,
    size,
    style::{
        CompactLen, FAST_BIT_ALIGN_ITEMS, FAST_BIT_BG, FAST_BIT_CORNER_RADIUS, FAST_BIT_DISPLAY,
        FAST_BIT_FLEX_DIR, FAST_BIT_FLEX_PRESET, FAST_BIT_FLEX_WRAP, FAST_BIT_HOVER_BG,
        FAST_BIT_JUSTIFY_CONTENT, FAST_BIT_OVERFLOW_X, FAST_BIT_OVERFLOW_Y, FAST_BIT_TEXT_SIZE,
        FastDivStyle, FastFlex, STYLE_BIT_ALIGN, STYLE_BIT_BACKGROUND, STYLE_BIT_BORDER,
        STYLE_BIT_CORNERS, STYLE_BIT_CURSOR, STYLE_BIT_DISPLAY, STYLE_BIT_FLEX, STYLE_BIT_GAP,
        STYLE_BIT_OVERFLOW, STYLE_BIT_PADDING, STYLE_BIT_SIZE, STYLE_BIT_TEXT, STYLE_MASK_ALL,
    },
};
use collections::HashMap;
use gpui_util::ResultExt;
use refineable::Refineable;
use smallvec::SmallVec;
use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    cmp::Ordering,
    fmt::Debug,
    marker::PhantomData,
    mem,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use super::ImageCacheProvider;

#[cfg(feature = "stacker")]
type StackSafe<T> = stacksafe::StackSafe<T>;
#[cfg(not(feature = "stacker"))]
type StackSafe<T> = T;

pub(crate) const DRAG_THRESHOLD: f64 = 2.;
const DEFAULT_TOOLTIP_SHOW_DELAY: Duration = Duration::from_millis(500);
const HOVERABLE_TOOLTIP_HIDE_DELAY: Duration = Duration::from_millis(500);

/// The styling information for a given group.
pub struct GroupStyle {
    /// The identifier for this group.
    pub group: SharedString,

    /// The specific style refinement that this group would apply
    /// to its children.
    pub style: Box<StyleRefinement>,
}

/// An event for when a drag is moving over this element, with the given state type.
pub struct DragMoveEvent<T> {
    /// The mouse move event that triggered this drag move event.
    pub event: MouseMoveEvent,

    /// The bounds of this element.
    pub bounds: Bounds<Pixels>,
    drag: PhantomData<T>,
    dragged_item: Arc<dyn Any>,
}

impl<T: 'static> DragMoveEvent<T> {
    /// Returns the drag state for this event.
    pub fn drag<'b>(&self, cx: &'b App) -> &'b T {
        cx.active_drag
            .as_ref()
            .and_then(|drag| drag.value.downcast_ref::<T>())
            .expect("DragMoveEvent is only valid when the stored active drag is of the same type.")
    }

    /// An item that is about to be dropped.
    pub fn dragged_item(&self) -> &dyn Any {
        self.dragged_item.as_ref()
    }
}

fn scroll_is_settled(offset: Point<Pixels>, delta: Point<Pixels>, max: Point<Pixels>) -> bool {
    let settled_on = |offset: Pixels, delta: Pixels, max: Pixels| {
        let in_range = offset >= -max && offset <= px(0.);
        in_range && (offset + delta).clamp(-max, px(0.)) == offset
    };
    settled_on(offset.x, delta.x, max.x) && settled_on(offset.y, delta.y, max.y)
}

impl Interactivity {
    /// Create an `Interactivity`, capturing the caller location in debug mode.
    #[cfg(any(feature = "inspector", debug_assertions))]
    #[track_caller]
    pub fn new() -> Interactivity {
        Interactivity {
            source_location: Some(core::panic::Location::caller()),
            ..Default::default()
        }
    }

    /// Create an `Interactivity`, capturing the caller location in debug mode.
    #[cfg(not(any(feature = "inspector", debug_assertions)))]
    pub fn new() -> Interactivity {
        Interactivity::default()
    }

    /// Gets the source location of construction. Returns `None` when not in debug mode.
    pub fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        #[cfg(any(feature = "inspector", debug_assertions))]
        {
            self.source_location
        }

        #[cfg(not(any(feature = "inspector", debug_assertions)))]
        {
            None
        }
    }

    /// Bind the given callback to the mouse down event for the given mouse button, during the bubble phase.
    /// The imperative API equivalent of [`InteractiveElement::on_mouse_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to the view state from this callback.
    pub fn on_mouse_down(
        &mut self,
        button: MouseButton,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_down_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == button
                    && hitbox.is_hovered(window)
                {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse down event for any button, during the capture phase.
    /// The imperative API equivalent of [`InteractiveElement::capture_any_mouse_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn capture_any_mouse_down(
        &mut self,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_down_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.is_hovered(window) {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse down event for any button, during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_any_mouse_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_any_mouse_down(
        &mut self,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_down_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse pressure event, during the bubble phase
    /// the imperative API equivalent to [`InteractiveElement::on_mouse_pressure`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_mouse_pressure(
        &mut self,
        listener: impl Fn(&MousePressureEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_pressure_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse pressure event, during the capture phase
    /// the imperative API equivalent to [`InteractiveElement::on_mouse_pressure`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn capture_mouse_pressure(
        &mut self,
        listener: impl Fn(&MousePressureEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_pressure_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.is_hovered(window) {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse up event for the given button, during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_mouse_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_mouse_up(
        &mut self,
        button: MouseButton,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_up_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == button
                    && hitbox.is_hovered(window)
                {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse up event for any button, during the capture phase.
    /// The imperative API equivalent to [`InteractiveElement::capture_any_mouse_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn capture_any_mouse_up(
        &mut self,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_up_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.is_hovered(window) {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse up event for any button, during the bubble phase.
    /// The imperative API equivalent to [`Interactivity::on_any_mouse_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_any_mouse_up(
        &mut self,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_up_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse down event, on any button, during the capture phase,
    /// when the mouse is outside of the bounds of this element.
    /// The imperative API equivalent to [`InteractiveElement::on_mouse_down_out`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_mouse_down_out(
        &mut self,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_down_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Capture
                    && !window.has_active_prompt()
                    && !hitbox.contains(&window.mouse_position())
                {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to the mouse up event, for the given button, during the capture phase,
    /// when the mouse is outside of the bounds of this element.
    /// The imperative API equivalent to [`InteractiveElement::on_mouse_up_out`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_mouse_up_out(
        &mut self,
        button: MouseButton,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_up_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Capture
                    && event.button == button
                    && !hitbox.is_hovered(window)
                {
                    (listener)(event, window, cx);
                }
            }));
    }

    /// Bind the given callback to the mouse move event, during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_mouse_move`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_mouse_move(
        &mut self,
        listener: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_move_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    (listener)(event, window, cx);
                }
            }));
    }

    /// Bind the given callback to the mouse exit event, during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_mouse_exit`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_mouse_exit(
        &mut self,
        listener: impl Fn(&MouseExitEvent, &mut Window, &mut App) + 'static,
    ) {
        self.mouse_exit_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    (listener)(event, window, cx);
                }
            }));
    }

    /// Bind the given callback to [`FileDropEvent::Exited`] when a platform file drag
    /// leaves this element's window while the element is hovered.
    ///
    /// This is a window-local exit event, not notification that the platform drag session ended.
    /// The imperative API equivalent to [`InteractiveElement::on_file_drop_exit`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_file_drop_exit(
        &mut self,
        listener: impl Fn(&FileDropEvent, &mut Window, &mut App) + 'static,
    ) {
        self.file_drop_exit_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble
                    && matches!(event, FileDropEvent::Exited)
                    && hitbox.id.is_hovered_ignoring_last_input(window)
                {
                    (listener)(event, window, cx);
                }
            }));
    }

    /// Bind the given callback to the mouse drag event of the given type. Note that this
    /// will be called for all move events, inside or outside of this element, as long as the
    /// drag was started with this element under the mouse. Useful for implementing draggable
    /// UIs that don't conform to a drag and drop style interaction, like resizing.
    /// The imperative API equivalent to [`InteractiveElement::on_drag_move`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_drag_move<T>(
        &mut self,
        listener: impl Fn(&DragMoveEvent<T>, &mut Window, &mut App) + 'static,
    ) where
        T: 'static,
    {
        self.mouse_move_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Capture
                    && let Some(drag) = &cx.active_drag
                    && drag.value.as_ref().type_id() == TypeId::of::<T>()
                {
                    (listener)(
                        &DragMoveEvent {
                            event: event.clone(),
                            bounds: hitbox.bounds,
                            drag: PhantomData,
                            dragged_item: Arc::clone(&drag.value),
                        },
                        window,
                        cx,
                    );
                }
            }));
    }

    /// Bind the given callback to scroll events during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_scroll`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_scroll(&mut self, listener: impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static) {
        self.scroll_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                    (listener)(event, window, cx);
                }
            }));
    }

    /// The former name of [`Interactivity::on_scroll`].
    #[deprecated(note = "renamed to `on_scroll`")]
    pub fn on_scroll_wheel(
        &mut self,
        listener: impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static,
    ) {
        self.on_scroll(listener);
    }

    /// Bind the given callback to pinch gesture events during the bubble phase.
    /// A pinch over a [`crate::NativeView`] reaches the elements that hold it.
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_pinch(&mut self, listener: impl Fn(&PinchEvent, &mut Window, &mut App) + 'static) {
        self.pinch_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.should_handle_pinch(window) {
                    (listener)(event, window, cx);
                }
            }));
    }

    /// Bind the given callback to back-navigation gestures that start over this element.
    /// The imperative API equivalent to [`InteractiveElement::on_back_gesture`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_back_gesture(
        &mut self,
        listener: impl Fn(&BackGestureEvent, &mut Window, &mut App) + 'static,
    ) {
        self.back_gesture_listeners
            .push(Box::new(move |event, phase, hitbox, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    (listener)(event, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }));
    }

    /// Bind the given callback to pinch gesture events during the capture phase.
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn capture_pinch(
        &mut self,
        listener: impl Fn(&PinchEvent, &mut Window, &mut App) + 'static,
    ) {
        self.pinch_listeners
            .push(Box::new(move |event, phase, _hitbox, window, cx| {
                if phase == DispatchPhase::Capture {
                    (listener)(event, window, cx);
                } else {
                    cx.propagate();
                }
            }));
    }

    /// Bind the given callback to an action dispatch during the capture phase.
    /// The imperative API equivalent to [`InteractiveElement::capture_action`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn capture_action<A: Action>(
        &mut self,
        listener: impl Fn(&A, &mut Window, &mut App) + 'static,
    ) {
        self.action_listeners.push((
            TypeId::of::<A>(),
            Box::new(move |action, phase, window, cx| {
                let action = action.downcast_ref().unwrap();
                if phase == DispatchPhase::Capture {
                    (listener)(action, window, cx)
                } else {
                    cx.propagate();
                }
            }),
        ));
    }

    /// Bind the given callback to an action dispatch during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_action`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    #[track_caller]
    #[inline(always)]
    pub fn on_action<A: Action>(&mut self, listener: impl Fn(&A, &mut Window, &mut App) + 'static) {
        self.action_listeners.push((
            TypeId::of::<A>(),
            Box::new(move |action, phase, window, cx| {
                let action = action.downcast_ref().unwrap();
                if phase == DispatchPhase::Bubble {
                    (listener)(action, window, cx)
                }
            }),
        ));
    }

    /// Bind the given callback to an action dispatch, based on a dynamic action parameter
    /// instead of a type parameter. Useful for component libraries that want to expose
    /// action bindings to their users.
    /// The imperative API equivalent to [`InteractiveElement::on_boxed_action`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_boxed_action(
        &mut self,
        action: &dyn Action,
        listener: impl Fn(&dyn Action, &mut Window, &mut App) + 'static,
    ) {
        let action = action.boxed_clone();
        self.action_listeners.push((
            (*action).type_id(),
            Box::new(move |_, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    (listener)(&*action, window, cx)
                }
            }),
        ));
    }

    /// Bind the given callback to key down events during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_key_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_key_down(
        &mut self,
        listener: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
    ) {
        self.key_down_listeners
            .push(Box::new(move |event, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    (listener)(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to key down events during the capture phase.
    /// The imperative API equivalent to [`InteractiveElement::capture_key_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn capture_key_down(
        &mut self,
        listener: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
    ) {
        self.key_down_listeners
            .push(Box::new(move |event, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    listener(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to key up events during the bubble phase.
    /// The imperative API equivalent to [`InteractiveElement::on_key_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_key_up(&mut self, listener: impl Fn(&KeyUpEvent, &mut Window, &mut App) + 'static) {
        self.key_up_listeners
            .push(Box::new(move |event, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    listener(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to key up events during the capture phase.
    /// The imperative API equivalent to [`InteractiveElement::on_key_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn capture_key_up(
        &mut self,
        listener: impl Fn(&KeyUpEvent, &mut Window, &mut App) + 'static,
    ) {
        self.key_up_listeners
            .push(Box::new(move |event, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    listener(event, window, cx)
                }
            }));
    }

    /// Bind the given callback to modifiers changing events.
    /// The imperative API equivalent to [`InteractiveElement::on_modifiers_changed`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_modifiers_changed(
        &mut self,
        listener: impl Fn(&ModifiersChangedEvent, &mut Window, &mut App) + 'static,
    ) {
        self.modifiers_changed_listeners.push(Box::new(listener));
    }

    /// Bind the given callback to drop events of the given type, whether or not the drag started on this element.
    /// The imperative API equivalent to [`InteractiveElement::on_drop`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_drop<T: 'static>(&mut self, listener: impl Fn(&T, &mut Window, &mut App) + 'static) {
        self.drop_listeners.push((
            TypeId::of::<T>(),
            Box::new(move |dragged_value, window, cx| {
                listener(dragged_value.downcast_ref().unwrap(), window, cx);
            }),
        ));
    }

    /// Use the given predicate to determine whether or not a drop event should be dispatched to this element.
    /// The imperative API equivalent to [`InteractiveElement::can_drop`].
    pub fn can_drop(
        &mut self,
        predicate: impl Fn(&dyn Any, &mut Window, &mut App) -> bool + 'static,
    ) {
        self.can_drop_predicate = crate::fast::interactivity::rare(Box::new(predicate));
    }

    /// Bind the given callback to click events of this element.
    /// The imperative API equivalent to [`StatefulInteractiveElement::on_click`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    #[inline(always)]
    pub fn on_click(&mut self, listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static)
    where
        Self: Sized,
    {
        self.click_listeners.push(Rc::new(listener));
    }

    /// Bind the given callback to non-primary click events of this element.
    /// The imperative API equivalent to [`StatefulInteractiveElement::on_aux_click`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_aux_click(&mut self, listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static)
    where
        Self: Sized,
    {
        self.aux_click_listeners.push(Rc::new(listener));
    }

    /// On drag initiation, this callback will be used to create a new view to render the dragged value for a
    /// drag and drop operation. This API should also be used as the equivalent of 'on drag start' with
    /// the [`Self::on_drag_move`] API.
    /// The imperative API equivalent to [`StatefulInteractiveElement::on_drag`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_drag<T, W>(
        &mut self,
        value: T,
        constructor: impl Fn(&T, Point<Pixels>, &mut Window, &mut App) -> Entity<W> + 'static,
    ) where
        Self: Sized,
        T: 'static,
        W: 'static + Render,
    {
        debug_assert!(
            self.drag_listener.is_none(),
            "calling on_drag more than once on the same element is not supported"
        );
        self.drag_listener = crate::fast::interactivity::rare(DragListener {
            value: Arc::new(value),
            render: Box::new(move |value, offset, window, cx| {
                constructor(value.downcast_ref().unwrap(), offset, window, cx).into()
            }),
            external_payload: None,
            external_payload_over_native_views: false,
        });
    }

    /// Registers a callback resolving a payload to offer the platform if a drag started by this
    /// element leaves the window. It is invoked at most once per drag gesture, when the pointer
    /// exits the viewport. Must be called after [`Self::on_drag`], with the same dragged value
    /// type `T`.
    pub fn external_drag_payload<T>(
        &mut self,
        resolver: impl Fn(&T, &mut Window, &mut App) -> Option<ExternalDragPayload> + 'static,
    ) where
        Self: Sized,
        T: 'static,
    {
        self.set_external_drag_payload(resolver, false);
    }

    /// Registers a callback resolving the files to offer the platform for a drag started by this
    /// element. Like [`Self::external_drag_payload`], but the drag is also handed to the platform
    /// as soon as the pointer is over a native view no GPUI content covers, so the native view
    /// can take the files as it would a drag from another app, and a callback that has no files
    /// yet is asked again on later moves and by [`Window::offer_active_drag_to_platform`]. Must be
    /// called after [`Self::on_drag`], with the same dragged value type `T`.
    pub fn external_file_drag_payload<T>(
        &mut self,
        resolver: impl Fn(&T, &mut Window, &mut App) -> Option<FileDragPaths> + 'static,
    ) where
        Self: Sized,
        T: 'static,
    {
        self.set_external_drag_payload(
            move |value: &T, window: &mut Window, cx: &mut App| {
                resolver(value, window, cx).map(ExternalDragPayload::Files)
            },
            true,
        );
    }

    fn set_external_drag_payload<T>(
        &mut self,
        resolver: impl Fn(&T, &mut Window, &mut App) -> Option<ExternalDragPayload> + 'static,
        over_native_views: bool,
    ) where
        T: 'static,
    {
        let Some(drag_listener) = self.drag_listener.as_mut() else {
            debug_assert!(false, "external_drag_payload must be called after on_drag");
            return;
        };
        debug_assert!(
            drag_listener.value.as_ref().type_id() == TypeId::of::<T>(),
            "external_drag_payload must use the same dragged value type as on_drag"
        );
        debug_assert!(
            drag_listener.external_payload.is_none(),
            "calling external_drag_payload more than once on the same element is not supported"
        );
        drag_listener.external_payload = Some(Box::new(move |value, window, cx| {
            resolver(value.downcast_ref::<T>()?, window, cx)
        }));
        drag_listener.external_payload_over_native_views = over_native_views;
    }

    /// Bind the given callback on the hover start and end events of this element. Note that the boolean
    /// passed to the callback is true when the hover starts and false when it ends.
    /// Transitions caused by layout changes under a stationary mouse also invoke the callback.
    ///
    /// By default, keyboard input suppresses hover until the next mouse move, mouse down, or touch. Set
    /// [`HoverListenerMode::InputModalityIndependent`] with [`Self::hover_listener_mode`] to
    /// continue hit-testing hover after keyboard input.
    /// The imperative API equivalent to [`StatefulInteractiveElement::on_hover`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    pub fn on_hover(&mut self, listener: impl Fn(&bool, &mut Window, &mut App) + 'static)
    where
        Self: Sized,
    {
        debug_assert!(
            self.hover_listener.is_none(),
            "calling on_hover more than once on the same element is not supported"
        );
        self.hover_listener = crate::fast::interactivity::rare(Box::new(listener));
    }

    /// Sets how [`Self::on_hover`] responds to key presses while the mouse is stationary.
    /// This affects only the hover listener, not hover styles or tooltips. The imperative API
    /// equivalent to [`StatefulInteractiveElement::hover_listener_mode`].
    pub fn hover_listener_mode(&mut self, mode: HoverListenerMode)
    where
        Self: Sized,
    {
        self.hover_listener_mode = mode;
    }

    /// Constructs a tooltip when the element is hovered or long-pressed.
    /// The imperative API equivalent to [`StatefulInteractiveElement::tooltip`].
    pub fn tooltip(&mut self, build_tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static)
    where
        Self: Sized,
    {
        debug_assert!(
            self.tooltip_builder.is_none(),
            "calling tooltip more than once on the same element is not supported"
        );
        self.tooltip_builder = crate::fast::interactivity::rare(TooltipBuilder {
            build: Rc::new(build_tooltip),
            hoverable: false,
        });
    }

    /// Constructs a tooltip when the element is hovered or long-pressed.
    /// The tooltip itself is also hoverable and won't disappear when the user moves the mouse into
    /// the tooltip. The imperative API equivalent to [`StatefulInteractiveElement::hoverable_tooltip`].
    pub fn hoverable_tooltip(
        &mut self,
        build_tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) where
        Self: Sized,
    {
        debug_assert!(
            self.tooltip_builder.is_none(),
            "calling tooltip more than once on the same element is not supported"
        );
        self.tooltip_builder = crate::fast::interactivity::rare(TooltipBuilder {
            build: Rc::new(build_tooltip),
            hoverable: true,
        });
    }

    /// Sets the delay before this element's tooltip is shown on hover.
    ///
    /// Touch long presses show the tooltip immediately once the gesture is recognized.
    /// The imperative API equivalent to [`StatefulInteractiveElement::tooltip_show_delay`].
    pub fn tooltip_show_delay(&mut self, delay: Duration) {
        self.tooltip_show_delay = Some(delay);
    }

    /// Block the mouse from all interactions with elements behind this element's hitbox. Typically
    /// `block_mouse_except_scroll` should be preferred.
    ///
    /// The imperative API equivalent to [`InteractiveElement::occlude`]
    pub fn occlude_mouse(&mut self) {
        self.hitbox_behavior = HitboxBehavior::BlockMouse;
    }

    /// Set the bounds of this element as a window control area for the platform window.
    /// The imperative API equivalent to [`InteractiveElement::window_control_area`]
    pub fn window_control_area(&mut self, area: WindowControlArea) {
        self.window_control = Some(area);
    }

    /// Block non-scroll mouse interactions with elements behind this element's hitbox.
    /// The imperative API equivalent to [`InteractiveElement::block_mouse_except_scroll`].
    ///
    /// See [`Hitbox::is_hovered`] for details.
    pub fn block_mouse_except_scroll(&mut self) {
        self.hitbox_behavior = HitboxBehavior::BlockMouseExceptScroll;
    }

    fn has_pinch_listeners(&self) -> bool {
        !self.pinch_listeners.is_empty()
    }
}

/// A trait for elements that want to use the standard GPUI event handlers that don't
/// require any state.
pub trait InteractiveElement: Sized {
    /// Retrieve the interactivity state associated with this element
    fn interactivity(&mut self) -> &mut Interactivity;

    /// Assign this element to a group of elements that can be styled together
    fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.interactivity().group = Some(group.into());
        self
    }

    /// Assign this element an ID, so that it can be used with interactivity
    fn id(mut self, id: impl Into<ElementId>) -> Stateful<Self> {
        self.interactivity().element_id = Some(id.into());

        Stateful { element: self }
    }

    /// Track the focus state of the given focus handle on this element.
    /// If the focus handle is focused by the application, this element will
    /// apply its focused styles.
    fn track_focus(mut self, focus_handle: &FocusHandle) -> Self {
        self.interactivity().focusable = true;
        self.interactivity().tracked_focus_handle = Some(focus_handle.clone());
        self
    }

    /// Set whether this element is a tab stop.
    ///
    /// When false, the element remains in tab-index order but cannot be reached via keyboard navigation.
    /// Useful for container elements: focus the container, then call `window.focus_next(cx)` to focus
    /// the first tab stop inside it while having the container element itself be unreachable via the keyboard.
    /// Should only be used with `tab_index`.
    fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.interactivity().tab_stop = tab_stop;
        self
    }

    /// Set index of the tab stop order, and set this node as a tab stop.
    /// This will default the element to being a tab stop. See [`Self::tab_stop`] for more information.
    /// This should only be used in conjunction with `tab_group`
    /// in order to not interfere with the tab index of other elements.
    fn tab_index(mut self, index: isize) -> Self {
        self.interactivity().focusable = true;
        self.interactivity().tab_index = Some(index);
        self.interactivity().tab_stop = true;
        self
    }

    /// Designate this div as a "tab group". Tab groups have their own location in the tab-index order,
    /// but for children of the tab group, the tab index is reset to 0. This can be useful for swapping
    /// the order of tab stops within the group, without having to renumber all the tab stops in the whole
    /// application.
    fn tab_group(mut self) -> Self {
        self.interactivity().tab_group = true;
        if self.interactivity().tab_index.is_none() {
            self.interactivity().tab_index = Some(0);
        }
        self
    }

    /// Set the keymap context for this element. This will be used to determine
    /// which action to dispatch from the keymap.
    fn key_context<C, E>(mut self, key_context: C) -> Self
    where
        C: TryInto<KeyContext, Error = E>,
        E: std::fmt::Display,
    {
        if let Some(key_context) = key_context.try_into().log_err() {
            self.interactivity().key_context = Some(key_context);
        }
        self
    }

    /// Apply the given style to this element when the mouse hovers over it
    fn hover(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        debug_assert!(
            self.interactivity().hover_style.is_none(),
            "hover style already set"
        );
        let mut style = take_div_style();
        *style = f(StyleRefinement::default());
        self.interactivity().hover_style = Some(style);
        self
    }

    /// Apply the given style to this element when the mouse hovers over a group member
    fn group_hover(
        mut self,
        group_name: impl Into<SharedString>,
        f: impl FnOnce(StyleRefinement) -> StyleRefinement,
    ) -> Self {
        self.interactivity().group_hover_style = crate::fast::interactivity::rare(GroupStyle {
            group: group_name.into(),
            style: Box::new(f(StyleRefinement::default())),
        });
        self
    }

    /// Bind the given callback to the mouse down event for the given mouse button.
    /// The fluent API equivalent to [`Interactivity::on_mouse_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to the view state from this callback.
    #[inline(always)]
    fn on_mouse_down(
        mut self,
        button: MouseButton,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_mouse_down(button, listener);
        self
    }

    /// Set a key that can be used to look up this element's bounds
    /// in the [`crate::VisualTestContext::debug_bounds`] map.
    ///
    /// Selectors are only recorded in debug builds with the `test-support`
    /// feature. Elsewhere this is a no-op, so `test-support` can stay enabled
    /// in release builds without the per-frame cost.
    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    fn debug_selector(mut self, f: impl FnOnce() -> String) -> Self {
        self.interactivity().debug_selector = Some(f());
        self
    }

    /// Set a key that can be used to look up this element's bounds
    /// in the [`crate::VisualTestContext::debug_bounds`] map.
    ///
    /// Selectors are only recorded in debug builds with the `test-support`
    /// feature. Elsewhere this is a no-op, so `test-support` can stay enabled
    /// in release builds without the per-frame cost.
    #[cfg(not(any(test, all(debug_assertions, feature = "test-support"))))]
    #[inline]
    fn debug_selector(self, _: impl FnOnce() -> String) -> Self {
        self
    }

    /// Bind the given callback to the mouse down event for any button, during the capture phase.
    /// The fluent API equivalent to [`Interactivity::capture_any_mouse_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn capture_any_mouse_down(
        mut self,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().capture_any_mouse_down(listener);
        self
    }

    /// Bind the given callback to the mouse down event for any button, during the capture phase.
    /// The fluent API equivalent to [`Interactivity::on_any_mouse_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_any_mouse_down(
        mut self,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_any_mouse_down(listener);
        self
    }

    /// Bind the given callback to the mouse up event for the given button, during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_mouse_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_mouse_up(
        mut self,
        button: MouseButton,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_mouse_up(button, listener);
        self
    }

    /// Bind the given callback to the mouse up event for any button, during the capture phase.
    /// The fluent API equivalent to [`Interactivity::capture_any_mouse_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn capture_any_mouse_up(
        mut self,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().capture_any_mouse_up(listener);
        self
    }

    /// Bind the given callback to the mouse pressure event, during the bubble phase
    /// the fluent API equivalent to [`Interactivity::on_mouse_pressure`]
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_mouse_pressure(
        mut self,
        listener: impl Fn(&MousePressureEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_mouse_pressure(listener);
        self
    }

    /// Bind the given callback to the mouse pressure event, during the capture phase
    /// the fluent API equivalent to [`Interactivity::on_mouse_pressure`]
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn capture_mouse_pressure(
        mut self,
        listener: impl Fn(&MousePressureEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().capture_mouse_pressure(listener);
        self
    }

    /// Bind the given callback to the mouse down event, on any button, during the capture phase,
    /// when the mouse is outside of the bounds of this element.
    /// The fluent API equivalent to [`Interactivity::on_mouse_down_out`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_mouse_down_out(
        mut self,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_mouse_down_out(listener);
        self
    }

    /// Bind the given callback to the mouse up event, for the given button, during the capture phase,
    /// when the mouse is outside of the bounds of this element.
    /// The fluent API equivalent to [`Interactivity::on_mouse_up_out`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_mouse_up_out(
        mut self,
        button: MouseButton,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_mouse_up_out(button, listener);
        self
    }

    /// Bind the given callback to the mouse move event, during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_mouse_move`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_mouse_move(
        mut self,
        listener: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_mouse_move(listener);
        self
    }

    /// Bind the given callback to the mouse exit event, during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_mouse_exit`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_mouse_exit(
        mut self,
        listener: impl Fn(&MouseExitEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_mouse_exit(listener);
        self
    }

    /// Bind the given callback to [`FileDropEvent::Exited`] when a platform file drag
    /// leaves this element's window while the element is hovered.
    ///
    /// This is a window-local exit event, not notification that the platform drag session ended.
    /// The fluent API equivalent to [`Interactivity::on_file_drop_exit`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_file_drop_exit(
        mut self,
        listener: impl Fn(&FileDropEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_file_drop_exit(listener);
        self
    }

    /// Bind the given callback to the mouse drag event of the given type. Note that this
    /// will be called for all move events, inside or outside of this element, as long as the
    /// drag was started with this element under the mouse. Useful for implementing draggable
    /// UIs that don't conform to a drag and drop style interaction, like resizing.
    /// The fluent API equivalent to [`Interactivity::on_drag_move`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_drag_move<T: 'static>(
        mut self,
        listener: impl Fn(&DragMoveEvent<T>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_drag_move(listener);
        self
    }

    /// Bind the given callback to scroll events during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_scroll`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_scroll(
        mut self,
        listener: impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_scroll(listener);
        self
    }

    /// The former name of [`InteractiveElement::on_scroll`].
    #[deprecated(note = "renamed to `on_scroll`")]
    fn on_scroll_wheel(
        self,
        listener: impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_scroll(listener)
    }

    /// Bind the given callback to pinch gesture events during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_pinch`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_pinch(mut self, listener: impl Fn(&PinchEvent, &mut Window, &mut App) + 'static) -> Self {
        self.interactivity().on_pinch(listener);
        self
    }

    /// Bind the given callback to back-navigation gestures that start over this
    /// element, such as the iOS swipe from the leading screen edge. The innermost
    /// element with a back listener claims the gesture and receives every phase.
    /// The fluent API equivalent to [`Interactivity::on_back_gesture`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_back_gesture(
        mut self,
        listener: impl Fn(&BackGestureEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_back_gesture(listener);
        self
    }

    /// Bind the given callback to pinch gesture events during the capture phase.
    /// The fluent API equivalent to [`Interactivity::capture_pinch`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn capture_pinch(
        mut self,
        listener: impl Fn(&PinchEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().capture_pinch(listener);
        self
    }
    /// Capture the given action, before normal action dispatch can fire.
    /// The fluent API equivalent to [`Interactivity::capture_action`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn capture_action<A: Action>(
        mut self,
        listener: impl Fn(&A, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().capture_action(listener);
        self
    }

    /// Bind the given callback to an action dispatch during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_action`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    #[track_caller]
    #[inline(always)]
    fn on_action<A: Action>(
        mut self,
        listener: impl Fn(&A, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_action(listener);
        self
    }

    /// Bind the given callback to an action dispatch, based on a dynamic action parameter
    /// instead of a type parameter. Useful for component libraries that want to expose
    /// action bindings to their users.
    /// The fluent API equivalent to [`Interactivity::on_boxed_action`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_boxed_action(
        mut self,
        action: &dyn Action,
        listener: impl Fn(&dyn Action, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_boxed_action(action, listener);
        self
    }

    /// Bind the given callback to key down events during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_key_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_key_down(
        mut self,
        listener: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_key_down(listener);
        self
    }

    /// Bind the given callback to key down events during the capture phase.
    /// The fluent API equivalent to [`Interactivity::capture_key_down`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn capture_key_down(
        mut self,
        listener: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().capture_key_down(listener);
        self
    }

    /// Bind the given callback to key up events during the bubble phase.
    /// The fluent API equivalent to [`Interactivity::on_key_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_key_up(
        mut self,
        listener: impl Fn(&KeyUpEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_key_up(listener);
        self
    }

    /// Bind the given callback to key up events during the capture phase.
    /// The fluent API equivalent to [`Interactivity::capture_key_up`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn capture_key_up(
        mut self,
        listener: impl Fn(&KeyUpEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().capture_key_up(listener);
        self
    }

    /// Bind the given callback to modifiers changing events.
    /// The fluent API equivalent to [`Interactivity::on_modifiers_changed`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    #[inline(always)]
    fn on_modifiers_changed(
        mut self,
        listener: impl Fn(&ModifiersChangedEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_modifiers_changed(listener);
        self
    }

    /// Apply the given style when the given data type is dragged over this element
    ///
    /// Refinements that change layout or the transform, such as
    /// [`Styled::scale`], need the element to have an id. Without one, only
    /// the paint-only properties of the style, such as colors, apply.
    fn drag_over<S: 'static>(
        mut self,
        f: impl 'static + Fn(StyleRefinement, &S, &mut Window, &mut App) -> StyleRefinement,
    ) -> Self {
        self.interactivity().drag_over_styles.push((
            TypeId::of::<S>(),
            Box::new(move |currently_dragged: &dyn Any, window, cx| {
                f(
                    StyleRefinement::default(),
                    currently_dragged.downcast_ref::<S>().unwrap(),
                    window,
                    cx,
                )
            }),
        ));
        self
    }

    /// Apply the given style when the given data type is dragged over this element's group
    fn group_drag_over<S: 'static>(
        mut self,
        group_name: impl Into<SharedString>,
        f: impl FnOnce(StyleRefinement) -> StyleRefinement,
    ) -> Self {
        self.interactivity().group_drag_over_styles.push((
            TypeId::of::<S>(),
            GroupStyle {
                group: group_name.into(),
                style: Box::new(f(StyleRefinement::default())),
            },
        ));
        self
    }

    /// Bind the given callback to drop events of the given type, whether or not the drag started on this element.
    /// The fluent API equivalent to [`Interactivity::on_drop`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_drop<T: 'static>(
        mut self,
        listener: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.interactivity().on_drop(listener);
        self
    }

    /// Use the given predicate to determine whether or not a drop event should be dispatched to this element.
    /// The fluent API equivalent to [`Interactivity::can_drop`].
    fn can_drop(
        mut self,
        predicate: impl Fn(&dyn Any, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.interactivity().can_drop(predicate);
        self
    }

    /// Block the mouse from all interactions with elements behind this element's hitbox. Typically
    /// `block_mouse_except_scroll` should be preferred.
    /// The fluent API equivalent to [`Interactivity::occlude_mouse`].
    fn occlude(mut self) -> Self {
        self.interactivity().occlude_mouse();
        self
    }

    /// Set the bounds of this element as a window control area for the platform window.
    /// The fluent API equivalent to [`Interactivity::window_control_area`].
    fn window_control_area(mut self, area: WindowControlArea) -> Self {
        self.interactivity().window_control_area(area);
        self
    }

    /// Block non-scroll mouse interactions with elements behind this element's hitbox.
    /// The fluent API equivalent to [`Interactivity::block_mouse_except_scroll`].
    ///
    /// See [`Hitbox::is_hovered`] for details.
    fn block_mouse_except_scroll(mut self) -> Self {
        self.interactivity().block_mouse_except_scroll();
        self
    }

    /// Set the given styles to be applied when this element, specifically, is focused.
    /// Requires that the element is focusable. Elements can be made focusable using [`InteractiveElement::track_focus`].
    fn focus(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self
    where
        Self: Sized,
    {
        self.interactivity().focus_style = Some(Box::new(f(StyleRefinement::default())));
        self
    }

    /// Set the given styles to be applied when this element is inside another element that is focused.
    /// Requires that the element is focusable. Elements can be made focusable using [`InteractiveElement::track_focus`].
    fn in_focus(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self
    where
        Self: Sized,
    {
        self.interactivity().in_focus_style = Some(Box::new(f(StyleRefinement::default())));
        self
    }

    /// Set the given styles to be applied when this element is focused via keyboard navigation.
    /// This is similar to CSS's `:focus-visible` pseudo-class - it only applies when the element
    /// is focused AND the user is navigating via keyboard (not mouse clicks).
    /// Requires that the element is focusable. Elements can be made focusable using [`InteractiveElement::track_focus`].
    fn focus_visible(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self
    where
        Self: Sized,
    {
        self.interactivity().focus_visible_style = Some(Box::new(f(StyleRefinement::default())));
        self
    }
}

/// A trait for elements that want to use the standard GPUI interactivity features
/// that require state.
pub trait StatefulInteractiveElement: InteractiveElement {
    #[allow(missing_docs)]
    fn observe_control_click(mut self, tag: u16) -> Self {
        self.interactivity().aria.control_click = Some(tag);
        self
    }

    /// Set the accessible role for this element.
    ///
    /// See the [accessibility guide](crate::_accessibility) for an overview.
    fn role(mut self, role: accesskit::Role) -> Self {
        debug_assert!(
            role != accesskit::Role::GenericContainer,
            "GenericContainer is filtered out of the a11y tree and has no effect"
        );
        self.interactivity().override_role = Some(role);
        self
    }

    /// Set the author-provided identifier exposed to accessibility clients.
    ///
    /// Unlike the GPUI element ID, this value is visible outside the process.
    /// Keep it stable and unique within its accessibility tree.
    /// AccessKit maps it to platform identifiers where supported, including
    /// UIA `AutomationId` on Windows, `AXIdentifier` on macOS, and AT-SPI
    /// `AccessibleId` on Linux stacks whose deployed adapter exposes it.
    fn accessibility_id(mut self, id: impl Into<SharedString>) -> Self {
        self.interactivity().aria.author_id = Some(id.into());
        self
    }

    /// Expose a press action to assistive technology for an element that
    /// handles mouse-down rather than clicks. Pressing it through assistive
    /// technology sends a left click to the centre of its bounds.
    fn aria_pressable(mut self) -> Self {
        self.interactivity().aria.pressable = true;
        self
    }

    /// Mark this element as disabled for assistive technology (`AXEnabled`
    /// false on macOS).
    fn aria_disabled(mut self, disabled: bool) -> Self {
        self.interactivity().aria.disabled = disabled;
        self
    }

    #[doc(hidden)]
    fn aria_busy(mut self, busy: bool) -> Self {
        self.interactivity().aria.busy = busy;
        self
    }

    /// Set the accessible label for this element.
    fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.interactivity().aria.label = Some(label.into());
        self
    }

    /// Set the accessible description for this element. Unlike the label (which
    /// names the element), the description provides supplementary information
    /// that assistive technology announces after the name, role, and value -
    /// for example a settings subtitle or a hint.
    fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.interactivity().aria.description = Some(description.into());
        self
    }

    /// Set the keyboard shortcut(s) that activate this element, announced by
    /// assistive technology (maps to AccessKit's `keyboard_shortcut`).
    ///
    /// Note that this does not create a keymap. It simply instructs assistive
    /// technology what the keymap is.
    fn aria_keyshortcuts(mut self, keyshortcuts: impl Into<SharedString>) -> Self {
        self.interactivity().aria.keyshortcuts = Some(keyshortcuts.into());
        self
    }

    /// Report this element as the focused node in the accessibility tree,
    /// overriding the element that holds real keyboard focus — but only while
    /// one of its ancestors actually holds focus.
    ///
    /// This implements the `aria-activedescendant` pattern for composite
    /// widgets that keep keyboard focus on a container (e.g. a menu or
    /// listbox) while a child is "selected": set this on the selected child so
    /// assistive technology announces and highlights it as focused.
    ///
    /// The element must also have a [`role`][Self::role] (and an id) so it
    /// produces an accessibility node. Unlike the web's container-side
    /// `aria-activedescendant`, this is set on the descendant; GPUI honors it
    /// only when a focused ancestor is present in the tree, so it is safe to
    /// set unconditionally on the selected child — if the container isn't
    /// focused, the claim is ignored.
    fn aria_active_descendant(mut self) -> Self {
        self.interactivity().report_active_descendant_focus = true;
        self
    }

    /// Contribute synthetic accessibility nodes — nodes that don't correspond
    /// to any element — as children of this element's a11y node. For example,
    /// text runs describing an editor's text content.
    ///
    /// The closure is called after this element is prepainted, and only if it
    /// contributed a node to the accessibility tree (i.e. it has an id and a
    /// [`role`][StatefulInteractiveElement::role]).
    ///
    /// See [`Element::a11y_synthetic_children`] for details.
    fn a11y_synthetic_children(
        mut self,
        f: impl FnOnce(&mut crate::A11ySubtreeBuilder) + 'static,
    ) -> Self {
        self.interactivity().a11y_synthetic_children =
            crate::fast::interactivity::rare(Box::new(f));
        self
    }

    /// Set the selected state for this element.
    fn aria_selected(mut self, selected: bool) -> Self {
        self.interactivity().aria.selected = Some(selected);
        self
    }

    /// Set the expanded state for this element.
    fn aria_expanded(mut self, expanded: bool) -> Self {
        self.interactivity().aria.expanded = Some(expanded);
        self
    }

    /// Set the toggled state for this element.
    fn aria_toggled(mut self, toggled: accesskit::Toggled) -> Self {
        self.interactivity().aria.toggled = Some(toggled);
        self
    }

    /// Set the numeric value for this element.
    fn aria_numeric_value(mut self, value: f64) -> Self {
        self.interactivity().aria.numeric_value = Some(value);
        self
    }

    /// Set the step by which assistive technology should expect the numeric
    /// value of this element to change (e.g. when incrementing a spin button).
    fn aria_numeric_value_step(mut self, step: f64) -> Self {
        self.interactivity().aria.numeric_value_step = Some(step);
        self
    }

    /// Set the string value of this element, e.g. the text content of a simple
    /// text input.
    fn aria_value(mut self, value: impl Into<SharedString>) -> Self {
        self.interactivity().aria.value = Some(value.into());
        self
    }

    /// Set the placeholder text reported to assistive technology for this
    /// element, shown when a text input is empty.
    fn aria_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.interactivity().aria.placeholder = Some(placeholder.into());
        self
    }

    /// Set the minimum numeric value for this element.
    fn aria_min_numeric_value(mut self, value: f64) -> Self {
        self.interactivity().aria.min_numeric_value = Some(value);
        self
    }

    /// Set the maximum numeric value for this element.
    fn aria_max_numeric_value(mut self, value: f64) -> Self {
        self.interactivity().aria.max_numeric_value = Some(value);
        self
    }

    /// Set the orientation of this element.
    fn aria_orientation(mut self, orientation: accesskit::Orientation) -> Self {
        self.interactivity().aria.orientation = Some(orientation);
        self
    }

    /// Set the heading level of this element.
    fn aria_level(mut self, level: usize) -> Self {
        self.interactivity().aria.level = Some(level);
        self
    }

    /// Set the position in set of this element.
    fn aria_position_in_set(mut self, position: usize) -> Self {
        self.interactivity().aria.position_in_set = Some(position);
        self
    }

    /// Set the size of set for this element.
    fn aria_size_of_set(mut self, size: usize) -> Self {
        self.interactivity().aria.size_of_set = Some(size);
        self
    }

    /// Set the row index for this element.
    fn aria_row_index(mut self, index: usize) -> Self {
        self.interactivity().aria.row_index = Some(index);
        self
    }

    /// Set the column index for this element.
    fn aria_column_index(mut self, index: usize) -> Self {
        self.interactivity().aria.column_index = Some(index);
        self
    }

    /// Set the row count for this element.
    fn aria_row_count(mut self, count: usize) -> Self {
        self.interactivity().aria.row_count = Some(count);
        self
    }

    /// Set the column count for this element.
    fn aria_column_count(mut self, count: usize) -> Self {
        self.interactivity().aria.column_count = Some(count);
        self
    }

    /// Register a handler for an accessibility action on this element.
    /// The handler is called when a screen reader requests the given action.
    ///
    /// See the [accessibility guide](crate::_accessibility) for an overview.
    #[inline(always)]
    fn on_a11y_action(
        mut self,
        action: accesskit::Action,
        listener: impl FnMut(Option<&accesskit::ActionData>, &mut crate::Window, &mut crate::App)
        + 'static,
    ) -> Self {
        self.interactivity()
            .a11y_action_listeners
            .push((action, Box::new(listener)));
        self
    }

    /// Set this element to focusable.
    fn focusable(mut self) -> Self {
        self.interactivity().focusable = true;
        self
    }

    /// Set the overflow x and y to scroll.
    fn overflow_scroll(mut self) -> Self {
        self.interactivity().base_style.overflow.x = Some(Overflow::Scroll);
        self.interactivity().base_style.overflow.y = Some(Overflow::Scroll);
        self
    }

    /// Set the overflow x to scroll.
    fn overflow_x_scroll(mut self) -> Self {
        self.interactivity().base_style.overflow.x = Some(Overflow::Scroll);
        self
    }

    /// Set the overflow y to scroll.
    fn overflow_y_scroll(mut self) -> Self {
        self.interactivity().base_style.overflow.y = Some(Overflow::Scroll);
        self
    }

    /// Restrict scrolling of this element to the axis of the input gesture.
    ///
    /// See [`Style::restrict_scroll_to_axis`](crate::Style::restrict_scroll_to_axis) for details.
    fn restrict_scroll_to_axis(mut self) -> Self {
        self.interactivity().base_style.restrict_scroll_to_axis = Some(true);
        self
    }

    /// Track the scroll state of this element with the given handle.
    fn track_scroll(mut self, scroll_handle: &ScrollHandle) -> Self {
        self.interactivity().tracked_scroll_handle = Some(scroll_handle.clone());
        self
    }

    /// Track the scroll state of this element with the given handle.
    fn anchor_scroll(mut self, scroll_anchor: Option<ScrollAnchor>) -> Self {
        self.interactivity().scroll_anchor = crate::fast::interactivity::rare_option(scroll_anchor);
        self
    }

    /// Set the given styles to be applied when this element is active.
    fn active(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self
    where
        Self: Sized,
    {
        self.interactivity().active_style = Some(Box::new(f(StyleRefinement::default())));
        self
    }

    /// Set the given styles to be applied when this element's group is active.
    fn group_active(
        mut self,
        group_name: impl Into<SharedString>,
        f: impl FnOnce(StyleRefinement) -> StyleRefinement,
    ) -> Self
    where
        Self: Sized,
    {
        self.interactivity().group_active_style = crate::fast::interactivity::rare(GroupStyle {
            group: group_name.into(),
            style: Box::new(f(StyleRefinement::default())),
        });
        self
    }

    /// Bind the given callback to click events of this element.
    /// The fluent API equivalent to [`Interactivity::on_click`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    #[inline(always)]
    fn on_click(mut self, listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self
    where
        Self: Sized,
    {
        self.interactivity().on_click(listener);
        self
    }

    /// Bind the given callback to non-primary click events of this element.
    /// The fluent API equivalent to [`Interactivity::on_aux_click`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_aux_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self
    where
        Self: Sized,
    {
        self.interactivity().on_aux_click(listener);
        self
    }

    /// On drag initiation, this callback will be used to create a new view to render the dragged value for a
    /// drag and drop operation. This API should also be used as the equivalent of 'on drag start' with
    /// the [`InteractiveElement::on_drag_move`] API.
    /// The callback also has access to the offset of triggering click from the origin of parent element.
    /// The fluent API equivalent to [`Interactivity::on_drag`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_drag<T, W>(
        mut self,
        value: T,
        constructor: impl Fn(&T, Point<Pixels>, &mut Window, &mut App) -> Entity<W> + 'static,
    ) -> Self
    where
        Self: Sized,
        T: 'static,
        W: 'static + Render,
    {
        self.interactivity().on_drag(value, constructor);
        self
    }

    /// Registers a callback resolving a payload to offer the platform if a drag started by this
    /// element leaves the window. It is invoked at most once per drag gesture, when the pointer
    /// exits the viewport. Must be called after [`Self::on_drag`], with the same dragged value
    /// type `T`.
    /// The fluent API equivalent to [`Interactivity::external_drag_payload`].
    fn external_drag_payload<T>(
        mut self,
        resolver: impl Fn(&T, &mut Window, &mut App) -> Option<ExternalDragPayload> + 'static,
    ) -> Self
    where
        Self: Sized,
        T: 'static,
    {
        self.interactivity().external_drag_payload(resolver);
        self
    }

    /// Registers a callback resolving the files to offer the platform for a drag started by this
    /// element, handed over when the pointer leaves the window or is over a native view.
    /// The fluent API equivalent to [`Interactivity::external_file_drag_payload`].
    fn external_file_drag_payload<T>(
        mut self,
        resolver: impl Fn(&T, &mut Window, &mut App) -> Option<FileDragPaths> + 'static,
    ) -> Self
    where
        Self: Sized,
        T: 'static,
    {
        self.interactivity().external_file_drag_payload(resolver);
        self
    }

    /// Bind the given callback on the hover start and end events of this element. Note that the boolean
    /// passed to the callback is true when the hover starts and false when it ends.
    /// Transitions caused by layout changes under a stationary mouse also invoke the callback.
    ///
    /// By default, keyboard input suppresses hover until the next mouse move, mouse down, or touch. Set
    /// [`HoverListenerMode::InputModalityIndependent`] with [`Self::hover_listener_mode`] to
    /// continue hit-testing hover after keyboard input.
    /// The fluent API equivalent to [`Interactivity::on_hover`].
    ///
    /// See [`Context::listener`](crate::Context::listener) to get access to a view's state from this callback.
    fn on_hover(mut self, listener: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self
    where
        Self: Sized,
    {
        self.interactivity().on_hover(listener);
        self
    }

    /// Sets how [`Self::on_hover`] responds to key presses while the mouse is stationary.
    /// This affects only the hover listener, not hover styles or tooltips. The fluent API
    /// equivalent to [`Interactivity::hover_listener_mode`].
    fn hover_listener_mode(mut self, mode: HoverListenerMode) -> Self
    where
        Self: Sized,
    {
        self.interactivity().hover_listener_mode(mode);
        self
    }

    /// Constructs a tooltip when the element is hovered or long-pressed.
    /// The fluent API equivalent to [`Interactivity::tooltip`].
    fn tooltip(mut self, build_tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self
    where
        Self: Sized,
    {
        self.interactivity().tooltip(build_tooltip);
        self
    }

    /// Constructs a tooltip when the element is hovered or long-pressed.
    /// The tooltip itself is also hoverable and won't disappear when the user moves the mouse into
    /// the tooltip. The fluent API equivalent to [`Interactivity::hoverable_tooltip`].
    fn hoverable_tooltip(
        mut self,
        build_tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self
    where
        Self: Sized,
    {
        self.interactivity().hoverable_tooltip(build_tooltip);
        self
    }

    /// Sets the delay before this element's tooltip is shown on hover.
    ///
    /// Touch long presses show the tooltip immediately once the gesture is recognized.
    /// The fluent API equivalent to [`Interactivity::tooltip_show_delay`].
    fn tooltip_show_delay(mut self, delay: Duration) -> Self
    where
        Self: Sized,
    {
        self.interactivity().tooltip_show_delay(delay);
        self
    }
}

pub(crate) type MouseDownListener =
    Box<dyn Fn(&MouseDownEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;
pub(crate) type MouseUpListener =
    Box<dyn Fn(&MouseUpEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;
pub(crate) type MousePressureListener =
    Box<dyn Fn(&MousePressureEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;
pub(crate) type MouseMoveListener =
    Box<dyn Fn(&MouseMoveEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;
pub(crate) type MouseExitListener =
    Box<dyn Fn(&MouseExitEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;

pub(crate) type FileDropExitListener =
    Box<dyn Fn(&FileDropEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;

pub(crate) type ScrollListener =
    Box<dyn Fn(&ScrollEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;

pub(crate) type PinchListener =
    Box<dyn Fn(&PinchEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;

pub(crate) type BackGestureListener =
    Box<dyn Fn(&BackGestureEvent, DispatchPhase, &Hitbox, &mut Window, &mut App) + 'static>;

pub(crate) type ClickListener = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Controls how [`StatefulInteractiveElement::on_hover`] responds to key presses while the mouse
/// is stationary.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HoverListenerMode {
    /// Use input-modality-aware hit testing. Keyboard input suppresses hover until the mouse moves
    /// again, unless pointer capture or an active mouse-down interaction keeps the listener hovered.
    #[default]
    InputModalityAware,
    /// Use hit testing even when the last input was from the keyboard. This changes only
    /// keyboard-modality filtering; all other [`StatefulInteractiveElement::on_hover`] behavior
    /// remains unchanged.
    InputModalityIndependent,
}

impl HoverListenerMode {
    pub(crate) fn is_hovered(self, hitbox: &Hitbox, window: &Window) -> bool {
        match self {
            Self::InputModalityAware => hitbox.is_hovered(window),
            Self::InputModalityIndependent => hitbox.id.is_hovered_ignoring_last_input(window),
        }
    }
}

pub(crate) struct DragListener {
    value: Arc<dyn Any>,
    render: Box<dyn Fn(&dyn Any, Point<Pixels>, &mut Window, &mut App) -> AnyView + 'static>,
    external_payload: Option<ExternalDragPayloadResolver>,
    external_payload_over_native_views: bool,
}

type ExternalDragPayloadResolver =
    Box<dyn Fn(&dyn Any, &mut Window, &mut App) -> Option<ExternalDragPayload> + 'static>;

type DropListener = Box<dyn Fn(&dyn Any, &mut Window, &mut App) + 'static>;

type CanDropPredicate = Box<dyn Fn(&dyn Any, &mut Window, &mut App) -> bool + 'static>;

pub(crate) struct TooltipBuilder {
    build: Rc<dyn Fn(&mut Window, &mut App) -> AnyView + 'static>,
    hoverable: bool,
}

pub(crate) type KeyDownListener =
    Box<dyn Fn(&KeyDownEvent, DispatchPhase, &mut Window, &mut App) + 'static>;

pub(crate) type KeyUpListener =
    Box<dyn Fn(&KeyUpEvent, DispatchPhase, &mut Window, &mut App) + 'static>;

pub(crate) type ModifiersChangedListener =
    Box<dyn Fn(&ModifiersChangedEvent, &mut Window, &mut App) + 'static>;

pub(crate) type ActionListener =
    Box<dyn Fn(&dyn Any, DispatchPhase, &mut Window, &mut App) + 'static>;

/// Construct a new [`Div`] element
#[track_caller]
#[inline(always)]
pub fn div() -> Div {
    Div {
        fast: FastDivStyle::default(),
        prepainted_children: PREPAINTED_NONE,
        extra: PooledDivExtra(None),
        children: DivChildren::Empty,
        #[cfg(any(feature = "inspector", debug_assertions))]
        source_location: Some(core::panic::Location::caller()),
    }
}

const PREPAINTED_NONE: u8 = 0;
const PREPAINTED_ALL: u8 = 1;
const PREPAINTED_CUSTOM: u8 = 2;
const PREPAINTED_SCROLL_CULL: u8 = 3;

pub(crate) enum InteractivityBox {
    Arena(crate::ArenaBox<Interactivity>),
    Heap(Box<Interactivity>),
}

thread_local! {
    #[allow(clippy::vec_box)]
    static DIV_STYLES: RefCell<Vec<Box<StyleRefinement>>> = const { RefCell::new(Vec::new()) };
    static DIV_CHILDREN_SMALL_POOL: RefCell<Vec<Vec<StackSafe<AnyElement>>>> =
        const { RefCell::new(Vec::new()) };
    static DIV_CHILDREN_LARGE_POOL: RefCell<Vec<Vec<StackSafe<AnyElement>>>> =
        const { RefCell::new(Vec::new()) };
    static DIV_CHILDREN_HUGE_POOL: RefCell<Vec<Vec<StackSafe<AnyElement>>>> =
        const { RefCell::new(Vec::new()) };
    static DIV_INLINE_SMALL_POOL: RefCell<Vec<Vec<InlineDivChild>>> =
        const { RefCell::new(Vec::new()) };
    static DIV_INLINE_LARGE_POOL: RefCell<Vec<Vec<InlineDivChild>>> =
        const { RefCell::new(Vec::new()) };
    static DIV_INLINE_HUGE_POOL: RefCell<Vec<Vec<InlineDivChild>>> =
        const { RefCell::new(Vec::new()) };
    #[allow(clippy::vec_box)]
    static DIV_EXTRA_POOL: RefCell<Vec<Box<DivExtra>>> =
        const { RefCell::new(Vec::new()) };
    static DIV_LAYOUT_IDS_POOL: RefCell<Vec<Vec<LayoutId>>> =
        const { RefCell::new(Vec::new()) };
}

#[inline]
fn take_div_style_tracked() -> Box<StyleRefinement> {
    DIV_STYLES
        .try_with(|styles| styles.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_else(|| Box::new(StyleRefinement::empty_tracked()))
}

#[inline]
fn take_div_style() -> Box<StyleRefinement> {
    let mut style = take_div_style_tracked();
    style.present = STYLE_MASK_ALL;
    style
}

#[inline]
fn take_children_vec(min_cap: usize) -> Vec<StackSafe<AnyElement>> {
    let mut vec = if min_cap > 4096 {
        DIV_CHILDREN_HUGE_POOL
            .try_with(|pool| pool.borrow_mut().pop())
            .ok()
            .flatten()
            .unwrap_or_default()
    } else if min_cap > 8 {
        DIV_CHILDREN_LARGE_POOL
            .try_with(|pool| pool.borrow_mut().pop())
            .ok()
            .flatten()
            .or_else(|| {
                DIV_CHILDREN_SMALL_POOL
                    .try_with(|pool| pool.borrow_mut().pop())
                    .ok()
                    .flatten()
            })
            .unwrap_or_default()
    } else {
        DIV_CHILDREN_SMALL_POOL
            .try_with(|pool| pool.borrow_mut().pop())
            .ok()
            .flatten()
            .or_else(|| {
                DIV_CHILDREN_LARGE_POOL
                    .try_with(|pool| pool.borrow_mut().pop())
                    .ok()
                    .flatten()
            })
            .unwrap_or_default()
    };
    if vec.capacity() < min_cap {
        vec.reserve(min_cap - vec.len());
    }
    vec
}

#[inline]
fn take_inline_divs_vec(min_cap: usize) -> Vec<InlineDivChild> {
    let mut vec = if min_cap > 4096 {
        DIV_INLINE_HUGE_POOL
            .try_with(|pool| pool.borrow_mut().pop())
            .ok()
            .flatten()
            .unwrap_or_default()
    } else if min_cap > 8 {
        DIV_INLINE_LARGE_POOL
            .try_with(|pool| pool.borrow_mut().pop())
            .ok()
            .flatten()
            .or_else(|| {
                DIV_INLINE_SMALL_POOL
                    .try_with(|pool| pool.borrow_mut().pop())
                    .ok()
                    .flatten()
            })
            .unwrap_or_default()
    } else {
        DIV_INLINE_SMALL_POOL
            .try_with(|pool| pool.borrow_mut().pop())
            .ok()
            .flatten()
            .or_else(|| {
                DIV_INLINE_LARGE_POOL
                    .try_with(|pool| pool.borrow_mut().pop())
                    .ok()
                    .flatten()
            })
            .unwrap_or_default()
    };
    if vec.capacity() < min_cap {
        vec.reserve(min_cap - vec.len());
    }
    vec
}

#[inline]
pub(crate) fn take_layout_ids_vec(min_cap: usize) -> Vec<LayoutId> {
    let mut vec = DIV_LAYOUT_IDS_POOL
        .try_with(|pool| pool.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_default();
    if vec.capacity() < min_cap {
        vec.reserve(min_cap - vec.len());
    }
    vec
}

#[inline]
fn take_div_extra() -> Box<DivExtra> {
    DIV_EXTRA_POOL
        .try_with(|pool| pool.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_else(|| Box::new(DivExtra::default()))
}

pub(crate) struct PooledChildren(pub(crate) Vec<StackSafe<AnyElement>>);

impl Drop for PooledChildren {
    fn drop(&mut self) {
        let mut vec = mem::take(&mut self.0);
        vec.clear();
        let cap = vec.capacity();
        if cap > 4096 && cap <= 32768 {
            let _ = DIV_CHILDREN_HUGE_POOL.try_with(|pool| {
                let mut pool = pool.borrow_mut();
                if pool.len() < 4 {
                    pool.push(vec);
                }
            });
        } else if cap > 0 && cap <= 4096 {
            if cap > 8 {
                let _ = DIV_CHILDREN_LARGE_POOL.try_with(|pool| {
                    let mut pool = pool.borrow_mut();
                    if pool.len() < 512 {
                        pool.push(vec);
                    }
                });
            } else {
                let _ = DIV_CHILDREN_SMALL_POOL.try_with(|pool| {
                    let mut pool = pool.borrow_mut();
                    if pool.len() < 2048 {
                        pool.push(vec);
                    }
                });
            }
        }
    }
}

pub(crate) struct PooledDivs(pub(crate) Vec<InlineDivChild>);

impl Drop for PooledDivs {
    fn drop(&mut self) {
        let mut vec = mem::take(&mut self.0);
        vec.clear();
        let cap = vec.capacity();
        if cap > 4096 && cap <= 32768 {
            let _ = DIV_INLINE_HUGE_POOL.try_with(|pool| {
                let mut pool = pool.borrow_mut();
                if pool.len() < 4 {
                    pool.push(vec);
                }
            });
        } else if cap > 0 && cap <= 4096 {
            if cap > 8 {
                let _ = DIV_INLINE_LARGE_POOL.try_with(|pool| {
                    let mut pool = pool.borrow_mut();
                    if pool.len() < 512 {
                        pool.push(vec);
                    }
                });
            } else {
                let _ = DIV_INLINE_SMALL_POOL.try_with(|pool| {
                    let mut pool = pool.borrow_mut();
                    if pool.len() < 2048 {
                        pool.push(vec);
                    }
                });
            }
        }
    }
}

pub(crate) struct PooledLayoutIds(pub(crate) Vec<LayoutId>);

impl Drop for PooledLayoutIds {
    fn drop(&mut self) {
        let mut vec = mem::take(&mut self.0);
        vec.clear();
        let cap = vec.capacity();
        if cap > 0 && cap <= 4096 {
            let _ = DIV_LAYOUT_IDS_POOL.try_with(|pool| {
                let mut pool = pool.borrow_mut();
                if pool.len() < 512 {
                    pool.push(vec);
                }
            });
        }
    }
}

pub(crate) const BORDER_TOP_1: u8 = 1 << 0;
pub(crate) const BORDER_RIGHT_1: u8 = 1 << 1;
pub(crate) const BORDER_BOTTOM_1: u8 = 1 << 2;
pub(crate) const BORDER_LEFT_1: u8 = 1 << 3;
pub(crate) const BORDER_ALL_1: u8 = BORDER_TOP_1 | BORDER_RIGHT_1 | BORDER_BOTTOM_1 | BORDER_LEFT_1;

#[derive(Default)]
pub(crate) struct DivExtra {
    pub(crate) element_id: Option<ElementId>,
    pub(crate) hover_bg: Option<crate::Hsla>,
    pub(crate) text_color: Option<crate::Hsla>,
    pub(crate) border_color: Option<crate::Hsla>,
    pub(crate) font_weight: Option<crate::FontWeight>,
    pub(crate) border_1_sides: u8,
    pub(crate) interactivity: Option<InteractivityBox>,
    cached_style: Option<crate::ArenaBox<Style>>,
    child_layout_ids: Option<PooledLayoutIds>,
    scroll_cull: Option<crate::fast::scroll_cull::ScrollCullBox>,
    pub(crate) rare: Option<Box<DivRare>>,
    inline_global_id: Option<GlobalElementId>,
    inline_hitbox: Option<Hitbox>,
    inline_node_id: Option<crate::DispatchNodeId>,
    #[cfg(any(feature = "inspector", debug_assertions))]
    inline_inspector_id: Option<InspectorElementId>,
}

pub(crate) struct PooledDivExtra(pub(crate) Option<Box<DivExtra>>);

#[inline]
fn recycle_div_extra(mut extra: Box<DivExtra>) {
    extra.hover_bg = None;
    extra.text_color = None;
    extra.border_color = None;
    extra.font_weight = None;
    extra.border_1_sides = 0;
    if extra.interactivity.is_some()
        || extra.element_id.is_some()
        || extra.cached_style.is_some()
        || extra.child_layout_ids.is_some()
        || extra.scroll_cull.is_some()
        || extra.rare.is_some()
        || extra.inline_global_id.is_some()
        || extra.inline_hitbox.is_some()
        || extra.inline_node_id.is_some()
    {
        extra.element_id = None;
        extra.interactivity = None;
        extra.cached_style = None;
        extra.child_layout_ids = None;
        extra.scroll_cull = None;
        extra.rare = None;
        extra.inline_global_id = None;
        extra.inline_hitbox = None;
        extra.inline_node_id = None;
    }
    #[cfg(any(feature = "inspector", debug_assertions))]
    {
        extra.inline_inspector_id = None;
    }
    let _ = DIV_EXTRA_POOL.try_with(|pool| {
        let mut pool = pool.borrow_mut();
        if pool.len() < 4096 {
            pool.push(extra);
        }
    });
}

impl Drop for PooledDivExtra {
    #[inline(always)]
    fn drop(&mut self) {
        if let Some(extra) = self.0.take() {
            recycle_div_extra(extra);
        }
    }
}

pub(crate) struct TextLeaf {
    pub(crate) text: SharedString,
    layout_id: LayoutId,
    layout: crate::elements::text::TextLeafLayout,
}

impl TextLeaf {
    #[inline(always)]
    fn new(text: SharedString) -> Self {
        Self {
            text,
            layout_id: LayoutId::from(taffy::NodeId::new(0)),
            layout: crate::elements::text::TextLeafLayout::NONE,
        }
    }
}

pub(crate) struct InlineDivChild {
    pub(crate) div: Div,
    layout_id: LayoutId,
    fast_layout_key: u64,
    bounds: Bounds<Pixels>,
}

impl InlineDivChild {
    #[inline(always)]
    fn new(div: Div) -> Self {
        Self {
            div,
            layout_id: LayoutId::from(taffy::NodeId::new(0)),
            fast_layout_key: 0,
            bounds: Bounds::default(),
        }
    }
}

#[inline(always)]
fn wrap_child(element: AnyElement) -> StackSafe<AnyElement> {
    #[cfg(feature = "stacker")]
    {
        StackSafe::new(element)
    }
    #[cfg(not(feature = "stacker"))]
    {
        element
    }
}

pub(crate) enum DivChildren {
    Empty,
    Text(TextLeaf),
    One(StackSafe<AnyElement>),
    Many(PooledChildren),
    Divs(PooledDivs),
}

impl DivChildren {
    #[inline(always)]
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::Text(_) | Self::One(_) => 1,
            Self::Many(children) => children.0.len(),
            Self::Divs(divs) => divs.0.len(),
        }
    }

    #[cold]
    #[inline(never)]
    fn convert_to_many(&mut self, extra_cap: usize) -> &mut Vec<StackSafe<AnyElement>> {
        match mem::replace(self, Self::Empty) {
            Self::Empty => {
                let vec = take_children_vec(extra_cap);
                *self = Self::Many(PooledChildren(vec));
            }
            Self::Text(leaf) => {
                let mut vec = take_children_vec(extra_cap.saturating_add(1));
                vec.push(wrap_child(crate::IntoElement::into_any_element(leaf.text)));
                *self = Self::Many(PooledChildren(vec));
            }
            Self::One(first) => {
                let mut vec = take_children_vec(extra_cap.saturating_add(1));
                vec.push(first);
                *self = Self::Many(PooledChildren(vec));
            }
            Self::Divs(mut divs) => {
                let mut vec = take_children_vec(divs.0.len().saturating_add(extra_cap));
                for child in divs.0.drain(..) {
                    vec.push(wrap_child(crate::IntoElement::into_any_element(child.div)));
                }
                *self = Self::Many(PooledChildren(vec));
            }
            Self::Many(mut pooled) => {
                pooled.0.reserve(extra_cap);
                *self = Self::Many(pooled);
            }
        }
        match self {
            Self::Many(pooled) => &mut pooled.0,
            _ => unreachable!(),
        }
    }

    #[inline]
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        let mut iter = elements.into_iter();
        let (lower, _) = iter.size_hint();
        match self {
            Self::Empty => {
                if lower <= 1 {
                    let Some(first) = iter.next() else {
                        return;
                    };
                    let Some(second) = iter.next() else {
                        *self = Self::One(wrap_child(first));
                        return;
                    };
                    let mut vec = take_children_vec(lower.max(2));
                    vec.push(wrap_child(first));
                    vec.push(wrap_child(second));
                    vec.extend(iter.map(wrap_child));
                    *self = Self::Many(PooledChildren(vec));
                } else {
                    let mut vec = take_children_vec(lower);
                    vec.extend(iter.map(wrap_child));
                    match vec.len() {
                        0 => drop(PooledChildren(vec)),
                        1 => {
                            let only = vec.pop().unwrap();
                            drop(PooledChildren(vec));
                            *self = Self::One(only);
                        }
                        _ => *self = Self::Many(PooledChildren(vec)),
                    }
                }
            }
            Self::One(_) => {
                let Some(second) = iter.next() else {
                    return;
                };
                let Self::One(first) = mem::replace(self, Self::Empty) else {
                    unreachable!()
                };
                let mut vec = take_children_vec(lower.saturating_add(2));
                vec.push(first);
                vec.push(wrap_child(second));
                vec.extend(iter.map(wrap_child));
                *self = Self::Many(PooledChildren(vec));
            }
            Self::Many(pooled) => {
                pooled.0.reserve(lower);
                pooled.0.extend(iter.map(wrap_child));
            }
            Self::Text(_) | Self::Divs(_) => {
                let Some(first) = iter.next() else {
                    return;
                };
                let vec = self.convert_to_many(lower.saturating_add(1));
                vec.push(wrap_child(first));
                vec.extend(iter.map(wrap_child));
            }
        }
    }
}

pub(crate) struct DivRare {
    prepaint_listener: Option<Box<dyn Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static>>,
    image_cache: Option<Box<dyn ImageCacheProvider>>,
    prepaint_order_fn: Option<Box<dyn Fn(&mut Window, &mut App) -> SmallVec<[usize; 8]>>>,
    prepainted_flags: Option<Box<[bool]>>,
}

struct FrameInteractivity(Option<Interactivity>);

impl Drop for FrameInteractivity {
    fn drop(&mut self) {
        let Some(interactivity) = self.0.take() else {
            return;
        };
        let _ = DIV_STYLES.try_with(|styles| {
            for mut style in
                std::iter::once(interactivity.base_style).chain(interactivity.hover_style)
            {
                style.clear_fast();
                let mut styles = styles.borrow_mut();
                if styles.len() < 4096 {
                    styles.push(style);
                }
            }
        });
    }
}

impl InteractivityBox {
    #[inline]
    fn new_tracked() -> Self {
        if crate::window::draw_in_progress() {
            Self::Arena(crate::window::with_element_arena(|arena| {
                arena
                    .alloc(|| FrameInteractivity(Some(Interactivity::default_tracked())))
                    .map(|frame| frame.0.as_mut().unwrap())
            }))
        } else {
            Self::Heap(Box::new(Interactivity::default_tracked()))
        }
    }
}

impl std::ops::Deref for InteractivityBox {
    type Target = Interactivity;

    #[inline]
    fn deref(&self) -> &Interactivity {
        match self {
            Self::Arena(interactivity) => interactivity,
            Self::Heap(interactivity) => interactivity,
        }
    }
}

impl std::ops::DerefMut for InteractivityBox {
    #[inline]
    fn deref_mut(&mut self) -> &mut Interactivity {
        match self {
            Self::Arena(interactivity) => interactivity,
            Self::Heap(interactivity) => interactivity,
        }
    }
}

/// A [`Div`] element, the all-in-one element for building complex UIs in GPUI
pub struct Div {
    pub(crate) fast: FastDivStyle,
    prepainted_children: u8,
    pub(crate) extra: PooledDivExtra,
    pub(crate) children: DivChildren,
    #[cfg(any(feature = "inspector", debug_assertions))]
    source_location: Option<&'static core::panic::Location<'static>>,
}

impl Div {
    #[inline(always)]
    fn ensure_extra(&mut self) -> &mut DivExtra {
        self.extra.0.get_or_insert_with(take_div_extra)
    }

    #[inline(always)]
    fn interactivity_mut(&mut self) -> Option<&mut Interactivity> {
        self.extra.0.as_mut()?.interactivity.as_deref_mut()
    }

    #[inline(always)]
    fn interactivity_ref(&self) -> Option<&Interactivity> {
        self.extra.0.as_ref()?.interactivity.as_deref()
    }

    #[inline(always)]
    fn is_plain_fast(&self, inspector_id: Option<&InspectorElementId>) -> bool {
        if inspector_id.is_some() {
            return false;
        }
        match self.extra.0.as_deref() {
            None => true,
            Some(extra) => {
                extra.interactivity.is_none()
                    && extra.rare.is_none()
                    && extra.text_color.is_none()
                    && extra.border_color.is_none()
                    && extra.font_weight.is_none()
                    && extra.border_1_sides == 0
            }
        }
    }

    #[inline]
    fn ensure_interactivity_tracked(&mut self) -> &mut Interactivity {
        #[cfg(any(feature = "inspector", debug_assertions))]
        let source_location = self.source_location;
        let fast = self.fast;
        let extra = self.extra.0.get_or_insert_with(take_div_extra);
        if extra.interactivity.is_none() {
            let mut boxed = InteractivityBox::new_tracked();
            boxed.element_id = extra.element_id.take();
            #[cfg(any(feature = "inspector", debug_assertions))]
            {
                boxed.source_location = source_location;
            }
            fast.flush_to_refinement(&mut boxed.base_style);
            if let Some(text_color) = extra.text_color.take() {
                boxed.base_style.present |= STYLE_BIT_TEXT;
                boxed.base_style.text.color = Some(text_color);
            }
            if let Some(font_weight) = extra.font_weight.take() {
                boxed.base_style.present |= STYLE_BIT_TEXT;
                boxed.base_style.text.font_weight = Some(font_weight);
            }
            if let Some(border_color) = extra.border_color.take() {
                boxed.base_style.present |= STYLE_BIT_BORDER;
                boxed.base_style.border_color = Some(border_color);
            }
            let border_1_sides = mem::take(&mut extra.border_1_sides);
            if border_1_sides != 0 {
                boxed.base_style.present |= STYLE_BIT_BORDER;
                let one: AbsoluteLength = px(1.).into();
                if border_1_sides & BORDER_TOP_1 != 0 {
                    boxed.base_style.border_widths.top = Some(one);
                }
                if border_1_sides & BORDER_RIGHT_1 != 0 {
                    boxed.base_style.border_widths.right = Some(one);
                }
                if border_1_sides & BORDER_BOTTOM_1 != 0 {
                    boxed.base_style.border_widths.bottom = Some(one);
                }
                if border_1_sides & BORDER_LEFT_1 != 0 {
                    boxed.base_style.border_widths.left = Some(one);
                }
            }
            if let Some(hover_bg) = extra.hover_bg.take() {
                let mut hover = take_div_style_tracked();
                hover.present = STYLE_BIT_BACKGROUND;
                hover.background = Some(Fill::Color(hover_bg.into()));
                boxed.hover_style = Some(hover);
            }
            self.fast.layout.bits = 0;
            extra.interactivity = Some(boxed);
        }
        extra.interactivity.as_mut().unwrap()
    }

    #[inline]
    fn ensure_interactivity_untracked(&mut self) -> &mut Interactivity {
        let interactivity = self.ensure_interactivity_tracked();
        interactivity.base_style.present = STYLE_MASK_ALL;
        interactivity
    }

    #[inline]
    fn ensure_rare(&mut self) -> &mut DivRare {
        self.ensure_extra().rare.get_or_insert_with(|| {
            Box::new(DivRare {
                prepaint_listener: None,
                image_cache: None,
                prepaint_order_fn: None,
                prepainted_flags: None,
            })
        })
    }

    /// Add a listener to be called when the children of this `Div` are prepainted.
    /// This allows you to store the [`Bounds`] of the children for later use.
    pub fn on_children_prepainted(
        mut self,
        listener: impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.ensure_rare().prepaint_listener = Some(Box::new(listener));
        self
    }

    /// Add an image cache at the location of this div in the element tree.
    pub fn image_cache(mut self, cache: impl ImageCacheProvider) -> Self {
        self.ensure_rare().image_cache = Some(Box::new(cache));
        self
    }

    /// Specify a function that determines the order in which children are prepainted.
    ///
    /// The function is called at prepaint time and should return a vector of child indices
    /// in the desired prepaint order. Each index should appear exactly once.
    ///
    /// This is useful when the prepaint of one child affects state that another child reads.
    /// For example, in split editor views, the editor with an autoscroll request should
    /// be prepainted first so its scroll position update is visible to the other editor.
    pub fn with_dynamic_prepaint_order(
        mut self,
        order_fn: impl Fn(&mut Window, &mut App) -> SmallVec<[usize; 8]> + 'static,
    ) -> Self {
        self.ensure_rare().prepaint_order_fn = Some(Box::new(order_fn));
        self
    }

    #[inline]
    fn fast_font_size(&self) -> Option<AbsoluteLength> {
        if self.fast.layout.bits & FAST_BIT_TEXT_SIZE != 0 {
            Some(self.fast.text_size_len().to_absolute())
        } else {
            None
        }
    }

    #[inline]
    fn fast_overflow_mask(&self, bounds: Bounds<Pixels>) -> Option<ContentMask<Pixels>> {
        if self.fast.layout.overflow_x == Overflow::Visible
            && self.fast.layout.overflow_y == Overflow::Visible
        {
            None
        } else {
            Some(ContentMask { bounds })
        }
    }

    #[inline(always)]
    fn push_inline_div(&mut self, div: Div) {
        match &mut self.children {
            DivChildren::Empty => {
                let mut vec = take_inline_divs_vec(1);
                vec.push(InlineDivChild::new(div));
                self.children = DivChildren::Divs(PooledDivs(vec));
            }
            DivChildren::Divs(divs) => divs.0.push(InlineDivChild::new(div)),
            _ => {
                let vec = self.children.convert_to_many(1);
                vec.push(wrap_child(crate::IntoElement::into_any_element(div)));
            }
        }
    }

    #[inline(always)]
    fn push_typed_child<E: crate::IntoElement>(&mut self, child: E) {
        if matches!(self.children, DivChildren::Empty) {
            if TypeId::of::<E::Element>() == TypeId::of::<SharedString>() {
                let mut opt = Some(child.into_element());
                let text = (&mut opt as &mut dyn Any)
                    .downcast_mut::<Option<SharedString>>()
                    .unwrap()
                    .take()
                    .unwrap();
                self.children = DivChildren::Text(TextLeaf::new(text));
                return;
            }
            if TypeId::of::<E::Element>() == TypeId::of::<&'static str>() {
                let mut opt = Some(child.into_element());
                let text = (&mut opt as &mut dyn Any)
                    .downcast_mut::<Option<&'static str>>()
                    .unwrap()
                    .take()
                    .unwrap();
                self.children = DivChildren::Text(TextLeaf::new(SharedString::new_static(text)));
                return;
            }
        }
        if matches!(self.children, DivChildren::Empty | DivChildren::Divs(_)) {
            if TypeId::of::<E::Element>() == TypeId::of::<Div>() {
                let mut opt = Some(child.into_element());
                let div = (&mut opt as &mut dyn Any)
                    .downcast_mut::<Option<Div>>()
                    .unwrap()
                    .take()
                    .unwrap();
                self.push_inline_div(div);
                return;
            }
            if TypeId::of::<E::Element>() == TypeId::of::<Stateful<Div>>() {
                let mut opt = Some(child.into_element());
                let div = (&mut opt as &mut dyn Any)
                    .downcast_mut::<Option<Stateful<Div>>>()
                    .unwrap()
                    .take()
                    .unwrap()
                    .element;
                self.push_inline_div(div);
                return;
            }
        }
        let elem = wrap_child(child.into_any_element());
        match &mut self.children {
            DivChildren::Empty => self.children = DivChildren::One(elem),
            DivChildren::One(_) => {
                let DivChildren::One(first) = mem::replace(&mut self.children, DivChildren::Empty)
                else {
                    unreachable!()
                };
                let mut vec = take_children_vec(2);
                vec.push(first);
                vec.push(elem);
                self.children = DivChildren::Many(PooledChildren(vec));
            }
            DivChildren::Many(pooled) => pooled.0.push(elem),
            DivChildren::Text(_) | DivChildren::Divs(_) => {
                self.children.convert_to_many(1).push(elem);
            }
        }
    }

    #[inline(always)]
    fn extend_typed<E: crate::IntoElement>(&mut self, children: impl IntoIterator<Item = E>) {
        if TypeId::of::<E::Element>() == TypeId::of::<Div>()
            && matches!(self.children, DivChildren::Empty | DivChildren::Divs(_))
        {
            let mut iter = children.into_iter();
            let (lower, _) = iter.size_hint();
            if matches!(self.children, DivChildren::Empty) {
                let Some(first) = iter.next() else {
                    return;
                };
                let mut vec = take_inline_divs_vec(lower.max(1));
                let mut opt = Some(first.into_element());
                let div = (&mut opt as &mut dyn Any)
                    .downcast_mut::<Option<Div>>()
                    .unwrap()
                    .take()
                    .unwrap();
                vec.push(InlineDivChild::new(div));
                vec.extend(iter.map(|item| {
                    let mut opt = Some(item.into_element());
                    let div = (&mut opt as &mut dyn Any)
                        .downcast_mut::<Option<Div>>()
                        .unwrap()
                        .take()
                        .unwrap();
                    InlineDivChild::new(div)
                }));
                self.children = DivChildren::Divs(PooledDivs(vec));
            } else if let DivChildren::Divs(divs) = &mut self.children {
                divs.0.reserve(lower);
                divs.0.extend(iter.map(|item| {
                    let mut opt = Some(item.into_element());
                    let div = (&mut opt as &mut dyn Any)
                        .downcast_mut::<Option<Div>>()
                        .unwrap()
                        .take()
                        .unwrap();
                    InlineDivChild::new(div)
                }));
            }
            return;
        }
        if TypeId::of::<E::Element>() == TypeId::of::<Stateful<Div>>()
            && matches!(self.children, DivChildren::Empty | DivChildren::Divs(_))
        {
            let mut iter = children.into_iter();
            let (lower, _) = iter.size_hint();
            if matches!(self.children, DivChildren::Empty) {
                let Some(first) = iter.next() else {
                    return;
                };
                let mut vec = take_inline_divs_vec(lower.max(1));
                let mut opt = Some(first.into_element());
                let div = (&mut opt as &mut dyn Any)
                    .downcast_mut::<Option<Stateful<Div>>>()
                    .unwrap()
                    .take()
                    .unwrap()
                    .element;
                vec.push(InlineDivChild::new(div));
                for item in iter {
                    let mut opt = Some(item.into_element());
                    let div = (&mut opt as &mut dyn Any)
                        .downcast_mut::<Option<Stateful<Div>>>()
                        .unwrap()
                        .take()
                        .unwrap()
                        .element;
                    vec.push(InlineDivChild::new(div));
                }
                self.children = DivChildren::Divs(PooledDivs(vec));
            } else if let DivChildren::Divs(divs) = &mut self.children {
                divs.0.reserve(lower);
                for item in iter {
                    let mut opt = Some(item.into_element());
                    let div = (&mut opt as &mut dyn Any)
                        .downcast_mut::<Option<Stateful<Div>>>()
                        .unwrap()
                        .take()
                        .unwrap()
                        .element;
                    divs.0.push(InlineDivChild::new(div));
                }
            }
            return;
        }
        self.children
            .extend(children.into_iter().map(|child| child.into_any_element()));
    }

    #[inline(always)]
    fn request_text_leaf_layout(
        leaf: &mut TextLeaf,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId {
        let _key = crate::fast::layout_key::push_layout_key(window, None);
        let (layout_id, text_layout) =
            crate::elements::text::layout_text_leaf(&leaf.text, window, cx);
        crate::fast::layout_key::pop_layout_key(window);
        leaf.layout_id = layout_id;
        leaf.layout = text_layout;
        layout_id
    }

    #[inline(always)]
    fn prepaint_text_leaf(leaf: &mut TextLeaf, window: &mut Window, cx: &mut App) {
        let bounds = window.layout_bounds(leaf.layout_id);
        if window.is_inspector_picking(cx) {
            let _node_id = window.next_frame.dispatch_tree.push_node();
            let _hitbox_owner = window.hitbox_owners.push(None);
            crate::elements::text::prepaint_text_leaf(
                &leaf.text,
                bounds,
                &mut leaf.layout,
                window,
                cx,
            );
            drop(_hitbox_owner);
            window.next_frame.dispatch_tree.pop_node();
        } else {
            crate::elements::text::prepaint_text_leaf(
                &leaf.text,
                bounds,
                &mut leaf.layout,
                window,
                cx,
            );
        }
    }

    #[inline(always)]
    fn paint_text_leaf(leaf: &mut TextLeaf, window: &mut Window, cx: &mut App) {
        crate::elements::text::paint_text_leaf(&leaf.text, &mut leaf.layout, window, cx);
    }

    #[cfg_attr(feature = "stacker", stacksafe::stacksafe)]
    #[inline]
    fn request_inline_div_layout(
        child: &mut InlineDivChild,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId {
        #[cfg(any(feature = "inspector", debug_assertions))]
        let inspector_enabled = window.inspector_enabled();
        #[cfg(not(any(feature = "inspector", debug_assertions)))]
        let inspector_enabled = false;

        if child.div.extra.0.is_none() && !inspector_enabled {
            let fast_layout_key = crate::fast::layout_key::push_layout_key(window, None);
            let layout_id = child.div.request_layout_plain_no_id(window, cx);
            crate::fast::layout_key::pop_layout_key(window);
            child.layout_id = layout_id;
            child.fast_layout_key = fast_layout_key;
            return layout_id;
        }
        Self::request_inline_div_layout_general(child, window, cx)
    }

    #[inline]
    fn request_inline_div_layout_general(
        child: &mut InlineDivChild,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId {
        let element_id = Element::id(&child.div);
        let fast_layout_key = crate::fast::layout_key::push_layout_key(window, element_id.as_ref());
        let global_id =
            element_id.map(|element_id| crate::element::prepare_element_id(element_id, window));

        #[cfg(any(feature = "inspector", debug_assertions))]
        let inspector_id = if window.inspector_enabled() {
            child
                .div
                .source_location()
                .map(|source| crate::element::prepare_inspector_id(source, window))
        } else {
            None
        };
        #[cfg(not(any(feature = "inspector", debug_assertions)))]
        let inspector_id: Option<InspectorElementId> = None;

        let (layout_id, _) =
            child
                .div
                .request_layout(global_id.as_ref(), inspector_id.as_ref(), window, cx);

        if global_id.is_some() {
            window.element_id_stack.pop();
        }
        crate::fast::layout_key::pop_layout_key(window);

        child.layout_id = layout_id;
        child.fast_layout_key = fast_layout_key;
        if global_id.is_some() || inspector_id.is_some() {
            let extra = child.div.ensure_extra();
            extra.inline_global_id = global_id;
            #[cfg(any(feature = "inspector", debug_assertions))]
            {
                extra.inline_inspector_id = inspector_id;
            }
        }
        layout_id
    }

    #[cfg_attr(feature = "stacker", stacksafe::stacksafe)]
    #[inline]
    fn prepaint_inline_div(child: &mut InlineDivChild, window: &mut Window, cx: &mut App) {
        let bounds = window.layout_bounds(child.layout_id);
        child.bounds = bounds;
        let parent_layout_id = window.replace_prepaint_layout_id(Some(child.layout_id));
        if child.div.extra.0.is_none() && !window.is_inspector_picking(cx) {
            if matches!(
                child.div.children,
                DivChildren::Empty | DivChildren::Text(_)
            ) {
                child.div.prepaint_plain_no_extra(bounds, window, cx);
            } else {
                let scope =
                    crate::fast::layout_key::enter_prepaint_scope(window, child.fast_layout_key);
                child.div.prepaint_plain_no_extra(bounds, window, cx);
                crate::fast::layout_key::exit_prepaint_scope(window, scope);
            }
        } else {
            Self::prepaint_inline_div_general(child, bounds, window, cx);
        }
        window.replace_prepaint_layout_id(parent_layout_id);
    }

    fn prepaint_inline_div_general(
        child: &mut InlineDivChild,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let global_id = child
            .div
            .extra
            .0
            .as_mut()
            .and_then(|e| e.inline_global_id.take());
        #[cfg(any(feature = "inspector", debug_assertions))]
        let inspector_id = child
            .div
            .extra
            .0
            .as_mut()
            .and_then(|e| e.inline_inspector_id.take());
        #[cfg(not(any(feature = "inspector", debug_assertions)))]
        let inspector_id: Option<InspectorElementId> = None;

        if let Some(global_id) = global_id.as_ref() {
            let element_id = global_id.ids.last().unwrap().clone();
            window.element_id_stack.push(element_id);
            debug_assert_eq!(&**global_id, &*window.element_id_stack);
        }

        let mut pushed_a11y_node = false;
        if window.a11y.is_active()
            && let Some(global_id) = global_id.as_ref()
        {
            if let Some(role) = child.div.a11y_role() {
                let node_id = global_id.accesskit_node_id();
                let mut node = accesskit::Node::new(role);
                let scale = window.scale_factor();
                node.set_bounds(crate::element::a11y_device_rect(bounds, scale));
                child.div.write_a11y_info(&mut node);
                window.a11y.node_bounds.insert(node_id, bounds);
                pushed_a11y_node = window.a11y.nodes.push(node_id, node);
                #[cfg(debug_assertions)]
                if pushed_a11y_node {
                    let view = window
                        .a11y
                        .view_type_names
                        .get(&window.current_view())
                        .copied();
                    let source_location = child.div.source_location();
                    window.a11y.nodes.record_node_info(
                        node_id,
                        crate::window::a11y::debug::NodeDebugInfo {
                            synthetic: false,
                            view,
                            element_id: global_id.last().map(|id| format!("{id:?}")),
                            source_location,
                        },
                    );
                }
            } else if child.div.a11y_clickable() {
                #[cfg(any(test, feature = "test-support"))]
                window.a11y.note_unspoken_clickable(format!(
                    "{:?} at {}",
                    global_id.last(),
                    child
                        .div
                        .source_location()
                        .map(|location| location.to_string())
                        .unwrap_or_default()
                ));
            }
        }

        let push_dispatch = child.div.needs_dispatch_node() || window.is_inspector_picking(cx);
        let (node_id, mut hitbox) = if push_dispatch {
            let node_id = window.next_frame.dispatch_tree.push_node();
            let hitbox_owner = window.hitbox_owners.push(None);
            let scope =
                crate::fast::layout_key::enter_prepaint_scope(window, child.fast_layout_key);
            let hitbox = child.div.prepaint(
                global_id.as_ref(),
                inspector_id.as_ref(),
                bounds,
                &mut DivFrameState,
                window,
                cx,
            );
            crate::fast::layout_key::exit_prepaint_scope(window, scope);
            drop(hitbox_owner);
            window.next_frame.dispatch_tree.pop_node();
            (Some(node_id), hitbox)
        } else {
            let scope =
                crate::fast::layout_key::enter_prepaint_scope(window, child.fast_layout_key);
            let hitbox = child.div.prepaint(
                global_id.as_ref(),
                inspector_id.as_ref(),
                bounds,
                &mut DivFrameState,
                window,
                cx,
            );
            crate::fast::layout_key::exit_prepaint_scope(window, scope);
            (None, hitbox)
        };

        if pushed_a11y_node {
            if let Some(global_id) = global_id.as_ref() {
                #[cfg(debug_assertions)]
                let creator = crate::window::a11y::debug::NodeCreator {
                    view: window
                        .a11y
                        .view_type_names
                        .get(&window.current_view())
                        .copied(),
                    element_id: global_id.last().map(|id| format!("{id:?}")),
                    source_location: child.div.source_location(),
                };
                let mut builder = crate::A11ySubtreeBuilder::new(
                    global_id.accesskit_node_id(),
                    &mut window.a11y.nodes,
                );
                #[cfg(debug_assertions)]
                {
                    builder = builder.with_creator(creator);
                }
                child.div.a11y_synthetic_children(&mut hitbox, &mut builder);
                crate::fast::a11y::finish_synthetic_children(builder);
            }
            window.a11y.nodes.pop();
        }

        if global_id.is_some() {
            window.element_id_stack.pop();
        }

        if global_id.is_some() || inspector_id.is_some() || node_id.is_some() || hitbox.is_some() {
            let extra = child.div.ensure_extra();
            extra.inline_global_id = global_id;
            extra.inline_node_id = node_id;
            extra.inline_hitbox = hitbox;
            #[cfg(any(feature = "inspector", debug_assertions))]
            {
                extra.inline_inspector_id = inspector_id;
            }
        }
    }

    #[cfg_attr(feature = "stacker", stacksafe::stacksafe)]
    #[inline]
    fn paint_inline_div(child: &mut InlineDivChild, window: &mut Window, cx: &mut App) {
        if child.div.extra.0.is_none() {
            child.div.paint_plain_no_extra(child.bounds, window, cx);
            return;
        }
        Self::paint_inline_div_general(child, window, cx);
    }

    fn paint_inline_div_general(child: &mut InlineDivChild, window: &mut Window, cx: &mut App) {
        let extra = child.div.extra.0.as_mut().unwrap();
        let global_id = extra.inline_global_id.take();
        let node_id = extra.inline_node_id.take();
        let mut hitbox = extra.inline_hitbox.take();
        #[cfg(any(feature = "inspector", debug_assertions))]
        let inspector_id = extra.inline_inspector_id.take();
        #[cfg(not(any(feature = "inspector", debug_assertions)))]
        let inspector_id: Option<InspectorElementId> = None;

        if let Some(global_id) = global_id.as_ref() {
            let element_id = global_id.ids.last().unwrap().clone();
            window.element_id_stack.push(element_id);
            debug_assert_eq!(&**global_id, &*window.element_id_stack);
        }
        if let Some(node_id) = node_id {
            window.next_frame.dispatch_tree.set_active_node(node_id);
        }
        child.div.paint(
            global_id.as_ref(),
            inspector_id.as_ref(),
            child.bounds,
            &mut DivFrameState,
            &mut hitbox,
            window,
            cx,
        );
        if global_id.is_some() {
            window.element_id_stack.pop();
        }
    }

    #[inline]
    fn request_layout_plain_no_id(&mut self, window: &mut Window, cx: &mut App) -> LayoutId {
        let layout = self.fast.layout;
        if layout.bits & FAST_BIT_TEXT_SIZE != 0 {
            let font_size = self.fast_font_size();
            window.with_fast_font_size(font_size, |window| {
                Self::request_children_fast(&mut self.children, &layout, window, cx)
            })
        } else {
            Self::request_children_fast(&mut self.children, &layout, window, cx)
        }
    }

    #[inline]
    fn prepaint_plain_no_extra(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.fast.layout.display == Display::None {
            self.prepainted_children = PREPAINTED_NONE;
            return;
        }
        let bits = self.fast.layout.bits;
        if bits & (FAST_BIT_TEXT_SIZE | FAST_BIT_OVERFLOW_X | FAST_BIT_OVERFLOW_Y) == 0 {
            self.prepaint_children_plain(window, cx);
            return;
        }
        let font_size = self.fast_font_size();
        let mask = self.fast_overflow_mask(bounds);
        window.with_fast_font_size(font_size, |window| {
            window.with_content_mask(mask, |window| {
                self.prepaint_children_plain(window, cx);
            });
        });
    }

    #[inline]
    fn paint_plain_no_extra(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        if self.fast.layout.display == Display::None {
            return;
        }
        #[cfg(debug_assertions)]
        if cx.has_global::<crate::DebugBelow>() {
            window.paint_quad(crate::outline(bounds, crate::red(), BorderStyle::default()));
        }
        let bits = self.fast.layout.bits;
        let has_rounded_clip = bits & FAST_BIT_CORNER_RADIUS != 0
            && self.fast.layout.overflow_x != Overflow::Visible
            && self.fast.layout.overflow_y != Overflow::Visible;
        if has_rounded_clip {
            let style = self.fast.to_style();
            let font_size = self.fast_font_size();
            let mask = self.fast_overflow_mask(bounds);
            style.paint(bounds, window, cx, |window, cx| {
                window.with_fast_font_size(font_size, |window| {
                    window.with_content_mask(mask, |window| {
                        self.paint_children_plain(window, cx);
                    });
                });
            });
            return;
        }
        if bits & FAST_BIT_BG != 0 && !self.fast.bg.is_transparent() {
            let corner_radii = if bits & FAST_BIT_CORNER_RADIUS != 0 {
                let rem_size = window.current_rem_size();
                let r = self.fast.corner_radius_len().to_pixels(rem_size);
                if r.0 > 0. {
                    Corners::all(r).clamp_radii_for_quad_size(bounds.size)
                } else {
                    Corners::default()
                }
            } else {
                Corners::default()
            };
            let bg = self.fast.bg;
            let mut border_color = bg;
            border_color.a = 0.;
            window.paint_quad(quad(
                bounds,
                corner_radii,
                bg,
                Edges::default(),
                border_color,
                BorderStyle::Solid,
            ));
        }
        if bits & (FAST_BIT_TEXT_SIZE | FAST_BIT_OVERFLOW_X | FAST_BIT_OVERFLOW_Y) == 0 {
            self.paint_children_plain(window, cx);
        } else {
            let font_size = self.fast_font_size();
            let mask = self.fast_overflow_mask(bounds);
            window.with_fast_font_size(font_size, |window| {
                window.with_content_mask(mask, |window| {
                    self.paint_children_plain(window, cx);
                });
            });
        }
    }

    #[inline]
    fn request_children_fast(
        children: &mut DivChildren,
        layout: &crate::style::FastLayoutData,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId {
        match children {
            DivChildren::Empty => crate::fast::layout::request_fast_layout(window, layout, &[]),
            DivChildren::Text(leaf) => {
                let id = Self::request_text_leaf_layout(leaf, window, cx);
                crate::fast::layout::request_fast_layout(window, layout, &[id])
            }
            DivChildren::One(child) => {
                let id = child.request_layout(window, cx);
                crate::fast::layout::request_fast_layout(window, layout, &[id])
            }
            DivChildren::Many(children) => {
                let len = children.0.len();
                if len <= 32 {
                    let mut ids = SmallVec::<[LayoutId; 32]>::new();
                    for child in &mut children.0 {
                        ids.push(child.request_layout(window, cx));
                    }
                    crate::fast::layout::request_fast_layout(window, layout, &ids)
                } else {
                    let mut ids = PooledLayoutIds(take_layout_ids_vec(len));
                    for child in &mut children.0 {
                        ids.0.push(child.request_layout(window, cx));
                    }
                    crate::fast::layout::request_fast_layout(window, layout, &ids.0)
                }
            }
            DivChildren::Divs(divs) => {
                let len = divs.0.len();
                if len == 1 {
                    let id = Self::request_inline_div_layout(&mut divs.0[0], window, cx);
                    crate::fast::layout::request_fast_layout(window, layout, &[id])
                } else if len <= 32 {
                    let mut ids = SmallVec::<[LayoutId; 32]>::new();
                    for child in &mut divs.0 {
                        ids.push(Self::request_inline_div_layout(child, window, cx));
                    }
                    crate::fast::layout::request_fast_layout(window, layout, &ids)
                } else {
                    let mut ids = PooledLayoutIds(take_layout_ids_vec(len));
                    for child in &mut divs.0 {
                        ids.0
                            .push(Self::request_inline_div_layout(child, window, cx));
                    }
                    crate::fast::layout::request_fast_layout(window, layout, &ids.0)
                }
            }
        }
    }

    #[inline]
    fn request_children_with_style(
        children: &mut DivChildren,
        style: &Style,
        keep_ids: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Option<PooledLayoutIds>) {
        let len = children.len();
        if len == 0 {
            return (
                crate::fast::layout::request_layout(window, style, &[]),
                None,
            );
        }
        if !keep_ids {
            let layout_id = match children {
                DivChildren::Empty => unreachable!(),
                DivChildren::Text(leaf) => {
                    let id = Self::request_text_leaf_layout(leaf, window, cx);
                    crate::fast::layout::request_layout(window, style, &[id])
                }
                DivChildren::One(child) => {
                    let id = child.request_layout(window, cx);
                    crate::fast::layout::request_layout(window, style, &[id])
                }
                DivChildren::Many(children) => {
                    if len <= 32 {
                        let mut ids = SmallVec::<[LayoutId; 32]>::new();
                        for child in &mut children.0 {
                            ids.push(child.request_layout(window, cx));
                        }
                        crate::fast::layout::request_layout(window, style, &ids)
                    } else {
                        let mut ids = PooledLayoutIds(take_layout_ids_vec(len));
                        for child in &mut children.0 {
                            ids.0.push(child.request_layout(window, cx));
                        }
                        crate::fast::layout::request_layout(window, style, &ids.0)
                    }
                }
                DivChildren::Divs(divs) => {
                    if len <= 32 {
                        let mut ids = SmallVec::<[LayoutId; 32]>::new();
                        for child in &mut divs.0 {
                            ids.push(Self::request_inline_div_layout(child, window, cx));
                        }
                        crate::fast::layout::request_layout(window, style, &ids)
                    } else {
                        let mut ids = PooledLayoutIds(take_layout_ids_vec(len));
                        for child in &mut divs.0 {
                            ids.0
                                .push(Self::request_inline_div_layout(child, window, cx));
                        }
                        crate::fast::layout::request_layout(window, style, &ids.0)
                    }
                }
            };
            return (layout_id, None);
        }
        let mut ids = PooledLayoutIds(take_layout_ids_vec(len));
        match children {
            DivChildren::Empty => {}
            DivChildren::Text(leaf) => {
                ids.0.push(Self::request_text_leaf_layout(leaf, window, cx));
            }
            DivChildren::One(child) => {
                ids.0.push(child.request_layout(window, cx));
            }
            DivChildren::Many(children) => {
                for child in &mut children.0 {
                    ids.0.push(child.request_layout(window, cx));
                }
            }
            DivChildren::Divs(divs) => {
                for child in &mut divs.0 {
                    ids.0
                        .push(Self::request_inline_div_layout(child, window, cx));
                }
            }
        }
        let layout_id = crate::fast::layout::request_layout(window, style, &ids.0);
        (layout_id, Some(ids))
    }

    #[inline]
    fn prepaint_children_all(children: &mut DivChildren, window: &mut Window, cx: &mut App) {
        match children {
            DivChildren::Empty => {}
            DivChildren::Text(leaf) => Self::prepaint_text_leaf(leaf, window, cx),
            DivChildren::One(child) => {
                child.0.prepaint(window, cx);
            }
            DivChildren::Many(children) => {
                for child in &mut children.0 {
                    child.0.prepaint(window, cx);
                }
            }
            DivChildren::Divs(divs) => {
                for child in &mut divs.0 {
                    Self::prepaint_inline_div(child, window, cx);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn request_child_at(
        children: &mut DivChildren,
        idx: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId {
        match children {
            DivChildren::Text(leaf) if idx == 0 => Self::request_text_leaf_layout(leaf, window, cx),
            DivChildren::One(child) if idx == 0 => child.request_layout(window, cx),
            DivChildren::Many(children) => children.0[idx].request_layout(window, cx),
            DivChildren::Divs(divs) => {
                Self::request_inline_div_layout(&mut divs.0[idx], window, cx)
            }
            _ => unreachable!(),
        }
    }

    #[inline]
    pub(crate) fn prepaint_child_at(
        children: &mut DivChildren,
        idx: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        match children {
            DivChildren::Empty => {}
            DivChildren::Text(leaf) if idx == 0 => Self::prepaint_text_leaf(leaf, window, cx),
            DivChildren::One(child) if idx == 0 => {
                child.0.prepaint(window, cx);
            }
            DivChildren::Many(children) => {
                if let Some(child) = children.0.get_mut(idx) {
                    child.0.prepaint(window, cx);
                }
            }
            DivChildren::Divs(divs) => {
                if let Some(child) = divs.0.get_mut(idx) {
                    Self::prepaint_inline_div(child, window, cx);
                }
            }
            _ => {}
        }
    }

    #[inline]
    pub(crate) fn paint_child_at(
        children: &mut DivChildren,
        idx: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        match children {
            DivChildren::Empty => {}
            DivChildren::Text(leaf) if idx == 0 => Self::paint_text_leaf(leaf, window, cx),
            DivChildren::One(child) if idx == 0 => {
                child.paint(window, cx);
            }
            DivChildren::Many(children) => {
                if let Some(child) = children.0.get_mut(idx) {
                    child.paint(window, cx);
                }
            }
            DivChildren::Divs(divs) => {
                if let Some(child) = divs.0.get_mut(idx) {
                    Self::paint_inline_div(child, window, cx);
                }
            }
            _ => {}
        }
    }

    #[inline]
    fn paint_children_all(children: &mut DivChildren, window: &mut Window, cx: &mut App) {
        match children {
            DivChildren::Empty => {}
            DivChildren::Text(leaf) => Self::paint_text_leaf(leaf, window, cx),
            DivChildren::One(child) => {
                child.paint(window, cx);
            }
            DivChildren::Many(children) => {
                for child in &mut children.0 {
                    child.paint(window, cx);
                }
            }
            DivChildren::Divs(divs) => {
                for child in &mut divs.0 {
                    Self::paint_inline_div(child, window, cx);
                }
            }
        }
    }

    #[inline]
    fn paint_children_custom(
        children: &mut DivChildren,
        flags: &[bool],
        window: &mut Window,
        cx: &mut App,
    ) {
        match children {
            DivChildren::Empty => {}
            DivChildren::Text(leaf) => {
                if flags.first().copied().unwrap_or(false) {
                    Self::paint_text_leaf(leaf, window, cx);
                }
            }
            DivChildren::One(child) => {
                if flags.first().copied().unwrap_or(false) {
                    child.paint(window, cx);
                }
            }
            DivChildren::Many(children) => {
                for (child, prepainted) in children.0.iter_mut().zip(flags.iter()) {
                    if *prepainted {
                        child.paint(window, cx);
                    }
                }
            }
            DivChildren::Divs(divs) => {
                for (child, prepainted) in divs.0.iter_mut().zip(flags.iter()) {
                    if *prepainted {
                        Self::paint_inline_div(child, window, cx);
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn prepaint_children_plain(&mut self, window: &mut Window, cx: &mut App) {
        Self::prepaint_children_all(&mut self.children, window, cx);
        self.prepainted_children = PREPAINTED_ALL;
    }

    #[inline(always)]
    fn paint_children_plain(&mut self, window: &mut Window, cx: &mut App) {
        if self.prepainted_children != PREPAINTED_ALL {
            return;
        }
        Self::paint_children_all(&mut self.children, window, cx);
    }

    #[inline(always)]
    fn set_display(mut self, display: Display) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_DISPLAY;
            i.base_style.display = Some(display);
        } else {
            self.fast.layout.bits |= FAST_BIT_DISPLAY;
            self.fast.layout.display = display;
        }
        self
    }

    #[inline(always)]
    fn set_flex_dir(mut self, dir: FlexDirection) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_direction = Some(dir);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_DIR;
            self.fast.layout.flex_direction = dir;
        }
        self
    }

    #[inline(always)]
    fn set_flex_wrap(mut self, wrap: FlexWrap) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_wrap = Some(wrap);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_WRAP;
            self.fast.layout.flex_wrap = wrap;
        }
        self
    }

    #[inline(always)]
    fn set_align_items(mut self, align: AlignItems) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_ALIGN;
            i.base_style.align_items = Some(align);
        } else {
            self.fast.layout.bits |= FAST_BIT_ALIGN_ITEMS;
            self.fast.layout.align_items = Some(align);
        }
        self
    }

    #[inline(always)]
    fn set_justify_content(mut self, justify: JustifyContent) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_ALIGN;
            i.base_style.justify_content = Some(justify);
        } else {
            self.fast.layout.bits |= FAST_BIT_JUSTIFY_CONTENT;
            self.fast.layout.justify_content = Some(justify);
        }
        self
    }

    #[inline(always)]
    fn set_width_compact(mut self, c: CompactLen) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_SIZE;
            i.base_style.size.width = Some(c.to_length());
        } else {
            self.fast.layout.set_width(c);
        }
        self
    }

    #[inline(always)]
    fn set_height_compact(mut self, c: CompactLen) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_SIZE;
            i.base_style.size.height = Some(c.to_length());
        } else {
            self.fast.layout.set_height(c);
        }
        self
    }

    #[inline(always)]
    fn set_size_compact(mut self, c: CompactLen) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_SIZE;
            let v = c.to_length();
            i.base_style.size.width = Some(v);
            i.base_style.size.height = Some(v);
        } else {
            self.fast.layout.set_width(c);
            self.fast.layout.set_height(c);
        }
        self
    }

    #[inline(always)]
    fn set_pad_x_compact(mut self, c: CompactLen) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_PADDING;
            let v = c.to_definite();
            i.base_style.padding.left = Some(v);
            i.base_style.padding.right = Some(v);
        } else {
            self.fast.layout.set_pad_x(c);
        }
        self
    }

    #[inline(always)]
    fn set_pad_y_compact(mut self, c: CompactLen) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_PADDING;
            let v = c.to_definite();
            i.base_style.padding.top = Some(v);
            i.base_style.padding.bottom = Some(v);
        } else {
            self.fast.layout.set_pad_y(c);
        }
        self
    }

    #[inline(always)]
    fn set_pad_compact(mut self, c: CompactLen) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_PADDING;
            let v = c.to_definite();
            i.base_style.padding.top = Some(v);
            i.base_style.padding.bottom = Some(v);
            i.base_style.padding.left = Some(v);
            i.base_style.padding.right = Some(v);
        } else {
            self.fast.layout.set_pad_x(c);
            self.fast.layout.set_pad_y(c);
        }
        self
    }

    #[inline(always)]
    fn set_gap_compact(mut self, c: CompactLen) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_GAP;
            let v = c.to_definite();
            i.base_style.gap.width = Some(v);
            i.base_style.gap.height = Some(v);
        } else {
            self.fast.layout.set_gap(c);
        }
        self
    }

    #[inline(always)]
    fn set_rounded_rem(mut self, r: f32) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_CORNERS;
            let v: AbsoluteLength = rems(r).into();
            i.base_style.corner_radii.top_left = Some(v);
            i.base_style.corner_radii.top_right = Some(v);
            i.base_style.corner_radii.bottom_left = Some(v);
            i.base_style.corner_radii.bottom_right = Some(v);
        } else {
            self.fast.set_corner_radius_rem(r);
        }
        self
    }

    #[inline(always)]
    fn set_rounded_px(mut self, p: f32) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_CORNERS;
            let v: AbsoluteLength = px(p).into();
            i.base_style.corner_radii.top_left = Some(v);
            i.base_style.corner_radii.top_right = Some(v);
            i.base_style.corner_radii.bottom_left = Some(v);
            i.base_style.corner_radii.bottom_right = Some(v);
        } else {
            self.fast.set_corner_radius_px(p);
        }
        self
    }

    #[inline(always)]
    fn set_text_rem(mut self, r: f32) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_TEXT;
            i.base_style.text.font_size = Some(rems(r).into());
        } else {
            self.fast.set_text_size_rem(r);
        }
        self
    }
}

/// A frame state for a `Div` element, which contains layout IDs for its children.
pub struct DivFrameState;

/// Interactivity state displayed an manipulated in the inspector.
#[derive(Clone)]
pub struct DivInspectorState {
    /// The inspected element's base style. This is used for both inspecting and modifying the
    /// state. In the future it will make sense to separate the read and write, possibly tracking
    /// the modifications.
    #[cfg(any(feature = "inspector", debug_assertions))]
    pub base_style: Box<StyleRefinement>,
    /// Inspects the bounds of the element.
    pub bounds: Bounds<Pixels>,
    /// Size of the children of the element, or `bounds.size` if it has no children.
    pub content_size: Size<Pixels>,
}

impl Styled for Div {
    #[inline]
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.ensure_interactivity_untracked().base_style
    }

    #[inline]
    fn style_with_mask(&mut self, mask: u32) -> &mut StyleRefinement {
        let style = &mut self.ensure_interactivity_tracked().base_style;
        style.present |= mask;
        style
    }

    #[inline(always)]
    fn block(self) -> Self {
        self.set_display(Display::Block)
    }

    #[inline(always)]
    fn flex(self) -> Self {
        self.set_display(Display::Flex)
    }

    #[inline(always)]
    fn grid(self) -> Self {
        self.set_display(Display::Grid)
    }

    #[inline(always)]
    fn hidden(self) -> Self {
        self.set_display(Display::None)
    }

    #[inline(always)]
    fn flex_col(self) -> Self {
        self.set_flex_dir(FlexDirection::Column)
    }

    #[inline(always)]
    fn flex_col_reverse(self) -> Self {
        self.set_flex_dir(FlexDirection::ColumnReverse)
    }

    #[inline(always)]
    fn flex_row(self) -> Self {
        self.set_flex_dir(FlexDirection::Row)
    }

    #[inline(always)]
    fn flex_row_reverse(self) -> Self {
        self.set_flex_dir(FlexDirection::RowReverse)
    }

    #[inline(always)]
    fn flex_wrap(self) -> Self {
        self.set_flex_wrap(FlexWrap::Wrap)
    }

    #[inline(always)]
    fn flex_wrap_reverse(self) -> Self {
        self.set_flex_wrap(FlexWrap::WrapReverse)
    }

    #[inline(always)]
    fn flex_nowrap(self) -> Self {
        self.set_flex_wrap(FlexWrap::NoWrap)
    }

    #[inline(always)]
    fn flex_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_grow = Some(1.);
            i.base_style.flex_shrink = Some(1.);
            i.base_style.flex_basis = Some(relative(0.).into());
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset = FastFlex(FastFlex::GROW_1 | FastFlex::BASIS_ZERO);
        }
        self
    }

    #[inline(always)]
    fn flex_auto(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_grow = Some(1.);
            i.base_style.flex_shrink = Some(1.);
            i.base_style.flex_basis = Some(Length::Auto);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset = FastFlex(FastFlex::GROW_1);
        }
        self
    }

    #[inline(always)]
    fn flex_initial(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_grow = Some(0.);
            i.base_style.flex_shrink = Some(1.);
            i.base_style.flex_basis = Some(Length::Auto);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset = FastFlex(0);
        }
        self
    }

    #[inline(always)]
    fn flex_none(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_grow = Some(0.);
            i.base_style.flex_shrink = Some(0.);
            i.base_style.flex_basis = Some(Length::Auto);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset = FastFlex(FastFlex::SHRINK_0);
        }
        self
    }

    #[inline(always)]
    fn flex_grow_0(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_grow = Some(0.);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset.set_grow(false);
        }
        self
    }

    #[inline(always)]
    fn flex_grow_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_grow = Some(1.);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset.set_grow(true);
        }
        self
    }

    #[inline(always)]
    fn flex_shrink_0(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_shrink = Some(0.);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset.set_shrink(true);
        }
        self
    }

    #[inline(always)]
    fn flex_shrink_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_FLEX;
            i.base_style.flex_shrink = Some(1.);
        } else {
            self.fast.layout.bits |= FAST_BIT_FLEX_PRESET;
            self.fast.layout.flex_preset.set_shrink(false);
        }
        self
    }

    #[inline(always)]
    fn items_start(self) -> Self {
        self.set_align_items(AlignItems::FlexStart)
    }

    #[inline(always)]
    fn items_end(self) -> Self {
        self.set_align_items(AlignItems::FlexEnd)
    }

    #[inline(always)]
    fn items_center(self) -> Self {
        self.set_align_items(AlignItems::Center)
    }

    #[inline(always)]
    fn items_baseline(self) -> Self {
        self.set_align_items(AlignItems::Baseline)
    }

    #[inline(always)]
    fn items_stretch(self) -> Self {
        self.set_align_items(AlignItems::Stretch)
    }

    #[inline(always)]
    fn justify_start(self) -> Self {
        self.set_justify_content(JustifyContent::Start)
    }

    #[inline(always)]
    fn justify_end(self) -> Self {
        self.set_justify_content(JustifyContent::End)
    }

    #[inline(always)]
    fn justify_center(self) -> Self {
        self.set_justify_content(JustifyContent::Center)
    }

    #[inline(always)]
    fn justify_between(self) -> Self {
        self.set_justify_content(JustifyContent::SpaceBetween)
    }

    #[inline(always)]
    fn justify_around(self) -> Self {
        self.set_justify_content(JustifyContent::SpaceAround)
    }

    #[inline(always)]
    fn justify_evenly(self) -> Self {
        self.set_justify_content(JustifyContent::SpaceEvenly)
    }

    #[inline(always)]
    fn w(self, length: impl Clone + Into<Length>) -> Self {
        self.set_width_compact(CompactLen::from_length(length.into()))
    }

    #[inline(always)]
    fn h(self, length: impl Clone + Into<Length>) -> Self {
        self.set_height_compact(CompactLen::from_length(length.into()))
    }

    #[inline(always)]
    fn size(self, length: impl Clone + Into<Length>) -> Self {
        self.set_size_compact(CompactLen::from_length(length.into()))
    }

    #[inline(always)]
    fn w_full(self) -> Self {
        self.set_width_compact(CompactLen::Frac(1.0))
    }

    #[inline(always)]
    fn h_full(self) -> Self {
        self.set_height_compact(CompactLen::Frac(1.0))
    }

    #[inline(always)]
    fn size_full(self) -> Self {
        self.set_size_compact(CompactLen::Frac(1.0))
    }

    #[inline(always)]
    fn w_auto(self) -> Self {
        self.set_width_compact(CompactLen::Auto)
    }

    #[inline(always)]
    fn h_auto(self) -> Self {
        self.set_height_compact(CompactLen::Auto)
    }

    #[inline(always)]
    fn size_auto(self) -> Self {
        self.set_size_compact(CompactLen::Auto)
    }

    #[inline(always)]
    fn p(self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.set_pad_compact(CompactLen::from_definite(length.into()))
    }

    #[inline(always)]
    fn px(self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.set_pad_x_compact(CompactLen::from_definite(length.into()))
    }

    #[inline(always)]
    fn py(self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.set_pad_y_compact(CompactLen::from_definite(length.into()))
    }

    #[inline(always)]
    fn p_0(self) -> Self {
        self.set_pad_compact(CompactLen::Px(0.))
    }

    #[inline(always)]
    fn p_1(self) -> Self {
        self.set_pad_compact(CompactLen::Rem(0.25))
    }

    #[inline(always)]
    fn p_2(self) -> Self {
        self.set_pad_compact(CompactLen::Rem(0.5))
    }

    #[inline(always)]
    fn p_3(self) -> Self {
        self.set_pad_compact(CompactLen::Rem(0.75))
    }

    #[inline(always)]
    fn p_4(self) -> Self {
        self.set_pad_compact(CompactLen::Rem(1.))
    }

    #[inline(always)]
    fn px_1(self) -> Self {
        self.set_pad_x_compact(CompactLen::Rem(0.25))
    }

    #[inline(always)]
    fn px_2(self) -> Self {
        self.set_pad_x_compact(CompactLen::Rem(0.5))
    }

    #[inline(always)]
    fn px_3(self) -> Self {
        self.set_pad_x_compact(CompactLen::Rem(0.75))
    }

    #[inline(always)]
    fn py_1(self) -> Self {
        self.set_pad_y_compact(CompactLen::Rem(0.25))
    }

    #[inline(always)]
    fn py_2(self) -> Self {
        self.set_pad_y_compact(CompactLen::Rem(0.5))
    }

    #[inline(always)]
    fn gap(self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.set_gap_compact(CompactLen::from_definite(length.into()))
    }

    #[inline(always)]
    fn gap_1(self) -> Self {
        self.set_gap_compact(CompactLen::Rem(0.25))
    }

    #[inline(always)]
    fn gap_2(self) -> Self {
        self.set_gap_compact(CompactLen::Rem(0.5))
    }

    #[inline(always)]
    fn gap_3(self) -> Self {
        self.set_gap_compact(CompactLen::Rem(0.75))
    }

    #[inline(always)]
    fn overflow_hidden(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_OVERFLOW;
            i.base_style.overflow.x = Some(Overflow::Hidden);
            i.base_style.overflow.y = Some(Overflow::Hidden);
        } else {
            self.fast.layout.bits |= FAST_BIT_OVERFLOW_X | FAST_BIT_OVERFLOW_Y;
            self.fast.layout.overflow_x = Overflow::Hidden;
            self.fast.layout.overflow_y = Overflow::Hidden;
        }
        self
    }

    #[inline(always)]
    fn overflow_x_hidden(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_OVERFLOW;
            i.base_style.overflow.x = Some(Overflow::Hidden);
        } else {
            self.fast.layout.bits |= FAST_BIT_OVERFLOW_X;
            self.fast.layout.overflow_x = Overflow::Hidden;
        }
        self
    }

    #[inline(always)]
    fn overflow_y_hidden(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_OVERFLOW;
            i.base_style.overflow.y = Some(Overflow::Hidden);
        } else {
            self.fast.layout.bits |= FAST_BIT_OVERFLOW_Y;
            self.fast.layout.overflow_y = Overflow::Hidden;
        }
        self
    }

    #[inline(always)]
    fn bg<F>(mut self, fill: F) -> Self
    where
        F: Into<Fill>,
        Self: Sized,
    {
        let fill = fill.into();
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_BACKGROUND;
            i.base_style.background = Some(fill);
        } else {
            let Fill::Color(bg) = fill;
            if bg.tag == BackgroundTag::Solid {
                self.fast.layout.bits |= FAST_BIT_BG;
                self.fast.bg = bg.solid;
            } else {
                let i = self.ensure_interactivity_tracked();
                i.base_style.present |= STYLE_BIT_BACKGROUND;
                i.base_style.background = Some(Fill::Color(bg));
            }
        }
        self
    }

    #[inline(always)]
    fn rounded(mut self, length: impl Clone + Into<AbsoluteLength>) -> Self {
        let v = length.into();
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_CORNERS;
            i.base_style.corner_radii.top_left = Some(v);
            i.base_style.corner_radii.top_right = Some(v);
            i.base_style.corner_radii.bottom_left = Some(v);
            i.base_style.corner_radii.bottom_right = Some(v);
        } else {
            self.fast.set_corner_radius(v);
        }
        self
    }

    #[inline(always)]
    fn rounded_none(self) -> Self {
        self.set_rounded_px(0.)
    }

    #[inline(always)]
    fn rounded_xs(self) -> Self {
        self.set_rounded_rem(0.125)
    }

    #[inline(always)]
    fn rounded_sm(self) -> Self {
        self.set_rounded_rem(0.25)
    }

    #[inline(always)]
    fn rounded_md(self) -> Self {
        self.set_rounded_rem(0.375)
    }

    #[inline(always)]
    fn rounded_lg(self) -> Self {
        self.set_rounded_rem(0.5)
    }

    #[inline(always)]
    fn rounded_xl(self) -> Self {
        self.set_rounded_rem(0.75)
    }

    #[inline(always)]
    fn rounded_full(self) -> Self {
        self.set_rounded_px(9999.)
    }

    #[inline(always)]
    fn text_size(mut self, size: impl Into<AbsoluteLength>) -> Self {
        let v = size.into();
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_TEXT;
            i.base_style.text.font_size = Some(v);
        } else {
            self.fast.set_text_size(v);
        }
        self
    }

    #[inline(always)]
    fn text_xs(self) -> Self {
        self.set_text_rem(0.75)
    }

    #[inline(always)]
    fn text_sm(self) -> Self {
        self.set_text_rem(0.875)
    }

    #[inline(always)]
    fn text_base(self) -> Self {
        self.set_text_rem(1.0)
    }

    #[inline(always)]
    fn text_lg(self) -> Self {
        self.set_text_rem(1.125)
    }

    #[inline(always)]
    fn text_xl(self) -> Self {
        self.set_text_rem(1.25)
    }

    #[inline(always)]
    fn text_2xl(self) -> Self {
        self.set_text_rem(1.5)
    }

    #[inline(always)]
    fn text_3xl(self) -> Self {
        self.set_text_rem(1.875)
    }

    #[inline(always)]
    fn text_color(mut self, color: impl Into<crate::Hsla>) -> Self {
        let color = color.into();
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_TEXT;
            i.base_style.text.color = Some(color);
        } else {
            self.ensure_extra().text_color = Some(color);
        }
        self
    }

    #[inline(always)]
    fn font_weight(mut self, weight: crate::FontWeight) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_TEXT;
            i.base_style.text.font_weight = Some(weight);
        } else {
            self.ensure_extra().font_weight = Some(weight);
        }
        self
    }

    #[inline(always)]
    fn border_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_BORDER;
            let v: AbsoluteLength = px(1.).into();
            i.base_style.border_widths.top = Some(v);
            i.base_style.border_widths.bottom = Some(v);
            i.base_style.border_widths.left = Some(v);
            i.base_style.border_widths.right = Some(v);
        } else {
            self.ensure_extra().border_1_sides |= BORDER_ALL_1;
        }
        self
    }

    #[inline(always)]
    fn border_t_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_BORDER;
            i.base_style.border_widths.top = Some(px(1.).into());
        } else {
            self.ensure_extra().border_1_sides |= BORDER_TOP_1;
        }
        self
    }

    #[inline(always)]
    fn border_b_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_BORDER;
            i.base_style.border_widths.bottom = Some(px(1.).into());
        } else {
            self.ensure_extra().border_1_sides |= BORDER_BOTTOM_1;
        }
        self
    }

    #[inline(always)]
    fn border_l_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_BORDER;
            i.base_style.border_widths.left = Some(px(1.).into());
        } else {
            self.ensure_extra().border_1_sides |= BORDER_LEFT_1;
        }
        self
    }

    #[inline(always)]
    fn border_r_1(mut self) -> Self {
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_BORDER;
            i.base_style.border_widths.right = Some(px(1.).into());
        } else {
            self.ensure_extra().border_1_sides |= BORDER_RIGHT_1;
        }
        self
    }

    #[inline(always)]
    fn border_color<C: Into<crate::Hsla>>(mut self, border_color: C) -> Self {
        let color = border_color.into();
        if let Some(i) = self.interactivity_mut() {
            i.base_style.present |= STYLE_BIT_BORDER;
            i.base_style.border_color = Some(color);
        } else {
            self.ensure_extra().border_color = Some(color);
        }
        self
    }

    #[inline(always)]
    fn cursor_pointer(mut self) -> Self {
        self.style_with_mask(STYLE_BIT_CURSOR).mouse_cursor =
            Some(crate::CursorStyle::PointingHand);
        self
    }
}

impl InteractiveElement for Div {
    #[inline]
    fn interactivity(&mut self) -> &mut Interactivity {
        self.ensure_interactivity_untracked()
    }

    #[inline(always)]
    fn id(mut self, id: impl Into<ElementId>) -> Stateful<Self> {
        if self.fast.layout.bits & FAST_BIT_HOVER_BG != 0 {
            self.ensure_interactivity_tracked().element_id = Some(id.into());
        } else {
            let extra = self.ensure_extra();
            if let Some(interactivity) = extra.interactivity.as_deref_mut() {
                interactivity.element_id = Some(id.into());
            } else {
                extra.element_id = Some(id.into());
            }
        }
        Stateful { element: self }
    }

    #[inline]
    fn hover(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        let can_fast = self.fast.layout.bits & FAST_BIT_HOVER_BG == 0
            && self
                .extra
                .0
                .as_deref()
                .is_none_or(|e| e.interactivity.is_none() && e.element_id.is_none());
        if can_fast {
            let mut refined = f(StyleRefinement::default());
            if let Some(bg) = refined.only_solid_bg() {
                self.fast.layout.bits |= FAST_BIT_HOVER_BG;
                self.ensure_extra().hover_bg = Some(bg);
                return self;
            }
            let interactivity = self.ensure_interactivity_tracked();
            debug_assert!(
                interactivity.hover_style.is_none(),
                "hover style already set"
            );
            let mut style = take_div_style();
            *style = refined;
            interactivity.hover_style = Some(style);
            return self;
        }
        let interactivity = self.ensure_interactivity_tracked();
        debug_assert!(
            interactivity.hover_style.is_none(),
            "hover style already set"
        );
        let mut style = take_div_style();
        *style = f(StyleRefinement::default());
        interactivity.hover_style = Some(style);
        self
    }
}

impl ParentElement for Div {
    #[inline]
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }

    #[inline(always)]
    fn child(mut self, child: impl crate::IntoElement) -> Self {
        self.push_typed_child(child);
        self
    }

    #[inline(always)]
    fn children(mut self, children: impl IntoIterator<Item = impl crate::IntoElement>) -> Self {
        self.extend_typed(children);
        self
    }
}

impl Element for Div {
    type RequestLayoutState = DivFrameState;
    type PrepaintState = Option<Hitbox>;

    #[inline(always)]
    fn id(&self) -> Option<ElementId> {
        let extra = self.extra.0.as_deref()?;
        match extra.interactivity.as_deref() {
            Some(interactivity) => interactivity.element_id.clone(),
            None => extra.element_id.clone(),
        }
    }

    #[inline(always)]
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        #[cfg(any(feature = "inspector", debug_assertions))]
        {
            match self.interactivity_ref() {
                Some(interactivity) => interactivity.source_location(),
                None => self.source_location,
            }
        }
        #[cfg(not(any(feature = "inspector", debug_assertions)))]
        {
            None
        }
    }

    #[inline(always)]
    fn needs_dispatch_node(&self) -> bool {
        self.extra
            .0
            .as_deref()
            .is_some_and(|e| e.interactivity.is_some() || e.rare.is_some())
    }

    #[inline(always)]
    fn a11y_clickable(&self) -> bool {
        self.interactivity_ref()
            .is_some_and(|i| !i.click_listeners.is_empty())
    }

    #[inline(always)]
    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.interactivity_ref()
            .and_then(|i| i.override_role)
            .filter(|role| *role != accesskit::Role::GenericContainer)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        if let Some(interactivity) = self.interactivity_ref() {
            interactivity.write_a11y_info(node);
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        _prepaint: &mut Self::PrepaintState,
        builder: &mut crate::A11ySubtreeBuilder,
    ) {
        if let Some(interactivity) = self.interactivity_mut()
            && let Some(f) = interactivity.a11y_synthetic_children.take()
        {
            f(builder);
        }
    }

    #[cfg_attr(feature = "stacker", stacksafe::stacksafe)]
    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        if self.is_plain_fast(inspector_id) {
            if let Some(global_id) = global_id
                && !crate::fast::layout::is_laying_out_list_row(window)
            {
                window.with_element_state_mut::<InteractiveElementState, _>(
                    global_id,
                    |state, _| {
                        state.get_or_insert_default();
                    },
                );
            }
            let layout_id = self.request_layout_plain_no_id(window, cx);
            return (layout_id, DivFrameState);
        }

        if inspector_id.is_some() || self.interactivity_ref().is_none() {
            self.ensure_interactivity_tracked();
        }
        let extra = self.extra.0.as_mut().unwrap();
        let interactivity = extra.interactivity.as_mut().unwrap();
        let has_scroll_state =
            interactivity.tracked_scroll_handle.is_some() || interactivity.scroll_offset.is_some();
        let has_prepaint_listener = extra
            .rare
            .as_ref()
            .is_some_and(|rare| rare.prepaint_listener.is_some());
        let has_prepaint_order_fn = extra
            .rare
            .as_ref()
            .is_some_and(|rare| rare.prepaint_order_fn.is_some());
        let cache_style = matches!(interactivity, InteractivityBox::Arena(_))
            && interactivity.can_cache_style(global_id);
        let mut cached_style = None;
        let mut saved_child_layout_ids: Option<PooledLayoutIds> = None;
        let mut saved_scroll_cull: Option<crate::fast::scroll_cull::ScrollCullBox> = None;
        let image_cache = extra
            .rare
            .as_mut()
            .and_then(|rare| rare.image_cache.as_mut())
            .map(|provider| provider.provide(window, cx));
        let children = &mut self.children;

        let layout_id = window.with_image_cache(image_cache, |window| {
            interactivity.request_layout_internal(
                global_id,
                inspector_id,
                window,
                cx,
                |style, scroll_offset, last_scroll_viewport, tracked_scroll_handle, window, cx| {
                    let keep_ids = inspector_id.is_some()
                        || has_prepaint_listener
                        || has_scroll_state
                        || style.overflow.x == Overflow::Scroll
                        || style.overflow.y == Overflow::Scroll;
                    let (id, ids, cull) =
                        window.with_text_style(style.text_style().cloned(), |window| {
                            if let Some(global_id) = global_id
                                && inspector_id.is_none()
                                && !has_prepaint_listener
                                && !has_prepaint_order_fn
                                && let Some(scroll_offset) = scroll_offset
                                && children.len()
                                    >= crate::fast::scroll_cull::LAZY_LAYOUT_MIN_CHILDREN
                                && !window.a11y.is_active()
                                && !window.is_inspector_picking(cx)
                                && let Some((id, ids, cull)) =
                                    crate::fast::scroll_cull::try_request_lazy_layout(
                                        children,
                                        &style,
                                        global_id,
                                        scroll_offset,
                                        last_scroll_viewport,
                                        tracked_scroll_handle,
                                        window,
                                        cx,
                                    )
                            {
                                (id, Some(ids), Some(cull))
                            } else {
                                let (id, ids) = Self::request_children_with_style(
                                    children, &style, keep_ids, window, cx,
                                );
                                (id, ids, None)
                            }
                        });
                    saved_child_layout_ids = ids;
                    saved_scroll_cull = cull;
                    if cache_style {
                        cached_style = Some(crate::window::with_element_arena(|arena| {
                            arena.alloc(|| style)
                        }));
                    }
                    id
                },
            )
        });
        extra.cached_style = cached_style;
        extra.child_layout_ids = saved_child_layout_ids;
        extra.scroll_cull = saved_scroll_cull;

        (layout_id, DivFrameState)
    }

    #[cfg_attr(feature = "stacker", stacksafe::stacksafe)]
    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        if self.is_plain_fast(inspector_id) {
            if let Some(global_id) = global_id {
                window.with_element_state_mut::<InteractiveElementState, _>(
                    global_id,
                    |element_state, _| {
                        let state = element_state.get_or_insert_default();
                        if let Some(long_press_tooltip_active) =
                            state.long_press_tooltip_active.as_ref()
                        {
                            long_press_tooltip_active.set(false);
                        }
                        state.active_tooltip.take();
                    },
                );
            }
            if self.fast.layout.display == Display::None {
                self.prepainted_children = PREPAINTED_NONE;
                return None;
            }
            let bits = self.fast.layout.bits;
            let needs_hitbox = bits & FAST_BIT_HOVER_BG != 0 || window.is_inspector_picking(cx);
            if !needs_hitbox
                && bits & (FAST_BIT_TEXT_SIZE | FAST_BIT_OVERFLOW_X | FAST_BIT_OVERFLOW_Y) == 0
            {
                self.prepaint_children_plain(window, cx);
                return None;
            }
            let _owner = needs_hitbox.then(|| window.hitbox_owners.push(None));
            let font_size = self.fast_font_size();
            let mask = self.fast_overflow_mask(bounds);
            let hitbox = window.with_fast_font_size(font_size, |window| {
                window.with_content_mask(mask, |window| {
                    let hitbox = if needs_hitbox {
                        Some(window.insert_hitbox(bounds, HitboxBehavior::Normal))
                    } else {
                        None
                    };
                    self.prepaint_children_plain(window, cx);
                    hitbox
                })
            });
            return hitbox;
        }

        let extra = self.extra.0.as_mut().unwrap();
        let image_cache = extra
            .rare
            .as_mut()
            .and_then(|rare| rare.image_cache.as_mut())
            .map(|provider| provider.provide(window, cx));
        let has_prepaint_listener = extra
            .rare
            .as_ref()
            .is_some_and(|rare| rare.prepaint_listener.is_some());
        let interactivity = extra.interactivity.as_mut().unwrap();
        let cached_style = extra.cached_style.as_deref();

        let child_layout_ids = extra
            .child_layout_ids
            .as_ref()
            .map_or(&[][..], |ids| ids.0.as_slice());
        let mut children_bounds = Vec::with_capacity(if has_prepaint_listener {
            child_layout_ids.len()
        } else {
            0
        });

        let mut child_min = point(Pixels::MAX, Pixels::MAX);
        let mut child_max = Point::default();
        let mut monotonic_y = true;
        let mut monotonic_x = true;
        let mut prev_top = Pixels(f32::NEG_INFINITY);
        let mut prev_bottom = Pixels(f32::NEG_INFINITY);
        let mut prev_left = Pixels(f32::NEG_INFINITY);
        let mut prev_right = Pixels(f32::NEG_INFINITY);
        if let Some(handle) = interactivity.scroll_anchor.as_ref() {
            *handle.last_origin.borrow_mut() = bounds.origin - window.element_offset();
        }
        let content_size = if child_layout_ids.is_empty() {
            bounds.size
        } else if let Some(lazy) = extra
            .scroll_cull
            .as_mut()
            .and_then(|cull| crate::fast::scroll_cull::as_lazy_mut(cull.as_mut()))
            && let Some(scroll_handle) = interactivity.tracked_scroll_handle.as_ref()
        {
            crate::fast::layers::input::track_handle(window, &scroll_handle.0);
            let (min, size) =
                lazy.populate_scroll_handle_bounds(child_layout_ids, bounds, scroll_handle, window);
            child_min = min;
            size
        } else if let Some(scroll_handle) = interactivity.tracked_scroll_handle.as_ref() {
            crate::fast::layers::input::track_handle(window, &scroll_handle.0);
            let mut state = scroll_handle.0.borrow_mut();
            state.bounds_are_uniform = false;
            state.child_bounds.clear();
            state.child_bounds.reserve(child_layout_ids.len());
            for child_layout_id in child_layout_ids {
                let child_bounds = window.layout_bounds(*child_layout_id);
                child_min = child_min.min(&child_bounds.origin);
                child_max = child_max.max(&child_bounds.bottom_right());
                crate::fast::scroll_cull::update_monotonic(
                    child_bounds,
                    &mut prev_top,
                    &mut prev_bottom,
                    &mut prev_left,
                    &mut prev_right,
                    &mut monotonic_y,
                    &mut monotonic_x,
                );
                state.child_bounds.push(child_bounds);
            }
            (child_max - child_min).into()
        } else {
            for child_layout_id in child_layout_ids {
                let child_bounds = window.layout_bounds(*child_layout_id);
                child_min = child_min.min(&child_bounds.origin);
                child_max = child_max.max(&child_bounds.bottom_right());
                crate::fast::scroll_cull::update_monotonic(
                    child_bounds,
                    &mut prev_top,
                    &mut prev_bottom,
                    &mut prev_left,
                    &mut prev_right,
                    &mut monotonic_y,
                    &mut monotonic_x,
                );

                if has_prepaint_listener {
                    children_bounds.push(child_bounds);
                }
            }
            (child_max - child_min).into()
        };

        let taffy_origin = bounds.origin - window.pixel_snap_point(window.element_offset());
        let children = &mut self.children;
        let prepainted_children = &mut self.prepainted_children;
        let rare = &mut extra.rare;
        let scroll_cull = &mut extra.scroll_cull;
        interactivity.prepaint_with_style(
            cached_style,
            global_id,
            inspector_id,
            bounds,
            content_size,
            window,
            cx,
            |style, scroll_offset, hitbox, window, cx| {
                if style.display == Display::None {
                    *prepainted_children = PREPAINTED_NONE;
                    return hitbox;
                }

                window.with_image_cache(image_cache, |window| {
                    let fast_layer = crate::fast::layers::paint::begin_children(
                        window,
                        cx,
                        global_id,
                        bounds,
                        child_min,
                        content_size,
                        scroll_offset,
                        style,
                    );
                    crate::fast::layers::paint::prepaint_children(window, fast_layer, |window| {
                        if let Some(lazy) = scroll_cull
                            .as_mut()
                            .and_then(|cull| crate::fast::scroll_cull::as_lazy_mut(cull.as_mut()))
                        {
                            lazy.prepaint(children, style, bounds, taffy_origin, window, cx);
                            *prepainted_children = PREPAINTED_SCROLL_CULL;
                        } else if let Some(rare_box) = rare.as_deref_mut()
                            && let Some(order_fn) = rare_box.prepaint_order_fn.as_ref()
                        {
                            let mut flags = vec![false; children.len()].into_boxed_slice();
                            let order = order_fn(window, cx);
                            for idx in order {
                                if let Some(flag) = flags.get_mut(idx)
                                    && !*flag
                                {
                                    Self::prepaint_child_at(children, idx, window, cx);
                                    *flag = true;
                                }
                            }
                            rare_box.prepainted_flags = Some(flags);
                            *prepainted_children = PREPAINTED_CUSTOM;
                        } else if (style.overflow.x == Overflow::Scroll
                            || style.overflow.y == Overflow::Scroll)
                            && child_layout_ids.len() == children.len()
                            && children.len()
                                >= crate::fast::scroll_cull::PREPAINT_CULL_MIN_CHILDREN
                            && !window.a11y.is_active()
                            && !window.is_inspector_picking(cx)
                            && style.scale.is_none()
                            && style.scale_xy.is_none()
                            && style.rotation.is_none()
                        {
                            if let Some(cull) = crate::fast::scroll_cull::prepaint_culled(
                                children,
                                child_layout_ids,
                                style,
                                monotonic_y,
                                monotonic_x,
                                window,
                                cx,
                            ) {
                                *scroll_cull = Some(cull);
                                *prepainted_children = PREPAINTED_SCROLL_CULL;
                            } else {
                                Self::prepaint_children_all(children, window, cx);
                                *prepainted_children = PREPAINTED_ALL;
                            }
                        } else {
                            Self::prepaint_children_all(children, window, cx);
                            *prepainted_children = PREPAINTED_ALL;
                        }
                    });
                    crate::fast::layers::paint::end_children(window, cx, global_id, fast_layer);

                    if let Some(listener) = rare.as_ref().and_then(|r| r.prepaint_listener.as_ref())
                    {
                        crate::fast::layers::invalidate::note_uncarried(window);
                        listener(children_bounds, window, cx);
                    }
                });

                hitbox
            },
        )
    }

    #[cfg_attr(feature = "stacker", stacksafe::stacksafe)]
    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_plain_fast(inspector_id) {
            if self.fast.layout.display == Display::None {
                return;
            }
            #[cfg(debug_assertions)]
            if cx.has_global::<crate::DebugBelow>() {
                window.paint_quad(crate::outline(bounds, crate::red(), BorderStyle::default()));
            }
            let bits = self.fast.layout.bits;
            let hover_bg = if bits & FAST_BIT_HOVER_BG != 0
                && !cx.has_active_drag()
                && !window.last_input_was_touch()
                && hitbox.as_ref().is_some_and(|hb| hb.is_hovered(window))
            {
                self.extra.0.as_deref().and_then(|e| e.hover_bg)
            } else {
                None
            };
            let has_rounded_clip = bits & FAST_BIT_CORNER_RADIUS != 0
                && self.fast.layout.overflow_x != Overflow::Visible
                && self.fast.layout.overflow_y != Overflow::Visible;
            if has_rounded_clip {
                let mut style = self.fast.to_style();
                if let Some(bg) = hover_bg {
                    style.background = Some(Fill::Color(bg.into()));
                }
                let font_size = self.fast_font_size();
                let mask = self.fast_overflow_mask(bounds);
                style.paint(bounds, window, cx, |window, cx| {
                    window.with_fast_font_size(font_size, |window| {
                        window.with_content_mask(mask, |window| {
                            self.paint_children_plain(window, cx);
                        });
                    });
                });
            } else {
                let bg = hover_bg.or_else(|| (bits & FAST_BIT_BG != 0).then_some(self.fast.bg));
                if let Some(bg) = bg
                    && !bg.is_transparent()
                {
                    let corner_radii = if bits & FAST_BIT_CORNER_RADIUS != 0 {
                        let rem_size = window.current_rem_size();
                        let r = self.fast.corner_radius_len().to_pixels(rem_size);
                        if r.0 > 0. {
                            Corners::all(r).clamp_radii_for_quad_size(bounds.size)
                        } else {
                            Corners::default()
                        }
                    } else {
                        Corners::default()
                    };
                    let mut border_color = bg;
                    border_color.a = 0.;
                    window.paint_quad(quad(
                        bounds,
                        corner_radii,
                        bg,
                        Edges::default(),
                        border_color,
                        BorderStyle::Solid,
                    ));
                }
                if bits & (FAST_BIT_TEXT_SIZE | FAST_BIT_OVERFLOW_X | FAST_BIT_OVERFLOW_Y) == 0 {
                    self.paint_children_plain(window, cx);
                } else {
                    let font_size = self.fast_font_size();
                    let mask = self.fast_overflow_mask(bounds);
                    window.with_fast_font_size(font_size, |window| {
                        window.with_content_mask(mask, |window| {
                            self.paint_children_plain(window, cx);
                        });
                    });
                }
            }
            #[cfg(any(feature = "inspector", debug_assertions))]
            if let Some(hitbox) = hitbox.as_ref() {
                window.insert_inspector_hitbox(hitbox.id, inspector_id, cx);
            }
            return;
        }

        let extra = self.extra.0.as_mut().unwrap();
        let image_cache = extra
            .rare
            .as_mut()
            .and_then(|rare| rare.image_cache.as_mut())
            .map(|provider| provider.provide(window, cx));
        let cached_style = extra.cached_style.as_deref();
        let prepainted_flags = extra
            .rare
            .as_ref()
            .and_then(|rare| rare.prepainted_flags.as_deref());
        let scroll_cull = extra.scroll_cull.as_ref();
        let interactivity = extra.interactivity.as_mut().unwrap();
        let children = &mut self.children;
        let prepainted_children = self.prepainted_children;

        window.with_image_cache(image_cache, |window| {
            interactivity.paint_with_style(
                cached_style,
                global_id,
                inspector_id,
                bounds,
                hitbox.as_ref(),
                window,
                cx,
                |style, window, cx| {
                    if style.display == Display::None {
                        return;
                    }

                    crate::fast::layers::paint::paint_children(
                        window,
                        cx,
                        global_id,
                        |window, cx| match prepainted_children {
                            PREPAINTED_NONE => {}
                            PREPAINTED_ALL => Self::paint_children_all(children, window, cx),
                            PREPAINTED_CUSTOM => {
                                if let Some(flags) = prepainted_flags {
                                    Self::paint_children_custom(children, flags, window, cx);
                                }
                            }
                            PREPAINTED_SCROLL_CULL => {
                                if let Some(cull) = scroll_cull {
                                    cull.as_ref().paint(children, window, cx);
                                }
                            }
                            _ => {}
                        },
                    );
                },
            )
        });
    }
}

#[derive(Default)]
pub(crate) struct AriaProperties {
    pub(crate) author_id: Option<SharedString>,
    pub(crate) label: Option<SharedString>,
    pub(crate) description: Option<SharedString>,
    pub(crate) keyshortcuts: Option<SharedString>,
    pub(crate) selected: Option<bool>,
    pub(crate) expanded: Option<bool>,
    pub(crate) toggled: Option<accesskit::Toggled>,
    pub(crate) numeric_value: Option<f64>,
    pub(crate) min_numeric_value: Option<f64>,
    pub(crate) max_numeric_value: Option<f64>,
    pub(crate) numeric_value_step: Option<f64>,
    pub(crate) value: Option<SharedString>,
    pub(crate) placeholder: Option<SharedString>,
    pub(crate) orientation: Option<accesskit::Orientation>,
    pub(crate) level: Option<usize>,
    pub(crate) position_in_set: Option<usize>,
    pub(crate) size_of_set: Option<usize>,
    pub(crate) row_index: Option<usize>,
    pub(crate) column_index: Option<usize>,
    pub(crate) row_count: Option<usize>,
    pub(crate) column_count: Option<usize>,
    pub(crate) control_click: Option<u16>,
    pub(crate) pressable: bool,
    pub(crate) disabled: bool,
    pub(crate) busy: bool,
}

/// The interactivity struct. Powers all of the general-purpose
/// interactivity in the `Div` element.
pub struct Interactivity {
    /// The element ID of the element. In id is required to support a stateful subset of the interactivity such as on_click.
    pub element_id: Option<ElementId>,
    /// Whether the element was clicked. This will only be present after layout.
    pub active: Option<bool>,
    /// Whether the element was hovered. This will only be present after paint if an hitbox
    /// was created for the interactive element.
    pub hovered: Option<bool>,
    pub(crate) tooltip_id: Option<TooltipId>,
    pub(crate) content_size: Size<Pixels>,
    pub(crate) key_context: Option<KeyContext>,
    pub(crate) focusable: bool,
    pub(crate) tracked_focus_handle: Option<FocusHandle>,
    pub(crate) tracked_scroll_handle: Option<ScrollHandle>,
    pub(crate) scroll_anchor: crate::fast::interactivity::Rare<ScrollAnchor>,
    pub(crate) scroll_offset: Option<Rc<RefCell<Point<Pixels>>>>,
    pub(crate) ongoing_scroll: Option<Rc<RefCell<OngoingScroll>>>,
    pub(crate) group: Option<SharedString>,
    /// The base style of the element, before any modifications are applied
    /// by focus, active, etc.
    pub base_style: Box<StyleRefinement>,
    pub(crate) focus_style: Option<Box<StyleRefinement>>,
    pub(crate) in_focus_style: Option<Box<StyleRefinement>>,
    pub(crate) focus_visible_style: Option<Box<StyleRefinement>>,
    pub(crate) hover_style: Option<Box<StyleRefinement>>,
    pub(crate) group_hover_style: crate::fast::interactivity::Rare<GroupStyle>,
    pub(crate) active_style: Option<Box<StyleRefinement>>,
    pub(crate) group_active_style: crate::fast::interactivity::Rare<GroupStyle>,
    pub(crate) drag_over_styles: crate::fast::interactivity::LazyVec<(
        TypeId,
        Box<dyn Fn(&dyn Any, &mut Window, &mut App) -> StyleRefinement>,
    )>,
    pub(crate) group_drag_over_styles: crate::fast::interactivity::LazyVec<(TypeId, GroupStyle)>,
    /// The scale and turn prepaint drew and hit-tested the element with,
    /// which paint keeps even when a hover or drag over changes the style
    /// in between.
    pub(crate) prepainted_transform: (Option<(f32, f32)>, Option<crate::Radians>),
    pub(crate) scroll_max: Point<Pixels>,
    pub(crate) mouse_down_listeners: crate::fast::interactivity::LazyVec<MouseDownListener>,
    pub(crate) mouse_up_listeners: crate::fast::interactivity::LazyVec<MouseUpListener>,
    pub(crate) mouse_pressure_listeners: crate::fast::interactivity::LazyVec<MousePressureListener>,
    pub(crate) mouse_move_listeners: crate::fast::interactivity::LazyVec<MouseMoveListener>,
    pub(crate) mouse_exit_listeners: crate::fast::interactivity::LazyVec<MouseExitListener>,
    pub(crate) file_drop_exit_listeners: crate::fast::interactivity::LazyVec<FileDropExitListener>,
    pub(crate) scroll_listeners: crate::fast::interactivity::LazyVec<ScrollListener>,
    pub(crate) pinch_listeners: crate::fast::interactivity::LazyVec<PinchListener>,
    pub(crate) back_gesture_listeners: crate::fast::interactivity::LazyVec<BackGestureListener>,
    pub(crate) key_down_listeners: crate::fast::interactivity::LazyVec<KeyDownListener>,
    pub(crate) key_up_listeners: crate::fast::interactivity::LazyVec<KeyUpListener>,
    pub(crate) modifiers_changed_listeners:
        crate::fast::interactivity::LazyVec<ModifiersChangedListener>,
    pub(crate) action_listeners: crate::fast::interactivity::LazyVec<(TypeId, ActionListener)>,
    pub(crate) drop_listeners: crate::fast::interactivity::LazyVec<(TypeId, DropListener)>,
    pub(crate) can_drop_predicate: crate::fast::interactivity::Rare<CanDropPredicate>,
    pub(crate) click_listeners: crate::fast::interactivity::LazyVec<ClickListener>,
    pub(crate) aux_click_listeners: crate::fast::interactivity::LazyVec<ClickListener>,
    pub(crate) drag_listener: crate::fast::interactivity::Rare<DragListener>,
    pub(crate) hover_listener:
        crate::fast::interactivity::Rare<Box<dyn Fn(&bool, &mut Window, &mut App)>>,
    pub(crate) hover_listener_mode: HoverListenerMode,
    pub(crate) tooltip_builder: crate::fast::interactivity::Rare<TooltipBuilder>,
    pub(crate) tooltip_show_delay: Option<Duration>,
    pub(crate) window_control: Option<WindowControlArea>,
    pub(crate) hitbox_behavior: HitboxBehavior,
    pub(crate) tab_index: Option<isize>,
    pub(crate) tab_group: bool,
    pub(crate) tab_stop: bool,

    pub(crate) a11y_action_listeners: crate::fast::interactivity::LazyVec<(
        accesskit::Action,
        crate::window::a11y::A11yActionListener,
    )>,
    pub(crate) a11y_synthetic_children:
        crate::fast::interactivity::Rare<Box<dyn FnOnce(&mut crate::A11ySubtreeBuilder)>>,
    pub(crate) report_active_descendant_focus: bool,
    pub(crate) override_role: Option<accesskit::Role>,
    pub(crate) aria: crate::fast::interactivity::Aria,

    #[cfg(any(feature = "inspector", debug_assertions))]
    pub(crate) source_location: Option<&'static core::panic::Location<'static>>,

    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    pub(crate) debug_selector: Option<String>,
}

impl Interactivity {
    #[inline]
    fn default_tracked() -> Self {
        let mut style = take_div_style_tracked();
        style.present = 0;
        Self::default_with_style(style)
    }

    #[inline]
    fn default_with_style(base_style: Box<StyleRefinement>) -> Self {
        Self {
            element_id: Default::default(),
            active: Default::default(),
            hovered: Default::default(),
            tooltip_id: Default::default(),
            content_size: Default::default(),
            key_context: Default::default(),
            focusable: Default::default(),
            tracked_focus_handle: Default::default(),
            tracked_scroll_handle: Default::default(),
            scroll_anchor: Default::default(),
            scroll_offset: Default::default(),
            ongoing_scroll: Default::default(),
            group: Default::default(),
            base_style,
            focus_style: Default::default(),
            in_focus_style: Default::default(),
            focus_visible_style: Default::default(),
            hover_style: Default::default(),
            group_hover_style: Default::default(),
            active_style: Default::default(),
            group_active_style: Default::default(),
            drag_over_styles: Default::default(),
            group_drag_over_styles: Default::default(),
            prepainted_transform: Default::default(),
            scroll_max: Default::default(),
            mouse_down_listeners: Default::default(),
            mouse_up_listeners: Default::default(),
            mouse_pressure_listeners: Default::default(),
            mouse_move_listeners: Default::default(),
            mouse_exit_listeners: Default::default(),
            file_drop_exit_listeners: Default::default(),
            scroll_listeners: Default::default(),
            pinch_listeners: Default::default(),
            back_gesture_listeners: Default::default(),
            key_down_listeners: Default::default(),
            key_up_listeners: Default::default(),
            modifiers_changed_listeners: Default::default(),
            action_listeners: Default::default(),
            drop_listeners: Default::default(),
            can_drop_predicate: Default::default(),
            click_listeners: Default::default(),
            aux_click_listeners: Default::default(),
            drag_listener: Default::default(),
            hover_listener: Default::default(),
            hover_listener_mode: Default::default(),
            tooltip_builder: Default::default(),
            tooltip_show_delay: Default::default(),
            window_control: Default::default(),
            hitbox_behavior: Default::default(),
            tab_index: Default::default(),
            tab_group: Default::default(),
            tab_stop: Default::default(),
            a11y_action_listeners: Default::default(),
            a11y_synthetic_children: Default::default(),
            report_active_descendant_focus: Default::default(),
            override_role: Default::default(),
            aria: Default::default(),
            #[cfg(any(feature = "inspector", debug_assertions))]
            source_location: Default::default(),
            #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
            debug_selector: Default::default(),
        }
    }
}

impl Default for Interactivity {
    fn default() -> Self {
        Self::default_with_style(take_div_style())
    }
}

impl Interactivity {
    fn can_cache_style(&self, global_id: Option<&GlobalElementId>) -> bool {
        self.focus_style.is_none()
            && self.in_focus_style.is_none()
            && self.focus_visible_style.is_none()
            && (global_id.is_none() || self.hover_style.is_none())
            && self.group_hover_style.is_none()
            && self.active_style.is_none()
            && self.group_active_style.is_none()
            && self.drag_over_styles.is_empty()
            && self.group_drag_over_styles.is_empty()
            && self.can_drop_predicate.is_none()
    }

    /// Layout this element according to this interactivity state's configured styles
    pub fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(Style, &mut Window, &mut App) -> LayoutId,
    ) -> LayoutId {
        self.request_layout_internal(
            global_id,
            inspector_id,
            window,
            cx,
            |style, _, _, _, window, cx| f(style, window, cx),
        )
    }

    fn request_layout_internal(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(
            Style,
            Option<&RefCell<Point<Pixels>>>,
            Option<Size<Pixels>>,
            Option<&ScrollHandle>,
            &mut Window,
            &mut App,
        ) -> LayoutId,
    ) -> LayoutId {
        #[cfg(any(feature = "inspector", debug_assertions))]
        window.with_inspector_state(
            _inspector_id,
            cx,
            |inspector_state: &mut Option<DivInspectorState>, _window| {
                if let Some(inspector_state) = inspector_state {
                    self.base_style = inspector_state.base_style.clone();
                } else {
                    let mut base_style = self.base_style.clone();
                    base_style.present = STYLE_MASK_ALL;
                    *inspector_state = Some(DivInspectorState {
                        base_style,
                        bounds: Default::default(),
                        content_size: Default::default(),
                    })
                }
            },
        );

        window.with_optional_state_mut::<InteractiveElementState, _>(
            global_id,
            |mut element_state, window| {
                if let Some(element_state) = element_state.as_ref()
                    && cx.has_active_drag()
                {
                    if let Some(pending_mouse_down) = element_state.pending_mouse_down.as_ref() {
                        *pending_mouse_down.borrow_mut() = None;
                    }
                    if let Some(clicked_state) = element_state.clicked_state.as_ref() {
                        *clicked_state.borrow_mut() = ElementClickedState::default();
                    }
                }

                // Ensure we store a focus handle in our element state if we're focusable.
                // If there's an explicit focus handle we're tracking, use that. Otherwise
                // create a new handle and store it in the element state, which lives for as
                // as frames contain an element with this id.
                if self.focusable
                    && self.tracked_focus_handle.is_none()
                    && let Some(element_state) = element_state.as_mut()
                {
                    let mut handle = element_state
                        .focus_handle
                        .get_or_insert_with(|| cx.focus_handle())
                        .clone()
                        .tab_stop(self.tab_stop);

                    if let Some(index) = self.tab_index {
                        handle = handle.tab_index(index);
                    }

                    self.tracked_focus_handle = Some(handle);
                }

                if let Some(scroll_handle) = self.tracked_scroll_handle.as_ref() {
                    let scroll_handle_state = scroll_handle.0.borrow();
                    crate::fast::dependencies::note_state_read(cx, &scroll_handle_state.version);
                    self.scroll_offset = Some(scroll_handle_state.offset.clone());
                    self.ongoing_scroll = Some(scroll_handle_state.ongoing_scroll.clone());
                } else if (self.base_style.overflow.x == Some(Overflow::Scroll)
                    || self.base_style.overflow.y == Some(Overflow::Scroll))
                    && let Some(element_state) = element_state.as_mut()
                {
                    self.scroll_offset = Some(
                        element_state
                            .scroll_offset
                            .get_or_insert_with(Rc::default)
                            .clone(),
                    );
                    self.ongoing_scroll = Some(
                        element_state
                            .ongoing_scroll
                            .get_or_insert_with(|| Rc::new(RefCell::new(OngoingScroll::default())))
                            .clone(),
                    );
                }

                let last_scroll_viewport = element_state
                    .as_ref()
                    .and_then(|state| state.last_scroll_viewport);
                let style = self.compute_style_internal(None, element_state.as_deref(), window, cx);
                f(
                    style,
                    self.scroll_offset.as_deref(),
                    last_scroll_viewport,
                    self.tracked_scroll_handle.as_ref(),
                    window,
                    cx,
                )
            },
        )
    }

    /// Commit the bounds of this element according to this interactivity state's configured styles.
    pub fn prepaint<R>(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        content_size: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&Style, Point<Pixels>, Option<Hitbox>, &mut Window, &mut App) -> R,
    ) -> R {
        self.prepaint_with_style(
            None,
            global_id,
            _inspector_id,
            bounds,
            content_size,
            window,
            cx,
            f,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn prepaint_with_style<R>(
        &mut self,
        cached: Option<&Style>,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        content_size: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&Style, Point<Pixels>, Option<Hitbox>, &mut Window, &mut App) -> R,
    ) -> R {
        self.content_size = content_size;

        #[cfg(any(feature = "inspector", debug_assertions))]
        window.with_inspector_state(
            _inspector_id,
            cx,
            |inspector_state: &mut Option<DivInspectorState>, _window| {
                if let Some(inspector_state) = inspector_state {
                    inspector_state.bounds = bounds;
                    inspector_state.content_size = content_size;
                }
            },
        );

        if let Some(focus_handle) = self.tracked_focus_handle.as_ref() {
            window.set_focus_handle(focus_handle, cx);

            if window.a11y.is_active() {
                if let Some(global_id) = global_id {
                    let node_id = global_id.accesskit_node_id();
                    window.a11y.set_focusable(node_id, focus_handle.id);
                    if focus_handle.is_focused(window) {
                        window.a11y.set_focus(node_id);
                    }
                } else if focus_handle.is_focused(window) {
                    // Focusable, but with no element id it can't have an
                    // accessibility node, so screen readers fall back to the
                    // whole window.
                    window
                        .a11y
                        .note_focus_without_node(focus_handle.id, "it has no element id");
                }
            }
        }

        if self.report_active_descendant_focus && window.a11y.is_active() {
            if let Some(global_id) = global_id {
                window
                    .a11y
                    .set_active_descendant(global_id.accesskit_node_id());
            }
        }
        window.with_optional_state_mut::<InteractiveElementState, _>(
            global_id,
            |mut element_state, window| {
                let computed;
                let style = match cached {
                    Some(style) if !cx.has_active_drag() => style,
                    _ => {
                        computed =
                            self.compute_style_internal(None, element_state.as_deref(), window, cx);
                        &computed
                    }
                };

                if let Some(element_state) = element_state.as_mut() {
                    if self.scroll_offset.is_some() {
                        element_state.last_scroll_viewport = Some(bounds.size);
                    }
                    self.active = Some(
                        element_state
                            .clicked_state
                            .as_ref()
                            .is_some_and(|state| state.borrow().element),
                    );
                    if self.hover_style.is_some() || self.group_hover_style.is_some() {
                        element_state
                            .hover_state
                            .get_or_insert_with(Default::default);
                    }
                    if !self.drag_over_styles.is_empty() || !self.group_drag_over_styles.is_empty()
                    {
                        let drag_over_state = element_state
                            .drag_over_state
                            .get_or_insert_with(Default::default);
                        if !cx.has_active_drag() {
                            drag_over_state.set(DragOverState::default());
                        }
                    }
                    if let Some(active_tooltip) = element_state.active_tooltip.as_ref() {
                        if self.tooltip_builder.is_some() {
                            self.tooltip_id = set_tooltip_on_window(active_tooltip, window);
                        } else {
                            // If there is no longer a tooltip builder, remove the active tooltip.
                            if let Some(long_press_tooltip_active) =
                                element_state.long_press_tooltip_active.as_ref()
                            {
                                long_press_tooltip_active.set(false);
                            }
                            element_state.active_tooltip.take();
                        }
                    }
                }

                let scale = style.scale_per_axis();
                self.prepainted_transform = (Some(scale), style.rotation);
                let transform = window.push_transform(bounds.center(), scale, style.rotation);
                let output = window.with_text_style(style.text_style().cloned(), |window| {
                    window.with_content_mask(
                        style.overflow_mask(bounds, window.current_rem_size()),
                        |window| {
                            let hitbox = if self.should_insert_hitbox(style, window, cx) {
                                Some(window.insert_hitbox(bounds, self.hitbox_behavior))
                            } else {
                                None
                            };

                            let (scroll_offset, scroll_max) =
                                self.clamp_scroll_position(bounds, style, window, cx);
                            self.scroll_max = scroll_max;
                            let children_opacity = window.children_opacity(
                                style.opacity,
                                style.opacity_group || style.glass_surface.is_some(),
                            );
                            window.with_element_opacity(children_opacity, |window| {
                                f(style, scroll_offset, hitbox, window, cx)
                            })
                        },
                    )
                });
                window.pop_transform(transform);
                output
            },
        )
    }

    fn should_insert_hitbox(&self, style: &Style, window: &Window, cx: &App) -> bool {
        self.hitbox_behavior != HitboxBehavior::Normal
            || self.window_control.is_some()
            || style.mouse_cursor.is_some()
            || self.group.is_some()
            || self.scroll_offset.is_some()
            || self.tracked_focus_handle.is_some()
            || self.hover_style.is_some()
            || self.group_hover_style.is_some()
            || self.active_style.is_some()
            || self.group_active_style.is_some()
            || self.hover_listener.is_some()
            || !self.mouse_up_listeners.is_empty()
            || !self.mouse_pressure_listeners.is_empty()
            || !self.mouse_down_listeners.is_empty()
            || !self.mouse_move_listeners.is_empty()
            || !self.mouse_exit_listeners.is_empty()
            || !self.file_drop_exit_listeners.is_empty()
            || !self.click_listeners.is_empty()
            || !self.aux_click_listeners.is_empty()
            || !self.scroll_listeners.is_empty()
            || self.has_pinch_listeners()
            || !self.back_gesture_listeners.is_empty()
            || self.drag_listener.is_some()
            || !self.drop_listeners.is_empty()
            || !self.drag_over_styles.is_empty()
            || !self.group_drag_over_styles.is_empty()
            || self.tooltip_builder.is_some()
            || window.is_inspector_picking(cx)
    }

    fn clamp_scroll_position(
        &self,
        bounds: Bounds<Pixels>,
        style: &Style,
        window: &mut Window,
        _cx: &mut App,
    ) -> (Point<Pixels>, Point<Pixels>) {
        fn round_to_two_decimals(pixels: Pixels) -> Pixels {
            const ROUNDING_FACTOR: f32 = 100.0;
            (pixels * ROUNDING_FACTOR).round() / ROUNDING_FACTOR
        }

        if let Some(scroll_offset) = self.scroll_offset.as_ref() {
            let mut scroll_to_bottom = false;
            if let Some(scroll_handle) = self.tracked_scroll_handle.as_ref() {
                {
                    let mut scroll_handle_state = scroll_handle.0.borrow_mut();
                    scroll_handle_state.overflow = style.overflow;
                    // Scrolling to an item needs this frame's bounds and overflow.
                    // What the handle remembers is from the last frame, and is
                    // empty the first time the element is drawn.
                    scroll_handle_state.bounds = bounds;
                    scroll_to_bottom = mem::take(&mut scroll_handle_state.scroll_to_bottom);
                }
                scroll_handle.scroll_to_active_item();
            }
            let tracked_scroll_handle = self
                .tracked_scroll_handle
                .as_ref()
                .map(|handle| handle.0.borrow_mut());

            let padding = window.element_padding();
            let padding_size = size(padding.left + padding.right, padding.top + padding.bottom);
            // The floating point values produced by Taffy and ours often vary
            // slightly after ~5 decimal places. This can lead to cases where after
            // subtracting these, the container becomes scrollable for less than
            // 0.00000x pixels. As we generally don't benefit from a precision that
            // high for the maximum scroll, we round the scroll max to 2 decimal
            // places here.
            let padded_content_size = self.content_size + padding_size;
            let scroll_max = Point::from(padded_content_size - bounds.size)
                .map(round_to_two_decimals)
                .max(&Default::default());
            // Clamp scroll offset in case scroll max is smaller now (e.g., if children
            // were removed or the bounds became larger).
            let mut scroll_offset = scroll_offset.borrow_mut();

            scroll_offset.x = scroll_offset.x.clamp(-scroll_max.x, px(0.));
            if scroll_to_bottom {
                scroll_offset.y = -scroll_max.y;
            } else {
                scroll_offset.y = scroll_offset.y.clamp(-scroll_max.y, px(0.));
            }

            if let Some(mut scroll_handle_state) = tracked_scroll_handle {
                scroll_handle_state.max_offset = scroll_max;
                scroll_handle_state.bounds = bounds;
            }

            (*scroll_offset, scroll_max)
        } else {
            (Point::default(), Point::default())
        }
    }

    /// Paint this element according to this interactivity state's configured styles
    /// and bind the element's mouse and keyboard events.
    ///
    /// content_size is the size of the content of the element, which may be larger than the
    /// element's bounds if the element is scrollable.
    ///
    /// the final computed style will be passed to the provided function, along
    /// with the current scroll offset
    pub fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        hitbox: Option<&Hitbox>,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&Style, &mut Window, &mut App),
    ) {
        self.paint_with_style(
            None,
            global_id,
            _inspector_id,
            bounds,
            hitbox,
            window,
            cx,
            f,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_with_style(
        &mut self,
        cached: Option<&Style>,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        hitbox: Option<&Hitbox>,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&Style, &mut Window, &mut App),
    ) {
        self.hovered = hitbox.map(|hitbox| hitbox.is_hovered(window));
        window.with_optional_state_mut::<InteractiveElementState, _>(
            global_id,
            |mut element_state, window| {
                let computed;
                let style = match cached {
                    Some(style)
                        if !cx.has_active_drag()
                            && (self.hover_style.is_none() || self.hovered != Some(true)) =>
                    {
                        style
                    }
                    _ => {
                        computed = self.compute_style_internal(
                            hitbox,
                            element_state.as_deref(),
                            window,
                            cx,
                        );
                        &computed
                    }
                };

                #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
                if let Some(debug_selector) = &self.debug_selector {
                    window
                        .next_frame
                        .record_debug_bounds(debug_selector.clone(), bounds);
                }

                self.paint_hover_group_handler(window, cx);

                if style.visibility == Visibility::Hidden {
                    return;
                }

                let mut tab_group = None;
                if self.tab_group {
                    tab_group = self.tab_index;
                }

                let (scale, rotation) = self.prepainted_transform;
                let transform =
                    window.push_transform(bounds.center(), scale.unwrap_or((1., 1.)), rotation);
                let glass_id = global_id.map(GlobalElementId::path_hash);
                window.with_opacity_or_glass_surface(glass_id, &style, bounds, |window| {
                    style.paint(bounds, window, cx, |window: &mut Window, cx: &mut App| {
                        if window.fast_layers.painting.is_some()
                            && let Some(hitbox) = hitbox
                            && let Some(hover) = self.hover_style.as_ref()
                            && let Some(state) = element_state
                                .as_ref()
                                .and_then(|state| state.hover_state.as_ref())
                            && self.can_cache_style(None)
                            && style.box_shadow.is_empty()
                            && window.element_opacity() == 1.
                            && let Some(normal) = self
                                .base_style
                                .background
                                .as_ref()
                                .and_then(crate::Fill::color)
                            && let Some(highlight) =
                                hover.background.as_ref().and_then(crate::Fill::color)
                            && **hover == StyleRefinement::default().bg(highlight)
                        {
                            crate::fast::layers::lists::note_hover_fill(
                                window, hitbox, normal, highlight, state,
                            );
                        }
                        window.with_text_style(style.text_style().cloned(), |window| {
                            window.with_content_mask(
                                style.overflow_mask(bounds, window.current_rem_size()),
                                |window| {
                                    window.with_tab_group(tab_group, |window| {
                                        // Register the container's own focus handle *inside* its
                                        // tab group, so that focusing the container and then
                                        // calling `focus_next` descends into this group's first
                                        // item. Inserting it before `with_tab_group` would give the
                                        // container a shallower tab path than its children; with
                                        // sibling groups every container would then sort ahead of
                                        // every item, and `focus_next` from a container would jump
                                        // to the first item in the whole window instead of its own.
                                        if let Some(focus_handle) = &self.tracked_focus_handle {
                                            window.next_frame.tab_stops.insert(focus_handle);
                                        }
                                        if let Some(hitbox) = hitbox {
                                            #[cfg(debug_assertions)]
                                            self.paint_debug_info(
                                                global_id, hitbox, style, window, cx,
                                            );

                                            if let Some(drag) = cx.active_drag.as_ref() {
                                                if let Some(mouse_cursor) = drag.cursor_style {
                                                    window.set_window_cursor_style(mouse_cursor);
                                                }
                                            } else {
                                                if let Some(mouse_cursor) = style.mouse_cursor {
                                                    window.set_cursor_style(mouse_cursor, hitbox);
                                                }
                                            }

                                            if let Some(group) = self.group.clone() {
                                                GroupHitboxes::push(group, hitbox.id, cx);
                                            }

                                            if let Some(area) = self.window_control {
                                                window.insert_window_control_hitbox(
                                                    area,
                                                    hitbox.clone(),
                                                );
                                            }

                                            self.paint_mouse_listeners(
                                                hitbox,
                                                element_state.as_deref_mut(),
                                                window,
                                                cx,
                                            );
                                            self.paint_scroll_listener(hitbox, style, window, cx);
                                        }

                                        self.paint_keyboard_listeners(window, cx);

                                        if window.a11y.is_active() {
                                            if let Some(global_id) = global_id {
                                                if !self.a11y_action_listeners.is_empty() {
                                                    let node_id = global_id.accesskit_node_id();
                                                    for (action, listener) in
                                                        self.a11y_action_listeners.drain(..)
                                                    {
                                                        window.on_a11y_action(
                                                            node_id, action, listener,
                                                        );
                                                    }
                                                }
                                            }
                                        }

                                        f(style, window, cx);

                                        if let Some(_hitbox) = hitbox {
                                            #[cfg(any(feature = "inspector", debug_assertions))]
                                            window.insert_inspector_hitbox(
                                                _hitbox.id,
                                                _inspector_id,
                                                cx,
                                            );

                                            if let Some(group) = self.group.as_ref() {
                                                GroupHitboxes::pop(group, cx);
                                            }
                                        }
                                    })
                                },
                            );
                        });
                    });
                });
                window.pop_transform(transform);
            },
        );
    }

    #[cfg(debug_assertions)]
    fn paint_debug_info(
        &self,
        global_id: Option<&GlobalElementId>,
        hitbox: &Hitbox,
        style: &Style,
        window: &mut Window,
        cx: &mut App,
    ) {
        use crate::{BorderStyle, TextAlign};

        if let Some(global_id) = global_id
            && (style.debug || style.debug_below || cx.has_global::<crate::DebugBelow>())
            && hitbox.is_hovered(window)
        {
            const FONT_SIZE: crate::Pixels = crate::Pixels(10.);
            let element_id = format!("{global_id:?}");
            let str_len = element_id.len();

            let render_debug_text = |window: &mut Window| {
                if let Some(text) = window
                    .text_system()
                    .shape_text(
                        element_id.into(),
                        FONT_SIZE,
                        &[window.text_style().to_run(str_len)],
                        None,
                        None,
                    )
                    .ok()
                    .and_then(|mut text| text.pop())
                {
                    text.paint(hitbox.origin, FONT_SIZE, TextAlign::Left, None, window, cx)
                        .ok();

                    let text_bounds = crate::Bounds {
                        origin: hitbox.origin,
                        size: text.size(FONT_SIZE),
                    };
                    if let Some(source_location) = self.source_location
                        && text_bounds.contains(&window.mouse_position())
                        && window.modifiers().secondary(cx)
                    {
                        let secondary_held = window.modifiers().secondary(cx);
                        window.on_key_event({
                            move |e: &crate::ModifiersChangedEvent, _phase, window, cx| {
                                if e.modifiers.secondary(cx) != secondary_held
                                    && text_bounds.contains(&window.mouse_position())
                                {
                                    window.refresh();
                                }
                            }
                        });

                        let was_hovered = hitbox.is_hovered(window);
                        let current_view = window.current_view();
                        let subtrees = crate::fast::retained::enclosing_retained_subtrees(window);
                        window.on_mouse_event({
                            let hitbox = hitbox.clone();
                            move |_: &MouseMoveEvent, phase, window, cx| {
                                if phase == DispatchPhase::Capture {
                                    let hovered = hitbox.is_hovered(window);
                                    if hovered != was_hovered {
                                        crate::fast::retained::invalidate_retained_subtrees(
                                            window, &subtrees,
                                        );
                                        cx.notify(current_view)
                                    }
                                }
                            }
                        });

                        window.on_mouse_event({
                            let hitbox = hitbox.clone();
                            move |e: &crate::MouseDownEvent, phase, window, cx| {
                                if text_bounds.contains(&e.position)
                                    && phase.capture()
                                    && hitbox.is_hovered(window)
                                {
                                    cx.stop_propagation();
                                    let Ok(dir) = std::env::current_dir() else {
                                        return;
                                    };

                                    eprintln!(
                                        "This element was created at:\n{}:{}:{}",
                                        dir.join(source_location.file()).to_string_lossy(),
                                        source_location.line(),
                                        source_location.column()
                                    );
                                }
                            }
                        });
                        window.paint_quad(crate::outline(
                            crate::Bounds {
                                origin: hitbox.origin
                                    + crate::point(crate::px(0.), FONT_SIZE - px(2.)),
                                size: crate::Size {
                                    width: text_bounds.size.width,
                                    height: crate::px(1.),
                                },
                            },
                            crate::red(),
                            BorderStyle::default(),
                        ))
                    }
                }
            };

            window.with_text_style(
                Some(crate::TextStyleRefinement {
                    color: Some(crate::red()),
                    line_height: Some(FONT_SIZE.into()),
                    background_color: Some(crate::white()),
                    ..Default::default()
                }),
                render_debug_text,
            )
        }
    }

    fn paint_mouse_listeners(
        &mut self,
        hitbox: &Hitbox,
        element_state: Option<&mut InteractiveElementState>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let is_focused = self
            .tracked_focus_handle
            .as_ref()
            .map(|handle| handle.is_focused(window))
            .unwrap_or(false);

        // If this element can be focused, register a mouse down listener
        // that will automatically transfer focus when hitting the element.
        // This behavior can be suppressed by using `cx.prevent_default()`.
        if let Some(focus_handle) = self.tracked_focus_handle.clone() {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && hitbox.is_hovered(window)
                    && !window.default_prevented()
                {
                    window.focus(&focus_handle, cx);
                    // If there is a parent that is also focusable, prevent it
                    // from transferring focus because we already did so.
                    window.prevent_default();
                }
            });
        }

        for listener in self.mouse_down_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.mouse_up_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.mouse_pressure_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &MousePressureEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.mouse_move_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.mouse_exit_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.file_drop_exit_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &FileDropEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.scroll_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.pinch_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        for listener in self.back_gesture_listeners.drain(..) {
            let hitbox = hitbox.clone();
            window.on_mouse_event(move |event: &BackGestureEvent, phase, window, cx| {
                listener(event, phase, &hitbox, window, cx);
            })
        }

        let hover_state = self.hover_style.as_ref().and_then(|_| {
            element_state
                .as_ref()
                .and_then(|state| state.hover_state.clone())
        });
        crate::fast::pointer::note_painted_hover(&hover_state, false, &hitbox.id, window);
        if let Some(hover_state) = hover_state {
            let hitbox_id = hitbox.id;
            let current_view = window.current_view();
            let subtrees = crate::fast::retained::enclosing_retained_subtrees(window);

            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let hovered = hitbox_id.is_hovered(window);
                if hovered != hover_state.borrow().element {
                    hover_state.borrow_mut().element = hovered;
                    crate::fast::retained::invalidate_retained_subtrees(window, &subtrees);
                    cx.notify(current_view);
                }
            });
        }

        if let Some(group_hover) = self.group_hover_style.as_ref() {
            if let Some(group_hitbox_id) = GroupHitboxes::get(&group_hover.group, cx) {
                let hover_state = element_state
                    .as_ref()
                    .and_then(|element| element.hover_state.as_ref())
                    .cloned();
                crate::fast::pointer::note_painted_hover(
                    &hover_state,
                    true,
                    &group_hitbox_id,
                    window,
                );
                let current_view = window.current_view();
                let subtrees = crate::fast::retained::enclosing_retained_subtrees(window);

                window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                    let group_hovered = group_hitbox_id.is_hovered(window);
                    let was_group_hovered = hover_state
                        .as_ref()
                        .is_some_and(|state| state.borrow().group);
                    if phase == DispatchPhase::Capture && group_hovered != was_group_hovered {
                        if let Some(hover_state) = &hover_state {
                            hover_state.borrow_mut().group = group_hovered;
                            crate::fast::retained::invalidate_retained_subtrees(window, &subtrees);
                            cx.notify(current_view);
                        }
                    }
                });
            }
        }

        if let Some(drag_over_state) = element_state
            .as_ref()
            .and_then(|state| state.drag_over_state.clone())
            .filter(|_| cx.has_active_drag())
        {
            let hitbox = hitbox.clone();
            let element_types = self
                .drag_over_styles
                .iter()
                .map(|(state_type, _)| *state_type)
                .collect::<SmallVec<[TypeId; 1]>>();
            let groups = self
                .group_drag_over_styles
                .iter()
                .map(|(state_type, group_style)| {
                    (*state_type, GroupHitboxes::get(&group_style.group, cx))
                })
                .collect::<SmallVec<[(TypeId, Option<HitboxId>); 1]>>();
            let current_view = window.current_view();
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let Some(drag) = cx.active_drag.as_ref() else {
                    return;
                };
                let dragged_type = drag.value.as_ref().type_id();
                let mut next = DragOverState {
                    element: element_types.contains(&dragged_type) && hitbox.is_hovered(window),
                    groups: 0,
                };
                for (index, (state_type, group_hitbox_id)) in groups.iter().enumerate() {
                    if *state_type == dragged_type
                        && group_hitbox_id.is_some_and(|id| id.is_hovered(window))
                    {
                        next.add_group(index);
                    }
                }
                if drag_over_state.replace(next) != next {
                    cx.notify(current_view);
                }
            });
        }

        let mut drag_listener = mem::take(&mut self.drag_listener);
        let drop_listeners = mem::take(&mut self.drop_listeners);
        let click_listeners = mem::take(&mut self.click_listeners);
        let aux_click_listeners = mem::take(&mut self.aux_click_listeners);
        let can_drop_predicate = mem::take(&mut self.can_drop_predicate);

        if !drop_listeners.is_empty() {
            let hitbox = hitbox.clone();
            window.on_mouse_event({
                move |_: &MouseUpEvent, phase, window, cx| {
                    if let Some(drag) = &cx.active_drag
                        && phase == DispatchPhase::Bubble
                        && hitbox.is_hovered(window)
                    {
                        let drag_state_type = drag.value.as_ref().type_id();
                        for (drop_state_type, listener) in &drop_listeners {
                            if *drop_state_type == drag_state_type {
                                let drag = cx
                                    .active_drag
                                    .take()
                                    .expect("checked for type drag state type above");

                                let mut can_drop = true;
                                if let Some(predicate) = &can_drop_predicate {
                                    can_drop = predicate(drag.value.as_ref(), window, cx);
                                }

                                if can_drop {
                                    listener(drag.value.as_ref(), window, cx);
                                    window.refresh();
                                    cx.stop_propagation();
                                }
                            }
                        }
                    }
                }
            });
        }

        if let Some(element_state) = element_state {
            if !click_listeners.is_empty()
                || !aux_click_listeners.is_empty()
                || drag_listener.is_some()
            {
                let control = (!click_listeners.is_empty())
                    .then(|| self.control_click_tag())
                    .flatten();
                let pending_mouse_down = element_state
                    .pending_mouse_down
                    .get_or_insert_with(Default::default)
                    .clone();

                window.on_mouse_event({
                    let pending_mouse_down = pending_mouse_down.clone();
                    let hitbox = hitbox.clone();
                    let has_aux_click_listeners = !aux_click_listeners.is_empty();
                    move |event: &MouseDownEvent, phase, window, _cx| {
                        if phase == DispatchPhase::Bubble
                            && (event.button == MouseButton::Left || has_aux_click_listeners)
                            && hitbox.is_hovered(window)
                        {
                            *pending_mouse_down.borrow_mut() = Some(event.clone());
                            window.control_pressed(control, &pending_mouse_down, event.position);
                            window.refresh();
                        }
                    }
                });

                if drag_listener.is_some() {
                    let clicked_state = element_state
                        .clicked_state
                        .get_or_insert_with(Default::default)
                        .clone();
                    let drag_cursor_style = self.base_style.as_ref().mouse_cursor;
                    let pending_mouse_down = pending_mouse_down.clone();
                    let origin = hitbox.origin;
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            return;
                        }

                        let mut pending_mouse_down = pending_mouse_down.borrow_mut();
                        if let Some(mouse_down) = pending_mouse_down.clone()
                            && !cx.has_active_drag()
                            && (event.position - mouse_down.position).magnitude() > DRAG_THRESHOLD
                            && let Some(listener) = drag_listener.take()
                            && mouse_down.button == MouseButton::Left
                        {
                            *clicked_state.borrow_mut() = ElementClickedState::default();
                            let cursor_offset = event.position - origin;
                            let drag = (listener.render)(
                                listener.value.as_ref(),
                                cursor_offset,
                                window,
                                cx,
                            );
                            let external_payload_source =
                                listener.external_payload.map(|external_payload| {
                                    let value = listener.value.clone();
                                    Box::new(move |window: &mut Window, cx: &mut App| {
                                        external_payload(value.as_ref(), window, cx)
                                    })
                                        as ExternalDragPayloadSource
                                });
                            cx.active_drag = Some(AnyDrag {
                                view: drag,
                                value: listener.value,
                                cursor_offset,
                                cursor_style: drag_cursor_style,
                                external_payload_source,
                                external_payload_over_native_views: listener
                                    .external_payload_over_native_views,
                                source_window: Some(window.window_handle().window_id()),
                            });
                            pending_mouse_down.take();
                            cx.ambient_changed::<crate::fast::dependencies::ambient::ActiveDrag>();
                            window.request_redraw();
                            cx.stop_propagation();
                        }
                    });
                }

                if is_focused {
                    let pending_keyboard_down = element_state
                        .pending_keyboard_down
                        .get_or_insert_with(Default::default)
                        .clone();

                    // Record the focus generation at which an enter/space key
                    // down event happened on this element. The next key up
                    // event will be mapped to a click event if both of the
                    // following are true:
                    // - no other key events happen in between
                    // - the focus generation is the same (implying focus did not move)
                    //
                    // This design avoids an ABA problem that happens if you
                    // store the focus handle that registered the keypress.
                    window.on_key_event({
                        let pending_keyboard_down = pending_keyboard_down.clone();
                        move |event: &KeyDownEvent, phase, window, _cx| {
                            if phase.bubble() && !window.default_prevented() {
                                let stroke = &event.keystroke;
                                let is_activation_key = (stroke.key.eq("enter")
                                    || stroke.key.eq("space"))
                                    && !stroke.modifiers.modified();
                                *pending_keyboard_down.borrow_mut() =
                                    is_activation_key.then_some(window.focus_generation);
                            }
                        }
                    });

                    // Press enter, space to trigger click, when the element is focused.
                    window.on_key_event({
                        let click_listeners = click_listeners.clone();
                        let hitbox = hitbox.clone();
                        move |event: &KeyUpEvent, phase, window, cx| {
                            if phase.bubble() && !window.default_prevented() {
                                let stroke = &event.keystroke;
                                let keyboard_button = if stroke.key.eq("enter") {
                                    Some(KeyboardButton::Enter)
                                } else if stroke.key.eq("space") {
                                    Some(KeyboardButton::Space)
                                } else {
                                    None
                                };

                                if let Some(button) = keyboard_button
                                    && !stroke.modifiers.modified()
                                {
                                    let pending =
                                        std::mem::take(&mut *pending_keyboard_down.borrow_mut());
                                    if pending != Some(window.focus_generation) {
                                        return;
                                    }

                                    let click_event = ClickEvent::Keyboard(KeyboardClickEvent {
                                        button,
                                        bounds: hitbox.bounds,
                                    });

                                    for listener in &click_listeners {
                                        listener(&click_event, window, cx);
                                    }
                                } else {
                                    // Releasing any other key mid-press means
                                    // this isn't a clean activation, so cancel
                                    // the pending keydown.
                                    *pending_keyboard_down.borrow_mut() = None;
                                }
                            }
                        }
                    });
                }

                window.on_mouse_event({
                    let mut captured_mouse_down = None;
                    let hitbox = hitbox.clone();
                    move |event: &MouseUpEvent, phase, window, cx| match phase {
                        // Clear the pending mouse down during the capture phase,
                        // so that it happens even if another event handler stops
                        // propagation.
                        DispatchPhase::Capture => {
                            let mut pending = pending_mouse_down.borrow_mut();
                            if pending.is_some() && hitbox.is_hovered(window) {
                                captured_mouse_down = pending.take();
                                window.control_released(control, &pending_mouse_down, false);
                                window.refresh();
                            } else if pending.is_some() {
                                // Clear the pending mouse down event (without firing click handlers)
                                // if the hitbox is not being hovered.
                                // This avoids dragging elements that changed their position
                                // immediately after being clicked.
                                // See https://github.com/zed-industries/zed/issues/24600 for more details
                                pending.take();
                                window.refresh();
                            }
                        }
                        // Fire click handlers during the bubble phase.
                        DispatchPhase::Bubble => {
                            if let Some(mouse_down) = captured_mouse_down.take() {
                                let btn = mouse_down.button;

                                let mouse_click = ClickEvent::Mouse(MouseClickEvent {
                                    down: mouse_down,
                                    up: event.clone(),
                                });

                                match btn {
                                    MouseButton::Left => {
                                        for listener in &click_listeners {
                                            listener(&mouse_click, window, cx);
                                        }
                                        window.control_released(control, &pending_mouse_down, true);
                                    }
                                    _ => {
                                        for listener in &aux_click_listeners {
                                            listener(&mouse_click, window, cx);
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
            }

            if let Some(hover_listener) = self.hover_listener.take() {
                let was_hovered = element_state
                    .hover_listener_state
                    .get_or_insert_with(Default::default)
                    .clone();
                let has_mouse_down = element_state
                    .pending_mouse_down
                    .get_or_insert_with(Default::default)
                    .clone();
                let hover_listener = crate::fast::layers::hover_freeze::track_listener(
                    window,
                    &was_hovered,
                    &has_mouse_down,
                    hover_listener,
                    hitbox,
                    self.hover_listener_mode,
                );
                let hover_listener_state = was_hovered.clone();
                let update_hover = move |is_hovered: bool, window: &mut Window, cx: &mut App| {
                    let mut was_hovered = hover_listener_state.borrow_mut();
                    if is_hovered != *was_hovered {
                        *was_hovered = is_hovered;
                        drop(was_hovered);
                        hover_listener(&is_hovered, window, cx);
                    }
                };
                let hover_listener_mode = self.hover_listener_mode;

                if has_mouse_down.borrow().is_none()
                    && !crate::fast::layers::hover_freeze::holds_listeners(window)
                {
                    let is_hovered =
                        !cx.has_active_drag() && hover_listener_mode.is_hovered(hitbox, window);
                    if is_hovered != *was_hovered.borrow() {
                        let update_hover = update_hover.clone();
                        window.defer(cx, move |window, cx| {
                            update_hover(is_hovered, window, cx);
                        });
                    }
                }

                window.on_mouse_event({
                    let update_hover = update_hover.clone();
                    let hitbox = hitbox.clone();
                    move |_: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble
                            && !crate::fast::layers::hover_freeze::frozen(window)
                        {
                            let is_hovered = has_mouse_down.borrow().is_none()
                                && !cx.has_active_drag()
                                && hover_listener_mode.is_hovered(&hitbox, window);
                            update_hover(is_hovered, window, cx);
                        }
                    }
                });

                // The pointer can leave the window without a final MouseMove, so also
                // clear hover on MouseExited.
                window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        update_hover(false, window, cx);
                    }
                });
            }

            if let Some(tooltip_builder) = self.tooltip_builder.take() {
                let active_tooltip = element_state
                    .active_tooltip
                    .get_or_insert_with(Default::default)
                    .clone();
                let pending_mouse_down = element_state
                    .pending_mouse_down
                    .get_or_insert_with(Default::default)
                    .clone();
                let long_press_tooltip_active = element_state
                    .long_press_tooltip_active
                    .get_or_insert_with(Default::default)
                    .clone();

                let tooltip_is_hoverable = tooltip_builder.hoverable;
                let build_tooltip = Rc::new(move |window: &mut Window, cx: &mut App| {
                    Some(((tooltip_builder.build)(window, cx), tooltip_is_hoverable))
                });
                // Use bounds instead of testing hitbox since this is called during prepaint.
                let check_is_hovered_during_prepaint = Rc::new({
                    let pending_mouse_down = pending_mouse_down.clone();
                    let source_bounds = hitbox.bounds;
                    move |window: &Window| {
                        !window.last_input_was_keyboard()
                            && !window.pointer_exited()
                            && pending_mouse_down.borrow().is_none()
                            && source_bounds.contains(&window.mouse_position())
                    }
                });
                let check_is_hovered = Rc::new({
                    let hitbox = hitbox.clone();
                    move |window: &Window| {
                        pending_mouse_down.borrow().is_none() && hitbox.is_hovered(window)
                    }
                });
                register_tooltip_mouse_handlers(
                    &active_tooltip,
                    self.tooltip_id,
                    build_tooltip,
                    check_is_hovered,
                    check_is_hovered_during_prepaint,
                    long_press_tooltip_active,
                    self.tooltip_show_delay,
                    window,
                );
            }

            // We unconditionally bind both the mouse up and mouse down active state handlers
            // Because we might not get a chance to render a frame before the mouse up event arrives.
            let active_state = element_state
                .clicked_state
                .get_or_insert_with(Default::default)
                .clone();

            {
                let active_state = active_state.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _cx| {
                    if phase == DispatchPhase::Capture && active_state.borrow().is_clicked() {
                        *active_state.borrow_mut() = ElementClickedState::default();
                        window.refresh();
                    }
                });
            }

            {
                let active_group_hitbox = self
                    .group_active_style
                    .as_ref()
                    .and_then(|group_active| GroupHitboxes::get(&group_active.group, cx));
                let hitbox = hitbox.clone();
                window.on_mouse_event(move |_: &MouseDownEvent, phase, window, _cx| {
                    if phase == DispatchPhase::Bubble && !window.default_prevented() {
                        let group_hovered = active_group_hitbox
                            .is_some_and(|group_hitbox_id| group_hitbox_id.is_hovered(window));
                        let element_hovered = hitbox.is_hovered(window);
                        if group_hovered || element_hovered {
                            *active_state.borrow_mut() = ElementClickedState {
                                group: group_hovered,
                                element: element_hovered,
                            };
                            window.refresh();
                        }
                    }
                });
            }
        }
    }

    fn paint_keyboard_listeners(&mut self, window: &mut Window, _cx: &mut App) {
        let key_down_listeners = mem::take(&mut self.key_down_listeners);
        let key_up_listeners = mem::take(&mut self.key_up_listeners);
        let modifiers_changed_listeners = mem::take(&mut self.modifiers_changed_listeners);
        let action_listeners = mem::take(&mut self.action_listeners);
        if let Some(context) = self.key_context.clone() {
            window.set_key_context(context);
        }

        for listener in key_down_listeners {
            window.on_key_event(move |event: &KeyDownEvent, phase, window, cx| {
                listener(event, phase, window, cx);
            })
        }

        for listener in key_up_listeners {
            window.on_key_event(move |event: &KeyUpEvent, phase, window, cx| {
                listener(event, phase, window, cx);
            })
        }

        for listener in modifiers_changed_listeners {
            window.on_modifiers_changed(move |event: &ModifiersChangedEvent, window, cx| {
                listener(event, window, cx);
            })
        }

        for (action_type, listener) in action_listeners {
            window.on_action(action_type, listener)
        }
    }

    fn paint_hover_group_handler(&self, window: &mut Window, cx: &mut App) {
        let group_hitbox = self
            .group_hover_style
            .as_ref()
            .and_then(|group_hover| GroupHitboxes::get(&group_hover.group, cx));

        if let Some(group_hitbox) = group_hitbox {
            let was_hovered = group_hitbox.is_hovered(window);
            let current_view = window.current_view();
            let subtrees = crate::fast::retained::enclosing_retained_subtrees(window);
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                let hovered = group_hitbox.is_hovered(window);
                if phase == DispatchPhase::Capture && hovered != was_hovered {
                    crate::fast::retained::invalidate_retained_subtrees(window, &subtrees);
                    cx.notify(current_view);
                }
            });
        }
    }

    fn paint_scroll_listener(
        &self,
        hitbox: &Hitbox,
        style: &Style,
        window: &mut Window,
        _cx: &mut App,
    ) {
        if let Some(scroll_offset) = self.scroll_offset.clone() {
            let ongoing_scroll = self.ongoing_scroll.clone();
            let overflow = style.overflow;
            let allow_concurrent_scroll = style.allow_concurrent_scroll;
            let restrict_scroll_to_axis = style.restrict_scroll_to_axis;
            let line_height = window.line_height();
            let scroll_max = self.scroll_max;
            let hitbox = hitbox.clone();
            let current_view = window.current_view();
            let subtrees = crate::fast::retained::enclosing_retained_subtrees(window);
            let fast_container = crate::fast::layers::invalidate::painted_container(window, self);
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                    let mut scroll_offset = scroll_offset.borrow_mut();
                    let old_scroll_offset = *scroll_offset;
                    let mut delta = event.delta.pixel_delta(line_height);

                    if restrict_scroll_to_axis
                        && event.delta.precise()
                        && let Some(ongoing_scroll) = &ongoing_scroll
                    {
                        ongoing_scroll.borrow_mut().filter(
                            &mut delta,
                            event.touch_phase,
                            cx.background_executor().now(),
                        );
                    }

                    let mut delta_x = match overflow.x {
                        Overflow::Scroll if !delta.x.is_zero() => delta.x,
                        Overflow::Scroll
                            if !restrict_scroll_to_axis && overflow.y != Overflow::Scroll =>
                        {
                            delta.y
                        }
                        _ => Pixels::ZERO,
                    };
                    let mut delta_y = match overflow.y {
                        Overflow::Scroll if !delta.y.is_zero() => delta.y,
                        Overflow::Scroll
                            if !restrict_scroll_to_axis && overflow.x != Overflow::Scroll =>
                        {
                            delta.x
                        }
                        _ => Pixels::ZERO,
                    };
                    if !allow_concurrent_scroll && !delta_x.is_zero() && !delta_y.is_zero() {
                        if delta_x.abs() > delta_y.abs() {
                            delta_y = Pixels::ZERO;
                        } else {
                            delta_x = Pixels::ZERO;
                        }
                    }
                    let layout_pending = window.invalidator.is_dirty()
                        || !window.next_frame_callbacks.borrow().is_empty();
                    if !layout_pending
                        && scroll_is_settled(old_scroll_offset, point(delta_x, delta_y), scroll_max)
                    {
                        return;
                    }
                    scroll_offset.y += delta_y;
                    scroll_offset.x += delta_x;
                    if *scroll_offset != old_scroll_offset {
                        crate::fast::retained::invalidate_retained_subtrees(window, &subtrees);
                        crate::fast::layers::invalidate::note_scrolled(
                            window,
                            &fast_container,
                            *scroll_offset,
                            scroll_max,
                        );
                        cx.notify(current_view);
                    }
                }
            });
        }
    }

    /// Compute the visual style for this element, based on the current bounds and the element's state.
    pub fn compute_style(
        &self,
        global_id: Option<&GlobalElementId>,
        hitbox: Option<&Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) -> Style {
        window.with_optional_state_mut(global_id, |element_state, window| {
            self.compute_style_internal(hitbox, element_state.as_deref(), window, cx)
        })
    }

    fn compute_style_internal(
        &self,
        hitbox: Option<&Hitbox>,
        element_state: Option<&InteractiveElementState>,
        window: &mut Window,
        cx: &mut App,
    ) -> Style {
        let mut style = Style::default();
        style.refine(&self.base_style);

        if let Some(focus_handle) = self.tracked_focus_handle.as_ref() {
            if let Some(in_focus_style) = self.in_focus_style.as_ref()
                && focus_handle.within_focused(window, cx)
            {
                style.refine(in_focus_style);
            }

            if let Some(focus_style) = self.focus_style.as_ref()
                && focus_handle.is_focused(window)
            {
                style.refine(focus_style);
            }

            if let Some(focus_visible_style) = self.focus_visible_style.as_ref()
                && focus_handle.is_focused(window)
                && window.last_input_was_keyboard()
            {
                style.refine(focus_visible_style);
            }
        }

        if !cx.has_active_drag() {
            if let Some(group_hover) = self.group_hover_style.as_ref() {
                let is_group_hovered =
                    if let Some(group_hitbox_id) = GroupHitboxes::get(&group_hover.group, cx) {
                        !window.last_input_was_touch() && group_hitbox_id.is_hovered(window)
                    } else if let Some(element_state) = element_state {
                        !window.last_input_was_touch()
                            && element_state
                                .hover_state
                                .as_ref()
                                .map(|state| state.borrow().group)
                                .unwrap_or(false)
                    } else {
                        false
                    };

                if is_group_hovered {
                    style.refine(&group_hover.style);
                }
            }

            if let Some(hover_style) = self.hover_style.as_ref() {
                let is_hovered = if let Some(hitbox) = hitbox {
                    !window.last_input_was_touch() && hitbox.is_hovered(window)
                } else if let Some(element_state) = element_state {
                    !window.last_input_was_touch()
                        && element_state
                            .hover_state
                            .as_ref()
                            .map(|state| state.borrow().element)
                            .unwrap_or(false)
                } else {
                    false
                };

                if is_hovered {
                    style.refine(hover_style);
                }
            }
        }

        let recorded_drag_over = element_state
            .and_then(|state| state.drag_over_state.as_ref())
            .map(|state| state.get())
            .filter(|_| hitbox.is_none());
        if (hitbox.is_some() || recorded_drag_over.is_some())
            && let Some(drag) = cx.active_drag.take()
        {
            let mut can_drop = true;
            if let Some(can_drop_predicate) = &self.can_drop_predicate {
                can_drop = can_drop_predicate(drag.value.as_ref(), window, cx);
            }

            if can_drop {
                for (index, (state_type, group_drag_style)) in
                    self.group_drag_over_styles.iter().enumerate()
                {
                    let is_group_dragged_over = match recorded_drag_over {
                        Some(recorded) => recorded.has_group(index),
                        None => match GroupHitboxes::get(&group_drag_style.group, cx) {
                            Some(group_hitbox_id) => group_hitbox_id.is_hovered(window),
                            None => false,
                        },
                    };
                    if *state_type == drag.value.as_ref().type_id() && is_group_dragged_over {
                        style.refine(&group_drag_style.style);
                    }
                }

                for (state_type, build_drag_over_style) in &self.drag_over_styles {
                    let is_dragged_over = match recorded_drag_over {
                        Some(recorded) => recorded.element,
                        None => hitbox.is_some_and(|hitbox| hitbox.is_hovered(window)),
                    };
                    if *state_type == drag.value.as_ref().type_id() && is_dragged_over {
                        style.refine(&build_drag_over_style(drag.value.as_ref(), window, cx));
                    }
                }
            }

            if hitbox.is_some() {
                style.mouse_cursor = drag.cursor_style;
            }
            cx.active_drag = Some(drag);
        }

        if (self.active_style.is_some() || self.group_active_style.is_some())
            && let Some(clicked_state) =
                element_state.and_then(|state| state.clicked_state.as_ref())
        {
            let clicked_state = clicked_state.borrow();
            if clicked_state.group
                && let Some(group) = self.group_active_style.as_ref()
            {
                style.refine(&group.style)
            }

            if let Some(active_style) = self.active_style.as_ref()
                && clicked_state.element
            {
                style.refine(active_style)
            }
        }

        style
    }

    pub(crate) fn write_a11y_info(&self, node: &mut accesskit::Node) {
        if let Some(id) = &self.aria.author_id {
            node.set_author_id(id.to_string());
        }
        if let Some(label) = &self.aria.label {
            node.set_label(label.to_string());
        }
        if self.aria.busy {
            node.set_busy();
        }
        if self.aria.disabled {
            node.set_disabled();
        }
        if let Some(description) = &self.aria.description {
            node.set_description(description.to_string());
        }
        if let Some(keyshortcuts) = &self.aria.keyshortcuts {
            node.set_keyboard_shortcut(keyshortcuts.to_string());
        }
        if let Some(selected) = self.aria.selected {
            node.set_selected(selected);
        }
        if let Some(expanded) = self.aria.expanded {
            node.set_expanded(expanded);
        }
        if let Some(toggled) = self.aria.toggled {
            node.set_toggled(toggled);
        }
        if let Some(value) = self.aria.numeric_value {
            node.set_numeric_value(value);
        }
        if let Some(value) = self.aria.min_numeric_value {
            node.set_min_numeric_value(value);
        }
        if let Some(value) = self.aria.max_numeric_value {
            node.set_max_numeric_value(value);
        }
        if let Some(step) = self.aria.numeric_value_step {
            node.set_numeric_value_step(step);
        }
        if let Some(value) = &self.aria.value {
            node.set_value(value.to_string());
        }
        if let Some(placeholder) = &self.aria.placeholder {
            node.set_placeholder(placeholder.to_string());
        }
        if let Some(orientation) = self.aria.orientation {
            node.set_orientation(orientation);
        }
        if let Some(level) = self.aria.level {
            node.set_level(level);
        }
        if let Some(position) = self.aria.position_in_set {
            node.set_position_in_set(position);
        }
        if let Some(size) = self.aria.size_of_set {
            node.set_size_of_set(size);
        }
        if let Some(index) = self.aria.row_index {
            node.set_row_index(index);
        }
        if let Some(index) = self.aria.column_index {
            node.set_column_index(index);
        }
        if let Some(count) = self.aria.row_count {
            node.set_row_count(count);
        }
        if let Some(count) = self.aria.column_count {
            node.set_column_count(count);
        }
        if !(self.aria.busy && self.aria.disabled)
            && (!self.click_listeners.is_empty() || self.aria.pressable)
        {
            node.add_action(accesskit::Action::Click);
        }
        if self.tracked_focus_handle.is_some() || self.focusable {
            node.add_action(accesskit::Action::Focus);
        }
        for (action, _) in &self.a11y_action_listeners {
            node.add_action(*action);
        }
    }
}

/// The per-frame state of an interactive element. Used for tracking stateful interactions like clicks
/// and scroll offsets.
#[derive(Default)]
pub struct InteractiveElementState {
    pub(crate) focus_handle: Option<FocusHandle>,
    pub(crate) clicked_state: Option<Rc<RefCell<ElementClickedState>>>,
    pub(crate) hover_state: Option<Rc<RefCell<ElementHoverState>>>,
    pub(crate) hover_listener_state: Option<Rc<RefCell<bool>>>,
    pub(crate) pending_mouse_down: Option<Rc<RefCell<Option<MouseDownEvent>>>>,
    /// Set to the window's [`focus_generation`](crate::Window::focus_generation)
    /// when an Enter/Space keydown is received while this element is focused,
    /// recording that we are waiting for the matching keyup to fire a keyboard
    /// click. On keyup the click only fires if the stored generation still
    /// matches the window's current one, i.e. focus never moved during the
    /// press (mirroring the browser clearing a control's pressed state on
    /// blur). `None` means no activation key is pending.
    pub(crate) pending_keyboard_down: Option<Rc<RefCell<Option<u64>>>>,
    pub(crate) scroll_offset: Option<Rc<RefCell<Point<Pixels>>>>,
    pub(crate) last_scroll_viewport: Option<Size<Pixels>>,
    ongoing_scroll: Option<Rc<RefCell<OngoingScroll>>>,
    pub(crate) active_tooltip: Option<Rc<RefCell<Option<ActiveTooltip>>>>,
    long_press_tooltip_active: Option<Rc<Cell<bool>>>,
    drag_over_state: Option<Rc<Cell<DragOverState>>>,
}

impl InteractiveElementState {
    pub(crate) fn only_hover(&self, state: &Rc<RefCell<ElementHoverState>>) -> bool {
        self.hover_state
            .as_ref()
            .is_some_and(|held| Rc::ptr_eq(held, state))
            && self.focus_handle.is_none()
            && self
                .clicked_state
                .as_ref()
                .is_none_or(|state| !state.borrow().is_clicked())
            && self.hover_listener_state.is_none()
            && self.pending_mouse_down.is_none()
            && self.pending_keyboard_down.is_none()
            && self.scroll_offset.is_none()
            && self.last_scroll_viewport.is_none()
            && self.ongoing_scroll.is_none()
            && self.active_tooltip.is_none()
            && self.long_press_tooltip_active.is_none()
            && self.drag_over_state.is_none()
    }
}

/// Whether the drag in progress was over the element, and over which of its
/// drag-over groups, when the mouse last moved. Prepaint has no hitbox to
/// test yet, so it styles the element from this, as it does for hover.
#[derive(Copy, Clone, Default, PartialEq, Eq)]
struct DragOverState {
    element: bool,
    groups: u64,
}

impl DragOverState {
    fn has_group(self, index: usize) -> bool {
        index < 64 && self.groups & (1 << index) != 0
    }

    fn add_group(&mut self, index: usize) {
        if index < 64 {
            self.groups |= 1 << index;
        }
    }
}

/// Whether or not the element or a group that contains it is clicked by the mouse.
#[derive(Copy, Clone, Default, Eq, PartialEq)]
pub struct ElementClickedState {
    /// True if this element's group has been clicked, false otherwise
    pub group: bool,

    /// True if this element has been clicked, false otherwise
    pub element: bool,
}

impl ElementClickedState {
    fn is_clicked(&self) -> bool {
        self.group || self.element
    }
}

/// Whether or not the element or a group that contains it is hovered.
#[derive(Copy, Clone, Default, Eq, PartialEq)]
pub struct ElementHoverState {
    /// True if this element's group is hovered, false otherwise
    pub group: bool,

    /// True if this element is hovered, false otherwise
    pub element: bool,
}

pub(crate) enum ActiveTooltip {
    /// Currently delaying before showing the tooltip.
    WaitingForShow { _task: Task<()>, exits: u64 },
    /// Tooltip is visible, element was hovered or for hoverable tooltips, the tooltip was hovered.
    Visible {
        tooltip: AnyTooltip,
        is_hoverable: bool,
    },
    /// Tooltip is visible and hoverable, but the mouse is no longer hovering. Currently delaying
    /// before hiding it.
    WaitingForHide {
        tooltip: AnyTooltip,
        _task: Task<()>,
    },
}

pub(crate) fn clear_active_tooltip(
    active_tooltip: &Rc<RefCell<Option<ActiveTooltip>>>,
    window: &mut Window,
) {
    match active_tooltip.borrow_mut().take() {
        None => {}
        Some(ActiveTooltip::WaitingForShow { .. }) => {}
        Some(ActiveTooltip::Visible { .. }) => window.refresh(),
        Some(ActiveTooltip::WaitingForHide { .. }) => window.refresh(),
    }
}

pub(crate) fn clear_active_tooltip_if_not_hoverable(
    active_tooltip: &Rc<RefCell<Option<ActiveTooltip>>>,
    window: &mut Window,
) {
    let should_clear = match active_tooltip.borrow().as_ref() {
        None => false,
        // fast: a press cancels a pending show, or it lands over the menu the press opened.
        Some(ActiveTooltip::WaitingForShow { .. }) => true,
        Some(ActiveTooltip::Visible { is_hoverable, .. }) => !is_hoverable,
        Some(ActiveTooltip::WaitingForHide { .. }) => false,
    };
    if should_clear {
        active_tooltip.borrow_mut().take();
        window.refresh();
    }
}

pub(crate) fn set_tooltip_on_window(
    active_tooltip: &Rc<RefCell<Option<ActiveTooltip>>>,
    window: &mut Window,
) -> Option<TooltipId> {
    let tooltip = match active_tooltip.borrow().as_ref() {
        None => return None,
        Some(ActiveTooltip::WaitingForShow { .. }) => return None,
        Some(ActiveTooltip::Visible { tooltip, .. }) => tooltip.clone(),
        Some(ActiveTooltip::WaitingForHide { tooltip, .. }) => tooltip.clone(),
    };
    Some(window.set_tooltip(tooltip))
}

pub(crate) fn register_tooltip_mouse_handlers(
    active_tooltip: &Rc<RefCell<Option<ActiveTooltip>>>,
    tooltip_id: Option<TooltipId>,
    build_tooltip: Rc<dyn Fn(&mut Window, &mut App) -> Option<(AnyView, bool)>>,
    check_is_hovered: Rc<dyn Fn(&Window) -> bool>,
    check_is_hovered_during_prepaint: Rc<dyn Fn(&Window) -> bool>,
    long_press_tooltip_active: Rc<Cell<bool>>,
    show_delay: Option<Duration>,
    window: &mut Window,
) {
    let current_view = window.current_view();
    let show_delay = show_delay.unwrap_or(DEFAULT_TOOLTIP_SHOW_DELAY);

    window.on_mouse_event({
        let active_tooltip = active_tooltip.clone();
        let build_tooltip = build_tooltip.clone();
        let check_is_hovered = check_is_hovered.clone();
        let check_is_hovered_during_prepaint = check_is_hovered_during_prepaint.clone();
        move |_: &MouseMoveEvent, phase, window, cx| {
            handle_tooltip_mouse_move(
                &active_tooltip,
                &build_tooltip,
                &check_is_hovered,
                &check_is_hovered_during_prepaint,
                tooltip_id,
                current_view,
                phase,
                show_delay,
                window,
                cx,
            )
        }
    });

    window.on_mouse_event({
        let active_tooltip = active_tooltip.clone();
        move |_: &MouseDownEvent, _phase, window: &mut Window, _cx| {
            if !tooltip_id.is_some_and(|tooltip_id| tooltip_id.is_hovered(window)) {
                clear_active_tooltip_if_not_hoverable(&active_tooltip, window);
            }
        }
    });

    window.on_mouse_event({
        let active_tooltip = active_tooltip.clone();
        let build_tooltip = build_tooltip.clone();
        let check_is_hovered_during_prepaint = check_is_hovered_during_prepaint.clone();
        move |event: &LongPressEvent, phase, window, cx| {
            if !phase.bubble() {
                return;
            }

            match event.phase {
                TouchPhase::Started if !window.default_prevented() && check_is_hovered(window) => {
                    if show_tooltip(
                        &active_tooltip,
                        &build_tooltip,
                        &check_is_hovered_during_prepaint,
                        Some(long_press_tooltip_active.clone()),
                        window,
                        cx,
                    ) {
                        long_press_tooltip_active.set(true);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }
                TouchPhase::Ended | TouchPhase::Cancelled
                    if long_press_tooltip_active.replace(false) =>
                {
                    clear_active_tooltip(&active_tooltip, window);
                    cx.stop_propagation();
                }
                TouchPhase::Started
                | TouchPhase::Moved
                | TouchPhase::Ended
                | TouchPhase::Cancelled => {}
            }
        }
    });

    window.on_mouse_event({
        let active_tooltip = active_tooltip.clone();
        move |_: &ScrollEvent, _phase, window: &mut Window, _cx| {
            if !tooltip_id.is_some_and(|tooltip_id| tooltip_id.is_hovered(window)) {
                clear_active_tooltip_if_not_hoverable(&active_tooltip, window);
            }
        }
    });
}

/// Handles displaying tooltips when an element is hovered.
///
/// The mouse hovering logic also relies on being called from window prepaint in order to handle the
/// case where the element the tooltip is on is not rendered - in that case its mouse listeners are
/// also not registered. During window prepaint, the hitbox information is not available, so
/// `check_is_hovered_during_prepaint` is used which bases the check off of the absolute bounds of
/// the element.
///
/// TODO: There's a minor bug due to the use of absolute bounds while checking during prepaint - it
/// does not know if the hitbox is occluded. In the case where a tooltip gets displayed and then
/// gets occluded after display, it will stick around until the mouse exits the hover bounds.
fn handle_tooltip_mouse_move(
    active_tooltip: &Rc<RefCell<Option<ActiveTooltip>>>,
    build_tooltip: &Rc<dyn Fn(&mut Window, &mut App) -> Option<(AnyView, bool)>>,
    check_is_hovered: &Rc<dyn Fn(&Window) -> bool>,
    check_is_hovered_during_prepaint: &Rc<dyn Fn(&Window) -> bool>,
    tooltip_id: Option<TooltipId>,
    current_view: EntityId,
    phase: DispatchPhase,
    show_delay: Duration,
    window: &mut Window,
    cx: &mut App,
) {
    // Separates logic for what mutation should occur from applying it, to avoid overlapping
    // RefCell borrows.
    enum Action {
        None,
        CancelShow,
        ScheduleShow,
        CheckVisible,
    }

    let action = match active_tooltip.borrow().as_ref() {
        None => {
            let is_hovered = check_is_hovered(window);
            if is_hovered && phase.bubble() {
                Action::ScheduleShow
            } else {
                Action::None
            }
        }
        Some(ActiveTooltip::WaitingForShow { exits, .. }) => {
            let is_hovered = check_is_hovered(window);
            if !is_hovered {
                Action::CancelShow
            } else if *exits != window.pointer_exits() && phase.bubble() {
                Action::ScheduleShow
            } else {
                Action::None
            }
        }
        Some(ActiveTooltip::Visible { is_hoverable, .. }) => {
            if phase.capture()
                && !check_is_hovered(window)
                && (!*is_hoverable
                    || !tooltip_id.is_some_and(|tooltip_id| tooltip_id.is_hovered(window)))
            {
                Action::CheckVisible
            } else {
                Action::None
            }
        }
        Some(ActiveTooltip::WaitingForHide { .. }) => {
            if phase.capture()
                && (check_is_hovered(window)
                    || tooltip_id.is_some_and(|tooltip_id| tooltip_id.is_hovered(window)))
            {
                Action::CheckVisible
            } else {
                Action::None
            }
        }
    };

    match action {
        Action::None => {}
        Action::CancelShow => {
            // Cancel waiting to show tooltip when it is no longer hovered.
            active_tooltip.borrow_mut().take();
        }
        Action::ScheduleShow => {
            let exits = window.pointer_exits();
            let delayed_show_task = window.spawn(cx, {
                let weak_active_tooltip = Rc::downgrade(active_tooltip);
                let build_tooltip = build_tooltip.clone();
                let check_is_hovered_during_prepaint = check_is_hovered_during_prepaint.clone();
                async move |cx| {
                    cx.background_executor().timer(show_delay).await;
                    let Some(active_tooltip) = weak_active_tooltip.upgrade() else {
                        return;
                    };
                    cx.update(|window, cx| {
                        if window.pointer_exits() != exits {
                            active_tooltip.borrow_mut().take();
                            return;
                        }
                        show_tooltip(
                            &active_tooltip,
                            &build_tooltip,
                            &check_is_hovered_during_prepaint,
                            None,
                            window,
                            cx,
                        );
                    })
                    .ok();
                }
            });
            active_tooltip
                .borrow_mut()
                .replace(ActiveTooltip::WaitingForShow {
                    _task: delayed_show_task,
                    exits,
                });
        }
        Action::CheckVisible => cx.notify(current_view),
    }
}

fn show_tooltip(
    active_tooltip: &Rc<RefCell<Option<ActiveTooltip>>>,
    build_tooltip: &Rc<dyn Fn(&mut Window, &mut App) -> Option<(AnyView, bool)>>,
    check_is_hovered_during_prepaint: &Rc<dyn Fn(&Window) -> bool>,
    long_press_tooltip_active: Option<Rc<Cell<bool>>>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let new_tooltip = build_tooltip(window, cx).map(|(view, tooltip_is_hoverable)| {
        let weak_active_tooltip = Rc::downgrade(active_tooltip);
        let check_is_hovered_during_prepaint = check_is_hovered_during_prepaint.clone();
        ActiveTooltip::Visible {
            tooltip: AnyTooltip {
                view,
                mouse_position: window.mouse_position(),
                check_visible_and_update: Rc::new(move |tooltip_bounds, window, cx| {
                    if long_press_tooltip_active
                        .as_ref()
                        .is_some_and(|active| active.get())
                    {
                        return true;
                    }
                    let Some(active_tooltip) = weak_active_tooltip.upgrade() else {
                        return false;
                    };
                    handle_tooltip_check_visible_and_update(
                        &active_tooltip,
                        tooltip_is_hoverable,
                        &check_is_hovered_during_prepaint,
                        tooltip_bounds,
                        window,
                        cx,
                    )
                }),
            },
            is_hoverable: tooltip_is_hoverable,
        }
    });
    let did_show = new_tooltip.is_some();
    *active_tooltip.borrow_mut() = new_tooltip;
    window.refresh();
    did_show
}

/// Returns a callback which will be called by window prepaint to update tooltip visibility. The
/// purpose of doing this logic here instead of the mouse move handler is that the mouse move
/// handler won't get called when the element is not painted (e.g. via use of `visible_on_hover`).
fn handle_tooltip_check_visible_and_update(
    active_tooltip: &Rc<RefCell<Option<ActiveTooltip>>>,
    tooltip_is_hoverable: bool,
    check_is_hovered: &Rc<dyn Fn(&Window) -> bool>,
    tooltip_bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    // Separates logic for what mutation should occur from applying it, to avoid overlapping RefCell
    // borrows.
    enum Action {
        None,
        Hide,
        ScheduleHide(AnyTooltip),
        CancelHide(AnyTooltip),
    }

    let is_hovered = check_is_hovered(window)
        || (tooltip_is_hoverable
            && !window.pointer_exited()
            && tooltip_bounds.contains(&window.mouse_position()));
    let action = match active_tooltip.borrow().as_ref() {
        Some(ActiveTooltip::Visible { tooltip, .. }) => {
            if is_hovered {
                Action::None
            } else {
                if tooltip_is_hoverable {
                    Action::ScheduleHide(tooltip.clone())
                } else {
                    Action::Hide
                }
            }
        }
        Some(ActiveTooltip::WaitingForHide { tooltip, .. }) => {
            if is_hovered {
                Action::CancelHide(tooltip.clone())
            } else {
                Action::None
            }
        }
        None | Some(ActiveTooltip::WaitingForShow { .. }) => Action::None,
    };

    match action {
        Action::None => {}
        Action::Hide => clear_active_tooltip(active_tooltip, window),
        Action::ScheduleHide(tooltip) => {
            let delayed_hide_task = window.spawn(cx, {
                let weak_active_tooltip = Rc::downgrade(active_tooltip);
                async move |cx| {
                    cx.background_executor()
                        .timer(HOVERABLE_TOOLTIP_HIDE_DELAY)
                        .await;
                    let Some(active_tooltip) = weak_active_tooltip.upgrade() else {
                        return;
                    };
                    if active_tooltip.borrow_mut().take().is_some() {
                        cx.update(|window, _cx| window.refresh()).ok();
                    }
                }
            });
            active_tooltip
                .borrow_mut()
                .replace(ActiveTooltip::WaitingForHide {
                    tooltip,
                    _task: delayed_hide_task,
                });
        }
        Action::CancelHide(tooltip) => {
            // Cancel waiting to hide tooltip when it becomes hovered.
            active_tooltip.borrow_mut().replace(ActiveTooltip::Visible {
                tooltip,
                is_hoverable: true,
            });
        }
    }

    active_tooltip.borrow().is_some()
}

#[derive(Default)]
pub(crate) struct GroupHitboxes(HashMap<SharedString, SmallVec<[HitboxId; 1]>>);

impl Global for GroupHitboxes {}

impl GroupHitboxes {
    pub fn get(name: &SharedString, cx: &mut App) -> Option<HitboxId> {
        cx.default_global::<Self>()
            .0
            .get(name)
            .and_then(|bounds_stack| bounds_stack.last())
            .cloned()
    }

    pub fn push(name: SharedString, hitbox_id: HitboxId, cx: &mut App) {
        cx.default_global::<Self>()
            .0
            .entry(name)
            .or_default()
            .push(hitbox_id);
    }

    pub fn pop(name: &SharedString, cx: &mut App) {
        cx.default_global::<Self>().0.get_mut(name).unwrap().pop();
    }
}

/// A wrapper around an element that can store state, produced after assigning an ElementId.
pub struct Stateful<E> {
    pub(crate) element: E,
}

impl<E> Styled for Stateful<E>
where
    E: Styled,
{
    #[inline(always)]
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }

    #[inline(always)]
    fn style_with_mask(&mut self, mask: u32) -> &mut StyleRefinement {
        self.element.style_with_mask(mask)
    }

    #[inline(always)]
    fn block(mut self) -> Self {
        self.element = self.element.block();
        self
    }

    #[inline(always)]
    fn flex(mut self) -> Self {
        self.element = self.element.flex();
        self
    }

    #[inline(always)]
    fn grid(mut self) -> Self {
        self.element = self.element.grid();
        self
    }

    #[inline(always)]
    fn hidden(mut self) -> Self {
        self.element = self.element.hidden();
        self
    }

    #[inline(always)]
    fn flex_col(mut self) -> Self {
        self.element = self.element.flex_col();
        self
    }

    #[inline(always)]
    fn flex_col_reverse(mut self) -> Self {
        self.element = self.element.flex_col_reverse();
        self
    }

    #[inline(always)]
    fn flex_row(mut self) -> Self {
        self.element = self.element.flex_row();
        self
    }

    #[inline(always)]
    fn flex_row_reverse(mut self) -> Self {
        self.element = self.element.flex_row_reverse();
        self
    }

    #[inline(always)]
    fn flex_wrap(mut self) -> Self {
        self.element = self.element.flex_wrap();
        self
    }

    #[inline(always)]
    fn flex_wrap_reverse(mut self) -> Self {
        self.element = self.element.flex_wrap_reverse();
        self
    }

    #[inline(always)]
    fn flex_nowrap(mut self) -> Self {
        self.element = self.element.flex_nowrap();
        self
    }

    #[inline(always)]
    fn flex_1(mut self) -> Self {
        self.element = self.element.flex_1();
        self
    }

    #[inline(always)]
    fn flex_auto(mut self) -> Self {
        self.element = self.element.flex_auto();
        self
    }

    #[inline(always)]
    fn flex_initial(mut self) -> Self {
        self.element = self.element.flex_initial();
        self
    }

    #[inline(always)]
    fn flex_none(mut self) -> Self {
        self.element = self.element.flex_none();
        self
    }

    #[inline(always)]
    fn flex_grow_0(mut self) -> Self {
        self.element = self.element.flex_grow_0();
        self
    }

    #[inline(always)]
    fn flex_grow_1(mut self) -> Self {
        self.element = self.element.flex_grow_1();
        self
    }

    #[inline(always)]
    fn flex_shrink_0(mut self) -> Self {
        self.element = self.element.flex_shrink_0();
        self
    }

    #[inline(always)]
    fn flex_shrink_1(mut self) -> Self {
        self.element = self.element.flex_shrink_1();
        self
    }

    #[inline(always)]
    fn items_start(mut self) -> Self {
        self.element = self.element.items_start();
        self
    }

    #[inline(always)]
    fn items_end(mut self) -> Self {
        self.element = self.element.items_end();
        self
    }

    #[inline(always)]
    fn items_center(mut self) -> Self {
        self.element = self.element.items_center();
        self
    }

    #[inline(always)]
    fn items_baseline(mut self) -> Self {
        self.element = self.element.items_baseline();
        self
    }

    #[inline(always)]
    fn items_stretch(mut self) -> Self {
        self.element = self.element.items_stretch();
        self
    }

    #[inline(always)]
    fn justify_start(mut self) -> Self {
        self.element = self.element.justify_start();
        self
    }

    #[inline(always)]
    fn justify_end(mut self) -> Self {
        self.element = self.element.justify_end();
        self
    }

    #[inline(always)]
    fn justify_center(mut self) -> Self {
        self.element = self.element.justify_center();
        self
    }

    #[inline(always)]
    fn justify_between(mut self) -> Self {
        self.element = self.element.justify_between();
        self
    }

    #[inline(always)]
    fn justify_around(mut self) -> Self {
        self.element = self.element.justify_around();
        self
    }

    #[inline(always)]
    fn justify_evenly(mut self) -> Self {
        self.element = self.element.justify_evenly();
        self
    }

    #[inline(always)]
    fn w(mut self, length: impl Clone + Into<Length>) -> Self {
        self.element = self.element.w(length);
        self
    }

    #[inline(always)]
    fn h(mut self, length: impl Clone + Into<Length>) -> Self {
        self.element = self.element.h(length);
        self
    }

    #[inline(always)]
    fn size(mut self, length: impl Clone + Into<Length>) -> Self {
        self.element = self.element.size(length);
        self
    }

    #[inline(always)]
    fn w_full(mut self) -> Self {
        self.element = self.element.w_full();
        self
    }

    #[inline(always)]
    fn h_full(mut self) -> Self {
        self.element = self.element.h_full();
        self
    }

    #[inline(always)]
    fn size_full(mut self) -> Self {
        self.element = self.element.size_full();
        self
    }

    #[inline(always)]
    fn w_auto(mut self) -> Self {
        self.element = self.element.w_auto();
        self
    }

    #[inline(always)]
    fn h_auto(mut self) -> Self {
        self.element = self.element.h_auto();
        self
    }

    #[inline(always)]
    fn size_auto(mut self) -> Self {
        self.element = self.element.size_auto();
        self
    }

    #[inline(always)]
    fn p(mut self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.element = self.element.p(length);
        self
    }

    #[inline(always)]
    fn px(mut self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.element = self.element.px(length);
        self
    }

    #[inline(always)]
    fn py(mut self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.element = self.element.py(length);
        self
    }

    #[inline(always)]
    fn p_0(mut self) -> Self {
        self.element = self.element.p_0();
        self
    }

    #[inline(always)]
    fn p_1(mut self) -> Self {
        self.element = self.element.p_1();
        self
    }

    #[inline(always)]
    fn p_2(mut self) -> Self {
        self.element = self.element.p_2();
        self
    }

    #[inline(always)]
    fn p_3(mut self) -> Self {
        self.element = self.element.p_3();
        self
    }

    #[inline(always)]
    fn p_4(mut self) -> Self {
        self.element = self.element.p_4();
        self
    }

    #[inline(always)]
    fn px_1(mut self) -> Self {
        self.element = self.element.px_1();
        self
    }

    #[inline(always)]
    fn px_2(mut self) -> Self {
        self.element = self.element.px_2();
        self
    }

    #[inline(always)]
    fn px_3(mut self) -> Self {
        self.element = self.element.px_3();
        self
    }

    #[inline(always)]
    fn py_1(mut self) -> Self {
        self.element = self.element.py_1();
        self
    }

    #[inline(always)]
    fn py_2(mut self) -> Self {
        self.element = self.element.py_2();
        self
    }

    #[inline(always)]
    fn gap(mut self, length: impl Clone + Into<DefiniteLength>) -> Self {
        self.element = self.element.gap(length);
        self
    }

    #[inline(always)]
    fn gap_1(mut self) -> Self {
        self.element = self.element.gap_1();
        self
    }

    #[inline(always)]
    fn gap_2(mut self) -> Self {
        self.element = self.element.gap_2();
        self
    }

    #[inline(always)]
    fn gap_3(mut self) -> Self {
        self.element = self.element.gap_3();
        self
    }

    #[inline(always)]
    fn overflow_hidden(mut self) -> Self {
        self.element = self.element.overflow_hidden();
        self
    }

    #[inline(always)]
    fn overflow_x_hidden(mut self) -> Self {
        self.element = self.element.overflow_x_hidden();
        self
    }

    #[inline(always)]
    fn overflow_y_hidden(mut self) -> Self {
        self.element = self.element.overflow_y_hidden();
        self
    }

    #[inline(always)]
    fn bg<F>(mut self, fill: F) -> Self
    where
        F: Into<Fill>,
        Self: Sized,
    {
        self.element = self.element.bg(fill);
        self
    }

    #[inline(always)]
    fn rounded(mut self, length: impl Clone + Into<AbsoluteLength>) -> Self {
        self.element = self.element.rounded(length);
        self
    }

    #[inline(always)]
    fn rounded_none(mut self) -> Self {
        self.element = self.element.rounded_none();
        self
    }

    #[inline(always)]
    fn rounded_xs(mut self) -> Self {
        self.element = self.element.rounded_xs();
        self
    }

    #[inline(always)]
    fn rounded_sm(mut self) -> Self {
        self.element = self.element.rounded_sm();
        self
    }

    #[inline(always)]
    fn rounded_md(mut self) -> Self {
        self.element = self.element.rounded_md();
        self
    }

    #[inline(always)]
    fn rounded_lg(mut self) -> Self {
        self.element = self.element.rounded_lg();
        self
    }

    #[inline(always)]
    fn rounded_xl(mut self) -> Self {
        self.element = self.element.rounded_xl();
        self
    }

    #[inline(always)]
    fn rounded_full(mut self) -> Self {
        self.element = self.element.rounded_full();
        self
    }

    #[inline(always)]
    fn text_size(mut self, size: impl Into<AbsoluteLength>) -> Self {
        self.element = self.element.text_size(size);
        self
    }

    #[inline(always)]
    fn text_xs(mut self) -> Self {
        self.element = self.element.text_xs();
        self
    }

    #[inline(always)]
    fn text_sm(mut self) -> Self {
        self.element = self.element.text_sm();
        self
    }

    #[inline(always)]
    fn text_base(mut self) -> Self {
        self.element = self.element.text_base();
        self
    }

    #[inline(always)]
    fn text_lg(mut self) -> Self {
        self.element = self.element.text_lg();
        self
    }

    #[inline(always)]
    fn text_xl(mut self) -> Self {
        self.element = self.element.text_xl();
        self
    }

    #[inline(always)]
    fn text_2xl(mut self) -> Self {
        self.element = self.element.text_2xl();
        self
    }

    #[inline(always)]
    fn text_3xl(mut self) -> Self {
        self.element = self.element.text_3xl();
        self
    }

    #[inline(always)]
    fn text_color(mut self, color: impl Into<crate::Hsla>) -> Self {
        self.element = self.element.text_color(color);
        self
    }

    #[inline(always)]
    fn font_weight(mut self, weight: crate::FontWeight) -> Self {
        self.element = self.element.font_weight(weight);
        self
    }

    #[inline(always)]
    fn border_1(mut self) -> Self {
        self.element = self.element.border_1();
        self
    }

    #[inline(always)]
    fn border_t_1(mut self) -> Self {
        self.element = self.element.border_t_1();
        self
    }

    #[inline(always)]
    fn border_b_1(mut self) -> Self {
        self.element = self.element.border_b_1();
        self
    }

    #[inline(always)]
    fn border_l_1(mut self) -> Self {
        self.element = self.element.border_l_1();
        self
    }

    #[inline(always)]
    fn border_r_1(mut self) -> Self {
        self.element = self.element.border_r_1();
        self
    }

    #[inline(always)]
    fn border_color<C: Into<crate::Hsla>>(mut self, border_color: C) -> Self {
        self.element = self.element.border_color(border_color);
        self
    }

    #[inline(always)]
    fn cursor_pointer(mut self) -> Self {
        self.element = self.element.cursor_pointer();
        self
    }
}

impl<E> StatefulInteractiveElement for Stateful<E>
where
    E: Element,
    Self: InteractiveElement,
{
}

impl<E> InteractiveElement for Stateful<E>
where
    E: InteractiveElement,
{
    fn interactivity(&mut self) -> &mut Interactivity {
        self.element.interactivity()
    }

    #[inline]
    fn hover(mut self, f: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.element = self.element.hover(f);
        self
    }
}

impl<E> Element for Stateful<E>
where
    E: Element,
{
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    #[inline(always)]
    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }

    #[inline(always)]
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.element.source_location()
    }

    #[inline(always)]
    fn needs_dispatch_node(&self) -> bool {
        self.element.needs_dispatch_node()
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.element.a11y_role()
    }

    fn a11y_clickable(&self) -> bool {
        self.element.a11y_clickable()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.element.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut crate::A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> E::PrepaintState {
        self.element
            .prepaint(id, inspector_id, bounds, state, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element.paint(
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

impl<E> ParentElement for Stateful<E>
where
    E: ParentElement,
{
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements)
    }

    #[inline(always)]
    fn child(mut self, child: impl crate::IntoElement) -> Self {
        self.element = self.element.child(child);
        self
    }

    #[inline(always)]
    fn children(mut self, children: impl IntoIterator<Item = impl crate::IntoElement>) -> Self {
        self.element = self.element.children(children);
        self
    }
}

/// Represents an element that can be scrolled *to* in its parent element.
/// Contrary to [ScrollHandle::scroll_to_active_item], an anchored element does not have to be an immediate child of the parent.
#[derive(Clone)]
pub struct ScrollAnchor {
    handle: ScrollHandle,
    last_origin: Rc<RefCell<Point<Pixels>>>,
}

impl ScrollAnchor {
    /// Creates a [ScrollAnchor] associated with a given [ScrollHandle].
    pub fn for_handle(handle: ScrollHandle) -> Self {
        Self {
            handle,
            last_origin: Default::default(),
        }
    }
    /// Request scroll to this item on the next frame.
    pub fn scroll_to(&self, window: &mut Window, _cx: &mut App) {
        let this = self.clone();

        window.on_next_frame(move |_, _| {
            let viewport_bounds = this.handle.bounds();
            let self_bounds = *this.last_origin.borrow();
            this.handle.set_offset(viewport_bounds.origin - self_bounds);
        });
    }
}

#[derive(Default, Debug)]
pub(crate) struct ScrollHandleState {
    pub(crate) offset: Rc<RefCell<Point<Pixels>>>,
    ongoing_scroll: Rc<RefCell<OngoingScroll>>,
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) max_offset: Point<Pixels>,
    pub(crate) child_bounds: Vec<Bounds<Pixels>>,
    pub(crate) bounds_are_uniform: bool,
    pub(crate) scroll_to_bottom: bool,
    pub(crate) overflow: Point<Overflow>,
    active_item: Option<ScrollActiveItem>,
    pub(crate) version: crate::fast::dependencies::StateVersion,
}

impl ScrollHandleState {
    pub(crate) fn pending_active_item(&self) -> Option<(usize, bool)> {
        self.active_item
            .map(|item| (item.index, matches!(item.strategy, ScrollStrategy::Top)))
    }
}

#[derive(Default, Debug, Clone, Copy)]
struct ScrollActiveItem {
    index: usize,
    strategy: ScrollStrategy,
}

#[derive(Default, Debug, Clone, Copy)]
enum ScrollStrategy {
    #[default]
    FirstVisible,
    Inset(Pixels, Pixels),
    Top,
}

/// A handle to the scrollable aspects of an element.
/// Used for accessing scroll state, like the current scroll offset,
/// and for mutating the scroll state, like scrolling to a specific child.
#[derive(Clone, Debug)]
pub struct ScrollHandle(pub(crate) Rc<RefCell<ScrollHandleState>>);

impl Default for ScrollHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollHandle {
    /// Construct a new scroll handle.
    pub fn new() -> Self {
        Self(Rc::default())
    }

    /// Get the current scroll offset.
    pub fn offset(&self) -> Point<Pixels> {
        crate::fast::layers::invalidate::note_offset_read(&self.0.borrow().version);
        *self.0.borrow().offset.borrow()
    }

    /// Get the maximum scroll offset.
    pub fn max_offset(&self) -> Point<Pixels> {
        crate::fast::layers::invalidate::note_offset_read(&self.0.borrow().version);
        self.0.borrow().max_offset
    }

    /// Get the top child that's scrolled into view.
    pub fn top_item(&self) -> usize {
        let state = self.0.borrow();
        crate::fast::layers::invalidate::note_offset_read(&state.version);
        let top = state.bounds.top() - state.offset.borrow().y;

        match state.child_bounds.binary_search_by(|bounds| {
            if top < bounds.top() {
                Ordering::Greater
            } else if top > bounds.bottom() {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        }) {
            Ok(ix) => ix,
            Err(ix) => ix.min(state.child_bounds.len().saturating_sub(1)),
        }
    }

    /// Get the bottom child that's scrolled into view.
    pub fn bottom_item(&self) -> usize {
        let state = self.0.borrow();
        crate::fast::layers::invalidate::note_offset_read(&state.version);
        let bottom = state.bounds.bottom() - state.offset.borrow().y;

        match state.child_bounds.binary_search_by(|bounds| {
            if bottom < bounds.top() {
                Ordering::Greater
            } else if bottom > bounds.bottom() {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        }) {
            Ok(ix) => ix,
            Err(ix) => ix.min(state.child_bounds.len().saturating_sub(1)),
        }
    }

    /// Return the bounds into which this child is painted
    pub fn bounds(&self) -> Bounds<Pixels> {
        crate::fast::layers::input::moved(&self.0, Some(self.0.borrow().bounds)).unwrap_or_default()
    }

    #[allow(missing_docs)]
    pub fn bounds_snapshot(&self) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
        let state = self.0.borrow();
        (state.bounds, state.child_bounds.clone())
    }

    #[allow(missing_docs)]
    pub fn set_bounds_translated(
        &self,
        bounds: Bounds<Pixels>,
        child_bounds: &[Bounds<Pixels>],
        offset: Point<Pixels>,
    ) {
        let mut state = self.0.borrow_mut();
        state.bounds = Bounds {
            origin: bounds.origin + offset,
            size: bounds.size,
        };
        state.child_bounds = child_bounds
            .iter()
            .map(|child| Bounds {
                origin: child.origin + offset,
                size: child.size,
            })
            .collect();
        state.bounds_are_uniform = false;
    }

    #[allow(missing_docs)]
    pub fn has_pending_scroll(&self) -> bool {
        self.0.borrow().active_item.is_some()
    }

    /// Get the bounds for a specific child.
    pub fn bounds_for_item(&self, ix: usize) -> Option<Bounds<Pixels>> {
        crate::fast::layers::invalidate::note_offset_read(&self.0.borrow().version);
        crate::fast::layers::input::moved(&self.0, self.0.borrow().child_bounds.get(ix).cloned())
    }

    /// Update [ScrollHandleState]'s active item for scrolling to in prepaint
    pub fn scroll_to_item(&self, ix: usize) {
        self.scroll_to_item_with_insets(ix, Pixels::ZERO, Pixels::ZERO);
    }

    #[allow(missing_docs)]
    pub fn scroll_to_item_with_insets(&self, ix: usize, top: Pixels, bottom: Pixels) {
        let mut state = self.0.borrow_mut();
        crate::fast::dependencies::StateVersion::bump(&state.version);
        state.active_item = Some(ScrollActiveItem {
            index: ix,
            strategy: ScrollStrategy::Inset(top, bottom),
        });
    }

    /// Update [ScrollHandleState]'s active item for scrolling to in prepaint
    /// This scrolls the minimal amount to ensure that the child is the first visible element
    pub fn scroll_to_top_of_item(&self, ix: usize) {
        let mut state = self.0.borrow_mut();
        crate::fast::dependencies::StateVersion::bump(&state.version);
        state.active_item = Some(ScrollActiveItem {
            index: ix,
            strategy: ScrollStrategy::Top,
        });
    }

    /// Scrolls the minimal amount to either ensure that the child is
    /// fully visible or the top element of the view depends on the
    /// scroll strategy
    fn scroll_to_active_item(&self) {
        let mut state = self.0.borrow_mut();

        let Some(active_item) = state.active_item else {
            return;
        };

        let active_item = match state.child_bounds.get(active_item.index) {
            Some(bounds) => {
                let mut scroll_offset = state.offset.borrow_mut();

                match active_item.strategy {
                    ScrollStrategy::FirstVisible | ScrollStrategy::Inset(..) => {
                        if state.overflow.y == Overflow::Scroll {
                            let (top, bottom) = match active_item.strategy {
                                ScrollStrategy::Inset(top, bottom) => (top, bottom),
                                _ => (Pixels::ZERO, Pixels::ZERO),
                            };
                            let start = state.bounds.top() + top;
                            let end = state.bounds.bottom() - bottom;
                            if bounds.size.height > end - start
                                || bounds.top() + scroll_offset.y < start
                            {
                                scroll_offset.y = start - bounds.top();
                            } else if bounds.bottom() + scroll_offset.y > end {
                                scroll_offset.y = end - bounds.bottom();
                            }
                        }
                    }
                    ScrollStrategy::Top => {
                        scroll_offset.y = state.bounds.top() - bounds.top();
                    }
                }

                if state.overflow.x == Overflow::Scroll {
                    let child_width = bounds.size.width;
                    let viewport_width = state.bounds.size.width;
                    if child_width > viewport_width {
                        scroll_offset.x = state.bounds.left() - bounds.left();
                    } else if bounds.left() + scroll_offset.x < state.bounds.left() {
                        scroll_offset.x = state.bounds.left() - bounds.left();
                    } else if bounds.right() + scroll_offset.x > state.bounds.right() {
                        scroll_offset.x = state.bounds.right() - bounds.right();
                    }
                }
                None
            }
            None => Some(active_item),
        };
        state.active_item = active_item;
    }

    /// Scrolls to the bottom.
    pub fn scroll_to_bottom(&self) {
        let mut state = self.0.borrow_mut();
        crate::fast::layers::scroll_to_bottom::note_scroll_to_bottom(self, &state);
        state.scroll_to_bottom = true;
    }

    /// Set the offset explicitly. The offset is the distance from the top left of the
    /// parent container to the top left of the first child.
    /// As you scroll further down the offset becomes more negative.
    pub fn set_offset(&self, position: Point<Pixels>) {
        let state = self.0.borrow();
        crate::fast::layers::invalidate::offset_set(
            &state.version,
            *state.offset.borrow() != position,
        );
        *state.offset.borrow_mut() = position;
    }

    /// Get the logical scroll top, based on a child index and a pixel offset.
    pub fn logical_scroll_top(&self) -> (usize, Pixels) {
        let ix = self.top_item();
        let state = self.0.borrow();

        if let Some(child_bounds) = state.child_bounds.get(ix) {
            (
                ix,
                child_bounds.top() + state.offset.borrow().y - state.bounds.top(),
            )
        } else {
            (ix, px(0.))
        }
    }

    /// Get the logical scroll bottom, based on a child index and a pixel offset.
    pub fn logical_scroll_bottom(&self) -> (usize, Pixels) {
        let ix = self.bottom_item();
        let state = self.0.borrow();

        if let Some(child_bounds) = state.child_bounds.get(ix) {
            (
                ix,
                child_bounds.bottom() + state.offset.borrow().y - state.bounds.bottom(),
            )
        } else {
            (ix, px(0.))
        }
    }

    /// Get the count of children for scrollable item.
    pub fn children_count(&self) -> usize {
        self.0.borrow().child_bounds.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AnyWindowHandle, AppContext as _, Context, GestureTuning, InputEvent, IntoElement,
        Keystroke, MouseMoveEvent, TestAppContext, TouchEvent, TouchId, canvas,
        util::FluentBuilder as _,
    };
    use std::{cell::Cell, rc::Weak};

    struct GroupHoverTestView {
        render_count: Rc<Cell<usize>>,
        anonymous_paint_count: Rc<Cell<usize>>,
        stateful_width: Rc<Cell<Pixels>>,
    }

    impl Render for GroupHoverTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.render_count.set(self.render_count.get() + 1);
            let anonymous_paint_count = self.anonymous_paint_count.clone();
            let stateful_width = self.stateful_width.clone();
            div().size_full().child(
                div()
                    .ml(px(20.))
                    .mt(px(20.))
                    .size(px(50.))
                    .relative()
                    .group("hover-group")
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .invisible()
                            .group_hover("hover-group", |style| style.visible())
                            .child(canvas(
                                |_, _, _| {},
                                move |_, _, _, _| {
                                    anonymous_paint_count.set(anonymous_paint_count.get() + 1)
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("stateful-group-hover-target")
                            .absolute()
                            .top_0()
                            .left_0()
                            .size(px(10.))
                            .group_hover("hover-group", |style| style.size(px(20.)))
                            .child(canvas(
                                move |bounds, _, _| stateful_width.set(bounds.size.width),
                                |_, _, _, _| {},
                            )),
                    ),
            )
        }
    }

    #[gpui::test]
    fn group_hover_styles_update_only_on_transitions(cx: &mut TestAppContext) {
        let render_count = Rc::new(Cell::new(0));
        let anonymous_paint_count = Rc::new(Cell::new(0));
        let stateful_width = Rc::new(Cell::new(px(0.)));
        let window = cx.add_window({
            let render_count = render_count.clone();
            let anonymous_paint_count = anonymous_paint_count.clone();
            let stateful_width = stateful_width.clone();
            move |_, _| GroupHoverTestView {
                render_count,
                anonymous_paint_count,
                stateful_width,
            }
        });
        let window = AnyWindowHandle::from(window);

        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(anonymous_paint_count.get(), 0);
        assert_eq!(stateful_width.get(), px(10.));

        let move_mouse = |cx: &mut TestAppContext, position| {
            cx.update_window(window, |_, window, cx| {
                window.simulate_mouse_move(position, cx)
            })
            .unwrap();
        };

        let initial_render_count = render_count.get();
        move_mouse(cx, point(px(25.), px(25.)));
        assert_eq!(render_count.get(), initial_render_count + 1);
        assert_eq!(anonymous_paint_count.get(), 1);
        assert_eq!(stateful_width.get(), px(20.));

        move_mouse(cx, point(px(30.), px(30.)));
        assert_eq!(render_count.get(), initial_render_count + 1);
        assert_eq!(anonymous_paint_count.get(), 1);
        assert_eq!(stateful_width.get(), px(20.));

        move_mouse(cx, point(px(5.), px(5.)));
        assert_eq!(render_count.get(), initial_render_count + 2);
        assert_eq!(anonymous_paint_count.get(), 1);
        assert_eq!(stateful_width.get(), px(10.));

        move_mouse(cx, point(px(10.), px(10.)));
        assert_eq!(render_count.get(), initial_render_count + 2);
        assert_eq!(anonymous_paint_count.get(), 1);
        assert_eq!(stateful_width.get(), px(10.));
    }

    struct HoverListenerLayoutTestView {
        target_left: Pixels,
        hover_transitions: Rc<RefCell<Vec<bool>>>,
    }

    impl Render for HoverListenerLayoutTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let hover_transitions = self.hover_transitions.clone();
            div().relative().size_full().child(
                div()
                    .id("hover-target")
                    .absolute()
                    .left(self.target_left)
                    .top_0()
                    .size(px(20.))
                    .on_click(|_, _, _| {})
                    .on_hover(move |is_hovered, _, _| {
                        hover_transitions.borrow_mut().push(*is_hovered);
                    }),
            )
        }
    }

    struct RevealedOnHoverButton;

    impl Render for RevealedOnHoverButton {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().id("button").size(px(10.)).on_click(|_, _, _| {})
        }
    }

    struct DisplayOnHoverTestView {
        target_left: Pixels,
        button: Entity<RevealedOnHoverButton>,
    }

    impl Render for DisplayOnHoverTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().relative().size_full().child(
                div()
                    .id("row")
                    .group("row")
                    .absolute()
                    .left(self.target_left)
                    .top_0()
                    .size(px(20.))
                    .child(
                        div()
                            .id("shown-on-hover")
                            .size_full()
                            .hidden()
                            .hover(|style| style.flex())
                            .child(self.button.clone()),
                    )
                    .child(
                        div()
                            .size_full()
                            .hidden()
                            .group_hover("row", |style| style.flex())
                            .child(self.button.clone()),
                    ),
            )
        }
    }

    #[gpui::test]
    fn interaction_state_is_allocated_only_for_installed_handlers(cx: &mut TestAppContext) {
        struct View;

        impl Render for View {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .child(div().id("label"))
                    .child(div().id("button").size(px(20.)).on_click(|_, _, _| {}))
                    .child(canvas(
                        |_, _, _| (),
                        |_, _, window, _| {
                            for id in ["label", "button"] {
                                window.with_global_id(id.into(), |global_id, window| {
                                    window.with_element_state_mut::<InteractiveElementState, _>(
                                        global_id,
                                        |state, _| {
                                            let state = state.as_ref().unwrap();
                                            assert_eq!(
                                                state.clicked_state.is_some(),
                                                id == "button"
                                            );
                                            assert!(state.pending_keyboard_down.is_none());
                                        },
                                    );
                                });
                            }
                        },
                    ))
            }
        }

        let (_, cx) = cx.add_window_view(|_, _| View);
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[gpui::test]
    fn clickable_cursor_needs_no_mouse_move_listeners(cx: &mut TestAppContext) {
        struct DragPreview;

        impl Render for DragPreview {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        struct Button {
            clicks: Rc<Cell<usize>>,
            clickable: bool,
            draggable: bool,
        }

        impl Render for Button {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let clicks = self.clicks.clone();
                div().size_full().child(
                    div()
                        .id("button")
                        .size(px(50.))
                        .cursor_pointer()
                        .when(self.clickable, |button| {
                            button.on_click(move |_, _, _| clicks.set(clicks.get() + 1))
                        })
                        .when(self.draggable, |button| {
                            button.on_drag((), |_, _, _, cx| cx.new(|_| DragPreview))
                        }),
                )
            }
        }

        let clicks = Rc::new(Cell::new(0));
        let (view, cx) = cx.add_window_view(|_, _| Button {
            clicks: clicks.clone(),
            clickable: true,
            draggable: true,
        });
        let mut listeners_with = |clickable: bool, draggable: bool| {
            view.update(cx, |view, cx| {
                view.clickable = clickable;
                view.draggable = draggable;
                cx.notify();
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window
                    .rendered_frame
                    .mouse_listeners
                    .iter()
                    .flatten()
                    .count()
            })
        };
        let draggable = listeners_with(true, true);
        let clickable = listeners_with(true, false);
        assert_eq!(draggable, clickable + 1);

        let position = point(px(10.), px(10.));
        cx.simulate_mouse_move(position, None, crate::Modifiers::default());
        assert_eq!(
            cx.update(|window, _| window.rendered_frame.cursor_style(window)),
            Some(crate::CursorStyle::PointingHand)
        );
        cx.simulate_click(position, crate::Modifiers::default());
        assert_eq!(clicks.get(), 1);
    }

    #[gpui::test]
    fn children_hidden_at_prepaint_are_not_painted_when_hover_shows_them(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, cx| DisplayOnHoverTestView {
            target_left: px(40.),
            button: cx.new(|_| RevealedOnHoverButton),
        });
        let any_window = AnyWindowHandle::from(window);
        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_mouse_move(point(px(10.), px(10.)), cx);
        })
        .unwrap();
        for left in [px(0.), px(40.), px(0.)] {
            window
                .update(cx, |view, _, cx| {
                    view.target_left = left;
                    cx.notify();
                })
                .unwrap();
            cx.update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
    }

    #[gpui::test]
    fn default_hover_listener_updates_when_layout_changes_under_stationary_mouse(
        cx: &mut TestAppContext,
    ) {
        let hover_transitions = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let hover_transitions = hover_transitions.clone();
            move |_, _| HoverListenerLayoutTestView {
                target_left: px(40.),
                hover_transitions,
            }
        });
        let any_window = AnyWindowHandle::from(window);

        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_mouse_move(point(px(10.), px(10.)), cx);
        })
        .unwrap();
        assert!(hover_transitions.borrow().is_empty());

        window
            .update(cx, |view, _, cx| {
                view.target_left = px(0.);
                cx.notify();
            })
            .unwrap();
        cx.update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true]);

        window
            .update(cx, |view, _, cx| {
                view.target_left = px(40.);
                cx.notify();
            })
            .unwrap();
        cx.update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true, false]);
    }

    #[gpui::test]
    fn default_hover_listener_ends_after_key_press(cx: &mut TestAppContext) {
        let hover_transitions = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let hover_transitions = hover_transitions.clone();
            move |_, _| HoverListenerLayoutTestView {
                target_left: px(0.),
                hover_transitions,
            }
        });
        let any_window = AnyWindowHandle::from(window);

        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_mouse_move(point(px(10.), px(10.)), cx);
        })
        .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true]);

        key_down(cx, any_window, "a");
        cx.update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true, false]);
    }

    struct HoverListenerModeLayoutTestView {
        target_left: Pixels,
        hover_transitions: Rc<RefCell<Vec<bool>>>,
    }

    impl Render for HoverListenerModeLayoutTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let hover_transitions = self.hover_transitions.clone();
            div().relative().size_full().child(
                div()
                    .id("hover-target")
                    .absolute()
                    .left(self.target_left)
                    .top_0()
                    .size(px(20.))
                    .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                    .on_hover(move |is_hovered, _, _| {
                        hover_transitions.borrow_mut().push(*is_hovered);
                    }),
            )
        }
    }

    #[gpui::test]
    fn input_modality_independent_hover_listener_updates_after_key_press(cx: &mut TestAppContext) {
        let hover_transitions = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let hover_transitions = hover_transitions.clone();
            move |_, _| HoverListenerModeLayoutTestView {
                target_left: px(40.),
                hover_transitions,
            }
        });
        let any_window = AnyWindowHandle::from(window);
        let pointer_position = point(px(10.), px(10.));

        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_mouse_move(pointer_position, cx);
        })
        .unwrap();
        assert!(hover_transitions.borrow().is_empty());

        key_down(cx, any_window, "a");
        window
            .update(cx, |view, _, cx| {
                view.target_left = px(0.);
                cx.notify();
            })
            .unwrap();
        cx.update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true]);

        key_down(cx, any_window, "b");
        cx.update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true]);

        cx.update_window(any_window, |_, window, cx| {
            window.simulate_mouse_move(point(px(30.), px(10.)), cx);
        })
        .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true, false]);

        cx.update_window(any_window, |_, window, cx| {
            window.simulate_mouse_move(pointer_position, cx);
            window.dispatch_event(
                MouseExitEvent {
                    position: pointer_position,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true, false, true, false]);
    }

    #[gpui::test]
    fn default_hover_listener_remains_hovered_during_stationary_mouse_press(
        cx: &mut TestAppContext,
    ) {
        let hover_transitions = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let hover_transitions = hover_transitions.clone();
            move |_, _| HoverListenerLayoutTestView {
                target_left: px(0.),
                hover_transitions,
            }
        });
        let any_window = AnyWindowHandle::from(window);
        let mouse_position = point(px(10.), px(10.));

        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_mouse_move(mouse_position, cx);
        })
        .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true]);

        cx.update_window(any_window, |_, window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    position: mouse_position,
                    button: MouseButton::Left,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true]);

        cx.update_window(any_window, |_, window, cx| {
            window.dispatch_event(
                MouseUpEvent {
                    position: mouse_position,
                    button: MouseButton::Left,
                    modifiers: Default::default(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(*hover_transitions.borrow(), [true]);
    }

    struct TestTooltipView;

    impl Render for TestTooltipView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(20.)).h(px(20.)).child("tooltip")
        }
    }

    type CapturedActiveTooltip = Rc<RefCell<Option<Weak<RefCell<Option<ActiveTooltip>>>>>>;

    struct TooltipCaptureElement {
        child: AnyElement,
        captured_active_tooltip: CapturedActiveTooltip,
    }

    impl Element for TooltipCaptureElement {
        type RequestLayoutState = ();
        type PrepaintState = ();

        fn id(&self) -> Option<ElementId> {
            None
        }

        fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _id: Option<&GlobalElementId>,
            _inspector_id: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, Self::RequestLayoutState) {
            (self.child.request_layout(window, cx), ())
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
            self.child.prepaint(window, cx);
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
            self.child.paint(window, cx);
            window.with_global_id("target".into(), |global_id, window| {
                window.with_element_state::<InteractiveElementState, _>(
                    global_id,
                    |state, _window| {
                        let state = state.unwrap();
                        *self.captured_active_tooltip.borrow_mut() =
                            state.active_tooltip.as_ref().map(Rc::downgrade);
                        ((), state)
                    },
                )
            });
        }
    }

    struct TooltipOwner {
        captured_active_tooltip: CapturedActiveTooltip,
        show_delay_override: Option<Duration>,
        swallows_exits: bool,
        tooltips_built: Rc<Cell<usize>>,
    }

    impl Render for TooltipOwner {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let tooltips_built = self.tooltips_built.clone();
            TooltipCaptureElement {
                child: div()
                    .size_full()
                    .child(
                        div()
                            .id("target")
                            .w(px(50.))
                            .h(px(50.))
                            .tooltip(move |_, cx| {
                                tooltips_built.set(tooltips_built.get() + 1);
                                cx.new(|_| TestTooltipView).into()
                            })
                            .when_some(self.show_delay_override, |this, delay| {
                                this.tooltip_show_delay(delay)
                            }),
                    )
                    .when(self.swallows_exits, |this| {
                        this.child(canvas(
                            |_, _, _| {},
                            |_, _, window, _| {
                                window.on_mouse_event(|_: &MouseExitEvent, phase, _, cx| {
                                    if phase.capture() {
                                        cx.stop_propagation();
                                    }
                                })
                            },
                        ))
                    })
                    .into_any_element(),
                captured_active_tooltip: self.captured_active_tooltip.clone(),
            }
        }
    }

    #[test]
    fn scroll_handle_aligns_wide_children_to_left_edge() {
        let handle = ScrollHandle::new();
        {
            let mut state = handle.0.borrow_mut();
            state.bounds = Bounds::new(point(px(0.), px(0.)), size(px(80.), px(20.)));
            state.child_bounds = vec![Bounds::new(point(px(25.), px(0.)), size(px(200.), px(20.)))];
            state.overflow.x = Overflow::Scroll;
            state.active_item = Some(ScrollActiveItem {
                index: 0,
                strategy: ScrollStrategy::default(),
            });
        }

        handle.scroll_to_active_item();

        assert_eq!(handle.offset().x, px(-25.));
    }

    #[test]
    fn scroll_handle_aligns_tall_children_to_top_edge() {
        let handle = ScrollHandle::new();
        {
            let mut state = handle.0.borrow_mut();
            state.bounds = Bounds::new(point(px(0.), px(0.)), size(px(20.), px(80.)));
            state.child_bounds = vec![Bounds::new(point(px(0.), px(25.)), size(px(20.), px(200.)))];
            state.overflow.y = Overflow::Scroll;
            state.active_item = Some(ScrollActiveItem {
                index: 0,
                strategy: ScrollStrategy::default(),
            });
        }

        handle.scroll_to_active_item();

        assert_eq!(handle.offset().y, px(-25.));
    }

    #[test]
    fn long_press_shows_tooltip_until_touch_ends() {
        let (mut test_app, any_window, captured_active_tooltip) = create_tooltip_owner_test(None);
        let active_tooltip = captured_active_tooltip
            .borrow()
            .clone()
            .unwrap()
            .upgrade()
            .unwrap();
        let touch_id = TouchId(1);
        let touch_position = point(px(49.), px(10.));

        test_app
            .update_window(any_window, |_, window, cx| {
                window.dispatch_event(
                    TouchEvent {
                        id: touch_id,
                        phase: TouchPhase::Started,
                        position: touch_position,
                        predicted_position: None,
                        force: None,
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();
        test_app
            .dispatcher
            .advance_clock(GestureTuning::default().long_press_duration + Duration::from_millis(1));
        test_app.run_until_parked();

        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::Visible { .. })
        ));

        let moved_position = point(px(55.), px(10.));
        test_app
            .update_window(any_window, |_, window, cx| {
                window.dispatch_event(
                    TouchEvent {
                        id: touch_id,
                        phase: TouchPhase::Moved,
                        position: moved_position,
                        predicted_position: None,
                        force: None,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.draw(cx).clear(cx);
            })
            .unwrap();
        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::Visible { .. })
        ));

        test_app
            .update_window(any_window, |_, window, cx| {
                window.dispatch_event(
                    TouchEvent {
                        id: touch_id,
                        phase: TouchPhase::Ended,
                        position: moved_position,
                        predicted_position: None,
                        force: None,
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();

        assert!(active_tooltip.borrow().is_none());
    }

    fn setup_tooltip_owner_test(
        show_delay_override: Option<Duration>,
    ) -> (
        TestAppContext,
        crate::AnyWindowHandle,
        CapturedActiveTooltip,
    ) {
        let (mut test_app, any_window, captured_active_tooltip) =
            create_tooltip_owner_test(show_delay_override);

        test_app
            .update_window(any_window, |_, window, cx| {
                window.dispatch_event(
                    MouseMoveEvent {
                        position: point(px(10.), px(10.)),
                        modifiers: Default::default(),
                        pressed_button: None,
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();

        test_app
            .update_window(any_window, |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();

        (test_app, any_window, captured_active_tooltip)
    }

    fn create_tooltip_owner_test(
        show_delay_override: Option<Duration>,
    ) -> (
        TestAppContext,
        crate::AnyWindowHandle,
        CapturedActiveTooltip,
    ) {
        create_tooltip_owner(show_delay_override, false, Rc::default())
    }

    fn create_tooltip_owner(
        show_delay_override: Option<Duration>,
        swallows_exits: bool,
        tooltips_built: Rc<Cell<usize>>,
    ) -> (
        TestAppContext,
        crate::AnyWindowHandle,
        CapturedActiveTooltip,
    ) {
        let mut test_app = TestAppContext::single();
        let captured_active_tooltip: CapturedActiveTooltip = Rc::new(RefCell::new(None));
        let window = test_app.add_window({
            let captured_active_tooltip = captured_active_tooltip.clone();
            move |_, _| TooltipOwner {
                captured_active_tooltip,
                show_delay_override,
                swallows_exits,
                tooltips_built,
            }
        });
        let any_window = window.into();

        test_app
            .update_window(any_window, |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();

        (test_app, any_window, captured_active_tooltip)
    }

    #[test]
    fn tooltip_waiting_for_show_is_released_when_its_owner_disappears() {
        let (mut test_app, any_window, captured_active_tooltip) = setup_tooltip_owner_test(None);

        let weak_active_tooltip = captured_active_tooltip.borrow().clone().unwrap();
        let active_tooltip = weak_active_tooltip.upgrade().unwrap();
        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::WaitingForShow { .. })
        ));

        test_app
            .update_window(any_window, |_, window, _| {
                window.remove_window();
            })
            .unwrap();
        test_app.run_until_parked();
        drop(active_tooltip);

        assert!(weak_active_tooltip.upgrade().is_none());
    }

    fn leave_tooltip_owner(test_app: &mut TestAppContext, any_window: crate::AnyWindowHandle) {
        test_app
            .update_window(any_window, |_, window, cx| {
                window.dispatch_event(
                    MouseExitEvent {
                        position: point(px(10.), px(10.)),
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                window.draw(cx).clear(cx);
            })
            .unwrap();
        test_app.run_until_parked();
    }

    #[test]
    fn a_pending_tooltip_never_shows_after_the_pointer_leaves_the_window() {
        let (mut test_app, any_window, captured_active_tooltip) = setup_tooltip_owner_test(None);
        let active_tooltip = captured_active_tooltip
            .borrow()
            .clone()
            .unwrap()
            .upgrade()
            .unwrap();

        leave_tooltip_owner(&mut test_app, any_window);
        test_app
            .dispatcher
            .advance_clock(DEFAULT_TOOLTIP_SHOW_DELAY * 2);
        test_app.run_until_parked();
        test_app
            .update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        assert!(
            active_tooltip.borrow().is_none(),
            "the tooltip showed for a pointer that left the window"
        );
    }

    struct SwallowedExitOwner {
        test_app: TestAppContext,
        any_window: crate::AnyWindowHandle,
        tooltips_built: Rc<Cell<usize>>,
    }

    impl SwallowedExitOwner {
        fn new() -> Self {
            let tooltips_built = Rc::<Cell<usize>>::default();
            let (test_app, any_window, _) =
                create_tooltip_owner(None, true, tooltips_built.clone());
            Self {
                test_app,
                any_window,
                tooltips_built,
            }
        }

        fn dispatch(&mut self, event: crate::PlatformInput) {
            self.test_app
                .update_window(self.any_window, |_, window, cx| {
                    window.dispatch_event(event, cx);
                })
                .unwrap();
        }

        fn move_in(&mut self) {
            self.dispatch(
                MouseMoveEvent {
                    position: point(px(10.), px(10.)),
                    pressed_button: None,
                    modifiers: Default::default(),
                }
                .to_platform_input(),
            );
        }

        fn leave(&mut self) {
            self.dispatch(
                MouseExitEvent {
                    position: point(px(10.), px(10.)),
                    ..Default::default()
                }
                .to_platform_input(),
            );
        }

        fn wait(&mut self, by: Duration) -> usize {
            self.test_app.dispatcher.advance_clock(by);
            self.test_app.run_until_parked();
            self.tooltips_built.get()
        }
    }

    #[test]
    fn a_pending_tooltip_never_builds_after_an_exit_another_listener_swallows() {
        let mut owner = SwallowedExitOwner::new();
        let dwell = DEFAULT_TOOLTIP_SHOW_DELAY / 2;
        owner.move_in();
        owner.wait(dwell);
        owner.leave();
        assert_eq!(
            owner.wait(dwell + Duration::from_millis(1)),
            0,
            "the dwell before a swallowed exit built the tooltip"
        );
    }

    #[test]
    fn a_pending_tooltip_waits_a_fresh_delay_when_the_pointer_comes_back_early() {
        let mut owner = SwallowedExitOwner::new();
        let dwell = DEFAULT_TOOLTIP_SHOW_DELAY / 2;
        owner.move_in();
        owner.wait(dwell);
        owner.leave();
        owner.wait(Duration::from_millis(50));
        owner.move_in();
        assert_eq!(
            owner.wait(dwell),
            0,
            "coming back kept the dwell from before the exit"
        );
        assert_eq!(
            owner.wait(dwell - Duration::from_millis(1)),
            0,
            "coming back waits the full delay again"
        );
        assert_eq!(
            owner.wait(Duration::from_millis(2)),
            1,
            "the tooltip shows after a fresh full delay"
        );
    }

    #[test]
    fn a_shown_tooltip_hides_on_the_next_paint_after_the_pointer_leaves_the_window() {
        let (mut test_app, any_window, captured_active_tooltip) = setup_tooltip_owner_test(None);
        let active_tooltip = captured_active_tooltip
            .borrow()
            .clone()
            .unwrap()
            .upgrade()
            .unwrap();
        test_app
            .dispatcher
            .advance_clock(DEFAULT_TOOLTIP_SHOW_DELAY);
        test_app.run_until_parked();
        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::Visible { .. })
        ));

        leave_tooltip_owner(&mut test_app, any_window);
        test_app
            .update_window(any_window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        assert!(
            active_tooltip.borrow().is_none(),
            "the tooltip stayed up for a pointer that left the window"
        );
    }

    #[test]
    fn tooltip_respects_custom_show_delay() {
        let extra_delay = Duration::from_secs(1);
        let show_delay_override = DEFAULT_TOOLTIP_SHOW_DELAY + extra_delay;
        let (test_app, _any_window, captured_active_tooltip) =
            setup_tooltip_owner_test(Some(show_delay_override));

        let weak_active_tooltip = captured_active_tooltip.borrow().clone().unwrap();
        let active_tooltip = weak_active_tooltip.upgrade().unwrap();

        test_app
            .dispatcher
            .advance_clock(DEFAULT_TOOLTIP_SHOW_DELAY);
        test_app.run_until_parked();

        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::WaitingForShow { .. })
        ));

        test_app.dispatcher.advance_clock(extra_delay);
        test_app.run_until_parked();

        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::Visible { .. })
        ));
    }

    #[test]
    fn tooltip_is_released_when_its_owner_disappears() {
        let (mut test_app, any_window, captured_active_tooltip) = setup_tooltip_owner_test(None);

        let weak_active_tooltip = captured_active_tooltip.borrow().clone().unwrap();
        let active_tooltip = weak_active_tooltip.upgrade().unwrap();

        test_app
            .dispatcher
            .advance_clock(DEFAULT_TOOLTIP_SHOW_DELAY);
        test_app.run_until_parked();

        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::Visible { .. })
        ));

        test_app
            .update_window(any_window, |_, window, _| {
                window.remove_window();
            })
            .unwrap();
        test_app.run_until_parked();
        drop(active_tooltip);

        assert!(weak_active_tooltip.upgrade().is_none());
    }

    #[test]
    fn tooltip_hides_after_mouse_leaves_origin() {
        let (mut test_app, any_window, captured_active_tooltip) = setup_tooltip_owner_test(None);

        let weak_active_tooltip = captured_active_tooltip.borrow().clone().unwrap();
        let active_tooltip = weak_active_tooltip.upgrade().unwrap();

        test_app
            .dispatcher
            .advance_clock(DEFAULT_TOOLTIP_SHOW_DELAY);
        test_app.run_until_parked();

        assert!(matches!(
            active_tooltip.borrow().as_ref(),
            Some(ActiveTooltip::Visible { .. })
        ));

        test_app
            .update_window(any_window, |_, window, cx| {
                window.dispatch_event(
                    MouseMoveEvent {
                        position: point(px(75.), px(75.)),
                        modifiers: Default::default(),
                        pressed_button: None,
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();

        assert!(active_tooltip.borrow().is_none());
    }

    struct MouseDownOutOwner {
        mouse_down_out_count: Rc<RefCell<usize>>,
    }

    impl Render for MouseDownOutOwner {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let mouse_down_out_count = self.mouse_down_out_count.clone();
            div()
                .size_full()
                .child(div().id("target").w(px(50.)).h(px(50.)).on_mouse_down_out(
                    move |_, _, _| {
                        *mouse_down_out_count.borrow_mut() += 1;
                    },
                ))
        }
    }

    #[test]
    fn mouse_down_out_is_suppressed_while_window_prompt_is_active() {
        let mut test_app = TestAppContext::single();
        let mouse_down_out_count = Rc::new(RefCell::new(0));
        let window = test_app.add_window({
            let mouse_down_out_count = mouse_down_out_count.clone();
            move |_, _| MouseDownOutOwner {
                mouse_down_out_count,
            }
        });
        let any_window: AnyWindowHandle = window.into();

        fn dispatch_mouse_down_outside_target(
            test_app: &mut TestAppContext,
            any_window: AnyWindowHandle,
        ) {
            test_app
                .update_window(any_window, |_, window, cx| {
                    window.dispatch_event(
                        MouseDownEvent {
                            position: point(px(75.), px(75.)),
                            button: MouseButton::Left,
                            modifiers: Default::default(),
                            click_count: 1,
                            first_mouse: false,
                        }
                        .to_platform_input(),
                        cx,
                    );
                })
                .unwrap();
        }

        test_app
            .update_window(any_window, |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();

        dispatch_mouse_down_outside_target(&mut test_app, any_window);
        assert_eq!(
            *mouse_down_out_count.borrow(),
            1,
            "mouse down outside the element should fire mouse-down-out listeners"
        );

        test_app
            .update_window(any_window, |_, window, cx| {
                cx.set_prompt_builder(crate::fallback_prompt_renderer);
                let _receiver =
                    window.prompt(crate::PromptLevel::Warning, "message", None, &["Ok"], cx);
                assert!(window.has_active_prompt());
                window.draw(cx).clear(cx);
            })
            .unwrap();

        dispatch_mouse_down_outside_target(&mut test_app, any_window);
        assert_eq!(
            *mouse_down_out_count.borrow(),
            1,
            "mouse down over an active prompt should not fire mouse-down-out listeners"
        );
    }

    #[test]
    fn touch_tap_out_fires_once_after_release() {
        let mut test_app = TestAppContext::single();
        let mouse_down_out_count = Rc::new(RefCell::new(0));
        let window = test_app.add_window({
            let mouse_down_out_count = mouse_down_out_count.clone();
            move |_, _| MouseDownOutOwner {
                mouse_down_out_count,
            }
        });
        let any_window: AnyWindowHandle = window.into();

        test_app
            .update_window(any_window, |_, window, cx| {
                window.draw(cx).clear(cx);
                let started = TouchEvent {
                    id: TouchId(1),
                    phase: TouchPhase::Started,
                    position: point(px(75.), px(75.)),
                    force: None,
                    predicted_position: None,
                };
                window.dispatch_event(started.clone().to_platform_input(), cx);
                assert_eq!(*mouse_down_out_count.borrow(), 0);
                window.dispatch_event(
                    TouchEvent {
                        phase: TouchPhase::Ended,
                        ..started
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();

        assert_eq!(
            *mouse_down_out_count.borrow(),
            1,
            "a touch tap outside the element should use mouse-down-out listeners"
        );
    }

    #[crate::test]
    fn touch_pan_and_cancel_do_not_fire_mouse_down_out(cx: &mut TestAppContext) {
        let mouse_down_out_count = Rc::new(RefCell::new(0));
        let window = cx.add_window({
            let mouse_down_out_count = mouse_down_out_count.clone();
            move |_, _| MouseDownOutOwner {
                mouse_down_out_count,
            }
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            for (id, samples) in [
                (
                    TouchId(1),
                    [
                        (TouchPhase::Started, 100.),
                        (TouchPhase::Moved, 75.),
                        (TouchPhase::Ended, 75.),
                    ],
                ),
                (
                    TouchId(2),
                    [
                        (TouchPhase::Started, 100.),
                        (TouchPhase::Moved, 100.),
                        (TouchPhase::Cancelled, 100.),
                    ],
                ),
            ] {
                for (phase, vertical_position) in samples {
                    window.dispatch_event(
                        TouchEvent {
                            id,
                            phase,
                            position: point(px(75.), px(vertical_position)),
                            predicted_position: None,
                            force: None,
                        }
                        .to_platform_input(),
                        cx,
                    );
                }
            }
        })
        .unwrap();
        assert_eq!(*mouse_down_out_count.borrow(), 0);
    }

    #[test]
    fn test_accessibility_id_builder_writes_author_id() {
        let mut element = div()
            .id("buffer-font-size")
            .accessibility_id("settings.buffer-font-size");
        let mut node = accesskit::Node::new(accesskit::Role::SpinButton);

        element.interactivity().write_a11y_info(&mut node);

        assert_eq!(node.author_id(), Some("settings.buffer-font-size"));
    }

    #[test]
    fn test_write_a11y_info_string_and_numeric_properties() {
        let mut interactivity = Interactivity::default();
        interactivity.aria.author_id = Some("settings.buffer-font-size".into());
        interactivity.aria.label = Some("Buffer Font Size".into());
        interactivity.aria.value = Some("15".into());
        interactivity.aria.placeholder = Some("Search".into());
        interactivity.aria.numeric_value = Some(15.0);
        interactivity.aria.min_numeric_value = Some(6.0);
        interactivity.aria.max_numeric_value = Some(72.0);
        interactivity.aria.numeric_value_step = Some(1.0);

        let mut node = accesskit::Node::new(accesskit::Role::SpinButton);
        interactivity.write_a11y_info(&mut node);

        assert_eq!(node.author_id(), Some("settings.buffer-font-size"));
        assert_eq!(node.label(), Some("Buffer Font Size"));
        assert_eq!(node.value(), Some("15"));
        assert_eq!(node.placeholder(), Some("Search"));
        assert_eq!(node.numeric_value(), Some(15.0));
        assert_eq!(node.min_numeric_value(), Some(6.0));
        assert_eq!(node.max_numeric_value(), Some(72.0));
        assert_eq!(node.numeric_value_step(), Some(1.0));
    }

    /// Two focusable, clickable elements ("a" and "b") used to exercise the
    /// Enter/Space -> synthesized click press/release pairing.
    struct KeyboardActivationTest {
        focus_a: FocusHandle,
        focus_b: FocusHandle,
        clicks: Rc<RefCell<Vec<&'static str>>>,
    }

    impl Render for KeyboardActivationTest {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let clicks_a = self.clicks.clone();
            let clicks_b = self.clicks.clone();
            div()
                .size_full()
                .child(
                    div()
                        .id("a")
                        .w(px(50.))
                        .h(px(50.))
                        .track_focus(&self.focus_a)
                        .on_click(move |_, _, _| clicks_a.borrow_mut().push("a")),
                )
                .child(
                    div()
                        .id("b")
                        .w(px(50.))
                        .h(px(50.))
                        .track_focus(&self.focus_b)
                        .on_click(move |_, _, _| clicks_b.borrow_mut().push("b")),
                )
        }
    }

    fn setup_keyboard_activation_test() -> (
        TestAppContext,
        AnyWindowHandle,
        Rc<RefCell<Vec<&'static str>>>,
        FocusHandle,
        FocusHandle,
    ) {
        let mut cx = TestAppContext::single();
        let (focus_a, focus_b) = cx.update(|cx| (cx.focus_handle(), cx.focus_handle()));
        let clicks: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let focus_a = focus_a.clone();
            let focus_b = focus_b.clone();
            let clicks = clicks.clone();
            move |_, _| KeyboardActivationTest {
                focus_a,
                focus_b,
                clicks,
            }
        });
        (cx, window.into(), clicks, focus_a, focus_b)
    }

    /// Move focus to `handle`, flush effects, then paint so the newly focused
    /// element registers its key handlers for the next dispatched event.
    fn focus_and_draw(cx: &mut TestAppContext, window: AnyWindowHandle, handle: &FocusHandle) {
        cx.update_window(window, |_, window, cx| window.focus(handle, cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }

    fn key_down(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
        let os = cx.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
    }

    fn key_up(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
        let os = cx.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        })
        .unwrap();
    }

    /// Pressing and releasing Enter on the same focused element fires a click.
    #[test]
    fn keyboard_activation_fires_click_on_same_element() {
        let (mut cx, window, clicks, focus_a, _focus_b) = setup_keyboard_activation_test();

        focus_and_draw(&mut cx, window, &focus_a);
        key_down(&mut cx, window, "enter");
        key_up(&mut cx, window, "enter");

        assert_eq!(*clicks.borrow(), vec!["a"]);
    }

    /// A key-down whose key-up lands on a *different* element (because focus
    /// moved in between) must not leak a synthesized click onto the newly
    /// focused element. This is the core regression: previously the key-up
    /// handler fired unconditionally on whatever was focused at key-up time.
    #[test]
    fn keyboard_activation_does_not_leak_across_focus_change() {
        let (mut cx, window, clicks, focus_a, focus_b) = setup_keyboard_activation_test();

        // Enter pressed while "a" is focused...
        focus_and_draw(&mut cx, window, &focus_a);
        key_down(&mut cx, window, "enter");

        // ...focus moves to "b" before the release (as a confirm action would)...
        focus_and_draw(&mut cx, window, &focus_b);
        key_up(&mut cx, window, "enter");

        // ...so neither element is clicked: "a" never saw the up, and "b"
        // never saw the down.
        assert!(clicks.borrow().is_empty(), "clicks: {:?}", clicks.borrow());
    }

    /// A keydown whose flag is left pending because focus moved away before
    /// the keyup must not fire a click when focus later *returns* to the same
    /// element (the menu trigger reopening case). The stamped focus generation
    /// no longer matches, so the stale pending state is ignored.
    #[test]
    fn keyboard_activation_does_not_leak_when_focus_returns() {
        let (mut cx, window, clicks, focus_a, focus_b) = setup_keyboard_activation_test();

        // Enter pressed on "a"...
        focus_and_draw(&mut cx, window, &focus_a);
        key_down(&mut cx, window, "enter");

        // ...focus leaves "a" before its keyup (so the pending state is never
        // consumed), then comes back to "a"...
        focus_and_draw(&mut cx, window, &focus_b);
        focus_and_draw(&mut cx, window, &focus_a);
        key_up(&mut cx, window, "enter");

        // ...and the now-stale pending keydown must not fire a click.
        assert!(clicks.borrow().is_empty(), "clicks: {:?}", clicks.borrow());
    }

    /// A non-activation key *released* during the press must cancel the pending
    /// activation. For the sequence escape-down, space-down, escape-up,
    /// space-up the space forms a clean down/up pair, but the intervening
    /// escape-up means this isn't a plain space activation, so no click fires.
    #[test]
    fn keyboard_activation_cleared_by_intervening_key_release() {
        let (mut cx, window, clicks, focus_a, _focus_b) = setup_keyboard_activation_test();

        focus_and_draw(&mut cx, window, &focus_a);
        key_down(&mut cx, window, "escape");
        key_down(&mut cx, window, "space");
        key_up(&mut cx, window, "escape");
        key_up(&mut cx, window, "space");

        assert!(clicks.borrow().is_empty(), "clicks: {:?}", clicks.borrow());
    }

    /// The flag is a single activation marker, not keyed by which activation
    /// key was used, so a Space down paired with an Enter up on the same
    /// element still fires a click.
    #[test]
    fn keyboard_activation_does_not_distinguish_space_and_enter() {
        let (mut cx, window, clicks, focus_a, _focus_b) = setup_keyboard_activation_test();

        focus_and_draw(&mut cx, window, &focus_a);
        key_down(&mut cx, window, "space");
        key_up(&mut cx, window, "enter");

        assert_eq!(*clicks.borrow(), vec!["a"]);
    }

    /// A non-activation key pressed between the activation down and up clears
    /// the pending flag, suppressing the click.
    #[test]
    fn keyboard_activation_cleared_by_intervening_keydown() {
        let (mut cx, window, clicks, focus_a, _focus_b) = setup_keyboard_activation_test();

        focus_and_draw(&mut cx, window, &focus_a);
        key_down(&mut cx, window, "enter");
        key_down(&mut cx, window, "a");
        key_up(&mut cx, window, "enter");

        assert!(clicks.borrow().is_empty(), "clicks: {:?}", clicks.borrow());
    }

    /// A modified Enter (e.g. cmd-enter) is not treated as an activation key,
    /// so it neither sets the pending flag nor fires a click on release.
    #[test]
    fn keyboard_activation_ignores_modified_keys() {
        let (mut cx, window, clicks, focus_a, _focus_b) = setup_keyboard_activation_test();

        focus_and_draw(&mut cx, window, &focus_a);
        key_down(&mut cx, window, "cmd-enter");
        key_up(&mut cx, window, "cmd-enter");

        assert!(clicks.borrow().is_empty(), "clicks: {:?}", clicks.borrow());
    }

    /// Two sibling tab groups, each a focusable container that is *not* itself a
    /// tab stop and holds a single tab stop. Mirrors how the title bar and
    /// status bar expose their controls as ARIA toolbars.
    struct TabGroupFocus {
        group_a: FocusHandle,
        item_a: FocusHandle,
        group_b: FocusHandle,
        item_b: FocusHandle,
    }

    impl Render for TabGroupFocus {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            fn group(container: &FocusHandle, item: &FocusHandle) -> Div {
                div()
                    .track_focus(container)
                    .tab_group()
                    .child(div().track_focus(item))
            }
            div()
                .child(group(&self.group_a, &self.item_a))
                .child(group(&self.group_b, &self.item_b))
        }
    }

    /// Focusing a tab-group container and pressing Tab (`focus_next`) must move
    /// focus to the first tab stop *inside that container*, as documented on
    /// [`InteractiveElement::tab_stop`].
    #[test]
    fn focus_next_from_tab_group_container_enters_that_group() {
        let mut cx = TestAppContext::single();
        let (group_a, item_a, group_b, item_b) = cx.update(|cx| {
            (
                cx.focus_handle(),
                cx.focus_handle().tab_stop(true),
                cx.focus_handle(),
                cx.focus_handle().tab_stop(true),
            )
        });
        let window: AnyWindowHandle = cx
            .add_window({
                let (group_a, item_a, group_b, item_b) =
                    (group_a, item_a, group_b.clone(), item_b.clone());
                move |_, _| TabGroupFocus {
                    group_a,
                    item_a,
                    group_b,
                    item_b,
                }
            })
            .into();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // Focus the *second* group's container, then advance like Tab would.
        let focused = cx
            .update_window(window, |_, window, cx| {
                window.focus(&group_b, cx);
                window.focus_next(cx);
                window.focused(cx).map(|handle| handle.id)
            })
            .unwrap();

        assert_eq!(focused, Some(item_b.id));
    }

    struct ScrollView(Option<AnyElement>);

    impl ScrollView {
        fn wrap(element: impl IntoElement, cx: &mut App) -> AnyElement {
            cx.new(|_| ScrollView(Some(element.into_any_element())))
                .into_any_element()
        }
    }

    impl Render for ScrollView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.take().unwrap()
        }
    }

    #[gpui::test]
    fn padding_across_zero_does_not_create_scroll_overflow(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| window.set_scale_factor(1.));
        let handle = ScrollHandle::new();
        cx.draw(Point::default(), size(px(128.), px(128.)), |_, cx| {
            let container = div()
                .id("container")
                .absolute()
                .top(crate::relative(-0.5 / 128.))
                .size(px(64.))
                .pt(px(2.))
                .overflow_y_scroll()
                .track_scroll(&handle)
                .child(div().size_full());
            ScrollView::wrap(div().size_full().child(container), cx)
        });
        let child = handle.bounds_for_item(0).unwrap();
        assert_eq!(child.top() - handle.bounds().top(), px(1.));
        assert_eq!(child.bottom(), handle.bounds().bottom());
        assert_eq!(handle.max_offset().y, px(0.));
    }

    #[gpui::test]
    fn scroll_extent_uses_containing_width_for_percentage_padding(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let handle = ScrollHandle::new();
        cx.draw(Point::default(), size(px(400.), px(100.)), |_, cx| {
            let container = div()
                .id("container")
                .w(px(200.))
                .h(px(100.))
                .py(crate::relative(0.1))
                .overflow_y_scroll()
                .track_scroll(&handle)
                .child(div().w_full().h(px(60.)));
            ScrollView::wrap(div().size_full().child(container), cx)
        });
        assert_eq!(handle.bounds_for_item(0).unwrap().top(), px(40.));
        assert_eq!(handle.max_offset().y, px(40.));
    }

    #[gpui::test]
    fn lists_use_containing_width_for_percentage_padding(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let state = crate::ListState::new(3, crate::ListAlignment::Top, px(0.)).measure_all();
        let handle = crate::UniformListScrollHandle::new();
        cx.draw(Point::default(), size(px(400.), px(100.)), |_, cx| {
            let list = crate::list(state.clone(), |_, _, _| div().h(px(20.)).into_any())
                .size_full()
                .py(crate::relative(0.1));
            let uniform = crate::uniform_list("rows", 3, |range, _, _| {
                range.map(|_| div().h(px(20.))).collect()
            })
            .track_scroll(&handle)
            .size_full()
            .py(crate::relative(0.1));
            ScrollView::wrap(div().size_full().flex().child(list).child(uniform), cx)
        });
        assert_eq!(state.max_offset_for_scrollbar().y, px(40.));
        assert_eq!(handle.0.borrow().base_handle.max_offset().y, px(40.));
    }

    #[gpui::test]
    fn test_fractional_padding_does_not_make_a_fitting_container_scrollable(
        cx: &mut TestAppContext,
    ) {
        struct PaddedContainer {
            scroll_handle: ScrollHandle,
        }

        impl Render for PaddedContainer {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                // 4.25px of padding snaps to 4px in layout, so a 42px child
                // fits the 50px box exactly.
                div().size_full().child(
                    div()
                        .id("container")
                        .h(px(50.))
                        .w(px(100.))
                        .py(px(4.25))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll_handle)
                        .child(div().w_full().h(px(42.))),
                )
            }
        }

        let scroll_handle = ScrollHandle::new();
        let window: AnyWindowHandle = cx
            .add_window({
                let scroll_handle = scroll_handle.clone();
                move |_, _| PaddedContainer { scroll_handle }
            })
            .into();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        assert_eq!(scroll_handle.max_offset().y, px(0.));
    }

    #[gpui::test]
    fn test_scrolls_to_an_item_requested_before_the_first_frame(cx: &mut TestAppContext) {
        struct Strip {
            scroll_handle: ScrollHandle,
        }

        impl Render for Strip {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div().size_full().child(
                    div()
                        .id("strip")
                        .flex()
                        .h(px(20.))
                        .w(px(100.))
                        .overflow_x_scroll()
                        .track_scroll(&self.scroll_handle)
                        .children((0..5).map(|_| div().flex_none().w(px(40.)).h_full())),
                )
            }
        }

        // The handle has never been drawn, so it knows neither its element's
        // bounds nor that the element scrolls.
        let scroll_handle = ScrollHandle::new();
        scroll_handle.scroll_to_item(4);
        let window: AnyWindowHandle = cx
            .add_window({
                let scroll_handle = scroll_handle.clone();
                move |_, _| Strip { scroll_handle }
            })
            .into();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // Five 40px items in a 100px strip: the last one ends at 200px.
        assert_eq!(scroll_handle.offset().x, px(-100.));
    }

    struct ContentSizedGrid;

    impl Render for ContentSizedGrid {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let widths = [px(100.), px(200.), px(50.)];
            div().size_full().child(
                div()
                    .w_full()
                    .grid()
                    .grid_cols_max_content(widths.len() as u16)
                    .children(widths.into_iter().enumerate().map(|(index, width)| {
                        div()
                            .debug_selector(move || format!("cell-{index}"))
                            .w(width)
                            .h(px(10.))
                    })),
            )
        }
    }

    #[gpui::test]
    fn grid_cols_max_content_sizes_columns_to_their_content(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| ContentSizedGrid);
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let mut bounds = |selector: &'static str| {
            cx.update_window(window.into(), |_, window, _| {
                window.rendered_frame.debug_bounds.get(selector).copied()
            })
            .unwrap()
            .unwrap_or_else(|| panic!("{selector} was not rendered"))
        };

        assert_eq!(bounds("cell-0").origin.x, px(0.));
        assert_eq!(bounds("cell-1").origin.x, px(100.));
        assert_eq!(bounds("cell-2").origin.x, px(300.));
    }
}
