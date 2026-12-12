use super::*;
use serde_json::json;

#[test]
fn a_base_theme_set_here_is_seen_only_on_this_thread_until_its_guard_drops() {
    let glyph = |color: &str| {
        parse_theme_file(
            "t.json",
            &format!(
                r##"{{"dark":{{"hudCloseGlyph":"{color}"}},"light":{{"hudCloseGlyph":"{color}"}}}}"##
            ),
        )
        .roles
    };
    let shared = base_roles(true);
    let outer = base_theme_here(glyph("#123456"));
    let outer_roles = base_roles(true);
    assert_ne!(outer_roles, shared);
    assert_eq!(
        std::thread::spawn(|| base_roles(true)).join().unwrap(),
        shared
    );
    let inner = base_theme_here(glyph("#654321"));
    assert_ne!(base_roles(true), outer_roles);
    drop(outer);
    assert_eq!(base_roles(true), shared);
    drop(inner);
    assert_eq!(base_roles(true), shared);
}

#[test]
fn a_base_theme_set_here_moves_this_threads_revision_when_it_starts_and_when_it_ends() {
    let start = revision();
    let guard = base_theme_here(None);
    let during = revision();
    assert_ne!(during, start);
    drop(guard);
    assert_ne!(revision(), during);
}

#[test]
fn a_base_theme_set_on_another_thread_leaves_this_threads_revision_alone() {
    let before = revision_here();
    std::thread::spawn(|| {
        let theme = base_theme_here(None);
        assert_eq!(revision_here(), 1);
        drop(theme);
        assert_eq!(revision_here(), 2);
    })
    .join()
    .expect("the other thread sets and ends its base theme");
    assert_eq!(revision_here(), before);
}

#[test]
fn colours_follow_the_old_theme_file_rules() {
    let c = |v: Value| theme_color(&v);
    assert_eq!(
        c(json!("#abc")),
        Some(RgbaColor::rgba8(0xAA, 0xBB, 0xCC, 1.0))
    );
    assert_eq!(
        c(json!("#88C0D0")),
        Some(RgbaColor::rgba8(0x88, 0xC0, 0xD0, 1.0))
    );
    assert_eq!(
        c(json!("#00000080")),
        Some(RgbaColor::rgba8(0, 0, 0, 128.0 / 255.0))
    );
    assert_eq!(
        c(json!("rgb(1, 2,3)")),
        Some(RgbaColor::rgba8(1, 2, 3, 1.0))
    );
    assert_eq!(
        c(json!("rgba(255,0,0,.5)")),
        Some(RgbaColor::rgba8(255, 0, 0, 128.0 / 255.0))
    );
    for bad in [
        json!("#abcd"),
        json!("red"),
        json!("rgb(256,0,0)"),
        json!("rgb(01,0,0)"),
        json!("rgba(0,0,0,1.5)"),
        json!("rgb(0,0,0,1)"),
        json!(3),
    ] {
        assert_eq!(c(bad.clone()), None, "{bad}");
    }
}

#[test]
fn a_theme_file_keeps_what_is_valid_and_names_each_problem() {
    let parsed = parse_theme_file(
        "themes/nord.json",
        r##"{"$schema":"x","dark":{"accent":"#88C0D0","textPrimary":"nope","grain":2,"tabSelectedBorder":["#fff","#000"],"glow":"#fff","dark":false},"light":{"panel":"#ECEFF4"},"metrics":{},"colors":{}}"##,
    );
    let roles = parsed.roles.expect("roles");
    assert_eq!(
        roles.dark,
        vec![
            (
                "accent".into(),
                RoleValue::Color(RgbaColor::rgba8(0x88, 0xC0, 0xD0, 1.0))
            ),
            (
                "tabSelectedBorder".into(),
                RoleValue::Pair([RgbaColor::WHITE, RgbaColor::rgba8(0, 0, 0, 1.0)])
            ),
        ]
    );
    assert_eq!(roles.light.len(), 1);
    assert_eq!(
        parsed.problems,
        vec![
            "themes/nord.json: colors isn't a theme key (dark, light, type, metrics, layout, icons)".to_owned(),
            format!("themes/nord.json: dark.textPrimary must be {COLOR_RULE}"),
            "themes/nord.json: dark.grain must be a number from 0 to 1".to_owned(),
            "themes/nord.json: dark.glow isn't a colour role".to_owned(),
            "themes/nord.json: dark.dark isn't a colour role".to_owned(),
        ]
    );
    assert!(parse_theme_file("t.json", "{").roles.is_none());
    assert!(parse_theme_file("t.json", "[]").roles.is_none());
}

#[test]
fn the_base_palette_takes_the_file_roles_and_counts_a_revision() {
    let accent = RgbaColor::rgba8(1, 2, 3, 1.0);
    let theme = ThemeRoles {
        dark: vec![("accent".into(), RoleValue::Color(accent))],
        light: Vec::new(),
        look: None,
    };
    let themed = themed_roles(true, &theme);
    assert_eq!(themed.accent, accent);
    assert_eq!(themed.card, tokens::DARK.card);
    assert_eq!(themed_roles(false, &theme), tokens::LIGHT);
}

#[test]
fn plugin_pages_get_the_old_css_tokens() {
    let css = plugin_page_css(&tokens::DARK);
    assert!(css.starts_with(":root {\n  color-scheme: dark;\n"));
    assert!(css.contains("  --ardia-text-primary: #FFFFFF;\n"));
    assert!(css.contains("  --ardia-background: #12121280;\n"));
    assert!(css.contains("  --ardia-tab-selected-shadow-radius: 15;\n"));
    assert!(!css.contains("--ardia-tab-selected-border:"));
    assert!(css.contains(
        "html, body { margin: 0; padding: 0; background: var(--ardia-background, Canvas); color: var(--ardia-text, CanvasText); }"
    ));
    assert!(css.contains("a { color: var(--ardia-accent, LinkText); }"));
    assert!(css.ends_with("::selection { background: var(--ardia-selection, Highlight); }\n"));
    assert!(plugin_page_css(&tokens::LIGHT).contains("color-scheme: light;"));
    assert_eq!(ROLE_NAMES.len(), css_roles(&tokens::DARK).len() - 1);
}
