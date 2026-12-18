#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub symbol: String,
    pub enabled: bool,
    pub muted: bool,
}

impl Row {
    pub fn new(id: &str, title: &str, detail: &str, symbol: &str) -> Self {
        Row {
            id: id.to_owned(),
            title: title.to_owned(),
            detail: detail.to_owned(),
            symbol: symbol.to_owned(),
            enabled: true,
            muted: false,
        }
    }
}

pub const ROW_HEIGHT: f64 = 36.0;
pub const NOTICE_HEIGHT: f64 = 62.0;
pub const INSET: f64 = 5.0;
pub const GAP: f64 = 2.0;
pub const MAX_ROWS: usize = 6;
pub const MIN_WIDTH: f64 = 240.0;
pub const MAX_WIDTH: f64 = 420.0;

pub fn row_height(row: &Row) -> f64 {
    if row.enabled {
        ROW_HEIGHT
    } else {
        NOTICE_HEIGHT
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn panel_frame(rows: &[Row], field: Frame, screen: Frame) -> Frame {
    let width = MAX_WIDTH.min(MIN_WIDTH.max(field.width));
    let visible: f64 = rows.iter().take(MAX_ROWS).map(row_height).sum();
    let height = visible + INSET * 2.0;
    let mut y = field.y - GAP - height;
    if y < screen.y && field.y + field.height + GAP + height <= screen.y + screen.height {
        y = field.y + field.height + GAP;
    }
    let x = field.x.min(screen.x + screen.width - width).max(screen.x);
    Frame {
        x,
        y,
        width,
        height,
    }
}

pub fn next_selection(rows: &[Row], selected: Option<usize>, step: i32) -> Option<usize> {
    let choices: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].enabled).collect();
    if choices.is_empty() {
        return None;
    }
    let count = choices.len() as i32;
    let position = selected.and_then(|s| choices.iter().position(|c| *c == s));
    let next = match position {
        Some(at) => ((at as i32 + step) % count + count) % count,
        None if step > 0 => 0,
        None => count - 1,
    };
    Some(choices[next as usize])
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{Handlers, close, is_shown, move_selection, selected_row, show};

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| Row::new(&i.to_string(), "t", "", "key.fill"))
            .collect()
    }

    #[test]
    fn panels_sit_under_the_field_and_flip_when_the_screen_ends() {
        let screen = Frame {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 800.0,
        };
        let field = Frame {
            x: 100.0,
            y: 400.0,
            width: 100.0,
            height: 20.0,
        };
        let below = panel_frame(&rows(2), field, screen);
        assert_eq!(below.width, MIN_WIDTH);
        assert_eq!(below.height, 2.0 * ROW_HEIGHT + 2.0 * INSET);
        assert_eq!(below.y, 400.0 - GAP - below.height);
        let low = Frame { y: 30.0, ..field };
        let above = panel_frame(&rows(8), low, screen);
        assert_eq!(above.height, 6.0 * ROW_HEIGHT + 2.0 * INSET);
        assert_eq!(above.y, 30.0 + 20.0 + GAP);
        let right = Frame { x: 900.0, ..field };
        assert_eq!(panel_frame(&rows(1), right, screen).x, 1000.0 - MIN_WIDTH);
    }

    #[test]
    fn selection_wraps_over_enabled_rows() {
        let mut list = rows(3);
        list[1].enabled = false;
        assert_eq!(next_selection(&list, None, 1), Some(0));
        assert_eq!(next_selection(&list, None, -1), Some(2));
        assert_eq!(next_selection(&list, Some(0), 1), Some(2));
        assert_eq!(next_selection(&list, Some(2), 1), Some(0));
        assert_eq!(next_selection(&[], None, 1), None);
    }
}
