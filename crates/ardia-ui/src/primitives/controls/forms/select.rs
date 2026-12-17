use super::*;
use gpui::{Anchor, FocusHandle, anchored, deferred, point};

#[derive(IntoElement)]
pub struct Select {
    host: Option<std::sync::Arc<dyn crate::host::UiHost>>,
    trigger: PopUp,
    choices: Vec<(SharedString, Option<SharedString>)>,
    selected: usize,
    checked: Option<Vec<bool>>,
    select: ValueHandler<usize>,
}

impl Select {
    pub fn new(
        trigger: PopUp,
        choices: Vec<(SharedString, Option<SharedString>)>,
        selected: usize,
        on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            host: None,
            trigger,
            choices,
            selected,
            checked: None,
            select: Rc::new(on_select),
        }
    }

    pub fn native_menu(mut self, host: std::sync::Arc<dyn crate::host::UiHost>) -> Self {
        self.host = Some(host);
        self
    }

    pub fn multiple(mut self, checked: impl IntoIterator<Item = bool>) -> Self {
        self.checked = Some(checked.into_iter().collect());
        self
    }
}

struct MenuState {
    bounds: Cell<Bounds<Pixels>>,
    active: Cell<Option<usize>>,
    highlighted: Cell<bool>,
    focus: FocusHandle,
    previous: std::cell::RefCell<Option<FocusHandle>>,
}

impl MenuState {
    fn close(&self, window: &mut Window, cx: &mut App) {
        self.active.set(None);
        if self.focus.is_focused(window) {
            if let Some(handle) = self.previous.take() {
                handle.focus(window, cx);
            } else {
                window.blur(cx);
            }
        }
        window.refresh();
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.trigger.id.clone();
        let p = self.trigger.p;
        let count = self.choices.len();
        let selected = self.selected.min(count.saturating_sub(1));
        let state = Rc::clone(
            window
                .use_keyed_state(id.clone(), cx, |_, cx| {
                    Rc::new(MenuState {
                        bounds: Cell::default(),
                        active: Cell::new(None),
                        highlighted: Cell::new(false),
                        focus: cx.focus_handle(),
                        previous: Default::default(),
                    })
                })
                .read(cx),
        );
        let disabled = self.trigger.disabled || count == 0;
        if disabled || state.active.get().is_some_and(|index| index >= count) {
            state.active.set(None);
        }
        let multiple = self.checked.is_some();
        let open = state.active.get().is_some();
        let action = state.clone();
        let bounds = state.clone();
        let native = self.host.filter(|host| host.native_menus()).map(|host| {
            let choices: Vec<_> = self
                .choices
                .iter()
                .enumerate()
                .map(|(index, (title, _))| {
                    let checked = self.checked.as_ref().map_or(index == selected, |checks| {
                        checks.get(index).copied().unwrap_or(false)
                    });
                    crate::primitives::pop_up_menu::PopUpChoice::raw(
                        title.clone(),
                        checked,
                        Vec::new(),
                    )
                })
                .collect();
            (host, choices, self.select.clone())
        });
        let trigger = self
            .trigger
            .disabled(disabled)
            .on_click(move |_, window, cx| {
                if open {
                    action.close(window, cx);
                } else {
                    if let Some((host, choices, pick)) = &native {
                        let pick = pick.clone();
                        if crate::primitives::pop_up_menu::show_native(
                            Some(action.bounds.get()),
                            host,
                            choices,
                            window,
                            cx,
                            move |index, window, cx| pick(index, window, cx),
                        ) {
                            return;
                        }
                    }
                    action.previous.replace(window.focused(cx));
                    action.active.set(Some(selected));
                    action.highlighted.set(false);
                    action.focus.focus(window, cx);
                    window.refresh();
                }
            });
        let root = div()
            .id(id)
            .relative()
            .child(
                canvas(
                    move |area, window, cx| {
                        let previous = bounds.bounds.replace(area);
                        if previous.bottom() != area.bottom() && bounds.active.get().is_some() {
                            bounds.close(window, cx);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(trigger);
        let Some(active) = state.active.get().filter(|_| open) else {
            return root;
        };
        let close = state.clone();
        let scroll = state.clone();
        let radius = radius::card();
        let leave = state.clone();
        let panel = p
            .popover_panel("select-panel", radius)
            .w(px(pop_up_metrics::PLAIN_MAX_WIDTH))
            .flex()
            .flex_col()
            .py(px(choice_inset()))
            .text_color(p.text)
            .when(p.glass, |panel| {
                panel.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(radius))
                        .bg(if p.dark {
                            p.text.opacity(0.16)
                        } else {
                            p.control.opacity(0.2)
                        })
                        .border(px(POPOVER_BORDER))
                        .border_color(p.popover_border),
                )
            })
            .on_hover(move |inside, window, _| {
                if !inside && leave.highlighted.replace(false) {
                    window.refresh();
                }
            })
            .debug_selector(|| "select-panel".into())
            .occlude()
            .on_scroll(move |_, window, cx| scroll.close(window, cx))
            .on_mouse_down_out(move |event, window, cx| {
                if !close.bounds.get().contains(&event.position) {
                    close.close(window, cx);
                }
            })
            .children(
                self.choices
                    .into_iter()
                    .enumerate()
                    .map(|(i, (title, detail))| {
                        let choose = self.select.clone();
                        let menu = state.clone();
                        let checked = self.checked.as_ref().map_or(i == selected, |checks| {
                            checks.get(i).copied().unwrap_or(false)
                        });
                        let hover = state.clone();
                        div()
                            .id(("select-hover", i))
                            .on_mouse_move(move |_, window, _| {
                                let changed = hover.active.replace(Some(i)) != Some(i);
                                if !hover.highlighted.replace(true) || changed {
                                    window.refresh();
                                }
                            })
                            .child(
                                MenuRow::new(("select-choice", i), title, &p)
                                    .when_some(detail, |row, detail| row.detail(detail))
                                    .choice(checked)
                                    .selected(state.highlighted.get() && active == i)
                                    .on_click(move |_, window, cx| {
                                        if multiple {
                                            menu.active.set(Some(i));
                                            menu.focus.focus(window, cx);
                                        } else {
                                            menu.close(window, cx);
                                        }
                                        choose(i, window, cx);
                                    }),
                            )
                    }),
            );
        let popup = anchored()
            .anchor(Anchor::TopRight)
            .attach(state.bounds.get(), Anchor::BottomRight)
            .offset(point(px(0.), px(space::XS)))
            .snap_to_window_with_margin(px(space::M))
            .child(panel);
        let dismiss = Rc::clone(&state);
        root.track_focus(&state.focus)
            .on_action(move |_: &crate::keybindings::Dismiss, window, cx| {
                dismiss.close(window, cx);
                cx.stop_propagation();
            })
            .on_key_down(move |event, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.modified() {
                    return;
                }
                match key.key.as_str() {
                    "escape" => state.close(window, cx),
                    "tab" => {
                        state.close(window, cx);
                        return;
                    }
                    "enter" | "space" => {
                        if !multiple {
                            state.close(window, cx);
                        }
                        (self.select)(active, window, cx);
                    }
                    "up" | "down" | "home" | "end" => {
                        state.highlighted.set(true);
                        state
                            .active
                            .set(super::segmented::keyboard_selection(key, active, count));
                        window.refresh();
                    }
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(deferred(popup).with_priority(6))
    }
}
