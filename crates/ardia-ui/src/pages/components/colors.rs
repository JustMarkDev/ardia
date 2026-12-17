use super::foundations::metric;
use super::*;
use crate::primitives::controls::{ButtonKind, push_look};
use ardia_theme::RgbaColor;

struct Swatch {
    color: RgbaColor,
    names: Vec<&'static str>,
}

fn color_roles(theme: &Theme) -> Vec<Swatch> {
    let r = theme.roles;
    let colors = [
        ("card", r.card),
        ("card_edge", r.card_edge),
        ("divider", r.divider),
        ("text_primary", r.text_primary),
        ("text_tab", r.text_tab),
        ("text_secondary", r.text_secondary),
        ("text_tertiary", r.text_tertiary),
        ("icon", r.icon),
        ("icon_disabled", r.icon_disabled),
        ("mark", r.mark),
        ("tab_hover", r.tab_hover),
        ("tab_pressed", r.tab_pressed),
        ("tab_selected", r.tab_selected),
        ("tab_selected_text", r.tab_selected_text),
        ("tab_selected_shadow", r.tab_selected_shadow),
        ("pinned_resting", r.pinned_resting),
        ("pinned_resting_stroke", r.pinned_resting_stroke),
        ("pinned_selected_fill", r.pinned_selected_fill),
        ("pinned_selected_rim", r.pinned_selected_rim),
        ("pinned_selected_outline", r.pinned_selected_outline),
        ("toolbar_hover", r.toolbar_hover),
        ("toolbar_pressed", r.toolbar_pressed),
        ("url_pill", r.url_pill),
        ("panel", r.panel),
        ("panel_border", r.panel_border),
        ("scrim", r.scrim),
        ("row_selected", r.row_selected),
        ("row_hover", r.row_hover),
        ("command_bar_selected", r.command_bar_selected),
        ("command_bar_hover", r.command_bar_hover),
        ("selection", r.selection),
        ("placeholder", r.placeholder),
        ("chip_border", r.chip_border),
        ("chip_text", r.chip_text),
        ("go_button", r.go_button),
        ("go_button_hover", r.go_button_hover),
        ("go_button_pressed", r.go_button_pressed),
        ("go_button_idle", r.go_button_idle),
        ("ntp_bar_solid", r.ntp_bar_solid),
        ("ntp_bar_border", r.ntp_bar_border),
        ("accent", r.accent),
        ("favicon_tile", r.favicon_tile),
        ("drop_zone_fill", r.drop_zone_fill),
        ("popover_fill", r.popover_fill),
        ("popover_tint", r.popover_tint),
        ("popover_border", r.popover_border),
        ("popover_row_pressed", r.popover_row_pressed),
        ("prompt_fill", r.prompt_fill),
        ("prompt_fill_hover", r.prompt_fill_hover),
        ("prompt_fill_pressed", r.prompt_fill_pressed),
        ("toggle_off", r.toggle_off),
        ("tooltip_fill", r.tooltip_fill),
        ("tooltip_ring", r.tooltip_ring),
        ("tooltip_text", r.tooltip_text),
        ("on_primary", r.on_primary),
        ("ring_radio_fill", r.ring_radio_fill),
        ("ring_radio_border", r.ring_radio_border),
        ("ring_radio_on", r.ring_radio_on),
        ("hud_close_fill", r.hud_close_fill),
        ("hud_close_hover", r.hud_close_hover),
        ("hud_close_border", r.hud_close_border),
        ("hud_close_glyph", r.hud_close_glyph),
        ("group_fill", r.group_fill),
        ("group_border", r.group_border),
        ("control", r.control),
        ("control_hover", r.control_hover),
        ("control_pressed", r.control_pressed),
        ("control_border", r.control_border),
        ("field", r.field),
        ("field_border", r.field_border),
        ("switch_off", r.switch_off),
        ("knob_border", r.knob_border),
        ("form_accent", r.form_accent),
        ("form_accent_pressed", r.form_accent_pressed),
        ("on_accent", r.on_accent),
        ("destructive", r.destructive),
        ("warning", r.warning),
        ("success", r.success),
        ("done", r.done),
        ("search_flash", r.search_flash),
        ("badge_fill", r.badge_fill),
        ("chip_fill", r.chip_fill),
        ("progress_track", r.progress_track),
        ("toast_fill", r.toast_fill),
        ("tab_selected_border_top", r.tab_selected_border[0]),
        ("tab_selected_border_bottom", r.tab_selected_border[1]),
    ];
    let mut indices = std::collections::HashMap::new();
    let mut groups = Vec::new();
    for (name, color) in colors {
        let index = indices.entry(color.to_u8()).or_insert_with(|| {
            groups.push(Swatch {
                color,
                names: Vec::new(),
            });
            groups.len() - 1
        });
        groups[*index].names.push(name);
    }
    groups.sort_by_key(|group| std::cmp::Reverse(group.names.len()));
    groups
}

fn rgba_value(value: gpui::Hsla) -> RgbaColor {
    let c = gpui::Rgba::from(value);
    RgbaColor::new(c.r, c.g, c.b, c.a)
}

fn sample_contrast(ink: RgbaColor, fill: RgbaColor, canvas: RgbaColor) -> f32 {
    let base = fill.over(canvas);
    ink.over(base).contrast_ratio(base)
}

fn pairings(p: &Palette) -> Div {
    let primary = push_look(p, ButtonKind::Primary);
    let destructive = push_look(p, ButtonKind::Destructive);
    let link = push_look(p, ButtonKind::Link);
    let pairs = [
        ("Primary text", "Page title", p.text, p.panel),
        (
            "Secondary text",
            "Last updated",
            p.panel_text.supporting,
            p.panel,
        ),
        ("Field text", "Reading list", p.text, p.field),
        (
            "Primary action",
            "Continue",
            primary.ink,
            primary.rest.unwrap_or(p.panel),
        ),
        (
            "Destructive action",
            "Delete",
            destructive.ink,
            destructive.rest.unwrap_or(p.panel),
        ),
        ("Link", "View details", link.ink, p.panel),
    ];
    let canvas = rgba_value(p.canvas());
    let tiles = pairs.map(|(name, label, ink, fill)| {
        let contrast = sample_contrast(rgba_value(ink), rgba_value(fill), canvas);
        stack()
            .flex_1()
            .min_w(px(224.))
            .max_w_full()
            .child(
                div()
                    .bg(fill)
                    .text_color(ink)
                    .h(px(space::HUGE * 2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius::control()))
                    .child(label),
            )
            .child(
                row()
                    .justify_between()
                    .child(name)
                    .child(metric(p, format!("{contrast:.2}:1"))),
            )
    });
    titled(
        p,
        "Color pairs",
        "Text contrast on each sample background",
        row().gap(px(space::XXL)).children(tiles),
    )
}

impl Gallery {
    pub(super) fn colors(&self, theme: &Theme, p: &Palette, cx: &Context<Self>) -> Div {
        let swatches = [
            ("Text", p.text),
            ("Supporting", p.panel_text.supporting),
            ("Icon", p.icon),
            ("Panel", p.panel),
            ("Field", p.field),
            ("Border", p.field_border),
            ("Rest", p.prompt_fill),
            ("Hover", p.prompt_fill_hover),
            ("Pressed", p.prompt_fill_pressed),
            ("Accent", p.form_accent),
            ("Success", p.success),
            ("Destructive", p.destructive),
        ];
        let base = row()
            .gap(px(space::XL))
            .children(swatches.map(|(label, fill)| {
                row()
                    .flex_1()
                    .min_w(px(184.))
                    .flex_nowrap()
                    .child(
                        div()
                            .size(px(space::HUGE))
                            .rounded(px(radius::control()))
                            .bg(fill)
                            .border(px(HAIRLINE))
                            .border_color(p.control_border),
                    )
                    .child(
                        stack()
                            .gap(px(space::XXS))
                            .child(label)
                            .child(metric(p, rgba_value(fill).to_hex())),
                    )
            }));
        stack()
            .debug_selector(|| "gallery-colors".into())
            .gap(px(space::XXL))
            .child(group(p, "Semantic colors", "Current appearance", base))
            .child(pairings(p))
            .child(
                row()
                    .justify_between()
                    .child(TextRole::Label.apply(div()).child("Theme reference"))
                    .child(
                        PushButton::new(
                            "gallery-color-inventory",
                            if self.expanded.colors {
                                "Hide all roles"
                            } else {
                                "Show all roles"
                            },
                            p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.expanded.colors ^= true;
                            cx.notify();
                        })),
                    ),
            )
            .when(self.expanded.colors, |this| {
                this.child(self.inventory(theme, p, cx))
            })
    }

    fn inventory(&self, theme: &Theme, p: &Palette, cx: &Context<Self>) -> Div {
        let groups = color_roles(theme);
        let roles = groups.iter().map(|group| group.names.len()).sum::<usize>();
        let shared = groups.iter().filter(|group| group.names.len() > 1).count();
        let details = format!(
            "{} colors  ·  {roles} roles  ·  {shared} shared colors",
            groups.len()
        );
        let filter = Segmented::new("gallery-color-filter", self.color_filter, p)
            .option("All", None)
            .option("Shared", None)
            .option("Single role", None)
            .on_select(cx.processor(|this, index, _, cx| {
                this.color_filter = index;
                cx.notify();
            }));
        let samples = groups
            .into_iter()
            .filter(|group| match self.color_filter {
                1 => group.names.len() > 1,
                2 => group.names.len() == 1,
                _ => true,
            })
            .map(|group| {
                let value = group.color.to_hex();
                row()
                    .flex_nowrap()
                    .gap(px(space::XL))
                    .py(px(space::L))
                    .border_b(px(HAIRLINE))
                    .border_color(p.group_border)
                    .child(
                        div()
                            .flex_none()
                            .w(px(space::HUGE * 2.))
                            .h(px(space::HUGE))
                            .bg(hsla(group.color))
                            .border_1()
                            .border_color(p.control_border)
                            .rounded(px(radius::control())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(92.))
                            .font_family(crate::look::mono_font())
                            .text_size(px(type_size::small()))
                            .child(value),
                    )
                    .child(row().flex_1().min_w_0().gap(px(space::S)).children(
                        group.names.into_iter().map(|name| {
                            div()
                                .rounded(px(radius::badge()))
                                .bg(p.group_fill)
                                .px(px(space::M))
                                .py(px(space::XS))
                                .text_size(px(type_size::small()))
                                .text_color(p.text_tab)
                                .child(name)
                        }),
                    ))
            });
        stack()
            .debug_selector(|| "gallery-inventory".into())
            .child(titled(
                p,
                "Color roles",
                details,
                row()
                    .justify_between()
                    .child(filter)
                    .child(caption(p, "Grouped by RGBA in this appearance")),
            ))
            .child(stack().gap_0().children(samples))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_gallery_neutral_panel_labels_have_readable_contrast() {
        for dark in [false, true] {
            let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Plum), dark);
            for appearance in [theme.clone(), theme.high_contrast()] {
                let p = Look::gallery(appearance, None).p;
                let panel = rgba_value(p.panel);
                let group = rgba_value(p.group_fill).over(panel);
                for bg in [panel, group, rgba_value(p.canvas())] {
                    for (ink, fill) in [
                        (p.panel_text.supporting, RgbaColor::TRANSPARENT),
                        (push_look(&p, ButtonKind::Link).ink, RgbaColor::TRANSPARENT),
                        (
                            push_look(&p, ButtonKind::Destructive).ink,
                            rgba_value(p.prompt_fill),
                        ),
                    ] {
                        let ratio = sample_contrast(rgba_value(ink), fill, bg);
                        assert!(
                            ratio >= 4.5,
                            "{ink:?} over {fill:?} on {bg:?} has contrast {ratio}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn component_gallery_contrast_resolves_both_translucent_layers() {
        let white = RgbaColor::WHITE;
        let black = RgbaColor::BLACK;
        assert_eq!(sample_contrast(black, white, black), 21.);
        assert_eq!(sample_contrast(RgbaColor::TRANSPARENT, black, white), 1.);
        let gray = RgbaColor::white(0.5);
        let expected =
            RgbaColor::new(0.75, 0.75, 0.75, 1.).contrast_ratio(RgbaColor::new(0.5, 0.5, 0.5, 1.));
        assert!((sample_contrast(gray, gray, black) - expected).abs() < 0.001);
    }

    #[test]
    fn component_gallery_consolidates_matching_rgba_without_losing_roles() {
        for dark in [false, true] {
            let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Plum), dark);
            let groups = color_roles(&theme);
            let mut values = std::collections::HashSet::new();
            let mut roles = std::collections::HashSet::new();
            for group in groups {
                assert!(values.insert(group.color.to_u8()));
                for name in group.names {
                    assert!(roles.insert(name));
                }
            }
            assert_eq!(roles.len(), 86);
            assert!(values.len() < roles.len());
        }
    }
}
