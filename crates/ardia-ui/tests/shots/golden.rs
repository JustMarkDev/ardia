use super::*;
use image::RgbaImage;
use std::path::Path;

const COLOR_TOLERANCE: f32 = 0.04;
const PATCH: u32 = 8;
const PATCH_LIMIT: u32 = PATCH;
const SPREAD_LIMIT: f32 = 0.002;

#[derive(Clone, Copy, Debug)]
struct Look {
    dark: bool,
    scale: f32,
    wide: bool,
    glass: bool,
}

const fn look(dark: bool, scale: f32, wide: bool, glass: bool) -> Look {
    Look {
        dark,
        scale,
        wide,
        glass,
    }
}

const LOOKS: [Look; 5] = [
    look(false, 1., false, false),
    look(false, 2., true, true),
    look(true, 1., true, true),
    look(true, 2., false, true),
    look(true, 2., true, false),
];

impl Look {
    fn name(self, surface: &str) -> String {
        format!(
            "{surface}-{}-{}x-{}-{}",
            if self.dark { "dark" } else { "light" },
            self.scale,
            if self.wide { "wide" } else { "narrow" },
            if self.glass { "glass" } else { "classic" }
        )
    }

    fn settings(self) -> SettingsPatch {
        SettingsPatch::new()
            .set("appearance", if self.dark { "dark" } else { "light" })
            .set(
                "interfaceStyle",
                if self.glass { "glass" } else { "classic" },
            )
    }

    fn size(self) -> gpui::Size<Pixels> {
        if self.wide {
            gpui::size(gpui::px(1100.), gpui::px(620.))
        } else {
            gpui::size(gpui::px(720.), gpui::px(620.))
        }
    }
}

struct Surface {
    name: &'static str,
    open: fn(Look) -> Shot,
    crop: &'static str,
    height: f32,
}

const SURFACES: [Surface; 5] = [
    Surface {
        name: "sidebar",
        open: tabs,
        crop: "sidebar",
        height: 420.,
    },
    Surface {
        name: "toolbar",
        open: tabs,
        crop: "toolbar",
        height: 64.,
    },
    Surface {
        name: "command-bar",
        open: command_bar,
        crop: "",
        height: 480.,
    },
    Surface {
        name: "new-tab",
        open: new_tab,
        crop: "",
        height: 620.,
    },
    Surface {
        name: "settings",
        open: settings,
        crop: "",
        height: 480.,
    },
];

fn pin_the_fonts() {
    let mut problems = Vec::new();
    let look = ardia_theme::theme_look::parse_look(
        "goldens.json",
        serde_json::json!({"type": {"family": "IBM Plex Sans", "mono": "Lilex"}})
            .as_object()
            .expect("an object"),
        &mut problems,
    );
    assert!(problems.is_empty(), "{problems:?}");
    ardia_theme::theme_look::set_active_look(look);
}

pub(super) fn fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/gpui/gpui/resources/fonts");
    [
        "ibm-plex-sans/IBMPlexSans-Regular.ttf",
        "lilex/Lilex-Regular.ttf",
    ]
    .map(|path| {
        std::fs::read(folder.join(path))
            .expect("a bundled font")
            .into()
    })
    .into()
}

fn stand_still(shot: &mut Shot, look: Look) {
    let handle = shot.handle;
    shot.cx
        .set_window_composites_liquid_glass(handle, look.glass);
    shot.cx.set_window_composites_opacity_groups(
        handle,
        ardia_state::platform::Platform::current().is_mac(),
    );
    if look.glass {
        shot.cx
            .update_window(handle, |_, window, _| {
                window.set_background_appearance(gpui::WindowBackgroundAppearance::LiquidGlass);
            })
            .expect("the window is open");
    }
    shot.cx.simulate_window_resize(handle, look.size());
    shot.cx
        .simulate_window_scale_factor_change(handle, look.scale);
    for _ in 0..90 {
        shot.cx.advance_clock(FRAME);
        ardia_ui::sidebar::motion_clock::advance(FRAME);
        shot.redraw();
    }
}

fn tabs(look: Look) -> Shot {
    let mut shot = Shot::open_unsettled(|host, window| {
        titled_tabs(host, window, 5);
        host.dispatch(Action::UpdateSettings {
            patch: look.settings(),
            from_sync: false,
        });
    });
    stand_still(&mut shot, look);
    shot
}

fn command_bar(look: Look) -> Shot {
    use ardia_state::windows::{CommandBarPlacementState, CommandBarState};
    let mut shot = tabs(look);
    shot.host.dispatch(Action::SetCommandBar {
        window: shot.window.clone(),
        state: CommandBarState {
            open: true,
            initial_text: "Tab".into(),
            new_tab: None,
            placement: CommandBarPlacementState::Centred,
        },
    });
    stand_still(&mut shot, look);
    shot
}

fn new_tab(look: Look) -> Shot {
    let mut shot = Shot::open_unsettled(|host, window| {
        host.dispatch(Action::UpdateSettings {
            patch: look.settings(),
            from_sync: false,
        });
        host.store()
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab::default(),
            })
            .expect("a new tab");
    });
    stand_still(&mut shot, look);
    shot
}

fn settings(look: Look) -> Shot {
    let mut shot = Shot::settings_unsettled(Pane::Appearance, look.settings(), |_| {});
    stand_still(&mut shot, look);
    shot
}

fn picture(surface: &Surface, look: Look) -> RgbaImage {
    let mut shot = (surface.open)(look);
    let (image, scale) = shot.capture();
    assert_eq!(scale, look.scale, "the window draws at its display scale");
    let (left, top, width) = if surface.crop.is_empty() {
        (0., 0., f32::from(look.size().width))
    } else {
        let area = bounds_of(&mut shot, surface.crop);
        (
            f32::from(area.left()),
            f32::from(area.top()),
            f32::from(area.size.width),
        )
    };
    let device = |points: f32| (points * scale).round() as u32;
    image::imageops::crop_imm(
        &image,
        device(left),
        device(top),
        device(width),
        device(surface.height),
    )
    .to_image()
}

fn distance(a: [u8; 4], b: [u8; 4]) -> f32 {
    let on_grey = |pixel: [u8; 4]| {
        let alpha = f32::from(pixel[3]) / 255.;
        [0, 1, 2].map(|c| f32::from(pixel[c]) / 255. * alpha + 0.5 * (1. - alpha))
    };
    let (a, b) = (on_grey(a), on_grey(b));
    let [r, g, blue] = [0, 1, 2].map(|c| a[c] - b[c]);
    let y = 0.299 * r + 0.587 * g + 0.114 * blue;
    let i = 0.596 * r - 0.274 * g - 0.322 * blue;
    let q = 0.211 * r - 0.523 * g + 0.312 * blue;
    (0.5053 * y * y + 0.299 * i * i + 0.1957 * q * q).sqrt() / 0.7108
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Same,
    Resized,
    Changed { pixels: u32, worst_patch: u32 },
}

fn compare(before: &RgbaImage, after: &RgbaImage) -> (Verdict, RgbaImage) {
    if before.dimensions() != after.dimensions() {
        return (Verdict::Resized, after.clone());
    }
    let (width, height) = before.dimensions();
    let mut patches = vec![0u32; (width.div_ceil(PATCH) * height.div_ceil(PATCH)) as usize];
    let mut pixels = 0;
    let diff = RgbaImage::from_fn(width, height, |x, y| {
        let after = after.get_pixel(x, y).0;
        if distance(before.get_pixel(x, y).0, after) > COLOR_TOLERANCE {
            pixels += 1;
            patches[(y / PATCH * width.div_ceil(PATCH) + x / PATCH) as usize] += 1;
            return image::Rgba([255, 0, 80, 255]);
        }
        let grey =
            200 + ((u16::from(after[0]) + u16::from(after[1]) + u16::from(after[2])) / 15) as u8;
        image::Rgba([grey, grey, grey, 255])
    });
    let worst_patch = patches.into_iter().max().unwrap_or(0);
    let spread = pixels as f32 / (width * height) as f32;
    if worst_patch < PATCH_LIMIT && spread <= SPREAD_LIMIT {
        return (Verdict::Same, diff);
    }
    (
        Verdict::Changed {
            pixels,
            worst_patch,
        },
        diff,
    )
}

fn write(image: &RgbaImage, path: &Path) {
    use image::ImageEncoder as _;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut bytes,
        image::codecs::png::CompressionType::Best,
        image::codecs::png::FilterType::Adaptive,
    )
    .write_image(
        image,
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )
    .expect("a png");
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
    std::fs::write(path, bytes).expect("the png is written");
}

fn the_comparison_notices_what_a_person_would() {
    let plain = RgbaImage::from_pixel(160, 80, image::Rgba([240, 240, 240, 255]));
    let with = |edit: &dyn Fn(&mut RgbaImage)| {
        let mut image = plain.clone();
        edit(&mut image);
        compare(&plain, &image).0
    };
    assert_eq!(with(&|_| {}), Verdict::Same);
    assert_eq!(
        with(&|image| image.pixels_mut().for_each(|p| p.0[0] -= 3)),
        Verdict::Same,
        "a rounding step in every pixel isn't a change"
    );
    assert_eq!(
        with(&|image| (0..12).for_each(|n| image.put_pixel(
            n * 12,
            n * 6,
            image::Rgba([0, 0, 0, 255])
        ))),
        Verdict::Same,
        "a dozen scattered antialiasing pixels aren't a change"
    );
    assert_ne!(
        with(&|image| (0..16).for_each(|x| image.put_pixel(
            40 + x,
            40,
            image::Rgba([0, 0, 0, 255])
        ))),
        Verdict::Same,
        "a 16 px hairline is a change"
    );
    assert_ne!(
        with(&|image| image.pixels_mut().for_each(|p| p.0[2] -= 40)),
        Verdict::Same,
        "a tint is a change"
    );
    let taller = RgbaImage::new(160, 81);
    assert_eq!(compare(&plain, &taller).0, Verdict::Resized);
}

pub(super) fn run(mode: &str) {
    assert!(
        matches!(mode, "check" | "update"),
        "ARDIA_GOLDENS is check or update, got {mode:?}"
    );
    the_comparison_notices_what_a_person_would();
    pin_the_fonts();
    let references = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/shots/goldens")
        .join(std::env::consts::OS);
    let out = PathBuf::from(
        std::env::var_os("ARDIA_GOLDENS_OUT").expect("ARDIA_GOLDENS_OUT names a folder"),
    );
    let only = std::env::var("ARDIA_GOLDENS_ONLY").unwrap_or_default();
    let mut drawn = std::collections::BTreeSet::new();
    let mut problems = Vec::new();
    for surface in &SURFACES {
        for look in LOOKS {
            let name = look.name(surface.name);
            if !name.contains(&only) {
                continue;
            }
            let after = picture(surface, look);
            drawn.insert(format!("{name}.png"));
            let reference = references.join(format!("{name}.png"));
            let before = image::open(&reference).ok().map(|image| image.to_rgba8());
            let (verdict, diff) = match &before {
                Some(before) => compare(before, &after),
                None => (Verdict::Resized, after.clone()),
            };
            if verdict == Verdict::Same {
                eprintln!("golden {name}: same");
                continue;
            }
            if let Some(before) = &before {
                write(before, &out.join(format!("{name}.before.png")));
                write(&diff, &out.join(format!("{name}.diff.png")));
            }
            write(&after, &out.join(format!("{name}.after.png")));
            let verdict = match (&before, verdict) {
                (None, _) => "has no reference image".to_owned(),
                (Some(before), Verdict::Resized) => {
                    format!("is {:?}, was {:?}", after.dimensions(), before.dimensions())
                }
                (_, verdict) => format!("{verdict:?}"),
            };
            eprintln!("golden {name}: {verdict}");
            if mode == "update" {
                write(&after, &reference);
            } else {
                problems.push(format!("{name} {verdict}"));
            }
        }
    }
    assert!(
        !drawn.is_empty(),
        "ARDIA_GOLDENS_ONLY={only:?} matches no image"
    );
    if only.is_empty() {
        let mut obsolete = Vec::new();
        for entry in std::fs::read_dir(&references)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if drawn.contains(&name) {
                continue;
            }
            if mode == "update" {
                std::fs::remove_file(entry.path()).expect("the stale reference is removed");
            } else {
                obsolete.extend(name.strip_suffix(".png").map(str::to_owned));
                problems.push(format!("{name} is a reference nothing draws"));
            }
        }
        if !obsolete.is_empty() {
            obsolete.sort();
            std::fs::create_dir_all(&out).expect("the output folder");
            std::fs::write(out.join("obsolete.txt"), obsolete.join("\n"))
                .expect("the obsolete names are written");
        }
    }
    assert!(
        problems.is_empty(),
        "{} image(s) changed. Look at the before, after and diff images in {}, then run scripts/ui-goldens.mjs update if the change is meant:\n  {}",
        problems.len(),
        out.display(),
        problems.join("\n  ")
    );
}
