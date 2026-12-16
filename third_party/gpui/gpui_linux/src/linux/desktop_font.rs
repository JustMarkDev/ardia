use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

pub(crate) const GENERIC_UI_FAMILY: &str = "system-ui";

const PANGO_STYLE_WORDS: &[&str] = &[
    "thin",
    "ultra-light",
    "extra-light",
    "light",
    "semi-light",
    "book",
    "regular",
    "roman",
    "normal",
    "medium",
    "semi-bold",
    "demi-bold",
    "bold",
    "ultra-bold",
    "extra-bold",
    "heavy",
    "black",
    "italic",
    "oblique",
    "ultra-condensed",
    "extra-condensed",
    "condensed",
    "semi-condensed",
    "semi-expanded",
    "expanded",
    "extra-expanded",
    "ultra-expanded",
    "small-caps",
    "all-small-caps",
    "petite-caps",
    "all-petite-caps",
    "unicase",
    "title-caps",
    "ultra-heavy",
    "semibold",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DesktopFamily {
    GSettings(&'static str),
    Kde,
    Other,
}

pub(crate) fn desktop_family(current_desktop: Option<&str>) -> DesktopFamily {
    let Some(desktops) = current_desktop else {
        return DesktopFamily::Other;
    };
    let names: Vec<String> = desktops
        .split(':')
        .map(|name| name.trim().to_ascii_lowercase())
        .collect();
    let has = |wanted: &[&str]| names.iter().any(|name| wanted.contains(&name.as_str()));
    if has(&["kde", "plasma"]) {
        DesktopFamily::Kde
    } else if has(&["cinnamon", "x-cinnamon"]) {
        DesktopFamily::GSettings("org.cinnamon.desktop.interface")
    } else if has(&["mate"]) {
        DesktopFamily::GSettings("org.mate.interface")
    } else if has(&["gnome", "unity", "budgie", "pantheon", "cosmic"]) {
        DesktopFamily::GSettings("org.gnome.desktop.interface")
    } else {
        DesktopFamily::Other
    }
}

pub(crate) fn pango_family(description: &str) -> Option<String> {
    let mut words: Vec<&str> = description
        .trim()
        .trim_end_matches(',')
        .split_whitespace()
        .collect();
    let mut saw_features = false;
    let mut saw_variations = false;
    while let Some(word) = words.last() {
        if !saw_features && word.starts_with('#') {
            saw_features = true;
        } else if !saw_variations && word.starts_with('@') && word.contains('=') {
            saw_variations = true;
        } else {
            break;
        }
        words.pop();
    }
    if words
        .last()
        .is_some_and(|last| last.trim_end_matches("px").parse::<f32>().is_ok())
    {
        words.pop();
    }
    while words.len() > 1
        && words
            .last()
            .is_some_and(|last| PANGO_STYLE_WORDS.contains(&last.to_ascii_lowercase().as_str()))
    {
        words.pop();
    }
    let names = words.join(" ");
    let family = names.split(',').next()?.trim().to_owned();
    (!family.is_empty()).then_some(family)
}

pub(crate) fn kde_family(kdeglobals: &str) -> Option<String> {
    let mut in_general = false;
    for line in kdeglobals.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_general = line == "[General]";
            continue;
        }
        if !in_general {
            continue;
        }
        if let Some(value) = line.strip_prefix("font=") {
            let family = value.split(',').next().unwrap_or_default().trim();
            return (!family.is_empty()).then(|| family.to_owned());
        }
    }
    None
}

pub(crate) fn gtk_settings_family(settings_ini: &str) -> Option<String> {
    let mut in_settings = false;
    for line in settings_ini.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_settings = line == "[Settings]";
            continue;
        }
        if !in_settings {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "gtk-font-name" {
            return pango_family(value.trim().trim_matches(['"', '\'']));
        }
    }
    None
}

fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".config"))
        })
}

fn read_small(path: &Path) -> Option<String> {
    const MAX_BYTES: u64 = 256 * 1024;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn gsettings_family(value: &str) -> Option<String> {
    let value = value.trim();
    let quote = value.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let mut chars = value.strip_prefix(quote)?.strip_suffix(quote)?.chars();
    let mut description = String::new();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            description.push(ch);
            continue;
        }
        description.push(match chars.next()? {
            'a' => '\x07',
            'b' => '\x08',
            'n' | 'r' | 't' | 'v' | 'f' => ' ',
            escape @ ('u' | 'U') => {
                let digits = if escape == 'u' { 4 } else { 8 };
                let (hex, rest) = chars.as_str().split_at_checked(digits)?;
                chars = rest.chars();
                char::from_u32(u32::from_str_radix(hex, 16).ok()?)?
            }
            '\\' => '\\',
            ch if ch == quote => ch,
            _ => return None,
        });
    }
    pango_family(&description)
}

fn gsettings_font(schema: &str) -> Option<String> {
    let gsettings = [
        #[cfg(target_os = "freebsd")]
        "/usr/local/bin/gsettings",
        "/usr/bin/gsettings",
        "/bin/gsettings",
        "/run/current-system/sw/bin/gsettings",
    ]
    .into_iter()
    .map(Path::new)
    .find(|path| path.is_file())?;
    let mut command = smol::process::Command::new(gsettings);
    command
        .args(["get", schema, "font-name"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = smol::block_on(smol::future::or(
        async { command.output().await.ok() },
        async {
            smol::Timer::after(Duration::from_millis(100)).await;
            log::warn!("GSettings font lookup timed out, falling back to GTK settings");
            None
        },
    ))
    .filter(|output| output.status.success())?;
    gsettings_family(std::str::from_utf8(&output.stdout).ok()?)
}

fn gtk_family(config: &Path) -> Option<String> {
    ["gtk-4.0", "gtk-3.0"]
        .into_iter()
        .filter_map(|folder| read_small(&config.join(folder).join("settings.ini")))
        .find_map(|text| gtk_settings_family(&text))
}

pub(crate) fn desktop_ui_family() -> String {
    let config = config_home();
    let desktop = desktop_family(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref());
    let found = match desktop {
        DesktopFamily::GSettings(schema) => gsettings_font(schema),
        DesktopFamily::Kde => config
            .as_deref()
            .and_then(|config| read_small(&config.join("kdeglobals")))
            .and_then(|text| kde_family(&text)),
        DesktopFamily::Other => None,
    }
    .or_else(|| config.as_deref().and_then(gtk_family));
    found.unwrap_or_else(|| GENERIC_UI_FAMILY.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_desktop_weights_reach_primary_and_fallback_glyphs() {
        use gpui::{FontFallbacks, FontWeight, PlatformTextSystem, RenderGlyphParams, point, px};
        use std::borrow::Cow;
        let text = crate::linux::CosmicTextSystem::new_without_system_fonts("Ardia Test Primary");
        text.add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../tests/fonts/Primary.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Fallback.ttf")),
        ])
        .unwrap();
        let render = |family, weight, explicit| {
            let mut font = gpui::font(family);
            font.weight = weight;
            if explicit {
                font.fallbacks = Some(FontFallbacks::from_fonts(vec![
                    "Ardia Test Fallback".into(),
                ]));
            }
            let font_id = text.font_id(&font).unwrap();
            assert_eq!(font_id, text.font_id(&font).unwrap());
            let sample = if explicit { "Ił" } else { "Il" };
            let line = text.layout_line(
                sample,
                px(32.),
                &[gpui::FontRun {
                    len: sample.len(),
                    font_id,
                }],
            );
            assert_eq!(line.runs.len(), 2);
            assert_eq!(line.runs[0].font_id, font_id);
            [0, 1].map(|i| {
                let font_id = line.runs[i].font_id;
                let expected = if i == 0 || !explicit {
                    FontWeight(weight.0.min(700.))
                } else {
                    weight
                };
                assert_eq!(text.font_weight_and_style(font_id).unwrap().0, expected);
                let params = RenderGlyphParams {
                    font_id,
                    glyph_id: line.runs[i].glyphs[0].id,
                    font_size: px(32.),
                    subpixel_variant: point(0, 0),
                    scale_factor: 1.,
                    is_emoji: false,
                    subpixel_rendering: false,
                    dilation: 0,
                };
                let bounds = text.glyph_raster_bounds(&params).unwrap();
                let (_, pixels) = text.rasterize_glyph(&params, bounds).unwrap();
                pixels.into_iter().map(u32::from).sum::<u32>()
            })
        };
        for (family, explicit) in [
            (".SystemUIFont", false),
            (".SystemUIFont", true),
            ("Ardia Test Primary", false),
        ] {
            let normal = render(family, FontWeight::NORMAL, explicit);
            let bold = render(family, FontWeight::BOLD, explicit);
            assert!(bold[0] > normal[0] && bold[1] > normal[1]);
        }
        let bold = render(".SystemUIFont", FontWeight::BOLD, true);
        let black = render(".SystemUIFont", FontWeight(900.), true);
        assert_eq!(bold[0], black[0]);
        assert!(black[1] > bold[1]);
        assert_eq!(
            render(".SystemUIFont", FontWeight::BOLD, false),
            render(".SystemUIFont", FontWeight(900.), false)
        );
    }

    #[test]
    fn static_and_variable_faces_share_the_weight_of_a_bold_run() {
        use gpui::{FontFallbacks, FontWeight, PlatformTextSystem, px};
        use std::borrow::Cow;
        let text = crate::linux::CosmicTextSystem::new_without_system_fonts("Ardia Test Static");
        text.add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../tests/fonts/Static.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Fallback.ttf")),
        ])
        .unwrap();
        for (family, fallback, sample) in [
            ("Ardia Test Static", None, "Il"),
            ("Ardia Test Static", Some("Ardia Test Fallback"), "Ił"),
            ("Ardia Test Fallback", Some("Ardia Test Static"), "lǀ"),
        ] {
            let mut font = gpui::font(family);
            font.weight = FontWeight::BOLD;
            font.fallbacks = fallback.map(|name| FontFallbacks::from_fonts(vec![name.into()]));
            let font_id = text.font_id(&font).unwrap();
            let line = text.layout_line(
                sample,
                px(32.),
                &[gpui::FontRun {
                    len: sample.len(),
                    font_id,
                }],
            );
            assert_eq!(line.runs.len(), 2);
            for run in &line.runs {
                assert_eq!(
                    text.font_weight_and_style(run.font_id).unwrap().0,
                    FontWeight::BOLD,
                    "{family} {sample}"
                );
            }
        }
    }

    #[test]
    fn a_variable_primary_keeps_the_preferred_static_family_between_weights() {
        use gpui::{FontFallbacks, FontWeight, PlatformTextSystem, px};
        use std::borrow::Cow;
        let text = crate::linux::CosmicTextSystem::new_without_system_fonts("Ardia Test Primary");
        text.add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../tests/fonts/Primary.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Fallback.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Han.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Thai.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Arabic.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Static.ttf")),
        ])
        .unwrap();
        for (sample, family) in [
            ("I中，。", None),
            ("I中Ａａ", None),
            ("IＡ", None),
            ("I中のメー", None),
            ("I中한ㄅ", None),
            ("Iのメー。", None),
            ("I한。", None),
            ("Iก", None),
            ("Iก฿", None),
            ("I฿ก", None),
            ("Iبـب،؛؟", None),
            ("I،ب", None),
            ("I。", None),
            ("Iα", Some("Ardia Test Static")),
        ] {
            let mut font = gpui::font(".SystemUIFont");
            font.fallbacks = family.map(|name| FontFallbacks::from_fonts(vec![name.into()]));
            for weight in [FontWeight::MEDIUM, FontWeight::SEMIBOLD] {
                font.weight = weight;
                let font_id = text.font_id(&font).unwrap();
                let line = text.layout_line(
                    sample,
                    px(16.),
                    &[gpui::FontRun {
                        len: sample.len(),
                        font_id,
                    }],
                );
                assert_eq!(line.runs.len(), 2, "{sample} at {weight:?}");
                assert_eq!(line.runs[0].font_id, font_id);
                assert_eq!(
                    text.font_weight_and_style(line.runs[1].font_id).unwrap().0,
                    FontWeight::BOLD,
                    "{sample} at {weight:?}"
                );
            }
        }
        let mut font = gpui::font(".SystemUIFont");
        font.weight = FontWeight::MEDIUM;
        for (sample, symbol, expected) in [
            ("ก ฿ ก", '฿', font.weight),
            ("\u{205f}฿ก", '฿', FontWeight::BOLD),
            ("ب ؟", '؟', FontWeight::BOLD),
            ("؟ ب", '؟', FontWeight::BOLD),
        ] {
            let line = text.layout_line(
                sample,
                px(16.),
                &[gpui::FontRun {
                    len: sample.len(),
                    font_id: text.font_id(&font).unwrap(),
                }],
            );
            let index = sample.find(symbol).unwrap();
            let run = line
                .runs
                .iter()
                .find(|run| run.glyphs.iter().any(|glyph| glyph.index == index))
                .unwrap();
            assert_eq!(
                text.font_weight_and_style(run.font_id).unwrap().0,
                expected,
                "{sample}"
            );
        }
    }

    #[test]
    fn monospace_prefers_the_script_family_before_fixed_width_symbols() {
        use gpui::{FontWeight, PlatformTextSystem, px};
        use std::borrow::Cow;
        let text = crate::linux::CosmicTextSystem::new_without_system_fonts("Ardia Test Mono");
        text.add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../tests/fonts/Mono.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/MonoSymbols.ttf")),
        ])
        .unwrap();
        let mut font = gpui::font(".SystemUIFont");
        font.weight = FontWeight::SEMIBOLD;
        let layout = |sample: &str| {
            let font_id = text.font_id(&font).unwrap();
            text.layout_line(
                sample,
                px(16.),
                &[gpui::FontRun {
                    len: sample.len(),
                    font_id,
                }],
            )
        };
        let face_at = |sample: &str, letter: char| {
            let index = sample.find(letter).unwrap();
            layout(sample)
                .runs
                .into_iter()
                .find(|run| run.glyphs.iter().any(|glyph| glyph.index == index))
                .unwrap()
                .font_id
        };
        assert_eq!(face_at("بںب", 'ں'), text.font_id(&font).unwrap());
        for sample in ["ε\u{313}", "έ"] {
            assert_eq!(
                face_at(sample, sample.chars().next().unwrap()),
                text.font_id(&font).unwrap(),
                "{sample}"
            );
        }
        text.add_fonts(vec![Cow::Borrowed(include_bytes!(
            "../../tests/fonts/Common.ttf"
        ))])
        .unwrap();
        let check = |sample: &str, expected| {
            let line = layout(sample);
            assert_eq!(line.runs.len(), 1, "{sample}");
            let face = line.runs[0].font_id;
            assert_eq!(
                text.font_weight_and_style(face).unwrap().0,
                expected,
                "{sample}"
            );
            for ch in sample.chars() {
                assert!(
                    text.glyph_for_char(face, ch).is_some(),
                    "{sample} missing {ch}"
                );
            }
        };
        check("بںب", FontWeight::NORMAL);
        check("بـں", FontWeight::NORMAL);
        let joined = layout("بںب");
        let run = &joined.runs[0];
        let initial = run.glyphs.iter().find(|glyph| glyph.index == 0).unwrap();
        let initial_beh = text.glyph_for_char(run.font_id, '\u{fe91}').unwrap();
        assert_eq!(initial.id, initial_beh);
        check("ب", FontWeight::BOLD);
        check("→", FontWeight::BOLD);
        check("Հ", FontWeight::BOLD);
        for (sample, letter, expected) in [
            ("IՀ", 'Հ', FontWeight::BOLD),
            ("ՀԲ", 'Հ', FontWeight::BOLD),
            ("ՀԱ", 'Հ', FontWeight::BOLD),
            ("ՀԱ", 'Ա', FontWeight::NORMAL),
            ("ب\u{200c}ب", 'ب', FontWeight::BOLD),
            ("ب\u{200d}ب", 'ب', FontWeight::BOLD),
            ("ب\u{034f}ب", 'ب', FontWeight::BOLD),
            ("→\u{fe0e}", '→', FontWeight::BOLD),
            ("بںبے", 'ب', FontWeight::NORMAL),
            ("بںث", 'ب', FontWeight::NORMAL),
        ] {
            assert_eq!(
                text.font_weight_and_style(face_at(sample, letter))
                    .unwrap()
                    .0,
                expected,
                "{sample}"
            );
        }
        text.add_fonts(vec![Cow::Borrowed(include_bytes!(
            "../../tests/fonts/Arabic.ttf"
        ))])
        .unwrap();
        check("بے", FontWeight::BOLD);
    }

    #[test]
    fn cjk_punctuation_follows_the_local_script_across_latin_text() {
        use gpui::{FontWeight, PlatformTextSystem, px};
        use std::borrow::Cow;
        let text = crate::linux::CosmicTextSystem::new_without_system_fonts("Ardia Test Primary");
        text.add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../tests/fonts/Primary.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Han.ttf")),
            Cow::Borrowed(include_bytes!("../../tests/fonts/Kana.ttf")),
        ])
        .unwrap();
        let font_id = text.font_id(&gpui::font(".SystemUIFont")).unwrap();
        for sample in ["のI。", "。Iの", "中 。の"] {
            let line = text.layout_line(
                sample,
                px(16.),
                &[gpui::FontRun {
                    len: sample.len(),
                    font_id,
                }],
            );
            let face = |ch| {
                let index = sample.find(ch).unwrap();
                line.runs
                    .iter()
                    .find(|run| run.glyphs.iter().any(|glyph| glyph.index == index))
                    .unwrap()
                    .font_id
            };
            assert_eq!(face('。'), face('の'), "{sample}");
            assert_eq!(
                text.font_weight_and_style(face('。')).unwrap().0,
                FontWeight::NORMAL
            );
        }
    }

    #[test]
    fn adding_a_configured_fallback_refreshes_clamped_variable_fonts() {
        use gpui::{FontFallbacks, FontWeight, PlatformTextSystem, px};
        use std::borrow::Cow;
        let text = crate::linux::CosmicTextSystem::new_without_system_fonts("Ardia Test Primary");
        text.add_fonts(vec![Cow::Borrowed(include_bytes!(
            "../../tests/fonts/Primary.ttf"
        ))])
        .unwrap();
        let mut font = gpui::font(".SystemUIFont");
        font.weight = FontWeight::BOLD;
        let bold = text.font_id(&font).unwrap();
        font.weight = FontWeight(900.);
        assert_eq!(text.font_id(&font).unwrap(), bold);
        let primary = font.clone();
        font.fallbacks = Some(FontFallbacks::from_fonts(vec![
            "Ardia Test Fallback".into(),
        ]));
        text.font_id(&font).unwrap();
        text.add_fonts(vec![Cow::Borrowed(include_bytes!(
            "../../tests/fonts/Fallback.ttf"
        ))])
        .unwrap();
        assert_eq!(text.font_id(&primary).unwrap(), bold);
        let font_id = text.font_id(&font).unwrap();
        let sample = "Ił";
        let line = text.layout_line(
            sample,
            px(32.),
            &[gpui::FontRun {
                len: sample.len(),
                font_id,
            }],
        );
        assert_eq!(line.runs.len(), 2);
        assert_eq!(
            text.font_weight_and_style(line.runs[1].font_id).unwrap().0,
            font.weight
        );
    }

    #[test]
    fn generic_families_resolve_to_installed_faces() {
        use gpui::PlatformTextSystem;
        let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/linux/test-fonts.conf");
        if std::env::var_os("FONTCONFIG_FILE").as_deref() != Some(config.as_os_str()) {
            let exe = std::env::current_exe().unwrap();
            let output = std::process::Command::new(&exe)
                .env("XDG_CACHE_HOME", exe.parent().unwrap().join("test-cache"))
                .args([
                    "--exact",
                    "linux::desktop_font::tests::generic_families_resolve_to_installed_faces",
                ])
                .env("FONTCONFIG_FILE", config)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("test result: ok. 1 passed;"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let text = crate::linux::CosmicTextSystem::new("system-ui");
        assert_eq!(text.all_font_names(), ["IBM Plex Sans", "Lilex"]);
        let widths = |text: &crate::linux::CosmicTextSystem, name| {
            let id = text.font_id(&gpui::font(name)).unwrap();
            ['i', 'W'].map(|ch| {
                let glyph = text.glyph_for_char(id, ch).unwrap();
                text.advance(id, glyph).unwrap().width
            })
        };
        let aliased = crate::linux::CosmicTextSystem::new("Desktop Alias");
        assert_eq!(widths(&aliased, ".SystemUIFont"), widths(&text, "Lilex"));
        assert_ne!(widths(&text, "IBM Plex Sans"), widths(&text, "Lilex"));
        for name in [".SystemUIFont", "Sans"] {
            assert_eq!(
                widths(&text, name),
                widths(&text, "IBM Plex Sans"),
                "{name}"
            );
        }
        for name in ["monospace", "Monospace", "ui-monospace"] {
            assert_eq!(widths(&text, name), widths(&text, "Lilex"), "{name}");
        }
    }

    #[test]
    fn reads_quoted_gsettings_fonts() {
        for (value, family) in [
            ("'Adwaita Sans 11'\n", "Adwaita Sans"),
            ("\"O'Brien 11\"\n", "O'Brien"),
            (r#""O'Brien \"Studio\" 11""#, "O'Brien \"Studio\""),
            (r"'Studio\\North 11'", r"Studio\North"),
            (r"'Café\tSans 11'", "Café Sans"),
            (r"'Studio\a\bSans 11'", "Studio\x07\x08Sans"),
            (r"'Font\u200dName 11'", "Font\u{200d}Name"),
            ("\"'Studio' 11\"", "'Studio'"),
        ] {
            assert_eq!(gsettings_family(value).as_deref(), Some(family), "{value}");
        }
        assert_eq!(gsettings_family("''"), None);
        assert_eq!(gsettings_family("'Unclosed 11"), None);
    }

    #[test]
    fn reads_the_family_out_of_a_pango_description() {
        for (description, family) in [
            ("Adwaita Sans 11", "Adwaita Sans"),
            ("Inter Roman 11", "Inter"),
            ("Inter, Noto Sans 11", "Inter"),
            ("Cantarell 11", "Cantarell"),
            ("Ubuntu Sans Medium 11", "Ubuntu Sans"),
            ("Noto Sans, Bold Italic 10", "Noto Sans"),
            ("Lilex 11 @wght=600", "Lilex"),
            ("Inter 11 #kern", "Inter"),
            ("Inter 11 #kern=1", "Inter"),
            ("Inter 11 #kern,liga", "Inter"),
            ("Inter 11 #kern @wght=600", "Inter"),
            ("Studio #1 11", "Studio #1"),
            ("Studio #1 #kern", "Studio #1"),
            ("Studio #1 @wght=600 #kern", "Studio #1"),
            ("Studio @test=1 @wght=600", "Studio @test=1"),
            (
                "Inter Semi-Expanded 12px @wdth=90,wght=500 #liga=0",
                "Inter",
            ),
            ("Lilex Extra-Expanded 11", "Lilex"),
            ("Lilex Ultra-Condensed 11", "Lilex"),
            ("Roboto Condensed, 11", "Roboto Condensed"),
            ("Inter Variable 10.5", "Inter Variable"),
            ("Fira Sans", "Fira Sans"),
            ("Black 12", "Black"),
        ] {
            assert_eq!(
                pango_family(description).as_deref(),
                Some(family),
                "{description}"
            );
        }
        assert_eq!(pango_family("11"), None);
    }

    #[test]
    fn reads_the_general_font_from_kdeglobals_only() {
        let kdeglobals = "[WM]\nfont=Wrong,9\n\n[General]\nColorScheme=BreezeDark\nfont=Noto Sans,10,-1,5,50,0,0,0,0,0\nfixed=Hack,10\n";
        assert_eq!(kde_family(kdeglobals).as_deref(), Some("Noto Sans"));
        assert_eq!(kde_family("[General]\nfixed=Hack,10\n"), None);
    }

    #[test]
    fn reads_gtk_font_name_from_the_settings_group() {
        let settings = "[Settings]\ngtk-theme-name=Adwaita-dark\ngtk-font-name = \"Inter 10\"\n";
        assert_eq!(gtk_settings_family(settings).as_deref(), Some("Inter"));
        assert_eq!(
            gtk_settings_family("[Settings]\ngtk-font-name=Studio #1 #kern=1").as_deref(),
            Some("Studio #1")
        );
        assert_eq!(
            gtk_settings_family("[Other]\ngtk-font-name=Inter 10\n"),
            None
        );
    }

    #[test]
    fn sorts_desktops_by_where_they_keep_their_font() {
        assert_eq!(
            desktop_family(Some("ubuntu:GNOME")),
            DesktopFamily::GSettings("org.gnome.desktop.interface")
        );
        assert_eq!(desktop_family(Some("KDE")), DesktopFamily::Kde);
        assert_eq!(
            desktop_family(Some("X-Cinnamon:GNOME")),
            DesktopFamily::GSettings("org.cinnamon.desktop.interface")
        );
        assert_eq!(
            desktop_family(Some("MATE")),
            DesktopFamily::GSettings("org.mate.interface")
        );
        assert_eq!(desktop_family(Some("Hyprland")), DesktopFamily::Other);
        assert_eq!(desktop_family(None), DesktopFamily::Other);
    }
}
