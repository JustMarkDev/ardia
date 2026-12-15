use std::sync::Arc;

use ardia_state::omnibox::suggest::Suggestion;
use ardia_state::omnibox::url::display_url;
use ardia_state::windows::CommandBarPlacementState;
use ardia_state::{Action, BrowserState, WindowId};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, ClipboardItem, Context, Entity, FontWeight,
    IntoElement, MouseButton, ParentElement, Render, SharedString, Styled, Subscription,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    div, prelude::*,
};

use crate::host::UiHost;
use crate::look::{Look, ui_font};
use crate::omnibox::labels::{clip_row_text, suggestion_labels};
use crate::omnibox::provider_queries::{discover_providers, query_providers, window_profile};
use crate::omnibox::{
    CommandPanel, Disposition, IndexReady, Outcome, PanelKey, PanelRequest, SUGGESTION_LIMIT,
    Variant,
};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::text_input::{AcceptCompletion, Backspace, InputEvent, TextInput};
use crate::scale::px;

pub const WINDOW_ID: &str = "little-ardia-search";
pub const WINDOW_TITLE: &str = "Search with Little Ardia";
pub const BAR_WIDTH: f32 = 640.0;
pub const FIELD_HEIGHT: f32 = 52.0;
pub const ROW_HEIGHT: f32 = 40.0;
pub const LIST_PADDING: f32 = 6.0;
pub const RADIUS: f32 = 14.0;
pub const SHADOW_ROOM: f32 = 28.0;
pub const SHADOW_Y: f32 = 10.0;
pub const SHADOW_BLUR: f32 = 28.0;
pub const FROM_TOP: f32 = 0.22;

pub fn window_size(scale: f32) -> [f32; 2] {
    let rows = ROW_HEIGHT * SUGGESTION_LIMIT as f32;
    [
        (BAR_WIDTH + SHADOW_ROOM * 2.0) * scale,
        (FIELD_HEIGHT + LIST_PADDING * 2.0 + rows + SHADOW_ROOM * 2.0) * scale,
    ]
}

pub fn placed_origin(display: [f32; 4], size: [f32; 2]) -> [f32; 2] {
    let [left, top, width, height] = display;
    [
        left + ((width - size[0]) / 2.0).max(0.0),
        top + (height * FROM_TOP - SHADOW_ROOM).max(0.0),
    ]
}

pub fn row_labels(s: &Suggestion) -> (String, Option<String>) {
    match s {
        Suggestion::Page {
            url,
            title,
            tab_id: Some(_),
            ..
        } => {
            let shown = if title.trim().is_empty() {
                display_url(url)
            } else {
                title.clone()
            };
            (
                clip_row_text(&shown),
                Some(clip_row_text(&display_url(url))),
            )
        }
        other => suggestion_labels(other),
    }
}

pub fn opened_url(outcome: &Outcome) -> Option<&str> {
    match outcome {
        Outcome::Go { url, .. } | Outcome::Switch { url, .. } if !url.trim().is_empty() => {
            Some(url.as_str())
        }
        _ => None,
    }
}

fn options(background: bool, cx: &App) -> WindowOptions {
    let size = window_size(crate::scale::current());
    let display = cx.primary_display();
    let frame = display
        .as_ref()
        .map(|display| {
            let bounds = display.bounds();
            [
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            ]
        })
        .unwrap_or([0.0, 0.0, 1512.0, 949.0]);
    let [x, y] = placed_origin(frame, size);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui::Bounds {
            origin: gpui::point(gpui::px(x), gpui::px(y)),
            size: gpui::size(gpui::px(size[0]), gpui::px(size[1])),
        })),
        titlebar: Some(TitlebarOptions {
            title: Some(WINDOW_TITLE.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        focus: !background,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: display.map(|display| display.id()),
        app_id: Some(crate::window::WindowClass::Little.app_id()),
        ..WindowOptions::default()
    }
}

pub fn open(
    host: Arc<dyn UiHost>,
    background: bool,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    crate::scale::sync(&host.store().snapshot(), cx);
    let handle = cx.open_window(options(background, cx), move |window, cx| {
        #[cfg(target_os = "macos")]
        window.set_native_titlebar_visibility(false);
        cx.new(|cx| LittleSearchView::new(host, window, cx))
    })?;
    Ok(handle.into())
}

pub fn dismiss(handle: AnyWindowHandle, cx: &mut App) -> bool {
    handle
        .update(cx, |view, window, cx| {
            let Ok(search) = view.downcast::<LittleSearchView>() else {
                return false;
            };
            search.update(cx, |search, cx| {
                let shown = !search.dismissed;
                search.dismiss(window, cx);
                shown
            })
        })
        .unwrap_or(false)
}

pub struct LittleSearchView {
    host: Arc<dyn UiHost>,
    state: Arc<BrowserState>,
    look: Look,
    panel: CommandPanel,
    window_id: WindowId,
    was_active: bool,
    dismissed: bool,
    _subscriptions: Vec<Subscription>,
}

impl LittleSearchView {
    pub fn new(host: Arc<dyn UiHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = host.store().snapshot();
        crate::scale::sync(&state, cx);
        let window_id = WindowId::new(WINDOW_ID);
        let look = Look::new(&state, window_id.as_str(), window.appearance());
        let panel = CommandPanel::new(cx);
        let subscriptions = vec![
            cx.subscribe_in(&panel.input, window, Self::on_input),
            cx.subscribe_in(&panel.input, window, Self::on_index_ready),
            cx.observe_window_activation(window, Self::on_activation),
            cx.observe_window_appearance(window, |this, window, cx| this.restyle(window, cx)),
        ];
        let mut view = LittleSearchView {
            host,
            state,
            look,
            panel,
            window_id,
            was_active: false,
            dismissed: false,
            _subscriptions: subscriptions,
        };
        view.start(window, cx);
        view
    }

    pub fn panel(&self) -> &CommandPanel {
        &self.panel
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = Arc::clone(&self.state);
        let style = crate::omnibox::view::field_style(&self.look, Variant::Floating);
        self.panel.warm_index(&state, &self.window_id, cx);
        self.panel.prepare_variant(
            &state,
            Variant::Floating,
            PanelRequest {
                text: "",
                new_tab: None,
                placement: CommandBarPlacementState::Centred,
                style,
            },
            window,
            cx,
        );
        cx.notify();
    }

    fn restyle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state = self.host.store().snapshot();
        if self
            .look
            .refresh(&self.state, self.window_id.as_str(), window.appearance())
        {
            let style = crate::omnibox::view::field_style(&self.look, Variant::Floating);
            self.panel
                .input
                .update(cx, |input, cx| input.set_style(style, cx));
        }
        cx.notify();
    }

    fn on_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.was_active = true;
        } else if self.was_active {
            ardia_telemetry::counts::count("little_ardia_search_bar_left");
            self.dismiss(window, cx);
        }
    }

    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dismissed {
            return;
        }
        self.dismissed = true;
        self.panel.close();
        window.remove_window();
        cx.notify();
    }

    fn on_index_ready(
        &mut self,
        _: &Entity<TextInput>,
        _: &IndexReady,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keyword = self.panel.waiting_for_keyword();
        let state = Arc::clone(&self.state);
        let Some(keys) = self.panel.resume_index(&state, &self.window_id, cx) else {
            return;
        };
        if keyword {
            self.request_providers(window, cx);
        }
        for key in keys {
            self.handle_key(key, window, cx);
        }
        cx.notify();
    }

    fn on_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dismissed {
            return;
        }
        match event {
            InputEvent::Changed { deleting } => {
                self.state = self.host.store().snapshot();
                let state = Arc::clone(&self.state);
                self.panel.providers =
                    discover_providers(self.host.as_ref(), &state, &self.window_id);
                self.panel.refresh(
                    &state,
                    &self.window_id,
                    *deleting,
                    ardia_state::store::now_ms(),
                    cx,
                );
                self.request_remote(window, cx);
                self.request_providers(window, cx);
                cx.notify();
            }
            InputEvent::Submit(_) => {
                let engine = self.state.default_search_engine();
                let outcome = self.panel.submit(Disposition::Current, &engine, cx);
                self.run_outcome(outcome, window, cx);
            }
            InputEvent::Cancel => {
                ardia_telemetry::counts::count("little_ardia_search_bar_escapes");
                self.dismiss(window, cx);
            }
            InputEvent::Up => self.handle_key(PanelKey::Previous, window, cx),
            InputEvent::Down => self.handle_key(PanelKey::Next, window, cx),
            InputEvent::Tab => self.handle_key(PanelKey::Tab, window, cx),
        }
    }

    fn handle_key(&mut self, key: PanelKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.dismissed || self.panel.queue_key(key) {
            return;
        }
        let state = Arc::clone(&self.state);
        let engine = state.default_search_engine();
        let now = ardia_state::store::now_ms();
        let last = self.panel.result.items.len().saturating_sub(1);
        let outcome = match key {
            PanelKey::PageUp => {
                self.panel.page_to(0, cx);
                Outcome::Stay
            }
            PanelKey::PageDown => {
                self.panel.page_to(last, cx);
                Outcome::Stay
            }
            PanelKey::Previous => {
                self.panel.move_by(-1, cx);
                Outcome::Stay
            }
            PanelKey::Next => {
                self.panel.move_by(1, cx);
                Outcome::Stay
            }
            PanelKey::Tab => {
                let before = (self.panel.scope.clone(), self.panel.typed().to_owned());
                self.panel.tab_key(&state, &self.window_id, false, now, cx);
                if (self.panel.scope.clone(), self.panel.typed().to_owned()) != before {
                    self.request_providers(window, cx);
                }
                Outcome::Stay
            }
            PanelKey::LeaveScope => {
                self.panel
                    .backspace_out_of_scope(&state, &self.window_id, now, cx);
                Outcome::Stay
            }
            PanelKey::RemoveSelected => self.panel.remove_selected(),
            PanelKey::Enter {
                meta,
                alt,
                shift,
                ctrl,
            } => self.panel.enter(meta, alt, shift, ctrl, &engine, cx),
        };
        self.run_outcome(outcome, window, cx);
    }

    fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.dismissed {
            return;
        }
        let engine = self.state.default_search_engine();
        let outcome = self
            .panel
            .choose(Some(index), Disposition::Current, &engine, cx);
        self.run_outcome(outcome, window, cx);
    }

    fn run_outcome(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = opened_url(&outcome) {
            ardia_telemetry::counts::count("little_ardia_search_bar_submits");
            self.host.open_in_little_ardia(url.to_owned());
            self.dismiss(window, cx);
            return;
        }
        match outcome {
            Outcome::Close => self.dismiss(window, cx),
            Outcome::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Outcome::Remove(url) => {
                let profile = window_profile(&self.state, &self.window_id);
                self.host.dispatch(Action::RemoveHistory { profile, url });
                self.state = self.host.store().snapshot();
                let state = Arc::clone(&self.state);
                self.panel
                    .after_removal(&state, &self.window_id, ardia_state::store::now_ms(), cx);
            }
            Outcome::Command(id) => {
                self.dismiss(window, cx);
                self.host.run_app_command(self.window_id.clone(), &id);
            }
            Outcome::Stay
            | Outcome::Go { .. }
            | Outcome::Switch { .. }
            | Outcome::Bookmarklet(_)
            | Outcome::Extension { .. } => {}
        }
        cx.notify();
    }

    fn request_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = Arc::clone(&self.state);
        let Some(ask) = self.panel.begin_remote(&state, &self.window_id) else {
            return;
        };
        let reply = self
            .host
            .search_suggestions(ask.profile.clone(), ask.url.clone());
        cx.spawn_in(window, async move |view, cx| {
            let body = reply.await.ok().flatten();
            let _ = view.update_in(cx, |this, _, cx| {
                if this.dismissed {
                    return;
                }
                let state = Arc::clone(&this.state);
                this.panel.take_remote(
                    &ask,
                    body.as_deref(),
                    &state,
                    &this.window_id,
                    ardia_state::store::now_ms(),
                    cx,
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn request_providers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = Arc::clone(&self.host);
        let profile = window_profile(&self.state, &self.window_id);
        query_providers(
            &host,
            profile,
            &mut self.panel,
            window,
            cx,
            |this: &mut Self, answer, window, cx| {
                if this.dismissed {
                    return;
                }
                let state = Arc::clone(&this.state);
                let chosen = this.panel.take_provider_rows(
                    answer,
                    &state,
                    &this.window_id,
                    ardia_state::store::now_ms(),
                    cx,
                );
                if let Some(outcome) = chosen {
                    this.run_outcome(outcome, window, cx);
                }
                cx.notify();
            },
        );
    }

    fn row(&self, index: usize, s: &Suggestion, selected: bool, cx: &Context<Self>) -> AnyElement {
        let p = self.look.p;
        let (title, subtitle) = row_labels(s);
        let glyph = match s {
            Suggestion::Search { .. } | Suggestion::Provider { .. } => Icon::Search,
            _ => Icon::Globe,
        };
        let spoken = subtitle.iter().fold(title.clone(), |a, b| a + " — " + b);
        div()
            .id(("little-search-row", index))
            .a11y(Role::ListBoxOption, spoken)
            .aria_selected(selected)
            .h(px(ROW_HEIGHT))
            .mx(px(LIST_PADDING))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(crate::omnibox::view::ROW_RADIUS))
            .when(selected, |this| this.bg(p.command_selected))
            .when(!selected, |this| {
                this.hover(|this| this.bg(p.command_hover))
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.pick(index, window, cx)))
            .child(
                div()
                    .flex_none()
                    .size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, 14.0, p.text_secondary)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(BAR_WIDTH * 0.6))
                            .truncate()
                            .text_size(px(crate::omnibox::view::font_panel()))
                            .text_color(p.command_text)
                            .child(SharedString::from(title)),
                    )
                    .children(subtitle.map(|subtitle| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(crate::omnibox::view::font_small()))
                            .text_color(p.text_tertiary)
                            .child(SharedString::from(subtitle))
                    })),
            )
            .children(crate::omnibox::labels::row_hint(s).map(|hint| {
                div()
                    .flex_none()
                    .text_size(px(crate::omnibox::view::font_small()))
                    .text_color(p.text_tertiary)
                    .child(SharedString::from(hint))
            }))
            .into_any_element()
    }
}

impl Render for LittleSearchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.look.p;
        let selected = self.panel.selected_index();
        let rows: Vec<AnyElement> = self
            .panel
            .result
            .items
            .iter()
            .take(SUGGESTION_LIMIT)
            .enumerate()
            .map(|(index, s)| self.row(index, s, index == selected, cx))
            .collect();
        let list = (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .py(px(LIST_PADDING))
                .border_t_1()
                .border_color(p.divider)
                .children(rows)
        });
        div()
            .id("little-search")
            .debug_selector(|| "little-search".into())
            .key_context("LittleArdiaSearch")
            .capture_action(cx.listener(|this, _: &AcceptCompletion, window, cx| {
                cx.stop_propagation();
                this.handle_key(PanelKey::Tab, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Backspace, window, cx| {
                if this.panel.scope.is_some() && this.panel.typed().is_empty() {
                    cx.stop_propagation();
                    this.handle_key(PanelKey::LeaveScope, window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event, window, cx| {
                if let Some(key) = crate::omnibox::view::panel_key(event) {
                    cx.stop_propagation();
                    this.handle_key(key, window, cx);
                }
            }))
            .size_full()
            .p(px(SHADOW_ROOM))
            .font_family(ui_font())
            .text_color(p.text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.dismiss(window, cx)),
            )
            .child(
                div()
                    .id("little-search-card")
                    .w(px(BAR_WIDTH))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(RADIUS))
                    .bg(p.popover_fill)
                    .border_1()
                    .border_color(p.popover_border)
                    .shadow(vec![crate::primitives::controls::shadow(
                        p.popover_shadow,
                        SHADOW_Y,
                        SHADOW_BLUR,
                    )])
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .h(px(FIELD_HEIGHT))
                            .px(px(18.0))
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(20.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Search, 16.0, p.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::NORMAL)
                                    .child(self.panel.input.clone()),
                            ),
                    )
                    .children(list),
            )
    }
}
