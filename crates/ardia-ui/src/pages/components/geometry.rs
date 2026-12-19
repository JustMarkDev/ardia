use super::foundations::metric;
use super::*;
use crate::primitives::controls::{POPOVER_BORDER, field_box, focus_ring, tinted_shadows};
use crate::primitives::tokens::{border, shadow, shadows, sheet_width};
use ardia_theme::layout::{panel, sidebar};
use ardia_theme::tokens::{opacity, popover_width};

fn line(
    p: &Palette,
    name: impl Into<SharedString>,
    value: impl Into<SharedString>,
    example: Div,
) -> Div {
    row()
        .py(px(space::M))
        .border_b(px(border::DIVIDER))
        .border_color(p.group_border)
        .child(div().w(px(120.)).child(name.into()))
        .child(metric(p, value).w(px(92.)))
        .child(example.flex_1().min_w(px(112.)))
}

impl Gallery {
    pub(super) fn spacing(&self, p: &Palette) -> Div {
        let scale = [
            ("None", space::NONE),
            ("XXS", space::XXS),
            ("XS", space::XS),
            ("S", space::S),
            ("M", space::M),
            ("ML", space::ML),
            ("L", space::L),
            ("XL", space::XL),
            ("XXL", space::XXL),
            ("XXXL", space::XXXL),
            ("Huge", space::HUGE),
        ];
        let marker = |width| {
            div()
                .w(px(width))
                .h(px(panel::ROW_HEIGHT))
                .bg(p.accent.opacity(opacity::TINT_HOVER))
        };
        let examples = [
            (
                "Icon to label",
                panel::ICON_GAP,
                row()
                    .justify_center()
                    .gap_0()
                    .child(icon(Icon::Globe, panel::ICON_SIZE, p.icon))
                    .child(marker(panel::ICON_GAP))
                    .child("Website"),
            ),
            (
                "Panel inset",
                panel::INSET,
                row()
                    .gap_0()
                    .child(marker(panel::INSET))
                    .child(div().flex_1().child("Bookmarks"))
                    .child(marker(panel::INSET)),
            ),
            (
                "Section gap",
                space::XXXL,
                stack()
                    .gap_0()
                    .items_center()
                    .child("General")
                    .child(
                        div()
                            .w(px(96.))
                            .h(px(space::XXXL))
                            .bg(p.accent.opacity(opacity::TINT_HOVER)),
                    )
                    .child("Privacy"),
            ),
        ];
        let pairs = row()
            .items_start()
            .children(examples.map(|(name, gap, example)| {
                stack()
                    .flex_1()
                    .min_w(px(184.))
                    .max_w_full()
                    .child(
                        row()
                            .justify_between()
                            .child(name)
                            .child(metric(p, format!("{gap} pt"))),
                    )
                    .child(
                        example
                            .h(px(space::HUGE * 2.))
                            .justify_center()
                            .bg(p.panel)
                            .rounded(px(radius::control())),
                    )
            }));
        let bars = scale.map(|(name, value)| {
            line(
                p,
                name,
                format!("{value} pt"),
                row().gap_0().child(
                    div()
                        .w(px(value))
                        .h(px(space::XL))
                        .rounded(px(radius::badge()))
                        .bg(p.accent),
                ),
            )
        });
        stack()
            .gap(px(space::XXXL))
            .debug_selector(|| "gallery-spacing".into())
            .child(titled(
                p,
                "Spacing scale",
                "Actual size in points",
                stack().gap_0().children(bars),
            ))
            .child(group(
                p,
                "Spacing in context",
                "Tint marks the measured space",
                pairs,
            ))
    }

    pub(super) fn borders(&self, p: &Palette) -> Div {
        let fields = [
            ("Default", false, false),
            ("Focused", true, false),
            ("Invalid", false, true),
            ("Invalid focus", true, true),
        ];
        let examples = row().children(fields.map(|(name, focus, invalid)| {
            let ink = if invalid {
                p.destructive
            } else {
                p.form_accent
            };
            stack()
                .gap(px(space::L))
                .flex_1()
                .min_w(px(148.))
                .max_w_full()
                .child(caption(p, name))
                .child(
                    field_box(p)
                        .when(invalid, |b| b.border_color(ink))
                        .when(focus, |b| b.child(focus_ring(ink, radius::field(), false)))
                        .child(if invalid { "example" } else { "ardia.dev" }),
                )
        }));
        let strokes = [
            (
                "Divider",
                border::DIVIDER,
                p.divider,
                "Separate adjacent rows",
            ),
            (
                "Panel",
                POPOVER_BORDER,
                p.popover_border,
                "Outline a floating surface",
            ),
            (
                "Input",
                border::FIELD,
                p.field_border,
                "Define an editable field",
            ),
            (
                "Invalid",
                border::FIELD,
                p.destructive,
                "Pair with an error message",
            ),
            (
                "Focus ring",
                border::FOCUS,
                p.form_accent
                    .opacity(crate::primitives::controls::FOCUS_RING_ALPHA),
                "Show keyboard focus",
            ),
        ];
        let rows = strokes.map(|(name, width, color, usage)| {
            line(
                p,
                name,
                format!("{width} pt"),
                row()
                    .gap(px(space::XXL))
                    .child(div().w(px(110.)).h(px(width)).bg(color))
                    .child(caption(p, usage).text_color(p.text_tab)),
            )
        });
        stack()
            .gap(px(space::XXXL))
            .debug_selector(|| "gallery-borders".into())
            .child(group(
                p,
                "Field states",
                "Focus sits outside the field",
                examples.py(px(space::L)),
            ))
            .child(titled(
                p,
                "Stroke roles",
                "Widths stay consistent across themes",
                stack().gap_0().children(rows),
            ))
    }

    pub(super) fn elevation(&self, p: &Palette) -> Div {
        let levels = [
            ("Flat", None, "Cards, grouped sections and inputs"),
            (
                "Floating",
                Some(shadow::POPOVER),
                "Menus, popovers, hover cards and tooltips",
            ),
            (
                "Overlay",
                Some(shadow::DIALOG),
                "Modal dialogs, sheets and command bar",
            ),
        ];
        let tiles = levels.map(|(name, level, usage)| {
            let summary = match level {
                Some(level) => format!(
                    "{} pt   ·   +{} pt   ·   {:.0}%",
                    level.radius,
                    level.offset[1],
                    level.opacity(p.dark) * 100.
                ),
                None => "Border only  ·  No shadow".to_owned(),
            };
            stack()
                .flex_1()
                .min_w(px(220.))
                .max_w_full()
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .items_center()
                        .h(px(156.))
                        .rounded(px(radius::card()))
                        .bg(p.group_fill)
                        .child(
                            div()
                                .flex()
                                .justify_center()
                                .items_center()
                                .bg(p.panel)
                                .rounded(px(radius::card()))
                                .border(px(border::DIVIDER))
                                .border_color(p.popover_border)
                                .w(px(170.))
                                .h(px(82.))
                                .when_some(level, |card, level| {
                                    card.shadow(shadows(&level, p.dark))
                                })
                                .child(TextRole::Title.apply(div()).child(name)),
                        ),
                )
                .child(
                    row()
                        .justify_between()
                        .child(name)
                        .child(metric(p, summary)),
                )
                .child(caption(p, usage))
        });
        stack()
            .debug_selector(|| "gallery-elevation".into())
            .child(titled(
                p,
                "Elevation",
                "Three tiers  ·  Flat border, floating popover, modal overlay",
                row().gap(px(space::XXXL)).children(tiles),
            ))
            .child(titled(
                p,
                "Tile glow",
                "A tinted contact glow under a ringed pinned tile",
                div()
                    .size(px(space::HUGE))
                    .rounded(px(radius::control()))
                    .bg(p.panel)
                    .shadow(tinted_shadows(p.mark, &shadow::TILE_GLOW, p.dark)),
            ))
    }

    pub(super) fn layout_examples(&self, p: &Palette, cx: &Context<Self>) -> Div {
        const COLUMN_MIN: f32 = 176.;
        let limits = [
            ("Page", PAGE_WIDTH),
            ("Sheet", sheet_width::L),
            ("Popover", popover_width::S),
        ];
        let choose = limits
            .iter()
            .fold(
                Segmented::new("gallery-layout-width", self.layout_size, p),
                |bar, (name, _)| bar.option(*name, None),
            )
            .on_select(cx.processor(|this, index, _, cx| {
                this.layout_size = index;
                cx.notify();
            }));
        let max = limits[self.layout_size].1;
        let grid = row().gap(px(space::L)).w_full().max_w(px(max)).children(
            [
                ("Bookmarks", Icon::Bookmark, "12 saved pages"),
                ("History", Icon::Globe, "8 sites visited today"),
                ("Downloads", Icon::Download, "3 files this week"),
            ]
            .map(|(title, glyph, detail)| {
                stack()
                    .flex_1()
                    .min_w(px(COLUMN_MIN))
                    .max_w_full()
                    .bg(p.control)
                    .rounded(px(radius::control()))
                    .p(px(space::XL))
                    .child(
                        row()
                            .gap(px(space::M))
                            .child(icon(glyph, panel::ICON_SIZE, p.icon))
                            .child(TextRole::Label.apply(div()).child(title)),
                    )
                    .child(caption(p, detail).text_color(p.text_tab))
            }),
        );
        let preview = stack()
            .gap(px(space::XL))
            .child(
                row()
                    .justify_between()
                    .child(choose)
                    .child(metric(p, format!("Max {max} pt"))),
            )
            .child(div().flex().justify_center().w_full().child(grid))
            .child(caption(
                p,
                format!(
                    "Columns wrap when each would be narrower than {COLUMN_MIN} pt. Use {} pt gutters and {} pt inner padding.",
                    space::L,
                    space::XL
                ),
            ));
        let sizes = [
            (
                "Popovers",
                format!(
                    "{}  /  {}  /  {} pt",
                    popover_width::S,
                    popover_width::M,
                    popover_width::L
                ),
            ),
            (
                "Sheets",
                format!(
                    "{}  /  {}  /  {}  /  {} pt",
                    sheet_width::XS,
                    sheet_width::S,
                    sheet_width::M,
                    sheet_width::L
                ),
            ),
            ("Page content", format!("{PAGE_WIDTH} pt maximum")),
        ];
        let density = [
            ("Compact tabs", sidebar::MINIMALISM_ROW_HEIGHT),
            ("Standard tabs", sidebar::ROW_HEIGHT),
            ("Menu rows", panel::ROW_HEIGHT),
        ];
        stack()
            .gap(px(space::XXXL))
            .debug_selector(|| "gallery-layout".into())
            .child(titled(
                p,
                "Responsive layout",
                "Switch the available width",
                preview,
            ))
            .child(group(
                p,
                "Container widths",
                "Smallest to largest",
                stack()
                    .gap(px(space::L))
                    .children(sizes.map(|(name, value)| {
                        row().justify_between().child(name).child(metric(p, value))
                    })),
            ))
            .child(group(
                p,
                "Row density",
                "Align icons and labels on the vertical center",
                row().items_start().children(density.map(|(name, height)| {
                    stack()
                        .flex_1()
                        .min_w(px(190.))
                        .child(metric(p, format!("{height} pt")))
                        .child(
                            row()
                                .h(px(height))
                                .rounded(px(radius::control()))
                                .px(px(space::L))
                                .bg(p.control)
                                .child(icon(Icon::Globe, panel::ICON_SIZE, p.icon))
                                .child(name),
                        )
                })),
            ))
    }
}
