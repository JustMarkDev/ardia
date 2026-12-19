pub use crate::primitives::controls::TileInk;
use crate::sidebar::row_look;

pub fn tile_ink_of(
    p: &crate::look::Palette,
    tokens: &row_look::SidebarTokens,
    quiet: bool,
) -> TileInk {
    if quiet {
        TileInk {
            rest: tokens.quiet_tile,
            hover: tokens.quiet_wash,
            pressed: tokens.quiet_pressed,
            stroke: None,
        }
    } else {
        TileInk {
            rest: p.pinned_resting,
            hover: p.tab_hover,
            pressed: p.tab_pressed,
            stroke: Some(p.pinned_resting_stroke),
        }
    }
}
