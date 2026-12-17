use super::*;

pub mod segmented_metrics {
    use crate::primitives::tokens::{concentric, radius, space};

    pub const HEIGHT: f32 = super::super::PUSH_HEIGHT;
    pub const LARGE_HEIGHT: f32 = crate::primitives::controls::flow_buttons::BUTTON_HEIGHT;
    pub const IMAGE_SIDE: f32 = 30.;
    pub const IMAGE: f32 = 26.;
    pub const GLYPH: f32 = 11.;
    pub const GLYPH_BOX: f32 = 14.;
    pub const TRACK_BORDER: f32 = 0.5;
    pub const MIN_TEXT_WIDTH: f32 = 34.;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    pub enum Size {
        #[default]
        Regular,
        Large,
    }

    impl Size {
        pub fn inset(self) -> f32 {
            match self {
                Size::Regular => space::XXS,
                Size::Large => space::XS,
            }
        }

        pub fn track_radius(self) -> f32 {
            match self {
                Size::Regular => radius::control(),
                Size::Large => radius::card(),
            }
        }

        pub fn segment_radius(self) -> f32 {
            concentric(self.track_radius(), self.inset())
        }

        pub fn segment_height(self) -> f32 {
            match self {
                Size::Regular => HEIGHT - 2. * Size::Regular.inset(),
                Size::Large => LARGE_HEIGHT,
            }
        }
    }

    pub fn segment_radius() -> f32 {
        Size::Regular.segment_radius()
    }
}

pub use segmented_metrics::Size as SegmentedSize;

#[derive(Clone)]
pub enum SegmentFace {
    Text,
    Glyph(Icon),
    Image(std::sync::Arc<gpui::Image>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum KeyAxis {
    #[default]
    Both,
    Horizontal,
}

#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    options: SmallVec<[(SharedString, SegmentFace); 4]>,
    selected: usize,
    fill: bool,
    wrap: bool,
    size: SegmentedSize,
    keys: KeyAxis,
    label: Option<SharedString>,
    selector: Option<SharedString>,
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
            wrap: false,
            size: SegmentedSize::Regular,
            keys: KeyAxis::Both,
            label: None,
            selector: None,
            disabled: false,
            p: *p,
            on_select: None,
        }
    }

    pub fn option(mut self, label: impl Into<SharedString>, glyph: Option<Icon>) -> Self {
        let face = glyph.map_or(SegmentFace::Text, SegmentFace::Glyph);
        self.options.push((crate::i18n::shared(label.into()), face));
        self
    }

    pub fn image_option(
        mut self,
        label: impl Into<SharedString>,
        image: std::sync::Arc<gpui::Image>,
    ) -> Self {
        self.options.push((label.into(), SegmentFace::Image(image)));
        self
    }

    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn size(mut self, size: SegmentedSize) -> Self {
        self.size = size;
        self
    }

    pub fn horizontal_keys(mut self) -> Self {
        self.keys = KeyAxis::Horizontal;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.selector = Some(selector.into());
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

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Span {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Default)]
pub struct Slide {
    spans: Vec<Span>,
    shown: Option<usize>,
    edges: Option<[Tween; 4]>,
}

impl Slide {
    pub fn clear(&mut self) {
        self.spans.clear();
        self.shown = None;
        self.edges = None;
    }

    pub fn measured(&mut self, spans: Vec<Span>) -> bool {
        if self.spans == spans {
            return false;
        }
        self.spans = spans;
        true
    }

    pub fn frame(
        &mut self,
        selected: usize,
        count: usize,
        still: bool,
        now: Instant,
    ) -> Option<(Span, bool)> {
        if count == 0 || self.spans.len() != count {
            self.clear();
            return None;
        }
        let target = *self.spans.get(selected)?;
        let to = [target.x, target.y, target.w, target.h];
        let moved = self.shown.is_some_and(|shown| shown != selected);
        let from = self
            .shown
            .and_then(|shown| self.spans.get(shown).copied())
            .unwrap_or(target);
        let edges = self.edges.get_or_insert_with(|| {
            [
                Tween::at(from.x),
                Tween::at(from.y),
                Tween::at(from.w),
                Tween::at(from.h),
            ]
        });
        for (edge, to) in edges.iter_mut().zip(to) {
            if still || !moved && !edge.running(now) {
                edge.jump(to);
            } else {
                edge.retarget(to, duration::base(), Curve::Enter, now);
            }
        }
        self.shown = Some(selected);
        let [x, y, w, h] = edges.map(|edge| edge.value(now));
        let running = edges.iter().any(|edge| edge.running(now));
        Some((Span { x, y, w, h }, running))
    }
}

fn indicator_fill(p: &Palette) -> Hsla {
    if p.dark { p.control_pressed } else { p.control }
}

fn indicator_shadow(p: &Palette) -> gpui::BoxShadow {
    gpui::BoxShadow {
        color: p.shadow,
        offset: gpui::point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
        inset: false,
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use segmented_metrics as seg;
        let p = self.p;
        let size = self.size;
        let selected = self.selected;
        let count = self.options.len();
        let enabled = !self.disabled && self.on_select.is_some();
        let focus = keyboard_focus(&self.id, enabled, window, cx);
        let focused = enabled && focus.is_focused(window);
        let disabled = self.disabled;
        let handler = self.on_select.filter(|_| !disabled);
        let press = (!disabled).then_some(press_scale::CONTROL);
        let fill = self.fill;
        let wrap = self.wrap;
        let selector = self.selector.clone();
        let segment_radius = size.segment_radius();
        let images = self
            .options
            .iter()
            .any(|(_, face)| matches!(face, SegmentFace::Image(_)));
        let height = if images {
            seg::IMAGE_SIDE
        } else {
            size.segment_height()
        };
        let now = motion_clock::now();
        let slide =
            window.use_keyed_state(press_key(&self.id, "slide"), cx, |_, _| Slide::default());
        let still = cx.reduce_motion();
        let shown = slide.update(cx, |slide, _| slide.frame(selected, count, still, now));
        if shown.is_some_and(|(_, running)| running) {
            window.request_animation_frame();
        }
        let indicator = shown.map(|(span, _)| {
            div()
                .absolute()
                .left(px(span.x))
                .top(px(span.y))
                .w(px(span.w))
                .h(px(span.h))
                .rounded(px(segment_radius))
                .bg(indicator_fill(&p))
                .border(px(seg::TRACK_BORDER))
                .border_color(p.control_border)
                .shadow(vec![indicator_shadow(&p)])
                .when_some(selector.clone(), |this, name| {
                    this.debug_selector(move || format!("{name}:thumb"))
                })
        });
        let painted = indicator.is_some();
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
        let measure = slide.clone();
        let keys = self.keys;
        let segments = self
            .options
            .into_iter()
            .zip(segment_presses)
            .enumerate()
            .map(|(index, ((label, face), (segment, pressed)))| {
                let on = index == selected;
                let handler = handler.clone();
                let ink = if on { p.text } else { p.text_secondary };
                let square = !matches!(face, SegmentFace::Text);
                segment
                    .when(on && enabled, |button| {
                        let select = handler.clone();
                        keyboard_only(button, &focus)
                            .on_key_down(move |event, window, cx| {
                                if keys == KeyAxis::Horizontal
                                    && matches!(event.keystroke.key.as_str(), "up" | "down")
                                {
                                    return;
                                }
                                if let Some(next) =
                                    keyboard_selection(&event.keystroke, selected, count)
                                    && let Some(select) = &select
                                {
                                    cx.stop_propagation();
                                    window.prevent_default();
                                    if next != selected {
                                        select(next, window, cx);
                                    }
                                }
                            })
                            .when(focused, |this| {
                                this.child(focus_ring(p.form_accent, segment_radius, false))
                            })
                    })
                    .a11y(Role::RadioButton, label.clone())
                    .a11y_toggled(on)
                    .aria_selected(on)
                    .aria_disabled(disabled)
                    .when_some(selector.clone(), |this, name| {
                        this.debug_selector(move || format!("{name}:{index}"))
                    })
                    .relative()
                    .flex_none()
                    .h(px(height))
                    .rounded(px(segment_radius))
                    .when(on && !painted, |this| {
                        this.bg(indicator_fill(&p))
                            .border(px(seg::TRACK_BORDER))
                            .border_color(p.control_border)
                    })
                    .when(!on && !disabled, |this| {
                        this.hover(move |s| s.bg(p.row_hover))
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(square, |this| this.w(px(height)))
                    .when(!square, |this| {
                        this.px(px(space::M)).min_w(px(seg::MIN_TEXT_WIDTH))
                    })
                    .when(fill && !square, |this| this.flex_1())
                    .when(!disabled, |this| this.cursor_pointer())
                    .when_some(handler, |this, handler| {
                        this.on_click(move |_, window, cx| handler(index, window, cx))
                    })
                    .map(|this| match face {
                        SegmentFace::Glyph(glyph) => {
                            this.tooltip(tooltip(label.clone(), &p)).child(press_scaled(
                                div()
                                    .size(px(seg::GLYPH_BOX))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(glyph, seg::GLYPH, ink)),
                                pressed.scale,
                            ))
                        }
                        SegmentFace::Image(image) => {
                            this.tooltip(tooltip(label.clone(), &p)).child(press_scaled(
                                gpui::img(image).size(px(seg::IMAGE)),
                                pressed.scale,
                            ))
                        }
                        SegmentFace::Text => this
                            .text_size(px(match size {
                                SegmentedSize::Regular => type_size::small(),
                                SegmentedSize::Large => type_size::body(),
                            }))
                            .line_height(px(match size {
                                SegmentedSize::Regular => line_height::small(),
                                SegmentedSize::Large => line_height::body(),
                            }))
                            .font_weight(if on && size == SegmentedSize::Large {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(ink)
                            .whitespace_nowrap()
                            .child(press_scaled(div().child(label), pressed.scale)),
                    })
            });
        let segments: SmallVec<[gpui::Stateful<gpui::Div>; 4]> = segments.collect();
        let track_label = self.label.clone();
        div()
            .id(self.id)
            .when(!wrap, |this| this.flex_none())
            .when(wrap, |this| this.max_w_full())
            .when(fill, |this| this.w_full())
            .role(Role::RadioGroup)
            .when_some(track_label, |this, label| {
                this.a11y(Role::RadioGroup, label)
            })
            .when_some(selector, |this, name| {
                this.debug_selector(move || name.to_string())
            })
            .rounded(px(size.track_radius()))
            .border(px(seg::TRACK_BORDER))
            .border_color(p.control_border)
            .bg(p.text.opacity(0.05))
            .p(px(size.inset() - seg::TRACK_BORDER))
            .when(disabled, |this| {
                this.opacity(DISABLED_OPACITY)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            })
            .child(
                div().relative().children(indicator).child(
                    div()
                        .flex()
                        .flex_row()
                        .when(wrap, |this| this.flex_wrap())
                        .when(fill, |this| this.w_full())
                        .on_children_prepainted(move |bounds, window, cx| {
                            let Some(first) = bounds.first() else {
                                measure.update(cx, |slide, _| slide.clear());
                                return;
                            };
                            let origin = first.origin;
                            let spans = bounds
                                .iter()
                                .map(|b| Span {
                                    x: crate::scale::points(b.origin.x - origin.x),
                                    y: crate::scale::points(b.origin.y - origin.y),
                                    w: crate::scale::points(b.size.width),
                                    h: crate::scale::points(b.size.height),
                                })
                                .collect();
                            if measure.update(cx, |slide, _| slide.measured(spans)) {
                                window.on_next_frame(|window, _| window.refresh());
                            }
                        })
                        .children(segments),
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
