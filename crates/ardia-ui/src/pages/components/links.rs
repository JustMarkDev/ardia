use super::*;
use crate::primitives::controls::{ButtonKind, LinkSize, PUSH_HEIGHT, PushTint, QuietLinkSize};
use crate::primitives::glass_states::GlassStates;
use crate::primitives::tokens::icon_size;

pub(super) fn caption_link_examples(p: &Palette, cx: &Context<Gallery>) -> Div {
    let links = [
        ("Caption link", ButtonKind::Link, LinkSize::Caption),
        (
            "Quiet caption link",
            ButtonKind::QuietLink,
            LinkSize::Caption,
        ),
        ("Quiet small link", ButtonKind::QuietLink, LinkSize::Small),
    ];
    group(
        p,
        "Link sizes",
        "Small and caption links  ·  Accent and quiet ink",
        row()
            .justify_around()
            .children(links.map(|(name, kind, size)| {
                sample(
                    name,
                    PushButton::new(name, "Read the sync guide", p)
                        .kind(kind)
                        .link_size(size)
                        .on_click(Gallery::activate(cx, name)),
                    p,
                )
            })),
    )
}

pub(super) fn quiet_and_tinted_examples(look: &Look, cx: &Context<Gallery>) -> Div {
    let p = &look.p;
    let quiet = PushButton::quiet_link(
        "gallery-quiet-link",
        "Clear Tabs",
        QuietLinkSize::scaled(PUSH_HEIGHT, |points| points),
        p,
        Gallery::activate(cx, "gallery-quiet-link"),
    )
    .child(PushButton::quiet_link_glyph(
        "gallery-quiet-link",
        (icon_size::S, icon_size::S),
        p,
        |ink| icon(Icon::XMark, icon_size::XS, ink).into_any_element(),
    ))
    .child("Clear");
    let solid = PushTint::Solid {
        fill: p.tab_selected,
        ink: p.text_selected,
    };
    let glass = PushTint::Glass {
        states: GlassStates::TILE,
        ink: p.text,
    };
    let tinted = |id: &'static str, tint: PushTint| {
        PushButton::tinted(
            id,
            "Update",
            tint,
            radius::control(),
            look,
            Gallery::activate(cx, id),
        )
        .child(PushButton::tinted_label("Update to 1.4", |points| points))
    };
    group(
        p,
        "Quiet and tinted",
        "Quiet link: tertiary ink brightens on hover  ·  Tinted: solid fill or glass backing",
        row()
            .justify_around()
            .child(sample("Quiet link", quiet, p))
            .child(sample(
                "Tinted solid",
                tinted("gallery-tinted-solid", solid),
                p,
            ))
            .child(sample(
                "Tinted glass",
                tinted("gallery-tinted-glass", glass),
                p,
            )),
    )
}
