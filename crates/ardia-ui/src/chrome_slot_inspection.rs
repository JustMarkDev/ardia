use super::*;
use gpui::{DispatchPhase, ElementId, MouseButton, MouseDownEvent};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub slot: SlotId,
    pub key: Option<String>,
    window: String,
}

#[derive(Default, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub picking: bool,
    pub selected: Option<Selection>,
    pub dim: bool,
}

thread_local! {
    static INSPECTION:RefCell<Inspection>=RefCell::default();
    static BUTTON_SCOPE:RefCell<Option<SharedString>>=const { RefCell::new(None) };
}

pub fn state() -> Inspection {
    INSPECTION.with_borrow(Clone::clone)
}

pub fn change(next: Inspection, cx: &mut App) {
    INSPECTION.with_borrow_mut(|current| *current = next);
    edit(cx, |table| {
        for revision in &mut table.revisions {
            *revision += 1;
        }
    });
}

pub fn reset(cx: &mut App) {
    if state() != Inspection::default() {
        change(Inspection::default(), cx);
    }
}

pub(super) fn is_open() -> bool {
    INSPECTION.with_borrow(|s| s.picking || s.selected.is_some())
}

pub fn picking() -> bool {
    INSPECTION.with_borrow(|s| s.picking)
}

pub fn inspecting(slot: SlotId) -> bool {
    INSPECTION.with_borrow(|s| s.picking || s.selected.as_ref().is_some_and(|v| v.slot == slot))
}

pub(super) fn track(
    slot: SlotId,
    window: &str,
    key: Option<&str>,
    child: AnyElement,
) -> AnyElement {
    let scope = matches!(
        slot,
        SlotId::SidebarRoot
            | SlotId::SidebarHeader
            | SlotId::SidebarTabRow
            | SlotId::SidebarGroupRow
            | SlotId::TabStripRoot
            | SlotId::TabStripTab
            | SlotId::ToolbarRoot
            | SlotId::ToolbarLeading
            | SlotId::ToolbarTrailing
            | SlotId::ToolbarExtensions
            | SlotId::ToolbarOmnibox
            | SlotId::BookmarksBar
            | SlotId::FindBar
    );
    let inspect = INSPECTION.with_borrow(|s| {
        s.picking
            || s.selected
                .as_ref()
                .is_some_and(|v| v.slot == slot && v.window == window && v.key.as_deref() == key)
    });
    let buttons = active(SlotId::ComponentButton);
    if !(inspect
        || (scope && (buttons || inspecting(SlotId::ComponentButton)))
        || (slot == SlotId::ComponentButton && buttons))
    {
        return child;
    }
    if private_window(window) && !shown_in(SlotId::ComponentButton, window) {
        return child;
    }
    Probe {
        child,
        scope,
        selection: Selection {
            slot,
            window: window.to_owned(),
            key: key.map(str::to_owned),
        },
    }
    .into_any_element()
}

pub fn button(id: &ElementId, kind: &str) -> Option<(SharedString, String)> {
    BUTTON_SCOPE.with_borrow(|scope| {
        scope
            .as_ref()
            .map(|window| (window.clone(), format!("{kind}/{id}")))
    })
}

pub fn render_button(target: Option<(SharedString, String)>, stock: AnyElement) -> AnyElement {
    match target {
        Some((window, key)) => compose(SlotId::ComponentButton, &window, Some(&key), || stock),
        None => stock,
    }
}

struct Probe {
    child: AnyElement,
    selection: Selection,
    scope: bool,
}

struct Restore(Option<SharedString>);

impl Drop for Restore {
    fn drop(&mut self) {
        BUTTON_SCOPE.set(self.0.take());
    }
}

impl Element for Probe {
    type RequestLayoutState = ();
    type PrepaintState = Option<(Option<gpui::HitboxLayer>, gpui::HitboxLayer)>;
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let _restore =
            Restore(BUTTON_SCOPE.replace(self.scope.then(|| self.selection.window.clone().into())));
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let pick = picking() && !private_window(&self.selection.window);
        let stack =
            (pick && self.selection.slot == SlotId::ToastRoot).then(|| window.hitbox_layer());
        self.child.prepaint(window, cx);
        pick.then(|| (stack, window.hitbox_layer()))
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layer: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (pick, selected, dim) = INSPECTION.with_borrow(|s| {
            (
                s.picking,
                s.selected.as_ref() == Some(&self.selection),
                s.dim,
            )
        });
        window.with_opacity((selected && dim).then_some(0.4), false, |window| {
            self.child.paint(window, cx)
        });
        if selected {
            window.paint_quad(gpui::outline(
                bounds,
                gpui::rgb(HIGHLIGHT_OUTLINE),
                gpui::BorderStyle::default(),
            ));
        }
        if pick && let Some((stack, layer)) = layer.take() {
            let selection = self.selection.clone();
            let bounds = bounds.intersect(&window.content_mask().bounds);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && (bounds.contains(&event.position)
                        || stack.is_some_and(|start| !start.is_hovered_at(event.position, window)))
                    && picking()
                    && layer.is_hovered_at(event.position, window)
                {
                    cx.stop_propagation();
                    change(
                        Inspection {
                            selected: Some(selection.clone()),
                            ..Default::default()
                        },
                        cx,
                    );
                }
            });
        }
    }
}
