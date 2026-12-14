#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Columns {
    Fixed(usize),
    Adaptive {
        min_width: f32,
        width: f32,
        gap: f32,
    },
}

impl Columns {
    pub fn count(self) -> usize {
        match self {
            Columns::Fixed(n) => n.max(1),
            Columns::Adaptive {
                min_width,
                width,
                gap,
            } => {
                if min_width <= 0.0 {
                    return 1;
                }
                (((width + gap) / (min_width + gap)).floor() as usize).max(1)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    List {
        gap: f32,
    },
    Grid {
        columns: Columns,
        row_height: f32,
        column_gap: f32,
        row_gap: f32,
    },
}

impl Shape {
    pub(super) fn gap(self) -> f32 {
        match self {
            Shape::List { gap } => gap,
            Shape::Grid { row_gap, .. } => row_gap,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Nearest,
    Top,
    Center,
}
