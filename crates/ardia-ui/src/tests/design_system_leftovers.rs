use std::path::{Path, PathBuf};

use gpui::Styled as _;

use crate::look::{Look, Palette};
use crate::primitives::controls::{contact_shadows, floating_plate};
use crate::primitives::tokens::{HAIRLINE, line_height, type_size};
use crate::sidebar::motion_clock::production_code;

fn palette(appearance: gpui::WindowAppearance) -> Palette {
    let state = ardia_state::BrowserState::from_session(
        ardia_state::persistence::session::SessionData::fresh(
            ardia_state::persistence::session::LoadOptions::default(),
        ),
        0,
    );
    Look::new(&state, "missing", appearance).p
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the source folder reads") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn feature_sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    files
        .into_iter()
        .filter_map(|file| {
            let relative = file
                .strip_prefix(&root)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            let feature = !relative.starts_with("primitives/") && !relative.starts_with("tests/");
            feature.then(|| {
                let source = std::fs::read_to_string(&file).expect("a source file reads");
                (relative, production_code(&source))
            })
        })
        .collect()
}

fn hand_built_plates(relative: &str, source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains(".rounded_full()"))
        .filter(|(at, _)| {
            lines[*at..(*at + 4).min(lines.len())]
                .iter()
                .any(|line| line.contains(".bg(") && line.contains("popover_fill"))
        })
        .map(|(at, _)| format!("{relative}:{}", at + 1))
        .collect()
}

#[test]
fn round_plates_over_the_page_come_from_floating_plate() {
    let found: Vec<String> = feature_sources()
        .iter()
        .flat_map(|(relative, source)| hand_built_plates(relative, source))
        .collect();
    assert!(
        found.is_empty(),
        "build a round popover plate with primitives::controls::floating_plate:\n{}",
        found.join("\n")
    );
    let peek = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/content/peek_overlay.rs"),
    )
    .expect("the peek overlay reads");
    let notes =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ntp/extras.rs"))
            .expect("the New Tab extras read");
    assert!(peek.contains("floating_plate(SMALL_BAR_BUTTON"));
    assert!(notes.contains("floating_plate(NOTES_CLOSE_BOX"));
}

#[test]
fn the_plate_guard_reads_a_hand_built_plate() {
    let source = "div()\n    .rounded_full()\n    .bg(p.popover_fill)\n";
    assert_eq!(hand_built_plates("a.rs", source), vec!["a.rs:2"]);
    let border_only = "div()\n    .rounded_full()\n    .border_color(p.popover_fill)\n";
    assert!(hand_built_plates("a.rs", border_only).is_empty());
}

#[test]
fn the_plate_guard_skips_only_test_items_and_keeps_source_line_numbers() {
    let source = concat!(
        "#[cfg(test)]\nmod keyword_phrase_table;\n",
        "fn first() { div().rounded_full().bg(p.popover_fill); }\n",
        "#[cfg(test)]\nmod tests { fn fixture() { div().rounded_full().bg(p.popover_fill); } }\n",
        "fn last() { div().rounded_full().bg(p.popover_fill); }\n",
    );
    let body = production_code(source);
    assert_eq!(hand_built_plates("a.rs", &body), ["a.rs:3", "a.rs:6"]);
}

#[test]
fn the_floating_plate_is_a_hairline_popover_disc_with_a_contact_shadow() {
    for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
        let p = palette(appearance);
        let mut plate = floating_plate(28., &p);
        let style = plate.style();
        let hairline = gpui::AbsoluteLength::Pixels(crate::scale::px(HAIRLINE));
        assert_eq!(style.border_widths.top, Some(hairline));
        assert_eq!(style.border_widths.left, Some(hairline));
        assert_eq!(style.border_color, Some(p.popover_border));
        assert_eq!(style.background, Some(gpui::Fill::from(p.popover_fill)));
        assert_eq!(
            style.box_shadow.as_deref(),
            Some(contact_shadows(&p).as_slice())
        );
    }
}

#[test]
fn feature_headings_read_the_type_scale() {
    let sizes: Vec<f32> = (1..=4)
        .map(crate::shell_widgets::markdown_heading_size)
        .collect();
    assert_eq!(
        sizes,
        vec![
            type_size::display(),
            type_size::large(),
            type_size::title(),
            type_size::body(),
        ]
    );
    let shell =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pages/shell.rs"))
            .expect("the page shell reads");
    assert!(shell.contains("TextRole::Display"));
    let ntp = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ntp/mod.rs"))
        .expect("the New Tab Page reads");
    assert!(ntp.contains("TextRole::Hero"));
    use crate::primitives::tokens::typography::TextRole;
    assert_eq!(TextRole::Display.metrics().0, type_size::display());
    assert_eq!(TextRole::Hero.metrics().0, type_size::hero());
    assert!(ntp.contains("line_height::PROSE_BODY"));
    assert_eq!(line_height::PROSE_BODY, 18.0);
}

#[test]
fn group_drop_lift_uses_the_contact_shadow_token() {
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/sidebar/tab_row.rs"),
    )
    .expect("the tab row reads");
    let body = production_code(&source);
    let start = body
        .find("pub fn group_drop_surface")
        .expect("the group drop surface is defined");
    let end = body[start..]
        .find("\n}\n")
        .map_or(body.len(), |end| start + end);
    let surface = &body[start..end];
    assert!(surface.contains("contact_shadows("), "{surface}");
    assert!(!surface.contains("Hsla::black()"), "{surface}");
}

#[test]
fn warning_text_and_glyphs_draw_in_the_readable_warning_ink() {
    let fill_only =
        |line: &str| line.contains(".bg(p.warning)") || line.contains("(\"warning\", p.warning)");
    let found: Vec<String> = feature_sources()
        .iter()
        .flat_map(|(relative, source)| {
            source
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains("p.warning") && !fill_only(line))
                .map(|(at, _)| format!("{relative}:{}", at + 1))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        found.is_empty(),
        "p.warning is a fill; draw warning text with p.panel_text.warning and glyphs with p.panel_text.warning_glyph:\n{}",
        found.join("\n")
    );
}
