use super::*;

fn favicon_png(paint: impl Fn(f32, f32) -> [u8; 4]) -> Arc<gpui::RenderImage> {
    let side = 32;
    let pixels = image::RgbaImage::from_fn(side, side, |x, y| {
        image::Rgba(paint(x as f32 - 15.5, y as f32 - 15.5))
    });
    ardia_ui::primitives::favicon::favicon_from_rgba(pixels)
}

fn glyph_favicon([r, g, b]: [u8; 3]) -> Arc<gpui::RenderImage> {
    favicon_png(move |dx, dy| {
        let radius = (dx * dx + dy * dy).sqrt();
        if radius < 14.0 && (radius > 9.0 || dx.abs() < 3.0) {
            [r, g, b, 255]
        } else {
            [0, 0, 0, 0]
        }
    })
}

fn colourful_favicon() -> Arc<gpui::RenderImage> {
    favicon_png(|dx, dy| {
        if dx.abs() > 14.0 || dy.abs() > 11.0 {
            [0, 0, 0, 0]
        } else if dx > -5.0 && dx < 7.0 && dy.abs() < (7.0 - dx) * 0.6 {
            [255, 255, 255, 255]
        } else {
            [255, 0, 0, 255]
        }
    })
}

fn icon_pixels(image: &image::RgbaImage, scale: f32, at: gpui::Bounds<Pixels>) -> Vec<[u8; 4]> {
    let x0 = (f32::from(at.origin.x) * scale).round().max(0.0) as u32;
    let y0 = (f32::from(at.origin.y) * scale).round().max(0.0) as u32;
    let x1 = ((f32::from(at.origin.x + at.size.width) * scale).round() as u32).min(image.width());
    let y1 = ((f32::from(at.origin.y + at.size.height) * scale).round() as u32).min(image.height());
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| image.get_pixel(x, y).0))
        .collect()
}

fn icon_legibility(pixels: &[[u8; 4]]) -> f32 {
    let mut shown: Vec<f32> = pixels
        .iter()
        .map(|pixel| ardia_theme::RgbaColor::from(*pixel).luminance())
        .collect();
    if shown.is_empty() {
        return 0.0;
    }
    shown.sort_by(f32::total_cmp);
    let dim = shown[shown.len() / 10];
    let bright = shown[shown.len() * 9 / 10];
    (bright + 0.05) / (dim + 0.05)
}

fn icon_mean(pixels: &[[u8; 4]]) -> [f32; 3] {
    let n = pixels.len().max(1) as f32;
    let mut mean = [0.0; 3];
    for pixel in pixels {
        for (channel, value) in mean.iter_mut().zip(pixel) {
            *channel += f32::from(*value) / 255.0 / n;
        }
    }
    mean
}

#[derive(Debug)]
struct Measured {
    name: String,
    low_contrast: bool,
    loaded: bool,
    legibility: f32,
    mean: [f32; 3],
    samples: usize,
}

struct FaviconCase {
    title: &'static str,
    image: Arc<gpui::RenderImage>,
    loaded: bool,
    tile: bool,
    low_contrast: bool,
}

fn favicon_cases(selected_row: bool) -> Vec<FaviconCase> {
    let dark = || glyph_favicon([12, 12, 14]);
    let whatsapp = || glyph_favicon([7, 94, 84]);
    let case = |title, image, loaded, tile, low_contrast| FaviconCase {
        title,
        image,
        loaded,
        tile,
        low_contrast,
    };
    let mut cases = vec![
        case("Dark glyph", dark(), true, true, true),
        case("Dark glyph closed", dark(), false, true, true),
        case("Colourful app", colourful_favicon(), true, true, false),
        case("Dark glyph", dark(), true, false, true),
        case("Dark glyph unloaded", dark(), false, false, true),
        case("WhatsApp-like", whatsapp(), true, false, true),
        case("WhatsApp-like unloaded", whatsapp(), false, false, true),
        case("Colourful", colourful_favicon(), true, false, false),
        case(
            "Colourful unloaded",
            colourful_favicon(),
            false,
            false,
            false,
        ),
    ];
    if selected_row {
        cases.push(case("Selected dark glyph", dark(), true, false, true));
    }
    cases
}

fn favicon_contrast_window(
    look: &str,
    (width, height): (u32, u32),
    dress: impl Fn(&MockUiHost, &WindowId),
) -> Vec<Measured> {
    let strip = look.starts_with("strip");
    let cases = favicon_cases(!strip);
    let mut tabs: Vec<TabId> = Vec::new();
    let mut shot = Shot::open(|host, window| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "dark")
                .set("fadeUnloadedTabs", true)
                .set("closedTopAppTiles", false),
            from_sync: false,
        });
        dress(host, window);
        for (n, case) in cases.iter().enumerate() {
            let icon = format!("https://icons.example/{look}-{n}.png");
            host.set_favicon_image(&icon, Arc::clone(&case.image));
            let Some(tab) = host
                .store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(format!("https://contrast{n}.example/")),
                        ..NewTab::default()
                    },
                })
                .expect("a new tab")
                .tab
            else {
                continue;
            };
            host.dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    title: Some(case.title.into()),
                    favicon: Some(Some(icon)),
                    engine_tab_id: case.loaded.then(|| Some(format!("engine-{n}"))),
                    ..Default::default()
                },
            });
            if case.tile {
                host.dispatch(Action::SetPin {
                    tab: tab.clone(),
                    pin: Some(ardia_state::model::TabPin::TILE),
                });
            }
            tabs.push(tab);
        }
        let shown = if strip { tabs.first() } else { tabs.last() };
        if let Some(shown) = shown {
            host.dispatch(Action::ActivateTab { tab: shown.clone() });
        }
        host.dispatch(Action::SleepTabs {
            tabs: cases
                .iter()
                .zip(&tabs)
                .filter(|(case, _)| !case.loaded)
                .map(|(_, tab)| tab.clone())
                .collect(),
        });
    });
    shot.settle();
    shot.film_frame(&format!("favicon-contrast-{look}"), 0, width, height);
    let (image, scale) = shot.capture();
    cases
        .iter()
        .zip(&tabs)
        .map(|(case, tab)| {
            let selector = match (strip, case.tile) {
                (false, true) => format!("tile-icon:{}", tab.as_str()),
                (false, false) => format!("tab-icon:{}", tab.as_str()),
                (true, true) => format!("strip-pin-icon:{}", tab.as_str()),
                (true, false) => format!("strip-icon:{}", tab.as_str()),
            };
            let pixels = drawn(&mut shot, &selector)
                .map(|at| icon_pixels(&image, scale, at))
                .unwrap_or_default();
            let name = format!("{look}/{}", case.title);
            let legibility = icon_legibility(&pixels);
            eprintln!("favicon-contrast: {name} legibility {legibility:.2}");
            Measured {
                name,
                low_contrast: case.low_contrast,
                loaded: case.loaded,
                legibility,
                mean: icon_mean(&pixels),
                samples: pixels.len(),
            }
        })
        .collect()
}

pub(super) fn shoot_favicon_contrast_on_dark_and_tinted_sidebars() {
    let mut measured = Vec::new();
    measured.extend(favicon_contrast_window("dark", SIDEBAR_FRAME, |_, _| {}));
    measured.extend(favicon_contrast_window(
        "green",
        SIDEBAR_FRAME,
        |host, window| {
            let profile = host
                .store()
                .snapshot()
                .window(window.as_str())
                .map(|w| w.profile_id.clone())
                .expect("the window's profile");
            host.dispatch(Action::UpdateProfile {
                profile,
                patch: ardia_state::ProfilePatch {
                    color: Some(ardia_theme::ProfileColor::Green),
                    ..Default::default()
                },
            });
        },
    ));
    measured.extend(favicon_contrast_window(
        "gradient",
        SIDEBAR_FRAME,
        |host, _| {
            gradient_theme(host, "dark");
        },
    ));
    measured.extend(favicon_contrast_window(
        "light",
        SIDEBAR_FRAME,
        |host, _| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", "light"),
                from_sync: false,
            });
        },
    ));
    measured.extend(favicon_contrast_window(
        "strip-dark",
        STRIP_FRAME,
        |host, window| {
            host.dispatch(Action::SetTabLayout {
                window: Some(window.clone()),
                layout: TabLayout::Top,
            });
        },
    ));
    let unsampled: Vec<&str> = measured
        .iter()
        .filter(|shown| shown.samples == 0)
        .map(|shown| shown.name.as_str())
        .collect();
    assert!(
        unsampled.is_empty(),
        "favicons with no drawn icon to measure: {unsampled:?}"
    );
    let faint: Vec<&Measured> = measured
        .iter()
        .filter(|shown| shown.low_contrast && shown.legibility < LEGIBLE_FAVICON)
        .collect();
    assert!(
        faint.is_empty(),
        "favicons below {LEGIBLE_FAVICON}:1 on their sidebar: {faint:?}"
    );
    for pair in measured.windows(2) {
        let [loaded, unloaded] = pair else {
            continue;
        };
        if loaded.low_contrast || unloaded.low_contrast || !loaded.loaded || unloaded.loaded {
            continue;
        }
        let faded = loaded
            .mean
            .iter()
            .zip(unloaded.mean)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(
            faded > COLOURFUL_FADE,
            "{}: a colourful unloaded favicon still fades (moved {faded:.3})",
            unloaded.name
        );
    }
}

const COLOURFUL_FADE: f32 = 0.08;
const SIDEBAR_FRAME: (u32, u32) = (300, 560);
const STRIP_FRAME: (u32, u32) = (1280, 120);
const LEGIBLE_FAVICON: f32 = 2.0;
