#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(target_os = "macos")]
mod macos {
    mod layout_cycle;
    mod native_hits;

    use gpui::{
        BackdropAppearance, BackdropGradient, BackdropGradients, BackdropLayerSpec, Bounds,
        ContentMask, Context, DispatchEventResult, ExternalWindowHandle, HitboxId, Hsla,
        IntoElement, LiquidGlassRegion, LiquidGlassStyle, NativeViewId, PaintNativeView, Platform,
        PlatformInput, PlatformWindow, Render, ScaledPixels, Scene, VisualEffectBlending,
        VisualEffectLayers, VisualEffectMaterial, VisualEffectRegion, VisualEffectState, Window,
        WindowBackgroundAppearance, WindowHandle, WindowId, WindowKind, WindowParams, div, point,
        px, size,
    };
    use gpui_macos::MacPlatform;
    use gpui_platform::macos_hosted_window;
    use objc2::{
        class, msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
        sel,
    };
    use raw_window_handle::RawWindowHandle;
    use std::{
        cell::{Cell, RefCell},
        ffi::{CStr, c_char, c_void},
        ptr::{self, NonNull},
        rc::Rc,
        sync::OnceLock,
    };

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }

    unsafe impl objc2::Encode for Rect {
        const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
            "CGRect",
            &[
                objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
                objc2::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
            ],
        );
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    unsafe impl objc2::Encode for Point {
        const ENCODING: objc2::Encoding =
            objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    thread_local! {
        static PAGE_KEYS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static DRAG_PASTEBOARD: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
        static PAGE_DROPS: Cell<usize> = const { Cell::new(0) };
        static PAGE_GESTURES: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        static SHEET_END_HOOK: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
        static TEST_FULLSCREEN: Cell<bool> = const { Cell::new(false) };
    }

    pub fn run() {
        let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let host_delegate: Retained<AnyObject> = unsafe { msg_send![class!(NSObject), new] };
        unsafe {
            let _: () = msg_send![app, setDelegate: &*host_delegate];
        }
        if std::env::args().any(|arg| arg == "--keyboard") {
            keyboard_checks();
            println!("attached_macos: keyboard checks passed");
            return;
        }
        if std::env::args().any(|arg| arg == "--refused-link") {
            a_first_frame_whose_link_cannot_start_is_served_when_its_drawable_lands();
            return;
        }
        if std::env::args().any(|arg| arg == "--cv-display-link") {
            cv_display_link_fallback_renders_and_handles_occlusion();
            a_frame_moves_the_traffic_lights_as_it_presents(113);
            return;
        }
        if std::env::args().any(|arg| arg == "--display-link-close") {
            hosted_window_will_close_stops_display_link_immediately();
            return;
        }
        if std::env::args().any(|arg| arg == "--material-onset") {
            material_motion_submits_on_the_first_display_link_callback();
            return;
        }
        if std::env::args().any(|arg| arg == "--parked-pages") {
            a_parked_unseen_window_keeps_placing_its_pages();
            println!("attached_macos: parked pages placed");
            return;
        }
        if std::env::args().any(|arg| arg == "--layout-cycle") {
            layout_cycle::run();
            a11y_window_teardown_preserves_kvo_observers();
            windows_keep_key_appearance_while_the_app_is_inactive();
            appearance_change_defers_callback_and_coalesces_repeated_notices();
            resize_places_traffic_lights_before_the_pass_commits();
            appkit_retiling_the_titlebar_leaves_the_traffic_lights_placed();
            traffic_lights_hold_still_while_a_sheet_is_attached();
            a_hosted_window_dropped_during_a_sheet_gives_the_host_its_buttons_back_after_it();
            own_window_presents_material_changes_with_the_transaction();
            moving_chrome_uses_one_presentation_clock();
            a_draw_while_its_drawable_is_still_being_fetched_draws_nothing_until_it_lands();
            own_window_presents_native_view_motion_with_the_transaction();
            classic_window_glass_pins_its_window_side_until_the_next_frame();
            own_window_presents_each_layout_with_its_frame_behind_a_stalled_gpu();
            hosted_window_presents_pinches_over_the_page_beneath_like_its_own();
            a_deferred_gesture_frame_looks_for_the_pointer_as_it_presents();
            println!("Resize, pinch, swipe and deferred Metal presentation passed");
            return;
        }
        if std::env::args().any(|arg| arg == "--fullscreen-backdrop") {
            a_native_fullscreen_window_uses_an_opaque_backdrop();
            a_native_fullscreen_window_keeps_behind_window_effects_opaque();
            a_hosted_window_updates_its_backdrop_on_fullscreen_notifications();
            return;
        }
        if let Some(films) = std::env::args()
            .find_map(|arg| arg.strip_prefix(FILM_HIDDEN_ARG).map(|films| films == "on"))
        {
            for (tap, deep_color) in [(0, false), (1, true)] {
                a_hidden_window_runs_its_display_link_only_when_filmed(films, tap, deep_color);
            }
            return;
        }
        if let Some(shown) =
            std::env::var(VISIBLE_FADE_ENV)
                .ok()
                .and_then(|mode| match mode.as_str() {
                    "1" => Some(true),
                    "dry" => Some(false),
                    _ => None,
                })
        {
            if a_sliding_fade_never_presents_through_the_display_link(shown) {
                eprintln!("attached_macos: sliding fade check passed (window shown: {shown})");
            }
            return;
        }
        if std::env::args().any(|arg| arg == "--native-hits") {
            native_hits::run();
            return;
        }
        std::thread::scope(|scope| {
            scope.spawn(the_frame_tap_films_hidden_windows_only_when_switched_on);
            layout_observation_hooks_appkits_crash_handler();
            attached_launch_leaves_the_host_application_alone(app, &host_delegate);
            a11y_window_teardown_preserves_kvo_observers();
            layout_cycle::run();
            appearance_change_defers_traffic_light_layout();
            appearance_change_defers_callback_and_coalesces_repeated_notices();
            resize_places_traffic_lights_before_the_pass_commits();
            appkit_retiling_the_titlebar_leaves_the_traffic_lights_placed();
            traffic_lights_hold_still_while_a_sheet_is_attached();
            a_hosted_window_dropped_during_a_sheet_gives_the_host_its_buttons_back_after_it();
        });
        a_frame_moves_the_traffic_lights_as_it_presents(112);
        attached_application_runs_embedded();
        windows_keep_key_appearance_while_the_app_is_inactive();
        hosted_window_composites_glass_in_paint_order();
        hosted_window_stacks_a_fading_material_between_the_page_and_glass();
        native_hits::run();
        hosted_window_routes_input_through_its_host();
        hosted_window_forwards_drags_to_the_page_beneath();
        hosted_window_drags_text_and_files_out();
        hosted_window_hears_pinches_over_the_page_beneath();
        hosted_window_keeps_gestures_it_handles_from_the_page_beneath();
        hosted_window_presents_pinches_over_the_page_beneath_like_its_own();
        a_gesture_delivered_during_dispatch_is_dropped_without_deadlock();
        hosted_window_scales_and_fades_the_page_beneath();
        hosted_window_leaves_a_full_screen_page_to_its_window();
        a_native_fullscreen_window_uses_an_opaque_backdrop();
        a_native_fullscreen_window_keeps_behind_window_effects_opaque();
        a_hosted_window_updates_its_backdrop_on_fullscreen_notifications();
        a_full_screen_page_moved_to_another_window_moves_its_placeholder_registration();
        hosted_window_can_be_replaced_at_once();
        hosted_window_will_close_stops_display_link_immediately();
        let fallback = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--cv-display-link")
            .env("ARDIA_GPUI_METAL_DISPLAY_LINK", "0")
            .env_remove("ARDIA_FRAME_TAP")
            .status()
            .expect("the CVDisplayLink check runs");
        assert!(fallback.success());
        a_hidden_first_frame_stays_quiet_after_its_drawable_lands();
        let shown = std::env::temp_dir().join(format!("gpui-refused-link-{}", std::process::id()));
        let refused = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--refused-link")
            .env("ARDIA_FRAME_TAP", &shown)
            .env("ARDIA_BACKGROUND", "1")
            .status()
            .expect("the refused-link check runs");
        let _ = std::fs::remove_dir_all(&shown);
        assert!(refused.success());
        own_window_tears_down_with_its_glass();
        own_window_presents_material_changes_with_the_transaction();
        moving_chrome_uses_one_presentation_clock();
        a_draw_while_its_drawable_is_still_being_fetched_draws_nothing_until_it_lands();
        own_window_presents_native_view_motion_with_the_transaction();
        own_window_shows_fading_materials_at_their_own_alpha();
        own_window_fades_a_material_and_its_content_as_one_layer();
        an_unfocused_dark_window_hides_what_is_behind_it();
        a_bare_system_region_follows_its_window_into_dark_without_a_redraw();
        classic_window_glass_pins_its_window_side_until_the_next_frame();
        a_frame_without_the_fade_hides_its_layer_while_a_later_fade_waits();
        own_window_keeps_material_changes_for_the_frame_that_presents_them();
        material_motion_submits_on_the_first_display_link_callback();
        a_parked_window_awaits_no_presentation();
        a_parked_unseen_window_keeps_placing_its_pages();
        own_window_presents_each_layout_with_its_frame_behind_a_stalled_gpu();
        a_closed_window_presents_nothing_its_stalled_gpu_schedules_later();
        a_natively_closed_window_presents_nothing_its_stalled_gpu_schedules_later();
        a_closed_host_presents_nothing_its_stalled_gpu_schedules_later();
        a_deferred_frame_sets_the_layer_opacity_as_it_presents();
        a_page_wakes_behind_the_shown_page_while_frames_wait_for_the_gpu();
        a_woken_page_stays_warming_over_queued_frames_that_showed_it();
        a_deferred_gesture_frame_looks_for_the_pointer_as_it_presents();
        own_window_renders_its_last_scene_to_an_image();
        own_deep_color_window_draws_half_floats_without_edr();
        keyboard_checks();
        html_only_clipboard_reads_as_plain_text_on_the_main_thread();
        println!("attached_macos: all checks passed");
    }

    fn keyboard_checks() {
        unhandled_text_commands_come_back_as_their_key_once();
        a_held_escape_comes_back_from_cancel_operation_still_held();
        command_key_equivalents_reach_the_keymap_before_text_commands();
        option_keys_reach_a_focused_page_editor();
        option_letters_reach_the_input_method_after_the_keymap_declines_them();
        a_key_down_follows_only_its_own_declined_key_equivalent();
    }

    const FILM_HIDDEN_ARG: &str = "--film-hidden=";

    fn the_frame_tap_films_hidden_windows_only_when_switched_on() {
        let exe = std::env::current_exe().expect("the harness executable");
        let dir = std::env::temp_dir().join(format!("gpui-frame-tap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for films in [false, true] {
            let mut child = std::process::Command::new("/usr/bin/caffeinate");
            child
                .args(["-d", "-u", "-t", "60"])
                .arg(&exe)
                .arg(format!(
                    "{FILM_HIDDEN_ARG}{}",
                    if films { "on" } else { "off" }
                ))
                .env_remove("ARDIA_FRAME_TAP")
                .env_remove("ARDIA_BACKGROUND");
            if films {
                child
                    .env("ARDIA_FRAME_TAP", &dir)
                    .env("ARDIA_BACKGROUND", "1");
            }
            let status = child.status().expect("the filming check runs");
            assert!(status.success(), "the filming check (films {films}) failed");
            if !films {
                assert!(!dir.exists(), "nothing is filmed without the switch");
            }
        }
        for (window, deep_color) in [(0, false), (1, true)] {
            let log = filmed_log(&dir, window);
            let film = dir.join(format!("window-{window}-0.mp4"));
            let logged = std::fs::read_to_string(&log).unwrap_or_default();
            let frames = logged.lines().count();
            assert!(
                frames > HIDDEN_FILM_DRAWS,
                "the hidden window's frames are logged (deep color {deep_color}), got {frames}: {logged}"
            );
            let deadline = std::time::Instant::now() + HIDDEN_FILM_DEADLINE;
            let mut encoded = encoded_frames(&film);
            while encoded < HIDDEN_FILM_DRAWS && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(200));
                encoded = encoded_frames(&film);
            }
            assert!(
                encoded >= HIDDEN_FILM_DRAWS,
                "the frames are encoded into {film:?}, got {encoded}"
            );
            let [red, green, blue] = filmed_pixel(&film);
            assert!(
                red > 200 && green < 60 && blue < 60,
                "the film shows the drawn red (deep color {deep_color}), got {:?}",
                [red, green, blue]
            );
            println!(
                "attached_macos: the frame tap (deep color {deep_color}) logged {frames} frames and encoded {encoded}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    const HIDDEN_FILM_DRAWS: usize = 10;
    const HIDDEN_FILM_TICKS: usize = 30;
    const HIDDEN_FILM_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

    fn filmed_log(dir: &std::path::Path, window: usize) -> std::path::PathBuf {
        dir.join(format!("window-{window}-0.frames.txt"))
    }

    fn logged_frames(log: &std::path::Path) -> usize {
        std::fs::read_to_string(log)
            .map(|logged| logged.lines().count())
            .unwrap_or(0)
    }

    fn filmed_pixel(film: &std::path::Path) -> [u8; 3] {
        let output = std::process::Command::new("/opt/homebrew/bin/ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(film)
            .args([
                "-vf",
                "crop=2:2:20:20",
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-",
            ])
            .output()
            .expect("ffmpeg decodes the film");
        let pixel = output.stdout.get(..3).unwrap_or_default();
        [
            pixel.first().copied().unwrap_or(0),
            pixel.get(1).copied().unwrap_or(0),
            pixel.get(2).copied().unwrap_or(0),
        ]
    }

    fn encoded_frames(film: &std::path::Path) -> usize {
        std::process::Command::new("/opt/homebrew/bin/ffprobe")
            .args([
                "-v",
                "error",
                "-count_frames",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=nb_read_frames",
                "-of",
                "csv=p=0",
            ])
            .arg(film)
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or(0)
    }

    fn a_hidden_window_runs_its_display_link_only_when_filmed(
        films: bool,
        tap: usize,
        deep_color: bool,
    ) {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(80 + tap as u64)).into();
        let window = platform
            .open_window(
                handle,
                WindowParams {
                    deep_color,
                    ..window_params(None)
                },
            )
            .expect("a GPUI window of its own");
        let ns_window = gpui_ns_window(&*window);
        unsafe {
            let frame = Rect {
                x: 0.,
                y: 0.,
                width: 640.,
                height: 480.,
            };
            let _: () = msg_send![ns_window, setFrame: frame, display: Bool::NO];
        }
        let (ticks, mut tick) = counter();
        window.on_request_frame(Box::new(move |_| tick()));
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(scaled(0., 0., 200., 200.), gpui::red()));
        scene.finish();
        window.draw(&scene);
        unsafe {
            let name = ns_string(c"NSWindowDidChangeOcclusionStateNotification");
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, postNotificationName: &*name, object: ns_window];
        }
        run_main_queue(0.3);
        let before = ticks.get();
        let started = std::time::Instant::now();
        if films {
            while ticks.get() - before < HIDDEN_FILM_TICKS
                && started.elapsed() < HIDDEN_FILM_DEADLINE
            {
                run_main_queue(0.05);
            }
        } else {
            run_main_queue(1.0);
        }
        let ticked = ticks.get() - before;
        let rate = ticked as f64 / started.elapsed().as_secs_f64();
        let state = window.debug_state();
        assert_eq!(
            state["occlusion_state_visible"].as_bool(),
            Some(false),
            "the window is occluded: {state}"
        );
        assert_eq!(
            state["films_while_hidden"].as_bool(),
            Some(films),
            "{state}"
        );
        if films {
            assert_eq!(state["frame_source"]["kind"], "CVDisplayLink", "{state}");
            assert!(
                ticked >= HIDDEN_FILM_TICKS,
                "a filmed hidden window keeps its display link ticking, got {ticked} ticks in {:?}: {state}",
                started.elapsed()
            );
            let dir = gpui::frame_tap::frame_tap_dir().expect("the frame tap is switched on");
            let log = filmed_log(dir, tap);
            let filming = std::time::Instant::now();
            while logged_frames(&log) <= HIDDEN_FILM_DRAWS
                && filming.elapsed() < HIDDEN_FILM_DEADLINE
            {
                window.draw(&scene);
                run_main_queue(0.02);
            }
            let logged = logged_frames(&log);
            assert!(
                logged > HIDDEN_FILM_DRAWS,
                "the frame tap logs the hidden window's frames (deep color {deep_color}), got {logged} in {:?}",
                filming.elapsed()
            );
            println!(
                "attached_macos: the frame tap (deep color {deep_color}) logged {logged} frames in {:?}",
                filming.elapsed()
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
            let ticks_at_close = ticks.get();
            let _: () = unsafe { msg_send![ns_window, close] };
            run_main_queue(0.3);
            assert_eq!(
                ticks.get(),
                ticks_at_close,
                "no display link tick, queued before the close or after it, runs a frame callback once the window closes"
            );
        } else {
            assert_eq!(ticked, 0, "a hidden window runs no display link: {state}");
        }
        println!(
            "attached_macos: hidden window films {films} (deep color {deep_color}): {ticked} display link ticks, {rate:.1}/s"
        );
        drop(window);
        run_main_queue(0.5);
    }

    fn class_name(object: *mut AnyObject) -> String {
        unsafe {
            let class: *const AnyClass = msg_send![object, class];
            (*class).name().to_string_lossy().into_owned()
        }
    }

    fn ns_string(text: &CStr) -> Retained<AnyObject> {
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    fn post(name: &CStr) {
        unsafe {
            let name = ns_string(name);
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, postNotificationName: &*name, object: ptr::null_mut::<AnyObject>()];
        }
    }

    fn drain_window_teardown(platform: &dyn Platform) {
        let (finished, mut finish) = counter();
        platform
            .foreground_executor()
            .spawn(async move { finish() })
            .detach();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while finished.get() == 0 && std::time::Instant::now() < deadline {
            run_main_queue(0.001);
        }
        assert_eq!(finished.get(), 1, "foreground window teardown stalled");
    }

    fn drawn(window: &dyn PlatformWindow, scene: &Scene) -> bool {
        gpui_macos::wait_for_drawable(window).expect("a drawable to draw into");
        window.draw(scene)
    }

    fn run_main_queue(seconds: f64) {
        unsafe {
            let run_loop: *mut AnyObject = msg_send![class!(NSRunLoop), currentRunLoop];
            let until: *mut AnyObject =
                msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: seconds];
            let _: () = msg_send![run_loop, runUntilDate: until];
        }
    }

    fn counter() -> (Rc<Cell<usize>>, Box<dyn FnMut()>) {
        let count = Rc::new(Cell::new(0));
        let callback = Box::new({
            let count = count.clone();
            move || count.set(count.get() + 1)
        });
        (count, callback)
    }

    fn attached_launch_leaves_the_host_application_alone(
        app: *mut AnyObject,
        host_delegate: &AnyObject,
    ) {
        let app_class = class_name(app);
        let platform = MacPlatform::new_attached();
        let launches = Rc::new(Cell::new(0));
        let (layout_changes, on_layout_change) = counter();
        let (display_changes, on_display_change) = counter();
        platform.on_keyboard_layout_change(on_layout_change);
        platform.on_displays_changed(on_display_change);
        platform.run(Box::new({
            let launches = launches.clone();
            let platform = platform.clone();
            move || {
                launches.set(launches.get() + 1);
                platform.run(Box::new(|| panic!("an attached platform launched twice")));
            }
        }));
        assert_eq!(launches.get(), 1);
        platform.run(Box::new(|| panic!("an attached platform launched twice")));
        assert_eq!(launches.get(), 1);

        let delegate: *mut AnyObject = unsafe { msg_send![app, delegate] };
        assert!(ptr::eq(delegate, host_delegate));
        assert_eq!(class_name(app), app_class);

        post(c"NSTextInputContextKeyboardSelectionDidChangeNotification");
        assert_eq!(layout_changes.get(), 1);
        post(c"NSApplicationDidChangeScreenParametersNotification");
        run_main_queue(0.05);
        assert_eq!(display_changes.get(), 1);

        post(c"NSApplicationDidChangeScreenParametersNotification");
        drop(platform);
        run_main_queue(0.05);
        assert_eq!(
            display_changes.get(),
            1,
            "a change queued before the platform went away is dropped with it"
        );
        post(c"NSTextInputContextKeyboardSelectionDidChangeNotification");
        assert_eq!(layout_changes.get(), 1);
    }

    fn attached_application_runs_embedded() {
        let launched = Rc::new(Cell::new(false));
        let handle = gpui_platform::attached_macos_application().run_embedded({
            let launched = launched.clone();
            move |cx| {
                launched.set(true);
                assert!(cx.windows().is_empty());
            }
        });
        assert!(launched.get());
        handle.update(|cx| assert!(cx.windows().is_empty()));
    }

    fn region(id: u64, bounds: Bounds<ScaledPixels>, group_id: Option<u64>) -> LiquidGlassRegion {
        LiquidGlassRegion {
            id,
            order: 0,
            bounds,
            content_mask: scaled(0., 0., 1600., 1200.),
            corner_radius: ScaledPixels(20.),
            tint: None,
            style: LiquidGlassStyle::Regular,
            group_id,
            alpha: 1.,
            triangle: None,
        }
    }

    fn scaled(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        }
    }

    fn subviews(view: *const AnyObject) -> Vec<*mut AnyObject> {
        unsafe {
            let subviews: *mut AnyObject = msg_send![view, subviews];
            let count: usize = msg_send![subviews, count];
            (0..count)
                .map(|index| msg_send![subviews, objectAtIndex: index])
                .collect()
        }
    }

    fn shown_classes(view: *const AnyObject) -> Vec<String> {
        subviews(view)
            .into_iter()
            .filter(|subview| {
                let hidden: Bool = unsafe { msg_send![*subview, isHidden] };
                !hidden.as_bool()
            })
            .map(class_name)
            .collect()
    }

    fn host_window(class: &AnyClass) -> Retained<AnyObject> {
        let frame = Rect {
            x: 0.,
            y: 0.,
            width: 800.,
            height: 600.,
        };
        unsafe {
            let window: *mut AnyObject = msg_send![class, alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: frame,
                styleMask: 15usize,
                backing: 2usize,
                defer: Bool::YES
            ];
            let window = Retained::from_raw(window).expect("an NSWindow");
            let _: () = msg_send![&*window, setReleasedWhenClosed: Bool::NO];
            window
        }
    }

    fn window_params(host_window: Option<ExternalWindowHandle>) -> WindowParams {
        WindowParams {
            bounds: Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.))),
            titlebar: None,
            kind: WindowKind::Normal,
            is_movable: true,
            app_owns_titlebar_drag: false,
            is_resizable: true,
            is_minimizable: true,
            focus: false,
            show: false,
            icon: None,
            display_id: None,
            app_id: None,
            window_min_size: None,
            tabbing_identifier: None,
            use_display_p3: false,
            deep_color: false,
            host_window,
        }
    }

    fn hosted_params(window: &AnyObject, host_view: Option<&AnyObject>) -> WindowParams {
        window_params(Some(unsafe {
            ExternalWindowHandle::new(
                NonNull::from(window).cast::<c_void>(),
                host_view.map(|view| NonNull::from(view).cast::<c_void>()),
            )
        }))
    }

    fn open_hosted(
        platform: &Rc<dyn Platform>,
        id: u64,
        window: &AnyObject,
        host_view: Option<&AnyObject>,
    ) -> (Box<dyn PlatformWindow>, *mut AnyObject) {
        let handle = WindowHandle::<Blank>::new(WindowId::from(id)).into();
        let window = platform
            .open_window(handle, hosted_params(window, host_view))
            .expect("a GPUI window hosted in an existing NSWindow");
        let gpui_view = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
            _ => panic!("a hosted window has an AppKit view"),
        };
        (window, gpui_view)
    }

    fn page_view(id: u64, bounds: Bounds<ScaledPixels>) -> PaintNativeView {
        PaintNativeView::new(
            NativeViewId::for_test(id),
            HitboxId::placeholder(),
            bounds,
            ContentMask {
                bounds: scaled(0., 0., 1600., 1200.),
            },
            Hsla {
                h: 0.,
                s: 0.,
                l: 0.1,
                a: 1.,
            },
        )
    }

    fn close_button_frame(window: &AnyObject) -> Rect {
        unsafe {
            let button: *mut AnyObject = msg_send![window, standardWindowButton: 0usize];
            msg_send![button, frame]
        }
    }

    fn hosted_window_composites_glass_in_paint_order() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let window_delegate: Retained<AnyObject> = unsafe { msg_send![class!(NSObject), new] };
        let red: Retained<AnyObject> = unsafe {
            msg_send![class!(NSColor), colorWithSRGBRed: 1f64, green: 0f64, blue: 0f64, alpha: 1f64]
        };
        let content_view: *mut AnyObject = unsafe {
            let _: () = msg_send![&*host_window, setDelegate: &*window_delegate];
            let _: () = msg_send![&*host_window, setOpaque: Bool::YES];
            let _: () = msg_send![&*host_window, setBackgroundColor: &*red];
            msg_send![&*host_window, contentView]
        };
        let close_button = close_button_frame(&host_window);
        let window_class = class_name(Retained::as_ptr(&host_window).cast_mut());
        let (window, gpui_view) = open_hosted(&platform, 41, &host_window, None);

        let superview: *mut AnyObject = unsafe { msg_send![gpui_view, superview] };
        assert_eq!(superview, content_view);
        let delegate: *mut AnyObject = unsafe { msg_send![&*host_window, delegate] };
        assert!(ptr::eq(delegate, &*window_delegate));
        assert_eq!(
            class_name(Retained::as_ptr(&host_window).cast_mut()),
            window_class
        );
        assert!(window.composites_liquid_glass());

        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        window.set_backdrop_layer(Some(BackdropLayerSpec {
            grain_intensity: 0.3,
            ..BackdropLayerSpec::default()
        }));
        assert_eq!(
            shown_classes(content_view),
            ["GPUIBackdropBlurView", "GPUIBackdropHostView", "GPUIView"]
        );
        let opaque: Bool = unsafe { msg_send![&*host_window, isOpaque] };
        assert!(!opaque.as_bool());
        window.set_traffic_light_origin(point(px(30.), px(24.)));
        assert_ne!(close_button_frame(&host_window), close_button);

        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let page_id = NativeViewId::for_test(0);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        window.on_hit_test_native_view(Box::new(move |_| Some(page_id)));

        let groups = window.liquid_glass_available();
        let scale = window.scale_factor();
        let points = |x: f32, y: f32, width: f32, height: f32| {
            scaled(x * scale, y * scale, width * scale, height * scale)
        };
        let present = |scene: &Scene| {
            if window.draw(scene) {
                finish_single_present(&*window);
            }
        };
        let draw = |with_sidebar: bool| {
            let mut scene = Scene::default();
            if with_sidebar {
                scene.insert_liquid_glass(region(1, points(20., 20., 200., 100.), None));
            }
            scene.insert_primitive(page_view(0, points(0., 0., 800., 600.)));
            scene.insert_liquid_glass(region(2, points(300., 300., 200., 100.), None));
            scene.insert_liquid_glass(region(3, points(40., 450., 60., 60.), Some(5)));
            scene.insert_liquid_glass(region(4, points(120., 450., 60., 60.), Some(5)));
            scene.finish();
            present(&scene);
        };

        let mut bare = Scene::default();
        bare.insert_primitive(page_view(0, points(0., 0., 800., 600.)));
        bare.finish();
        window.set_native_view_corner_radius(page_id, px(0.).into());
        present(&bare);
        assert_eq!(
            shown_classes(content_view),
            [
                "GPUIBackdropHostView",
                "GPUIView",
                "GPUINativeViewContainer"
            ]
        );
        let container = subviews(content_view)
            .into_iter()
            .find(|view| class_name(*view) == "GPUINativeViewContainer")
            .expect("the native view container");
        unsafe {
            let layer: *mut AnyObject = msg_send![container, layer];
            assert!(!layer.is_null(), "backed container has a layer");
            let bg: *const objc2_core_graphics::CGColor = msg_send![layer, backgroundColor];
            assert!(
                !bg.is_null(),
                "opaque page container paints its backing color so transparent loading frames cannot bleed through"
            );
            let opaque: Bool = msg_send![layer, isOpaque];
            assert!(opaque.as_bool(), "square opaque-backed container is opaque");
        }
        let mut transparent_scene = Scene::default();
        transparent_scene.insert_primitive(PaintNativeView::new(
            NativeViewId::for_test(0),
            HitboxId::placeholder(),
            points(0., 0., 800., 600.),
            ContentMask {
                bounds: scaled(0., 0., 1600., 1200.),
            },
            Hsla::default(),
        ));
        transparent_scene.finish();
        present(&transparent_scene);
        assert!(
            shown_classes(content_view)
                .iter()
                .any(|name| *name == "GPUIBackdropBlurView"),
            "an unbacked transparent native view never subtracts the window backdrop"
        );
        unsafe {
            let layer: *mut AnyObject = msg_send![container, layer];
            let bg: *const objc2_core_graphics::CGColor = msg_send![layer, backgroundColor];
            assert!(
                bg.is_null(),
                "an unbacked transparent native view clears container backgroundColor"
            );
            let opaque: Bool = msg_send![layer, isOpaque];
            assert!(
                !opaque.as_bool(),
                "transparent native container is not opaque"
            );
        }
        present(&bare);
        unsafe {
            let hit: *const AnyObject =
                msg_send![content_view, hitTest: Point { x: 400., y: 300. }];
            assert_eq!(hit, Retained::as_ptr(&page));
        }
        window.set_native_view_corner_radius(page_id, px(40.).into());
        draw(true);
        let mut expected = vec!["GPUIBackdropBlurView"; 4];
        expected.push("GPUIBackdropHostView");
        if groups {
            expected.extend([
                "GPUILiquidGlassView",
                "GPUINativeViewContainer",
                "GPUILiquidGlassView",
                "GPUILiquidGlassGroupView",
                "GPUIView",
            ]);
        } else {
            expected.extend([
                "GPUILiquidGlassVibrancyView",
                "GPUINativeViewContainer",
                "GPUILiquidGlassVibrancyView",
                "GPUILiquidGlassVibrancyView",
                "GPUILiquidGlassVibrancyView",
                "GPUIView",
            ]);
        }
        assert_eq!(shown_classes(content_view), expected);

        let glass_views = subviews(content_view)
            .into_iter()
            .filter(|view| class_name(*view).starts_with("GPUILiquidGlass"))
            .collect::<Vec<_>>();
        for view in &glass_views {
            let hit: *mut AnyObject =
                unsafe { msg_send![*view, hitTest: Point { x: 10., y: 10. }] };
            assert!(hit.is_null(), "glass views never take mouse input");
        }
        let sidebar = glass_views[0];
        let sidebar_frame: Rect = unsafe { msg_send![sidebar, frame] };
        assert_eq!(sidebar_frame.width, 200.);

        let corner: *mut AnyObject =
            unsafe { msg_send![gpui_view, hitTest: Point { x: 2., y: 2. }] };
        assert_eq!(
            corner, gpui_view,
            "a rounded native view leaves its clipped corner to GPUI"
        );
        let middle: *mut AnyObject =
            unsafe { msg_send![gpui_view, hitTest: Point { x: 300., y: 300. }] };
        assert!(
            ptr::eq(middle, Retained::as_ptr(&page).cast_mut()),
            "the rest of the page takes mouse input"
        );

        draw(false);
        let hidden: Bool = unsafe { msg_send![sidebar, isHidden] };
        assert!(
            hidden.as_bool(),
            "a glass view without a region is pooled, hidden"
        );
        assert_eq!(
            subviews(content_view)
                .into_iter()
                .filter(|view| class_name(*view).starts_with("GPUILiquidGlass"))
                .count(),
            glass_views.len()
        );

        let empty = Scene::default();
        present(&empty);
        present(&empty);
        let pooled = subviews(content_view)
            .into_iter()
            .filter(|view| class_name(*view).starts_with("GPUILiquidGlass"))
            .collect::<Vec<_>>();
        assert_eq!(pooled, glass_views, "idle frames keep pooled glass views");
        assert!(pooled.iter().all(|view| {
            let hidden: Bool = unsafe { msg_send![*view, isHidden] };
            hidden.as_bool()
        }));
        draw(true);
        let reused = subviews(content_view)
            .into_iter()
            .filter(|view| class_name(*view).starts_with("GPUILiquidGlass"))
            .collect::<Vec<_>>();
        assert_eq!(reused.len(), glass_views.len());
        assert!(reused.iter().all(|view| glass_views.contains(view)));
        assert_eq!(shown_classes(content_view), expected);

        unsafe {
            let _: () = msg_send![gpui_view, removeFromSuperview];
        }
        run_main_queue(0.05);
        draw(true);
        unsafe {
            let _: () = msg_send![content_view, addSubview: gpui_view];
        }
        draw(true);
        assert_eq!(shown_classes(content_view), expected);

        let kept_view = unsafe { Retained::retain(gpui_view) }.expect("the GPUI view");
        drop(window);
        drain_window_teardown(platform.as_ref());
        drop(attachment);
        assert!(
            shown_classes(content_view).is_empty(),
            "closing a hosted GPUI window leaves the host's content view as it found it"
        );
        let delegate: *mut AnyObject = unsafe { msg_send![&*host_window, delegate] };
        assert!(ptr::eq(delegate, &*window_delegate));
        let opaque: Bool = unsafe { msg_send![&*host_window, isOpaque] };
        assert!(opaque.as_bool(), "the host window is opaque again");
        let background: *mut AnyObject = unsafe { msg_send![&*host_window, backgroundColor] };
        let restored: Bool = unsafe { msg_send![background, isEqual: &*red] };
        assert!(restored.as_bool(), "the host window keeps its own color");
        assert_eq!(close_button_frame(&host_window), close_button);
        drop(kept_view);
    }

    fn material_region(bounds: Bounds<ScaledPixels>, alpha: f32) -> VisualEffectRegion {
        VisualEffectRegion {
            id: 7,
            order: 0,
            bounds,
            content_mask: scaled(0., 0., 1600., 1200.),
            continuous: false,
            corner_radii: gpui::Corners::all(ScaledPixels(24.)),
            material: VisualEffectMaterial::Raw(29),
            blending: VisualEffectBlending::BehindWindow,
            state: VisualEffectState::Active,
            emphasized: true,
            appearance: BackdropAppearance::Dark,
            layers: Some(std::sync::Arc::new(VisualEffectLayers {
                tint: Some(gpui::rgba(0x20202060)),
                gradients: BackdropGradients {
                    base: Some(BackdropGradient::even(
                        &[gpui::rgba(0xff000080), gpui::rgba(0x0000ff80)],
                        [0.5, 1.],
                        [0.5, 0.],
                    )),
                    overlay: None,
                    opacity: 0.5,
                },
                grain: Some(gpui::GrainLayer {
                    texture: gpui::GrainTexture::Film,
                    intensity: 0.2,
                    seed: gpui::DEFAULT_GRAIN_SEED,
                }),
                display_p3: true,
            })),
            alpha,
            triangle: None,
        }
    }

    fn hosted_window_stacks_a_fading_material_between_the_page_and_glass() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let content_view: *mut AnyObject = unsafe { msg_send![&*host_window, contentView] };
        let (window, _gpui_view) = open_hosted(&platform, 43, &host_window, None);
        assert!(window.composites_visual_effects());
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);

        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let page_id = NativeViewId::for_test(0);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");

        let draw = |x: f32, alpha: f32| {
            let mut scene = Scene::default();
            scene.insert_primitive(page_view(0, scaled(0., 0., 1600., 1200.)));
            scene.insert_visual_effect(material_region(scaled(x, 0., 480., 1200.), alpha));
            scene.insert_liquid_glass(region(1, scaled(40., 40., 200., 120.), None));
            scene.finish();
            let effect = &scene.visual_effect_regions[0];
            assert!(effect.order > scene.attached_native_views().next().unwrap().order);
            assert!(scene.liquid_glass_regions[0].order > effect.order);
            window.draw(&scene);
            finish_single_present(&*window);
        };
        let stacked = || {
            shown_classes(content_view)
                .into_iter()
                .filter(|class| {
                    class == "GPUINativeViewContainer"
                        || class == "GPUIVisualEffectView"
                        || class.starts_with("GPUILiquidGlass")
                        || class == "GPUIView"
                })
                .collect::<Vec<_>>()
        };
        let effect_view = || {
            subviews(content_view)
                .into_iter()
                .find(|view| class_name(*view) == "GPUIVisualEffectView")
                .expect("a visual effect view")
        };

        draw(-120., 0.4);
        let order = stacked();
        assert_eq!(order[0], "GPUINativeViewContainer");
        assert_eq!(order[1], "GPUIVisualEffectView");
        assert!(order[2].starts_with("GPUILiquidGlass"), "{order:?}");
        assert_eq!(order.last().map(String::as_str), Some("GPUIView"));

        let effect = effect_view();
        unsafe {
            let alpha: f64 = msg_send![effect, alphaValue];
            assert_eq!(alpha, f64::from(0.4f32));
            let material: isize = msg_send![effect, material];
            assert_eq!(material, 29);
            let appearance: *mut AnyObject = msg_send![effect, appearance];
            let name: *mut AnyObject = msg_send![appearance, name];
            let dark: Bool =
                msg_send![name, isEqualToString: &*ns_string(c"NSAppearanceNameDarkAqua")];
            assert!(dark.as_bool());
            let layers_view = subviews(effect)[0];
            assert_eq!(class_name(layers_view), "GPUIBackdropHostView");
            let effect_layer: *mut AnyObject = msg_send![effect, layer];
            let stack_layer: *mut AnyObject = msg_send![layers_view, layer];
            let _: () = msg_send![&*host_window, displayIfNeeded];
            run_main_queue(0.05);
            let parent: *mut AnyObject = msg_send![stack_layer, superlayer];
            assert_eq!(
                parent, effect_layer,
                "the layers sit in the effect view's layer tree"
            );
            let sublayers: *mut AnyObject = msg_send![effect_layer, sublayers];
            let count: usize = msg_send![sublayers, count];
            let last: *mut AnyObject = msg_send![sublayers, objectAtIndex: count - 1];
            assert_eq!(last, stack_layer, "the layers sit above the material");
        }

        draw(0., 1.);
        assert!(
            ptr::eq(effect_view(), effect),
            "the material view is kept as it fades in"
        );
        unsafe {
            let alpha: f64 = msg_send![effect, alphaValue];
            assert_eq!(alpha, 1.);
            let frame: Rect = msg_send![subviews(effect)[0], frame];
            let effect_frame: Rect = msg_send![effect, frame];
            assert_eq!(
                (frame.width, frame.height),
                (effect_frame.width, effect_frame.height)
            );
        }
        assert_eq!(stacked(), order);

        drop(window);
        drain_window_teardown(platform.as_ref());
        drop(attachment);
    }

    fn forwarding_window_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new(c"GPUITestHostWindow", class!(NSWindow))
                .expect("a fresh window class");
            unsafe {
                builder.add_method(
                    sel!(sendEvent:),
                    forward_send_event as extern "C" fn(_, Sel, *mut AnyObject),
                );
                builder.add_method(
                    sel!(makeFirstResponder:),
                    forward_make_first_responder as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
                );
                builder.add_method(
                    sel!(performKeyEquivalent:),
                    forward_perform_key_equivalent as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
                );
                builder.add_method(
                    sel!(keyDown:),
                    forward_key_down as extern "C" fn(_, Sel, *mut AnyObject),
                );
            }
            builder.register()
        })
    }

    fn window_pointer(window: &AnyObject) -> NonNull<c_void> {
        NonNull::from(window).cast()
    }

    extern "C" fn forward_send_event(this: &AnyObject, _: Sel, event: *mut AnyObject) {
        let event = NonNull::new(event).expect("an event");
        unsafe {
            macos_hosted_window::send_event(window_pointer(this), event.cast(), || {
                let _: () = msg_send![super(this, class!(NSWindow)), sendEvent: event.as_ptr()];
            })
        }
    }

    extern "C" fn forward_make_first_responder(
        this: &AnyObject,
        _: Sel,
        responder: *mut AnyObject,
    ) -> Bool {
        let accepted = unsafe {
            macos_hosted_window::make_first_responder(
                window_pointer(this),
                NonNull::new(responder.cast()),
                || {
                    let accepted: Bool =
                        msg_send![super(this, class!(NSWindow)), makeFirstResponder: responder];
                    accepted.as_bool()
                },
            )
        };
        Bool::new(accepted)
    }

    extern "C" fn forward_perform_key_equivalent(
        this: &AnyObject,
        _: Sel,
        event: *mut AnyObject,
    ) -> Bool {
        let event = NonNull::new(event).expect("an event");
        let performed = unsafe {
            macos_hosted_window::perform_key_equivalent(window_pointer(this), event.cast(), || {
                let performed: Bool = msg_send![
                    super(this, class!(NSWindow)),
                    performKeyEquivalent: event.as_ptr()
                ];
                performed.as_bool()
            })
        };
        Bool::new(performed)
    }

    extern "C" fn forward_key_down(this: &AnyObject, _: Sel, event: *mut AnyObject) {
        let event = NonNull::new(event).expect("an event");
        unsafe {
            macos_hosted_window::key_down(window_pointer(this), event.cast(), || {
                let _: () = msg_send![super(this, class!(NSWindow)), keyDown: event.as_ptr()];
            })
        }
    }

    fn page_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder =
                ClassBuilder::new(c"GPUITestPageView", class!(NSView)).expect("a fresh view class");
            unsafe {
                builder.add_method(
                    sel!(acceptsFirstResponder),
                    accepts_first_responder as extern "C" fn(_, Sel) -> Bool,
                );
                builder.add_method(
                    sel!(keyDown:),
                    page_key_down as extern "C" fn(_, Sel, *mut AnyObject),
                );
            }
            builder.register()
        })
    }

    extern "C" fn accepts_first_responder(_: &AnyObject, _: Sel) -> Bool {
        Bool::YES
    }

    extern "C" fn page_key_down(_: &AnyObject, _: Sel, event: *mut AnyObject) {
        let text = unsafe {
            let characters: *mut AnyObject = msg_send![event, characters];
            let text: *const c_char = msg_send![characters, UTF8String];
            CStr::from_ptr(text).to_string_lossy().into_owned()
        };
        PAGE_KEYS.with_borrow_mut(|keys| keys.push(text));
    }

    fn key_event(
        window: &AnyObject,
        key: &CStr,
        key_code: u16,
        command: bool,
    ) -> Retained<AnyObject> {
        let characters = ns_string(key);
        unsafe {
            let window_number: isize = msg_send![window, windowNumber];
            let modifiers: usize = if command { 1 << 20 } else { 0 };
            let event: *mut AnyObject = msg_send![
                class!(NSEvent),
                keyEventWithType: 10usize,
                location: Point { x: 0., y: 0. },
                modifierFlags: modifiers,
                timestamp: 0f64,
                windowNumber: window_number,
                context: ptr::null_mut::<AnyObject>(),
                characters: &*characters,
                charactersIgnoringModifiers: &*characters,
                isARepeat: Bool::NO,
                keyCode: key_code
            ];
            Retained::retain(event).expect("a key event")
        }
    }

    fn mouse_down(window: &AnyObject, x: f64, y: f64) -> Retained<AnyObject> {
        mouse_event(window, 1, x, y)
    }

    fn mouse_event(window: &AnyObject, kind: usize, x: f64, y: f64) -> Retained<AnyObject> {
        unsafe {
            let window_number: isize = msg_send![window, windowNumber];
            let event: *mut AnyObject = msg_send![
                class!(NSEvent),
                mouseEventWithType: kind,
                location: Point { x, y },
                modifierFlags: 0usize,
                timestamp: 0f64,
                windowNumber: window_number,
                context: ptr::null_mut::<AnyObject>(),
                eventNumber: 0isize,
                clickCount: 1isize,
                pressure: 1f32
            ];
            Retained::retain(event).expect("a mouse event")
        }
    }

    fn hosted_window_routes_input_through_its_host() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(forwarding_window_class());
        let content_view: *mut AnyObject = unsafe { msg_send![&*host_window, contentView] };
        let host_view: Retained<AnyObject> = unsafe {
            let view: *mut AnyObject = msg_send![class!(NSView), alloc];
            let frame = Rect {
                x: 100.,
                y: 50.,
                width: 600.,
                height: 500.,
            };
            let view: *mut AnyObject = msg_send![view, initWithFrame: frame];
            let view = Retained::from_raw(view).expect("a host view");
            let _: () = msg_send![content_view, addSubview: &*view];
            view
        };
        let (window, gpui_view) = open_hosted(&platform, 42, &host_window, Some(&host_view));
        let superview: *mut AnyObject = unsafe { msg_send![gpui_view, superview] };
        assert!(ptr::eq(superview, &*host_view));
        let second = WindowHandle::<Blank>::new(WindowId::from(43)).into();
        assert!(
            platform
                .open_window(second, hosted_params(&host_window, None))
                .is_err(),
            "a host window holds one GPUI window at a time"
        );

        let inputs = Rc::new(RefCell::new(Vec::new()));
        window.on_input(Box::new({
            let inputs = inputs.clone();
            move |input| {
                inputs.borrow_mut().push(input);
                DispatchEventResult {
                    propagate: true,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        unsafe {
            let _: () = msg_send![gpui_view, mouseDown: &*mouse_down(&host_window, 110., 540.)];
        }
        let position = inputs.borrow().iter().find_map(|input| match input {
            PlatformInput::MouseDown(event) => Some(event.position),
            _ => None,
        });
        assert_eq!(
            position,
            Some(point(px(10.), px(10.))),
            "a press is measured from the GPUI view, wherever the host puts it"
        );

        let page: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let page_id = NativeViewId::for_test(7);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        let offered = Rc::new(RefCell::new(Vec::new()));
        window.on_key_down_before_native_view(Box::new({
            let offered = offered.clone();
            move |key_down| {
                offered.borrow_mut().push(key_down.keystroke.key.clone());
                key_down.keystroke.key == "k"
            }
        }));
        window.on_hit_test_native_view(Box::new(move |_| Some(page_id)));
        let mut scene = Scene::default();
        scene.insert_primitive(page_view(7, scaled(0., 0., 1200., 1000.)));
        scene.finish();
        window.draw(&scene);
        finish_single_present(&*window);

        let first_responder =
            || -> *mut AnyObject { unsafe { msg_send![&*host_window, firstResponder] } };
        let accepted: Bool = unsafe { msg_send![&*host_window, makeFirstResponder: &*page] };
        assert!(
            !accepted.as_bool() && !ptr::eq(first_responder(), &*page),
            "a page can't take keyboard input on its own"
        );
        window.set_focused_native_view(Some(page_id));
        assert!(
            ptr::eq(first_responder(), &*page),
            "GPUI's focus gives the page keyboard input through the host window"
        );

        const RIGHT_MOUSE_DOWN: usize = 3;
        const RIGHT_MOUSE_UP: usize = 4;
        let mut delivered = Vec::new();
        for kind in [RIGHT_MOUSE_DOWN, RIGHT_MOUSE_UP] {
            let event = mouse_event(&host_window, kind, 130., 510.);
            unsafe {
                macos_hosted_window::send_event(
                    window_pointer(&host_window),
                    NonNull::from(&*event).cast(),
                    || delivered.push(kind),
                );
            }
            assert!(ptr::eq(first_responder(), &*page));
        }
        assert_eq!(delivered, [RIGHT_MOUSE_DOWN, RIGHT_MOUSE_UP]);

        unsafe {
            let _: () =
                msg_send![&*host_window, sendEvent: &*key_event(&host_window, c"k", 40, false)];
            let _: () =
                msg_send![&*host_window, sendEvent: &*key_event(&host_window, c"a", 0, false)];
        }
        assert_eq!(*offered.borrow(), ["k", "a"]);
        assert_eq!(
            PAGE_KEYS.with_borrow(|keys| keys.clone()),
            ["a"],
            "GPUI takes a reserved key before the page sees it"
        );

        let performed: Bool = unsafe {
            msg_send![&*host_window, performKeyEquivalent: &*key_event(&host_window, c"k", 40, true)]
        };
        assert!(
            performed.as_bool(),
            "GPUI performs a reserved key equivalent first"
        );
        assert_eq!(offered.borrow().len(), 3);

        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
        assert!(subviews(&*host_view).is_empty());
    }

    const DRAG_OPERATION_COPY: usize = 1;

    fn drop_page_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new(c"GPUITestDropPageView", class!(NSView))
                .expect("a fresh view class");
            unsafe {
                builder.add_method(
                    sel!(draggingEntered:),
                    page_dragging_entered as extern "C" fn(_, Sel, *mut AnyObject) -> usize,
                );
                builder.add_method(
                    sel!(performDragOperation:),
                    page_perform_drag_operation as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
                );
            }
            builder.register()
        })
    }

    extern "C" fn page_dragging_entered(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        DRAG_OPERATION_COPY
    }

    extern "C" fn page_perform_drag_operation(_: &AnyObject, _: Sel, _: *mut AnyObject) -> Bool {
        PAGE_DROPS.set(PAGE_DROPS.get() + 1);
        Bool::YES
    }

    fn dragging_info_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new(c"GPUITestDraggingInfo", class!(NSObject))
                .expect("a fresh class");
            unsafe {
                builder.add_method(
                    sel!(draggingLocation),
                    dragging_location as extern "C" fn(_, Sel) -> Point,
                );
                builder.add_method(
                    sel!(draggingPasteboard),
                    dragging_pasteboard as extern "C" fn(_, Sel) -> *mut AnyObject,
                );
                builder.add_method(
                    sel!(draggingSource),
                    dragging_source as extern "C" fn(_, Sel) -> *mut AnyObject,
                );
            }
            builder.register()
        })
    }

    extern "C" fn dragging_location(_: &AnyObject, _: Sel) -> Point {
        Point { x: 300., y: 300. }
    }

    extern "C" fn dragging_pasteboard(_: &AnyObject, _: Sel) -> *mut AnyObject {
        DRAG_PASTEBOARD.with_borrow(|pasteboard| {
            pasteboard.as_ref().map_or(ptr::null_mut(), |pasteboard| {
                Retained::as_ptr(pasteboard).cast_mut()
            })
        })
    }

    extern "C" fn dragging_source(_: &AnyObject, _: Sel) -> *mut AnyObject {
        ptr::null_mut()
    }

    fn hosted_window_forwards_drags_to_the_page_beneath() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 45, &host_window, None);
        let plain_text = ns_string(c"public.utf8-plain-text");
        let pasteboard: Retained<AnyObject> = unsafe {
            let pasteboard: *mut AnyObject =
                msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let pasteboard = Retained::retain(pasteboard).expect("a pasteboard");
            let _: isize = msg_send![&*pasteboard, clearContents];
            let text = ns_string(c"dragged text");
            let written: Bool = msg_send![&*pasteboard, setString: &*text, forType: &*plain_text];
            assert!(written.as_bool());
            pasteboard
        };
        DRAG_PASTEBOARD.with_borrow_mut(|slot| *slot = Some(pasteboard.clone()));

        let page: Retained<AnyObject> = unsafe { msg_send![drop_page_class(), new] };
        unsafe {
            let types: Retained<AnyObject> =
                msg_send![class!(NSArray), arrayWithObject: &*plain_text];
            let _: () = msg_send![&*page, registerForDraggedTypes: &*types];
        }
        let page_id = NativeViewId::for_test(11);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        window.on_hit_test_native_view(Box::new(move |_| Some(page_id)));
        let mut scene = Scene::default();
        scene.insert_primitive(page_view(11, scaled(0., 0., 1600., 1200.)));
        scene.finish();
        window.draw(&scene);
        finish_single_present(&*window);

        let info: Retained<AnyObject> = unsafe { msg_send![dragging_info_class(), new] };
        let entered: usize = unsafe { msg_send![gpui_view, draggingEntered: &*info] };
        assert_eq!(entered, DRAG_OPERATION_COPY);
        let updated: usize = unsafe { msg_send![gpui_view, draggingUpdated: &*info] };
        assert_eq!(
            updated, DRAG_OPERATION_COPY,
            "a page without draggingUpdated: keeps what its draggingEntered: returned"
        );
        let prepared: Bool = unsafe { msg_send![gpui_view, prepareForDragOperation: &*info] };
        assert!(
            prepared.as_bool(),
            "a page without prepareForDragOperation: is ready"
        );
        let performed: Bool = unsafe { msg_send![gpui_view, performDragOperation: &*info] };
        assert!(performed.as_bool());
        assert_eq!(PAGE_DROPS.get(), 1, "the page takes the drop");
        unsafe {
            let _: () = msg_send![gpui_view, concludeDragOperation: &*info];
            let _: () = msg_send![gpui_view, draggingEnded: &*info];
        }

        DRAG_PASTEBOARD.with_borrow_mut(|slot| *slot = None);
        unsafe {
            let _: () = msg_send![&*pasteboard, releaseGlobally];
        }
        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    #[repr(C)]
    struct CGEvent {
        _private: [u8; 0],
    }

    unsafe impl objc2::RefEncode for CGEvent {
        const ENCODING_REF: objc2::Encoding =
            objc2::Encoding::Pointer(&objc2::Encoding::Struct("__CGEvent", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateCopy(event: *mut CGEvent) -> *mut CGEvent;
        fn CGEventSetType(event: *mut CGEvent, event_type: u32);
        fn CGEventSetIntegerValueField(event: *mut CGEvent, field: u32, value: i64);
        fn CGEventSetDoubleValueField(event: *mut CGEvent, field: u32, value: f64);
        fn CFRelease(object: *mut CGEvent);
    }

    const GESTURE_EVENT_TYPE: u32 = 29;
    const GESTURE_SUBTYPE_FIELD: u32 = 110;
    const GESTURE_MAGNIFY_SUBTYPE: i64 = 8;
    const GESTURE_MAGNIFICATION_FIELD: u32 = 113;
    const GESTURE_PHASE_FIELD: u32 = 132;
    const PHASE_BEGAN: i64 = 1;
    const PHASE_CHANGED: i64 = 2;
    const PHASE_ENDED: i64 = 4;
    const GESTURE_SWIPE_SUBTYPE: i64 = 16;
    const GESTURE_SWIPE_DIRECTION_FIELD: u32 = 115;
    const SWIPE_TOWARD_BACK: i64 = 4;

    fn magnify_event(window: &AnyObject, x: f64, y: f64, phase: i64) -> Retained<AnyObject> {
        let event = gesture_event(window, x, y, |gesture| unsafe {
            CGEventSetIntegerValueField(gesture, GESTURE_SUBTYPE_FIELD, GESTURE_MAGNIFY_SUBTYPE);
            CGEventSetDoubleValueField(gesture, GESTURE_MAGNIFICATION_FIELD, 0.25);
            CGEventSetIntegerValueField(gesture, GESTURE_PHASE_FIELD, phase);
        });
        let event_type: usize = unsafe { msg_send![&*event, type] };
        assert_eq!(event_type, 30, "a gesture event with the magnify subtype");
        event
    }

    fn swipe_back_event(window: &AnyObject, x: f64, y: f64) -> Retained<AnyObject> {
        let event = gesture_event(window, x, y, |gesture| unsafe {
            CGEventSetIntegerValueField(gesture, GESTURE_SUBTYPE_FIELD, GESTURE_SWIPE_SUBTYPE);
            CGEventSetIntegerValueField(gesture, GESTURE_SWIPE_DIRECTION_FIELD, SWIPE_TOWARD_BACK);
            CGEventSetIntegerValueField(gesture, GESTURE_PHASE_FIELD, PHASE_ENDED);
        });
        let event_type: usize = unsafe { msg_send![&*event, type] };
        assert_eq!(event_type, 31, "a gesture event with the swipe subtype");
        event
    }

    fn gesture_event(
        window: &AnyObject,
        x: f64,
        y: f64,
        set_fields: impl FnOnce(*mut CGEvent),
    ) -> Retained<AnyObject> {
        unsafe {
            let window_number: isize = msg_send![window, windowNumber];
            let moved: *mut AnyObject = msg_send![
                class!(NSEvent),
                mouseEventWithType: 5usize,
                location: Point { x, y },
                modifierFlags: 0usize,
                timestamp: 0f64,
                windowNumber: window_number,
                context: ptr::null_mut::<AnyObject>(),
                eventNumber: 0isize,
                clickCount: 0isize,
                pressure: 0f32
            ];
            let template: *mut CGEvent = msg_send![moved, CGEvent];
            let gesture = CGEventCreateCopy(template);
            CGEventSetType(gesture, GESTURE_EVENT_TYPE);
            set_fields(gesture);
            let event: *mut AnyObject = msg_send![class!(NSEvent), eventWithCGEvent: gesture];
            CFRelease(gesture);
            Retained::retain(event).expect("a gesture event")
        }
    }

    fn deliver_as_appkit(window: &AnyObject, event: &AnyObject) {
        unsafe {
            let event = gpui_macos::monitor_gesture(NonNull::from(event));
            if event.is_null() {
                return;
            }
            let location: Point = msg_send![event, locationInWindow];
            let content_view: *mut AnyObject = msg_send![window, contentView];
            let frame_view: *mut AnyObject = msg_send![content_view, superview];
            let target: *mut AnyObject = msg_send![frame_view, hitTest: location];
            assert!(!target.is_null());
            let event_type: usize = msg_send![event, type];
            if event_type == 31 {
                let _: () = msg_send![target, swipeWithEvent: event];
            } else {
                let _: () = msg_send![target, magnifyWithEvent: event];
            }
        }
    }

    thread_local! {
        static DRAG_SESSIONS: RefCell<Vec<(Retained<AnyObject>, usize)>> =
            const { RefCell::new(Vec::new()) };
    }

    extern "C" fn record_dragging_session(
        _: &AnyObject,
        _: Sel,
        items: *mut AnyObject,
        _: *mut AnyObject,
        source: *mut AnyObject,
    ) -> *mut AnyObject {
        let count: usize = unsafe { msg_send![items, count] };
        let source = unsafe { Retained::retain(source) }.expect("a dragging source");
        DRAG_SESSIONS.with_borrow_mut(|sessions| sessions.push((source, count)));
        unsafe { msg_send![class!(NSObject), new] }
    }

    fn hosted_window_drags_text_and_files_out() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 49, &host_window, None);
        let drags_ended = Rc::new(Cell::new(0));
        window.on_input(Box::new({
            let drags_ended = drags_ended.clone();
            move |input| {
                if let PlatformInput::FileDrop(gpui::FileDropEvent::Ended) = input {
                    drags_ended.set(drags_ended.get() + 1);
                }
                DispatchEventResult {
                    propagate: true,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        assert!(
            window.can_start_external_drag(),
            "a hosted window can drag out like a window of its own"
        );

        let view_class = unsafe { (*gpui_view).class() } as *const AnyClass as *mut AnyClass;
        let begin = sel!(beginDraggingSessionWithItems:event:source:);
        let record: unsafe extern "C-unwind" fn() = unsafe {
            std::mem::transmute(
                record_dragging_session
                    as extern "C" fn(
                        &AnyObject,
                        Sel,
                        *mut AnyObject,
                        *mut AnyObject,
                        *mut AnyObject,
                    ) -> *mut AnyObject,
            )
        };
        let appkit_begin = unsafe {
            objc2::ffi::method_getImplementation(objc2::ffi::class_getInstanceMethod(
                view_class, begin,
            ))
        }
        .expect("GPUIView inherits beginDraggingSession from NSView");
        unsafe {
            objc2::ffi::class_replaceMethod(view_class, begin, record, c"@@:@@@".as_ptr());
        }

        let payloads = [
            gpui::ExternalDragPayload::Text("dragged out".into()),
            gpui::ExternalDragPayload::Files(gpui::FileDragPaths::new([(
                std::env::temp_dir(),
                true,
            )])),
        ];
        for (index, payload) in payloads.iter().enumerate() {
            unsafe {
                let _: () = msg_send![gpui_view, mouseDown: &*mouse_down(&host_window, 40., 40.)];
            }
            assert!(
                window.start_external_drag(payload),
                "a hosted window starts a drag session: {payload:?}"
            );
            let (source, item_count) = DRAG_SESSIONS
                .with_borrow_mut(|sessions| sessions.pop())
                .expect("a drag session began");
            assert_eq!(item_count, 1);
            assert!(!ptr::eq(&*source, &*host_window) && !ptr::eq(&*source, gpui_view));
            let conforms: Bool = unsafe {
                msg_send![
                    &*source,
                    conformsToProtocol: objc2::runtime::AnyProtocol::get(c"NSDraggingSource")
                        .expect("the NSDraggingSource protocol")
                ]
            };
            assert!(conforms.as_bool());
            let in_flight = gpui_macos::external_drag_sources_in_flight();
            assert!(
                in_flight.len() == 1 && ptr::eq(&*in_flight[0], &*source),
                "GPUI keeps the drag's source alive for its session"
            );
            drop(in_flight);
            let mask: usize = unsafe {
                msg_send![
                    &*source,
                    draggingSession: ptr::null_mut::<AnyObject>(),
                    sourceOperationMaskForDraggingContext: 0isize
                ]
            };
            assert_eq!(mask, 1, "a drag out of the app copies");
            unsafe {
                let _: () = msg_send![
                    &*source,
                    draggingSession: ptr::null_mut::<AnyObject>(),
                    endedAtPoint: Point { x: 0., y: 0. },
                    operation: 1usize
                ];
            }
            assert_eq!(
                drags_ended.get(),
                index + 1,
                "the session's end reaches GPUI"
            );
            assert!(gpui_macos::external_drag_sources_in_flight().is_empty());
        }

        unsafe {
            objc2::ffi::class_replaceMethod(view_class, begin, appkit_begin, c"@@:@@@".as_ptr());
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    fn hosted_window_hears_pinches_over_the_page_beneath() {
        let platform = MacPlatform::new_attached();
        let host_window: Retained<AnyObject> = unsafe {
            let window: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: Rect { x: 0., y: 0., width: 800., height: 600. },
                styleMask: 15usize,
                backing: 2usize,
                defer: Bool::NO
            ];
            let window = Retained::from_raw(window).expect("an NSWindow");
            let _: () = msg_send![&*window, setReleasedWhenClosed: Bool::NO];
            window
        };
        let (window, gpui_view) = open_hosted(&platform, 47, &host_window, None);
        let pinches = Rc::new(RefCell::new(Vec::new()));
        window.on_input(Box::new({
            let pinches = pinches.clone();
            move |input| {
                if let PlatformInput::Pinch(pinch) = input {
                    pinches.borrow_mut().push((pinch.position, pinch.phase));
                }
                DispatchEventResult {
                    propagate: true,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        let page: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let page_id = NativeViewId::for_test(13);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        window.on_hit_test_native_view(Box::new(move |position| {
            (position.x < px(200.)).then_some(page_id)
        }));
        let mut scene = Scene::default();
        scene.insert_primitive(page_view(13, scaled(0., 0., 400., 1200.)));
        scene.finish();
        window.draw(&scene);
        finish_single_present(&*window);

        let hit_at = |x: f64| -> *mut AnyObject {
            unsafe {
                let content_view: *mut AnyObject = msg_send![&*host_window, contentView];
                let frame_view: *mut AnyObject = msg_send![content_view, superview];
                msg_send![frame_view, hitTest: Point { x, y: 300. }]
            }
        };
        let is_in_page: bool = unsafe { msg_send![hit_at(50.), isDescendantOf: &*page] };
        assert!(is_in_page, "AppKit sends a pinch at the left to the page");
        assert!(ptr::eq(hit_at(600.), gpui_view));

        for phase in [PHASE_BEGAN, PHASE_CHANGED, PHASE_ENDED] {
            deliver_as_appkit(&host_window, &magnify_event(&host_window, 50., 300., phase));
        }
        assert_eq!(
            *pinches.borrow(),
            [
                gpui::TouchPhase::Started,
                gpui::TouchPhase::Moved,
                gpui::TouchPhase::Ended
            ]
            .map(|phase| (point(px(50.), px(300.)), phase)),
            "GPUI hears each event of a pinch over the page once"
        );

        pinches.borrow_mut().clear();
        for phase in [PHASE_BEGAN, PHASE_ENDED] {
            deliver_as_appkit(
                &host_window,
                &magnify_event(&host_window, 600., 300., phase),
            );
        }
        assert_eq!(
            *pinches.borrow(),
            [gpui::TouchPhase::Started, gpui::TouchPhase::Ended]
                .map(|phase| (point(px(600.), px(300.)), phase)),
            "a pinch over GPUI's own content reaches it once, from the GPUI view"
        );

        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    fn scroll_event() -> Retained<AnyObject> {
        unsafe extern "C" {
            fn CGEventCreateScrollWheelEvent2(
                source: *mut c_void,
                units: u32,
                wheel_count: u32,
                wheel1: i32,
                wheel2: i32,
                wheel3: i32,
            ) -> *mut CGEvent;
        }
        unsafe {
            let scroll = CGEventCreateScrollWheelEvent2(ptr::null_mut(), 0, 1, -3, 0, 0);
            let event: *mut AnyObject = msg_send![class!(NSEvent), eventWithCGEvent: scroll];
            CFRelease(scroll);
            Retained::retain(event).expect("a scroll event")
        }
    }

    fn plain_host_window() -> Retained<AnyObject> {
        unsafe {
            let window: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: Rect { x: 0., y: 0., width: 800., height: 600. },
                styleMask: 15usize,
                backing: 2usize,
                defer: Bool::NO
            ];
            let window = Retained::from_raw(window).expect("an NSWindow");
            let _: () = msg_send![&*window, setReleasedWhenClosed: Bool::NO];
            window
        }
    }

    fn in_gesture_mode(window: &dyn PlatformWindow) -> bool {
        window.debug_state()["frame_source"]["gesture_mode"] == true
    }

    fn hosted_window_presents_pinches_over_the_page_beneath_like_its_own() {
        let platform = MacPlatform::new_attached();
        let host_window = plain_host_window();
        let (window, _) = open_hosted(&platform, 49, &host_window, None);
        if window.debug_state()["frame_source"]["gesture_present"] != true {
            println!("attached_macos: no CAMetalDisplayLink gesture presentation here, skipping");
            return;
        }
        let wake = window
            .frame_waker()
            .expect("a Metal window has a frame waker");
        window.on_input(Box::new(move |input| {
            let pinched = matches!(input, PlatformInput::Pinch(_));
            if pinched {
                wake();
            }
            DispatchEventResult {
                propagate: true,
                default_prevented: false,
                invalidated: pinched,
            }
        }));
        let page: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let page_id = NativeViewId::for_test(15);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        window.on_hit_test_native_view(Box::new(move |position| {
            (position.x < px(200.)).then_some(page_id)
        }));
        let mut scene = Scene::default();
        scene.insert_primitive(page_view(15, scaled(0., 0., 400., 1200.)));
        scene.finish();
        window.draw(&scene);

        for x in [600., 50.] {
            run_main_queue(0.3);
            assert!(!in_gesture_mode(&*window));
            for phase in [PHASE_BEGAN, PHASE_CHANGED] {
                deliver_as_appkit(&host_window, &magnify_event(&host_window, x, 300., phase));
            }
            assert!(
                in_gesture_mode(&*window),
                "a pinch that dirties the window at x = {x} presents with the gesture"
            );
            deliver_as_appkit(
                &host_window,
                &magnify_event(&host_window, x, 300., PHASE_ENDED),
            );
        }

        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    fn a_gesture_delivered_during_dispatch_is_dropped_without_deadlock() {
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        std::thread::spawn({
            let finished = finished.clone();
            move || {
                std::thread::sleep(std::time::Duration::from_secs(20));
                if !finished.load(std::sync::atomic::Ordering::SeqCst) {
                    eprintln!("attached_macos: a gesture delivered during dispatch deadlocked");
                    std::process::exit(101);
                }
            }
        });
        let platform = MacPlatform::new_attached();
        let host_window = plain_host_window();
        let (window, gpui_view) = open_hosted(&platform, 50, &host_window, None);
        let host_window_ptr = Retained::as_ptr(&host_window);
        let pinches = Rc::new(Cell::new(0));
        window.on_input(Box::new({
            let pinches = pinches.clone();
            move |input| {
                if matches!(input, PlatformInput::Pinch(_)) {
                    pinches.set(pinches.get() + 1);
                    if pinches.get() == 1 {
                        let host_window = unsafe { &*host_window_ptr };
                        let pinch = magnify_event(host_window, 600., 300., PHASE_CHANGED);
                        let scroll = scroll_event();
                        unsafe {
                            let _: () = msg_send![gpui_view, magnifyWithEvent: &*pinch];
                            let _: () = msg_send![gpui_view, scrollWheel: &*scroll];
                        }
                    }
                }
                DispatchEventResult {
                    propagate: true,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        for phase in [PHASE_BEGAN, PHASE_ENDED] {
            unsafe {
                let _: () = msg_send![
                    gpui_view,
                    magnifyWithEvent: &*magnify_event(&host_window, 600., 300., phase)
                ];
            }
        }
        finished.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            pinches.get(),
            2,
            "gestures AppKit delivers while GPUI dispatches are dropped, not dispatched"
        );

        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    fn gesture_page_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new(c"GPUITestGesturePageView", class!(NSView))
                .expect("a fresh view class");
            unsafe {
                builder.add_method(
                    sel!(magnifyWithEvent:),
                    page_magnify as extern "C" fn(_, Sel, *mut AnyObject),
                );
                builder.add_method(
                    sel!(swipeWithEvent:),
                    page_swipe as extern "C" fn(_, Sel, *mut AnyObject),
                );
            }
            builder.register()
        })
    }

    extern "C" fn page_magnify(_: &AnyObject, _: Sel, _: *mut AnyObject) {
        PAGE_GESTURES.with_borrow_mut(|gestures| gestures.push("magnify"));
    }

    extern "C" fn page_swipe(_: &AnyObject, _: Sel, _: *mut AnyObject) {
        PAGE_GESTURES.with_borrow_mut(|gestures| gestures.push("swipe"));
    }

    fn hosted_window_keeps_gestures_it_handles_from_the_page_beneath() {
        let platform = MacPlatform::new_attached();
        let host_window: Retained<AnyObject> = unsafe {
            let window: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: Rect { x: 0., y: 0., width: 800., height: 600. },
                styleMask: 15usize,
                backing: 2usize,
                defer: Bool::NO
            ];
            let window = Retained::from_raw(window).expect("an NSWindow");
            let _: () = msg_send![&*window, setReleasedWhenClosed: Bool::NO];
            window
        };
        let (window, _) = open_hosted(&platform, 48, &host_window, None);
        let handles = Rc::new(Cell::new(false));
        let pinches = Rc::new(RefCell::new(Vec::new()));
        window.on_input(Box::new({
            let handles = handles.clone();
            let pinches = pinches.clone();
            move |input| {
                match input {
                    PlatformInput::Pinch(pinch) => pinches.borrow_mut().push(Some(pinch.phase)),
                    PlatformInput::MouseDown(gpui::MouseDownEvent {
                        button: gpui::MouseButton::Navigate(gpui::NavigationDirection::Back),
                        ..
                    }) => pinches.borrow_mut().push(None),
                    _ => {}
                }
                DispatchEventResult {
                    propagate: !handles.get(),
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        let page: Retained<AnyObject> = unsafe { msg_send![gesture_page_class(), new] };
        let page_id = NativeViewId::for_test(14);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        window.on_hit_test_native_view(Box::new(move |position| {
            (position.x < px(200.)).then_some(page_id)
        }));
        let mut scene = Scene::default();
        scene.insert_primitive(page_view(14, scaled(0., 0., 400., 1200.)));
        scene.finish();
        window.draw(&scene);
        finish_single_present(&*window);

        let gesture = |handled: bool| {
            handles.set(handled);
            pinches.borrow_mut().clear();
            PAGE_GESTURES.take();
            let events = [PHASE_BEGAN, PHASE_CHANGED, PHASE_ENDED]
                .map(|phase| magnify_event(&host_window, 50., 300., phase));
            for event in events
                .iter()
                .chain([&swipe_back_event(&host_window, 50., 300.)])
            {
                deliver_as_appkit(&host_window, event);
            }
            (pinches.take(), PAGE_GESTURES.take())
        };
        let gpui_hears = vec![
            Some(gpui::TouchPhase::Started),
            Some(gpui::TouchPhase::Moved),
            Some(gpui::TouchPhase::Ended),
            None,
        ];
        assert_eq!(
            gesture(true),
            (gpui_hears.clone(), vec![]),
            "a pinch or swipe GPUI handles never reaches the page"
        );
        assert_eq!(
            gesture(false),
            (gpui_hears, vec!["magnify", "magnify", "magnify", "swipe"]),
            "a pinch or swipe GPUI leaves goes on to the page"
        );

        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Transform3D([f64; 16]);

    unsafe impl objc2::Encode for Transform3D {
        const ENCODING: objc2::Encoding =
            objc2::Encoding::Struct("CATransform3D", &[f64::ENCODING; 16]);
    }

    const IDENTITY: Transform3D = Transform3D([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]);

    fn hosted_window_scales_and_fades_the_page_beneath() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, _) = open_hosted(&platform, 49, &host_window, None);
        let page: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let renderer: Retained<AnyObject> = unsafe {
            let view: *mut AnyObject = msg_send![class!(NSView), alloc];
            let frame = Rect {
                x: 200.,
                y: 0.,
                width: 200.,
                height: 300.,
            };
            let view: *mut AnyObject = msg_send![view, initWithFrame: frame];
            let view = Retained::from_raw(view).expect("a view");
            let _: () = msg_send![&*page, addSubview: &*view];
            view
        };
        let page_id = NativeViewId::for_test(15);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        window.on_hit_test_native_view(Box::new(move |_| Some(page_id)));
        let scale_factor = window.scale_factor();
        let device = |points: f32| ScaledPixels(points * scale_factor);
        let device_bounds = |x: f32, y: f32, width: f32, height: f32| {
            scaled(
                x * scale_factor,
                y * scale_factor,
                width * scale_factor,
                height * scale_factor,
            )
        };

        // A 400 by 300 point page centered on (400, 300), shown at half size
        // and half faded.
        let mut scaled_page = page_view(15, device_bounds(300., 225., 200., 150.));
        scaled_page.content_mask.bounds = device_bounds(0., 0., 800., 600.);
        scaled_page.layout_size = size(device(400.), device(300.));
        scaled_page.scale = 0.5;
        scaled_page.opacity = 0.5;
        let mut scene = Scene::default();
        scene.insert_primitive(scaled_page);
        scene.finish();
        window.draw(&scene);
        finish_single_present(&*window);

        let container: *mut AnyObject = unsafe { msg_send![&*page, superview] };
        let layer = || -> *mut AnyObject { unsafe { msg_send![container, layer] } };
        let content_view: *mut AnyObject = unsafe { msg_send![&*host_window, contentView] };
        let center = point(device(400.), device(300.));
        let shown = erased_share(&scene, center) * shown_alpha(page_view_ptr(&page), content_view);
        assert!(
            (shown - 0.5).abs() < 0.01,
            "the page fades with its element, showing at {shown}"
        );
        let page_frame: Rect = unsafe { msg_send![&*page, frame] };
        assert_eq!(
            (page_frame.width, page_frame.height),
            (400., 300.),
            "the page keeps its layout size"
        );
        let bounds: Rect = unsafe { msg_send![container, bounds] };
        let frame: Rect = unsafe { msg_send![container, frame] };
        assert_eq!(
            frame,
            Rect {
                x: 300.,
                y: 225.,
                width: 200.,
                height: 150.
            },
            "the container is where GPUI hit-tests the page and erases for it"
        );
        assert!((bounds.width - frame.width * 2.).abs() < 1e-6);
        assert!((bounds.height - frame.height * 2.).abs() < 1e-6);
        let layer_transforms = || {
            let layer = layer();
            if layer.is_null() {
                None
            } else {
                let sublayer: Transform3D = unsafe { msg_send![layer, sublayerTransform] };
                let own: Transform3D = unsafe { msg_send![layer, transform] };
                Some((sublayer, own))
            }
        };
        let half_scale = Transform3D([
            0.5, 0., 0., 0., 0., 0.5, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ]);
        assert!(
            layer_transforms().is_none_or(|(sublayer, own)| {
                sublayer == IDENTITY && (own == IDENTITY || own == half_scale)
            }),
            "the page is scaled, never turned"
        );

        let hit_at = |x: f64, y: f64| -> *mut AnyObject {
            unsafe {
                let content_view: *mut AnyObject = msg_send![&*host_window, contentView];
                let frame_view: *mut AnyObject = msg_send![content_view, superview];
                msg_send![frame_view, hitTest: Point { x, y }]
            }
        };
        assert!(
            ptr::eq(hit_at(450., 300.), &*renderer),
            "a press reaches what shows of the page's right half"
        );
        assert!(ptr::eq(hit_at(350., 300.), &*page), "and of its left half");

        let mut scene = Scene::default();
        scene.insert_primitive(page_view(15, device_bounds(200., 150., 400., 300.)));
        scene.finish();
        window.draw(&scene);
        finish_single_present(&*window);
        let alpha: f64 = unsafe { msg_send![container, alphaValue] };
        let bounds: Rect = unsafe { msg_send![container, bounds] };
        let frame: Rect = unsafe { msg_send![container, frame] };
        assert_eq!(alpha, 1.);
        assert_eq!((bounds.x, bounds.y), (0., 0.));
        assert_eq!(
            (bounds.width, bounds.height),
            (frame.width, frame.height),
            "the page is back to exactly unscaled"
        );
        assert!(layer_transforms().is_none_or(|pair| pair == (IDENTITY, IDENTITY)));
        assert!(ptr::eq(hit_at(500., 300.), &*renderer));

        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    fn hosted_window_leaves_a_full_screen_page_to_its_window() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 53, &host_window, None);
        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let page_id = NativeViewId::for_test(17);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        window.on_hit_test_native_view(Box::new(move |_| Some(page_id)));
        let scale_factor = window.scale_factor();
        let draw = |x: f32, y: f32, width: f32, height: f32| {
            let mut scene = Scene::default();
            scene.insert_primitive(page_view(
                17,
                scaled(
                    x * scale_factor,
                    y * scale_factor,
                    width * scale_factor,
                    height * scale_factor,
                ),
            ));
            scene.finish();
            window.draw(&scene);
            finish_single_present(&*window);
        };
        let frame_of = |view: *const AnyObject| -> Rect { unsafe { msg_send![view, frame] } };
        let superview_of =
            |view: *const AnyObject| -> *mut AnyObject { unsafe { msg_send![view, superview] } };

        draw(200., 150., 400., 300.);
        let container = superview_of(&*page);
        assert_eq!(class_name(container), "GPUINativeViewContainer");

        // WebKit's element full screen moves the page into its own window.
        let full_screen: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let full_screen_frame = Rect {
            x: 0.,
            y: 0.,
            width: 1440.,
            height: 900.,
        };
        unsafe {
            let _: () = msg_send![&*page, removeFromSuperview];
            let _: () = msg_send![&*full_screen, addSubview: &*page];
            let _: () = msg_send![&*page, setFrame: full_screen_frame];
        }
        draw(100., 100., 600., 400.);
        assert_eq!(
            frame_of(&*page),
            full_screen_frame,
            "the page fills the screen"
        );
        assert!(ptr::eq(superview_of(&*page), &*full_screen));
        let container_frame = frame_of(container);
        assert_eq!(
            (container_frame.width, container_frame.height),
            (600., 400.),
            "the placeholder keeps the page's place"
        );
        let hit: *mut AnyObject =
            unsafe { msg_send![gpui_view, hitTest: Point { x: 400., y: 300. }] };
        assert!(
            !ptr::eq(hit, &*page),
            "presses don't go to a page that isn't there"
        );

        unsafe {
            let _: () = msg_send![&*page, removeFromSuperview];
            let _: () = msg_send![container, addSubview: &*page];
        }
        draw(100., 100., 600., 400.);
        let returned = frame_of(&*page);
        assert_eq!(
            (returned.x, returned.y, returned.width, returned.height),
            (0., 0., 600., 400.),
            "a page back from full screen is laid out again"
        );

        unsafe {
            let _: () = msg_send![&*page, removeFromSuperview];
            let _: () = msg_send![&*full_screen, addSubview: &*page];
        }
        drop(attachment);
        assert!(
            ptr::eq(superview_of(&*page), &*full_screen),
            "letting go of a page in full screen leaves it there"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
    }

    thread_local! {
        static SEPARATOR_ADAPTERS: RefCell<Vec<(&'static str, usize, usize)>> =
            const { RefCell::new(Vec::new()) };
    }

    fn separator_tracking_window_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder =
                ClassBuilder::new(c"GPUITestSeparatorTrackingWindow", class!(NSWindow))
                    .expect("a fresh window class");
            unsafe {
                builder.add_method(
                    sel!(registerScrollViewSeparatorTrackingAdapter:),
                    register_separator_adapter as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
                );
                builder.add_method(
                    sel!(unregisterScrollViewSeparatorTrackingAdapter:),
                    unregister_separator_adapter as extern "C" fn(_, Sel, *mut AnyObject),
                );
            }
            builder.register()
        })
    }

    extern "C" fn register_separator_adapter(
        this: &AnyObject,
        _: Sel,
        adapter: *mut AnyObject,
    ) -> Bool {
        SEPARATOR_ADAPTERS.with_borrow_mut(|calls| {
            calls.push(("register", ptr::from_ref(this) as usize, adapter as usize))
        });
        Bool::YES
    }

    extern "C" fn unregister_separator_adapter(this: &AnyObject, _: Sel, adapter: *mut AnyObject) {
        SEPARATOR_ADAPTERS.with_borrow_mut(|calls| {
            calls.push(("unregister", ptr::from_ref(this) as usize, adapter as usize))
        });
    }

    fn full_screen_placeholder_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder =
                ClassBuilder::new(c"GPUITestFullScreenPlaceholderView", class!(NSView))
                    .expect("a fresh view class");
            unsafe {
                builder.add_method(
                    sel!(scrollViewFrame),
                    placeholder_scroll_view_frame as extern "C" fn(_, Sel) -> Rect,
                );
                builder.add_method(
                    sel!(hasScrolledContentsUnderTitlebar),
                    placeholder_scrolled_under_titlebar as extern "C" fn(_, Sel) -> Bool,
                );
            }
            builder.register()
        })
    }

    extern "C" fn placeholder_scroll_view_frame(this: &AnyObject, _: Sel) -> Rect {
        unsafe {
            let bounds: Rect = msg_send![this, bounds];
            msg_send![this, convertRect: bounds, toView: ptr::null_mut::<AnyObject>()]
        }
    }

    extern "C" fn placeholder_scrolled_under_titlebar(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }

    fn a_full_screen_page_moved_to_another_window_moves_its_placeholder_registration() {
        let platform = MacPlatform::new_attached();
        let first_window = host_window(separator_tracking_window_class());
        let second_window = host_window(separator_tracking_window_class());
        let plain_window = host_window(class!(NSWindow));
        let (first, _) = open_hosted(&platform, 54, &first_window, None);
        let (second, _) = open_hosted(&platform, 55, &second_window, None);
        let (plain, _) = open_hosted(&platform, 56, &plain_window, None);
        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let page_id = NativeViewId::for_test(18);
        let attach = |window: &dyn PlatformWindow| {
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows")
        };
        let draw = |window: &dyn PlatformWindow| {
            let scale_factor = window.scale_factor();
            let mut scene = Scene::default();
            scene.insert_primitive(page_view(
                18,
                scaled(
                    100. * scale_factor,
                    100. * scale_factor,
                    600. * scale_factor,
                    400. * scale_factor,
                ),
            ));
            scene.finish();
            window.draw(&scene);
            finish_single_present(window);
        };
        let frame_of = |view: *const AnyObject| -> Rect { unsafe { msg_send![view, frame] } };
        let superview_of =
            |view: *const AnyObject| -> *mut AnyObject { unsafe { msg_send![view, superview] } };
        let window_of =
            |view: *const AnyObject| -> *mut AnyObject { unsafe { msg_send![view, window] } };
        let take_calls = || SEPARATOR_ADAPTERS.with_borrow_mut(std::mem::take);
        let address = |object: *const AnyObject| object as usize;
        let full_screen: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let enter_full_screen = |window: &AnyObject| -> Retained<AnyObject> {
            let container = superview_of(&*page);
            assert_eq!(class_name(container), "GPUINativeViewContainer");
            unsafe {
                let placeholder: Retained<AnyObject> =
                    msg_send![full_screen_placeholder_class(), new];
                let _: () = msg_send![&*page, removeFromSuperview];
                let _: () = msg_send![container, addSubview: &*placeholder];
                let _: () = msg_send![&*full_screen, addSubview: &*page];
                if window.class() == separator_tracking_window_class() {
                    let _: Bool = msg_send![
                        window,
                        registerScrollViewSeparatorTrackingAdapter: &*placeholder
                    ];
                }
                placeholder
            }
        };

        let first_attachment = attach(&*first);
        draw(&*first);
        let placeholder = enter_full_screen(&first_window);
        take_calls();

        drop(first_attachment);
        assert_eq!(
            take_calls(),
            vec![(
                "unregister",
                address(&*first_window),
                address(&*placeholder)
            )],
            "letting go of a page in full screen unregisters its placeholder from the old window"
        );
        assert!(
            ptr::eq(superview_of(&*page), &*full_screen),
            "the page stays in full screen"
        );

        let second_attachment = attach(&*second);
        assert_eq!(
            take_calls(),
            vec![("register", address(&*second_window), address(&*placeholder))],
            "the placeholder registers with the window the page moved to"
        );
        assert!(ptr::eq(superview_of(&*page), &*full_screen));
        assert_eq!(
            class_name(superview_of(&*placeholder)),
            "GPUINativeViewContainer"
        );
        assert!(ptr::eq(window_of(&*placeholder), &*second_window));
        draw(&*second);
        let placeholder_frame = frame_of(&*placeholder);
        assert_eq!(
            (placeholder_frame.width, placeholder_frame.height),
            (600., 400.),
            "the placeholder holds the page's place in its new window"
        );

        unsafe {
            let container = superview_of(&*placeholder);
            let _: () = msg_send![
                &*second_window,
                unregisterScrollViewSeparatorTrackingAdapter: &*placeholder
            ];
            let _: () = msg_send![&*placeholder, removeFromSuperview];
            let _: () = msg_send![&*page, removeFromSuperview];
            let _: () = msg_send![container, addSubview: &*page];
        }
        take_calls();
        draw(&*second);
        assert!(ptr::eq(window_of(&*page), &*second_window));
        let returned = frame_of(&*page);
        assert_eq!(
            (returned.x, returned.y, returned.width, returned.height),
            (0., 0., 600., 400.),
            "the page comes back from full screen into the window it moved to"
        );

        let placeholder = enter_full_screen(&second_window);
        take_calls();
        drop(second_attachment);
        let plain_attachment = attach(&*plain);
        assert_eq!(
            take_calls(),
            vec![(
                "unregister",
                address(&*second_window),
                address(&*placeholder)
            )],
            "AppKit's own window takes the placeholder's registration"
        );
        assert!(ptr::eq(window_of(&*placeholder), &*plain_window));
        assert!(ptr::eq(superview_of(&*page), &*full_screen));

        drop(plain_attachment);
        drop((first, second, plain));
        drain_window_teardown(platform.as_ref());
        unsafe {
            for window in [&first_window, &second_window, &plain_window] {
                let _: () = msg_send![&**window, close];
            }
        }
    }

    fn is_opaque(window: &AnyObject) -> bool {
        let opaque: Bool = unsafe { msg_send![window, isOpaque] };
        opaque.as_bool()
    }

    thread_local! {
        static HOST_VISIBLE: Cell<bool> = const { Cell::new(false) };
    }

    fn display_link_host() -> Retained<AnyObject> {
        extern "C" fn occlusion_state(_: &AnyObject, _: Sel) -> usize {
            usize::from(HOST_VISIBLE.get()) << 1
        }
        static CLASS: OnceLock<&AnyClass> = OnceLock::new();
        host_window(CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new(c"GPUIDisplayLinkHost", class!(NSWindow)).unwrap();
            unsafe {
                builder.add_method(
                    sel!(occlusionState),
                    occlusion_state as extern "C" fn(_, Sel) -> usize,
                );
            }
            builder.register()
        }))
    }

    fn set_host_visible(host: &AnyObject, visible: bool) {
        HOST_VISIBLE.set(visible);
        unsafe {
            let name = ns_string(c"NSWindowDidChangeOcclusionStateNotification");
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, postNotificationName: &*name, object: host];
        }
    }

    fn start_link_burst(window: &dyn PlatformWindow) {
        if window.debug_state()["frame_source"]["attached"] == true {
            return;
        }
        let wake = window.frame_waker().unwrap();
        window.on_request_frame(Box::new(move |options| {
            if options.target_presented_at.is_none() {
                wake();
            }
        }));
        window.schedule_frame();
        assert!(run_main_queue_until(
            || window.debug_state()["frame_source"]["attached"] == true
        ));
    }

    fn hosted_window_will_close_stops_display_link_immediately() {
        let platform = MacPlatform::new_attached();
        let host = display_link_host();
        let (window, _) = open_hosted(&platform, 110, &host, None);
        set_host_visible(&host, true);
        let state = window.debug_state();
        if state["frame_source"]["kind"] == "CAMetalDisplayLink"
            && state["present_mode"]["direct_present"] == true
        {
            let mut scene = Scene::default();
            scene.finish();
            assert!(window.draw_first_frame(&scene));
            let first = window.debug_state();
            assert_eq!(first["frame_source"]["attached"], false, "{first}");
            assert_eq!(first["renderer"]["display_link_attached"], false, "{first}");
        }
        start_link_burst(&*window);
        assert_eq!(window.debug_state()["frame_source"]["attached"], true);
        let _: () = unsafe { msg_send![&*host, close] };
        let state = window.debug_state();
        assert_eq!(state["frame_source"]["attached"], false, "{state}");
        assert_eq!(state["renderer"]["display_link_attached"], false);
    }

    fn cv_display_link_fallback_renders_and_handles_occlusion() {
        let platform = MacPlatform::new_attached();
        let host = display_link_host();
        let (window, _) = open_hosted(&platform, 111, &host, None);
        let window: Rc<dyn PlatformWindow> = window.into();
        assert_eq!(
            window.debug_state()["frame_source"]["kind"],
            "CVDisplayLink"
        );
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(scaled(0., 0., 200., 200.), gpui::red()));
        scene.finish();
        let (draws, mut drew) = counter();
        let weak = Rc::downgrade(&window);
        window.on_request_frame(Box::new(move |_| {
            if let Some(window) = weak.upgrade()
                && window.draw(&scene)
            {
                drew();
            }
        }));
        for _ in 0..2 {
            let before = draws.get();
            set_host_visible(&host, true);
            assert_eq!(window.debug_state()["frame_source"]["attached"], true);
            assert!(run_main_queue_until(|| draws.get() >= before + 2));
            set_host_visible(&host, false);
            assert_eq!(window.debug_state()["frame_source"]["attached"], false);
        }
    }

    fn a_frame_moves_the_traffic_lights_as_it_presents(id: u64) {
        let platform = MacPlatform::new_attached();
        let host = display_link_host();
        let (window, _) = open_hosted(&platform, id, &host, None);
        let window: Rc<dyn PlatformWindow> = window.into();
        window.set_traffic_light_origin(point(px(20.), px(16.)));
        set_host_visible(&host, true);
        run_main_queue(0.1);
        let settled = close_button_frame(&host);
        let seen = Rc::new(Cell::new(None));
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let host = host.clone();
            let seen = seen.clone();
            move |options| {
                if seen.get().is_some() {
                    return;
                }
                let window = window.upgrade().unwrap();
                let presents = || {
                    let state = window.debug_state();
                    (
                        state["renderer"]["material_change_presents"]
                            .as_u64()
                            .unwrap_or(0),
                        state["renderer"]["presents_with_transaction"] == true,
                    )
                };
                let (presents_before, _) = presents();
                window.set_traffic_light_origin(point(px(40.), px(30.)));
                let during_render = close_button_frame(&host);
                let mut scene = Scene::default();
                scene.insert_primitive(solid_quad(scaled(0., 0., 200., 200.), gpui::red()));
                scene.finish();
                let drew = window.draw(&scene);
                let (presents_after, transactional) = presents();
                seen.set(Some((
                    options.target_presented_at.is_none(),
                    during_render,
                    drew,
                    transactional || presents_after > presents_before,
                )));
            }
        }));
        window.frame_waker().unwrap()();
        assert!(
            run_main_queue_until(|| seen.get().is_some()),
            "no frame: {}",
            window.debug_state()
        );
        let source = window.debug_state()["frame_source"]["kind"].clone();
        let (discrete, during_render, drew, with_transaction) = seen.get().unwrap();
        assert!(
            discrete || source != "CAMetalDisplayLink",
            "a lone wake from idle presents a discrete frame outside the display link: {}",
            window.debug_state()
        );
        assert_eq!(
            during_render, settled,
            "{source}: a render that moves the traffic lights leaves the buttons for its frame, or a screen refresh shows them at the new layout's spot over the old one"
        );
        assert!(drew, "{source}: the frame draws");
        assert!(
            with_transaction,
            "{source}: the frame that moves the buttons presents in the Core Animation transaction that moves them"
        );
        assert!(
            run_main_queue_until(|| close_button_frame(&host) != settled),
            "{source}: the buttons move once their frame presents"
        );
        set_host_visible(&host, false);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn hosted_window_can_be_replaced_at_once() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let red: Retained<AnyObject> = unsafe {
            msg_send![class!(NSColor), colorWithSRGBRed: 1f64, green: 0f64, blue: 0f64, alpha: 1f64]
        };
        let content_view: *mut AnyObject = unsafe {
            let _: () = msg_send![&*host_window, setOpaque: Bool::YES];
            let _: () = msg_send![&*host_window, setBackgroundColor: &*red];
            msg_send![&*host_window, contentView]
        };
        let close_button = close_button_frame(&host_window);

        let (first, _) = open_hosted(&platform, 51, &host_window, None);
        first.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        first.set_traffic_light_origin(point(px(30.), px(24.)));
        drop(first);
        assert!(
            is_opaque(&host_window),
            "closing a hosted window hands the host its chrome back at once"
        );
        assert_eq!(close_button_frame(&host_window), close_button);

        let (second, second_view) = open_hosted(&platform, 52, &host_window, None);
        second.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        second.set_traffic_light_origin(point(px(40.), px(30.)));
        let moved = close_button_frame(&host_window);
        run_main_queue(0.2);
        assert!(
            !is_opaque(&host_window),
            "the first window's teardown leaves the second window's chrome alone"
        );
        assert_eq!(close_button_frame(&host_window), moved);
        assert_eq!(
            shown_classes(content_view),
            ["GPUIBackdropBlurView", "GPUIView"]
        );
        assert_eq!(subviews(content_view).last().copied(), Some(second_view));

        drop(second);
        run_main_queue(0.2);
        assert!(is_opaque(&host_window));
        let background: *mut AnyObject = unsafe { msg_send![&*host_window, backgroundColor] };
        let restored: Bool = unsafe { msg_send![background, isEqual: &*red] };
        assert!(restored.as_bool());
        assert_eq!(close_button_frame(&host_window), close_button);
        assert!(subviews(content_view).is_empty());

        let (third, _) = open_hosted(&platform, 53, &host_window, None);
        third.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        unsafe {
            let _: () = msg_send![&*host_window, close];
        }
        drop(third);
        run_main_queue(0.2);
        assert!(
            subviews(content_view).is_empty(),
            "a closed host still gets its views back"
        );
    }

    fn unhandled_text_commands_come_back_as_their_key_once() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 81, &host_window, None);
        let keys = Rc::new(RefCell::new(Vec::new()));
        window.on_input(Box::new({
            let keys = keys.clone();
            move |input| {
                if let PlatformInput::KeyDown(key_down) = input {
                    keys.borrow_mut().push(key_down.keystroke.key.clone());
                }
                DispatchEventResult {
                    propagate: false,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));

        let left_arrow = unsafe {
            let characters = ns_string(c"\u{F702}");
            let window_number: isize = msg_send![&*host_window, windowNumber];
            let event: *mut AnyObject = msg_send![
                class!(NSEvent),
                keyEventWithType: 10usize,
                location: Point { x: 0., y: 0. },
                modifierFlags: (1usize << 23) | (1usize << 21),
                timestamp: 0f64,
                windowNumber: window_number,
                context: ptr::null_mut::<AnyObject>(),
                characters: &*characters,
                charactersIgnoringModifiers: &*characters,
                isARepeat: Bool::NO,
                keyCode: 123u16
            ];
            Retained::retain(event).expect("a key event")
        };
        unsafe {
            let _: () = msg_send![gpui_view, keyDown: &*left_arrow];
        }
        assert_eq!(
            *keys.borrow(),
            ["left"],
            "AppKit's moveLeft: reaches GPUI's bindings as the left key, once"
        );

        unsafe {
            let _: () = msg_send![gpui_view, doCommandBySelector: sel!(moveWordLeft:)];
        }
        assert_eq!(
            keys.borrow().len(),
            1,
            "a command outside a key press has no key to dispatch"
        );

        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn a_held_escape_comes_back_from_cancel_operation_still_held() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 83, &host_window, None);
        let escapes = Rc::new(RefCell::new(Vec::new()));
        window.on_input(Box::new({
            let escapes = escapes.clone();
            move |input| {
                if let PlatformInput::KeyDown(key_down) = input {
                    escapes
                        .borrow_mut()
                        .push((key_down.keystroke.key.clone(), key_down.is_held));
                }
                DispatchEventResult {
                    propagate: false,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));

        let escape = |repeat: Bool| unsafe {
            let characters = ns_string(c"\u{1b}");
            let window_number: isize = msg_send![&*host_window, windowNumber];
            let event: *mut AnyObject = msg_send![
                class!(NSEvent),
                keyEventWithType: 10usize,
                location: Point { x: 0., y: 0. },
                modifierFlags: 0usize,
                timestamp: 0f64,
                windowNumber: window_number,
                context: ptr::null_mut::<AnyObject>(),
                characters: &*characters,
                charactersIgnoringModifiers: &*characters,
                isARepeat: repeat,
                keyCode: 53u16
            ];
            Retained::retain(event).expect("a key event")
        };
        unsafe {
            let _: () = msg_send![gpui_view, keyDown: &*escape(Bool::NO)];
            let _: () = msg_send![gpui_view, keyDown: &*escape(Bool::YES)];
        }
        assert_eq!(
            *escapes.borrow(),
            [("escape".to_string(), false), ("escape".to_string(), true)],
            "AppKit's cancelOperation: hands Esc back to GPUI with its repeat flag"
        );

        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    unsafe extern "C" {
        fn class_getInstanceMethod(class: *const AnyClass, selector: Sel) -> *mut c_void;
        fn method_setImplementation(method: *mut c_void, imp: *const c_void) -> *const c_void;
    }

    thread_local! {
        static TEXT_COMMANDS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static ORIGINAL_DO_COMMAND: Cell<*const c_void> = const { Cell::new(ptr::null()) };
    }

    extern "C" fn recording_do_command(this: &AnyObject, command: Sel, selector: Sel) {
        TEXT_COMMANDS.with_borrow_mut(|commands| {
            commands.push(selector.name().to_string_lossy().into_owned())
        });
        let original: extern "C" fn(&AnyObject, Sel, Sel) =
            unsafe { std::mem::transmute(ORIGINAL_DO_COMMAND.get()) };
        original(this, command, selector);
    }

    fn command_key_equivalents_reach_the_keymap_before_text_commands() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 82, &host_window, None);
        let keys = Rc::new(RefCell::new(Vec::new()));
        window.on_input(Box::new({
            let keys = keys.clone();
            move |input| {
                let mut bound = false;
                if let PlatformInput::KeyDown(key_down) = input {
                    bound = key_down.keystroke.modifiers.platform && key_down.keystroke.key == "l";
                    keys.borrow_mut().push(key_down.keystroke.key.clone());
                }
                DispatchEventResult {
                    propagate: !bound,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));

        let do_command = unsafe {
            let class: *const AnyClass = msg_send![gpui_view, class];
            let method = class_getInstanceMethod(class, sel!(doCommandBySelector:));
            assert!(!method.is_null());
            let original = method_setImplementation(
                method,
                recording_do_command as extern "C" fn(&AnyObject, Sel, Sel) as *const c_void,
            );
            ORIGINAL_DO_COMMAND.set(original);
            method
        };

        let performed: Bool = unsafe {
            msg_send![gpui_view, performKeyEquivalent: &*key_event(&host_window, c"l", 37, true)]
        };
        assert!(
            performed.as_bool(),
            "the keymap's cmd-l binding takes the key"
        );
        assert_eq!(*keys.borrow(), ["l"]);

        let unbound = key_event(&host_window, c"t", 17, true);
        let performed: Bool = unsafe { msg_send![gpui_view, performKeyEquivalent: &*unbound] };
        assert!(!performed.as_bool());
        unsafe {
            let _: () = msg_send![gpui_view, keyDown: &*unbound];
        }
        assert_eq!(
            *keys.borrow(),
            ["l", "t"],
            "an unbound command key is offered to the keymap once"
        );
        assert!(
            TEXT_COMMANDS.with_borrow(|commands| commands.is_empty()),
            "command key equivalents never reach doCommandBySelector:"
        );

        let left_arrow = unsafe {
            let characters = ns_string(c"\u{F702}");
            let window_number: isize = msg_send![&*host_window, windowNumber];
            let event: *mut AnyObject = msg_send![
                class!(NSEvent),
                keyEventWithType: 10usize,
                location: Point { x: 0., y: 0. },
                modifierFlags: (1usize << 23) | (1usize << 21),
                timestamp: 0f64,
                windowNumber: window_number,
                context: ptr::null_mut::<AnyObject>(),
                characters: &*characters,
                charactersIgnoringModifiers: &*characters,
                isARepeat: Bool::NO,
                keyCode: 123u16
            ];
            Retained::retain(event).expect("a key event")
        };
        unsafe {
            let _: () = msg_send![gpui_view, keyDown: &*left_arrow];
        }
        assert_eq!(
            TEXT_COMMANDS.with_borrow(|commands| commands.clone()),
            ["moveLeft:"],
            "the recorder sees the text commands AppKit sends"
        );

        unsafe {
            method_setImplementation(do_command, ORIGINAL_DO_COMMAND.get());
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    thread_local! {
        static INSERTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static ORIGINAL_INSERT: Cell<*const c_void> = const { Cell::new(ptr::null()) };
    }

    extern "C" fn recording_insert_text(
        this: &AnyObject,
        command: Sel,
        text: *mut AnyObject,
        range: objc2_foundation::NSRange,
    ) {
        let inserted = unsafe {
            let is_attributed: Bool = msg_send![text, isKindOfClass: class!(NSAttributedString)];
            let plain: *mut AnyObject = if is_attributed.as_bool() {
                msg_send![text, string]
            } else {
                text
            };
            let utf8: *const c_char = msg_send![plain, UTF8String];
            CStr::from_ptr(utf8).to_string_lossy().into_owned()
        };
        INSERTED.with_borrow_mut(|texts| texts.push(inserted));
        let original: extern "C" fn(&AnyObject, Sel, *mut AnyObject, objc2_foundation::NSRange) =
            unsafe { std::mem::transmute(ORIGINAL_INSERT.get()) };
        original(this, command, text, range);
    }

    fn option_letters_reach_the_input_method_after_the_keymap_declines_them() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 84, &host_window, None);
        let keys = Rc::new(RefCell::new(Vec::new()));
        window.on_input(Box::new({
            let keys = keys.clone();
            move |input| {
                if let PlatformInput::KeyDown(key_down) = input {
                    keys.borrow_mut().push(key_down.keystroke.key.clone());
                }
                DispatchEventResult {
                    propagate: true,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        let accepted: Bool = unsafe { msg_send![&*host_window, makeFirstResponder: gpui_view] };
        assert!(accepted.as_bool());
        let insert = unsafe {
            let class: *const AnyClass = msg_send![gpui_view, class];
            let method = class_getInstanceMethod(class, sel!(insertText:replacementRange:));
            assert!(!method.is_null());
            let original = method_setImplementation(
                method,
                recording_insert_text
                    as extern "C" fn(&AnyObject, Sel, *mut AnyObject, objc2_foundation::NSRange)
                    as *const c_void,
            );
            ORIGINAL_INSERT.set(original);
            method
        };
        INSERTED.with_borrow_mut(Vec::clear);

        let option_s = option_key_event(&host_window, c"s", c"\xc3\x9f", 1);
        let performed: Bool = unsafe { msg_send![gpui_view, performKeyEquivalent: &*option_s] };
        assert!(!performed.as_bool(), "no binding takes Option+S");
        unsafe {
            let _: () = msg_send![gpui_view, keyDown: &*option_s];
        }
        assert_eq!(
            INSERTED.with_borrow(|texts| texts.clone()),
            ["\u{df}"],
            "the key down after the declined key equivalent types its character"
        );
        assert_eq!(*keys.borrow(), ["s"], "the keymap is offered Option+S once");

        unsafe {
            method_setImplementation(insert, ORIGINAL_INSERT.get());
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn option_delete_event(window: &AnyObject) -> Retained<AnyObject> {
        option_key_event(window, c"\x7f", c"\x7f", 51)
    }

    fn option_key_event(
        window: &AnyObject,
        key: &CStr,
        typed: &CStr,
        key_code: u16,
    ) -> Retained<AnyObject> {
        let characters = ns_string(typed);
        let plain = ns_string(key);
        unsafe {
            let window_number: isize = msg_send![window, windowNumber];
            let event: *mut AnyObject = msg_send![
                class!(NSEvent),
                keyEventWithType: 10usize,
                location: Point { x: 0., y: 0. },
                modifierFlags: 1usize << 19,
                timestamp: 0f64,
                windowNumber: window_number,
                context: ptr::null_mut::<AnyObject>(),
                characters: &*characters,
                charactersIgnoringModifiers: &*plain,
                isARepeat: Bool::NO,
                keyCode: key_code
            ];
            Retained::retain(event).expect("a key event")
        }
    }

    fn a_key_down_follows_only_its_own_declined_key_equivalent() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(class!(NSWindow));
        let (window, gpui_view) = open_hosted(&platform, 85, &host_window, None);
        let keys = Rc::new(RefCell::new(Vec::new()));
        let bound = Rc::new(Cell::new(true));
        window.on_input(Box::new({
            let keys = keys.clone();
            let bound = bound.clone();
            move |input| {
                let mut taken = false;
                if let PlatformInput::KeyDown(key_down) = input {
                    keys.borrow_mut().push(key_down.keystroke.key.clone());
                    taken = bound.get();
                }
                DispatchEventResult {
                    propagate: !taken,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        let accepted: Bool = unsafe { msg_send![&*host_window, makeFirstResponder: gpui_view] };
        assert!(accepted.as_bool());
        let do_command = unsafe {
            let class: *const AnyClass = msg_send![gpui_view, class];
            let method = class_getInstanceMethod(class, sel!(doCommandBySelector:));
            let original = method_setImplementation(
                method,
                recording_do_command as extern "C" fn(&AnyObject, Sel, Sel) as *const c_void,
            );
            ORIGINAL_DO_COMMAND.set(original);
            method
        };
        TEXT_COMMANDS.with_borrow_mut(Vec::clear);

        let first = option_delete_event(&host_window);
        let performed: Bool = unsafe { msg_send![gpui_view, performKeyEquivalent: &*first] };
        assert!(
            performed.as_bool(),
            "a binding takes the first Option+Delete"
        );
        let later = option_delete_event(&host_window);
        unsafe {
            let _: () = msg_send![gpui_view, keyDown: &*later];
        }
        assert_eq!(
            *keys.borrow(),
            ["backspace", "backspace"],
            "a later press of the same key still goes to the keymap"
        );

        bound.set(false);
        keys.borrow_mut().clear();
        TEXT_COMMANDS.with_borrow_mut(Vec::clear);
        let declined = option_delete_event(&host_window);
        let performed: Bool = unsafe { msg_send![gpui_view, performKeyEquivalent: &*declined] };
        if !performed.as_bool() {
            unsafe {
                let _: () = msg_send![gpui_view, keyDown: &*declined];
            }
        }
        assert_eq!(
            TEXT_COMMANDS.with_borrow(|commands| commands.clone()),
            ["deleteWordBackward:"],
            "one press reaches the input method once"
        );

        unsafe {
            method_setImplementation(do_command, ORIGINAL_DO_COMMAND.get());
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn text_view_string(view: &AnyObject) -> String {
        unsafe {
            let string: *mut AnyObject = msg_send![view, string];
            let utf8: *const c_char = msg_send![string, UTF8String];
            CStr::from_ptr(utf8).to_string_lossy().into_owned()
        }
    }

    fn option_keys_reach_a_focused_page_editor() {
        let platform = MacPlatform::new_attached();
        let host_window = host_window(forwarding_window_class());
        let (window, gpui_view) = open_hosted(&platform, 83, &host_window, None);
        let keys = Rc::new(RefCell::new(Vec::new()));
        let (interruptions, mut interrupt) = counter();
        window.on_input(Box::new({
            let keys = keys.clone();
            move |input| {
                if matches!(input, PlatformInput::KeySequenceInterrupted) {
                    interrupt();
                }
                if let PlatformInput::KeyDown(key_down) = input {
                    keys.borrow_mut().push(key_down.keystroke.key.clone());
                }
                DispatchEventResult {
                    propagate: true,
                    default_prevented: false,
                    invalidated: false,
                }
            }
        }));
        window.on_key_down_before_native_view(Box::new(|_| false));
        let page: Retained<AnyObject> = unsafe {
            let view: *mut AnyObject = msg_send![class!(NSTextView), alloc];
            let view: *mut AnyObject = msg_send![view, initWithFrame: Rect {
                x: 0.,
                y: 0.,
                width: 600.,
                height: 100.,
            }];
            Retained::from_raw(view).expect("a text view")
        };
        unsafe {
            let text = ns_string(c"hello world");
            let _: () = msg_send![&*page, setString: &*text];
            let _: () = msg_send![&*page, setSelectedRange: objc2_foundation::NSRange::new(11, 0)];
        }
        let page_id = NativeViewId::for_test(8);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to hosted windows");
        let mut scene = Scene::default();
        scene.insert_primitive(page_view(8, scaled(0., 0., 1200., 1000.)));
        scene.finish();
        window.draw(&scene);
        finish_single_present(&*window);
        window.set_focused_native_view(Some(page_id));
        let first_responder: *mut AnyObject = unsafe { msg_send![&*host_window, firstResponder] };
        assert!(ptr::eq(first_responder, &*page));

        let do_command = unsafe {
            let class: *const AnyClass = msg_send![gpui_view, class];
            let method = class_getInstanceMethod(class, sel!(doCommandBySelector:));
            assert!(!method.is_null());
            let original = method_setImplementation(
                method,
                recording_do_command as extern "C" fn(&AnyObject, Sel, Sel) as *const c_void,
            );
            ORIGINAL_DO_COMMAND.set(original);
            method
        };
        TEXT_COMMANDS.with_borrow_mut(Vec::clear);

        let option_delete = option_delete_event(&host_window);
        let performed: Bool =
            unsafe { msg_send![gpui_view, performKeyEquivalent: &*option_delete] };
        assert!(
            !performed.as_bool(),
            "the GPUI view leaves a page's Option+Delete to the window"
        );
        assert!(
            keys.borrow().is_empty(),
            "the GPUI view doesn't dispatch a key the window delivers to the page"
        );
        unsafe {
            let performed: Bool = msg_send![&*host_window, performKeyEquivalent: &*option_delete];
            assert!(!performed.as_bool());
            let _: () = msg_send![&*host_window, sendEvent: &*option_delete];
        }
        assert!(
            TEXT_COMMANDS.with_borrow(|commands| commands.is_empty()),
            "the GPUI view's input method never sees a key while the page has keyboard input"
        );
        assert_eq!(
            text_view_string(&page),
            "hello ",
            "the page deletes the word, with no stray characters"
        );
        assert_eq!(
            *keys.borrow(),
            ["backspace"],
            "the keymap is offered the key once"
        );

        unsafe {
            method_setImplementation(do_command, ORIGINAL_DO_COMMAND.get());
        }

        let (shortcuts, mut take_shortcut) = counter();
        window.on_key_down_before_native_view(Box::new(move |event| {
            if event.keystroke.modifiers.alt {
                take_shortcut();
                return true;
            }
            false
        }));
        let press_option_l = || unsafe {
            let event = option_key_event(&host_window, c"l", c"@", 37);
            let performed: Bool = msg_send![&*host_window, performKeyEquivalent: &*event];
            performed.as_bool()
        };
        assert!(
            press_option_l(),
            "the editor gets the key before the main menu"
        );
        assert_eq!(text_view_string(&page), "hello @");
        assert_eq!(shortcuts.get(), 0, "the editor gets the character first");
        assert_eq!(interruptions.get(), 1, "typing interrupts a pending chord");
        assert_eq!(
            *keys.borrow(),
            ["backspace"],
            "the editor's character never reaches the keymap"
        );

        unsafe {
            let _: () = msg_send![&*page, setEditable: Bool::NO];
        }
        let first_responder: *mut AnyObject = unsafe { msg_send![&*host_window, firstResponder] };
        assert!(ptr::eq(first_responder, &*page));
        assert!(press_option_l());
        assert_eq!(shortcuts.get(), 1, "the read-only page leaves the shortcut");
        assert_eq!(interruptions.get(), 1, "the shortcut can finish a chord");
        assert_eq!(text_view_string(&page), "hello @");

        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn html_only_clipboard_reads_as_plain_text_on_the_main_thread() {
        unsafe {
            let pasteboard: Retained<AnyObject> =
                msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let html = ns_string(c"public.html");
            let types: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*html];
            let _: isize = msg_send![
                &*pasteboard,
                declareTypes: &*types,
                owner: ptr::null_mut::<AnyObject>()
            ];
            let markup = c"<p>Hello <b>rich</b> w&ouml;rld</p>";
            let data: Retained<AnyObject> = msg_send![
                class!(NSData),
                dataWithBytes: markup.as_ptr().cast::<c_void>(),
                length: markup.count_bytes()
            ];
            let written: Bool = msg_send![&*pasteboard, setData: &*data, forType: &*html];
            assert!(written.as_bool());
            let name: *mut AnyObject = msg_send![&*pasteboard, name];
            let name: *const c_char = msg_send![name, UTF8String];
            let name = CStr::from_ptr(name).to_string_lossy().into_owned();

            let item = gpui_macos::read_pasteboard_with_name(&name)
                .expect("HTML-only clipboard content reads as text");
            assert_eq!(
                item.text().as_deref().map(str::trim_end),
                Some("Hello rich w\u{f6}rld")
            );
            let _: () = msg_send![&*pasteboard, releaseGlobally];
        }
    }

    fn own_window_tears_down_with_its_glass() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(61)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        window.set_backdrop_layer(Some(BackdropLayerSpec::default()));
        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let page_id = NativeViewId::for_test(9);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to a GPUI window");
        let mut scene = Scene::default();
        scene.insert_primitive(page_view(9, scaled(0., 0., 800., 600.)));
        scene.insert_liquid_glass(region(1, scaled(40., 40., 400., 200.), Some(3)));
        scene.insert_liquid_glass(region(2, scaled(500., 40., 200., 200.), Some(3)));
        scene.finish();
        window.draw(&scene);
        drop(window);
        drop(attachment);
        drain_window_teardown(platform.as_ref());
    }

    fn metal_layer(window: &dyn PlatformWindow) -> *mut AnyObject {
        let RawWindowHandle::AppKit(handle) = window.window_handle().unwrap().as_raw() else {
            panic!("an AppKit view");
        };
        unsafe { msg_send![handle.ns_view.as_ptr().cast::<AnyObject>(), layer] }
    }

    fn layer_contents(layer: *mut AnyObject) -> *mut AnyObject {
        unsafe { msg_send![layer, contents] }
    }

    fn bound_surface(layer: *mut AnyObject) -> *mut AnyObject {
        let surface = layer_contents(layer);
        assert!(!surface.is_null());
        let bound: Bool = unsafe { msg_send![surface, isKindOfClass: class!(IOSurface)] };
        assert!(bound.as_bool(), "Metal still queued at native layout");
        surface
    }

    fn first_frame_scene() -> Scene {
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(scaled(20., 20., 40., 40.), gpui::red()));
        scene.finish();
        scene
    }

    fn first_frame_window(id: u64) -> (Rc<dyn PlatformWindow>, Rc<Cell<usize>>, Rc<Cell<usize>>) {
        let platform = MacPlatform::new_attached();
        let window: Rc<dyn PlatformWindow> = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(id)).into(),
                window_params(None),
            )
            .expect("a window")
            .into();
        let requested = Rc::new(Cell::new(0));
        let presented = Rc::new(Cell::new(0));
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let requested = requested.clone();
            let presented = presented.clone();
            move |request| {
                requested.set(requested.get() + 1);
                let window = window.upgrade().unwrap();
                if request.require_presentation && window.draw(&first_frame_scene()) {
                    presented.set(presented.get() + 1);
                }
            }
        }));
        (window, requested, presented)
    }

    fn a_first_frame_whose_link_cannot_start_is_served_when_its_drawable_lands() {
        let (window, requested, presented) = first_frame_window(145);
        assert_eq!(window.debug_state()["films_while_hidden"], true);
        gpui_macos::refuse_display_links(&*window).expect("refuse the link");
        let hold = gpui_macos::hold_drawable_fetches(&*window).expect("hold the fetch");
        assert!(
            !window.draw_first_frame(&first_frame_scene()),
            "the first frame finds its drawable still out: {}",
            window.debug_state()
        );
        assert_eq!(window.debug_state()["frame_source"]["attached"], false);
        assert_eq!(presented.get(), 0);
        drop(hold);
        assert!(
            run_main_queue_until(|| presented.get() == 1),
            "the landed drawable serves the first frame without input: requested {}, {}",
            requested.get(),
            window.debug_state()
        );
        let served = requested.get();
        run_main_queue(0.25);
        assert_eq!(
            requested.get(),
            served,
            "nothing more is asked once it is shown"
        );
    }

    fn hidden_first_frame(id: u64, fallback: bool) -> (usize, usize, u32) {
        let (window, requested, presented) = first_frame_window(id);
        assert!(
            run_main_queue_until(|| window.debug_state()["occlusion_state_visible"] == false),
            "the window settles hidden: {}",
            window.debug_state()
        );
        if !fallback {
            gpui_macos::switch_off_frame_fallback(&*window).expect("switch the fallback off");
        }
        let hold = gpui_macos::hold_drawable_fetches(&*window).expect("hold the fetch");
        assert!(!window.draw_first_frame(&first_frame_scene()));
        drop(hold);
        gpui_macos::wait_for_drawable(&*window).expect("the fetch lands");
        run_main_queue(0.25);
        let served = gpui_macos::frame_fallback_served(&*window).expect("the fallback's count");
        (requested.get(), presented.get(), served)
    }

    fn a_hidden_first_frame_stays_quiet_after_its_drawable_lands() {
        let with = hidden_first_frame(146, true);
        let without = hidden_first_frame(147, false);
        println!(
            "attached_macos: hidden first frame (requested, presented, served by the fallback): with {with:?}, without {without:?}"
        );
        assert_eq!(
            with.2, 0,
            "the fallback serves no frame in a window nobody can see"
        );
        assert_eq!(
            (with.0, with.1),
            (without.0, without.1),
            "the fallback adds no frame to a hidden window"
        );
    }

    fn a_draw_while_its_drawable_is_still_being_fetched_draws_nothing_until_it_lands() {
        let platform = MacPlatform::new_attached();
        let window = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(144)).into(),
                window_params(None),
            )
            .expect("a window");
        let scene = {
            let mut scene = Scene::default();
            scene.insert_primitive(solid_quad(scaled(20., 20., 40., 40.), gpui::red()));
            scene.finish();
            scene
        };
        assert!(
            drawn(&*window, &scene),
            "first draw: {}",
            window.debug_state()
        );
        let unavailable = || window.debug_state()["renderer"]["unavailable_drawables"].clone();
        let pending = || window.debug_state()["renderer"]["drawable_acquisition_pending"].clone();
        assert_eq!(unavailable(), 0);
        let hold = gpui_macos::hold_drawable_fetches(&*window).expect("hold the fetch");
        assert!(
            !window.draw(&scene),
            "a draw while its drawable is still being fetched draws nothing: {}",
            window.debug_state()
        );
        assert_eq!(unavailable(), 1);
        assert_eq!(pending(), true, "the fetch is still out");
        drop(hold);
        gpui_macos::wait_for_drawable(&*window).expect("the held fetch lands");
        assert_eq!(pending(), false);
        assert!(
            drawn(&*window, &scene),
            "the next draw gets it: {}",
            window.debug_state()
        );
        assert_eq!(unavailable(), 1);
    }

    fn moving_chrome_uses_one_presentation_clock() {
        let platform = MacPlatform::new_attached();
        let mut params = window_params(None);
        params.titlebar = Some(gpui::TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(18.), px(26.))),
            ..Default::default()
        });
        let window = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(143)).into(),
                params,
            )
            .expect("a titled window");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let ns_window = gpui_ns_window(&*window);
        let content: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
        let parent: *mut AnyObject = unsafe { msg_send![content, superview] };
        let root: *mut AnyObject = unsafe { msg_send![parent, layer] };
        let layer = metal_layer(&*window);
        let modes = || unsafe {
            let transaction: Bool = msg_send![layer, presentsWithTransaction];
            let vsync: Bool = msg_send![layer, displaySyncEnabled];
            (transaction.as_bool(), vsync.as_bool())
        };
        let scale = window.scale_factor();
        let draw = |x: f32, steady: bool| {
            let mut scene = Scene::default();
            scene.traffic_lights = Some((point(px(x + 18.), px(26.)), 1.));
            scene.insert_visual_effect(opaque_band(
                scaled(x * scale, 9. * scale, 240. * scale, 480. * scale),
                1.,
            ));
            scene.insert_primitive(solid_quad(
                scaled((x + 95.) * scale, 25. * scale, 16. * scale, 16. * scale),
                gpui::red(),
            ));
            scene.insert_primitive(solid_quad(
                scaled((x + 232.) * scale, 90. * scale, 8. * scale, 12. * scale),
                gpui::red(),
            ));
            if steady {
                scene.insert_primitive(solid_quad(
                    scaled(395. * scale, 295. * scale, 10. * scale, 10. * scale),
                    gpui::red(),
                ));
            }
            scene.finish();
            assert!(
                drawn(&*window, &scene),
                "draw at {x}: {}",
                window.debug_state()
            );
        };
        let previous_surface = Cell::new(std::ptr::null_mut());
        let capture = layer_compositor(800, 600);
        let step = |x: i32| {
            let before = window_button_origins(ns_window);
            draw(x as f32, false);
            assert_eq!(modes(), (true, true), "transaction lost during draw at {x}");
            let deferred = || window.debug_state()["renderer"]["deferred_presents_pending"] == 1;
            let handed_off = deferred();
            if handed_off {
                assert_eq!(window_button_origins(ns_window), before);
            } else {
                assert_eq!(window_button_origins(ns_window)[0].0, f64::from(x + 18));
            }
            gpui_macos::wait_for_last_frame(&*window).expect("rendered chrome");
            if handed_off {
                let seen = buttons_seen_at(ns_window, BEFORE_GPUI_COMMIT, || {
                    assert!(run_main_queue_until(|| !deferred()));
                });
                assert_eq!(seen[0], before, "GPU completion moved the buttons at {x}");
            }
            let surface = bound_surface(layer);
            assert_ne!(
                previous_surface.replace(surface),
                surface,
                "rewrote the visible surface at {x}"
            );
            unsafe {
                let _: () = msg_send![class!(CATransaction), flush];
            }
            assert_eq!(modes(), (true, true), "transaction lost at commit at {x}");
            let [(close, _), _, (green, _)] = window_button_origins(ns_window);
            assert_eq!(close, f64::from(x + 18));
            let effect = shown_subview_at(
                content,
                "GPUIVisualEffectView",
                f64::from((x + 1).max(2)),
                150.,
            );
            let panel: Rect = unsafe { msg_send![effect, frame] };
            let right = panel.x + panel.width;
            assert_eq!(right, close + 222.);
            let frame = capture(mirror_layer_tree(root));
            let red = |column, row| {
                let [r, g, b, _] = frame.at(column, row);
                r > 0.8 && g < 0.2 && b < 0.2
            };
            let edge = (0..800)
                .rfind(|&column| red(column, 96) || red(column, 600 - 96))
                .expect("Metal panel edge")
                + 1;
            assert_eq!(edge as f64, right, "Metal edge at {x}");
            let center = close + 85.;
            assert!(green + 14. < center - 8.);
            if center >= 0. {
                assert!(
                    red(center as usize, 33) || red(center as usize, 600 - 33),
                    "Metal toggle missing at {center} with panel at {x}"
                );
            }
            run_main_queue(0.02);
            handed_off
        };
        let positions = [
            -232, -201, -132, -84, -46, -21, -32, 9, -66, -128, -201, -235, -32, 9,
        ];
        let mut handed_off = 0;
        for x in positions {
            handed_off += usize::from(objc2::rc::autoreleasepool(|_| step(x)));
            let state = window.debug_state();
            let renderer = &state["renderer"];
            assert_eq!(
                renderer["transaction_presents_handed_off"], handed_off,
                "at {x}"
            );
            assert_eq!(
                renderer["deferred_presents_presented"], handed_off,
                "at {x}"
            );
            assert_eq!(renderer["deferred_presents_pending"], 0, "at {x}");
            assert_eq!(renderer["layouts_held_for_present"], 0, "at {x}");
            assert_eq!(renderer["deferred_presents_superseded"], 0, "at {x}");
        }
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("stall the first steady frame");
        draw(9., true);
        let during_handoff = layer_contents(layer);
        stall.release();
        assert_eq!(
            during_handoff,
            previous_surface.get(),
            "the window switched to an unready Metal queue"
        );
        let held = capture(mirror_layer_tree(root));
        assert!([96, 600 - 96].iter().any(|&row| {
            let [r, g, b, _] = held.at(245, row);
            r > 0.8 && g < 0.2 && b < 0.2
        }));
        gpui_macos::wait_for_last_frame(&*window).expect("rendered steady chrome");
        assert!(run_main_queue_until(
            || window.debug_state()["renderer"]["deferred_presents_pending"] == 0
        ));
        assert_ne!(
            bound_surface(layer),
            previous_surface.get(),
            "steady draw did not replace the visible surface"
        );
        assert_eq!(
            modes(),
            (true, true),
            "steady frames must not expose the pre-motion Metal queue"
        );
        assert!(
            run_main_queue_until(|| {
                let [r, g, b, _] = capture(mirror_layer_tree(root)).at(400, 300);
                r > 0.8 && g < 0.2 && b < 0.2
            }),
            "the first steady frame did not reach the screen"
        );
        let mut scene = sliding_fade(15, scale);
        scene.traffic_lights = Some((point(px(30.), px(26.)), 1.));
        assert!(drawn(&*window, &scene));
        gpui_macos::wait_for_last_frame(&*window).expect("composited chrome");
        assert!(run_main_queue_until(
            || window.debug_state()["renderer"]["deferred_presents_pending"] == 0
        ));
        let group = shown_subview_at(content, "GPUICompositedGroupView", 2., 150.);
        let overlay = subviews(group)
            .into_iter()
            .find(|view| class_name(*view) == "GPUICompositedContentView")
            .expect("Metal overlay");
        let overlay_layer = unsafe { msg_send![overlay, layer] };
        assert_ne!(bound_surface(layer), bound_surface(overlay_layer));
        for x in [9., 9., -32., -32., 9., 9.] {
            let previous = bound_surface(layer);
            draw(x, true);
            gpui_macos::wait_for_last_frame(&*window).expect("rendered after group retirement");
            assert!(run_main_queue_until(
                || window.debug_state()["renderer"]["deferred_presents_pending"] == 0
            ));
            assert_ne!(bound_surface(layer), previous);
            let [r, g, b, _] = capture(mirror_layer_tree(root)).at(400, 300);
            assert!(r > 0.8 && g < 0.2 && b < 0.2, "lost steady pixels at {x}");
        }
    }

    fn finish_single_present(window: &dyn PlatformWindow) {
        let pending = || window.debug_state()["renderer"]["deferred_presents_pending"].clone();
        if pending() != 0 {
            assert_eq!(pending(), 1);
            gpui_macos::wait_for_last_frame(window).expect("rendered deferred frame");
            assert!(run_main_queue_until(|| pending() == 0));
        }
    }

    fn own_window_presents_material_changes_with_the_transaction() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(63)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let presents = |window: &dyn PlatformWindow| {
            let state = window.debug_state();
            assert_eq!(state["renderer"]["presents_with_transaction"], false);
            state["renderer"]["material_change_presents"]
                .as_u64()
                .expect("the window counts its material change presents")
        };
        let draw = |glass_alpha: Option<f32>, material_alpha: Option<f32>| {
            let mut scene = Scene::default();
            if let Some(alpha) = glass_alpha {
                let mut glass = region(1, scaled(40., 40., 400., 200.), None);
                glass.alpha = alpha;
                scene.insert_liquid_glass(glass);
            }
            if let Some(alpha) = material_alpha {
                scene.insert_visual_effect(material_region(scaled(500., 40., 200., 200.), alpha));
            }
            scene.finish();
            window.draw(&scene);
        };
        let before = presents(&*window);
        let steps: [(&str, Option<f32>, Option<f32>, u64); 8] = [
            ("glass appears", Some(1.), None, 1),
            ("the same scene again", Some(1.), None, 0),
            ("glass fades", Some(0.4), None, 0),
            ("a material appears", Some(0.4), Some(1.), 1),
            ("the material fades", Some(0.4), Some(0.3), 0),
            ("glass goes", None, Some(0.3), 1),
            ("the material goes", None, None, 1),
            ("nothing again", None, None, 0),
        ];
        let mut count = before;
        for (step, glass, material, added) in steps {
            draw(glass, material);
            finish_single_present(&*window);
            count += added;
            assert_eq!(presents(&*window), count, "{step}");
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn own_window_presents_native_view_motion_with_the_transaction() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(64)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let page_id = NativeViewId::for_test(11);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast::<c_void>()) }
                .expect("native views attach to a GPUI window");
        let presents = |window: &dyn PlatformWindow| {
            let state = window.debug_state();
            assert_eq!(state["renderer"]["presents_with_transaction"], false);
            state["renderer"]["material_change_presents"]
                .as_u64()
                .expect("the window counts its material change presents")
        };
        let draw_at = |x: Option<f32>| {
            let mut scene = Scene::default();
            if let Some(x) = x {
                scene.insert_primitive(page_view(11, scaled(x, 40., 600. - x, 500.)));
            }
            scene.finish();
            window.draw(&scene);
        };
        let before = presents(&*window);
        let steps: [(&str, Option<f32>, u64); 6] = [
            ("native view appears", Some(190.), 1),
            ("stationary native view", Some(190.), 0),
            ("sidebar slides halfway", Some(100.), 1),
            ("sidebar closes", Some(9.), 1),
            ("stationary closed", Some(9.), 0),
            ("native view hides", None, 1),
        ];
        let mut count = before;
        for (step, x, added) in steps {
            draw_at(x);
            finish_single_present(&*window);
            count += added;
            assert_eq!(presents(&*window), count, "{step}");
        }
        drop(window);
        drop(attachment);
        drain_window_teardown(platform.as_ref());
    }

    fn page_view_ptr(page: &AnyObject) -> *mut AnyObject {
        ptr::from_ref(page).cast_mut()
    }

    fn erased_share(scene: &Scene, at: gpui::Point<ScaledPixels>) -> f64 {
        let kept = scene
            .native_views
            .iter()
            .filter(|view| {
                view.bounds
                    .intersect(&view.content_mask.bounds)
                    .contains(&at)
            })
            .map(|view| 1. - f64::from(view.opacity.clamp(0., 1.)))
            .product::<f64>();
        1. - kept
    }

    fn shown_alpha(view: *mut AnyObject, content_view: *mut AnyObject) -> f64 {
        let mut alpha = 1.;
        let mut view = view;
        while !view.is_null() && view != content_view {
            let hidden: Bool = unsafe { msg_send![view, isHidden] };
            if hidden.as_bool() {
                return 0.;
            }
            let own: f64 = unsafe { msg_send![view, alphaValue] };
            alpha *= own;
            view = unsafe { msg_send![view, superview] };
        }
        alpha
    }

    fn shown_subview_at(
        content_view: *mut AnyObject,
        class_prefix: &str,
        x: f64,
        y: f64,
    ) -> *mut AnyObject {
        let content_bounds: Rect = unsafe { msg_send![content_view, bounds] };
        let content_height = content_bounds.height;
        subviews(content_view)
            .into_iter()
            .find(|view| {
                let hidden: Bool = unsafe { msg_send![*view, isHidden] };
                let frame: Rect = unsafe { msg_send![*view, frame] };
                let flipped_y = content_height - y;
                !hidden.as_bool()
                    && class_name(*view).starts_with(class_prefix)
                    && (frame.x..frame.x + frame.width).contains(&x)
                    && (frame.y..frame.y + frame.height).contains(&flipped_y)
            })
            .unwrap_or_else(|| panic!("a shown {class_prefix} view at ({x}, {y})"))
    }

    #[link(name = "Metal", kind = "framework")]
    unsafe extern "C" {
        fn MTLCreateSystemDefaultDevice() -> *mut AnyObject;
    }

    #[link(name = "QuartzCore", kind = "framework")]
    unsafe extern "C" {
        static kCARendererColorSpace: *const AnyObject;
        static kCARendererMetalCommandQueue: *const AnyObject;
        fn CACurrentMediaTime() -> f64;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static kCGColorSpaceSRGB: *const AnyObject;
        fn CGColorSpaceCreateWithName(name: *const AnyObject) -> *mut AnyObject;
        fn CGColorSpaceRelease(space: *mut AnyObject);
    }

    struct Composite {
        width: usize,
        height: usize,
        pixels: Vec<[f32; 4]>,
    }

    impl Composite {
        fn at(&self, x: usize, y: usize) -> [f32; 4] {
            self.pixels[y * self.width + x]
        }
    }

    fn half_to_f32(bits: u16) -> f32 {
        let sign = if bits & 0x8000 != 0 { -1. } else { 1. };
        let exponent = i32::from((bits >> 10) & 0x1f);
        let mantissa = f32::from(bits & 0x3ff);
        sign * match exponent {
            0 => mantissa * 2f32.powi(-24),
            31 => f32::INFINITY,
            _ => (1. + mantissa / 1024.) * 2f32.powi(exponent - 15),
        }
    }

    fn composite_layer_tree(layer: *mut AnyObject, width: usize, height: usize) -> Composite {
        layer_compositor(width, height)(layer)
    }

    fn layer_compositor(width: usize, height: usize) -> impl Fn(*mut AnyObject) -> Composite {
        let (texture, queue, renderer) = unsafe {
            let device: Retained<AnyObject> =
                Retained::from_raw(MTLCreateSystemDefaultDevice()).expect("a Metal device");
            let descriptor: *mut AnyObject = msg_send![
                class!(MTLTextureDescriptor),
                texture2DDescriptorWithPixelFormat: 115usize,
                width: width,
                height: height,
                mipmapped: Bool::NO
            ];
            let _: () = msg_send![descriptor, setUsage: 5usize];
            let _: () = msg_send![descriptor, setStorageMode: 0usize];
            let texture: Retained<AnyObject> =
                msg_send![&*device, newTextureWithDescriptor: descriptor];
            let queue: Retained<AnyObject> = msg_send![&*device, newCommandQueue];
            let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            let keys = [kCARendererColorSpace, kCARendererMetalCommandQueue];
            let values = [space.cast_const(), Retained::as_ptr(&queue)];
            let options: *mut AnyObject = msg_send![
                class!(NSDictionary),
                dictionaryWithObjects: values.as_ptr(),
                forKeys: keys.as_ptr(),
                count: 2usize
            ];
            let renderer: Retained<AnyObject> = msg_send![
                class!(CARenderer),
                rendererWithMTLTexture: &*texture,
                options: options
            ];
            CGColorSpaceRelease(space);
            (texture, queue, renderer)
        };
        move |layer| unsafe {
            let renderer = Retained::as_ptr(&renderer).cast_mut();
            let bounds = Rect {
                x: 0.,
                y: 0.,
                width: width as f64,
                height: height as f64,
            };
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: Bool::YES];
            let _: () = msg_send![renderer, setLayer: layer];
            let _: () = msg_send![renderer, setBounds: bounds];
            let _: () = msg_send![class!(CATransaction), commit];
            let _: () = msg_send![class!(CATransaction), flush];
            let begin_frame: unsafe extern "C" fn(*mut AnyObject, Sel, f64, *mut c_void) =
                std::mem::transmute(objc2::ffi::objc_msgSend as *const c_void);
            begin_frame(
                renderer,
                sel!(beginFrameAtTime:timeStamp:),
                CACurrentMediaTime(),
                ptr::null_mut(),
            );
            let _: () = msg_send![renderer, addUpdateRect: bounds];
            let _: () = msg_send![renderer, render];
            let _: () = msg_send![renderer, endFrame];
            let done: *mut AnyObject = msg_send![&*queue, commandBuffer];
            let _: () = msg_send![done, commit];
            let _: () = msg_send![done, waitUntilCompleted];
            let _: () = msg_send![renderer, setLayer: ptr::null_mut::<AnyObject>()];
            let _: () = msg_send![class!(CATransaction), flush];
            let mut halves = vec![0u16; width * height * 4];
            #[repr(C)]
            struct Region {
                origin: [usize; 3],
                size: [usize; 3],
            }
            unsafe impl objc2::Encode for Region {
                const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
                    "?",
                    &[
                        objc2::Encoding::Struct(
                            "?",
                            &[usize::ENCODING, usize::ENCODING, usize::ENCODING],
                        ),
                        objc2::Encoding::Struct(
                            "?",
                            &[usize::ENCODING, usize::ENCODING, usize::ENCODING],
                        ),
                    ],
                );
            }
            let region = Region {
                origin: [0, 0, 0],
                size: [width, height, 1],
            };
            let _: () = msg_send![
                &*texture,
                getBytes: halves.as_mut_ptr().cast::<c_void>(),
                bytesPerRow: width * 8,
                fromRegion: region,
                mipmapLevel: 0usize
            ];
            Composite {
                width,
                height,
                pixels: halves
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| {
                        [
                            half_to_f32(pixel[0]),
                            half_to_f32(pixel[1]),
                            half_to_f32(pixel[2]),
                            half_to_f32(pixel[3]),
                        ]
                    })
                    .collect(),
            }
        }
    }

    fn mirror_layer_tree(layer: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            let is_shape: Bool = msg_send![layer, isKindOfClass: class!(CAShapeLayer)];
            let copy: *mut AnyObject = if is_shape.as_bool() {
                let copy: *mut AnyObject = msg_send![class!(CAShapeLayer), layer];
                let path: *const objc2_core_graphics::CGPath = msg_send![layer, path];
                let _: () = msg_send![copy, setPath: path];
                let fill: *const objc2_core_graphics::CGColor = msg_send![layer, fillColor];
                let _: () = msg_send![copy, setFillColor: fill];
                let rule: *mut AnyObject = msg_send![layer, fillRule];
                let _: () = msg_send![copy, setFillRule: rule];
                copy
            } else {
                msg_send![class!(CALayer), layer]
            };
            let bounds: Rect = msg_send![layer, bounds];
            let position: Point = msg_send![layer, position];
            let anchor: Point = msg_send![layer, anchorPoint];
            let _: () = msg_send![copy, setBounds: bounds];
            let _: () = msg_send![copy, setAnchorPoint: anchor];
            let _: () = msg_send![copy, setPosition: position];
            let opacity: f32 = msg_send![layer, opacity];
            let _: () = msg_send![copy, setOpacity: opacity];
            let hidden: Bool = msg_send![layer, isHidden];
            let _: () = msg_send![copy, setHidden: hidden];
            let grouped: Bool = msg_send![layer, allowsGroupOpacity];
            let _: () = msg_send![copy, setAllowsGroupOpacity: grouped];
            let clips: Bool = msg_send![layer, masksToBounds];
            let _: () = msg_send![copy, setMasksToBounds: clips];
            let radius: f64 = msg_send![layer, cornerRadius];
            let _: () = msg_send![copy, setCornerRadius: radius];
            let corners: usize = msg_send![layer, maskedCorners];
            let _: () = msg_send![copy, setMaskedCorners: corners];
            let scale: f64 = msg_send![layer, contentsScale];
            let _: () = msg_send![copy, setContentsScale: scale];
            let contents_rect: Rect = msg_send![layer, contentsRect];
            let _: () = msg_send![copy, setContentsRect: contents_rect];
            let gravity: *mut AnyObject = msg_send![layer, contentsGravity];
            let _: () = msg_send![copy, setContentsGravity: gravity];
            let background: *const objc2_core_graphics::CGColor = msg_send![layer, backgroundColor];
            let _: () = msg_send![copy, setBackgroundColor: background];
            let contents: *mut AnyObject = msg_send![layer, contents];
            let _: () = msg_send![copy, setContents: contents];
            let mask: *mut AnyObject = msg_send![layer, mask];
            if !mask.is_null() {
                let _: () = msg_send![copy, setMask: mirror_layer_tree(mask)];
            }
            let sublayers: *mut AnyObject = msg_send![layer, sublayers];
            if !sublayers.is_null() {
                let count: usize = msg_send![sublayers, count];
                for index in 0..count {
                    let sublayer: *mut AnyObject = msg_send![sublayers, objectAtIndex: index];
                    let name = class_name(sublayer);
                    if name.contains("Backdrop") || name.contains("Chameleon") {
                        continue;
                    }
                    let _: () = msg_send![copy, addSublayer: mirror_layer_tree(sublayer)];
                }
            }
            copy
        }
    }

    fn opaque_band(bounds: Bounds<ScaledPixels>, alpha: f32) -> VisualEffectRegion {
        VisualEffectRegion {
            id: 41,
            layers: Some(std::sync::Arc::new(VisualEffectLayers {
                tint: Some(gpui::rgba(0x2a4a7aff)),
                gradients: BackdropGradients::default(),
                grain: None,
                display_p3: true,
            })),
            corner_radii: gpui::Corners::all(ScaledPixels(0.)),
            ..material_region(bounds, alpha)
        }
    }

    fn own_window_fades_a_material_and_its_content_as_one_layer() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(71)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let ns_window = gpui_ns_window(&*window);
        let content_view: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
        let frame_view: *mut AnyObject = unsafe { msg_send![content_view, superview] };
        let root: *mut AnyObject = unsafe { msg_send![frame_view, layer] };
        let scale = window.scale_factor();
        let device = |x: f32, y: f32, width: f32, height: f32| {
            scaled(x * scale, y * scale, width * scale, height * scale)
        };
        let under = gpui::Hsla::from(gpui::rgb(0xe68c33));
        let text = gpui::white();
        let edge = gpui::white().opacity(0.5);
        enum Look {
            Under,
            Rest,
            Group(f32),
            PerElement(f32),
        }
        let scene_for = |look: Look| {
            let mut scene = Scene::default();
            scene.insert_primitive(solid_quad(device(0., 0., 800., 600.), under));
            let (group, element) = match look {
                Look::Under => {
                    scene.finish();
                    return scene;
                }
                Look::Rest => (None, 1.),
                Look::Group(alpha) => (Some(alpha), 1.),
                Look::PerElement(alpha) => (None, alpha),
            };
            if let Some(alpha) = group {
                scene.push_group(alpha);
            }
            scene.insert_visual_effect(opaque_band(device(100., 100., 400., 400.), element));
            scene.insert_primitive(solid_quad(
                device(150., 150., 200., 40.),
                text.opacity(element),
            ));
            scene.insert_primitive(solid_quad(
                device(150., 250., 200., 40.),
                edge.opacity(element),
            ));
            if group.is_some() {
                scene.pop_group();
            }
            scene.finish();
            scene
        };
        let composited = |key: &str| {
            window.debug_state()["composited_groups"][key]
                .as_u64()
                .expect("the window counts its composited groups")
        };
        let layer = metal_layer(&*window);
        let composite = layer_compositor(800, 600);
        let capture = |look: Look| {
            objc2::rc::autoreleasepool(|_| {
                let moves_group = matches!(look, Look::Group(_)) || composited("placed") != 0;
                let previous = layer_contents(layer);
                let scene = scene_for(look);
                assert!(drawn(&*window, &scene));
                gpui_macos::wait_for_last_frame(&*window).expect("rendered fade frame");
                assert!(run_main_queue_until(
                    || window.debug_state()["renderer"]["deferred_presents_pending"] == 0
                ));
                if moves_group {
                    assert_ne!(
                        bound_surface(layer),
                        previous,
                        "stale base at group handoff"
                    );
                    unsafe {
                        let _: () = msg_send![class!(CATransaction), flush];
                    }
                } else {
                    run_main_queue(0.15);
                }
                composite(mirror_layer_tree(root))
            })
        };
        let under_shot = capture(Look::Under);
        let rest_shot = capture(Look::Rest);
        assert_eq!(
            composited("live"),
            0,
            "a material at rest has no layer of its own"
        );
        let frames_before = composited("frames");
        let per_element_shot = capture(Look::PerElement(0.3));
        assert_eq!(composited("frames"), frames_before);
        let group_shot = capture(Look::Group(0.3));
        assert_eq!(composited("live"), 1, "a fading material gets one layer");
        assert_eq!(composited("frames"), frames_before + 1);
        let subview_classes = shown_classes(content_view);
        assert!(
            subview_classes
                .iter()
                .rev()
                .take_while(|class| class.as_str() != "GPUIView")
                .any(|class| class == "GPUICompositedGroupView"),
            "the faded group sits in front of GPUI's view: {subview_classes:?}"
        );
        let text_row = [170usize, 600 - 170]
            .into_iter()
            .max_by(|a, b| {
                let gap =
                    |row: usize| (rest_shot.at(250, row)[0] - rest_shot.at(250, 300)[0]).abs();
                gap(*a).total_cmp(&gap(*b))
            })
            .unwrap_or(170);
        let flipped = text_row != 170;
        let row = |y: usize| if flipped { 599 - y } else { y };
        let samples = [
            ("text", 250, row(170)),
            ("edge", 250, row(270)),
            ("band", 250, row(400)),
            ("outside", 650, row(300)),
        ];
        let alpha = 0.3f32;
        let level = 1. / 255.;
        let fraction = |shot: &Composite, x: usize, y: usize| {
            let (rest, base, shown) = (rest_shot.at(x, y), under_shot.at(x, y), shot.at(x, y));
            let channel = (0..3)
                .max_by(|a, b| {
                    (rest[*a] - base[*a])
                        .abs()
                        .total_cmp(&(rest[*b] - base[*b]).abs())
                })
                .unwrap_or(0);
            (shown[channel] - base[channel]) / (rest[channel] - base[channel])
        };
        for (shot_name, shot) in [("per element", &per_element_shot), ("group", &group_shot)] {
            println!(
                "attached_macos: {shot_name} fade at 30%: text {:.4}, edge {:.4}, band {:.4}, text against band {:.4}",
                fraction(shot, 250, row(170)),
                fraction(shot, 250, row(270)),
                fraction(shot, 250, row(400)),
                fraction(shot, 250, row(170)) / fraction(shot, 250, row(400)),
            );
        }
        let mut worst = 0f32;
        for (name, x, y) in samples {
            let (rest, base, shown) =
                (rest_shot.at(x, y), under_shot.at(x, y), group_shot.at(x, y));
            for channel in 0..3 {
                let expected = alpha * rest[channel] + (1. - alpha) * base[channel];
                let error = (shown[channel] - expected).abs();
                worst = worst.max(error);
                assert!(
                    error <= level,
                    "{name} channel {channel}: {} where group opacity gives {expected} (rest {}, under {})",
                    shown[channel],
                    rest[channel],
                    base[channel]
                );
            }
        }
        let text_against_band =
            fraction(&group_shot, 250, row(170)) / fraction(&group_shot, 250, row(400));
        assert!(
            (text_against_band - 1.).abs()
                <= level
                    / (rest_shot.at(250, row(170))[0] - under_shot.at(250, row(170))[0])
                        .abs()
                        .max(level),
            "text reads {text_against_band} against the band"
        );
        println!(
            "attached_macos: grouped fade matches group opacity to {:.5} ({:.2} levels)",
            worst,
            worst * 255.
        );

        let torn_down = composited("torn_down");
        let settled = capture(Look::Rest);
        assert_eq!(composited("live"), 0, "the layer goes when the fade ends");
        assert_eq!(composited("torn_down"), torn_down + 1);
        assert!(
            !shown_classes(content_view)
                .iter()
                .any(|class| class == "GPUICompositedGroupView"),
            "no composited view is left behind"
        );
        for (x, y) in [(250, row(170)), (250, row(400)), (650, row(300))] {
            for channel in 0..3 {
                assert!(
                    (settled.at(x, y)[channel] - rest_shot.at(x, y)[channel]).abs() <= level,
                    "the settled frame matches the frame before the fade at {x},{y} channel {channel}: {:?} against {:?}",
                    settled.at(x, y),
                    rest_shot.at(x, y)
                );
            }
        }
        let fade_frames = |grouped: bool| {
            let mut times = (1..=18)
                .map(|step| {
                    let alpha = step as f32 / 19.;
                    let scene = scene_for(if grouped {
                        Look::Group(alpha)
                    } else {
                        Look::PerElement(alpha)
                    });
                    let started = std::time::Instant::now();
                    assert!(
                        window.draw(&scene),
                        "grouped={grouped}, alpha={alpha}: {}",
                        window.debug_state()
                    );
                    let spent = started.elapsed().as_secs_f64() * 1000.;
                    run_main_queue(0.02);
                    spent
                })
                .collect::<Vec<_>>();
            times.sort_by(f64::total_cmp);
            let mean = times.iter().sum::<f64>() / times.len() as f64;
            (mean, times[times.len() / 2], times[times.len() - 1])
        };
        let (element_mean, element_median, element_max) = fade_frames(false);
        let before = composited("frames");
        let (group_mean, group_median, group_max) = fade_frames(true);
        assert_eq!(composited("frames") - before, 18);
        assert_eq!(window.debug_state()["renderer"]["unavailable_drawables"], 0);
        println!(
            "attached_macos: a fading frame takes {group_mean:.2} ms mean, {group_median:.2} median, {group_max:.2} max composited; {element_mean:.2}, {element_median:.2}, {element_max:.2} per element"
        );

        let _ = (under_shot.height, rest_shot.width);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn composite_effect_view(
        content_view: *mut AnyObject,
        width: usize,
        height: usize,
    ) -> Composite {
        let effects: Vec<*mut AnyObject> = subviews(content_view)
            .into_iter()
            .filter(|view| class_name(*view) == "GPUIVisualEffectView")
            .collect();
        assert_eq!(effects.len(), 1, "one effect view");
        unsafe {
            let layer: *mut AnyObject = msg_send![effects[0], layer];
            let copy = mirror_layer_tree(layer);
            let _: () = msg_send![copy, setAnchorPoint: Point { x: 0.5, y: 0.5 }];
            let _: () = msg_send![
                copy,
                setPosition: Point {
                    x: width as f64 / 2.,
                    y: height as f64 / 2.,
                }
            ];
            composite_layer_tree(copy, width, height)
        }
    }

    fn set_window_appearance(ns_window: *mut AnyObject, name: &CStr) {
        unsafe {
            let appearance: *mut AnyObject =
                msg_send![class!(NSAppearance), appearanceNamed: &*ns_string(name)];
            assert!(!appearance.is_null(), "{name:?} is an appearance");
            let _: () = msg_send![ns_window, setAppearance: appearance];
        }
    }

    fn a_bare_system_region_follows_its_window_into_dark_without_a_redraw() {
        const WIDTH: usize = 200;
        const HEIGHT: usize = 300;
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(94)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let ns_window = gpui_ns_window(&*window);
        let is_key: Bool = unsafe { msg_send![ns_window, isKeyWindow] };
        assert!(!is_key.as_bool(), "the test process never activates");
        let content_view: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
        let scale = window.scale_factor();
        set_window_appearance(ns_window, c"NSAppearanceNameAqua");
        let bare = VisualEffectRegion {
            state: VisualEffectState::FollowsWindowActiveState,
            appearance: BackdropAppearance::System,
            layers: None,
            corner_radii: gpui::Corners::all(ScaledPixels(0.)),
            ..material_region(
                scaled(
                    100. * scale,
                    100. * scale,
                    WIDTH as f32 * scale,
                    HEIGHT as f32 * scale,
                ),
                1.,
            )
        };
        let mut scene = Scene::default();
        scene.insert_visual_effect(bare);
        scene.finish();
        assert!(drawn(&*window, &scene));
        let settle = || {
            run_main_queue(0.15);
            unsafe {
                let _: () = msg_send![ns_window, displayIfNeeded];
            }
            run_main_queue(0.05);
            composite_effect_view(content_view, WIDTH, HEIGHT).at(WIDTH / 2, HEIGHT / 2)
        };
        let light = settle();
        assert!(
            light[3] >= 0.999 && light[0] > 0.5,
            "a light window shows the opaque light material: {light:?}"
        );
        set_window_appearance(ns_window, c"NSAppearanceNameDarkAqua");
        let dark = settle();
        assert!(
            dark[3] >= 0.999,
            "turning dark without a redraw covers what is behind the region: {dark:?}"
        );
        assert!(dark[0] < 0.5, "and shows the dark material: {dark:?}");
        set_window_appearance(ns_window, c"NSAppearanceNameAqua");
        let light_again = settle();
        assert!(
            light_again[3] >= 0.999 && light_again[0] > 0.5,
            "back in light, no dark backing is left over: {light_again:?}"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn pinned_appearance(view: *mut AnyObject) -> Option<String> {
        unsafe {
            let appearance: *mut AnyObject = msg_send![view, appearance];
            if appearance.is_null() {
                return None;
            }
            let name: *mut AnyObject = msg_send![appearance, name];
            let text: *const c_char = msg_send![name, UTF8String];
            Some(CStr::from_ptr(text).to_string_lossy().into_owned())
        }
    }

    fn layout_observation_hooks_appkits_crash_handler() {
        if let Some(method) = class!(NSApplication).class_method(sel!(_crashOnException:)) {
            let original = method.implementation();
            gpui_macos::observe_layout_exceptions(Some(|_| {}));
            gpui_macos::observe_layout_exceptions(None);
            assert!(!std::ptr::fn_addr_eq(original, method.implementation()));
        }
    }

    fn assert_glass_content_inherits_appearance(view: *mut AnyObject) {
        let adaptive: isize = unsafe { msg_send![view, _adaptiveAppearance] };
        assert_eq!(adaptive, 1);
        let mut descendants = subviews(view);
        while let Some(child) = descendants.pop() {
            if class_name(child).contains("ContentHolderView") {
                assert_eq!(pinned_appearance(child), None);
                return;
            }
            descendants.extend(subviews(child));
        }
        panic!("missing glass content holder");
    }

    fn classic_window_glass_pins_its_window_side_until_the_next_frame() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(95)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let ns_window = gpui_ns_window(&*window);
        let content_view: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
        set_window_appearance(ns_window, c"NSAppearanceNameDarkAqua");
        let mut scene = Scene::default();
        scene.insert_liquid_glass(region(1, scaled(40., 40., 200., 100.), None));
        scene.finish();
        let pinned = || {
            subviews(content_view)
                .into_iter()
                .filter(|view| class_name(*view).starts_with("GPUILiquidGlass"))
                .map(pinned_appearance)
                .collect::<Vec<_>>()
        };
        let pending = || {
            window.debug_state()["renderer"]["deferred_presents_pending"]
                .as_u64()
                .expect("the window reports its pending presents")
        };
        let draw = || {
            window.draw(&scene);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while pending() > 0 && std::time::Instant::now() < deadline {
                run_main_queue(0.02);
            }
            assert_eq!(pending(), 0, "the frame and its layout are presented");
            if window.liquid_glass_available() {
                let _: () = unsafe { msg_send![ns_window, layoutIfNeeded] };
                let glass = subviews(content_view)
                    .into_iter()
                    .find(|view| class_name(*view) == "GPUILiquidGlassView")
                    .unwrap();
                assert_glass_content_inherits_appearance(glass);
            }
            pinned()
        };
        let dark = [Some("NSAppearanceNameDarkAqua".to_string())];
        let light = [Some("NSAppearanceNameAqua".to_string())];

        assert_eq!(draw(), dark, "glass in a dark window pins dark");
        set_window_appearance(ns_window, c"NSAppearanceNameAqua");
        assert_eq!(
            pinned(),
            dark,
            "AppKit's switch leaves pinned glass alone until GPUI draws"
        );
        assert_eq!(draw(), light, "the next frame pins the new side");
        set_window_appearance(ns_window, c"NSAppearanceNameDarkAqua");
        assert_eq!(draw(), dark, "glass pins dark again");
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    extern "C" fn fullscreen_test_style_mask(this: &AnyObject, _: Sel) -> usize {
        let superclass = AnyClass::get(c"GPUITestFullscreenBackdropWindow")
            .and_then(AnyClass::superclass)
            .unwrap();
        let mask: usize = unsafe { msg_send![super(this, superclass), styleMask] };
        mask | (usize::from(TEST_FULLSCREEN.get()) << 14)
    }

    extern "C" fn hosted_fullscreen_test_style_mask(this: &AnyObject, _: Sel) -> usize {
        let mask: usize = unsafe { msg_send![super(this, class!(NSWindow)), styleMask] };
        mask | (usize::from(TEST_FULLSCREEN.get()) << 14)
    }

    fn a_hosted_window_updates_its_backdrop_on_fullscreen_notifications() {
        let platform = MacPlatform::new_attached();
        let mut subclass =
            ClassBuilder::new(c"GPUITestHostedFullscreenBackdropWindow", class!(NSWindow)).unwrap();
        unsafe {
            subclass.add_method(
                sel!(styleMask),
                hosted_fullscreen_test_style_mask as extern "C" fn(_, Sel) -> usize,
            );
        }
        let host = host_window(subclass.register());
        let delegate: Retained<AnyObject> = unsafe { msg_send![class!(NSObject), new] };
        let content: *mut AnyObject = unsafe {
            let _: () = msg_send![&*host, setDelegate: &*delegate];
            msg_send![&*host, contentView]
        };
        let notify = |name: &CStr| unsafe {
            let name = ns_string(name);
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, postNotificationName: &*name, object: &*host];
        };
        let blur_shown = || {
            shown_classes(content)
                .iter()
                .any(|name| name == "GPUIBackdropBlurView")
        };

        TEST_FULLSCREEN.set(true);
        let (window, _) = open_hosted(&platform, 97, &host, None);
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        window.set_keeps_key_appearance(true);
        window.set_backdrop_layer(Some(BackdropLayerSpec::treatment(
            BackdropAppearance::Light,
            gpui::rgba(0xb25b6b5c),
        )));
        let scale = window.scale_factor();
        let mut scene = Scene::default();
        scene.insert_visual_effect(VisualEffectRegion {
            state: VisualEffectState::FollowsWindowActiveState,
            ..material_region(scaled(0., 0., 220. * scale, 480. * scale), 1.)
        });
        scene.finish();
        assert!(drawn(&*window, &scene));
        gpui_macos::wait_for_last_frame(&*window).expect("the hosted frame renders");
        run_main_queue(0.15);
        let effect_backing = || {
            subviews(content)
                .into_iter()
                .find(|view| class_name(*view) == "GPUIVisualEffectView")
                .and_then(effect_backing_fill)
        };
        assert!(window.is_fullscreen());
        assert!(!blur_shown(), "attaching in full screen hides the blur");
        assert_eq!(
            effect_backing().as_deref(),
            Some([41, 41, 41, 255].as_slice()),
            "attaching in full screen backs BehindWindow visual effects"
        );

        TEST_FULLSCREEN.set(false);
        notify(c"NSWindowDidExitFullScreenNotification");
        assert!(
            blur_shown(),
            "the host's exit restores the blur without a backdrop update"
        );
        assert_eq!(
            effect_backing().as_deref(),
            Some([41, 41, 41, 255].as_slice()),
            "the host's exit keeps BehindWindow visual effects backed over window content"
        );
        TEST_FULLSCREEN.set(true);
        notify(c"NSWindowDidEnterFullScreenNotification");
        assert!(!blur_shown(), "the host's next entry hides the blur");
        assert_eq!(
            effect_backing().as_deref(),
            Some([41, 41, 41, 255].as_slice()),
            "the host's next entry keeps the visual-effect backing"
        );
        TEST_FULLSCREEN.set(false);
        notify(c"NSWindowDidExitFullScreenNotification");
        assert!(blur_shown(), "the host's next exit restores the blur");
        assert_eq!(
            effect_backing().as_deref(),
            Some([41, 41, 41, 255].as_slice())
        );

        drop(window);
        run_main_queue(0.05);
        notify(c"NSWindowDidExitFullScreenNotification");
        assert!(
            subviews(content)
                .iter()
                .all(|view| !class_name(*view).starts_with("GPUIBackdrop"))
        );
        let current_delegate: *mut AnyObject = unsafe { msg_send![&*host, delegate] };
        assert!(ptr::eq(current_delegate, &*delegate));
        println!("attached_macos: hosted full-screen backdrop check passed");
    }

    fn effect_backing_fill(effect_view: *mut AnyObject) -> Option<Vec<u8>> {
        let overlay = subviews(effect_view)
            .into_iter()
            .find(|view| class_name(*view) == "GPUIBackdropHostView")?;
        unsafe {
            let layer: *mut AnyObject = msg_send![overlay, layer];
            let layers: *mut AnyObject = msg_send![layer, sublayers];
            let backing: *mut AnyObject = msg_send![layers, objectAtIndex: 0usize];
            let hidden: Bool = msg_send![backing, isHidden];
            let color: *const objc2_core_graphics::CGColor = msg_send![backing, backgroundColor];
            (!hidden.as_bool() && !color.is_null()).then(|| {
                let count = objc2_core_graphics::CGColor::number_of_components(Some(&*color));
                let components = objc2_core_graphics::CGColor::components(Some(&*color));
                std::slice::from_raw_parts(components, count)
                    .iter()
                    .map(|channel| (channel * 255.).round() as u8)
                    .collect()
            })
        }
    }

    extern "C" fn fullscreen_effect_test_style_mask(this: &AnyObject, _: Sel) -> usize {
        let superclass = AnyClass::get(c"GPUITestFullscreenEffectWindow")
            .and_then(AnyClass::superclass)
            .unwrap();
        let mask: usize = unsafe { msg_send![super(this, superclass), styleMask] };
        mask | (usize::from(TEST_FULLSCREEN.get()) << 14)
    }

    fn a_native_fullscreen_window_keeps_behind_window_effects_opaque() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(98)).into();
        let window = platform.open_window(handle, window_params(None)).unwrap();
        let ns_window = gpui_ns_window(&*window);
        window.set_keeps_key_appearance(true);
        unsafe {
            let mut subclass =
                ClassBuilder::new(c"GPUITestFullscreenEffectWindow", (*ns_window).class()).unwrap();
            subclass.add_method(
                sel!(styleMask),
                fullscreen_effect_test_style_mask as extern "C" fn(_, Sel) -> usize,
            );
            AnyObject::set_class(&*ns_window, subclass.register());
        }
        let content_view: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
        let scale = window.scale_factor();
        let notify = |selector: Sel| unsafe {
            let responds: Bool = msg_send![ns_window, respondsToSelector: selector];
            if responds.as_bool() {
                let _: *mut AnyObject = msg_send![ns_window, performSelector: selector, withObject: ptr::null_mut::<AnyObject>()];
            }
        };
        let draw_effects = |behind_appearance: BackdropAppearance,
                            material: VisualEffectMaterial| {
            let mut scene = Scene::default();
            scene.insert_visual_effect(VisualEffectRegion {
                id: 11,
                material,
                blending: VisualEffectBlending::BehindWindow,
                state: VisualEffectState::FollowsWindowActiveState,
                appearance: behind_appearance,
                ..material_region(scaled(0., 0., 220. * scale, 480. * scale), 1.)
            });
            scene.insert_visual_effect(VisualEffectRegion {
                id: 12,
                material: VisualEffectMaterial::Raw(29),
                blending: VisualEffectBlending::WithinWindow,
                state: VisualEffectState::FollowsWindowActiveState,
                appearance: BackdropAppearance::Dark,
                ..material_region(scaled(260. * scale, 0., 160. * scale, 200. * scale), 1.)
            });
            scene.finish();
            assert!(drawn(&*window, &scene));
            gpui_macos::wait_for_last_frame(&*window).expect("the effect frame renders");
            run_main_queue(0.15);
        };
        let sample = || {
            let mut behind = None;
            let mut within = None;
            for view in subviews(content_view) {
                if class_name(view) != "GPUIVisualEffectView" {
                    continue;
                }
                let blending: isize = unsafe { msg_send![view, blendingMode] };
                let fill = effect_backing_fill(view);
                if blending == 0 {
                    behind = Some(fill);
                } else {
                    within = Some(fill);
                }
            }
            (
                behind.expect("behind-window effect"),
                within.expect("within-window effect"),
            )
        };

        TEST_FULLSCREEN.set(false);
        for (appearance, material, grey) in [
            (
                BackdropAppearance::Dark,
                VisualEffectMaterial::Raw(29),
                41u8,
            ),
            (
                BackdropAppearance::Light,
                VisualEffectMaterial::Raw(13),
                235u8,
            ),
        ] {
            let expected = Some(vec![grey, grey, grey, 255]);
            draw_effects(appearance, material);
            assert_eq!(
                sample(),
                (expected.clone(), None),
                "a windowed key window backs BehindWindow over window content and keeps WithinWindow vibrancy live"
            );
            window.set_keeps_key_appearance(false);
            assert_eq!(
                sample().0,
                expected,
                "resigning key while windowed keeps identical backing"
            );
            window.set_keeps_key_appearance(true);

            notify(sel!(windowWillEnterFullScreen:));
            TEST_FULLSCREEN.set(true);
            notify(sel!(windowDidEnterFullScreen:));
            assert_eq!(
                sample(),
                (expected.clone(), None),
                "fullscreen backs BehindWindow while keeping WithinWindow clear"
            );

            window.set_keeps_key_appearance(false);
            assert_eq!(
                sample().0,
                expected,
                "resigning key keeps identical backing"
            );
            window.set_keeps_key_appearance(true);
            assert_eq!(sample(), (expected.clone(), None));

            draw_effects(appearance, material);
            assert_eq!(
                sample(),
                (expected.clone(), None),
                "redrawing in fullscreen preserves the opaque backing on frame 1"
            );

            notify(sel!(windowWillExitFullScreen:));
            TEST_FULLSCREEN.set(false);
            notify(sel!(windowDidExitFullScreen:));
            assert_eq!(
                sample(),
                (expected, None),
                "exiting fullscreen keeps BehindWindow backed and WithinWindow vibrancy live"
            );
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
        println!("attached_macos: native full-screen visual-effect check passed");
    }

    fn a_native_fullscreen_window_uses_an_opaque_backdrop() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(96)).into();
        let window = platform.open_window(handle, window_params(None)).unwrap();
        let ns_window = gpui_ns_window(&*window);
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        window.set_keeps_key_appearance(true);
        unsafe {
            let mut subclass =
                ClassBuilder::new(c"GPUITestFullscreenBackdropWindow", (*ns_window).class())
                    .unwrap();
            subclass.add_method(
                sel!(styleMask),
                fullscreen_test_style_mask as extern "C" fn(_, Sel) -> usize,
            );
            AnyObject::set_class(&*ns_window, subclass.register());
        }

        let sample = || {
            let host: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
            let blur_shown = shown_classes(host)
                .iter()
                .any(|name| name == "GPUIBackdropBlurView");
            let overlay = subviews(host)
                .into_iter()
                .find(|view| class_name(*view) == "GPUIBackdropHostView")
                .expect("the theme overlay");
            unsafe {
                let layer: *mut AnyObject = msg_send![overlay, layer];
                let layers: *mut AnyObject = msg_send![layer, sublayers];
                let backing: *mut AnyObject = msg_send![layers, objectAtIndex: 0usize];
                let hidden: Bool = msg_send![backing, isHidden];
                let color: *const objc2_core_graphics::CGColor =
                    msg_send![backing, backgroundColor];
                let fill = (!hidden.as_bool() && !color.is_null()).then(|| {
                    let count = objc2_core_graphics::CGColor::number_of_components(Some(&*color));
                    let components = objc2_core_graphics::CGColor::components(Some(&*color));
                    std::slice::from_raw_parts(components, count)
                        .iter()
                        .map(|channel| (channel * 255.).round() as u8)
                        .collect::<Vec<_>>()
                });
                (blur_shown, fill)
            }
        };
        let notify = |selector: Sel| unsafe {
            let responds: Bool = msg_send![ns_window, respondsToSelector: selector];
            if responds.as_bool() {
                let _: *mut AnyObject = msg_send![ns_window, performSelector: selector, withObject: ptr::null_mut::<AnyObject>()];
            }
        };
        let mut observed = Vec::new();
        for (name, spec, grey) in [
            (
                "Light preset",
                BackdropLayerSpec::treatment(BackdropAppearance::Light, gpui::rgba(0xb25b6b5c)),
                235,
            ),
            (
                "Dark custom grain",
                BackdropLayerSpec {
                    grain_intensity: 0.4,
                    grain_texture: gpui::GrainTexture::Grain,
                    display_p3: false,
                    ..BackdropLayerSpec::treatment(BackdropAppearance::Dark, gpui::rgba(0x4fb0795c))
                },
                41,
            ),
        ] {
            window.set_backdrop_layer(Some(spec));
            let windowed = sample();
            notify(sel!(windowWillEnterFullScreen:));
            window.set_backdrop_layer(Some(spec));
            let entering = sample();
            TEST_FULLSCREEN.set(true);
            assert!(
                window.is_fullscreen(),
                "GPUI reads the native full-screen style"
            );
            notify(sel!(windowDidEnterFullScreen:));
            let fullscreen = sample();
            window.set_keeps_key_appearance(false);
            let inactive = sample();
            window.set_keeps_key_appearance(true);
            notify(sel!(windowWillExitFullScreen:));
            notify(sel!(windowDidFailToExitFullScreen:));
            let failed_exit = sample();
            notify(sel!(windowWillExitFullScreen:));
            TEST_FULLSCREEN.set(false);
            assert!(!window.is_fullscreen());
            window.set_backdrop_layer(Some(spec));
            let exiting = sample();
            notify(sel!(windowDidExitFullScreen:));
            let restored = sample();
            notify(sel!(windowWillEnterFullScreen:));
            notify(sel!(windowDidFailToEnterFullScreen:));
            let failed_entry = sample();
            notify(sel!(windowWillEnterFullScreen:));
            notify(sel!(windowWillExitFullScreen:));
            notify(sel!(windowDidExitFullScreen:));
            let interrupted_entry = sample();
            println!(
                "{name}\nFull screen: blur {}, backing {:?}\nAfter exit: blur {}, backing {:?}",
                if fullscreen.0 { "visible" } else { "hidden" },
                fullscreen.1,
                if restored.0 { "visible" } else { "hidden" },
                restored.1
            );
            observed.push((
                grey,
                windowed,
                entering,
                fullscreen,
                inactive,
                failed_exit,
                exiting,
                restored,
                failed_entry,
                interrupted_entry,
            ));
        }
        for (
            grey,
            windowed,
            entering,
            fullscreen,
            inactive,
            failed_exit,
            exiting,
            restored,
            failed_entry,
            interrupted_entry,
        ) in observed
        {
            assert!(
                !fullscreen.0,
                "full screen must hide the behind-window blur"
            );
            assert_eq!(
                fullscreen.1.as_deref(),
                Some([grey, grey, grey, 255].as_slice())
            );
            assert_eq!(entering, fullscreen);
            assert_eq!(inactive, fullscreen);
            assert_eq!(failed_exit, fullscreen);
            assert_eq!(exiting, fullscreen);
            assert_eq!(windowed, (true, None));
            assert_eq!(restored, windowed);
            assert_eq!(failed_entry, windowed);
            assert_eq!(interrupted_entry, windowed);
        }
    }

    fn an_unfocused_dark_window_hides_what_is_behind_it() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(93)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let ns_window = gpui_ns_window(&*window);
        let is_key: Bool = unsafe { msg_send![ns_window, isKeyWindow] };
        assert!(!is_key.as_bool(), "the test process never activates");
        let content_view: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
        let frame_view: *mut AnyObject = unsafe { msg_send![content_view, superview] };
        let root: *mut AnyObject = unsafe { msg_send![frame_view, layer] };
        let scale = window.scale_factor();
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let dark = BackdropLayerSpec::default();
        assert_eq!(dark.appearance, BackdropAppearance::Dark);
        window.set_backdrop_layer(Some(dark));
        const FLOATING_WIDTH: usize = 200;
        const FLOATING_HEIGHT: usize = 400;
        const FLOATING_RADIUS: f32 = 24.;
        let floating = VisualEffectRegion {
            state: VisualEffectState::FollowsWindowActiveState,
            corner_radii: gpui::Corners::all(ScaledPixels(FLOATING_RADIUS * scale)),
            ..material_region(
                scaled(
                    500. * scale,
                    100. * scale,
                    FLOATING_WIDTH as f32 * scale,
                    FLOATING_HEIGHT as f32 * scale,
                ),
                1.,
            )
        };
        let draw = || {
            let mut scene = Scene::default();
            scene.insert_visual_effect(floating.clone());
            scene.finish();
            assert!(drawn(&*window, &scene));
            run_main_queue(0.15);
            unsafe {
                let _: () = msg_send![ns_window, displayIfNeeded];
            }
        };
        let floating_alone =
            || composite_effect_view(content_view, FLOATING_WIDTH, FLOATING_HEIGHT);
        let sidebar_alpha =
            || composite_layer_tree(mirror_layer_tree(root), 800, 600).at(150, 300)[3];
        let floating_center = (FLOATING_WIDTH / 2, FLOATING_HEIGHT / 2);
        let floating_corner = (1, 1);
        let check = |covers: bool, look: &str| {
            draw();
            let sidebar = sidebar_alpha();
            let shot = floating_alone();
            let center = shot.at(floating_center.0, floating_center.1)[3];
            let corner = shot.at(floating_corner.0, floating_corner.1)[3];
            if covers {
                assert!(
                    sidebar >= 0.999,
                    "{look}: the sidebar covers what is behind it without a blur: alpha {sidebar}"
                );
            } else {
                assert!(
                    sidebar < 0.99,
                    "{look}: the sidebar is left to the live blur: alpha {sidebar}"
                );
            }
            assert!(
                center >= 0.999,
                "{look}: the floating sidebar covers the window content under it: alpha {center}"
            );
            assert!(
                corner <= 0.01,
                "{look}: the floating sidebar's rounded corner stays clear: alpha {corner}"
            );
        };
        check(true, "unfocused");
        window.set_keeps_key_appearance(true);
        check(false, "keeping the key look");
        window.set_keeps_key_appearance(false);
        check(true, "unfocused again");
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn a_frame_without_the_fade_hides_its_layer_while_a_later_fade_waits() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(72)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let content_view: *mut AnyObject =
            unsafe { msg_send![gpui_ns_window(&*window), contentView] };
        let scale = window.scale_factor();
        let device = |x: f32, y: f32, width: f32, height: f32| {
            scaled(x * scale, y * scale, width * scale, height * scale)
        };
        let draw = |alpha: Option<f32>| {
            let mut scene = Scene::default();
            scene.insert_primitive(solid_quad(device(0., 0., 800., 600.), gpui::white()));
            if let Some(alpha) = alpha {
                scene.push_group(alpha);
            }
            scene.insert_visual_effect(opaque_band(device(100., 100., 300., 300.), 1.));
            scene.insert_primitive(solid_quad(device(150., 150., 100., 20.), gpui::black()));
            if alpha.is_some() {
                scene.pop_group();
            }
            scene.finish();
            window.draw(&scene)
        };
        let shows_layer = || {
            shown_classes(content_view)
                .iter()
                .any(|class| class == "GPUICompositedGroupView")
        };
        assert!(draw(Some(0.4)));
        run_main_queue(0.15);
        assert!(shows_layer(), "the fading frame shows its layer");
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        assert!(draw(None), "the frame without the fade is submitted");
        assert!(
            shows_layer(),
            "the layer stays with the fading frame still on screen"
        );
        assert!(draw(Some(0.6)), "the next fade is submitted behind it");
        stall.release();
        run_main_queue(0.3);
        assert!(
            shows_layer(),
            "the newest fade shows its layer once the frames behind the stall present"
        );
        assert_eq!(
            window.debug_state()["composited_groups"]["live"],
            1,
            "one layer for the newest fade"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    const VISIBLE_FADE_ENV: &str = "GPUI_ATTACHED_VISIBLE_FADE";
    const SLIDE_STEPS: usize = 30;

    fn sliding_fade(step: usize, scale: f32) -> Scene {
        let device = |x: f32, y: f32, width: f32, height: f32| {
            scaled(x * scale, y * scale, width * scale, height * scale)
        };
        let progress = (step + 1) as f32 / (SLIDE_STEPS + 1) as f32;
        let x = -240. + 260. * progress;
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(device(0., 0., 800., 600.), gpui::white()));
        scene.push_group(progress.clamp(0.05, 0.95));
        scene.insert_visual_effect(opaque_band(device(x, 20., 240., 500.), 1.));
        scene.insert_primitive(solid_quad(device(x + 20., 60., 160., 16.), gpui::black()));
        scene.pop_group();
        scene.finish();
        scene
    }

    fn a_sliding_fade_never_presents_through_the_display_link(shown: bool) -> bool {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(92)).into();
        let window = platform
            .open_window(
                handle,
                WindowParams {
                    show: shown,
                    ..window_params(None)
                },
            )
            .expect("a GPUI window of its own");
        let scale = window.scale_factor();
        let window_ptr: *const dyn PlatformWindow = &*window;
        let composited_frames = move || unsafe {
            (*window_ptr).debug_state()["composited_groups"]["frames"]
                .as_u64()
                .unwrap_or(0)
        };
        let next = Rc::new(Cell::new(0usize));
        let composited = Rc::new(Cell::new(0usize));
        let through_link = Rc::new(Cell::new(0usize));
        let draw_next = {
            let (next, composited, through_link) =
                (next.clone(), composited.clone(), through_link.clone());
            Rc::new(move || {
                let step = next.get();
                if step >= SLIDE_STEPS {
                    return;
                }
                next.set(step + 1);
                let before = composited_frames();
                unsafe { (*window_ptr).draw(&sliding_fade(step, scale)) };
                let on_link =
                    unsafe { (*window_ptr).debug_state()["frame_source"]["attached"] == true };
                if composited_frames() > before {
                    composited.set(composited.get() + 1);
                    if on_link {
                        through_link.set(through_link.get() + 1);
                    }
                }
            })
        };
        let waker = window.frame_waker();
        window.on_request_frame(Box::new({
            let (draw_next, waker) = (draw_next.clone(), waker.clone());
            move |_| {
                draw_next();
                if let Some(wake) = &waker {
                    wake();
                }
            }
        }));
        if shown {
            if !show_unfocused_on_top(&*window) {
                eprintln!(
                    "attached_macos: sliding fade check skipped: occlusion never visible for a bare test binary; covered by the app-bundle film"
                );
                drop(window);
                run_main_queue(0.2);
                return false;
            }
            if let Some(wake) = &waker {
                wake();
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while next.get() < SLIDE_STEPS && std::time::Instant::now() < deadline {
                run_main_queue(0.02);
            }
        } else {
            while next.get() < SLIDE_STEPS {
                draw_next();
                run_main_queue(0.02);
            }
        }
        eprintln!(
            "attached_macos: sliding fade drew {} of {SLIDE_STEPS} steps, {} composited, {} of them through the display link",
            next.get(),
            composited.get(),
            through_link.get()
        );
        assert_eq!(
            next.get(),
            SLIDE_STEPS,
            "every step of the slide is drawn; the window is occlusion-visible {} with frame source {}",
            window.debug_state()["occlusion_state_visible"],
            window.debug_state()["frame_source"]
        );
        assert!(
            composited.get() * 4 >= SLIDE_STEPS * 3,
            "the sliding fade composites its material and rows as one layer: {} of {SLIDE_STEPS}",
            composited.get()
        );
        assert_eq!(
            through_link.get(),
            0,
            "a composited frame presented from a display link drawable reaches the screen refreshes after its layout"
        );
        drop(window);
        run_main_queue(0.2);
        true
    }

    fn show_unfocused_on_top(window: &dyn PlatformWindow) -> bool {
        const STATUS_BAR_WINDOW_LEVEL: isize = 25;
        const CAN_JOIN_ALL_SPACES: usize = 1;
        const STATIONARY: usize = 1 << 4;
        const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
        const REGULAR_ACTIVATION_POLICY: isize = 0;
        let ns_window = gpui_ns_window(window);
        let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let policy_before: isize = unsafe { msg_send![app, activationPolicy] };
        let _: Bool = unsafe { msg_send![app, setActivationPolicy: REGULAR_ACTIVATION_POLICY] };
        let screen_frame = unsafe {
            let screen: *mut AnyObject = msg_send![class!(NSScreen), mainScreen];
            let visible: Rect = msg_send![screen, visibleFrame];
            visible
        };
        let frame = Rect {
            x: screen_frame.x + 40.,
            y: screen_frame.y + (screen_frame.height - 640.).max(0.),
            width: 800_f64.min(screen_frame.width),
            height: 600_f64.min(screen_frame.height),
        };
        unsafe {
            let _: () = msg_send![ns_window, setFrame: frame, display: Bool::YES];
            let _: () = msg_send![ns_window, setAlphaValue: 1.0_f64];
            let _: () = msg_send![ns_window, setLevel: STATUS_BAR_WINDOW_LEVEL];
            let _: () = msg_send![
                ns_window,
                setCollectionBehavior: CAN_JOIN_ALL_SPACES | STATIONARY | FULL_SCREEN_AUXILIARY
            ];
            let _: () = msg_send![ns_window, orderFrontRegardless];
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while window.debug_state()["occlusion_state_visible"] != true
            && std::time::Instant::now() < deadline
        {
            run_main_queue(0.05);
        }
        if window.debug_state()["occlusion_state_visible"] == true {
            return true;
        }
        let (occlusion, level, behavior, on_active_space, frame, alpha, visible, number): (
            usize,
            isize,
            usize,
            Bool,
            Rect,
            f64,
            Bool,
            isize,
        ) = unsafe {
            (
                msg_send![ns_window, occlusionState],
                msg_send![ns_window, level],
                msg_send![ns_window, collectionBehavior],
                msg_send![ns_window, isOnActiveSpace],
                msg_send![ns_window, frame],
                msg_send![ns_window, alphaValue],
                msg_send![ns_window, isVisible],
                msg_send![ns_window, windowNumber],
            )
        };
        let policy: isize = unsafe { msg_send![app, activationPolicy] };
        eprintln!(
            "attached_macos: window not visible: still occluded after 2 s with occlusionState {occlusion:#x}, level {level}, collectionBehavior {behavior:#x}, on the active Space {}, frame {frame:?}, main screen visibleFrame {screen_frame:?}, alphaValue {alpha}, isVisible {}, windowNumber {number}, activationPolicy {policy} (was {policy_before})",
            on_active_space.as_bool(),
            visible.as_bool()
        );
        false
    }

    fn own_window_shows_fading_materials_at_their_own_alpha() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(65)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let content_view: *mut AnyObject =
            unsafe { msg_send![gpui_ns_window(&*window), contentView] };
        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let fading_page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let attachments = [(21, &page), (22, &fading_page)].map(|(id, view)| {
            unsafe {
                window.attach_native_view(
                    NativeViewId::for_test(id),
                    NonNull::from(&**view).cast::<c_void>(),
                )
            }
            .expect("native views attach to a GPUI window")
        });
        let scale = window.scale_factor();
        let device = |x: f32, y: f32, width: f32, height: f32| {
            scaled(x * scale, y * scale, width * scale, height * scale)
        };
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(device(0., 0., 800., 600.), gpui::red()));
        scene.insert_primitive(page_view(21, device(400., 0., 400., 600.)));
        let mut half_page = page_view(22, device(40., 460., 200., 100.));
        half_page.opacity = 0.5;
        scene.insert_primitive(half_page);
        for (id, x) in [(1, 40.), (2, 480.)] {
            let mut glass = region(id, device(x, 40., 200., 120.), None);
            glass.alpha = 0.5;
            scene.insert_liquid_glass(glass);
        }
        for (id, x) in [(7, 40.), (8, 480.)] {
            let mut material = material_region(device(x, 260., 200., 120.), 0.5);
            material.id = id;
            scene.insert_visual_effect(material);
        }
        scene.finish();
        assert!(drawn(&*window, &scene));

        let at = |x: f32, y: f32| point(ScaledPixels(x * scale), ScaledPixels(y * scale));
        let checks: [(&str, *mut AnyObject, gpui::Point<ScaledPixels>); 5] = [
            (
                "glass over GPUI content",
                shown_subview_at(content_view, "GPUILiquidGlass", 140., 100.),
                at(140., 100.),
            ),
            (
                "glass over a page",
                shown_subview_at(content_view, "GPUILiquidGlass", 580., 100.),
                at(580., 100.),
            ),
            (
                "a material over GPUI content",
                shown_subview_at(content_view, "GPUIVisualEffectView", 140., 320.),
                at(140., 320.),
            ),
            (
                "a material over a page",
                shown_subview_at(content_view, "GPUIVisualEffectView", 580., 320.),
                at(580., 320.),
            ),
            (
                "a page over GPUI content",
                page_view_ptr(&fading_page),
                at(140., 510.),
            ),
        ];
        for (name, view, at) in checks {
            let erased = erased_share(&scene, at);
            let shown = shown_alpha(view, content_view);
            let contribution = erased * shown;
            assert!(
                (contribution - 0.5).abs() < 0.01,
                "{name} at alpha 0.5 shows at {contribution}: the cutout erases {erased} and the view shows at {shown}"
            );
        }

        drop(window);
        drop(attachments);
        drain_window_teardown(platform.as_ref());
    }

    fn undrawable_surface(bounds: Bounds<ScaledPixels>) -> gpui::PaintSurface {
        let mut image_buffer = ptr::null_mut();
        let created = unsafe {
            objc2_core_video::CVPixelBufferCreate(
                None,
                16,
                16,
                objc2_core_video::kCVPixelFormatType_32BGRA,
                None,
                NonNull::from(&mut image_buffer),
            )
        };
        assert_eq!(created, objc2_core_video::kCVReturnSuccess);
        gpui::PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask { bounds },
            image_buffer: unsafe {
                objc2_core_foundation::CFRetained::from_raw(
                    NonNull::new(image_buffer).expect("a pixel buffer"),
                )
            },
        }
    }

    fn a_parked_window_awaits_no_presentation() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(68)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let ns_window = gpui_ns_window(&*window);
        let mut failing = Scene::default();
        failing.insert_primitive(undrawable_surface(scaled(600., 300., 16., 16.)));
        failing.finish();
        assert!(
            !window.draw(&failing),
            "a frame with an undrawable surface fails"
        );
        assert!(
            window.awaits_presentation(),
            "a failed frame waits to be presented"
        );
        unsafe {
            let _: () = msg_send![ns_window, orderOut: ptr::null_mut::<AnyObject>()];
            let delegate: *mut AnyObject = msg_send![ns_window, delegate];
            let _: () = msg_send![
                delegate,
                windowDidChangeOcclusionState: ptr::null_mut::<AnyObject>()
            ];
        }
        run_main_queue(0.2);
        let mut empty = Scene::default();
        empty.finish();
        assert!(!window.draw(&empty), "a parked window draws nothing");
        assert!(
            !window.awaits_presentation(),
            "a parked window waits for no presentation, so nothing keeps asking it for frames: {}",
            window.debug_state()
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn park_unseen(window: &dyn PlatformWindow) {
        let ns_window = gpui_ns_window(window);
        unsafe {
            let _: () = msg_send![ns_window, orderOut: ptr::null_mut::<AnyObject>()];
            let delegate: *mut AnyObject = msg_send![ns_window, delegate];
            let _: () = msg_send![
                delegate,
                windowDidChangeOcclusionState: ptr::null_mut::<AnyObject>()
            ];
        }
        run_main_queue(0.2);
        let parked = window.debug_state()["renderer"]["layer"]["drawable_size"]
            .as_array()
            .is_some_and(|size| size.iter().all(|side| side.as_f64() == Some(1.)));
        assert!(
            parked,
            "an unseen window parks its drawables: {}",
            window.debug_state()
        );
    }

    fn page_frame_in_points(page: &AnyObject, window: &dyn PlatformWindow) -> [f64; 4] {
        let content_view: *mut AnyObject =
            unsafe { msg_send![gpui_ns_window(window), contentView] };
        let content: Rect = unsafe { msg_send![content_view, bounds] };
        let frame: Rect = unsafe {
            let bounds: Rect = msg_send![page, bounds];
            msg_send![page, convertRect: bounds, toView: ptr::null_mut::<AnyObject>()]
        };
        [
            frame.x,
            content.height - frame.y - frame.height,
            frame.width,
            frame.height,
        ]
    }

    fn a_parked_unseen_window_keeps_placing_its_pages() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(114)).into();
        let window: Rc<dyn PlatformWindow> = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own")
            .into();
        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let attachment = unsafe {
            window.attach_native_view(
                NativeViewId::for_test(78),
                NonNull::from(&*page).cast::<c_void>(),
            )
        }
        .expect("native views attach to a GPUI window");
        let mut empty = Scene::default();
        empty.finish();
        window.draw(&empty);
        park_unseen(&*window);
        let scale = window.scale_factor();
        for (step, [x, y, width, height]) in [
            ("the first page fills the content", [200., 60., 560., 500.]),
            ("the sidebar closes", [9., 60., 751., 500.]),
            ("the window narrows the page", [9., 60., 400., 300.]),
        ] {
            let mut scene = Scene::default();
            scene.insert_primitive(page_view(
                78,
                scaled(x * scale, y * scale, width * scale, height * scale),
            ));
            scene.finish();
            assert!(
                !window.draw(&scene),
                "{step}: a parked window draws nothing"
            );
            run_main_queue(0.05);
            assert_eq!(
                page_frame_in_points(&page, &*window),
                [
                    f64::from(x),
                    f64::from(y),
                    f64::from(width),
                    f64::from(height)
                ],
                "{step}: an unseen page still takes the size its layout gives it: {}",
                window.debug_state()
            );
        }
        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
        a_layout_waiting_on_the_gpu_reaches_a_window_parked_meanwhile();
    }

    fn a_layout_waiting_on_the_gpu_reaches_a_window_parked_meanwhile() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(115)).into();
        let window: Rc<dyn PlatformWindow> = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own")
            .into();
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        let attachment = unsafe {
            window.attach_native_view(
                NativeViewId::for_test(79),
                NonNull::from(&*page).cast::<c_void>(),
            )
        }
        .expect("native views attach to a GPUI window");
        let scale = window.scale_factor();
        let mut scene = Scene::default();
        scene.insert_liquid_glass(region(1, scaled(40., 40., 200., 200.), None));
        scene.insert_primitive(page_view(
            79,
            scaled(200. * scale, 60. * scale, 560. * scale, 500. * scale),
        ));
        scene.finish();
        let scene = Rc::new(scene);
        let (redraws, mut redrew) = counter();
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let scene = scene.clone();
            move |_| {
                if let Some(window) = window.upgrade() {
                    window.draw(&scene);
                    redrew();
                }
            }
        }));
        let pending = |window: &dyn PlatformWindow| {
            window.debug_state()["renderer"]["deferred_presents_pending"]
                .as_u64()
                .expect("the window counts its deferred presents")
        };
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        assert!(
            drawn(&*window, &scene),
            "the frame is submitted behind the GPU"
        );
        assert_eq!(pending(&*window), 1, "{}", window.debug_state());
        run_main_queue(0.3);
        assert!(
            pending(&*window) >= 1,
            "the frames wait behind the stalled GPU: {}",
            window.debug_state()
        );
        assert_eq!(page_frame_in_points(&page, &*window)[2], 0.);
        park_unseen(&*window);
        run_main_queue(0.3);
        assert_eq!(pending(&*window), 0, "parking hands the layouts on");
        let drawn_before = redraws.get();
        assert_eq!(
            page_frame_in_points(&page, &*window)[2],
            0.,
            "nothing else draws the parked window after {drawn_before} redraws, so only its GPU frame can ask: {}",
            window.debug_state()
        );
        stall.release();
        assert!(
            run_main_queue_until(|| page_frame_in_points(&page, &*window)[2] > 0.),
            "the finished GPU frame asks the parked window for the draw that places its layout, {} redraws: {}",
            redraws.get(),
            window.debug_state()
        );
        assert!(redraws.get() > drawn_before);
        assert_eq!(
            page_frame_in_points(&page, &*window),
            [200., 60., 560., 500.],
            "{}",
            window.debug_state()
        );
        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn material_motion_submits_on_the_first_display_link_callback() {
        check_material_onset(false, false);
        check_material_onset(true, false);
        check_material_onset(true, true);
        occlusion_during_material_onset_clears_transactional_presentation();
        a_display_link_frame_leaves_group_layers_to_the_transaction();
    }

    fn a_display_link_frame_leaves_group_layers_to_the_transaction() {
        let platform = MacPlatform::new_attached();
        let host = display_link_host();
        let (window, _) = open_hosted(&platform, 104, &host, None);
        let window: Rc<dyn PlatformWindow> = window.into();
        if window.debug_state()["frame_source"]["gesture_present"] != true {
            return;
        }
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        set_host_visible(&host, true);
        let scale = window.scale_factor();
        let placed = |window: &dyn PlatformWindow| {
            window.debug_state()["composited_groups"]["placed"]
                .as_u64()
                .expect("the window counts its placed group layers")
        };
        let settled = move || {
            let mut scene = Scene::default();
            scene.insert_primitive(solid_quad(
                scaled(0., 0., 800. * scale, 600. * scale),
                gpui::white(),
            ));
            scene.finish();
            scene
        };
        assert!(drawn(&*window, &sliding_fade(SLIDE_STEPS - 2, scale)));
        if window.debug_state()["renderer"]["deferred_presents_pending"] == 1 {
            assert_eq!(placed(&*window), 0);
        }
        finish_single_present(&*window);
        assert_eq!(
            placed(&*window),
            1,
            "a fade drawn outside the display link sits in its own layer: {}",
            window.debug_state()
        );
        start_link_burst(&*window);
        let fading = Rc::new(Cell::new(false));
        let link_frames = Rc::new(Cell::new(0usize));
        let moved_on_link = Rc::new(Cell::new(0usize));
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let (fading, link_frames, moved_on_link) =
                (fading.clone(), link_frames.clone(), moved_on_link.clone());
            move |options| {
                let window = window.upgrade().unwrap();
                let before = placed(&*window);
                let scene = if fading.get() {
                    sliding_fade(SLIDE_STEPS / 2, scale)
                } else {
                    settled()
                };
                window.draw(&scene);
                if options.target_presented_at.is_some() {
                    link_frames.set(link_frames.get() + 1);
                    if placed(&*window) != before {
                        moved_on_link.set(moved_on_link.get() + 1);
                    }
                }
            }
        }));
        let waker = window.frame_waker().unwrap();
        waker();
        assert!(
            run_main_queue_until(|| placed(&*window) == 0),
            "the settled frame takes the fade out of its layer: {}",
            window.debug_state()
        );
        assert!(
            link_frames.get() > 0,
            "a display link update drew the settled frame"
        );
        assert_eq!(
            moved_on_link.get(),
            0,
            "a display link drawable reaches the screen refreshes after the transaction that withdraws the layer, which leaves the material without its content: {}",
            window.debug_state()
        );
        assert!(run_main_queue_until(|| !in_gesture_mode(&*window)));
        fading.set(true);
        waker();
        assert!(
            run_main_queue_until(|| placed(&*window) == 1),
            "the next fade gets its layer back: {}",
            window.debug_state()
        );
        assert_eq!(
            moved_on_link.get(),
            0,
            "a display link drawable reaches the screen refreshes after the transaction that places the layer, which shows the content twice: {}",
            window.debug_state()
        );
        assert_eq!(
            window.debug_state()["composited_groups"]["link_frames_deferred"],
            0
        );
        assert!(run_main_queue_until(|| !in_gesture_mode(&*window)));
        set_host_visible(&host, false);
    }

    fn check_material_onset(composited: bool, chrome: bool) {
        let platform = MacPlatform::new_attached();
        let host = display_link_host();
        let (window, _) = open_hosted(&platform, 101, &host, None);
        let window: Rc<dyn PlatformWindow> = window.into();
        if window.debug_state()["frame_source"]["gesture_present"] != true {
            return;
        }
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        set_host_visible(&host, true);
        start_link_burst(&*window);
        let onset = Rc::new(Cell::new(None));
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let onset = onset.clone();
            move |options| {
                if onset.get().is_some() || options.target_presented_at.is_none() {
                    return;
                }
                let window = window.upgrade().unwrap();
                let mut scene = if composited {
                    sliding_fade(15, window.scale_factor())
                } else {
                    let mut scene = Scene::default();
                    scene.insert_liquid_glass(region(1, scaled(40., 40., 400., 200.), None));
                    scene.finish();
                    scene
                };
                if chrome {
                    scene.traffic_lights = Some((point(px(30.), px(26.)), 1.));
                }
                let drew = window.draw(&scene);
                let state = window.debug_state();
                assert_eq!(state["composited_groups"]["frames"], u64::from(composited));
                assert_eq!(state["composited_groups"]["link_frames_deferred"], 0);
                onset.set(Some((
                    drew,
                    state["frame_source"]["gesture_mode"] == false,
                    state["renderer"]["presents_with_transaction"] == true,
                    state["renderer"]["display_link_attached"] == true,
                )));
            }
        }));
        window.frame_waker().unwrap()();
        assert!(
            run_main_queue_until(|| onset.get().is_some()),
            "no display link update: {}",
            window.debug_state()
        );
        if chrome || composited {
            assert_eq!(onset.get(), Some((true, true, false, true)));
            set_host_visible(&host, false);
            return;
        }
        assert_eq!(onset.get(), Some((true, true, true, true)));
        assert!(run_main_queue_until(|| in_gesture_mode(&*window)));
        assert_eq!(
            window.debug_state()["renderer"]["commit_request_pending"],
            false
        );
        assert!(run_main_queue_until(|| {
            let state = window.debug_state();
            state["frame_source"]["gesture_mode"] == false
                && state["frame_source"]["attached"]
                    == (state["present_mode"]["direct_present"] != true)
        }));
        set_host_visible(&host, false);
    }

    fn occlusion_during_material_onset_clears_transactional_presentation() {
        let platform = MacPlatform::new_attached();
        let host = display_link_host();
        let (window, _) = open_hosted(&platform, 102, &host, None);
        let window: Rc<dyn PlatformWindow> = window.into();
        if window.debug_state()["frame_source"]["gesture_present"] != true {
            return;
        }
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        set_host_visible(&host, true);
        start_link_burst(&*window);
        let occluded_after_onset = Rc::new(Cell::new(None));
        window.on_request_frame(Box::new({
            let window = Rc::downgrade(&window);
            let host = host.clone();
            let occluded_after_onset = occluded_after_onset.clone();
            move |options| {
                if occluded_after_onset.get().is_some() || options.target_presented_at.is_none() {
                    return;
                }
                let window = window.upgrade().unwrap();
                let mut scene = Scene::default();
                scene.insert_liquid_glass(region(1, scaled(40., 40., 400., 200.), None));
                scene.finish();
                let drew = window.draw(&scene);
                let before_hide = window.debug_state();
                set_host_visible(&host, false);
                let after_hide = window.debug_state();
                occluded_after_onset.set(Some((
                    drew,
                    before_hide["renderer"]["presents_with_transaction"] == true,
                    after_hide["renderer"]["presents_with_transaction"] == false,
                    after_hide["frame_source"]["gesture_mode"] == false,
                )));
            }
        }));
        window.frame_waker().unwrap()();
        assert!(
            run_main_queue_until(|| occluded_after_onset.get().is_some()),
            "no display link update: {}",
            window.debug_state()
        );
        assert_eq!(
            occluded_after_onset.get(),
            Some((true, true, true, true)),
            "occluding during material onset must clear transactional presentation: {}",
            window.debug_state()
        );
        set_host_visible(&host, true);
        start_link_burst(&*window);
        assert!(run_main_queue_until(|| {
            let state = window.debug_state();
            state["frame_source"]["attached"] == true
                && state["renderer"]["presents_with_transaction"] == false
        }));
        set_host_visible(&host, false);
    }

    fn own_window_keeps_material_changes_for_the_frame_that_presents_them() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(67)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let content_view: *mut AnyObject =
            unsafe { msg_send![gpui_ns_window(&*window), contentView] };
        let presents = || {
            window.debug_state()["renderer"]["material_change_presents"]
                .as_u64()
                .expect("the window counts its material change presents")
        };
        let shows_glass = || {
            shown_classes(content_view)
                .iter()
                .any(|class| class.starts_with("GPUILiquidGlass"))
        };
        let draw = |glass: bool, fails: bool| {
            let mut scene = Scene::default();
            if glass {
                scene.insert_liquid_glass(region(1, scaled(40., 40., 400., 200.), None));
            }
            if fails {
                scene.insert_primitive(undrawable_surface(scaled(600., 300., 16., 16.)));
            }
            scene.finish();
            window.draw(&scene)
        };
        let before = presents();
        let steps: [(&str, bool, bool, bool, u64, bool); 4] = [
            (
                "glass appears in a frame that fails",
                true,
                true,
                false,
                0,
                false,
            ),
            (
                "glass appears in the next frame",
                true,
                false,
                true,
                1,
                true,
            ),
            (
                "glass goes in a frame that fails",
                false,
                true,
                false,
                1,
                true,
            ),
            ("glass goes in the next frame", false, false, true, 2, false),
        ];
        for (step, glass, fails, drew, added, shown) in steps {
            assert_eq!(draw(glass, fails), drew, "{step}: submitted");
            if drew {
                finish_single_present(&*window);
            }
            assert_eq!(
                presents(),
                before + added,
                "{step}: presents with the transaction"
            );
            assert_eq!(shows_glass(), shown, "{step}: glass shown");
            assert_eq!(
                window.awaits_presentation(),
                !drew,
                "{step}: awaits presentation"
            );
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn shown_glass_x(content_view: *mut AnyObject) -> Option<f64> {
        subviews(content_view)
            .into_iter()
            .find(|subview| {
                let hidden: Bool = unsafe { msg_send![*subview, isHidden] };
                !hidden.as_bool() && class_name(*subview).starts_with("GPUILiquidGlass")
            })
            .map(|glass| {
                let frame: Rect = unsafe { msg_send![glass, frame] };
                frame.x
            })
    }

    fn own_window_presents_each_layout_with_its_frame_behind_a_stalled_gpu() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(69)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let content_view: *mut AnyObject =
            unsafe { msg_send![gpui_ns_window(&*window), contentView] };
        let renderer = |key: &str| {
            window.debug_state()["renderer"][key]
                .as_u64()
                .unwrap_or_else(|| panic!("the window reports {key}"))
        };
        let draw = |x: f32| {
            let mut scene = Scene::default();
            scene.insert_liquid_glass(region(1, scaled(x, 40., 200., 200.), None));
            scene.finish();
            let started = std::time::Instant::now();
            let drew = window.draw(&scene);
            (drew, started.elapsed())
        };
        assert_eq!(shown_glass_x(content_view), None);
        let handed_off = renderer("transaction_presents_handed_off");
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        for (frame, x) in [(1, 40.), (2, 300.), (3, 1000.)] {
            let (drew, waited) = draw(x);
            assert!(drew, "frame {frame} is submitted");
            assert!(
                waited < std::time::Duration::from_millis(500),
                "frame {frame} held the main thread for {waited:?}"
            );
            assert_eq!(
                shown_glass_x(content_view),
                None,
                "frame {frame}'s layout waits for its drawable"
            );
        }
        assert_eq!(renderer("transaction_presents_handed_off"), handed_off + 3);
        assert_eq!(renderer("deferred_presents_pending"), 3);
        let presented = renderer("deferred_presents_presented");
        let superseded = renderer("deferred_presents_superseded");
        stall.release();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while renderer("deferred_presents_pending") > 0 && std::time::Instant::now() < deadline {
            run_main_queue(0.02);
        }
        assert_eq!(renderer("deferred_presents_pending"), 0);
        let presented = renderer("deferred_presents_presented") - presented;
        let superseded = renderer("deferred_presents_superseded") - superseded;
        assert!(presented >= 1, "the newest frame presents");
        assert_eq!(presented + superseded, 3);
        let shown = shown_glass_x(content_view).expect("the last frame's glass is shown");
        assert!(
            shown > 400.,
            "the last frame's layout is installed with its drawable, glass at {shown}"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn a_closed_window_presents_nothing_its_stalled_gpu_schedules_later() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(73)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        let mut scene = Scene::default();
        scene.insert_liquid_glass(region(1, scaled(40., 40., 200., 200.), None));
        scene.finish();
        assert!(drawn(&*window, &scene));
        assert_eq!(
            window.debug_state()["renderer"]["deferred_presents_pending"],
            1
        );
        drop(window);
        stall.release();
        run_main_queue(0.3);
    }

    fn a_natively_closed_window_presents_nothing_its_stalled_gpu_schedules_later() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(74)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let presented = |window: &dyn PlatformWindow| {
            window.debug_state()["renderer"]["deferred_presents_presented"].clone()
        };
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        let mut scene = Scene::default();
        scene.insert_liquid_glass(region(1, scaled(40., 40., 200., 200.), None));
        scene.finish();
        assert!(drawn(&*window, &scene));
        assert_eq!(
            window.debug_state()["renderer"]["deferred_presents_pending"],
            1
        );
        let before = presented(&*window);
        let _: () = unsafe { msg_send![gpui_ns_window(&*window), close] };
        assert_eq!(
            window.debug_state()["renderer"]["deferred_presents_pending"],
            0,
            "closing the window drops the frames it was holding"
        );
        stall.release();
        run_main_queue(0.3);
        assert_eq!(
            presented(&*window),
            before,
            "a closed window presents nothing its GPU schedules later"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn a_closed_host_presents_nothing_its_stalled_gpu_schedules_later() {
        let platform = MacPlatform::new_attached();
        let host_window = plain_host_window();
        let (window, _) = open_hosted(&platform, 75, &host_window, None);
        window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        let mut scene = Scene::default();
        scene.insert_liquid_glass(region(1, scaled(40., 40., 200., 200.), None));
        scene.finish();
        assert!(drawn(&*window, &scene));
        assert_eq!(
            window.debug_state()["renderer"]["deferred_presents_pending"],
            1
        );
        let before = window.debug_state()["renderer"]["deferred_presents_presented"].clone();
        let _: () = unsafe { msg_send![&*host_window, close] };
        assert_eq!(
            window.debug_state()["renderer"]["deferred_presents_pending"],
            0,
            "closing the host drops the frames its GPUI view was holding"
        );
        stall.release();
        run_main_queue(0.3);
        assert_eq!(
            window.debug_state()["renderer"]["deferred_presents_presented"],
            before,
            "a closed host presents nothing its GPU schedules later"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn a_deferred_frame_sets_the_layer_opacity_as_it_presents() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(76)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        let view = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
            _ => panic!("a GPUI window has an AppKit view"),
        };
        let layer: *mut AnyObject = unsafe { msg_send![view, layer] };
        assert!(!layer.is_null());
        let layer_is_opaque = || {
            let opaque: Bool = unsafe { msg_send![layer, isOpaque] };
            opaque.as_bool()
        };
        let page: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let attachment = unsafe {
            window.attach_native_view(NativeViewId::for_test(76), NonNull::from(&*page).cast())
        }
        .expect("native views attach to GPUI windows");
        let pending = || {
            window.debug_state()["renderer"]["deferred_presents_pending"]
                .as_u64()
                .expect("the window reports its pending presents")
        };
        let wait_for_pending = |count: u64| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while pending() > count && std::time::Instant::now() < deadline {
                run_main_queue(0.02);
            }
            assert_eq!(pending(), count);
        };
        assert!(layer_is_opaque());
        let stall_page = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        let mut page_frame = Scene::default();
        page_frame.insert_primitive(page_view(76, scaled(0., 0., 400., 1200.)));
        page_frame.finish();
        assert!(window.draw_first_frame(&page_frame));
        assert_eq!(pending(), 1);
        assert!(
            layer_is_opaque(),
            "the layer stays opaque while the page frame waits for its drawable"
        );
        let stall_blank = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        let mut blank_frame = Scene::default();
        blank_frame.finish();
        assert!(drawn(&*window, &blank_frame));
        assert_eq!(pending(), 2);
        stall_page.release();
        wait_for_pending(1);
        let container: *mut AnyObject = unsafe { msg_send![&*page, superview] };
        let hidden: Bool = unsafe { msg_send![container, isHidden] };
        assert!(!hidden.as_bool(), "the page frame shows its native view");
        assert!(
            !layer_is_opaque(),
            "a presented frame with a shown native view needs a transparent layer"
        );
        stall_blank.release();
        wait_for_pending(0);
        assert!(
            layer_is_opaque(),
            "the blank frame makes the layer opaque as it presents"
        );
        drop(attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn a_page_wakes_behind_the_shown_page_while_frames_wait_for_the_gpu() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(78)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        let (shown_id, woken_id) = (NativeViewId::for_test(78), NativeViewId::for_test(79));
        let shown: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let woken: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let shown_attachment =
            unsafe { window.attach_native_view(shown_id, NonNull::from(&*shown).cast()) }
                .expect("native views attach to GPUI windows");
        let woken_attachment =
            unsafe { window.attach_native_view(woken_id, NonNull::from(&*woken).cast()) }
                .expect("native views attach to GPUI windows");
        let pending = || {
            window.debug_state()["renderer"]["deferred_presents_pending"]
                .as_u64()
                .expect("the window reports its pending presents")
        };
        let settle = || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while pending() > 0 && std::time::Instant::now() < deadline {
                run_main_queue(0.02);
            }
            assert_eq!(pending(), 0);
        };
        let shown_frame = |x: f32| {
            let mut scene = Scene::default();
            scene.insert_primitive(page_view(78, scaled(x, 0., 1600. - x, 1200.)));
            scene.finish();
            scene
        };
        assert!(window.draw_first_frame(&shown_frame(0.)));
        settle();
        let container_of =
            |page: &AnyObject| -> *mut AnyObject { unsafe { msg_send![page, superview] } };
        let (shown_container, woken_container) = (container_of(&shown), container_of(&woken));
        let is_hidden = |container: *mut AnyObject| {
            let hidden: Bool = unsafe { msg_send![container, isHidden] };
            hidden.as_bool()
        };
        let woken_behind_shown = || {
            let order = subviews(unsafe { msg_send![shown_container, superview] });
            let place = |container| order.iter().position(|view| *view == container);
            matches!(
                (place(woken_container), place(shown_container)),
                (Some(woken), Some(shown)) if woken < shown
            )
        };
        assert!(is_hidden(woken_container));
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        for x in [100., 200.] {
            assert!(
                drawn(&*window, &shown_frame(x)),
                "the frame at {x} is submitted"
            );
        }
        assert_eq!(pending(), 2, "both frames wait for the stalled GPU");
        assert!(
            window.wake_native_view_behind(woken_id, shown_id),
            "a page wakes behind the shown one while earlier frames wait for the GPU"
        );
        assert!(!is_hidden(woken_container));
        assert!(woken_behind_shown());
        stall.release();
        settle();
        assert!(
            !is_hidden(woken_container),
            "frames planned before the wake leave the woken page placed"
        );
        assert!(woken_behind_shown());
        assert!(!is_hidden(shown_container));
        drop(woken_attachment);
        drop(shown_attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn a_woken_page_stays_warming_over_queued_frames_that_showed_it() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(80)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        let (shown_id, woken_id) = (NativeViewId::for_test(80), NativeViewId::for_test(81));
        let shown: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let woken: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let shown_attachment =
            unsafe { window.attach_native_view(shown_id, NonNull::from(&*shown).cast()) }
                .expect("native views attach to GPUI windows");
        let woken_attachment =
            unsafe { window.attach_native_view(woken_id, NonNull::from(&*woken).cast()) }
                .expect("native views attach to GPUI windows");
        let pending = || {
            window.debug_state()["renderer"]["deferred_presents_pending"]
                .as_u64()
                .expect("the window reports its pending presents")
        };
        let settle = || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while pending() > 0 && std::time::Instant::now() < deadline {
                run_main_queue(0.02);
            }
            assert_eq!(pending(), 0);
        };
        let frame = |x: f32, with_woken: bool| {
            let mut scene = Scene::default();
            if with_woken {
                scene.insert_primitive(page_view(81, scaled(0., 0., x, 1200.)));
            }
            scene.insert_primitive(page_view(80, scaled(x, 0., 1600. - x, 1200.)));
            scene.finish();
            scene
        };
        assert!(window.draw_first_frame(&frame(0., false)));
        settle();
        let woken_view = page_view_ptr(&woken);
        let woken_container: *mut AnyObject = unsafe { msg_send![&*woken, superview] };
        let shown_container: *mut AnyObject = unsafe { msg_send![&*shown, superview] };
        let content_view: *mut AnyObject = unsafe { msg_send![shown_container, superview] };
        let accessibility_hidden = || {
            let hidden: Bool = unsafe { msg_send![woken_container, isAccessibilityHidden] };
            hidden.as_bool()
        };
        let woken_behind_shown = || {
            let order = subviews(content_view);
            let place = |container| order.iter().position(|view| *view == container);
            matches!(
                (place(woken_container), place(shown_container)),
                (Some(woken), Some(shown)) if woken < shown
            )
        };
        assert_eq!(shown_alpha(woken_view, content_view), 0.);
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        assert!(
            drawn(&*window, &frame(100., true)),
            "the frame showing the page"
        );
        assert!(
            drawn(&*window, &frame(200., false)),
            "the frame hiding it again"
        );
        assert_eq!(pending(), 2, "both frames wait for the stalled GPU");
        assert!(window.wake_native_view_behind(woken_id, shown_id));
        stall.release();
        settle();
        assert_eq!(
            shown_alpha(woken_view, content_view),
            0.,
            "a queued frame that showed the page before the wake cannot reveal it"
        );
        assert!(
            accessibility_hidden(),
            "the woken page stays warming until a frame after the wake places it"
        );
        assert!(woken_behind_shown());
        drop(woken_attachment);
        drop(shown_attachment);
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    extern "C" fn pointer_left_of_center(_: &AnyObject, _: Sel) -> Point {
        Point { x: 50., y: 300. }
    }

    fn stationary_pointer_window_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut builder =
                ClassBuilder::new(c"GPUITestStationaryPointerWindow", class!(NSWindow))
                    .expect("a fresh window class");
            unsafe {
                builder.add_method(
                    sel!(mouseLocationOutsideOfEventStream),
                    pointer_left_of_center as extern "C" fn(_, Sel) -> Point,
                );
            }
            builder.register()
        })
    }

    fn a_deferred_gesture_frame_looks_for_the_pointer_as_it_presents() {
        let platform = MacPlatform::new_attached();
        let host = unsafe {
            let window: *mut AnyObject = msg_send![stationary_pointer_window_class(), alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: Rect { x: 0., y: 0., width: 800., height: 600. },
                styleMask: 15usize,
                backing: 2usize,
                defer: Bool::NO
            ];
            let window = Retained::from_raw(window).expect("an NSWindow");
            let _: () = msg_send![&*window, setReleasedWhenClosed: Bool::NO];
            window
        };
        let (platform_window, gpui_view) = open_hosted(&platform, 77, &host, None);
        let window: Rc<dyn PlatformWindow> = platform_window.into();
        if window.debug_state()["frame_source"]["gesture_present"] != true {
            println!("attached_macos: no CAMetalDisplayLink gesture presentation here, skipping");
            drop(window);
            let _: () = unsafe { msg_send![&*host, close] };
            return;
        }
        let page: Retained<AnyObject> = unsafe { msg_send![page_class(), new] };
        let page_id = NativeViewId::for_test(77);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::from(&*page).cast()) }
                .expect("native views attach to hosted windows");
        let checks = Rc::new(Cell::new(0));
        window.on_hit_test_native_view(Box::new({
            let checks = Rc::clone(&checks);
            move |position| {
                if position.x < px(150.) {
                    checks.set(checks.get() + 1);
                }
                Some(page_id)
            }
        }));
        let scale = window.scale_factor();
        let scene_at = |x: f32| {
            let mut scene = Scene::default();
            scene.insert_primitive(page_view(
                77,
                scaled(x * scale, 0., 200. * scale, 600. * scale),
            ));
            scene.finish();
            scene
        };
        assert!(drawn(&*window, &scene_at(400.)));
        let hit_at_pointer = || -> *mut AnyObject {
            unsafe {
                let content: *mut AnyObject = msg_send![&*host, contentView];
                let root: *mut AnyObject = msg_send![content, superview];
                msg_send![root, hitTest: Point { x: 50., y: 300. }]
            }
        };
        assert!(ptr::eq(hit_at_pointer(), gpui_view));
        let wake = window
            .frame_waker()
            .expect("a Metal window has a frame waker");
        window.on_input(Box::new(move |input| {
            let pinched = matches!(input, PlatformInput::Pinch(_));
            if pinched {
                wake();
            }
            DispatchEventResult {
                propagate: true,
                default_prevented: false,
                invalidated: pinched,
            }
        }));
        let moved = scene_at(0.);
        let weak = Rc::downgrade(&window);
        let did_draw = Cell::new(false);
        window.on_request_frame(Box::new(move |_| {
            if !did_draw.replace(true) {
                let window = weak.upgrade().expect("the window draws its own frame");
                assert!(drawn(&*window, &moved));
            }
        }));
        let before_gesture = checks.get();
        let stall = gpui_macos::stall_gpu_queue(&*window).expect("a stalled GPU queue");
        for phase in [PHASE_BEGAN, PHASE_CHANGED] {
            deliver_as_appkit(&host, &magnify_event(&host, 700., 300., phase));
        }
        let pending = || {
            window.debug_state()["renderer"]["deferred_presents_pending"]
                .as_u64()
                .expect("the window reports its pending presents")
        };
        assert_eq!(pending(), 1, "the gesture frame waits for its drawable");
        let after_submit = checks.get();
        assert!(
            after_submit > before_gesture,
            "the gesture frame looked for the pointer as it was submitted"
        );
        stall.release();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while pending() > 0 && std::time::Instant::now() < deadline {
            run_main_queue(0.02);
        }
        assert_eq!(pending(), 0);
        let after_present = checks.get();
        let on_page: bool = unsafe { msg_send![hit_at_pointer(), isDescendantOf: &*page] };
        drop(attachment);
        drop(window);
        let _: () = unsafe { msg_send![&*host, close] };
        run_main_queue(0.2);
        assert!(on_page, "the page moved under the stationary pointer");
        assert!(
            after_present > after_submit,
            "the presented layout looks for the stationary pointer again"
        );
    }

    fn own_window_renders_its_last_scene_to_an_image() {
        let platform = MacPlatform::new_attached();
        let handle = WindowHandle::<Blank>::new(WindowId::from(62)).into();
        let window = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let device_width = (800. * window.scale_factor()).floor() as u32;
        let device_height = (600. * window.scale_factor()).floor() as u32;
        let mut scene = Scene::default();
        scene.insert_primitive(solid_quad(
            scaled(0., 0., device_width as f32, device_height as f32),
            gpui::red(),
        ));
        scene.insert_primitive(solid_quad(scaled(0., 0., 100., 100.), gpui::blue()));
        scene.finish();
        window.draw(&scene);

        let started = std::time::Instant::now();
        let full = window
            .render_to_image(&scene, 1.)
            .expect("a window renders its scene at full size");
        let full_took = started.elapsed();
        assert_eq!(full.dimensions(), (device_width, device_height));
        assert_eq!(full.get_pixel(10, 10).0, [0, 0, 255, 255]);
        assert_eq!(full.get_pixel(400, 400).0, [255, 0, 0, 255]);

        let started = std::time::Instant::now();
        let half = window
            .render_to_image(&scene, 0.5)
            .expect("a window renders its scene at half size");
        let half_took = started.elapsed();
        assert_eq!(half.dimensions(), (device_width / 2, device_height / 2));
        assert_eq!(half.get_pixel(10, 10).0, [0, 0, 255, 255]);
        assert_eq!(half.get_pixel(200, 200).0, [255, 0, 0, 255]);

        let third = window
            .render_to_image(&scene, 0.3)
            .expect("a window renders its scene at any smaller scale");
        assert_eq!(
            third.dimensions(),
            (
                (device_width as f32 * 0.3).floor() as u32,
                (device_height as f32 * 0.3).floor() as u32
            )
        );
        assert!(window.render_to_image(&scene, 0.).is_err());
        assert!(window.render_to_image(&scene, 1.5).is_err());

        window.draw(&scene);
        println!(
            "attached_macos: render_to_image {device_width}x{device_height} took {full_took:?}, half took {half_took:?}"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn own_deep_color_window_draws_half_floats_without_edr() {
        const RGBA16_FLOAT: usize = 115;
        const BGRA8_UNORM: usize = 80;
        let platform = MacPlatform::new_attached();
        let levels = [0.3f32, 0.3005, 0.301, 0.3015, 0.302, 0.3025, 0.303, 0.3035];
        for (id, deep_color, format) in [(63, true, RGBA16_FLOAT), (64, false, BGRA8_UNORM)] {
            let handle = WindowHandle::<Blank>::new(WindowId::from(id)).into();
            let window = platform
                .open_window(
                    handle,
                    WindowParams {
                        deep_color,
                        ..window_params(None)
                    },
                )
                .expect("a GPUI window of its own");
            let view = match window.window_handle().map(|handle| handle.as_raw()) {
                Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
                _ => panic!("a window has an AppKit view"),
            };
            let (pixel_format, extended_range) = unsafe {
                let layer: *mut AnyObject = msg_send![view, layer];
                assert!(!layer.is_null(), "the view is layer-backed");
                let pixel_format: usize = msg_send![layer, pixelFormat];
                let extended_range: Bool = msg_send![layer, wantsExtendedDynamicRangeContent];
                (pixel_format, extended_range.as_bool())
            };
            assert_eq!(pixel_format, format, "deep color {deep_color}");
            assert!(
                !extended_range,
                "deep color {deep_color} never asks for EDR"
            );

            let mut scene = Scene::default();
            for (index, level) in levels.iter().enumerate() {
                let bounds = scaled(index as f32 * 40., 0., 40., 40.);
                scene.insert_primitive(gpui::Quad {
                    bounds,
                    content_mask: ContentMask { bounds },
                    background: gpui::Rgba {
                        r: *level,
                        g: *level,
                        b: *level,
                        a: 1.,
                    }
                    .into(),
                    ..Default::default()
                });
            }
            scene.finish();
            window.draw(&scene);
            let image = window
                .render_to_float_image(&scene, 1.)
                .expect("a window renders its scene in float");
            let read: Vec<f32> = (0..levels.len() as u32)
                .map(|index| image.get_pixel(index * 40 + 20, 20).0[1])
                .collect();
            let tells_apart = read
                .iter()
                .zip(levels)
                .all(|(read, level)| (read - level).abs() < 0.00025);
            assert_eq!(
                tells_apart, deep_color,
                "deep color {deep_color} read {read:?} for {levels:?}"
            );
            drop(window);
            drain_window_teardown(platform.as_ref());
        }
    }

    fn solid_quad(bounds: Bounds<ScaledPixels>, color: Hsla) -> gpui::Quad {
        gpui::Quad {
            bounds,
            content_mask: ContentMask { bounds },
            background: color.into(),
            ..Default::default()
        }
    }

    fn has_key_appearance(window: &AnyObject) -> bool {
        let answer: Bool = unsafe { msg_send![window, hasKeyAppearance] };
        answer.as_bool()
    }

    fn vibrancy_is_active(window: &AnyObject) -> bool {
        unsafe {
            let content: *mut AnyObject = msg_send![window, contentView];
            let frame: Rect = msg_send![content, bounds];
            let effect: *mut AnyObject = msg_send![class!(NSVisualEffectView), alloc];
            let effect: *mut AnyObject = msg_send![effect, initWithFrame: frame];
            let effect = Retained::from_raw(effect).expect("an NSVisualEffectView");
            let _: () = msg_send![&*effect, setState: 0isize];
            let _: () = msg_send![content, addSubview: &*effect];
            let active: Bool = msg_send![&*effect, _shouldUseActiveAppearance];
            let _: () = msg_send![&*effect, removeFromSuperview];
            active.as_bool()
        }
    }

    fn gpui_ns_window(window: &dyn PlatformWindow) -> *mut AnyObject {
        match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => unsafe {
                msg_send![handle.ns_view.as_ptr().cast::<AnyObject>(), window]
            },
            _ => panic!("a GPUI window has an AppKit view"),
        }
    }

    fn check_keeps_key_appearance(window: &dyn PlatformWindow, ns_window: &AnyObject) {
        let is_key: Bool = unsafe { msg_send![ns_window, isKeyWindow] };
        let is_main: Bool = unsafe { msg_send![ns_window, isMainWindow] };
        assert!(!is_key.as_bool() && !is_main.as_bool());
        assert!(
            !has_key_appearance(ns_window),
            "windows keep AppKit's appearance until they opt in"
        );
        window.set_keeps_key_appearance(true);
        assert!(
            has_key_appearance(ns_window),
            "an opted-in window looks key though it was never key or main"
        );
        assert!(vibrancy_is_active(ns_window));
        window.set_keeps_key_appearance(false);
        assert!(!has_key_appearance(ns_window));
        assert!(!vibrancy_is_active(ns_window));
    }

    extern "C" fn never_key(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }

    fn painted_as_inactive_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut owner = ClassBuilder::new(c"KeyAppearanceTestWidgetWindow", class!(NSWindow))
                .expect("a fresh window class");
            unsafe {
                owner.add_method(
                    sel!(hasKeyAppearance),
                    never_key as extern "C" fn(_, Sel) -> Bool,
                );
            }
            let owner = owner.register();
            ClassBuilder::new(c"KeyAppearanceTestBrowserWindow", owner)
                .expect("a fresh window class")
                .register()
        })
    }

    extern "C" fn asks_its_superclass(this: &AnyObject, _: Sel) -> Bool {
        let superclass = AnyClass::get(c"KeyAppearanceTestWidgetWindow").expect("registered");
        unsafe { msg_send![super(this, superclass), hasKeyAppearance] }
    }

    fn overriding_subclass() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut decl = ClassBuilder::new(
                c"KeyAppearanceTestOverridingWindow",
                AnyClass::get(c"KeyAppearanceTestWidgetWindow").expect("registered"),
            )
            .expect("a fresh window class");
            unsafe {
                decl.add_method(
                    sel!(hasKeyAppearance),
                    asks_its_superclass as extern "C" fn(_, Sel) -> Bool,
                );
            }
            decl.register()
        })
    }

    fn a_patched_subclass_calling_super_reaches_its_superclass_once(platform: &Rc<dyn Platform>) {
        let _ = painted_as_inactive_class();
        let base =
            host_window(AnyClass::get(c"KeyAppearanceTestWidgetWindow").expect("registered"));
        let sub = host_window(overriding_subclass());
        let (on_base, _) = open_hosted(platform, 73, &base, None);
        let (on_sub, _) = open_hosted(platform, 74, &sub, None);
        on_base.set_keeps_key_appearance(true);
        on_sub.set_keeps_key_appearance(true);
        on_sub.set_keeps_key_appearance(false);
        assert!(has_key_appearance(&base));
        assert!(
            !has_key_appearance(&sub),
            "a subclass asking its patched superclass gets the original answer"
        );
        on_sub.set_keeps_key_appearance(true);
        assert!(has_key_appearance(&sub));
        drop(on_sub);
        drop(on_base);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*sub, close];
            let _: () = msg_send![&*base, close];
        }
    }

    const CHAIN: [&str; 4] = ["Base", "Middle", "Leaf", "Tip"];

    fn class_named_ending_in(this: &AnyObject, suffix: &str) -> &'static AnyClass {
        let mut class: Option<&'static AnyClass> = Some(unsafe { msg_send![this, class] });
        while let Some(current) = class {
            if current.name().to_string_lossy().ends_with(suffix) {
                return current;
            }
            class = current.superclass();
        }
        panic!("no class ending in {suffix}")
    }

    fn negate_super_of(this: &AnyObject, suffix: &str) -> Bool {
        let superclass = class_named_ending_in(this, suffix)
            .superclass()
            .expect("a superclass");
        let answer: Bool = unsafe { msg_send![super(this, superclass), hasKeyAppearance] };
        Bool::new(!answer.as_bool())
    }

    extern "C" fn middle_negates_super(this: &AnyObject, _: Sel) -> Bool {
        negate_super_of(this, "Middle")
    }

    extern "C" fn tip_negates_super(this: &AnyObject, _: Sel) -> Bool {
        negate_super_of(this, "Tip")
    }

    fn key_appearance_chain(run: usize) -> Vec<&'static AnyClass> {
        let mut classes: Vec<&'static AnyClass> = Vec::new();
        for name in CHAIN {
            let superclass = classes.last().copied().unwrap_or(class!(NSWindow));
            let name = std::ffi::CString::new(format!("KeyAppearanceChain{run}{name}")).unwrap();
            let mut decl = ClassBuilder::new(&name, superclass).expect("a fresh window class");
            unsafe {
                match name.to_bytes() {
                    name if name.ends_with(b"Base") => decl.add_method(
                        sel!(hasKeyAppearance),
                        never_key as extern "C" fn(_, Sel) -> Bool,
                    ),
                    name if name.ends_with(b"Middle") => decl.add_method(
                        sel!(hasKeyAppearance),
                        middle_negates_super as extern "C" fn(_, Sel) -> Bool,
                    ),
                    name if name.ends_with(b"Tip") => decl.add_method(
                        sel!(hasKeyAppearance),
                        tip_negates_super as extern "C" fn(_, Sel) -> Bool,
                    ),
                    _ => {}
                }
            }
            classes.push(decl.register());
        }
        classes
    }

    fn patching_any_classes_in_any_order_keeps_appkit_dispatch(platform: &Rc<dyn Platform>) {
        let orders: [&[usize]; 7] = [
            &[0, 1, 2],
            &[2, 1, 0],
            &[1, 2, 0],
            &[2],
            &[3, 0],
            &[0, 2, 3],
            &[3, 2, 1, 0],
        ];
        for (run, order) in orders.iter().enumerate() {
            let classes = key_appearance_chain(run);
            let bystanders: Vec<_> = classes.iter().map(|class| host_window(class)).collect();
            let unpatched: Vec<bool> = bystanders
                .iter()
                .map(|window| has_key_appearance(window))
                .collect();
            assert_eq!(unpatched, [false, true, true, false]);
            let mut patched = Vec::new();
            for (step, &index) in order.iter().enumerate() {
                let host = host_window(classes[index]);
                let id = 1000 + (run * 10 + step) as u64;
                let (hosted, _) = open_hosted(platform, id, &host, None);
                hosted.set_keeps_key_appearance(true);
                assert!(
                    has_key_appearance(&host),
                    "run {run}: an opted-in window is forced key"
                );
                hosted.set_keeps_key_appearance(false);
                assert_eq!(
                    has_key_appearance(&host),
                    unpatched[index],
                    "run {run}: an opted-out window on a patched class answers as AppKit would"
                );
                patched.push((hosted, host, index));
                let answers: Vec<bool> = bystanders
                    .iter()
                    .map(|window| has_key_appearance(window))
                    .collect();
                assert_eq!(
                    answers,
                    unpatched,
                    "run {run}: patching {:?} changed what unopted windows answer",
                    &order[..=step]
                );
            }
            for (hosted, host, index) in &patched {
                hosted.set_keeps_key_appearance(true);
                assert!(
                    has_key_appearance(host),
                    "run {run}: a forced window is key"
                );
                for (other, window) in bystanders.iter().enumerate() {
                    assert_eq!(
                        has_key_appearance(window),
                        unpatched[other],
                        "run {run}: forcing a {} window changed a bystander",
                        CHAIN[*index]
                    );
                }
                hosted.set_keeps_key_appearance(false);
            }
            for (hosted, host, _) in patched {
                drop(hosted);
                drain_window_teardown(platform.as_ref());
                unsafe {
                    let _: () = msg_send![&*host, close];
                }
            }
            for window in bystanders {
                unsafe {
                    let _: () = msg_send![&*window, close];
                }
            }
        }
    }

    fn windows_keep_key_appearance_while_the_app_is_inactive() {
        let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let active: Bool = unsafe { msg_send![app, isActive] };
        assert!(!active.as_bool(), "the test process never activates");
        let platform = MacPlatform::new_attached();

        let handle = WindowHandle::<Blank>::new(WindowId::from(71)).into();
        let own = platform
            .open_window(handle, window_params(None))
            .expect("a GPUI window of its own");
        let own_ns_window = gpui_ns_window(&*own);
        check_keeps_key_appearance(&*own, unsafe { &*own_ns_window });

        let host = host_window(painted_as_inactive_class());
        let bystander = host_window(painted_as_inactive_class());
        let (hosted, _) = open_hosted(&platform, 72, &host, None);
        check_keeps_key_appearance(&*hosted, &host);
        hosted.set_keeps_key_appearance(true);
        assert!(
            !has_key_appearance(&bystander),
            "only windows that opt in keep their key appearance"
        );
        assert!(has_key_appearance(&host));
        drop(hosted);
        run_main_queue(0.1);
        assert!(
            !has_key_appearance(&host),
            "a host forgets the option once its GPUI window goes"
        );
        a_patched_subclass_calling_super_reaches_its_superclass_once(&platform);
        patching_any_classes_in_any_order_keeps_appkit_dispatch(&platform);
        drop(own);
        drain_window_teardown(platform.as_ref());
        unsafe {
            let _: () = msg_send![&*host, close];
            let _: () = msg_send![&*bystander, close];
        }
    }

    thread_local! {
        static KVO_NOTIFICATIONS: Cell<usize> = const { Cell::new(0) };
    }

    fn kvo_observer_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        *CLASS.get_or_init(|| {
            extern "C" fn observe(
                _: &AnyObject,
                _: Sel,
                _: *mut AnyObject,
                _: *mut AnyObject,
                _: *mut AnyObject,
                _: *mut c_void,
            ) {
                KVO_NOTIFICATIONS.with(|count| count.set(count.get() + 1));
            }
            let mut decl = ClassBuilder::new(c"GPUIKvoTestObserver", class!(NSObject))
                .expect("kvo observer class");
            unsafe {
                decl.add_method(
                    sel!(observeValueForKeyPath:ofObject:change:context:),
                    observe
                        as extern "C" fn(
                            _,
                            Sel,
                            *mut AnyObject,
                            *mut AnyObject,
                            *mut AnyObject,
                            *mut c_void,
                        ),
                );
            }
            decl.register()
        })
    }

    fn sample_a11y_callbacks() -> gpui::A11yCallbacks {
        gpui::A11yCallbacks {
            activation: Box::new(|| {
                let root_id = gpui::accesskit::NodeId(1);
                let button_id = gpui::accesskit::NodeId(2);
                let mut root = gpui::accesskit::Node::new(gpui::accesskit::Role::Window);
                root.set_children(vec![button_id]);
                let mut button = gpui::accesskit::Node::new(gpui::accesskit::Role::Button);
                button.set_label("Test");
                button.set_bounds(gpui::accesskit::Rect {
                    x0: 0.,
                    y0: 0.,
                    x1: 200.,
                    y1: 120.,
                });
                Some(gpui::accesskit::TreeUpdate {
                    nodes: vec![(root_id, root), (button_id, button)],
                    tree: Some(gpui::accesskit::Tree::new(root_id)),
                    tree_id: gpui::accesskit::TreeId::ROOT,
                    focus: button_id,
                })
            }),
            action: Box::new(|_| {}),
            deactivation: Box::new(|| {}),
        }
    }

    fn ax_element_title(element: *mut AnyObject) -> Option<String> {
        if element.is_null() {
            return None;
        }
        unsafe {
            let title: *mut AnyObject = msg_send![element, accessibilityTitle];
            if title.is_null() {
                return None;
            }
            let utf8: *const c_char = msg_send![title, UTF8String];
            if utf8.is_null() {
                return None;
            }
            Some(CStr::from_ptr(utf8).to_string_lossy().into_owned())
        }
    }

    fn ax_tree_contains_title(root: *mut AnyObject, wanted: &str, depth: usize) -> bool {
        if root.is_null() || depth == 0 {
            return false;
        }
        if ax_element_title(root).as_deref() == Some(wanted) {
            return true;
        }
        let children: *mut AnyObject = unsafe { msg_send![root, accessibilityChildren] };
        if children.is_null() {
            return false;
        }
        let count: usize = unsafe { msg_send![children, count] };
        for index in 0..count {
            let child: *mut AnyObject = unsafe { msg_send![children, objectAtIndex: index] };
            if ax_tree_contains_title(child, wanted, depth - 1) {
                return true;
            }
        }
        false
    }

    fn check_a11y_kvo_teardown(window: Box<dyn PlatformWindow>, observe_before_init: bool) {
        let gpui_view_ptr = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
            _ => panic!("a window has an AppKit view"),
        };
        let ns_window = gpui_ns_window(&*window);
        let content_view_ptr: *mut AnyObject = unsafe { msg_send![ns_window, contentView] };
        let gpui_view = unsafe { Retained::retain(gpui_view_ptr) }.expect("gpui view");
        let content_view = unsafe { Retained::retain(content_view_ptr) }.expect("content view");
        let observer: Retained<AnyObject> = unsafe { msg_send![kvo_observer_class(), new] };
        let key_path = ns_string(c"nextResponder");

        let attach_kvo = || unsafe {
            let _: () = msg_send![
                &*gpui_view,
                addObserver: &*observer,
                forKeyPath: &*key_path,
                options: 0usize,
                context: ptr::null_mut::<c_void>()
            ];
            let _: () = msg_send![
                &*content_view,
                addObserver: &*observer,
                forKeyPath: &*key_path,
                options: 0usize,
                context: ptr::null_mut::<c_void>()
            ];
        };

        if observe_before_init {
            attach_kvo();
        }
        window.a11y_init(sample_a11y_callbacks());
        if !observe_before_init {
            attach_kvo();
        }

        let notifications_before = KVO_NOTIFICATIONS.with(Cell::get);
        unsafe {
            let _: () = msg_send![&*gpui_view, willChangeValueForKey: &*key_path];
            let _: () = msg_send![&*gpui_view, didChangeValueForKey: &*key_path];
        }
        assert!(
            KVO_NOTIFICATIONS.with(Cell::get) > notifications_before,
            "KVO observer remains active after a11y_init (observe_before_init={observe_before_init})"
        );

        unsafe {
            assert!(
                ax_tree_contains_title(ns_window, "Test", 6),
                "window accessibility hierarchy reaches the GPUI button"
            );
            let _: Bool = msg_send![ns_window, makeFirstResponder: &*gpui_view];
            let _: *mut AnyObject = msg_send![ns_window, accessibilityFocusedUIElement];
            let bounds: Rect = msg_send![&*gpui_view, bounds];
            let button_in_view = Rect {
                x: 10.,
                y: bounds.height - 10.,
                width: 1.,
                height: 1.,
            };
            let button_in_window: Rect = msg_send![
                &*gpui_view,
                convertRect: button_in_view,
                toView: ptr::null_mut::<AnyObject>()
            ];
            let button_in_screen: Rect =
                msg_send![ns_window, convertRectToScreen: button_in_window];
            let hit: *mut AnyObject = msg_send![
                ns_window,
                accessibilityHitTest: Point {
                    x: button_in_screen.x,
                    y: button_in_screen.y,
                }
            ];
            assert_eq!(
                ax_element_title(hit).as_deref(),
                Some("Test"),
                "window accessibilityHitTest resolves the button at screen coordinates"
            );
        }

        drop(window);
        run_main_queue(0.1);

        unsafe {
            let _: () = msg_send![
                &*gpui_view,
                removeObserver: &*observer,
                forKeyPath: &*key_path,
                context: ptr::null_mut::<c_void>()
            ];
            let _: () = msg_send![
                &*content_view,
                removeObserver: &*observer,
                forKeyPath: &*key_path,
                context: ptr::null_mut::<c_void>()
            ];
        }
    }

    fn a11y_window_teardown_preserves_kvo_observers() {
        let platform = MacPlatform::new_attached();

        for (index, observe_before_init) in [false, true].into_iter().enumerate() {
            let own = platform
                .open_window(
                    WindowHandle::<Blank>::new(WindowId::from(81 + index as u64)).into(),
                    window_params(None),
                )
                .expect("own window");
            check_a11y_kvo_teardown(own, observe_before_init);

            let host = host_window(class!(NSWindow));
            let (hosted, _) = open_hosted(&platform, 91 + index as u64, &host, None);
            check_a11y_kvo_teardown(hosted, observe_before_init);
            unsafe {
                let _: () = msg_send![&*host, close];
            }
            run_main_queue(0.1);
        }
    }

    fn traffic_lights_hold_still_while_a_sheet_is_attached() {
        let platform = MacPlatform::new_attached();
        let mut params = window_params(None);
        params.titlebar = Some(gpui::TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(22.), px(18.))),
            ..Default::default()
        });
        let own = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(84)).into(),
                params,
            )
            .expect("titled window");
        let own: Rc<dyn PlatformWindow> = Rc::from(own);
        let own_window = unsafe { Retained::retain(gpui_ns_window(&*own)) }.expect("an NSWindow");
        check_traffic_lights_hold_still_during_sheet("own window", &own, &own_window);
        drop(own);
        drain_window_teardown(platform.as_ref());

        let host = offscreen_host_window();
        let (hosted, _) = open_hosted(&platform, 85, &host, None);
        hosted.set_traffic_light_origin(point(px(22.), px(18.)));
        let hosted: Rc<dyn PlatformWindow> = Rc::from(hosted);
        check_traffic_lights_hold_still_during_sheet("hosted window", &hosted, &host);
        drop(hosted);
        unsafe {
            let _: () = msg_send![&*host, close];
        }
        run_main_queue(0.1);
    }

    fn offscreen_host_window() -> Retained<AnyObject> {
        unsafe {
            let window: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: Rect { x: 0., y: 0., width: 800., height: 600. },
                styleMask: 15usize,
                backing: 2usize,
                defer: Bool::NO
            ];
            let window = Retained::from_raw(window).expect("an NSWindow");
            let _: () = msg_send![&*window, setReleasedWhenClosed: Bool::NO];
            window
        }
    }

    fn a_hosted_window_dropped_during_a_sheet_gives_the_host_its_buttons_back_after_it() {
        let platform = MacPlatform::new_attached();
        let host = offscreen_host_window();
        let original = close_button_frame(&host);
        let (hosted, _) = open_hosted(&platform, 86, &host, None);
        hosted.set_traffic_light_origin(point(px(22.), px(18.)));
        let origin = || {
            let frame = close_button_frame(&host);
            (frame.x, frame.y)
        };
        assert!(
            run_main_queue_until(|| origin() == (22., 18.)),
            "the hosted window places the host's buttons, at {:?}",
            origin()
        );

        let sheet = host_window(class!(NSPanel));
        unsafe {
            let _: () = msg_send![&*host, beginSheet: &*sheet, completionHandler: ptr::null_mut::<AnyObject>()];
        }
        assert!(
            run_main_queue_until(|| {
                let attached: *mut AnyObject = unsafe { msg_send![&*host, attachedSheet] };
                !attached.is_null()
            }),
            "the sheet attaches to the host"
        );

        drop(hosted);
        run_main_queue(0.1);
        assert_eq!(
            origin(),
            (22., 18.),
            "dropping the hosted window leaves the host's buttons alone while its sheet is up"
        );

        unsafe {
            let _: () = msg_send![&*host, endSheet: &*sheet];
        }
        assert!(
            run_main_queue_until(|| close_button_frame(&host) == original),
            "the host gets its own button frames back once the sheet is gone, at {:?}",
            close_button_frame(&host)
        );

        let (first, _) = open_hosted(&platform, 87, &host, None);
        first.set_traffic_light_origin(point(px(22.), px(18.)));
        assert!(
            run_main_queue_until(|| origin() == (22., 18.)),
            "a new hosted window places the host's buttons, at {:?}",
            origin()
        );
        unsafe {
            let _: () = msg_send![&*host, beginSheet: &*sheet, completionHandler: ptr::null_mut::<AnyObject>()];
        }
        assert!(
            run_main_queue_until(|| {
                let attached: *mut AnyObject = unsafe { msg_send![&*host, attachedSheet] };
                !attached.is_null()
            }),
            "the sheet attaches again"
        );
        drop(first);
        let (replacement, _) = open_hosted(&platform, 88, &host, None);
        replacement.set_traffic_light_origin(point(px(40.), px(30.)));
        unsafe {
            let _: () = msg_send![&*host, endSheet: &*sheet];
        }
        replacement.set_traffic_light_origin(point(px(44.), px(32.)));
        assert_eq!(
            origin(),
            (44., 32.),
            "the replacement places the host's buttons as soon as the sheet is gone"
        );
        run_main_queue(0.3);
        assert_eq!(
            origin(),
            (44., 32.),
            "the dropped window's delayed restore leaves the replacement's buttons alone"
        );
        drop(replacement);
        run_main_queue(0.1);
        assert_eq!(
            close_button_frame(&host),
            original,
            "the replacement hands back the host's own frames, kept across the replacement"
        );

        let (placing, _) = open_hosted(&platform, 89, &host, None);
        placing.set_traffic_light_origin(point(px(22.), px(18.)));
        assert!(
            run_main_queue_until(|| origin() == (22., 18.)),
            "another hosted window places the host's buttons, at {:?}",
            origin()
        );
        unsafe {
            let _: () = msg_send![&*host, beginSheet: &*sheet, completionHandler: ptr::null_mut::<AnyObject>()];
        }
        assert!(
            run_main_queue_until(|| {
                let attached: *mut AnyObject = unsafe { msg_send![&*host, attachedSheet] };
                !attached.is_null()
            }),
            "the sheet attaches a third time"
        );
        drop(placing);
        let (unplaced, _) = open_hosted(&platform, 90, &host, None);
        unsafe {
            let _: () = msg_send![&*host, endSheet: &*sheet];
        }
        assert!(
            run_main_queue_until(|| close_button_frame(&host) == original),
            "a replacement without its own button position gives the host its frames back once the sheet is gone, at {:?}",
            close_button_frame(&host)
        );
        drop(unplaced);
        unsafe {
            let _: () = msg_send![&*sheet, close];
            let _: () = msg_send![&*host, close];
        }
        run_main_queue(0.1);
    }

    fn run_main_queue_until(done: impl Fn() -> bool) -> bool {
        const HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(30);
        let give_up = std::time::Instant::now() + HANG_GUARD;
        while !done() {
            if std::time::Instant::now() >= give_up {
                return false;
            }
            run_main_queue(0.02);
        }
        true
    }

    fn check_traffic_lights_hold_still_during_sheet(
        label: &str,
        window: &Rc<dyn PlatformWindow>,
        parent: &Retained<AnyObject>,
    ) {
        let attached_sheet = || -> *mut AnyObject { unsafe { msg_send![parent, attachedSheet] } };
        let origin = || {
            let frame = close_button_frame(parent);
            (frame.x, frame.y)
        };
        assert!(
            run_main_queue_until(|| origin() == (22., 18.)),
            "{label}: traffic lights start placed, at {:?}",
            origin()
        );

        let sheet = host_window(class!(NSPanel));
        unsafe {
            let _: () = msg_send![parent, beginSheet: &*sheet, completionHandler: ptr::null_mut::<AnyObject>()];
        }
        assert!(
            run_main_queue_until(|| !attached_sheet().is_null()),
            "{label}: the sheet attaches to its parent"
        );

        let titlebar_hidden = || -> bool {
            unsafe {
                let button: *mut AnyObject = msg_send![&**parent, standardWindowButton: 0usize];
                let buttons: *mut AnyObject = msg_send![button, superview];
                let container: *mut AnyObject = msg_send![buttons, superview];
                let hidden: Bool = msg_send![container, isHidden];
                hidden.as_bool()
            }
        };
        window.set_native_titlebar_visibility(false);
        assert!(
            !titlebar_hidden(),
            "{label}: the titlebar keeps its visibility while a sheet is attached"
        );
        window.set_traffic_light_origin(point(px(40.), px(30.)));
        run_main_queue(0.05);
        assert_eq!(
            origin(),
            (22., 18.),
            "{label}: traffic lights hold still while a sheet is attached, as AppKit's sheet dimming view crashes rebuilding its mask when they move"
        );

        let at_sheet_end = Rc::new(Cell::new(None));
        let hook_window = window.clone();
        let hook_parent = parent.clone();
        let recorded = at_sheet_end.clone();
        SHEET_END_HOOK.with_borrow_mut(|hook| {
            *hook = Some(Box::new(move || {
                hook_window.set_traffic_light_origin(point(px(50.), px(36.)));
                let frame = close_button_frame(&hook_parent);
                recorded.set(Some((frame.x, frame.y)));
            }))
        });
        let observer = sheet_end_observer(parent);
        unsafe {
            let _: () = msg_send![parent, endSheet: &*sheet];
        }
        assert!(
            run_main_queue_until(|| attached_sheet().is_null()),
            "{label}: the sheet ends"
        );
        unsafe {
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, removeObserver: &*observer];
        }
        SHEET_END_HOOK.with_borrow_mut(|hook| *hook = None);
        assert_eq!(
            at_sheet_end.get(),
            Some((22., 18.)),
            "{label}: a move asked for while the sheet ends holds too, as the dimming view outlives attachedSheet until endSheet: returns"
        );
        assert!(
            run_main_queue_until(|| origin() == (50., 36.)),
            "{label}: traffic lights take the latest position once the sheet is gone, at {:?}",
            origin()
        );
        assert!(
            run_main_queue_until(titlebar_hidden),
            "{label}: the titlebar takes the visibility asked for during the sheet once it is gone"
        );
        window.set_native_titlebar_visibility(true);
        assert!(!titlebar_hidden(), "{label}: the titlebar shows again");
        unsafe {
            let _: () = msg_send![&*sheet, close];
        }

        let sheet = host_window(class!(NSPanel));
        unsafe {
            let _: () = msg_send![parent, beginSheet: &*sheet, completionHandler: ptr::null_mut::<AnyObject>()];
        }
        assert!(
            run_main_queue_until(|| !attached_sheet().is_null()),
            "{label}: a second sheet attaches"
        );
        let hook_window = window.clone();
        SHEET_END_HOOK.with_borrow_mut(|hook| {
            *hook = Some(Box::new(move || {
                hook_window.set_traffic_light_origin(point(px(60.), px(40.)));
                hook_window.set_native_titlebar_visibility(false);
            }))
        });
        let observer = sheet_end_observer(parent);
        unsafe {
            let _: () = msg_send![parent, endSheet: &*sheet];
        }
        assert!(
            run_main_queue_until(|| attached_sheet().is_null()),
            "{label}: the second sheet ends"
        );
        unsafe {
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, removeObserver: &*observer];
        }
        SHEET_END_HOOK.with_borrow_mut(|hook| *hook = None);
        assert!(
            run_main_queue_until(|| origin() == (60., 40.) && titlebar_hidden()),
            "{label}: requests first made while the sheet ends land once it is gone, at {:?}, titlebar hidden {}",
            origin(),
            titlebar_hidden()
        );
        window.set_native_titlebar_visibility(true);
        unsafe {
            let _: () = msg_send![&*sheet, close];
        }
    }

    fn sheet_end_observer(parent: &AnyObject) -> Retained<AnyObject> {
        extern "C" fn sheet_ended(_: &AnyObject, _: Sel, _: *mut AnyObject) {
            SHEET_END_HOOK.with_borrow_mut(|hook| {
                if let Some(hook) = hook {
                    hook();
                }
            });
        }
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        let class = CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new(c"GPUITestSheetEndObserver", class!(NSObject))
                .expect("a fresh observer class");
            unsafe {
                builder.add_method(
                    sel!(sheetEnded:),
                    sheet_ended as extern "C" fn(_, Sel, *mut AnyObject),
                );
            }
            builder.register()
        });
        unsafe {
            let observer: Retained<AnyObject> = msg_send![*class, new];
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let name: Retained<AnyObject> = msg_send![
                class!(NSString),
                stringWithUTF8String: c"NSWindowDidEndSheetNotification".as_ptr()
            ];
            let _: () = msg_send![
                center,
                addObserver: &*observer,
                selector: sel!(sheetEnded:),
                name: &*name,
                object: parent
            ];
            observer
        }
    }

    fn appearance_change_defers_traffic_light_layout() {
        let platform = MacPlatform::new_attached();
        let mut params = window_params(None);
        params.titlebar = Some(gpui::TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(22.), px(18.))),
            ..Default::default()
        });
        let window = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(83)).into(),
                params,
            )
            .expect("titled window");
        let gpui_view = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
            _ => panic!("a window has an AppKit view"),
        };
        let ns_window = gpui_ns_window(&*window);
        let close_button: *mut AnyObject =
            unsafe { msg_send![ns_window, standardWindowButton: 0usize] };
        assert!(!close_button.is_null(), "close button exists");

        unsafe {
            let _: () = msg_send![close_button, setFrameOrigin: Point { x: 7., y: 7. }];
            let _: () = msg_send![gpui_view, viewDidChangeEffectiveAppearance];
            let immediate: Rect = msg_send![close_button, frame];
            assert_eq!(
                (immediate.x, immediate.y),
                (7., 7.),
                "appearance change defers traffic light layout instead of mutating synchronously"
            );
        }

        run_main_queue(0.1);
        unsafe {
            let settled: Rect = msg_send![close_button, frame];
            assert_eq!((settled.x, settled.y), (22., 18.));
        }

        window.set_background_appearance(WindowBackgroundAppearance::Blurred);
        window.show_character_palette();
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn appearance_change_defers_callback_and_coalesces_repeated_notices() {
        let platform = MacPlatform::new_attached();
        let mut params = window_params(None);
        params.titlebar = Some(gpui::TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(22.), px(18.))),
            ..Default::default()
        });
        let window = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(96)).into(),
                params,
            )
            .expect("titled window");
        let calls = std::rc::Rc::new(std::cell::Cell::new(0usize));
        {
            let calls = calls.clone();
            window.on_appearance_changed(Box::new(move || {
                calls.set(calls.get() + 1);
            }));
        }
        let gpui_view = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<AnyObject>(),
            _ => panic!("a window has an AppKit view"),
        };
        unsafe {
            let _: () = msg_send![gpui_view, viewDidChangeEffectiveAppearance];
            let _: () = msg_send![gpui_view, viewDidChangeEffectiveAppearance];
        }
        assert_eq!(
            calls.get(),
            0,
            "appearance callback must defer out of AppKit's layout pass"
        );
        run_main_queue(0.1);
        assert_eq!(
            calls.get(),
            1,
            "repeated appearance notices in one pass deliver one callback"
        );

        unsafe {
            let _: () = msg_send![gpui_view, viewDidChangeEffectiveAppearance];
        }
        run_main_queue(0.1);
        assert_eq!(
            calls.get(),
            1,
            "a notice whose effective appearance did not change must not restyle again"
        );

        let ns_window = gpui_ns_window(&*window);
        unsafe {
            let effective: *mut AnyObject = msg_send![ns_window, effectiveAppearance];
            let name: *mut AnyObject = msg_send![effective, name];
            let dark: Bool = msg_send![name, containsString: &*ns_string(c"Dark")];
            let flipped = ns_string(if dark.as_bool() {
                c"NSAppearanceNameAqua"
            } else {
                c"NSAppearanceNameDarkAqua"
            });
            let appearance: *mut AnyObject =
                msg_send![class!(NSAppearance), appearanceNamed: &*flipped];
            let _: () = msg_send![ns_window, setAppearance: appearance];
            let _: () = msg_send![gpui_view, viewDidChangeEffectiveAppearance];
        }
        run_main_queue(0.1);
        assert_eq!(
            calls.get(),
            2,
            "a real appearance change still reaches the callback"
        );
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn resize_places_traffic_lights_before_the_pass_commits() {
        let platform = MacPlatform::new_attached();
        let mut params = window_params(None);
        params.titlebar = Some(gpui::TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(22.), px(18.))),
            ..Default::default()
        });
        let window = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(97)).into(),
                params,
            )
            .expect("titled window");
        let ns_window = gpui_ns_window(&*window);
        let close_button: *mut AnyObject =
            unsafe { msg_send![ns_window, standardWindowButton: 0usize] };
        assert!(!close_button.is_null(), "close button exists");
        run_main_queue(0.1);

        for _ in 0..3 {
            unsafe {
                let frame: Rect = msg_send![ns_window, frame];
                let grown = Rect {
                    width: frame.width + 37.,
                    height: frame.height + 23.,
                    ..frame
                };
                let _: () = msg_send![ns_window, setFrame: grown, display: Bool::YES];
                let _: () = msg_send![ns_window, layoutIfNeeded];
                let placed: Rect = msg_send![close_button, frame];
                assert_eq!(
                    (placed.x, placed.y),
                    (22., 18.),
                    "AppKit re-tiles the buttons inside setFrame:, so the move must land before the pass commits"
                );
            }
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn appkit_retiling_the_titlebar_leaves_the_traffic_lights_placed() {
        let platform = MacPlatform::new_attached();
        let mut params = window_params(None);
        params.titlebar = Some(gpui::TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(22.), px(18.))),
            ..Default::default()
        });
        let window = platform
            .open_window(
                WindowHandle::<Blank>::new(WindowId::from(99)).into(),
                params,
            )
            .expect("titled window");
        let ns_window = gpui_ns_window(&*window);
        run_main_queue(0.1);
        let settled = window_button_origins(ns_window);
        assert_eq!(
            settled[0],
            (22., 18.),
            "the close button starts where GPUI put it"
        );

        let committed = buttons_seen_after_each_commit(ns_window, || unsafe {
            let _: () = msg_send![ns_window, setTitle: &*ns_string(c"AppKit retitles the window")];
        });
        assert!(
            committed.iter().all(|origins| *origins == settled),
            "AppKit re-tiles the buttons when the title changes behind GPUI's back, and no frame may show them there: {committed:?}"
        );

        let shares = sel!(_setIsSelectivelyShared:);
        let can_share: bool = unsafe { msg_send![ns_window, respondsToSelector: shares] };
        if can_share {
            for shared in [Bool::YES, Bool::NO] {
                let committed = buttons_seen_after_each_commit(ns_window, || unsafe {
                    let _: () = msg_send![ns_window, _setIsSelectivelyShared: shared];
                });
                assert!(
                    committed.iter().all(|origins| *origins == settled),
                    "a window share re-tiles the buttons, and the sharing badge drawn around them must not jump (shared: {}): {committed:?}",
                    shared.as_bool()
                );
            }
        } else {
            eprintln!("attached_macos: this AppKit has no window sharing badge to check");
        }
        drop(window);
        drain_window_teardown(platform.as_ref());
    }

    fn window_button_origins(ns_window: *mut AnyObject) -> [(f64, f64); 3] {
        [0usize, 1, 2].map(|kind| unsafe {
            let button: *mut AnyObject = msg_send![ns_window, standardWindowButton: kind];
            assert!(!button.is_null(), "window button {kind} exists");
            let frame: Rect = msg_send![button, frame];
            (frame.x, frame.y)
        })
    }

    type ObserverCallout = extern "C" fn(*mut c_void, usize, *mut c_void);

    unsafe extern "C" {
        fn CFRunLoopGetMain() -> *mut c_void;
        fn CFRunLoopObserverCreate(
            allocator: *const c_void,
            activities: usize,
            repeats: u8,
            order: isize,
            callout: ObserverCallout,
            context: *mut c_void,
        ) -> *mut c_void;
        fn CFRunLoopAddObserver(run_loop: *mut c_void, observer: *mut c_void, mode: *const c_void);
        fn CFRunLoopObserverInvalidate(observer: *mut c_void);
        static kCFRunLoopCommonModes: *const c_void;
    }

    const BEFORE_WAITING: usize = 1 << 5;
    const BEFORE_GPUI_COMMIT: isize = 999_999;
    const AFTER_CORE_ANIMATION_COMMIT: isize = 2_000_001;

    thread_local! {
        static WATCHED_WINDOW: Cell<usize> = const { Cell::new(0) };
        static COMMITTED_BUTTONS: RefCell<Vec<[(f64, f64); 3]>> = const { RefCell::new(Vec::new()) };
    }

    extern "C" fn note_committed_buttons(_: *mut c_void, _: usize, _: *mut c_void) {
        let window = WATCHED_WINDOW.get() as *mut AnyObject;
        if !window.is_null() {
            let origins = window_button_origins(window);
            COMMITTED_BUTTONS.with_borrow_mut(|seen| seen.push(origins));
        }
    }

    fn buttons_seen_after_each_commit(
        ns_window: *mut AnyObject,
        retile: impl FnOnce(),
    ) -> Vec<[(f64, f64); 3]> {
        buttons_seen_at(ns_window, AFTER_CORE_ANIMATION_COMMIT, || {
            retile();
            run_main_queue(0.1);
        })
    }

    fn buttons_seen_at(
        ns_window: *mut AnyObject,
        order: isize,
        run: impl FnOnce(),
    ) -> Vec<[(f64, f64); 3]> {
        COMMITTED_BUTTONS.with_borrow_mut(Vec::clear);
        WATCHED_WINDOW.set(ns_window as usize);
        let observer = unsafe {
            let observer = CFRunLoopObserverCreate(
                ptr::null(),
                BEFORE_WAITING,
                1,
                order,
                note_committed_buttons,
                ptr::null_mut(),
            );
            assert!(!observer.is_null(), "run loop observer");
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
            observer
        };
        run();
        unsafe {
            CFRunLoopObserverInvalidate(observer);
            CFRelease(observer.cast());
        }
        WATCHED_WINDOW.set(0);
        let seen = COMMITTED_BUTTONS.with_borrow_mut(std::mem::take);
        assert!(
            !seen.is_empty(),
            "the run loop reached the observer at {order}"
        );
        seen
    }
}
