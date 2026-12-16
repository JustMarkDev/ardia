use super::*;
use crate::primitives::glass::GlassRole;
use ardia_theme::tokens::radius;

impl Gallery {
    pub(super) fn calibration(&self, look: &Look, window: &Window) -> Div {
        let p = &look.p;
        let light = hsla(
            Theme::preset(ThemeFamily::Preset(self.profile), false)
                .roles
                .panel,
        );
        let dark = hsla(
            Theme::preset(ThemeFamily::Preset(self.profile), true)
                .roles
                .panel,
        );
        let color = hsla(self.profile.spec().swatch);
        let samples = [
            (GlassRole::Control, "Control", "Reload"),
            (GlassRole::Popover, "Popover", "Bookmarks"),
            (GlassRole::Command, "Command", "Find in page"),
            (GlassRole::Sheet, "Sheet", "New folder"),
            (GlassRole::Sidebar, "Sidebar", "Open tabs"),
        ];
        let mut grid =
            stack()
                .gap(px(space::S))
                .child(row().flex_nowrap().child(div().w(px(124.))).children(
                    ["Light", "Dark", "Color", "Text"].map(|name| caption(p, name).flex_1()),
                ));
        for (role, name, example) in samples {
            let mut line = row().flex_nowrap().child(
                stack()
                    .w(px(124.))
                    .gap(px(space::XS))
                    .child(name)
                    .child(caption(p, format!("{:.0}% tint", role.opacity() * 100.))),
            );
            for (index, base) in [light, dark, color, light].into_iter().enumerate() {
                let mut cell = div()
                    .id((name, index))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(px(64.))
                    .rounded(px(radius::card()))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::primitives::glass::vibrancy_backdrop(
                        gpui::VisualEffectMaterial::Sidebar,
                        "sample-base",
                        radius::card(),
                        true,
                        if index == 1 {
                            gpui::BackdropAppearance::Dark
                        } else {
                            gpui::BackdropAppearance::Light
                        },
                        gpui::VisualEffectLayers {
                            tint: Some(base.into()),
                            ..Default::default()
                        },
                        base.into(),
                    ));
                if index == 3 {
                    cell = cell.child(div().absolute().inset_0().text_color(dark)
                        .child("Browser history and bookmarks. Search your open tabs and saved pages. Recent downloads and site settings."));
                }
                let plate = if look.glass && window.composites_liquid_glass() {
                    if role == GlassRole::Sidebar {
                        div().bg(role.tint(p.glass_panel_tint))
                    } else {
                        crate::primitives::glass::liquid_glass_shell(
                            radius::badge(),
                            role.tint(p.glass_panel_tint),
                        )
                    }
                } else {
                    div().bg(p.panel)
                };
                let plate = plate
                    .relative()
                    .rounded(px(radius::badge()))
                    .px(px(space::L))
                    .py(px(space::S))
                    .text_color(p.text)
                    .child(div().relative().child(example));
                line = line.child(cell.child(plate));
            }
            grid = grid.child(line);
        }
        stack().child("Glass calibration").child(grid)
    }
}
