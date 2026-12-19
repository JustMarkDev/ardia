pub mod hold;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Element, ElementId, Entity, EntityId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Render, StyleRefinement,
    Window,
};

pub use hold::{Hold, RECHECK_MS, Wake};

const RECHECK: Duration = Duration::from_millis(RECHECK_MS);

type Draw<P> = fn(&P, &mut Window, &mut App) -> AnyElement;

thread_local! {
    static RECHECKS: RefCell<HashMap<EntityId, (Instant, u64)>> = RefCell::new(HashMap::new());
    static NEXT_RECHECK: Cell<u64> = const { Cell::new(0) };
}

pub fn gesturing(window: &Window) -> bool {
    window.holds_interactive_motion()
}

#[track_caller]
pub fn frame(window: &mut Window, cx: &mut App) {
    if gesturing(window) {
        recheck(window.current_view(), RECHECK, window, cx);
    } else {
        window.request_animation_frame();
    }
}

pub fn recheck(view: EntityId, after: Duration, window: &mut Window, cx: &mut App) {
    if !window.is_visible() {
        return;
    }
    let deadline = crate::sidebar::motion_clock::now() + after;
    let Some(generation) = RECHECKS.with_borrow_mut(|pending| {
        if pending.get(&view).is_some_and(|(due, _)| *due <= deadline) {
            return None;
        }
        let generation = NEXT_RECHECK.with(|next| next.replace(next.get().wrapping_add(1)));
        pending.insert(view, (deadline, generation));
        Some(generation)
    }) else {
        return;
    };
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(after).await;
            let current = RECHECKS.with_borrow_mut(|pending| {
                let current = pending.get(&view).is_some_and(|(_, at)| *at == generation);
                if current {
                    pending.remove(&view);
                }
                current
            });
            if current {
                let _ = cx.update(|window, cx| {
                    if window.is_visible() {
                        cx.notify(view);
                    }
                });
            }
        })
        .detach();
}

pub struct Ambient<P> {
    props: P,
    draw: Draw<P>,
}

impl<P: 'static> Render for Ambient<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.isolate_view(cx.weak_entity());
        (self.draw)(&self.props, window, cx)
    }
}

pub struct Isolated<P> {
    id: ElementId,
    style: StyleRefinement,
    props: Option<P>,
    draw: Draw<P>,
    child: Option<AnyElement>,
}

pub fn isolated<P: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    style: StyleRefinement,
    props: P,
    draw: Draw<P>,
) -> Isolated<P> {
    Isolated {
        id: id.into(),
        style,
        props: Some(props),
        draw,
        child: None,
    }
}

impl<P: Clone + PartialEq + 'static> Isolated<P> {
    fn view(
        &mut self,
        id: &GlobalElementId,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Ambient<P>>> {
        let props = self.props.take()?;
        let draw = self.draw;
        let (view, changed) =
            window.with_element_state(id, |kept: Option<(Entity<Ambient<P>>, P)>, _| match kept {
                Some((view, shown)) if shown == props => ((view.clone(), None), (view, shown)),
                Some((view, _)) => ((view.clone(), Some(props.clone())), (view, props)),
                None => {
                    let view = cx.new(|_| Ambient {
                        props: props.clone(),
                        draw,
                    });
                    ((view.clone(), None), (view, props))
                }
            });
        if let Some(props) = changed {
            view.update(cx, |ambient, _| ambient.props = props);
            window.invalidate_view_cache(view.entity_id());
        }
        Some(view)
    }
}

impl<P: Clone + PartialEq + 'static> Element for Isolated<P> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = self.style.clone();
        let mut child = id.and_then(|id| self.view(id, window, cx)).map_or_else(
            || gpui::Empty.into_any_element(),
            |view| view.cached(style).into_any_element(),
        );
        let layout = child.request_layout(window, cx);
        self.child = Some(child);
        (layout, ())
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
        if let Some(child) = self.child.as_mut() {
            child.prepaint(window, cx);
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
        if let Some(child) = self.child.as_mut() {
            child.paint(window, cx);
        }
    }
}
