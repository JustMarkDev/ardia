use super::*;

pub mod segmented_metrics {
    use crate::primitives::tokens::capsule;

    pub const HEIGHT: f32 = super::super::PUSH_HEIGHT;
    pub const IMAGE_WIDTH: f32 = 30.;
    pub const GLYPH: f32 = 11.;
    pub const GLYPH_BOX: f32 = 14.;

    pub fn segment_radius() -> f32 {
        capsule(HEIGHT)
    }
}

#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    options: SmallVec<[(SharedString, Option<Icon>); 4]>,
    selected: usize,
    fill: bool,
    disabled: bool,
    p: Palette,
    on_select: Option<ValueHandler<usize>>,
}

impl Segmented {
    pub fn new(id: impl Into<ElementId>, selected: usize, p: &Palette) -> Self {
        Segmented {
            id: id.into(),
            options: SmallVec::new(),
            selected,
            fill: false,
            disabled: false,
            p: *p,
            on_select: None,
        }
    }

    pub fn option(mut self, label: impl Into<SharedString>, glyph: Option<Icon>) -> Self {
        self.options
            .push((crate::i18n::shared(label.into()), glyph));
        self
    }

    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

pub(super) fn keyboard_selection(
    key: &gpui::Keystroke,
    selected: usize,
    count: usize,
) -> Option<usize> {
    if key.modifiers.modified() || count == 0 {
        return None;
    }
    match key.key.as_str() {
        "left" | "up" => Some(selected.checked_sub(1).unwrap_or(count - 1)),
        "right" | "down" => Some((selected + 1) % count),
        "home" => Some(0),
        "end" => Some(count - 1),
        _ => None,
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use segmented_metrics as seg;
        let p = self.p;
        let selected = self.selected;
        let count = self.options.len();
        let enabled = !self.disabled && self.on_select.is_some();
        let focus = keyboard_focus(&self.id, enabled, window, cx);
        let focused = enabled && focus.is_focused(window);
        let disabled = self.disabled;
        let handler = self.on_select.filter(|_| !disabled);
        let press = (!disabled).then_some(press_scale::CONTROL);
        let fill = self.fill;
        let height = seg::HEIGHT;
        let segment_radius = seg::segment_radius();
        let active_fill = p.text.opacity(0.92);
        let active_ink = p.on_go;
        let segment_presses: SmallVec<[(gpui::Stateful<gpui::Div>, Interaction); 4]> = (0..count)
            .map(|index| {
                pressing(
                    div().id(("segment", index)),
                    press_key(&self.id, format!("segment-{index}")),
                    press,
                    window,
                    cx,
                )
            })
            .collect();
        div()
            .id(self.id)
            .flex_none()
            .when(fill, |this| this.w_full())
            .when(disabled, |this| {
                this.opacity(DISABLED_OPACITY)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_row()
                    .gap(px(space::XS))
                    .children(
                        self.options
                            .into_iter()
                            .zip(segment_presses)
                            .enumerate()
                            .map(|(index, ((label, glyph), (segment, pressed)))| {
                                let on = index == selected;
                                let handler = handler.clone();
                                let ink = if on { active_ink } else { p.icon };
                                let text = if on { active_ink } else { p.text };
                                let image = glyph.is_some();
                                segment
                                    .when(on && enabled, |button| {
                                        let select = handler.clone();
                                        keyboard_only(button, &focus)
                                            .on_key_down(move |event, window, cx| {
                                                if let Some(next) = keyboard_selection(
                                                    &event.keystroke,
                                                    selected,
                                                    count,
                                                ) && let Some(select) = &select
                                                {
                                                    cx.stop_propagation();
                                                    window.prevent_default();
                                                    if next != selected {
                                                        select(next, window, cx);
                                                    }
                                                }
                                            })
                                            .when(focused, |this| {
                                                this.child(focus_ring(
                                                    p.form_accent,
                                                    segment_radius,
                                                    false,
                                                ))
                                            })
                                    })
                                    .a11y_button(label.clone())
                                    .aria_selected(on)
                                    .aria_disabled(disabled)
                                    .relative()
                                    .h(px(height))
                                    .when(!on, |this| {
                                        this.rounded_full()
                                            .bg(p.prompt_fill)
                                            .when(!disabled, |this| {
                                                this.hover(move |s| s.bg(p.prompt_fill_hover))
                                            })
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(image, |this| this.w(px(seg::IMAGE_WIDTH)))
                                    .when(!image, |this| this.px(px(space::M)))
                                    .when(fill && !image, |this| this.flex_1())
                                    .when(on, |this| {
                                        this.rounded(px(segment_radius)).bg(active_fill)
                                    })
                                    .when_some(handler, |this, handler| {
                                        this.on_click(move |_, window, cx| {
                                            handler(index, window, cx)
                                        })
                                    })
                                    .map(|this| match glyph {
                                        Some(glyph) => this
                                            .tooltip(tooltip(label.clone(), &p))
                                            .child(press_scaled(
                                                div()
                                                    .size(px(seg::GLYPH_BOX))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(icon(glyph, seg::GLYPH, ink)),
                                                pressed.scale,
                                            )),
                                        None => this
                                            .text_size(px(type_size::small()))
                                            .line_height(px(line_height::small()))
                                            .text_color(text)
                                            .child(press_scaled(div().child(label), pressed.scale)),
                                    })
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_keys_wrap_and_leave_browser_shortcuts_alone() {
        let pick = |key: &'static str, index, count| {
            keyboard_selection(&gpui::Keystroke::parse(key).unwrap(), index, count)
        };
        assert_eq!(pick("left", 0, 3), Some(2));
        assert_eq!(pick("right", 2, 3), Some(0));
        assert_eq!(pick("home", 2, 3), Some(0));
        assert_eq!(pick("end", 0, 3), Some(2));
        assert_eq!(pick("cmd-left", 1, 3), None);
        assert_eq!(pick("tab", 1, 3), None);
        assert_eq!(pick("right", 0, 0), None);
    }
}
