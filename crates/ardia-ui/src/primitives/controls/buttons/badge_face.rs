use super::*;

impl Badge {
    pub(crate) fn toolbar(text: SharedString, fill: Hsla, ink: Hsla) -> Div {
        face(text, fill, ink, 11., TypeSize::Badge, Weight::Semibold, 2.5)
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (height, size, weight_token) = self.size.metrics();
        let (fill, ink) = badge_look(&self.p, self.tone);
        face(self.text, fill, ink, height, size, weight_token, space::XS).min_w(px(height))
    }
}

fn face(
    text: SharedString,
    fill: Hsla,
    ink: Hsla,
    height: f32,
    size: TypeSize,
    weight_token: Weight,
    padding: f32,
) -> Div {
    div()
        .flex_none()
        .h(px(height))
        .rounded(px(capsule(height)))
        .px(px(padding))
        .flex()
        .items_center()
        .justify_center()
        .bg(fill)
        .text_size(px(size.points()))
        .line_height(px(size.line_height()))
        .font_weight(weight(weight_token))
        .font_features(crate::primitives::fade_label::tabular_digits())
        .text_color(ink)
        .whitespace_nowrap()
        .child(text)
}
