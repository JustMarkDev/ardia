use gpui::Styled;

use crate::scale::px;

pub const TILE_STATUS_SPEAKER: f32 = 9.5;
pub const TILE_STATUS_PIP: f32 = 8.0;
pub const TILE_STATUS_BOX: (f32, f32) = (14.0, 12.0);
pub const TILE_STATUS_INSET: (f32, f32) = (5.0, 4.0);
pub const TILE_STATUS_RADIUS: f32 = ardia_theme::tokens::radius::BADGE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileCorner {
    TopLeft,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileStatusCorners {
    pub speaker: TileCorner,
    pub pip: TileCorner,
}

pub const fn tile_status_corners(under_folder_badge: bool) -> TileStatusCorners {
    if under_folder_badge {
        TileStatusCorners {
            speaker: TileCorner::BottomLeft,
            pip: TileCorner::TopLeft,
        }
    } else {
        TileStatusCorners {
            speaker: TileCorner::BottomRight,
            pip: TileCorner::BottomLeft,
        }
    }
}

pub fn at_tile_corner<E: Styled>(element: E, corner: TileCorner) -> E {
    let (inset_x, inset_y) = TILE_STATUS_INSET;
    match corner {
        TileCorner::TopLeft => element.top(px(inset_y)).left(px(inset_x)),
        TileCorner::BottomLeft => element.bottom(px(inset_y)).left(px(inset_x)),
        TileCorner::BottomRight => element.bottom(px(inset_y)).right(px(inset_x)),
    }
}
