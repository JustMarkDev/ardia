use super::type_size;
use crate::scale::px;
use ardia_theme::tokens::{DISPLAY_LINE_HEIGHT, TypeSize};
use gpui::{FontWeight, Styled};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    Hero,
    Display,
    Heading,
    Title,
    Label,
    Body,
    Supporting,
    Caption,
    Tiny,
    Badge,
}

impl TextRole {
    pub const ALL: [Self; 10] = [
        Self::Hero,
        Self::Display,
        Self::Heading,
        Self::Title,
        Self::Label,
        Self::Body,
        Self::Supporting,
        Self::Caption,
        Self::Tiny,
        Self::Badge,
    ];

    pub fn metrics(self) -> (f32, f32, FontWeight) {
        use FontWeight as W;
        let (size, weight) = match self {
            Self::Hero => return (type_size::hero(), DISPLAY_LINE_HEIGHT, W::BOLD),
            Self::Display => return (type_size::display(), DISPLAY_LINE_HEIGHT, W::SEMIBOLD),
            Self::Heading => (TypeSize::Large, W::SEMIBOLD),
            Self::Title => (TypeSize::Title, W::SEMIBOLD),
            Self::Label => (TypeSize::Body, W::SEMIBOLD),
            Self::Body => (TypeSize::Body, W::NORMAL),
            Self::Supporting => (TypeSize::Small, W::NORMAL),
            Self::Caption => (TypeSize::Caption, W::NORMAL),
            Self::Tiny => (TypeSize::Tiny, W::MEDIUM),
            Self::Badge => (TypeSize::Badge, W::SEMIBOLD),
        };
        (size.points(), size.line_height(), weight)
    }

    pub fn apply<T: Styled>(self, element: T) -> T {
        let (size, height, weight) = self.metrics();
        element
            .text_size(px(size))
            .line_height(px(height))
            .font_weight(weight)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelText {
    pub label: gpui::Hsla,
    pub supporting: gpui::Hsla,
    pub link: gpui::Hsla,
    pub destructive: gpui::Hsla,
}

impl PanelText {
    pub fn resolve(roles: &ardia_theme::ColorRoles, high_contrast: bool) -> Self {
        use crate::primitives::theme_bridge::hsla;
        let stock = ardia_theme::tokens::roles(roles.dark);
        let group = roles.group_fill.over(roles.panel);
        let foreground = |ink: ardia_theme::RgbaColor, base, surface: ardia_theme::RgbaColor| {
            if ink != base && !high_contrast {
                return hsla(ink);
            }
            let floor = if high_contrast { 7. } else { 4.6 };
            let candidate = (0..=16)
                .map(|step| ink.mix(roles.text_primary, step as f32 / 16.))
                .find(|color| color.over(surface).contrast_ratio(surface) >= floor)
                .unwrap_or(roles.text_primary);
            hsla(candidate)
        };
        let label = roles.text_primary.with_alpha(roles.text_primary.a * 0.85);
        Self {
            label: if high_contrast {
                hsla(roles.text_primary)
            } else {
                foreground(label, label, roles.row_hover.over(group))
            },
            supporting: foreground(roles.text_secondary, stock.text_secondary, group),
            link: foreground(roles.form_accent, stock.form_accent, group),
            destructive: foreground(
                roles.destructive,
                stock.destructive,
                roles.prompt_fill.over(group),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::theme_bridge::hsla;
    use ardia_theme::tokens;

    #[test]
    fn component_gallery_panel_text_keeps_theme_overrides() {
        let mut roles = tokens::LIGHT;
        roles.form_accent = roles.text_primary;
        roles.destructive = roles.warning;
        roles.text_secondary = roles.text_tab;
        let ink = PanelText::resolve(&roles, false);
        assert_eq!(ink.supporting, hsla(roles.text_secondary));
        assert_eq!(ink.link, hsla(roles.form_accent));
        assert_eq!(ink.destructive, hsla(roles.destructive));
    }
}
