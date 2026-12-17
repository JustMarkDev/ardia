use super::*;
use crate::primitives::controls::{
    ActionTile, ActionTileSize, Badge, BadgeShape, BadgeSize, BadgeTone, ButtonKind, CloseButton,
    IconButton, KEY_CAP_HEIGHT, KeyCap, Notice, NoticeTone, PUSH_HEIGHT, PillButton, PushButton,
    STEPPER_HEIGHT, STEPPER_WIDTH, StepperButton, floating_plate,
};
use crate::primitives::shapes::{Avatar, Divider, HoverSlot, IconTile, IconTileSize, avatar};
use ardia_theme::tokens::{icon_button, pill_height};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ButtonState {
    Enabled,
    Disabled,
    Loading,
}

fn push_examples(state: ButtonState, p: &Palette, cx: &Context<Gallery>) -> Div {
    let kinds = [
        ("Secondary", "Cancel", ButtonKind::Plain),
        ("Primary", "Save", ButtonKind::Primary),
        ("Destructive", "Remove", ButtonKind::Destructive),
        ("Link", "View details", ButtonKind::Link),
        ("Destructive link", "Delete", ButtonKind::DestructiveLink),
        ("Quiet link", "Show site details", ButtonKind::QuietLink),
    ];
    let controls = row()
        .justify_around()
        .children(kinds.map(|(name, label, kind)| {
            sample(
                name,
                PushButton::new(name, label, p)
                    .kind(kind)
                    .disabled(state == ButtonState::Disabled)
                    .loading(state == ButtonState::Loading)
                    .on_click(Gallery::activate(cx, label)),
                p,
            )
        }));
    group(
        p,
        "Buttons",
        format!("{PUSH_HEIGHT} pt  ·  Medium radius across settings, dialogs and alerts"),
        controls,
    )
}

fn compact_examples(state: ButtonState, p: &Palette, cx: &Context<Gallery>) -> Div {
    use crate::primitives::controls::{action_chip, compact_action, inline_action, media_action};
    let height = icon_button::M.box_size;
    let compact = compact_action(
        "gallery-compact-replace",
        "Replace",
        "Replace",
        ardia_theme::tokens::space::M,
        state == ButtonState::Enabled,
        p,
        Gallery::activate(cx, "Replace"),
    );
    let link = inline_action(
        "gallery-inline-watch",
        "Watch",
        p.accent,
        Gallery::activate(cx, "Watch"),
    )
    .child("Watch");
    let join = action_chip(
        "gallery-join",
        "Join",
        height,
        ardia_theme::tokens::capsule(height),
        true,
        p,
        Gallery::activate(cx, "Join"),
    )
    .child("Join");
    let stop = div()
        .rounded_full()
        .p(px(space::XS))
        .bg(crate::primitives::theme_bridge::hsla(
            ardia_theme::tokens::media::HUD,
        ))
        .child(
            media_action(
                "gallery-stop",
                "Stop",
                height,
                Gallery::activate(cx, "Stop"),
            )
            .child("Stop"),
        );
    group(
        p,
        "Inline actions",
        "Find, cards and recording controls",
        row()
            .justify_around()
            .child(sample("Compact", compact, p))
            .child(sample("Link", link, p))
            .child(sample("Action chip", join, p))
            .child(sample("Media", stop, p)),
    )
}

fn pill_examples(state: ButtonState, p: &Palette, cx: &Context<Gallery>) -> Div {
    let controls = row()
        .justify_around()
        .child(sample(
            "Compact chip",
            PillButton::new("Later", "Later", p)
                .chip()
                .disabled(state == ButtonState::Disabled)
                .loading(state == ButtonState::Loading)
                .on_click(Gallery::activate(cx, "Later")),
            p,
        ))
        .child(sample(
            "Primary chip",
            PillButton::new("Done", "Done", p)
                .chip()
                .primary(true)
                .disabled(state == ButtonState::Disabled)
                .loading(state == ButtonState::Loading)
                .on_click(Gallery::activate(cx, "Done")),
            p,
        ))
        .child(sample(
            "Leading icon",
            PushButton::new("Add", "Add", p)
                .icon(Icon::Plus)
                .disabled(state == ButtonState::Disabled)
                .loading(state == ButtonState::Loading)
                .on_click(Gallery::activate(cx, "Add")),
            p,
        ));
    group(
        p,
        "Compact pills and icon labels",
        format!(
            "Chips  {} pt (Full)    Buttons  {PUSH_HEIGHT} pt (Medium)",
            pill_height::CHIP
        ),
        controls,
    )
}

fn bar_examples(state: ButtonState, look: &Look, cx: &Context<Gallery>) -> Div {
    let p = &look.p;
    let disabled = state == ButtonState::Disabled;
    let loading = state == ButtonState::Loading;
    let controls = row()
        .justify_around()
        .child(sample(
            "Leading icon",
            PillButton::bar("gallery-bar-open", "Open a tab or file", look)
                .leading(Icon::ArrowUpRight)
                .disabled(disabled)
                .loading(loading)
                .on_click(Gallery::activate(cx, "Open a tab or file")),
            p,
        ))
        .child(sample(
            "Icon only",
            IconButton::new("gallery-bar-dictate", Icon::Mic, p)
                .bar(look)
                .tooltip("Dictate", p)
                .disabled(disabled)
                .loading(loading)
                .on_click(Gallery::activate(cx, "Dictate")),
            p,
        ))
        .child(sample(
            "Primary",
            PillButton::bar("gallery-bar-go", "Go", look)
                .primary(true)
                .trailing(Icon::Return)
                .disabled(disabled)
                .loading(loading)
                .on_click(Gallery::activate(cx, "Go")),
            p,
        ));
    group(
        p,
        "Command bar controls",
        format!(
            "{} pt  ·  Full pill  ·  Surface glass or outline",
            pill_height::BAR
        ),
        controls,
    )
}

fn icon_sizes(state: ButtonState, p: &Palette, cx: &Context<Gallery>) -> Div {
    let sizes = [
        ("XS", icon_button::XS),
        ("S", icon_button::S),
        ("M", icon_button::M),
        ("L", icon_button::L),
        ("Toolbar", icon_button::TOOLBAR),
    ];
    let controls = row().justify_around().children(sizes.map(|(name, size)| {
        stack()
            .items_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(icon_button::TOOLBAR.box_size))
                    .child(
                        IconButton::new(name, Icon::Gear, p)
                            .disabled(state == ButtonState::Disabled)
                            .loading(state == ButtonState::Loading)
                            .size(size)
                            .tooltip(format!("Preferences · {name}"), p)
                            .on_click(Gallery::activate(cx, name)),
                    ),
            )
            .child(caption(
                p,
                format!("{name}  ·  {} / {}", size.box_size, size.glyph),
            ))
    }));
    group(p, "Icon sizes", "Target / glyph in points", controls)
}

fn icon_states(state: ButtonState, p: &Palette, cx: &Context<Gallery>) -> Div {
    let button = |label: &'static str, glyph| {
        IconButton::new(label, glyph, p)
            .disabled(state == ButtonState::Disabled)
            .loading(state == ButtonState::Loading)
            .tooltip(label, p)
            .on_click(Gallery::activate(cx, label))
    };
    let toolbar = |label, glyph| button(label, glyph).size(icon_button::TOOLBAR);
    let controls = row().justify_around().children([
        sample("Default", button("History", Icon::History), p),
        sample("Toolbar", toolbar("Bookmark", Icon::Bookmark), p),
        sample(
            "Toggled",
            toolbar("Pinned", Icon::PinFill).toggled(Some(p.toolbar_pressed)),
            p,
        ),
        sample(
            "Capsule",
            toolbar("Play", Icon::Play)
                .capsule()
                .toggled(Some(p.toolbar_pressed)),
            p,
        ),
    ]);
    group(p, "Icon states", "Hover for tooltips", controls)
}

fn close_example(p: &Palette, cx: &Context<Gallery>) -> Div {
    button_group(
        p,
        "Close button",
        "Dismiss a panel, or float over a page on a round plate",
        row()
            .justify_around()
            .child(sample(
                "Plain",
                CloseButton::new("gallery-close", p)
                    .tooltip("Dismiss panel")
                    .on_click(Gallery::activate(cx, "Dismiss panel")),
                p,
            ))
            .child(sample(
                "Floating plate",
                floating_plate(icon_button::M.box_size, p).child(
                    CloseButton::new("gallery-close-plate", p)
                        .tooltip("Dismiss card")
                        .on_click(Gallery::activate(cx, "Dismiss card")),
                ),
                p,
            )),
    )
}

fn badge_examples(p: &Palette) -> Div {
    let styles = [
        ("Neutral", BadgeTone::Neutral),
        ("Accent", BadgeTone::Accent),
        ("Chip", BadgeTone::Chip),
    ];
    let controls = row().justify_around().children(styles.map(|(name, tone)| {
        sample(
            name,
            row()
                .gap(px(space::S))
                .child(Badge::new("3", p).tone(tone).small())
                .child(Badge::new("12", p).tone(tone)),
            p,
        )
    }));
    let custom = BadgeTone::Custom {
        fill: p.success.opacity(ardia_theme::tokens::opacity::TINT_WASH),
        ink: p.text,
    };
    let tags = row()
        .justify_around()
        .child(sample(
            "Scrim tag",
            Badge::new("0:42", p)
                .tone(BadgeTone::Scrim)
                .size(BadgeSize::Xs)
                .tag(),
            p,
        ))
        .child(sample(
            "Custom ringed tag",
            Badge::new("bug", p)
                .tone(custom)
                .size(BadgeSize::Xs)
                .tag()
                .ring(p.success.opacity(ardia_theme::tokens::opacity::RING)),
            p,
        ))
        .child(sample(
            "Capsule",
            Badge::new("New", p).tone(BadgeTone::Accent).capsule(),
            p,
        ))
        .child(sample(
            "Large with icon",
            Badge::new("Incognito", p)
                .tone(BadgeTone::Chip)
                .size(BadgeSize::L)
                .icon(Icon::Incognito),
            p,
        ));
    group(
        p,
        "Badges",
        format!(
            "Extra small {} pt  ·  Small {} pt  ·  Medium {} pt  ·  Large {} pt  ·  {:?} and {:?} corners",
            BadgeSize::Xs.metrics().0,
            BadgeSize::S.metrics().0,
            BadgeSize::M.metrics().0,
            BadgeSize::L.metrics().0,
            BadgeShape::Capsule,
            BadgeShape::Tag
        ),
        stack().gap(px(space::L)).child(controls).child(tags),
    )
}

fn action_tile_examples(p: &Palette) -> Div {
    let tile = |id: &'static str, label: &'static str, glyph: Icon| {
        ActionTile::new(id, label, p)
            .icon(glyph)
            .on_click(|_, _, _| {})
    };
    let slot = |tile: ActionTile| {
        div()
            .w(px(space::HUGE * 2.0))
            .child(tile)
            .into_any_element()
    };
    let compact = ActionTileSize::Compact;
    let samples: [(&'static str, gpui::AnyElement); 6] = [
        (
            "Action",
            slot(tile("tile-action", "Copy link", Icon::Copy).outlined()),
        ),
        (
            "Selected",
            slot(
                tile("tile-selected", "Bookmark", Icon::BookmarkFill)
                    .outlined()
                    .selected(true),
            ),
        ),
        (
            "Compact",
            slot(tile("tile-compact", "Extension", Icon::Globe).size(compact)),
        ),
        (
            "Inline",
            tile("tile-inline", "Secure", Icon::Lock)
                .inline()
                .size(compact)
                .into_any_element(),
        ),
        (
            "Open",
            tile("tile-open", "Secure", Icon::Lock)
                .inline()
                .size(compact)
                .open(true)
                .into_any_element(),
        ),
        (
            "Stacked",
            slot(tile("tile-stacked", "Pin", Icon::Pin).stacked()),
        ),
    ];
    let tiles = row()
        .justify_around()
        .children(samples.map(|(name, tile)| sample(name, tile, p)));
    group(
        p,
        "Action tiles",
        format!(
            "Action {} pt  ·  Compact {} pt  ·  Stacked {} pt",
            ActionTileSize::Action.height(),
            ActionTileSize::Compact.height(),
            ActionTileSize::Stacked.height()
        ),
        tiles,
    )
}

fn notice_examples(p: &Palette) -> Div {
    let notices = stack().gap(px(space::M)).children([
        Notice::new(
            "gallery-notice-info",
            NoticeTone::Info,
            "Safari has no data to import yet: open it once, or pick another browser.",
            p,
        ),
        Notice::new(
            "gallery-notice-warning",
            NoticeTone::Warning,
            "Save a copy of your Recovery Kit to another device.",
            p,
        ),
        Notice::new(
            "gallery-notice-error",
            NoticeTone::Error,
            "Sync stopped: sign in again to keep this device up to date.",
            p,
        ),
    ]);
    group(p, "Notices", "Info  ·  Warning  ·  Error", notices)
}

fn key_examples(p: &Palette) -> Div {
    let controls = row().justify_around().children([
        sample("Assigned", KeyCap::new("⌘T", p), p),
        sample("Hovered", KeyCap::new("⇧⌘A", p).hovered(true), p),
        sample("Named key", KeyCap::new("⌥Space", p), p),
        sample("Editing", KeyCap::new("Type Shortcut", p).editing(true), p),
        sample("Empty", KeyCap::new("—", p).empty(true), p),
    ]);
    group(p, "Keycaps", format!("{KEY_CAP_HEIGHT} pt high"), controls)
}

impl Gallery {
    pub(super) fn action_status(&self, p: &Palette) -> Div {
        match self.last {
            Some(name) => row()
                .debug_selector(|| "gallery-activated".into())
                .child(icon(Icon::Check, type_size::small(), p.success))
                .child(caption(p, format!("{name} · Preview only"))),
            None => caption(p, "Actions only affect these examples."),
        }
    }

    pub(super) fn stepper_examples(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let controls = row()
            .justify_around()
            .child(sample(
                "Live",
                row()
                    .child(
                        StepperButton::new("decrease", Icon::Minus, "Decrease", p)
                            .disabled(self.step == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.step -= 1;
                                cx.notify();
                            })),
                    )
                    .child(self.step.to_string())
                    .child(
                        StepperButton::new("increase", Icon::Plus, "Increase", p)
                            .disabled(self.step == 10)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.step += 1;
                                cx.notify();
                            })),
                    ),
                p,
            ))
            .child(sample(
                "Disabled",
                row()
                    .child(
                        StepperButton::new("decrease-off", Icon::Minus, "Decrease unavailable", p)
                            .disabled(true),
                    )
                    .child(
                        StepperButton::new("increase-off", Icon::Plus, "Increase unavailable", p)
                            .disabled(true),
                    ),
                p,
            ));
        button_group(
            p,
            "Stepper",
            format!("{STEPPER_WIDTH} × {STEPPER_HEIGHT} pt"),
            controls,
        )
    }

    fn button_states(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let states = Segmented::new("gallery-button-state", self.button_state as usize, p)
            .option("Enabled", None)
            .option("Disabled", None)
            .option("Loading", None)
            .on_select(cx.processor(|this, index, _, cx| {
                this.button_state = match index {
                    1 => ButtonState::Disabled,
                    2 => ButtonState::Loading,
                    _ => ButtonState::Enabled,
                };
                this.last = None;
                cx.notify();
            }));
        row()
            .justify_between()
            .child(states)
            .child(self.action_status(p))
    }

    pub(super) fn buttons(&self, look: &Look, cx: &Context<Self>) -> Div {
        let p = &look.p;
        stack()
            .debug_selector(|| "gallery-buttons".into())
            .gap(px(space::XXL))
            .child(self.button_states(p, cx))
            .child(push_examples(self.button_state, p, cx))
            .child(super::links::caption_link_examples(p, cx))
            .child(super::links::quiet_and_tinted_examples(look, cx))
            .child(pill_examples(self.button_state, p, cx))
            .child(bar_examples(self.button_state, look, cx))
            .child(compact_examples(self.button_state, p, cx))
            .child(action_tile_examples(p))
            .child(super::artwork::examples(p))
    }

    pub(super) fn icons(&self, p: &Palette, cx: &Context<Self>) -> Div {
        stack()
            .debug_selector(|| "gallery-icons".into())
            .gap(px(space::XXL))
            .child(self.button_states(p, cx))
            .child(icon_sizes(self.button_state, p, cx))
            .child(icon_states(self.button_state, p, cx))
            .child(row().child(close_example(p, cx)))
            .child(group(
                p,
                "Icon tiles and hover slots",
                "Standard and large tiles  ·  Rest and hover",
                row()
                    .justify_around()
                    .children(
                        [IconTileSize::M, IconTileSize::L]
                            .map(|size| IconTile::new(Icon::Globe, p).size(size)),
                    )
                    .child(Divider::vertical(p).length(space::HUGE))
                    .child(Avatar::new("OD", p))
                    .child(
                        Avatar::new("W", p)
                            .side(IconTileSize::L.metrics().0)
                            .fill(p.accent)
                            .ink(p.on_accent)
                            .ring(avatar::STACK_RING, p.panel),
                    )
                    .child(Divider::vertical(p).length(space::HUGE))
                    .child(
                        HoverSlot::new(true)
                            .width(space::HUGE * 2.0)
                            .align_start()
                            .rest(caption(p, "Tab"))
                            .hover(caption(p, "Close tab")),
                    )
                    .children([false, true].map(|hovered| {
                        HoverSlot::new(hovered)
                            .width(space::XXXL)
                            .rest(icon(Icon::Tabs, type_size::body(), p.icon))
                            .hover(icon(Icon::XMark, type_size::body(), p.icon))
                    })),
            ))
            .child(self.action_status(p))
    }

    pub(super) fn badges(&self, p: &Palette) -> Div {
        stack()
            .debug_selector(|| "gallery-badges".into())
            .gap(px(space::XXL))
            .child(badge_examples(p))
            .child(notice_examples(p))
            .child(key_examples(p))
    }
}
