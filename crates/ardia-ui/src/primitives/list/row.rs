use super::*;
use crate::primitives::reveal_highlight::{RevealFit, reveal_highlight, reveal_layer};
use crate::primitives::tokens::concentric;

pub mod row_metrics {
    pub const MIN_HEIGHT: f32 = 40.;
    pub const COMFORTABLE_HEIGHT: f32 = MIN_HEIGHT + ardia_theme::tokens::space::M;
    pub const NATIVE_MIN_HEIGHT: f32 = 34.;
    pub const CHEVRON: f32 = 11.;
    pub const CHEVRON_BOX: (f32, f32) = (12., 14.);
}

#[derive(IntoElement)]
pub struct Row {
    id: ElementId,
    title: Option<AnyElement>,
    label: Option<SharedString>,
    reveal: f32,
    description: Option<AnyElement>,
    description_inset: f32,
    icon: Option<AnyElement>,
    native: bool,
    comfortable: bool,
    p: Palette,
    on_click: Option<ClickHandler>,
    children: SmallVec<[AnyElement; 2]>,
}

impl Row {
    pub fn new(id: impl Into<ElementId>, p: &Palette) -> Self {
        Row {
            id: id.into(),
            title: None,
            label: None,
            reveal: 0.0,
            description: None,
            description_inset: 0.0,
            icon: None,
            native: false,
            comfortable: false,
            p: *p,
            on_click: None,
            children: SmallVec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        let title = crate::i18n::shared(title.into());
        self.label = Some(title.clone());
        self.title = Some(
            div()
                .line_height(px(line_height::body()))
                .text_size(px(type_size::body()))
                .text_color(self.p.text)
                .child(title)
                .into_any_element(),
        );
        self
    }

    pub fn reveal(mut self, glow: f32) -> Self {
        self.reveal = glow;
        self
    }

    pub fn check_title(mut self, checkbox: impl IntoElement) -> Self {
        self.description_inset = crate::primitives::controls::check_label_inset();
        self.title_element(checkbox)
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn title_element(mut self, title: impl IntoElement) -> Self {
        self.label = None;
        self.title = Some(title.into_any_element());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(row_description(description, &self.p).into_any_element());
        self
    }

    pub fn description_element(mut self, description: impl IntoElement) -> Self {
        self.description = Some(description.into_any_element());
        self
    }

    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub fn comfortable(mut self) -> Self {
        self.comfortable = true;
        self
    }

    pub fn native(mut self, native: bool) -> Self {
        self.native = native;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for Row {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

pub fn row_description(text: impl Into<SharedString>, p: &Palette) -> gpui::Div {
    div()
        .mt(px(spacing(space::XXS)))
        .text_size(px(type_size::caption()))
        .line_height(px(line_height::caption()))
        .text_color(p.text_secondary)
        .child(crate::i18n::shared(text.into()))
}

pub fn row_reveal_fit() -> RevealFit {
    RevealFit::Within {
        corner: concentric(radius::card(), THICK_HAIRLINE),
    }
}

pub fn revealed_row(row: impl IntoElement, glow: f32, p: &Palette) -> gpui::Div {
    reveal_highlight(row, row_reveal_fit(), glow, p)
}

pub fn row_inset() -> f32 {
    spacing(space::L)
}

pub fn row_padding(native: bool) -> (f32, f32, f32) {
    if native {
        (
            row_metrics::NATIVE_MIN_HEIGHT,
            row_inset(),
            spacing(space::S),
        )
    } else {
        (row_metrics::MIN_HEIGHT, row_inset(), spacing(space::M))
    }
}

fn row_fill(color: Hsla) -> gpui::Div {
    let inset = spacing(space::XS);
    let corner = concentric(radius::card(), THICK_HAIRLINE + inset);
    div()
        .absolute()
        .inset(px(inset))
        .rounded(px(corner))
        .bg(color)
}

impl RenderOnce for Row {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let (min_height, pad_x, pad_y) = row_padding(self.native);
        let linked = self.on_click.is_some();
        let id = self.id.clone();
        let fill = linked.then(|| {
            let now = motion_clock::now();
            let state = window.use_keyed_state(self.id.clone(), cx, |_, _| HoverMotion::new());
            let (opacity, running) = state.update(cx, |motion, _| {
                motion.sync(motion.hovered, false, now);
                (motion.fill.value(now), motion.fill.running(now))
            });
            if running {
                window.request_animation_frame();
            }
            (state, opacity)
        });
        div()
            .id(self.id)
            .relative()
            .when(linked, |this| {
                this.cursor_pointer()
                    .when_some(self.label, |this, label| this.a11y_button(label))
            })
            .min_h(px(if self.comfortable {
                row_metrics::COMFORTABLE_HEIGHT
            } else {
                min_height
            }))
            .px(px(pad_x))
            .py(px(pad_y))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(spacing(space::L)))
            .children(reveal_layer(row_reveal_fit(), self.reveal, &p))
            .when_some(fill, |this, (state, opacity)| {
                this.on_hover(move |hovered, _, cx| {
                    state.update(cx, |motion, cx| {
                        motion.hovered = *hovered;
                        cx.notify();
                    })
                })
                .when(opacity > 0.0, |this| {
                    this.child(row_fill(p.row_hover.opacity(opacity)))
                })
            })
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .children(self.icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(self.title)
                    .children(self.description.map(|description| {
                        div()
                            .debug_selector(move || format!("{id}:detail"))
                            .ml(px(self.description_inset))
                            .child(description)
                    })),
            )
            .children(self.children)
            .when(linked, |this| {
                this.child(
                    div()
                        .flex_none()
                        .w(px(row_metrics::CHEVRON_BOX.0))
                        .h(px(row_metrics::CHEVRON_BOX.1))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            Icon::ChevronRight,
                            row_metrics::CHEVRON,
                            p.text_tertiary,
                        )),
                )
            })
    }
}
