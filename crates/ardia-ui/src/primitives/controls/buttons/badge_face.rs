use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeShape {
    #[default]
    Capsule,
    Tag,
}

impl BadgeShape {
    pub fn corner(self, height: f32) -> f32 {
        match self {
            BadgeShape::Capsule => capsule(height),
            BadgeShape::Tag => badge_corner(height),
        }
    }
}

pub const BADGE_RING_WIDTH: f32 = crate::primitives::tokens::THICK_HAIRLINE;

#[derive(IntoElement)]
pub struct Badge {
    text: SharedString,
    tone: BadgeTone,
    size: BadgeSize,
    shape: BadgeShape,
    ring: Option<Hsla>,
    icon: Option<Icon>,
    p: Palette,
}

impl Badge {
    pub fn new(text: impl Into<SharedString>, p: &Palette) -> Self {
        Badge {
            text: text.into(),
            tone: BadgeTone::Neutral,
            size: BadgeSize::M,
            shape: BadgeShape::Capsule,
            ring: None,
            icon: None,
            p: *p,
        }
    }

    pub fn tone(mut self, tone: BadgeTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn small(mut self) -> Self {
        self.size = BadgeSize::S;
        self
    }

    pub fn size(mut self, size: BadgeSize) -> Self {
        self.size = size;
        self
    }

    pub fn capsule(mut self) -> Self {
        self.shape = BadgeShape::Capsule;
        self
    }

    pub fn tag(mut self) -> Self {
        self.shape = BadgeShape::Tag;
        self
    }

    pub fn ring(mut self, color: Hsla) -> Self {
        self.ring = Some(color);
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn glyph(&self) -> Option<(Icon, f32)> {
        let (_, size, _) = self.size.metrics();
        self.icon.map(|icon| (icon, size.points()))
    }

    pub fn corner(&self) -> f32 {
        self.shape.corner(self.size.metrics().0)
    }

    pub fn colors(&self) -> (Hsla, Hsla) {
        badge_look(&self.p, self.tone)
    }

    pub fn ring_color(&self) -> Option<Hsla> {
        self.ring
    }
}

impl Badge {
    pub(crate) fn toolbar(text: SharedString, fill: Hsla, ink: Hsla) -> Div {
        face(fill, ink, 11., TypeSize::Badge, FontWeight::SEMIBOLD, 2.5).child(text)
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (height, size, weight_token) = self.size.metrics();
        let (fill, ink) = self.colors();
        let corner = self.corner();
        let glyph = self.glyph();
        let padding = self.size.padding();
        face(fill, ink, height, size, weight_token, padding)
            .when_some(glyph, |this, (glyph, side)| {
                this.gap(px(space::XS)).child(icon(glyph, side, ink))
            })
            .child(self.text)
            .min_w(px(height))
            .rounded(px(corner))
            .when_some(self.ring, |this, ring| {
                this.border(px(BADGE_RING_WIDTH)).border_color(ring)
            })
    }
}

fn face(
    fill: Hsla,
    ink: Hsla,
    height: f32,
    size: TypeSize,
    weight_token: FontWeight,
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
        .font_weight(weight_token)
        .font_features(crate::primitives::fade_label::tabular_digits())
        .text_color(ink)
        .whitespace_nowrap()
}
