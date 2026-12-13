use super::*;
impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "icon");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for TextButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "text");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for PillButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "pill");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for StepperButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "stepper");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for CloseButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "close");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}
impl RenderOnce for PushButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = crate::chrome_slots::inspection::button(&self.id, "push");
        crate::chrome_slots::inspection::render_button(
            target,
            self.stock(window, cx).into_any_element(),
        )
    }
}

impl RenderOnce for Badge {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let (height, size, weight_token) = self.size.metrics();
        let (look_fill, look_ink) = badge_look(&self.p, self.tone);
        let ink = self
            .color
            .unwrap_or(if self.outline { look_fill } else { look_ink });
        let features = FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
        let font_size = size.points();
        let (pad, scale) = match self.fit {
            Some(room) => {
                let mut font = window.text_style().font();
                font.weight = weight(weight_token);
                font.features = features.clone();
                let run = TextRun {
                    len: self.text.len(),
                    font,
                    color: ink,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let measured = window
                    .text_system()
                    .shape_line(self.text.clone(), px(font_size), &[run], None)
                    .width;
                badge_fit(
                    crate::scale::points(measured),
                    room,
                    space::XS,
                    space::XXS,
                    BADGE_FITTED_MIN_SCALE,
                )
            }
            None => (space::XS, 1.0),
        };
        div()
            .flex_none()
            .h(px(height))
            .min_w(px(height))
            .rounded(px(capsule(height)))
            .px(px(pad))
            .flex()
            .items_center()
            .justify_center()
            .when(!self.outline, |this| {
                this.bg(self.fill.unwrap_or(look_fill))
            })
            .map(|this| match (self.outline, self.ring) {
                (true, _) => this.border(px(hairline::PANEL)).border_color(ink),
                (false, Some(ring)) => this.border(px(1.0)).border_color(ring),
                (false, None) => this,
            })
            .text_size(px(font_size * scale))
            .line_height(px(size.line_height()))
            .font_weight(weight(weight_token))
            .font_features(features)
            .text_color(ink)
            .whitespace_nowrap()
            .child(self.text)
    }
}
