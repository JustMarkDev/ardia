mod command_bar;
mod containers;
mod copy_url;
mod design_review;
mod drag_and_drop;
mod edge_reveal;
mod favicons;
mod fixtures;
mod golden;
mod handoff;
mod input;
mod link_drop;
mod little_ardia;
mod media_pill;
mod overlay_stage;
mod plugin_tabs;
mod plugins;
mod settings;
mod sidebar;
mod sidebar_text;
mod site_controls;
mod splits;
mod tab_hover;
mod tab_motion;
mod tab_status;
mod theme_ink;
mod top_apps;

use fixtures::*;
use input::*;
use std::path::PathBuf;
use std::sync::Arc;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab, TabId, WindowId};
use gpui::{
    AnyWindowHandle, HeadlessAppContext, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point,
};

use ardia_ui::mock::MockUiHost;
use ardia_ui::pages::bookmarks::edits;
use ardia_ui::settings::rows::Pane;
use ardia_ui::{OpenWindowTarget, UiHost, bind_global_keybindings, open_browser_window};

fn headless() -> HeadlessAppContext {
    ardia_ui::sidebar::motion_clock::step_by_hand();
    let platform = gpui_platform::current_platform(true);
    let mut cx = HeadlessAppContext::with_platform(
        platform.text_system(),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.text_system()
        .add_fonts(golden::fonts())
        .expect("the bundled fonts load");
    cx.update(bind_global_keybindings);
    cx
}

fn shots_dir() -> PathBuf {
    let dir =
        PathBuf::from(std::env::var("ARDIA_SHOTS").unwrap_or_else(|_| "/tmp/ardia-shots".into()));
    std::fs::create_dir_all(&dir).expect("the shots folder");
    dir
}

fn shot_label() -> String {
    std::env::var("ARDIA_SHOT_LABEL").unwrap_or_else(|_| "now".into())
}

const FRAME: std::time::Duration = std::time::Duration::from_micros(16_667);

struct Shot {
    cx: HeadlessAppContext,
    host: Arc<MockUiHost>,
    window: WindowId,
    handle: AnyWindowHandle,
}

impl Shot {
    fn open(prepare: impl FnOnce(&MockUiHost, &WindowId)) -> Shot {
        let mut shot = Shot::open_unsettled(prepare);
        shot.settle();
        shot
    }

    fn open_unsettled(prepare: impl FnOnce(&MockUiHost, &WindowId)) -> Shot {
        let cx = headless();
        let host = MockUiHost::fresh();
        let window = host
            .open_window(WindowKind::Main, Some("https://example.com/docs/start"))
            .expect("a window");
        prepare(&host, &window);
        Shot::show(cx, host, window)
    }

    fn relaunched(self) -> Shot {
        let doc = self
            .host
            .store()
            .snapshot()
            .to_session_value()
            .as_object()
            .cloned()
            .expect("a session object");
        let (session, _) = ardia_state::persistence::session::session_from_doc(
            doc,
            ardia_state::persistence::session::LoadOptions::default(),
        );
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(session, ardia_state::store::now_ms()),
            ardia_state::ids::IdGen::with_launch("relaunch"),
        ));
        let Shot {
            mut cx,
            window,
            handle,
            ..
        } = self;
        cx.update_window(handle, |_, window, _| window.remove_window())
            .expect("the old window closes");
        cx.run_until_parked();
        let mut shot = Shot::show(cx, MockUiHost::new(store), window);
        shot.settle();
        shot
    }

    fn show(mut cx: HeadlessAppContext, host: Arc<MockUiHost>, window: WindowId) -> Shot {
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                open_browser_window(
                    shared,
                    OpenWindowTarget {
                        window_id: window.clone(),
                        ..OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("the window opens");
        Shot {
            cx,
            host,
            window,
            handle,
        }
    }

    fn settings(pane: Pane, patch: SettingsPatch, prepare: impl FnOnce(&MockUiHost)) -> Shot {
        let mut shot = Shot::settings_unsettled(pane, patch, prepare);
        shot.settle();
        shot
    }

    fn settings_unsettled(
        pane: Pane,
        patch: SettingsPatch,
        prepare: impl FnOnce(&MockUiHost),
    ) -> Shot {
        let mut cx = headless();
        let host = MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://example.com/docs/start"))
            .expect("a window");
        host.dispatch(Action::UpdateSettings {
            patch,
            from_sync: false,
        });
        prepare(&host);
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                ardia_ui::settings::request_pane(pane, cx);
                ardia_ui::open_settings_window(shared, cx)
            })
            .expect("settings open");
        Shot {
            cx,
            host,
            window: WindowId::new("settings"),
            handle,
        }
    }

    fn settle(&mut self) {
        for _ in 0..30 {
            self.cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(16));
            ardia_ui::sidebar::motion_clock::advance(FRAME);
            self.cx
                .update_window(self.handle, |_, window, _| window.refresh())
                .expect("the window is open");
        }
        self.cx.run_until_parked();
    }

    fn act(&mut self, action: Action) {
        self.host.dispatch(action);
        self.settle();
    }

    fn pointer(&mut self, at: Point<Pixels>) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: at,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })
            .expect("the window is open");
        self.settle();
    }

    fn capture(&mut self) -> (image::RgbaImage, f32) {
        let image = self
            .cx
            .capture_screenshot(self.handle)
            .expect("an offscreen render");
        let scale = image.width() as f32
            / self
                .cx
                .update_window(self.handle, |_, window, _| {
                    f32::from(window.viewport_size().width)
                })
                .expect("the window is open");
        (image, scale)
    }

    fn save(&mut self, name: &str, top: u32, height: u32) {
        let (image, scale) = self.capture();
        let y = (top as f32 * scale) as u32;
        let h = ((height as f32 * scale) as u32).min(image.height() - y);
        let crop = image::imageops::crop_imm(&image, 0, y, image.width(), h).to_image();
        let dir = shots_dir();
        let label = shot_label();
        let path = dir.join(format!("{name}-{label}.png"));
        crop.save(&path).expect("the png is written");
        eprintln!("wrote {}", path.display());
    }

    fn redraw(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, _| window.refresh())
            .expect("the window is open");
        self.cx.run_until_parked();
    }

    fn film_frame(&mut self, name: &str, n: usize, width: u32, height: u32) {
        self.redraw();
        let (image, scale) = self.capture();
        let w = ((width as f32 * scale) as u32).min(image.width());
        let h = ((height as f32 * scale) as u32).min(image.height());
        let crop = image::imageops::crop_imm(&image, 0, 0, w, h).to_image();
        let dir = shots_dir();
        let label = shot_label();
        let path = dir.join(format!("{name}-{label}-{n:02}.png"));
        crop.save(&path).expect("the png is written");
    }
}

struct Film {
    name: &'static str,
    lead: Option<Action>,
    act: Action,
    frames: usize,
    width: u32,
    height: u32,
}

fn roll(shot: &mut Shot, film: Film) {
    for _ in 0..15 {
        ardia_ui::sidebar::motion_clock::advance(FRAME);
        shot.film_frame(film.name, 0, film.width, film.height);
    }
    if let Some(lead) = film.lead {
        shot.host.dispatch(lead);
        for _ in 0..3 {
            ardia_ui::sidebar::motion_clock::advance(FRAME);
            shot.film_frame(film.name, 0, film.width, film.height);
        }
    }
    shot.host.dispatch(film.act);
    for n in 1..=film.frames {
        shot.film_frame(film.name, n, film.width, film.height);
        ardia_ui::sidebar::motion_clock::advance(FRAME);
    }
}

pub fn main() {
    if let Ok(mode) = std::env::var("ARDIA_GOLDENS") {
        golden::run(&mode);
        return;
    }
    if std::env::var_os("ARDIA_SHOTS").is_none() {
        let hint = "shots rendered nothing: set ARDIA_GOLDENS=check to compare the reference images, or ARDIA_SHOTS=<dir> and ARDIA_SHOT_LABEL=<label> to render the scenes";
        assert!(std::env::var_os("CI").is_none(), "{hint}");
        eprintln!("{hint}");
        return;
    }
    let films: &[(&str, fn())] = &[
        ("design-review", design_review::shoot),
        (
            "favicon-contrast",
            favicons::shoot_favicon_contrast_on_dark_and_tinted_sidebars,
        ),
        (
            "sidebar-link-drop",
            link_drop::shoot_a_link_dropped_on_the_sidebar,
        ),
        ("chrome-file-drop", link_drop::film_files_dropped_on_chrome),
        (
            "sidebar-link-drop-folders",
            link_drop::shoot_link_drops_on_folders_and_dividers,
        ),
        ("sidebar-text-size", sidebar_text::film_sidebar_text_sizes),
        (
            "little-ardia-app-link",
            little_ardia::film_an_app_link_prompt_in_little_ardia,
        ),
        (
            "settings-languages",
            settings::shoot_settings_in_each_language,
        ),
        (
            "new-tab-command-bar-settings",
            settings::shoot_new_tab_command_bar,
        ),
        (
            "browser-languages",
            settings::shoot_the_browser_window_in_each_language,
        ),
        (
            "sidebar-grain",
            sidebar::shoot_the_sidebar_grain_without_native_materials,
        ),
        (
            "plugin-chrome",
            plugins::shoot_plugin_chrome_slots_and_docks,
        ),
        (
            "plugin-command-bar",
            command_bar::film_a_plugin_command_from_the_command_bar,
        ),
        (
            "late-engine-reply",
            command_bar::film_a_late_engine_reply_under_a_title_match,
        ),
        ("plugin-tab-faces", plugin_tabs::shoot_plugin_tab_faces),
        (
            "plugin-sidebar-footer",
            plugins::shoot_a_plugin_in_the_sidebar_footer,
        ),
        (
            "site-auto-pip",
            site_controls::shoot_automatic_picture_in_picture_in_site_controls,
        ),
        (
            "sleeping-tabs",
            tab_status::shoot_sleeping_and_live_tabs_side_by_side,
        ),
        (
            "copy-url-hint",
            copy_url::shoot_the_copy_url_hint_after_copying_the_address,
        ),
        (
            "copy-url-hint-film",
            copy_url::film_the_copy_url_hint_arriving,
        ),
        ("tab-speakers", tab_status::shoot_tab_speakers),
        ("nested-fold", tab_motion::film_nested_fold),
        (
            "share-native-picker",
            site_controls::shoot_the_share_sheet_with_and_without_the_native_picker,
        ),
        (
            "settings-auto-hide",
            settings::shoot_the_auto_hide_tabs_row_in_settings,
        ),
        (
            "settings-open-links-in-apps",
            settings::shoot_the_open_links_in_apps_row_in_settings,
        ),
        (
            "settings-save-passwords",
            settings::shoot_the_save_passwords_note_in_settings,
        ),
        (
            "settings-theme-hex",
            settings::shoot_the_theme_editor_hex_field_in_settings,
        ),
        ("settings-plugins", plugins::shoot_the_plugins_settings),
        ("control-pill", plugins::shoot_the_control_pill),
        ("tab-containers", containers::shoot_tab_containers),
        (
            "new-tab-insert",
            tab_motion::film_a_new_tab_opening_next_to_the_current_one,
        ),
        (
            "new-tab-end",
            tab_motion::film_a_new_tab_opening_above_the_new_tab_row,
        ),
        (
            "fold-after-new-tab",
            tab_motion::film_a_group_folding_right_after_a_new_tab,
        ),
        (
            "fold-holding-active",
            tab_motion::film_folding_a_group_holding_the_active_tab,
        ),
        (
            "unfold-holding-active",
            tab_motion::film_unfolding_a_group_holding_the_active_tab,
        ),
        (
            "fold-active-outside",
            tab_motion::film_folding_a_group_with_the_active_tab_outside,
        ),
        ("sidebar-close", edge_reveal::film_the_sidebar_closing),
        (
            "full-screen-edge-sidebar",
            edge_reveal::shoot_the_full_screen_edge_sidebar_dismissed,
        ),
        (
            "space-switch-top-apps",
            tab_motion::film_a_space_switch_between_top_apps_and_none,
        ),
        ("hold-on-tab", drag_and_drop::film_holding_a_tab_on_another),
        (
            "drop-under-pinned-group",
            drag_and_drop::film_a_row_dropped_under_a_pinned_group,
        ),
        ("split-pane-reorder", splits::film_a_split_pane_reordered),
        ("split-pane-drag-out", splits::film_a_split_pane_dragged_out),
        (
            "tab-switcher-split",
            splits::shoot_the_tab_switcher_over_a_split,
        ),
        ("split-top-apps", splits::shoot_split_top_apps),
        (
            "pinned-folder-open",
            drag_and_drop::film_a_pinned_folder_opening,
        ),
        (
            "live-folder-cross-section-stack",
            drag_and_drop::film_a_cross_section_stack_in_a_live_folder,
        ),
        ("top-app-sign-in", top_apps::film_a_top_app_sent_to_sign_in),
        (
            "top-app-letter-sign-in",
            top_apps::film_a_letter_top_app_sent_to_sign_in,
        ),
        (
            "top-app-split",
            splits::film_a_top_app_dragged_into_split_view,
        ),
        (
            "top-app-sidebar-split",
            splits::film_a_top_app_held_on_a_sidebar_tab,
        ),
        (
            "nested-group",
            drag_and_drop::shoot_grouping_across_a_nested_group,
        ),
        ("restore-layout", splits::shoot_a_saved_layout_put_back),
        (
            "rapid-close-rename",
            sidebar::film_rapid_closes_landing_on_the_next_row,
        ),
        (
            "selected-row-dark-green",
            sidebar::shoot_the_selected_row_resting_and_lifted_in_dark_green,
        ),
        ("tab-hover-cards", tab_hover::shoot_the_tab_hover_cards),
        (
            "theme-menu-hover",
            theme_ink::film_menu_hover_under_a_theme_file,
        ),
        (
            "theme-find",
            theme_ink::film_little_ardia_find_under_a_theme_file,
        ),
        ("handoff-card", handoff::shoot_the_handoff_card),
        ("handoff-pill", handoff::shoot_the_handoff_pill),
        ("agent-mark", handoff::shoot_the_agent_mark),
        (
            "sidebar-theme-width-reset",
            sidebar::shoot_the_sidebar_edge_double_clicked_under_a_theme_width,
        ),
        (
            "arc-scrolled-hidden-field",
            sidebar::shoot_a_scrolled_arc_sidebar_with_its_field_hidden,
        ),
        (
            "sidebar-field-path",
            sidebar::shoot_the_sidebar_field_revealing_a_path,
        ),
        ("sidebar-media-card", sidebar::shoot_the_sidebar_media_card),
        (
            "media-pill",
            media_pill::film_the_media_players_volume_pill_pip_and_artwork_corners,
        ),
        ("bulk-sleep-menus", tab_status::shoot_bulk_sleep_tab_menus),
        (
            "selected-pill-swipe",
            sidebar::film_the_selected_row_pill_through_a_held_space_swipe,
        ),
        (
            "mute-relaunch",
            tab_status::shoot_mute_tab_and_mute_site_after_a_relaunch,
        ),
        (
            "adaptive-dark-site-controls",
            site_controls::shoot_adaptive_dark_mode_in_site_controls,
        ),
        (
            "adaptive-dark-settings",
            site_controls::shoot_adaptive_dark_mode_in_appearance_settings,
        ),
        (
            "address-bar-pencil-site-controls",
            site_controls::shoot_the_address_bar_pencil_in_site_controls,
        ),
        (
            "address-bar-action-settings",
            site_controls::shoot_the_address_bar_action_row_in_appearance_settings,
        ),
        (
            "extension-popup",
            site_controls::shoot_an_extension_popup_before_its_page_paints,
        ),
        (
            "import-missing-data",
            settings::shoot_the_import_window_for_a_browser_without_data,
        ),
        (
            "on-launch-settings",
            settings::shoot_the_on_launch_choices_in_settings,
        ),
        (
            "look-previews",
            settings::shoot_the_look_previews_per_profile_color,
        ),
        ("pip-caption-settings", settings::shoot_pip_caption_settings),
        (
            "launch-tabs-unloaded",
            settings::shoot_a_launch_with_tabs_kept_unloaded,
        ),
        (
            "classic-tabs-toggle",
            edge_reveal::film_classic_tabs_hiding_and_showing,
        ),
        (
            "classic-strip-peek",
            edge_reveal::film_the_classic_strip_peeking_from_the_top_edge,
        ),
        ("overlay-top", overlay_stage::shoot_the_top_corner_overlays),
        ("overlay-centre", overlay_stage::shoot_the_centred_overlays),
        (
            "overlay-film",
            overlay_stage::film_overlays_arriving_and_leaving,
        ),
        (
            "overlay-split-film",
            overlay_stage::film_handoffs_in_both_split_panes,
        ),
        (
            "middle-click-autoscroll-settings",
            settings::shoot_middle_click_autoscroll_in_settings,
        ),
    ];
    if let Ok(only) = std::env::var("ARDIA_SHOT_ONLY") {
        for &(name, film) in films {
            if only.split(',').any(|o| o == name) {
                film();
            }
        }
        return;
    }
    tab_hover::shoot_a_hovered_strip_tab();
    tab_hover::shoot_the_bookmarks_bar_on_a_light_site_in_a_dark_window();
    for &(_, film) in films {
        film();
    }
}
