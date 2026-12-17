use std::io::Cursor;
use std::sync::Arc;

use ardia_state::actions::ProfilePatch;
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, DownloadId};
use ardia_theme::profile_theme::{LookSource, ProfileTheme};
use ardia_theme::{ProfileColor, RgbaColor, Theme};
use gpui::accesskit::{Action as A11yAction, Role};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Hsla, Image, ImageFormat, Modifiers, Pixels, Quad,
    Size, TestAppContext, VisualTestContext, WindowAppearance, WindowHandle, point, px, size,
};

use super::a11y_scenes_onboarding as onboarding_scenes;
use super::support::settings_window;
use super::support::{Browser, FRAME, InWindow, OpenWindow, dot_selector, tab_row_selector};
use crate::host::{AppIconChoice, LoginItemState, UpdateChannel, UpdaterState};
use crate::host_data::{SyncStatus, SyncedProfile};
use crate::look::Look;
use crate::mock::MockUiHost;
use crate::onboarding::flow::QuestionId;
use crate::settings::SettingsWindowView;
use crate::settings::rows::Pane;
use crate::{UiHost, bind_global_keybindings};

const NORMAL_TEXT_CONTRAST: f32 = 4.5;
const LARGE_UI_CONTRAST: f32 = 3.0;
const BOUNDS_TOLERANCE: f32 = 1.5;

const SATURATED_THEMES: [(&str, u32, &str); 10] = [
    ("bright-green-dark", 0x5BD982, "dark"),
    ("bright-green-light", 0x3DBD78, "light"),
    ("bright-yellow-dark", 0xFFEE00, "dark"),
    ("bright-yellow-light", 0xFFEE00, "light"),
    ("pure-white-dark", 0xFFFFFF, "dark"),
    ("pure-white-light", 0xFFFFFF, "light"),
    ("pure-black-dark", 0x000000, "dark"),
    ("pure-black-light", 0x000000, "light"),
    ("neon-magenta-auto", 0xFF00FF, "auto"),
    ("neon-cyan-auto", 0x00FFFF, "auto"),
];

fn custom_theme(hex: u32, mode: &str) -> Arc<ProfileTheme> {
    let rgba = RgbaColor::hex(hex);
    let stop = serde_json::json!({
        "a": 1.0,
        "r": rgba.r,
        "g": rgba.g,
        "b": rgba.b,
    });
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 135,
            "grain": 0,
            "intensity": 1,
            "mode": mode,
            "texture": "grain",
            "translucency": 0,
            "stops": [
                {"color": stop, "x": 0.3, "y": 0.3},
                {"color": stop, "x": 0.7, "y": 0.7}
            ]
        }))
        .expect("valid profile theme"),
    )
}

fn hsla_to_rgba(color: Hsla) -> RgbaColor {
    let rgb = color.to_rgb();
    RgbaColor {
        r: rgb.r,
        g: rgb.g,
        b: rgb.b,
        a: rgb.a,
    }
}

fn effective_contrast(foreground: RgbaColor, background: RgbaColor) -> f32 {
    let opaque_bg = background.opaque();
    foreground.over(opaque_bg).contrast_ratio(opaque_bg)
}

fn check_wcag_contrast(
    label: &str,
    foreground: RgbaColor,
    background: RgbaColor,
    minimum: f32,
) -> Result<f32, String> {
    let ratio = effective_contrast(foreground, background);
    if ratio + 0.01 < minimum {
        Err(format!(
            "{label}: contrast {ratio:.2}:1 is below {minimum:.1}:1 (fg={foreground:?}, bg={background:?})"
        ))
    } else {
        Ok(ratio)
    }
}

fn check_horizontal_containment(
    label: &str,
    child: Bounds<Pixels>,
    container: Bounds<Pixels>,
) -> Result<(), String> {
    let left = f32::from(child.left());
    let right = f32::from(child.right());
    let min_x = f32::from(container.left()) - BOUNDS_TOLERANCE;
    let max_x = f32::from(container.right()) + BOUNDS_TOLERANCE;
    if left < min_x || right > max_x {
        Err(format!(
            "{label}: horizontal bounds [{left:.1}, {right:.1}] overflow container [{:.1}, {:.1}]",
            f32::from(container.left()),
            f32::from(container.right())
        ))
    } else {
        Ok(())
    }
}

fn check_viewport_containment(
    label: &str,
    bounds: Bounds<Pixels>,
    viewport: Size<Pixels>,
) -> Result<(), String> {
    let left = f32::from(bounds.left());
    let right = f32::from(bounds.right());
    let top = f32::from(bounds.top());
    let bottom = f32::from(bounds.bottom());
    let width = f32::from(viewport.width);
    let height = f32::from(viewport.height);
    if left < -BOUNDS_TOLERANCE
        || right > width + BOUNDS_TOLERANCE
        || top < -BOUNDS_TOLERANCE
        || bottom > height + BOUNDS_TOLERANCE
    {
        Err(format!(
            "{label}: bounds ({left:.1},{top:.1})..({right:.1},{bottom:.1}) exceed viewport {width:.1}x{height:.1}"
        ))
    } else {
        Ok(())
    }
}

fn check_non_overlapping_row(items: &[(&str, Bounds<Pixels>)]) -> Result<(), String> {
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| {
        f32::from(a.1.left())
            .total_cmp(&f32::from(b.1.left()))
            .then_with(|| f32::from(a.1.top()).total_cmp(&f32::from(b.1.top())))
    });
    for pair in sorted.windows(2) {
        let (a_name, a) = pair[0];
        let (b_name, b) = pair[1];
        let vertical_overlap = f32::from(a.bottom()) > f32::from(b.top()) + 1.0
            && f32::from(b.bottom()) > f32::from(a.top()) + 1.0;
        if vertical_overlap && f32::from(a.right()) > f32::from(b.left()) + BOUNDS_TOLERANCE {
            return Err(format!(
                "{a_name} ({:.1}..{:.1}) overlaps {b_name} ({:.1}..{:.1})",
                f32::from(a.left()),
                f32::from(a.right()),
                f32::from(b.left()),
                f32::from(b.right())
            ));
        }
    }
    Ok(())
}

fn check_active_switcher_icon(
    active_width: f32,
    inactive_widths: &[f32],
    room: f32,
) -> Result<(), String> {
    let icon_cell = crate::sidebar::footer::switcher_cell(true);
    let dot_cell = crate::sidebar::footer::switcher_cell(false);
    let total_needed = dot_cell * inactive_widths.len() as f32 + icon_cell;
    if total_needed <= room + 0.5 && (active_width - icon_cell).abs() > 0.5 {
        return Err(format!(
            "active profile fell back to {active_width:.1}pt instead of icon cell {icon_cell:.1}pt (room={room:.1}pt, needed={total_needed:.1}pt)"
        ));
    }
    let all_icons_needed = icon_cell * (inactive_widths.len() + 1) as f32;
    if all_icons_needed > room + 0.5 {
        for (idx, width) in inactive_widths.iter().enumerate() {
            if (*width - dot_cell).abs() > 0.5 {
                return Err(format!(
                    "inactive profile {idx} stayed {width:.1}pt instead of compacting to dot {dot_cell:.1}pt"
                ));
            }
        }
    }
    Ok(())
}

fn check_hover_decode_budget(
    surface: &str,
    loads_before: u64,
    loads_after: u64,
    baseline_primitives: usize,
    peak_primitives: usize,
) -> Result<(), String> {
    let delta = loads_after.saturating_sub(loads_before);
    if delta > 0 {
        return Err(format!(
            "{surface}: hover sweep triggered {delta} repeated image decode(s)"
        ));
    }
    let allowance = baseline_primitives
        .saturating_mul(2)
        .max(baseline_primitives + 128);
    if peak_primitives > allowance {
        return Err(format!(
            "{surface}: hover sweep grew primitives from {baseline_primitives} to {peak_primitives} (budget {allowance})"
        ));
    }
    Ok(())
}

fn patterned_image(side: u32, r: u8, g: u8, b: u8) -> image::RgbaImage {
    let mut img = image::RgbaImage::new(side, side);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let accent = ((x ^ y) & 0x1F) as u8;
        *pixel = image::Rgba([
            r.wrapping_add(accent),
            g.wrapping_add(accent),
            b.wrapping_add(accent),
            255,
        ]);
    }
    img
}

fn encoded_png(side: u32, r: u8, g: u8, b: u8) -> Arc<Image> {
    let img = patterned_image(side, r, g, b);
    let mut bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("png encodes");
    Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
}

fn stage_rich_app_icons(host: &MockUiHost, count: usize) -> Vec<String> {
    let mut ids = Vec::with_capacity(count);
    let mut choices = Vec::with_capacity(count);
    for idx in 0..count {
        let id = format!("icon-{idx}");
        let r = ((idx * 37 + 40) % 250) as u8;
        let g = ((idx * 71 + 80) % 250) as u8;
        let b = ((idx * 113 + 120) % 250) as u8;
        choices.push(AppIconChoice {
            id: id.clone(),
            name: format!("Icon {idx}"),
            flat: idx % 2 == 1,
            preview: Some(encoded_png(128, r, g, b)),
        });
        ids.push(id);
    }
    host.stage(|staged| {
        staged.app_icons = choices;
    });
    ids
}

fn stage_rich_settings_host(host: &MockUiHost, appearance: &str, theme: Option<Arc<ProfileTheme>>) {
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new()
            .set("appearance", appearance)
            .set("interfaceStyle", "classic")
            .set("spacesFollowAppearance", false)
            .set("commandBarPlacement", "centredOnClick"),
        from_sync: false,
    });
    host.dispatch(Action::CreateProfile {
        name: "Work".into(),
        color: Some(ProfileColor::Blue),
        icon: Some("💼".into()),
    });
    let order = host.store().snapshot().profile_order.clone();
    if let Some(theme) = theme {
        for profile in order.iter() {
            host.dispatch(Action::UpdateProfile {
                profile: profile.clone(),
                patch: ProfilePatch {
                    theme: Some(Some(Arc::clone(&theme))),
                    ..ProfilePatch::default()
                },
            });
        }
    }
    host.set_updater(Some(UpdaterState {
        configured: true,
        automatic_checks: true,
        automatic_downloads: true,
        can_check: true,
        session_in_progress: false,
        last_check_ms: None,
        version: "1.0.0".into(),
        display_version: "1.0.0".into(),
        channel: UpdateChannel::Stable,
        switch_check: None,
    }));
    host.set_sync_status(SyncStatus {
        loaded: true,
        enabled: true,
        data_types: [("tabs".to_owned(), true)].into_iter().collect(),
        profiles: order
            .iter()
            .map(|id| SyncedProfile {
                profile_id: id.clone(),
                enabled: true,
            })
            .collect(),
        ..SyncStatus::default()
    });
    host.stage(|staged| {
        staged.open_at_login = Some(LoginItemState {
            on: true,
            needs_approval: false,
        });
    });
    stage_rich_app_icons(host, 14);
}

fn open_settings_at(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    appearance: &str,
    theme: Option<Arc<ProfileTheme>>,
) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("main window");
    stage_rich_settings_host(&host, appearance, theme);
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    let visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(width), px(height)));
    visual.run_until_parked();
    handle.with_view(cx, |_, window, cx| {
        window.activate_a11y_for_tests();
        window.refresh();
        cx.notify();
    });
    cx.run_until_parked();
    (host, handle)
}

fn draw_and_measure_primitives(cx: &mut TestAppContext, window: AnyWindowHandle) -> usize {
    cx.in_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scene = window.rendered_scene().flatten_groups();
        scene.quads.len() + scene.monochrome_sprites.len() + scene.polychrome_sprites.len()
    })
}

fn interactive_role(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::CheckBox
            | Role::Switch
            | Role::RadioButton
            | Role::ComboBox
            | Role::TextInput
            | Role::Tab
            | Role::Slider
            | Role::Link
            | Role::ListBoxOption
    )
}

fn effective_background_at(
    bounds: Bounds<Pixels>,
    quads: &[Quad],
    scale: f32,
    base: RgbaColor,
) -> RgbaColor {
    let cx = f32::from(bounds.center().x);
    let cy = f32::from(bounds.center().y);
    let mut color = base.opaque();
    for quad in quads {
        let Some(fill) = quad.background.as_solid() else {
            continue;
        };
        if fill.a <= 0.01 {
            continue;
        }
        let q = quad.bounds;
        let m = quad.content_mask.bounds;
        let left = (q.origin.x.0.max(m.origin.x.0)) / scale;
        let top = (q.origin.y.0.max(m.origin.y.0)) / scale;
        let right = ((q.origin.x.0 + q.size.width.0).min(m.origin.x.0 + m.size.width.0)) / scale;
        let bottom = ((q.origin.y.0 + q.size.height.0).min(m.origin.y.0 + m.size.height.0)) / scale;
        if cx >= left && cx <= right && cy >= top && cy <= bottom {
            color = hsla_to_rgba(fill).over(color);
        }
    }
    color
}

fn settle_browser(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..12 {
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
        browser.redraw(cx);
    }
}

fn seed_downloads_for_all_profiles(host: &MockUiHost) {
    let snap = host.store().snapshot();
    for (idx, profile_id) in snap.profile_order.iter().enumerate() {
        let engine_profile = snap.engine_profile(profile_id);
        host.dispatch(Action::UpsertDownload {
            download: Box::new(Download {
                id: DownloadId::new(format!("dl-{idx}")),
                url: "https://example.com/archive.zip".into(),
                path: "/tmp/archive.zip".into(),
                filename: "archive.zip".into(),
                state: DownloadState::Finished,
                paused: false,
                dangerous: None,
                received: 1024.0,
                total: 1024.0,
                speed: 0.0,
                mime_type: "application/zip".into(),
                profile: Some(engine_profile),
                off_the_record: None,
                staging: None,
                start_time: None,
                file: None,
                extra: Default::default(),
            }),
        });
    }
}

#[gpui::test]
fn settings_panes_fit_without_clipping_or_overflow_across_widths_and_themes(
    cx: &mut TestAppContext,
) {
    let cases: Vec<(&str, f32, &str, Option<Arc<ProfileTheme>>)> = vec![
        ("light-820", 820.0, "light", None),
        ("dark-820", 820.0, "dark", None),
        ("light-720-min", 720.0, "light", None),
        (
            "bright-green-dark-820",
            820.0,
            "dark",
            Some(custom_theme(0x5BD982, "dark")),
        ),
        (
            "bright-yellow-dark-820",
            820.0,
            "dark",
            Some(custom_theme(0xFFEE00, "dark")),
        ),
        (
            "pure-white-dark-820",
            820.0,
            "dark",
            Some(custom_theme(0xFFFFFF, "dark")),
        ),
        (
            "pure-black-light-820",
            820.0,
            "light",
            Some(custom_theme(0x000000, "light")),
        ),
    ];

    let mut violations = Vec::new();
    for (case_name, width, appearance, theme) in cases {
        let height = 640.0;
        let (_host, handle) = open_settings_at(cx, width, height, appearance, theme);
        let viewport = size(px(width), px(height));

        use crate::settings::subpages::{Detail, Preferences};
        let roots = Pane::ALL.into_iter().map(|pane| (pane, None));
        let nested = Preferences::ALL
            .into_iter()
            .map(|page| (page.pane(), Some(page)));
        for (pane, page) in roots.chain(nested) {
            let case_name = format!("{case_name}/{}", page.map_or("root", Preferences::key));
            handle
                .update(cx, |view, window, cx| {
                    view.select(pane, cx);
                    if let Some(page) = page {
                        view.visit_detail(Some(Detail::Preferences(page)), cx);
                    }
                    window.refresh();
                    cx.notify();
                })
                .expect("open");
            cx.run_until_parked();
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            visual.run_until_parked();
            draw_and_measure_primitives(cx, handle.into());

            let card = visual
                .debug_bounds("settings-card")
                .unwrap_or_else(|| panic!("{case_name} {}: settings-card missing", pane.title()));
            if let Err(err) = check_viewport_containment(
                &format!("{case_name}/{}/settings-card", pane.title()),
                card,
                viewport,
            ) {
                violations.push(err);
            }

            let title = visual
                .debug_bounds("settings-title")
                .unwrap_or_else(|| panic!("{case_name} {}: settings-title missing", pane.title()));
            if let Err(err) = check_horizontal_containment(
                &format!("{case_name}/{}/settings-title", pane.title()),
                title,
                card,
            ) {
                violations.push(err);
            }

            if let Some(note) = visual.debug_bounds("theme-mode-note")
                && let Err(err) = check_horizontal_containment(
                    &format!("{case_name}/{}/theme-mode-note", pane.title()),
                    note,
                    card,
                )
            {
                violations.push(err);
            }

            let (tree, scale) = handle.with_view(cx, |_, window, _| {
                (window.a11y_tree_for_tests(), window.scale_factor())
            });
            if let Some(update) = tree {
                for (_, node) in &update.nodes {
                    if !(interactive_role(node.role()) || node.supports_action(A11yAction::Click)) {
                        continue;
                    }
                    let Some(rect) = node.bounds() else {
                        continue;
                    };
                    let x0 = rect.x0 as f32 / scale;
                    let y0 = rect.y0 as f32 / scale;
                    let x1 = rect.x1 as f32 / scale;
                    let y1 = rect.y1 as f32 / scale;
                    let node_w = x1 - x0;
                    let node_h = y1 - y0;
                    if node_w <= 0.5 || node_h <= 0.5 {
                        continue;
                    }
                    let bounds = Bounds {
                        origin: point(px(x0), px(y0)),
                        size: size(px(node_w), px(node_h)),
                    };
                    let label = node.label().unwrap_or("<unlabelled>");
                    let container = if f32::from(bounds.left()) >= f32::from(card.left()) - 2.0 {
                        card
                    } else {
                        Bounds {
                            origin: point(px(0.), px(0.)),
                            size: viewport,
                        }
                    };
                    if let Err(err) = check_horizontal_containment(
                        &format!("{case_name}/{}/{:?}:{label}", pane.title(), node.role()),
                        bounds,
                        container,
                    ) {
                        violations.push(err);
                    }
                }
            }

            let (quads, scale) = handle.with_view(cx, |_, window, _| {
                (window.painted_quads(), window.scale_factor())
            });
            let card_right = f32::from(card.right());
            for quad in &quads {
                let q = quad.bounds;
                let m = quad.content_mask.bounds;
                let clipped_left = q.origin.x.0.max(m.origin.x.0) / scale;
                let clipped_right =
                    (q.origin.x.0 + q.size.width.0).min(m.origin.x.0 + m.size.width.0) / scale;
                let clipped_w = clipped_right - clipped_left;
                let unclipped_right = (q.origin.x.0 + q.size.width.0) / scale;
                let unclipped_left = q.origin.x.0 / scale;
                if clipped_w > 1.0
                    && unclipped_left >= f32::from(card.left()) + 2.0
                    && unclipped_right > card_right + 2.0
                {
                    violations.push(format!(
                        "{case_name}/{}: painted quad [{unclipped_left:.1}..{unclipped_right:.1}] overflows settings-card right {card_right:.1}",
                        pane.title()
                    ));
                    break;
                }
            }
        }

        handle.with_view(cx, |_, window, _| window.remove_window());
        cx.run_until_parked();
    }

    assert!(
        violations.is_empty(),
        "Settings bounds/overflow violations:\n{}",
        violations.join("\n")
    );
}

fn add_switcher_icons(host: &MockUiHost, names: &[&str]) {
    let first_profile = host.store().snapshot().profile_order[0].clone();
    host.dispatch(Action::UpdateProfile {
        profile: first_profile,
        patch: ProfilePatch {
            icon: Some(Some("⭐".into())),
            ..ProfilePatch::default()
        },
    });
    for &name in names {
        host.dispatch(Action::CreateProfile {
            name: name.into(),
            color: Some(ProfileColor::Blue),
            icon: Some("🏠".into()),
        });
    }
}

#[gpui::test]
fn profile_icons_stay_put_when_only_one_profile_has_downloads(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        seed_downloads_for_all_profiles(host);
        add_switcher_icons(host, &["Work", "Home", "Gym", "Music", "Travel"]);
    });
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("sidebarWidth", 230.0)
            .set("addressBar", "sidebar"),
    );
    let order = browser.state().profile_order.clone();
    let cells = |cx: &mut TestAppContext| {
        order
            .iter()
            .map(|id| browser.drawn(cx, dot_selector(id)))
            .collect::<Vec<_>>()
    };
    let downloads = browser.drawn(cx, "downloads-button");
    let original = cells(cx);
    assert!(original[0].left() >= downloads.right());
    for cell in &original {
        assert_eq!(
            cell.size.width,
            px(crate::sidebar::footer::SWITCHER_ICON_CELL)
        );
    }
    browser.click(cx, dot_selector(&order[1]));
    assert_eq!(browser.profile(), order[1]);
    assert!(browser.bounds(cx, "downloads-button").is_none());
    assert_eq!(cells(cx), original);

    browser.act(cx, Action::ClearDownloads { window: None });
    let centered = cells(cx);
    assert!(centered[0].left() < original[0].left());
    assert_eq!(
        centered[0].left() + centered[5].right(),
        browser.drawn(cx, "sidebar").center().x * 2.0
    );
}

#[gpui::test]
fn chrome_surfaces_and_narrow_sidebar_never_overflow_or_clip(cx: &mut TestAppContext) {
    let mut violations = Vec::new();
    let sidebar_widths = [160.0_f32, 190.0_f32, 240.0_f32];
    let placements = ["sidebar", "toolbar"];

    for sidebar_w in sidebar_widths {
        for placement in placements {
            let browser = Browser::open_with(cx, |host| {
                host.dispatch(Action::UpdateSettings {
                    patch: SettingsPatch::new()
                        .set("sidebarWidth", f64::from(sidebar_w))
                        .set("addressBar", placement)
                        .set("showSidebarButton", true)
                        .set("interfaceStyle", "classic"),
                    from_sync: false,
                });
                add_switcher_icons(
                    host,
                    &["Work", "Home", "Gym", "Music", "Travel", "Games", "Study"],
                );
                seed_downloads_for_all_profiles(host);
            });
            let visual = browser.visual(cx);
            visual.simulate_resize(size(px(1024.0), px(700.0)));
            visual.run_until_parked();

            let order = browser.state().profile_order.clone();
            assert!(order.len() >= 8);

            for &active_idx in &[0usize, order.len() / 2, order.len() - 1] {
                let active = order[active_idx].clone();
                browser.switch_profile(cx, &active);
                browser.new_tab(cx, "https://example.com/");
                browser.redraw(cx);
                let sidebar = browser
                    .bounds(cx, "sidebar")
                    .unwrap_or_else(|| panic!("sidebar missing at {sidebar_w}pt/{placement}"));
                let actual_w = f32::from(sidebar.size.width);
                assert!(
                    (actual_w - sidebar_w).abs() <= 2.0,
                    "expected sidebar {sidebar_w}pt, got {actual_w}pt"
                );

                let active_selector: &'static str =
                    Box::leak(format!("profile-dot:{active}").into_boxed_str());
                let active_bounds = browser
                    .bounds(cx, active_selector)
                    .unwrap_or_else(|| panic!("active profile dot missing at {sidebar_w}pt"));
                let mut inactive_widths = Vec::new();
                let mut footer_items: Vec<(&str, Bounds<Pixels>)> = Vec::new();
                footer_items.push(("active-profile", active_bounds));

                for id in order.iter().filter(|id| **id != active) {
                    let sel: &'static str = Box::leak(format!("profile-dot:{id}").into_boxed_str());
                    let b = browser
                        .bounds(cx, sel)
                        .unwrap_or_else(|| panic!("inactive profile dot {id} missing"));
                    if let Err(err) = check_horizontal_containment(
                        &format!("sidebar-{sidebar_w}-{placement}/dot:{id}"),
                        b,
                        sidebar,
                    ) {
                        violations.push(err);
                    }
                    inactive_widths.push(f32::from(b.size.width));
                    footer_items.push((sel, b));
                }

                if let Err(err) = check_horizontal_containment(
                    &format!("sidebar-{sidebar_w}-{placement}/active-dot"),
                    active_bounds,
                    sidebar,
                ) {
                    violations.push(err);
                }

                let downloads_in_footer = placement == "sidebar";
                let room = if downloads_in_footer {
                    sidebar_w - crate::sidebar::footer::side_room_beside_downloads()
                } else {
                    sidebar_w - 2.0 * ardia_theme::layout::sidebar::INSET
                };
                if let Err(err) = check_active_switcher_icon(
                    f32::from(active_bounds.size.width),
                    &inactive_widths,
                    room,
                ) {
                    violations.push(format!(
                        "sidebar-{sidebar_w}-{placement}/idx-{active_idx}: {err}"
                    ));
                }

                let dl = browser.bounds(cx, "downloads-button").unwrap_or_else(|| {
                    panic!("downloads-button missing at {sidebar_w}pt/{placement}")
                });
                if let Err(err) = check_horizontal_containment(
                    &format!("sidebar-{sidebar_w}-{placement}/downloads-button"),
                    dl,
                    sidebar,
                ) {
                    violations.push(err);
                }
                if downloads_in_footer {
                    footer_items.push(("downloads-button", dl));
                }

                if let Err(err) = check_non_overlapping_row(&footer_items) {
                    violations.push(format!("sidebar-{sidebar_w}-{placement}/footer: {err}"));
                }

                let mut header_items: Vec<(&str, Bounds<Pixels>)> = Vec::new();
                if placement == "sidebar" {
                    let toggle = browser.bounds(cx, "arc-sidebar-toggle").unwrap_or_else(|| {
                        panic!("arc-sidebar-toggle missing at {sidebar_w}pt/{placement}")
                    });
                    if let Err(err) = check_horizontal_containment(
                        &format!("sidebar-{sidebar_w}-{placement}/arc-sidebar-toggle"),
                        toggle,
                        sidebar,
                    ) {
                        violations.push(err);
                    }
                    header_items.push(("arc-sidebar-toggle", toggle));

                    let (fitting, _) =
                        crate::sidebar::header::nav_buttons_fitting(sidebar_w, true, false);
                    assert!(
                        fitting.contains(&crate::sidebar::header::HeaderButton::Reload),
                        "expected Reload to remain visible at {sidebar_w}pt, got {fitting:?}"
                    );
                    for button in fitting {
                        let sel = match button {
                            crate::sidebar::header::HeaderButton::Back => "arc-back",
                            crate::sidebar::header::HeaderButton::Forward => "arc-forward",
                            crate::sidebar::header::HeaderButton::Reload => "arc-reload",
                        };
                        let b = browser.bounds(cx, sel).unwrap_or_else(|| {
                            panic!("{sel} missing at {sidebar_w}pt/{placement}")
                        });
                        if let Err(err) = check_horizontal_containment(
                            &format!("sidebar-{sidebar_w}-{placement}/{sel}"),
                            b,
                            sidebar,
                        ) {
                            violations.push(err);
                        }
                        header_items.push((sel, b));
                    }

                    let field = browser.bounds(cx, "arc-address").unwrap_or_else(|| {
                        panic!("arc-address missing at {sidebar_w}pt/{placement}")
                    });
                    if let Err(err) = check_horizontal_containment(
                        &format!("sidebar-{sidebar_w}-{placement}/arc-address"),
                        field,
                        sidebar,
                    ) {
                        violations.push(err);
                    }
                } else {
                    let (indicator_sel, indicator) = browser
                        .bounds(cx, "profile-indicator")
                        .map(|b| ("profile-indicator", b))
                        .or_else(|| {
                            browser
                                .bounds(cx, "profile-indicator-icon")
                                .map(|b| ("profile-indicator-icon", b))
                        })
                        .unwrap_or_else(|| {
                            panic!("profile indicator missing at {sidebar_w}pt/{placement}")
                        });
                    if let Err(err) = check_horizontal_containment(
                        &format!("sidebar-{sidebar_w}-{placement}/{indicator_sel}"),
                        indicator,
                        sidebar,
                    ) {
                        violations.push(err);
                    }
                    header_items.push((indicator_sel, indicator));
                    header_items.push(("downloads-button", dl));

                    let toolbar = browser
                        .bounds(cx, "toolbar")
                        .unwrap_or_else(|| panic!("toolbar missing at {sidebar_w}pt/{placement}"));
                    let mut toolbar_items: Vec<(&str, Bounds<Pixels>)> = Vec::new();
                    for sel in [
                        "toolbar-sidebar",
                        "toolbar-back",
                        "toolbar-forward",
                        "toolbar-reload",
                        "url-field",
                    ] {
                        let b = browser.bounds(cx, sel).unwrap_or_else(|| {
                            panic!("{sel} missing at {sidebar_w}pt/{placement}")
                        });
                        if let Err(err) = check_horizontal_containment(
                            &format!("sidebar-{sidebar_w}-{placement}/{sel}"),
                            b,
                            toolbar,
                        ) {
                            violations.push(err);
                        }
                        toolbar_items.push((sel, b));
                    }
                    if let Err(err) = check_non_overlapping_row(&toolbar_items) {
                        violations.push(format!("sidebar-{sidebar_w}-{placement}/toolbar: {err}"));
                    }
                }

                if let Err(err) = check_non_overlapping_row(&header_items) {
                    violations.push(format!("sidebar-{sidebar_w}-{placement}/header: {err}"));
                }
            }

            browser.update(cx, |_, window, _| window.remove_window());
            cx.run_until_parked();
        }
    }

    let strip_browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("tabLayout", "top"),
            from_sync: false,
        });
    });
    for i in 0..8 {
        strip_browser.new_tab(cx, &format!("https://tab{i}.example/"));
    }
    let visual = strip_browser.visual(cx);
    visual.simulate_resize(size(px(900.0), px(640.0)));
    visual.run_until_parked();
    strip_browser.update(cx, |_, window, cx| {
        window.activate_a11y_for_tests();
        window.refresh();
        cx.notify();
    });
    cx.run_until_parked();
    let (strip_tree, strip_scale) = strip_browser.update(cx, |_, window, _| {
        (window.a11y_tree_for_tests(), window.scale_factor())
    });
    if let Some(update) = strip_tree {
        let viewport = size(px(900.0), px(640.0));
        for (_, node) in &update.nodes {
            if !interactive_role(node.role()) {
                continue;
            }
            let Some(rect) = node.bounds() else {
                continue;
            };
            let x0 = rect.x0 as f32 / strip_scale;
            let y0 = rect.y0 as f32 / strip_scale;
            let x1 = rect.x1 as f32 / strip_scale;
            let y1 = rect.y1 as f32 / strip_scale;
            let w = x1 - x0;
            let h = y1 - y0;
            if w <= 0.5 || h <= 0.5 {
                continue;
            }
            let bounds = Bounds {
                origin: point(px(x0), px(y0)),
                size: size(px(w), px(h)),
            };
            if let Err(err) = check_viewport_containment(
                &format!("top-strip/{:?}:{}", node.role(), node.label().unwrap_or("")),
                bounds,
                viewport,
            ) {
                violations.push(err);
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Chrome / narrow sidebar layout violations:\n{}",
        violations.join("\n")
    );
}

#[gpui::test]
fn wcag_contrast_holds_across_light_dark_and_saturated_themes(cx: &mut TestAppContext) {
    let mut violations = Vec::new();

    for app_dark in [false, true] {
        let appearance_name = if app_dark { "dark" } else { "light" };
        let presets = ProfileColor::ALL.into_iter().map(|preset| {
            (
                format!("preset-{preset:?}"),
                Theme::preset(ardia_theme::ThemeFamily::Preset(preset), app_dark),
                false,
            )
        });
        let customs = SATURATED_THEMES.iter().map(|(name, hex, mode)| {
            (
                format!("custom-{name}"),
                Theme::custom(
                    &custom_theme(*hex, mode),
                    ProfileColor::Neutral,
                    app_dark,
                    LookSource::Own,
                    true,
                ),
                true,
            )
        });
        for (name, theme, custom) in presets.chain(customs) {
            let ink = theme.sidebar_ink();
            let secondary = if custom {
                NORMAL_TEXT_CONTRAST
            } else {
                LARGE_UI_CONTRAST
            };
            for (idx, bg) in ink.window_tint.iter().enumerate() {
                let selected = ink.roles.tab_selected.over(bg.opaque());
                let mut roles = vec![
                    (
                        "text_primary",
                        ink.roles.text_primary,
                        *bg,
                        NORMAL_TEXT_CONTRAST,
                    ),
                    ("text_tab", ink.roles.text_tab, *bg, NORMAL_TEXT_CONTRAST),
                    ("text_secondary", ink.roles.text_secondary, *bg, secondary),
                    ("icon", ink.roles.icon, *bg, LARGE_UI_CONTRAST),
                ];
                if custom {
                    roles.extend([
                        (
                            "placeholder",
                            ink.roles.placeholder,
                            *bg,
                            NORMAL_TEXT_CONTRAST,
                        ),
                        (
                            "text_tertiary",
                            ink.roles.text_tertiary,
                            *bg,
                            LARGE_UI_CONTRAST,
                        ),
                        (
                            "row_selected_text",
                            ink.row_selected_text,
                            selected,
                            NORMAL_TEXT_CONTRAST,
                        ),
                    ]);
                }
                for (role, fg, under, min) in roles {
                    if let Err(err) = check_wcag_contrast(
                        &format!("{name}/{appearance_name}/stop-{idx}/{role}"),
                        fg,
                        under,
                        min,
                    ) {
                        violations.push(err);
                    }
                }
            }
        }
    }

    for (appearance_str, window_app) in [
        ("light", WindowAppearance::Light),
        ("dark", WindowAppearance::Dark),
    ] {
        let host = MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://example.com"))
            .expect("main window");
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", appearance_str),
            from_sync: false,
        });
        let state = host.store().snapshot();
        let look = Look::new(&state, "", window_app);
        let bg = hsla_to_rgba(look.p.canvas());
        for (name, fg, min) in [
            (
                "settings.text",
                hsla_to_rgba(look.p.text),
                NORMAL_TEXT_CONTRAST,
            ),
            (
                "settings.text_secondary",
                hsla_to_rgba(look.p.text_secondary),
                LARGE_UI_CONTRAST,
            ),
            (
                "settings.icon",
                hsla_to_rgba(look.p.icon),
                LARGE_UI_CONTRAST,
            ),
        ] {
            if let Err(err) = check_wcag_contrast(&format!("{appearance_str}/{name}"), fg, bg, min)
            {
                violations.push(err);
            }
        }
    }

    for (appearance, (specimen, hex, mode)) in [
        ("dark", SATURATED_THEMES[0]),
        ("dark", SATURATED_THEMES[2]),
        ("dark", SATURATED_THEMES[4]),
        ("light", SATURATED_THEMES[7]),
        ("dark", SATURATED_THEMES[8]),
    ] {
        let browser = Browser::open_with(cx, |host| {
            host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("appearance", appearance)
                    .set("interfaceStyle", "classic")
                    .set("spacesFollowAppearance", false),
                from_sync: false,
            });
            let theme = custom_theme(hex, mode);
            let profiles = host.store().snapshot().profile_order.clone();
            for profile in profiles.iter() {
                host.dispatch(Action::UpdateProfile {
                    profile: profile.clone(),
                    patch: ProfilePatch {
                        theme: Some(Some(Arc::clone(&theme))),
                        ..ProfilePatch::default()
                    },
                });
            }
        });
        let tab = browser.new_tab(cx, "https://contrast.example/docs");
        let second = browser.new_tab(cx, "https://contrast-two.example/page");
        browser.act(
            cx,
            Action::RenameTab {
                tab: tab.clone(),
                title: Some("Active Tab Title".into()),
            },
        );
        browser.act(
            cx,
            Action::RenameTab {
                tab: second,
                title: Some("Inactive Tab Title".into()),
            },
        );
        browser.act(cx, Action::ActivateTab { tab });
        settle_browser(&browser, cx);

        let _ = crate::primitives::fade_label::take_painted_labels();
        let (quads, scale, tint) = cx
            .update_window(browser.handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let quads = window.painted_quads();
                let scale = window.scale_factor();
                (quads, scale, ())
            })
            .map(|(quads, scale, ())| {
                let tint = browser.view(cx, |view| {
                    view.look()
                        .theme
                        .window_tint
                        .first()
                        .copied()
                        .unwrap_or(RgbaColor::BLACK)
                });
                (quads, scale, tint)
            })
            .expect("open");
        let (backdrop, viewport) = browser.update(cx, |view, window, _| {
            (
                view.backdrop().fallback_backdrop(window),
                window.viewport_size(),
            )
        });
        let backdrop = backdrop.expect("a test window paints its own backdrop");
        let viewport = [f32::from(viewport.width), f32::from(viewport.height)];
        let labels = crate::primitives::fade_label::take_painted_labels();
        assert!(
            !labels.is_empty(),
            "{specimen}/{appearance}: sidebar painted tab labels"
        );
        for (idx, (bounds, fg_hsla)) in labels.into_iter().enumerate() {
            let fg = hsla_to_rgba(fg_hsla);
            let center = bounds.center();
            let under = backdrop.color_at([f32::from(center.x), f32::from(center.y)], viewport);
            let under = RgbaColor::new(under.r, under.g, under.b, 1.0);
            let bg = effective_background_at(bounds, &quads, scale, under);
            let modeled = effective_background_at(bounds, &quads, scale, tint);
            if let Err(err) = check_wcag_contrast(
                &format!("modeled-{specimen}/{appearance}/label-{idx}"),
                fg,
                modeled,
                NORMAL_TEXT_CONTRAST,
            ) {
                violations.push(err);
            }
            if let Err(err) = check_wcag_contrast(
                &format!("rendered-{specimen}/{appearance}/label-{idx}"),
                fg,
                bg,
                NORMAL_TEXT_CONTRAST,
            ) {
                violations.push(err);
            }
        }

        browser.update(cx, |_, window, _| window.remove_window());
        cx.run_until_parked();
    }

    assert!(
        violations.is_empty(),
        "WCAG contrast violations:\n{}",
        violations.join("\n")
    );
}

#[gpui::test]
fn the_app_icon_picker_says_so_when_the_desktop_keeps_its_own_window_icon(cx: &mut TestAppContext) {
    let (host, handle) = open_settings_at(cx, 820.0, 640.0, "light", None);
    let note_shown = |cx: &mut TestAppContext| {
        handle.with_view(cx, |view, window, cx| {
            view.select(Pane::Appearance, cx);
            window.refresh();
            cx.notify();
        });
        cx.run_until_parked();
        let _ = draw_and_measure_primitives(cx, handle.into());
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        let drawn = (
            visual.debug_bounds("app-icon:icon-0").is_some(),
            visual.debug_bounds("app-icon-note").is_some(),
        );
        let tree = handle
            .with_view(cx, |_, window, _| window.a11y_tree_for_tests())
            .expect("a11y tree");
        let read_out = tree.nodes.iter().any(|(_, node)| {
            node.role() == Role::Label
                && node.label() == Some("Ardia can't change its window icon on this desktop yet.")
        });
        (drawn.0, drawn.1, read_out)
    };
    assert_eq!(note_shown(cx), (true, false, false));
    host.stage(|staged| {
        staged.app_icon_note = Some("Ardia can't change its window icon on this desktop yet.");
    });
    assert_eq!(note_shown(cx), (true, true, true));
}

#[gpui::test]
fn onboarding_app_icon_row_keeps_its_title_and_every_icon_inside_the_card(cx: &mut TestAppContext) {
    let (host, handle) = onboarding_scenes::onboarding_window(cx);
    let icons = stage_rich_app_icons(&host, 14);
    onboarding_scenes::show_question(cx, handle, QuestionId::LookMore);
    let _ = draw_and_measure_primitives(cx, handle.into());
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let bounds = |visual: &mut VisualTestContext, selector: &str| {
        visual
            .update(|window, _| window.debug_bounds(selector))
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    };
    let card = bounds(&mut visual, "onboarding-app-icon");
    let title = bounds(&mut visual, "onboarding-app-icon:title");
    let bar_title = bounds(&mut visual, "onboarding-bookmarks-bar:title");
    let bar_choice = bounds(&mut visual, "onboarding-bookmarks-bar:0");
    let mut violations = Vec::new();
    if title.size.height > bar_title.size.height + px(BOUNDS_TOLERANCE) {
        violations.push(format!(
            "App icon title wraps: {:?} tall against one line of {:?}",
            title.size, bar_title.size
        ));
    }
    if let Err(err) = check_horizontal_containment("App icon title", title, card) {
        violations.push(err);
    }
    for index in 0..icons.len() {
        let label = format!("onboarding-app-icon:{index}");
        let icon = bounds(&mut visual, &label);
        if let Err(err) = check_horizontal_containment(&label, icon, card) {
            violations.push(err);
        }
        if icon.top() < card.top() - px(BOUNDS_TOLERANCE)
            || icon.bottom() > card.bottom() + px(BOUNDS_TOLERANCE)
        {
            violations.push(format!("{label}: {icon:?} spills out of the card {card:?}"));
        }
    }
    let bar_title_middle = f32::from(bar_title.center().y);
    let bar_choice_middle = f32::from(bar_choice.center().y);
    if (bar_title_middle - bar_choice_middle).abs() > BOUNDS_TOLERANCE
        || bar_choice.left() < bar_title.right()
    {
        violations.push(format!(
            "Bookmarks bar title {bar_title:?} and choices {bar_choice:?} left one shared line"
        ));
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[gpui::test]
fn hover_sweeps_trigger_zero_repeated_image_decodes_and_bounded_primitives(
    cx: &mut TestAppContext,
) {
    let (_host, handle) = open_settings_at(cx, 820.0, 640.0, "light", None);
    handle.with_view(cx, |view, window, cx| {
        view.select(Pane::Appearance, cx);
        window.refresh();
        cx.notify();
    });
    cx.run_until_parked();

    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let baseline = draw_and_measure_primitives(cx, handle.into());
    visual.run_until_parked();
    let _ = draw_and_measure_primitives(cx, handle.into());

    let mut targets = Vec::new();
    for idx in 0..14 {
        let sel: &'static str = Box::leak(format!("app-icon:icon-{idx}").into_boxed_str());
        if let Some(bounds) = visual.debug_bounds(sel) {
            targets.push(bounds.center());
        }
    }
    assert!(
        targets.len() >= 10,
        "App Icon Picker grid rendered {} icons, expected >= 10",
        targets.len()
    );

    for pane in [Pane::General, Pane::Profiles, Pane::Tabs, Pane::Appearance] {
        let sel: &'static str =
            Box::leak(format!("settings-pane:{}", pane.title()).into_boxed_str());
        let bounds = visual
            .debug_bounds(sel)
            .unwrap_or_else(|| panic!("{sel} missing"));
        targets.push(bounds.center());
    }

    let loads_before = handle.with_view(cx, |_, window, _| window.pending_asset_loads());
    let mut peak = baseline;
    let mut first_pass_peak = 0usize;
    let mut last_pass_peak = 0usize;

    for pass in 0..3 {
        let mut pass_peak = 0usize;
        for &pos in &targets {
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            visual.simulate_mouse_move(pos, None, Modifiers::none());
            visual.run_until_parked();
            let count = draw_and_measure_primitives(cx, handle.into());
            pass_peak = pass_peak.max(count);
            peak = peak.max(count);
        }
        if pass == 0 {
            first_pass_peak = pass_peak;
        }
        last_pass_peak = pass_peak;
    }

    let loads_after = handle.with_view(cx, |_, window, _| window.pending_asset_loads());
    check_hover_decode_budget(
        "settings-app-icon-picker",
        loads_before,
        loads_after,
        baseline,
        peak,
    )
    .expect("app icon picker hover budget");
    assert!(
        last_pass_peak <= first_pass_peak + 16,
        "settings hover sweep primitives drifted from {first_pass_peak} to {last_pass_peak}"
    );

    handle.with_view(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();

    let browser = Browser::open(cx);
    let mut tabs = Vec::new();
    for i in 0..8 {
        let favicon_url = format!("https://site{i}.example/favicon.png");
        browser.host.set_favicon_image(
            &favicon_url,
            crate::primitives::favicon::favicon_from_rgba(patterned_image(
                64,
                (i * 29) as u8,
                120,
                200,
            )),
        );
        let tab = browser.new_tab(cx, &format!("https://site{i}.example/"));
        browser.update_page(
            cx,
            &tab,
            ardia_state::PageUpdate {
                favicon: Some(Some(favicon_url)),
                title: Some(format!("Tab {i}")),
                ..Default::default()
            },
        );
        if i == 0 {
            browser.set_pin(cx, &tab, Some(TabPin::TILE));
        }
        tabs.push(tab);
    }
    settle_browser(&browser, cx);
    let sidebar_baseline = draw_and_measure_primitives(cx, browser.handle.into());
    cx.run_until_parked();
    let _ = draw_and_measure_primitives(cx, browser.handle.into());

    let mut row_centers = Vec::new();
    for tab in &tabs[1..] {
        if let Some(bounds) = browser.bounds(cx, tab_row_selector(tab)) {
            row_centers.push(bounds.center());
        }
    }
    assert!(
        row_centers.len() >= 5,
        "sidebar rendered {} rows, expected >= 5",
        row_centers.len()
    );

    let sidebar_loads_before = browser.update(cx, |_, window, _| window.pending_asset_loads());
    let mut sidebar_peak = sidebar_baseline;
    for _ in 0..3 {
        for &pos in &row_centers {
            let mut visual = browser.visual(cx);
            visual.simulate_mouse_move(pos, None, Modifiers::none());
            visual.run_until_parked();
            let count = draw_and_measure_primitives(cx, browser.handle.into());
            sidebar_peak = sidebar_peak.max(count);
        }
    }
    let sidebar_loads_after = browser.update(cx, |_, window, _| window.pending_asset_loads());
    check_hover_decode_budget(
        "sidebar-rows",
        sidebar_loads_before,
        sidebar_loads_after,
        sidebar_baseline,
        sidebar_peak,
    )
    .expect("sidebar hover budget");

    browser.update(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();
}
