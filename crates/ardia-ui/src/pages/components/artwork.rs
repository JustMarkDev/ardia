use super::*;
use crate::primitives::controls::{
    ActionTile, ArtworkButton, ArtworkTile, CARD_LIFT, HoverCardLayout,
};

const DISC: f32 = 32.0;
const ART: f32 = 24.0;
const TILE: f32 = 56.0;
const CARD: (f32, f32) = (240.0, 64.0);

pub(super) fn examples(p: &Palette) -> Div {
    let glyph = |size: f32| icon(Icon::Globe, size, p.icon);
    let disc = ArtworkButton::disc("gallery-artwork-disc", "Switch to Radio", DISC, p)
        .tooltip("Radio")
        .child(
            ArtworkTile::new("gallery-artwork-disc-art", ART, ART / 2.0, p)
                .pressed_with_button()
                .fallback(glyph(type_size::small())),
        )
        .on_click(|_, _, _| {});
    let tile = ArtworkButton::tile(
        "gallery-artwork-tile",
        "Back to Tab",
        TILE,
        radius::control(),
        p,
    )
    .tooltip("Back to Tab")
    .child(
        ArtworkTile::new("gallery-artwork-tile-face", TILE, radius::control(), p)
            .fallback(glyph(type_size::title()))
            .dim_fallback(),
    )
    .reveal(icon(Icon::ArrowUpRight, type_size::body(), p.text))
    .on_click(|_, _, _| {});
    let card = ActionTile::card(
        "gallery-artwork-card",
        "Check in",
        HoverCardLayout::Row,
        CARD,
        p,
    )
    .lift(CARD_LIFT)
    .on_click(|_, _, _| {})
    .child(glyph(type_size::title()))
    .child(caption(p, "Lifts on hover, settles on press"));
    group(
        p,
        "Artwork",
        format!("Disc {DISC} pt  ·  Tile {TILE} pt  ·  Lifting card"),
        row()
            .justify_around()
            .child(sample("Disc", disc, p))
            .child(sample("Tile", tile, p))
            .child(sample("Card", card, p)),
    )
}
