use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_theme::RgbaColor;
use ardia_theme::tokens::{self, ColorRoles, TypeSize, capsule, push_button, radius, space};
use futures::StreamExt;
use gpui::accesskit::Role;
use gpui::{
    AnyElement, Context, Div, FocusHandle, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement, Styled, Task,
    Window, div, px,
};
use serde_json::json;

use crate::engine::{ErrorKind, ViewId};
use crate::materialize::{MaterializeStats, Materializer, modifiers_payload};
use crate::runtime::{Mailbox, MountSpec, ShellRuntime, ViewFailure, ViewUpdate};
use crate::snapshot::Snapshot;
use crate::style::ThemePalette;

#[derive(Clone, Debug)]
pub enum ViewState {
    Loading,
    Live(Arc<Snapshot>),
    Failed(Arc<ViewFailure>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewMetrics {
    pub gpui_renders: u64,
    pub commits_applied: u64,
    pub last_materialize: Duration,
    pub last_materialize_stats: MaterializeStats,
}

pub struct ShellView {
    runtime: ShellRuntime,
    view: ViewId,
    spec: MountSpec,
    mailbox: Arc<Mailbox>,
    state: ViewState,
    reloading: bool,
    focus: FocusHandle,
    metrics: ViewMetrics,
    _pump: Task<()>,
}

impl ShellView {
    pub fn new(runtime: ShellRuntime, spec: MountSpec, cx: &mut Context<Self>) -> Self {
        let (waker, mut wakes) = futures::channel::mpsc::unbounded();
        let pump = cx.spawn(async move |this, cx| {
            while wakes.next().await.is_some() {
                if this.update(cx, |view, cx| view.apply(cx)).is_err() {
                    break;
                }
            }
        });
        Self::build(runtime, spec, Some(waker), pump, cx)
    }

    pub fn manual(runtime: ShellRuntime, spec: MountSpec, cx: &mut Context<Self>) -> Self {
        Self::build(runtime, spec, None, Task::ready(()), cx)
    }

    fn build(
        runtime: ShellRuntime,
        spec: MountSpec,
        waker: Option<futures::channel::mpsc::UnboundedSender<()>>,
        pump: Task<()>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mailbox = Arc::new(Mailbox::new(waker));
        let view = runtime.mount(spec.clone(), mailbox.clone());
        Self {
            runtime,
            view,
            spec,
            mailbox,
            state: ViewState::Loading,
            reloading: false,
            focus: cx.focus_handle(),
            metrics: ViewMetrics::default(),
            _pump: pump,
        }
    }

    pub fn view_id(&self) -> ViewId {
        self.view
    }

    pub fn spec(&self) -> &MountSpec {
        &self.spec
    }

    pub fn runtime(&self) -> &ShellRuntime {
        &self.runtime
    }

    pub fn state(&self) -> &ViewState {
        &self.state
    }

    pub fn snapshot(&self) -> Option<&Arc<Snapshot>> {
        match &self.state {
            ViewState::Live(snapshot) => Some(snapshot),
            _ => None,
        }
    }

    pub fn failure(&self) -> Option<&Arc<ViewFailure>> {
        match &self.state {
            ViewState::Failed(failure) => Some(failure),
            _ => None,
        }
    }

    pub fn metrics(&self) -> ViewMetrics {
        self.metrics
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(update) = self.mailbox.take() else {
            return false;
        };
        self.state = match update {
            ViewUpdate::Live(snapshot) => ViewState::Live(snapshot),
            ViewUpdate::Failed(failure) => ViewState::Failed(failure),
        };
        self.reloading = false;
        self.metrics.commits_applied += 1;
        cx.notify();
        true
    }

    pub fn flush(&mut self, timeout: Duration, cx: &mut Context<Self>) -> bool {
        let answered = self.runtime.barrier(timeout);
        self.apply(cx);
        answered
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reloading = true;
        self.runtime.reload(self.view);
        cx.notify();
    }

    fn dispatch_key(&self, event: &KeyDownEvent) {
        let ViewState::Live(snapshot) = &self.state else {
            return;
        };
        if snapshot.key_handlers.is_empty() {
            return;
        }
        let sink = self.runtime.event_sink(self.view);
        let payload = json!({
            "key": event.keystroke.key,
            "keyChar": event.keystroke.key_char,
            "held": event.is_held,
            "modifiers": modifiers_payload(event.keystroke.modifiers),
        });
        for handler in &snapshot.key_handlers {
            sink.send(snapshot.generation, *handler, &payload);
        }
    }

    fn render_live(
        &mut self,
        snapshot: &Arc<Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let started = Instant::now();
        let palette = self.runtime.palette();
        let sink = self.runtime.event_sink(self.view);
        let materializer = Materializer {
            snapshot,
            widgets: self.runtime.widgets(),
            palette: &palette,
            sink: &sink,
            image_loader: self.runtime.image_loader(),
        };
        let (element, stats) = materializer.build(window, cx);
        self.metrics.last_materialize = started.elapsed();
        self.runtime
            .diagnostics()
            .record_render(&self.spec.specifier, self.metrics.last_materialize);
        self.metrics.last_materialize_stats = stats;
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus.contains_focused(window, cx) {
                        window.focus(&this.focus, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| this.dispatch_key(event)))
            .child(element)
            .into_any_element()
    }

    fn render_failure(&self, failure: &ViewFailure, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.runtime.palette();
        let roles = failure_roles(&palette);
        let inks = FailureInks::new(&palette, roles);
        let error = &failure.error;
        let mut details = error.message.clone();
        if let Some(stack) = error
            .stack
            .as_ref()
            .filter(|stack| !stack.trim().is_empty())
        {
            details.push('\n');
            details.push_str(stack.trim_end());
        }
        let hint = match error.kind {
            ErrorKind::Timeout => {
                "The view kept the script busy past its turn budget. Fix the loop, then reload."
            }
            ErrorKind::OutOfMemory => {
                "The script used more memory than its heap limit. Reload starts a fresh runtime."
            }
            ErrorKind::Syntax | ErrorKind::Link => "Fix the module source, then reload.",
            ErrorKind::Exception | ErrorKind::Internal => {
                "The view threw while running. Reload to try again."
            }
        };
        let label = if self.reloading {
            "Reloading…"
        } else {
            "Reload"
        };
        div()
            .size_full()
            .p(px(space::L))
            .child(
                div()
                    .id(SharedString::from(format!("shell-error-{}", self.view)))
                    .flex()
                    .flex_col()
                    .gap(px(space::M))
                    .p(px(space::L))
                    .rounded(px(radius::control()))
                    .bg(inks.surface)
                    .border_1()
                    .border_color(inks.danger)
                    .text_color(inks.foreground)
                    .overflow_y_scroll()
                    .max_h_full()
                    .child(
                        div()
                            .text_size(px(TypeSize::Body.points()))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(inks.danger)
                            .child(SharedString::new_static(error.kind.title())),
                    )
                    .child(
                        div()
                            .text_size(px(TypeSize::Small.points()))
                            .text_color(inks.muted)
                            .child(SharedString::new_static(hint)),
                    )
                    .child(
                        div()
                            .text_size(px(TypeSize::Small.points()))
                            .p(px(space::M))
                            .rounded(px(radius::badge()))
                            .border_1()
                            .border_color(inks.border)
                            .child(SharedString::from(details)),
                    )
                    .child(
                        shell_destructive_push_button(
                            SharedString::from(format!("shell-reload-{}", self.view)),
                            SharedString::new_static(label),
                            roles,
                        )
                        .debug_selector(|| "shell-reload".to_owned())
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    ),
            )
            .into_any_element()
    }
}

fn failure_roles(palette: &ThemePalette) -> &'static ColorRoles {
    let dark = palette.get("surface").is_none_or(|surface| surface.l < 0.5);
    tokens::roles(dark)
}

struct FailureInks {
    surface: Hsla,
    danger: Hsla,
    foreground: Hsla,
    muted: Hsla,
    border: Hsla,
}

impl FailureInks {
    fn new(palette: &ThemePalette, roles: &ColorRoles) -> Self {
        let pick = |name: &str, role: RgbaColor| palette.get(name).unwrap_or_else(|| color(role));
        Self {
            surface: pick("surface", roles.panel),
            danger: pick("danger", roles.destructive),
            foreground: pick("foreground", roles.text_primary),
            muted: pick("muted", roles.text_secondary),
            border: pick("border", roles.divider),
        }
    }
}

fn color(role: RgbaColor) -> Hsla {
    Hsla::from(gpui::Rgba {
        r: role.r,
        g: role.g,
        b: role.b,
        a: role.a,
    })
}

fn shell_destructive_push_button(
    id: SharedString,
    label: SharedString,
    roles: &ColorRoles,
) -> Stateful<Div> {
    let corner = radius::control().min(capsule(push_button::HEIGHT));
    let pressed = color(roles.prompt_fill_pressed);
    let hovered = color(roles.prompt_fill_hover);
    div()
        .id(id)
        .role(Role::Button)
        .aria_pressable()
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(push_button::HEIGHT))
        .px(px(space::ML))
        .rounded(px(corner))
        .bg(color(roles.prompt_fill))
        .hover(move |style| style.bg(hovered))
        .active(move |style| style.bg(pressed))
        .text_size(px(TypeSize::Body.points()))
        .text_color(color(roles.destructive))
        .whitespace_nowrap()
        .cursor_pointer()
        .child(label)
}

impl Drop for ShellView {
    fn drop(&mut self) {
        self.runtime.unmount(self.view);
    }
}

impl Render for ShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.metrics.gpui_renders += 1;
        match &self.state {
            ViewState::Loading => div().size_full().into_any_element(),
            ViewState::Live(snapshot) => {
                let snapshot = Arc::clone(snapshot);
                self.render_live(&snapshot, window, cx)
            }
            ViewState::Failed(failure) => self.render_failure(failure, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_failure_panel_follows_the_host_palette_appearance() {
        assert!(failure_roles(&ThemePalette::dark()).dark);
        assert!(!failure_roles(&ThemePalette::light()).dark);
        assert!(failure_roles(&ThemePalette::empty()).dark);
    }

    #[test]
    fn the_failure_panel_keeps_the_host_themes_colours_and_falls_back_to_stock_roles() {
        let host = ThemePalette::dark();
        let roles = failure_roles(&host);
        let inks = FailureInks::new(&host, roles);
        assert_eq!(Some(inks.surface), host.get("surface"));
        assert_eq!(Some(inks.danger), host.get("danger"));
        let bare = FailureInks::new(&ThemePalette::empty(), roles);
        assert_eq!(bare.surface, color(roles.panel));
        assert_eq!(bare.danger, color(roles.destructive));
    }
}
