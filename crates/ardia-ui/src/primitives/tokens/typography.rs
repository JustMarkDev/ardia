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
    TitleEmphasis,
    Label,
    BodyStrong,
    BodyEmphasis,
    Body,
    SupportingStrong,
    SupportingEmphasis,
    Supporting,
    CaptionStrong,
    CaptionEmphasis,
    Caption,
    Tiny,
    Badge,
    BadgeStrong,
}

impl TextRole {
    pub const ALL: [Self; 18] = [
        Self::Hero,
        Self::Display,
        Self::Heading,
        Self::Title,
        Self::TitleEmphasis,
        Self::Label,
        Self::BodyStrong,
        Self::BodyEmphasis,
        Self::Body,
        Self::SupportingStrong,
        Self::SupportingEmphasis,
        Self::Supporting,
        Self::CaptionStrong,
        Self::CaptionEmphasis,
        Self::Caption,
        Self::Tiny,
        Self::Badge,
        Self::BadgeStrong,
    ];

    pub fn metrics(self) -> (f32, f32, FontWeight) {
        use FontWeight as W;
        let (size, weight) = match self {
            Self::Hero => return (type_size::hero(), DISPLAY_LINE_HEIGHT, W::BOLD),
            Self::Display => return (type_size::display(), DISPLAY_LINE_HEIGHT, W::SEMIBOLD),
            Self::Heading => (TypeSize::Large, W::SEMIBOLD),
            Self::Title => (TypeSize::Title, W::SEMIBOLD),
            Self::TitleEmphasis => (TypeSize::Title, W::MEDIUM),
            Self::Label => (TypeSize::Body, W::SEMIBOLD),
            Self::BodyStrong => (TypeSize::Body, W::BOLD),
            Self::BodyEmphasis => (TypeSize::Body, W::MEDIUM),
            Self::Body => (TypeSize::Body, W::NORMAL),
            Self::SupportingStrong => (TypeSize::Small, W::SEMIBOLD),
            Self::SupportingEmphasis => (TypeSize::Small, W::MEDIUM),
            Self::Supporting => (TypeSize::Small, W::NORMAL),
            Self::CaptionStrong => (TypeSize::Caption, W::SEMIBOLD),
            Self::CaptionEmphasis => (TypeSize::Caption, W::MEDIUM),
            Self::Caption => (TypeSize::Caption, W::NORMAL),
            Self::Tiny => (TypeSize::Tiny, W::MEDIUM),
            Self::Badge => (TypeSize::Badge, W::SEMIBOLD),
            Self::BadgeStrong => (TypeSize::Badge, W::EXTRA_BOLD),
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
    pub warning: gpui::Hsla,
    pub warning_glyph: gpui::Hsla,
}

impl PanelText {
    pub fn resolve(
        roles: &ardia_theme::ColorRoles,
        high_contrast: bool,
        tinted_panel: gpui::Hsla,
        card: gpui::Hsla,
    ) -> Self {
        use crate::primitives::theme_bridge::{hsla, theme_color};
        let stock = ardia_theme::tokens::roles(roles.dark);
        let group = roles.group_fill.over(roles.panel);
        let tinted_panel = theme_color(tinted_panel).opaque();
        let card = theme_color(card);
        let foreground =
            |ink: ardia_theme::RgbaColor, base, surfaces: &[ardia_theme::RgbaColor]| {
                if ink != base && !high_contrast {
                    return hsla(ink);
                }
                let floor = if high_contrast { 7. } else { 4.6 };
                let candidate = (0..=16)
                    .map(|step| ink.mix(roles.text_primary, step as f32 / 16.))
                    .find(|color| {
                        surfaces
                            .iter()
                            .all(|surface| color.over(*surface).contrast_ratio(*surface) >= floor)
                    })
                    .unwrap_or(roles.text_primary);
                hsla(candidate)
            };
        let label = roles.text_primary.with_alpha(roles.text_primary.a * 0.85);
        Self {
            label: if high_contrast {
                hsla(roles.text_primary)
            } else {
                foreground(label, label, &[roles.row_hover.over(group)])
            },
            supporting: foreground(roles.text_secondary, stock.text_secondary, &[group]),
            link: foreground(roles.form_accent, stock.form_accent, &[group]),
            destructive: foreground(
                roles.destructive,
                stock.destructive,
                &[roles.prompt_fill.over(group), tinted_panel],
            ),
            warning: warning_ink(roles, high_contrast, tinted_panel, card, WarningUse::Text),
            warning_glyph: warning_ink(roles, high_contrast, tinted_panel, card, WarningUse::Glyph),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WarningUse {
    Text,
    Glyph,
}

fn warning_ink(
    roles: &ardia_theme::ColorRoles,
    high_contrast: bool,
    tinted_panel: ardia_theme::RgbaColor,
    card: ardia_theme::RgbaColor,
    use_: WarningUse,
) -> gpui::Hsla {
    use crate::primitives::controls::{NOTICE_TINT_DARK, NOTICE_TINT_LIGHT};
    use crate::primitives::theme_bridge::hsla;
    use ardia_theme::RgbaColor;
    let ink = roles.warning;
    if ink != ardia_theme::tokens::roles(roles.dark).warning && !high_contrast {
        return hsla(ink);
    }
    let panel = roles.panel.over(tinted_panel);
    let group = roles.group_fill.over(panel);
    let notice = ink.with_alpha(if roles.dark {
        NOTICE_TINT_DARK
    } else {
        NOTICE_TINT_LIGHT
    });
    let window = if roles.dark {
        ardia_theme::tokens::system::WINDOW_GROUND_DARK
    } else {
        ardia_theme::tokens::system::WINDOW_GROUND_LIGHT
    };
    let (text_floor, glyph_floor) = if high_contrast { (7., 4.5) } else { (4.6, 3.1) };
    let text_grounds = [panel, group, card.over(panel)];
    let glyph_grounds = [notice.over(panel), notice.over(group), window];
    let clears = |color: &RgbaColor, grounds: &[RgbaColor], floor: f32| {
        grounds
            .iter()
            .all(|ground| color.over(*ground).contrast_ratio(*ground) >= floor)
    };
    let candidate = (0..=40)
        .flat_map(|step| {
            let shift = step as f32 / 80.;
            [ink.lightened(-shift), ink.lightened(shift)]
        })
        .find(|color| {
            (use_ == WarningUse::Glyph || clears(color, &text_grounds, text_floor))
                && clears(color, &glyph_grounds, glyph_floor)
        })
        .unwrap_or(roles.text_primary);
    hsla(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::theme_bridge::hsla;
    use ardia_theme::tokens;
    use ardia_theme::tokens::TypeSize;

    #[test]
    fn emphasis_roles_cover_the_common_size_and_weight_pairs() {
        use gpui::FontWeight as W;
        for (role, size, weight) in [
            (TextRole::TitleEmphasis, TypeSize::Title, W::MEDIUM),
            (TextRole::BodyStrong, TypeSize::Body, W::BOLD),
            (TextRole::BadgeStrong, TypeSize::Badge, W::EXTRA_BOLD),
            (TextRole::BodyEmphasis, TypeSize::Body, W::MEDIUM),
            (TextRole::SupportingStrong, TypeSize::Small, W::SEMIBOLD),
            (TextRole::SupportingEmphasis, TypeSize::Small, W::MEDIUM),
            (TextRole::CaptionStrong, TypeSize::Caption, W::SEMIBOLD),
            (TextRole::CaptionEmphasis, TypeSize::Caption, W::MEDIUM),
        ] {
            assert_eq!(
                role.metrics(),
                (size.points(), size.line_height(), weight),
                "{role:?}"
            );
            assert!(TextRole::ALL.contains(&role));
        }
        let mut pairs: Vec<_> = TextRole::ALL
            .iter()
            .map(|role| {
                let (size, _, weight) = role.metrics();
                (size.to_bits(), weight.0.to_bits())
            })
            .collect();
        pairs.sort_unstable();
        pairs.dedup();
        assert_eq!(pairs.len(), TextRole::ALL.len());
    }

    #[test]
    fn component_gallery_panel_text_keeps_theme_overrides() {
        let mut roles = tokens::LIGHT;
        roles.form_accent = roles.text_primary;
        roles.destructive = roles.warning;
        roles.text_secondary = roles.text_tab;
        let ink = PanelText::resolve(&roles, false, hsla(roles.panel), hsla(roles.card));
        assert_eq!(ink.supporting, hsla(roles.text_secondary));
        assert_eq!(ink.link, hsla(roles.form_accent));
        assert_eq!(ink.destructive, hsla(roles.destructive));
    }
}
