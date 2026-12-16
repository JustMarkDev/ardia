use super::*;
use crate::onboarding::parts::{self, Click, Ink, Segment};
use crate::primitives::controls::flow_buttons;

#[derive(Default)]
pub(super) struct Choices {
    mode: usize,
    layout: usize,
    side: usize,
    checks: [bool; 2],
    tile: usize,
    selected: [bool; 3],
}

impl Gallery {
    pub(super) fn onboarding(&self, look: &Look, cx: &Context<Self>) -> Div {
        let ink = &Ink::of(look);
        let p = &look.p;
        let press = |name| -> Click { Box::new(Self::activate(cx, name)) };
        let actions = row()
            .justify_around()
            .child(flow_buttons::back_button(
                "gallery-back",
                &ink.actions,
                Some(press("Back")),
            ))
            .child(flow_buttons::secondary_button(
                "gallery-skip",
                "Skip",
                false,
                &ink.actions,
                press("Skip"),
            ))
            .child(flow_buttons::secondary_button(
                "gallery-later",
                "Later",
                true,
                &ink.actions,
                press("Later"),
            ))
            .child(flow_buttons::primary_button(
                "gallery-start",
                "Get started",
                false,
                false,
                &ink.actions,
                press("Get started"),
            ))
            .child(flow_buttons::primary_button(
                "gallery-next",
                "Continue",
                true,
                false,
                &ink.actions,
                press("Continue"),
            ))
            .child(flow_buttons::primary_button(
                "gallery-disabled",
                "Continue",
                true,
                true,
                &ink.actions,
                press("Continue"),
            ))
            .child(flow_buttons::back_button(
                "gallery-back-disabled",
                &ink.actions,
                None,
            ));
        let mode = parts::SegmentSize::Regular.track(ink).flex().children(
            ["Quick setup", "Custom setup"]
                .into_iter()
                .enumerate()
                .map(|(i, label)| {
                    let selected = self.onboarding.mode == i;
                    parts::SegmentSize::Regular
                        .indicator(ink, selected)
                        .flex()
                        .flex_1()
                        .child(
                            flow_buttons::radio_segment(
                                label,
                                label,
                                selected,
                                ink.title,
                                ink.subtitle,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.onboarding.mode = i;
                                    cx.notify();
                                },
                            )),
                        )
                }),
        );
        let links = row()
            .child(
                flow_buttons::text_action("gallery-cancel", "Cancel", ink.subtitle)
                    .on_click(press("Cancel")),
            )
            .child(
                flow_buttons::text_link(
                    "gallery-setup-code",
                    "Have a setup code?",
                    ink.subtitle,
                    ink.title,
                )
                .on_click(press("Setup code")),
            );
        let colors = row()
            .gap(px(space::XS))
            .children(ProfileColor::ALL.into_iter().map(|color| {
                crate::primitives::controls::large_profile_swatch(
                    format!("gallery-color-{}", color.key()),
                    color,
                    self.profile == color,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.profile = color;
                    cx.notify();
                }))
            }));
        let layout = row().children(
            ["Vertical tabs", "Horizontal tabs"]
                .into_iter()
                .enumerate()
                .map(|(i, title)| {
                    div().flex_1().child(parts::option_radio(
                        title,
                        title,
                        self.onboarding.layout == i,
                        ink,
                        Box::new(cx.listener(move |this, _, _, cx| {
                            this.onboarding.layout = i;
                            cx.notify();
                        })),
                    ))
                }),
        );
        let checks = row().children(
            ["Show sidebar", "Show favorites", "Managed setting"]
                .into_iter()
                .enumerate()
                .map(|(i, title)| {
                    div().flex_1().child(parts::option_check(
                        title,
                        (i == 0).then(|| parts::card_symbol("sidebar.left", ink)),
                        title,
                        self.onboarding.checks.get(i).copied().unwrap_or(true),
                        i == 2,
                        ink,
                        Box::new(cx.listener(move |this, _, _, cx| {
                            if let Some(check) = this.onboarding.checks.get_mut(i) {
                                *check ^= true;
                            }
                            cx.notify();
                        })),
                    ))
                }),
        );
        let choices = ["Left", "Right"]
            .into_iter()
            .enumerate()
            .map(|(i, title)| Segment {
                title: title.to_owned(),
                selected: self.onboarding.side == i,
                image: None,
                on_click: Box::new(cx.listener(move |this, _, _, cx| {
                    this.onboarding.side = i;
                    cx.notify();
                })),
            })
            .collect();
        let tiles = row()
            .justify_around()
            .children(
                [
                    ("System", Icon::Globe),
                    ("Tabs", Icon::Tabs),
                    ("Grid", Icon::Grid),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (title, glyph))| {
                    let content = icon(glyph, type_size::large(), ink.title).into_any_element();
                    sample(
                        title,
                        parts::select_tile(
                            title,
                            title,
                            parts::TILE_WIDTH,
                            space::HUGE * 2.,
                            self.onboarding.tile == i,
                            content,
                            ink,
                            Box::new(cx.listener(move |this, _, _, cx| {
                                this.onboarding.tile = i;
                                cx.notify();
                            })),
                        ),
                        p,
                    )
                }),
            )
            .children(
                [
                    ("Bookmarks", Icon::Bookmark),
                    ("History", Icon::History),
                    ("Settings", Icon::Gear),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (title, glyph))| {
                    let content = icon(glyph, type_size::large(), ink.title).into_any_element();
                    sample(
                        title,
                        parts::check_tile(
                            title,
                            title,
                            parts::TILE_WIDTH,
                            space::HUGE * 2.,
                            self.onboarding.selected[i],
                            content,
                            ink,
                            Box::new(cx.listener(move |this, _, _, cx| {
                                this.onboarding.selected[i] ^= true;
                                cx.notify();
                            })),
                        ),
                        p,
                    )
                }),
            );
        stack()
            .gap(px(space::XXL))
            .debug_selector(|| "gallery-onboarding".into())
            .child(self.action_status(p))
            .child(group(
                p,
                "Onboarding actions",
                format!(
                    "{} pt  ·  Flow buttons stay solid in both material modes",
                    flow_buttons::BUTTON_HEIGHT
                ),
                stack().child(actions).child(links),
            ))
            .child(group(
                p,
                "Setup preferences",
                "Setup mode and profile color",
                stack().child(mode).child(colors),
            ))
            .child(group(
                p,
                "Option cards",
                "Single and multiple selection",
                stack().child(layout).child(checks).child(parts::option_row(
                    "gallery-choice",
                    "Sidebar position",
                    choices,
                    ink,
                )),
            ))
            .child(group(
                p,
                "Selection tiles",
                "Choose one layout and any import items",
                tiles,
            ))
            .child(group(
                p,
                "Indicators",
                "Tags, radio and check rings",
                row()
                    .justify_around()
                    .child(parts::tag("Recommended", ink))
                    .children([false, true].map(|on| parts::radio_ring(on, ink)))
                    .children([false, true].map(|on| parts::check_ring(on, false, ink)))
                    .children([false, true].map(|on| parts::check_ring(on, true, ink))),
            ))
    }
}
