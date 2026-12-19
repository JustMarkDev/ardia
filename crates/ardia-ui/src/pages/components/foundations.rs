use super::*;
use crate::icon_picker::symbols::SymbolWeight;
use crate::primitives::glass::{GlassState, control_glass_on_surface};
use crate::primitives::glass_states::{
    GLASS_CONTROL_GROUP, GlassBacking, GlassStates, stateful_glass,
};
use crate::primitives::tokens::icon_size;

impl Gallery {
    pub(super) fn profile_swatches(&self, cx: &Context<Self>) -> Div {
        row()
            .gap(px(ardia_theme::tokens::swatch::GAP))
            .children(ProfileColor::ALL.into_iter().map(|color| {
                profile_swatch(color.key(), color, self.profile == color).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.profile = color;
                        cx.notify();
                    },
                ))
            }))
    }

    pub(super) fn typography(&self, p: &Palette) -> Div {
        let roles = TextRole::ALL.map(|role| {
            let example = match role {
                TextRole::Hero => "Welcome to Ardia",
                TextRole::Display => "Settings",
                TextRole::Heading => "Privacy and security",
                TextRole::Title => "Site permissions",
                TextRole::TitleEmphasis => "Profile settings",
                TextRole::Label => "Location",
                TextRole::BodyStrong => "Delete profile?",
                TextRole::BodyEmphasis => "Open links in new tabs",
                TextRole::Body => "Ask before sharing your location",
                TextRole::SupportingStrong => "Recently closed",
                TextRole::SupportingEmphasis => "Vertical tabs",
                TextRole::Supporting => "Change this for individual sites.",
                TextRole::CaptionStrong => "PINNED",
                TextRole::CaptionEmphasis => "Show all downloads",
                TextRole::Caption => "Updated 2 minutes ago",
                TextRole::Tiny => "⌘ K",
                TextRole::Badge => "12",
                TextRole::BadgeStrong => "VISA",
            };
            let (size, line, weight) = role.metrics();
            row()
                .justify_between()
                .py(px(space::L))
                .border_b(px(HAIRLINE))
                .border_color(p.group_border)
                .child(
                    caption(p, format!("{role:?}"))
                        .text_color(p.text_tab)
                        .w(px(100.)),
                )
                .child(role.apply(div()).flex_1().min_w(px(160.)).child(example))
                .child(metric(p, format!("{size} / {line} pt   ·   {}", weight.0)))
        });
        stack()
            .gap(px(space::XXXL))
            .debug_selector(|| "gallery-typography".into())
            .child(titled(
                p,
                "Text styles",
                "Size / line height   ·   Weight",
                stack().gap_0().children(roles),
            ))
            .child(group(
                p,
                "Monospace",
                "Code, shortcuts and token values",
                row()
                    .justify_between()
                    .child(
                        div()
                            .font_family(crate::look::mono_font())
                            .child("TextRole::Body"),
                    )
                    .child(caption(p, "Use the system face for interface text.")),
            ))
    }

    pub(super) fn glyphs(&self, look: &Look) -> Div {
        let p = &look.p;
        let weights = [
            SymbolWeight::Regular,
            SymbolWeight::Medium,
            SymbolWeight::Semibold,
            SymbolWeight::Bold,
        ];
        let brand = row()
            .justify_around()
            .child(sample(
                "Winter app icon",
                gpui::img(crate::winter_icon::themed_app_icon_svg(
                    look.theme.roles.accent,
                    p.dark,
                ))
                .size(px(space::HUGE + space::XL))
                .rounded(px(radius::card())),
                p,
            ))
            .child(sample(
                "New Tab mark",
                gpui::img(crate::ntp::mark_image()).size(px(space::HUGE + space::XL)),
                p,
            ))
            .child(sample(
                "Monochrome glyph",
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(space::HUGE + space::XL))
                    .child(icon(Icon::ArdiaMark, space::XXL, p.text)),
                p,
            ));
        let glyphs = row()
            .gap(px(space::XL))
            .children(Icon::ALL.iter().map(|glyph| {
                stack()
                    .items_center()
                    .w(px(space::HUGE * 4.))
                    .child(icon(*glyph, type_size::large(), p.icon))
                    .child(caption(p, format!("{glyph:?}")))
            }));
        stack()
            .gap(px(space::XXXL))
            .debug_selector(|| "gallery-glyphs".into())
            .child(group(
                p,
                "Brand mark",
                "Winter icon adapts to the active profile color and appearance",
                brand,
            ))
            .child(group(
                p,
                "Symbol weight",
                "Regular by default   ·   Match nearby text for emphasis",
                row().justify_around().children(weights.map(|weight| {
                    stack()
                        .items_center()
                        .child(icon(Icon::Bookmark, type_size::large(), p.text).weight(weight))
                        .child(metric(p, format!("{weight:?}  {}", weight.value())))
                })),
            ))
            .child(group(
                p,
                "Glyph sizes",
                "icon_size tokens for glyphs inside rows, badges and quiet links",
                row()
                    .justify_around()
                    .children(icon_size::ALL.map(|(name, size)| {
                        stack()
                            .items_center()
                            .child(icon(Icon::Bookmark, size, p.icon))
                            .child(metric(p, format!("{name}  {size} pt")))
                    })),
            ))
            .child(group(
                p,
                "Icon library",
                format!("{} built-in glyphs", Icon::ALL.len()),
                glyphs,
            ))
    }

    pub(super) fn materials(&self, look: &Look, cx: &Context<Self>) -> Div {
        let p = &look.p;
        let card = |title: &'static str, note: &'static str| {
            stack()
                .relative()
                .p(px(space::XL))
                .gap(px(space::S))
                .child(icon(Icon::Bookmark, type_size::large(), p.text))
                .child(TextRole::Title.apply(div()).child(title))
                .child(caption(p, note).text_color(p.text_tab))
        };
        let panel_fallback = if p.glass {
            "Regular glass · Popovers, menus, dialogs"
        } else {
            "Classic fallback · Popovers and menus"
        };
        let control_note = if p.glass {
            "InteractiveClear · Sidebar tiles and pills"
        } else {
            "Classic fallback · Chrome controls"
        };
        let specimens: [(&'static str, &'static str, &'static str, gpui::AnyElement); 6] = [
            (
                "Solid",
                "Forms, settings and page content",
                "solid-material",
                card("Solid surface", "Opaque p.panel fill")
                    .w_full()
                    .rounded(px(radius::card()))
                    .bg(p.panel)
                    .border(px(HAIRLINE))
                    .border_color(p.popover_border)
                    .into_any_element(),
            ),
            (
                "Panel Glass",
                panel_fallback,
                "panel-glass-material",
                p.popover_panel("gallery-panel-glass", radius::card())
                    .w_full()
                    .child(card("Floating panel", "glass_panel · Regular"))
                    .into_any_element(),
            ),
            (
                "Hover Panel",
                "Tab hover cards and group panels · hover_panel",
                "hover-glass-material",
                p.hover_panel("gallery-hover-glass", radius::card())
                    .w_full()
                    .child(card("Hover card", "hover_panel · Popover"))
                    .into_any_element(),
            ),
            (
                "Control Glass",
                control_note,
                "control-glass-material",
                div()
                    .id("gallery-control-glass")
                    .group(GLASS_CONTROL_GROUP)
                    .relative()
                    .w_full()
                    .rounded(px(radius::card()))
                    .when(p.glass, |this| {
                        this.child(stateful_glass(
                            look,
                            radius::card(),
                            GlassStates::TILE,
                            GlassBacking::Native,
                        ))
                    })
                    .when(!p.glass, |this| {
                        this.bg(p.control)
                            .border(px(HAIRLINE))
                            .border_color(p.control_border)
                    })
                    .child(card("Chrome control", "stateful_glass · 50%"))
                    .into_any_element(),
            ),
            (
                "Surface Glass",
                "Painted sheen · URL pill and bar buttons",
                "surface-glass-material",
                div()
                    .relative()
                    .w_full()
                    .rounded(px(radius::card()))
                    .child(control_glass_on_surface(
                        look,
                        radius::card(),
                        GlassState::Rest,
                    ))
                    .child(card("Page control", "No hole through content"))
                    .into_any_element(),
            ),
            (
                "Theme Backdrop",
                "Glass-off fallback · Profile sidebar gradient & vibrancy",
                "theme-backdrop-material",
                p.solid_panel("gallery-theme-backdrop", radius::card())
                    .w_full()
                    .child(card("Profile theme", "Matches sidebar gradient"))
                    .into_any_element(),
            ),
        ];
        let samples = specimens.into_iter().map(|(label, usage, id, plate)| {
            stack()
                .min_w(px(230.))
                .max_w_full()
                .flex_1()
                .child(self.materials_stage(id, p, row().child(plate)))
                .child(TextRole::Label.apply(div()).child(label))
                .child(caption(p, usage))
        });
        let rules = [
            (
                "Content surfaces",
                "Keep pages, Settings, and form cards solid so text stays sharp.",
            ),
            (
                "Floating overlays",
                "Use one Regular glass_panel shell; keep rows and buttons inside it solid.",
            ),
            (
                "Window-frame chrome",
                "Use InteractiveClear control glass only on Layer 0 (pinned tiles, sidebar pills).",
            ),
            (
                "Liquid Glass off",
                "Panels and popovers use the active profile's backdrop. Tooltips stay opaque in both modes.",
            ),
        ];
        stack()
            .gap(px(space::XXXL))
            .debug_selector(|| "gallery-materials".into())
            .child(titled(
                p,
                "Liquid Glass and materials",
                "Every material variant over the same high-contrast backdrop",
                row().items_start().gap(px(space::XL)).children(samples),
            ))
            .child(titled(
                p,
                "Merging glass group",
                "InteractiveRegular · Grouped controls fuse when brought together",
                self.materials_stage("gallery-merging-material", p, self.glass_group(look, cx)),
            ))
            .child(group(
                p,
                "When to use each material",
                "Never stack native glass on glass or punch holes through opaque page cards",
                stack()
                    .gap(px(space::XL))
                    .children(rules.map(|(name, rule)| {
                        row()
                            .items_start()
                            .child(TextRole::Label.apply(div()).w(px(165.)).child(name))
                            .child(div().flex_1().text_color(p.text_tab).child(rule))
                    })),
            ))
    }
}

pub(super) fn metric(p: &Palette, value: impl Into<SharedString>) -> Div {
    caption(p, value)
        .font_family(crate::look::mono_font())
        .text_color(p.text_tab)
}
