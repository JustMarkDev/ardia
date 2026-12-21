use ardia_theme::layout::sidebar;

use super::{SQUEEZED_CELL_MIN, SWITCHER_ICON_CELL_MIN, on_pixel_grid, switcher_cell};

pub fn switcher_icons(
    icons: Vec<Option<String>>,
    active: Option<usize>,
    room: f32,
    pixel: f32,
) -> Vec<Option<String>> {
    let fits = |marks: &[Option<String>]| -> bool {
        marks
            .iter()
            .map(|i| on_pixel_grid(squeezed_cell(i.is_some()), pixel))
            .sum::<f32>()
            <= room
    };
    if fits(&icons) {
        return icons;
    }
    let only_active: Vec<Option<String>> = icons
        .into_iter()
        .enumerate()
        .map(|(index, icon)| if Some(index) == active { icon } else { None })
        .collect();
    if fits(&only_active) {
        only_active
    } else {
        only_active.iter().map(|_| None).collect()
    }
}

fn squeezed_cell(icon: bool) -> f32 {
    if icon {
        SWITCHER_ICON_CELL_MIN
    } else {
        sidebar::SWITCHER_ITEM
    }
}

pub fn fitted_cells(icons: &[Option<String>], room: f32, pixel: f32) -> Option<Vec<f32>> {
    let natural: Vec<f32> = icons
        .iter()
        .map(|i| on_pixel_grid(switcher_cell(i.is_some()), pixel))
        .collect();
    if natural.iter().sum::<f32>() <= room {
        return Some(natural);
    }
    let icon_count = icons.iter().filter(|i| i.is_some()).count();
    if icon_count > 0 {
        let dots: f32 = natural
            .iter()
            .zip(icons)
            .filter(|(_, i)| i.is_none())
            .map(|(width, _)| width)
            .sum();
        let icon_cell = (((room - dots) / icon_count as f32 / pixel).floor() * pixel)
            .max(on_pixel_grid(SWITCHER_ICON_CELL_MIN, pixel));
        return Some(
            natural
                .iter()
                .zip(icons)
                .map(|(width, i)| if i.is_some() { icon_cell } else { *width })
                .collect(),
        );
    }
    let share = room.max(0.0) / icons.len() as f32;
    let cell = (share / pixel).floor() * pixel;
    (cell >= SQUEEZED_CELL_MIN).then(|| vec![cell; icons.len()])
}
