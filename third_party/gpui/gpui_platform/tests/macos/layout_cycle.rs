use super::*;

thread_local! {
    static HOST_LAYOUTS: Cell<usize> = const { Cell::new(0) };
    static ON_LAYOUT: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    static ON_CONSTRAINTS: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

extern "C" fn layout(this: &AnyObject, _: Sel) {
    let _: () = unsafe { msg_send![super(this, class!(NSView)), layout] };
    if let Some(run) = ON_LAYOUT.take() {
        run();
    }
}

extern "C" fn update_constraints(this: &AnyObject, _: Sel) {
    let _: () = unsafe { msg_send![super(this, class!(NSView)), updateConstraints] };
    if let Some(run) = ON_CONSTRAINTS.take() {
        run();
    }
}

fn layout_probe() -> Retained<AnyObject> {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"GPUILayoutProbe", class!(NSView)).unwrap();
        unsafe {
            builder.add_method(sel!(layout), layout as extern "C" fn(_, Sel));
            builder.add_method(
                sel!(updateConstraints),
                update_constraints as extern "C" fn(_, Sel),
            );
        }
        builder.register()
    });
    unsafe { msg_send![*class, new] }
}

pub(super) fn run() {
    check_resize_before_present();
    check_zoom_from_occlusion();
    check_host_resize();
    check_deferred_mutations_in_layout_and_constraints();
    check_hosted_chrome_replacement_in_layout();
    check_cancel_in_layout_outranks_a_later_claim();
    check_setter_order_across_callback_boundary();
    check_layout(window_params(None));
    let host = offscreen_host_window();
    check_layout(hosted_params(&host, None));
    let _: () = unsafe { msg_send![&*host, close] };
    check_observed_host();
}

fn check_zoom_from_occlusion() {
    extern "C-unwind" fn zoom(this: &AnyObject, _: Sel, _: *mut AnyObject) {
        unsafe {
            let mut frame: Rect = msg_send![this, frame];
            frame.width -= 100.;
            let _: () = msg_send![this, setFrame: frame, display: Bool::NO];
        }
    }

    let mut class = ClassBuilder::new(c"GPUIZoomHost", class!(NSWindow)).unwrap();
    unsafe {
        class.add_method(sel!(zoom:), zoom as extern "C-unwind" fn(_, Sel, _));
    }
    let host = host_window(class.register());
    let platform = MacPlatform::new_attached();
    let (window, _) = open_hosted(&platform, 95, &host, None);
    let window: Rc<dyn PlatformWindow> = window.into();
    unsafe {
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let name = ns_string(c"NSWindowDidChangeOcclusionStateNotification");
        let _: () = msg_send![center, postNotificationName: &*name, object: &*host];
    }
    let mut scene = Scene::default();
    scene.finish();
    assert!(!window.draw(&scene));
    let frames = Rc::new(RefCell::new(Vec::new()));
    window.on_resize(Box::new(|_, _| {}));
    window.on_request_frame(Box::new({
        let window = Rc::downgrade(&window);
        let frames = frames.clone();
        move |request| {
            let window = window.upgrade().unwrap();
            if request.require_presentation && window.draw(&scene) {
                let layer = window.debug_state()["renderer"]["layer"]["drawable_size"].clone();
                frames
                    .borrow_mut()
                    .push((window.content_size().width, layer));
            }
        }
    }));
    window.zoom();
    assert!(run_main_queue_until(
        || window.content_size().width == px(700.)
    ));
    let frames = frames.borrow();
    assert_eq!(frames.len(), 2);
    assert_eq!((frames[0].0, frames[1].0), (px(800.), px(700.)));
    assert_eq!(frames[0].1, frames[1].1);
    assert!(frames[0].1[0].as_f64().unwrap() >= 800. * f64::from(window.scale_factor()));
    assert!(!window.draw(&Scene::default()));
}

fn check_resize_before_present() {
    let platform = MacPlatform::new_attached();
    let host = offscreen_host_window();
    let (window, metal) = open_hosted(&platform, 96, &host, None);
    let content: *mut AnyObject = unsafe { msg_send![&*host, contentView] };
    window.set_background_appearance(WindowBackgroundAppearance::LiquidGlass);
    window.set_backdrop_layer(Some(BackdropLayerSpec::default()));
    let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
    let id = NativeViewId::for_test(0);
    let _attachment =
        unsafe { window.attach_native_view(id, NonNull::from(&*page).cast()) }.unwrap();
    window.set_native_view_corner_radius(id, px(10.).into());
    let s = window.scale_factor();
    let mut scene = Scene::default();
    scene.insert_primitive(page_view(0, scaled(190. * s, 50. * s, 600. * s, 540. * s)));
    scene.insert_visual_effect(material_region(
        scaled(40. * s, 20. * s, 100. * s, 40. * s),
        1.,
    ));
    scene.finish();
    let draw = || {
        assert!(drawn(&*window, &scene), "{}", window.debug_state());
        gpui_macos::wait_for_last_frame(&*window).unwrap();
        assert!(run_main_queue_until(|| {
            window.debug_state()["renderer"]["deferred_presents_pending"] == 0
        }));
        assert_eq!(
            shown_classes(content)
                .iter()
                .filter(|name| **name == "GPUIBackdropBlurView")
                .count(),
            4
        );
    };
    draw();
    let resized_to = Rc::new(Cell::new(None));
    let requested_at = Rc::new(Cell::new(None));
    window.on_resize(Box::new({
        let resized_to = resized_to.clone();
        move |size, _| resized_to.set(Some(size))
    }));
    window.on_request_frame(Box::new({
        let requested_at = requested_at.clone();
        move |request| {
            if request.require_presentation {
                requested_at.set(resized_to.take());
            }
        }
    }));
    let original: Rect = unsafe { msg_send![&*host, frame] };
    for delta in [25., -19., 0.] {
        let resized = Rect {
            width: original.width + 4. * delta,
            height: original.height + delta,
            ..original
        };
        unsafe {
            let _: () = msg_send![&*host, setFrame: resized, display: Bool::NO];
            let _: () = msg_send![&*host, layoutIfNeeded];
        }
        let bounds: Rect = unsafe { msg_send![content, bounds] };
        assert_eq!(bounds.height, 600. + delta);
        assert_eq!(requested_at.take(), Some(window.content_size()));
        shown_subview_at(content, "GPUIBackdropHostView", 20., 1.);
        shown_subview_at(content, "GPUIBackdropBlurView", 20., 1.);
        shown_subview_at(content, "GPUIBackdropBlurView", bounds.width - 1., 1.);
        shown_subview_at(content, "GPUIBackdropBlurView", 20., bounds.height - 1.);
        if delta > 0. {
            shown_subview_at(content, "GPUIBackdropBlurView", bounds.width - 1., 300.);
            shown_subview_at(content, "GPUIBackdropBlurView", 400., bounds.height - 1.);
        }
        for (class, x, top) in [
            ("GPUIVisualEffectView", 40., 20.),
            ("GPUINativeViewContainer", 190., 50.),
        ] {
            let view = shown_subview_at(content, class, x + 1., top + 1.);
            let frame: Rect = unsafe { msg_send![view, frame] };
            assert_eq!((frame.x, bounds.height - frame.y - frame.height), (x, top));
        }
        unsafe {
            let layer: *mut AnyObject = msg_send![metal, layer];
            let scale: f64 = msg_send![layer, contentsScale];
            assert_eq!(scale, f64::from(s));
            let gravity: *mut AnyObject = msg_send![layer, contentsGravity];
            let pinned: Bool = msg_send![gravity, isEqualToString: &*ns_string(c"topLeft")];
            assert!(
                pinned.as_bool(),
                "the previous drawable must stay aligned with the page"
            );
        }
    }
    assert!(run_main_queue_until(|| !in_gesture_mode(&*window)));
    draw();
}

fn check_deferred_mutations_in_layout_and_constraints() {
    let platform = MacPlatform::new_attached();
    let host = offscreen_host_window();
    let content: *mut AnyObject = unsafe { msg_send![&*host, contentView] };
    let bounds: Rect = unsafe { msg_send![content, bounds] };
    let slot: Retained<AnyObject> =
        unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: bounds] };
    let probe = layout_probe();
    unsafe {
        let _: () = msg_send![content, addSubview: &*slot];
        let _: () = msg_send![content, addSubview: &*probe];
    }
    let (mut window, _) = open_hosted(&platform, 96, &host, Some(&slot));
    window.set_title("Before");
    window.set_background_appearance(gpui::WindowBackgroundAppearance::Transparent);
    let _: () = unsafe { msg_send![&*host, layoutIfNeeded] };

    let page_a: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
    let attachment_a = unsafe {
        window
            .attach_native_view(NativeViewId::for_test(961), NonNull::from(&*page_a).cast())
            .unwrap()
    };
    let page_b: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
    let window_slot: Rc<RefCell<Option<Box<dyn PlatformWindow>>>> =
        Rc::new(RefCell::new(Some(window)));
    let mut attachment_a = Some(attachment_a);
    let attachment_b: Rc<RefCell<Option<Box<dyn std::any::Any>>>> = Rc::new(RefCell::new(None));
    let during = Rc::new(Cell::new(None));
    ON_CONSTRAINTS.set(Some(Box::new({
        let window_slot = window_slot.clone();
        let page_a = page_a.clone();
        let page_b = page_b.clone();
        let attachment_b = attachment_b.clone();
        let during = during.clone();
        let host = host.clone();
        move || unsafe {
            let mut borrow = window_slot.borrow_mut();
            let window = borrow.as_mut().unwrap();
            window.set_title("After");
            window.set_background_appearance(gpui::WindowBackgroundAppearance::Opaque);
            drop(attachment_a.take());
            *attachment_b.borrow_mut() = window
                .attach_native_view(NativeViewId::for_test(962), NonNull::from(&*page_b).cast());
            let title_now = window.get_title();
            let opaque_now: Bool = msg_send![&*host, isOpaque];
            let a_window: *mut AnyObject = msg_send![&*page_a, window];
            let b_window: *mut AnyObject = msg_send![&*page_b, window];
            during.set(Some((
                title_now == "Before",
                !opaque_now.as_bool(),
                ptr::eq(a_window, &*host),
                b_window.is_null(),
            )));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsUpdateConstraints: Bool::YES];
        let _: () = msg_send![&*host, updateConstraintsIfNeeded];
    }
    assert_eq!(
        during.get(),
        Some((true, true, true, true)),
        "title, background appearance, native view detach and attach must wait until updateConstraintsIfNeeded finishes"
    );
    assert!(run_main_queue_until(|| unsafe {
        let opaque: Bool = msg_send![&*host, isOpaque];
        let a_window: *mut AnyObject = msg_send![&*page_a, window];
        let b_window: *mut AnyObject = msg_send![&*page_b, window];
        window_slot.borrow().as_ref().unwrap().get_title() == "After"
            && opaque.as_bool()
            && a_window.is_null()
            && ptr::eq(b_window, &*host)
    }));
    window_slot
        .borrow()
        .as_ref()
        .unwrap()
        .set_background_appearance(gpui::WindowBackgroundAppearance::Transparent);
    let chrome_during = Rc::new(Cell::new(None));
    ON_LAYOUT.set(Some(Box::new({
        let window_slot = window_slot.clone();
        let host = host.clone();
        let chrome_during = chrome_during.clone();
        move || unsafe {
            drop(window_slot.borrow_mut().take());
            let opaque: Bool = msg_send![&*host, isOpaque];
            chrome_during.set(Some(opaque.as_bool()));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![&*host, layoutIfNeeded];
    }
    assert_eq!(
        chrome_during.get(),
        Some(false),
        "hosted window chrome restore must wait until layoutIfNeeded finishes"
    );
    assert!(run_main_queue_until(|| unsafe {
        let opaque: Bool = msg_send![&*host, isOpaque];
        opaque.as_bool()
    }));
    drop(attachment_b);
    let _: () = unsafe { msg_send![&*host, close] };
}

fn check_cancel_in_layout_outranks_a_later_claim() {
    let platform = MacPlatform::new_attached();
    let host = offscreen_host_window();
    let content: *mut AnyObject = unsafe { msg_send![&*host, contentView] };
    let bounds: Rect = unsafe { msg_send![content, bounds] };
    let slot: Retained<AnyObject> =
        unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: bounds] };
    let probe = layout_probe();
    unsafe {
        let _: () = msg_send![content, addSubview: &*slot];
        let _: () = msg_send![content, addSubview: &*probe];
    }
    let (window, _) = open_hosted(&platform, 97, &host, Some(&slot));
    let _: () = unsafe { msg_send![&*host, layoutIfNeeded] };
    let class = AnyClass::get(c"GPUINativeViewContainer").unwrap();
    let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
    let token: Retained<AnyObject> = unsafe { msg_send![class!(NSObject), new] };
    let staged: Retained<AnyObject> = unsafe {
        msg_send![class, gpui_v1_pendingContainerForPage: &*page, host: &*slot, frame: bounds, token: &*token]
    };
    assert!(!Retained::as_ptr(&staged).is_null());
    let during = Rc::new(Cell::new(None));
    ON_LAYOUT.set(Some(Box::new({
        let (page, slot, staged, token, during) = (
            page.clone(),
            slot.clone(),
            staged.clone(),
            token.clone(),
            during.clone(),
        );
        move || unsafe {
            let cancelled: Bool =
                msg_send![class, gpui_v1_cancelIfPending: &*staged, token: &*token];
            let claimed: Bool =
                msg_send![class, gpui_v1_claim: &*staged, page: &*page, host: &*slot];
            let parent: *mut AnyObject = msg_send![&*page, superview];
            during.set(Some((
                cancelled.as_bool(),
                claimed.as_bool(),
                ptr::eq(parent, &*staged),
            )));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![&*host, layoutIfNeeded];
    }
    assert_eq!(
        during.get(),
        Some((true, false, true)),
        "a cancel accepted during layout leaves nothing to claim and defers only the teardown"
    );
    assert!(run_main_queue_until(|| unsafe {
        let parent: *mut AnyObject = msg_send![&*page, superview];
        parent.is_null()
    }));
    drop(window);
}

fn check_hosted_chrome_replacement_in_layout() {
    let platform = MacPlatform::new_attached();
    let host = offscreen_host_window();
    let red: Retained<AnyObject> = unsafe {
        msg_send![class!(NSColor), colorWithSRGBRed: 1f64, green: 0f64, blue: 0f64, alpha: 1f64]
    };
    let content: *mut AnyObject = unsafe {
        let _: () = msg_send![&*host, setOpaque: Bool::YES];
        let _: () = msg_send![&*host, setBackgroundColor: &*red];
        msg_send![&*host, contentView]
    };
    let bounds: Rect = unsafe { msg_send![content, bounds] };
    let slot: Retained<AnyObject> =
        unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: bounds] };
    let probe = layout_probe();
    unsafe {
        let _: () = msg_send![content, addSubview: &*slot];
        let _: () = msg_send![content, addSubview: &*probe];
    }

    let (first, _) = open_hosted(&platform, 94, &host, Some(&slot));
    first.set_background_appearance(WindowBackgroundAppearance::Transparent);
    assert!(!is_opaque(&host));
    let _: () = unsafe { msg_send![&*host, layoutIfNeeded] };

    let first_slot: Rc<RefCell<Option<Box<dyn PlatformWindow>>>> =
        Rc::new(RefCell::new(Some(first)));
    let during = Rc::new(Cell::new(None));
    ON_LAYOUT.set(Some(Box::new({
        let first_slot = first_slot.clone();
        let host = host.clone();
        let during = during.clone();
        move || {
            drop(first_slot.borrow_mut().take());
            during.set(Some(is_opaque(&host)));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![&*host, layoutIfNeeded];
    }
    assert_eq!(during.get(), Some(false));

    let (second, _) = open_hosted(&platform, 95, &host, Some(&slot));
    second.set_background_appearance(WindowBackgroundAppearance::Transparent);
    run_main_queue(0.2);
    assert!(
        !is_opaque(&host),
        "first owner's deferred chrome restore must not overwrite replacement owner"
    );

    drop(second);
    run_main_queue(0.2);
    assert!(
        is_opaque(&host),
        "replacement owner must restore original opaque host chrome"
    );
    let background: *mut AnyObject = unsafe { msg_send![&*host, backgroundColor] };
    let restored: Bool = unsafe { msg_send![background, isEqual: &*red] };
    assert!(
        restored.as_bool(),
        "replacement owner must restore original host background color"
    );

    let (third, _) = open_hosted(&platform, 93, &host, Some(&slot));
    third.set_background_appearance(WindowBackgroundAppearance::Transparent);
    assert!(!is_opaque(&host));
    let _: () = unsafe { msg_send![&*host, layoutIfNeeded] };

    let third_slot: Rc<RefCell<Option<Box<dyn PlatformWindow>>>> =
        Rc::new(RefCell::new(Some(third)));
    let fourth_slot: Rc<RefCell<Option<Box<dyn PlatformWindow>>>> = Rc::new(RefCell::new(None));
    ON_CONSTRAINTS.set(Some(Box::new({
        let third_slot = third_slot.clone();
        let fourth_slot = fourth_slot.clone();
        let host = host.clone();
        let slot = slot.clone();
        let platform = platform.clone();
        move || {
            drop(third_slot.borrow_mut().take());
            let (fourth, _) = open_hosted(&platform, 92, &host, Some(&slot));
            fourth.set_background_appearance(WindowBackgroundAppearance::Transparent);
            *fourth_slot.borrow_mut() = Some(fourth);
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsUpdateConstraints: Bool::YES];
        let _: () = msg_send![&*host, updateConstraintsIfNeeded];
    }
    run_main_queue(0.2);
    assert!(
        !is_opaque(&host),
        "in-callback replacement owner must keep its transparent chrome"
    );

    drop(fourth_slot.borrow_mut().take());
    run_main_queue(0.2);
    assert!(is_opaque(&host));
    let background: *mut AnyObject = unsafe { msg_send![&*host, backgroundColor] };
    let restored: Bool = unsafe { msg_send![background, isEqual: &*red] };
    assert!(restored.as_bool());

    let _: () = unsafe { msg_send![&*host, close] };
}

fn check_setter_order_across_callback_boundary() {
    let platform = MacPlatform::new_attached();
    let host = offscreen_host_window();
    let content: *mut AnyObject = unsafe { msg_send![&*host, contentView] };
    let bounds: Rect = unsafe { msg_send![content, bounds] };
    let slot: Retained<AnyObject> =
        unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: bounds] };
    let probe = layout_probe();
    unsafe {
        let _: () = msg_send![content, addSubview: &*slot];
        let _: () = msg_send![content, addSubview: &*probe];
    }
    let (mut window, _) = open_hosted(&platform, 91, &host, Some(&slot));
    let initial_path = std::path::Path::new("/ardia-layout-test/initial.txt");
    let stale_path = std::path::Path::new("/ardia-layout-test/stale.txt");
    let final_path = std::path::Path::new("/ardia-layout-test/final.txt");
    let queued_path = std::path::Path::new("/ardia-layout-test/queued.txt");

    window.set_title("Initial");
    window.set_edited(false);
    window.set_document_path(Some(initial_path));
    let _: () = unsafe { msg_send![&*host, layoutIfNeeded] };

    let window_slot: Rc<RefCell<Option<Box<dyn PlatformWindow>>>> =
        Rc::new(RefCell::new(Some(window)));
    let during = Rc::new(Cell::new(None));
    ON_CONSTRAINTS.set(Some(Box::new({
        let window_slot = window_slot.clone();
        let host = host.clone();
        let during = during.clone();
        move || unsafe {
            let mut borrow = window_slot.borrow_mut();
            let window = borrow.as_mut().unwrap();
            window.set_title("Stale");
            window.set_edited(true);
            window.set_document_path(Some(stale_path));
            let edited: Bool = msg_send![&*host, isDocumentEdited];
            let filename: *mut AnyObject = msg_send![&*host, representedFilename];
            let path_unchanged: Bool =
                msg_send![filename, isEqualToString: &*ns_string(c"/ardia-layout-test/initial.txt")];
            during.set(Some((
                window.get_title() == "Initial",
                !edited.as_bool(),
                path_unchanged.as_bool(),
            )));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsUpdateConstraints: Bool::YES];
        let _: () = msg_send![&*host, updateConstraintsIfNeeded];
    }
    assert_eq!(
        during.get(),
        Some((true, true, true)),
        "title, edited, and document path writes must wait until updateConstraintsIfNeeded finishes"
    );

    {
        let mut borrow = window_slot.borrow_mut();
        let window = borrow.as_mut().unwrap();
        window.set_title("Final");
        window.set_edited(false);
        window.set_document_path(Some(final_path));
    }

    run_main_queue(0.2);

    unsafe {
        let borrow = window_slot.borrow();
        let window = borrow.as_ref().unwrap();
        assert_eq!(
            window.get_title(),
            "Final",
            "queued title must not overwrite newer synchronous title"
        );
        let edited: Bool = msg_send![&*host, isDocumentEdited];
        assert!(
            !edited.as_bool(),
            "queued edited state must not overwrite newer synchronous edited state"
        );
        let filename: *mut AnyObject = msg_send![&*host, representedFilename];
        let matches: Bool =
            msg_send![filename, isEqualToString: &*ns_string(c"/ardia-layout-test/final.txt")];
        assert!(
            matches.as_bool(),
            "queued document path must not overwrite newer synchronous document path"
        );
    }

    ON_LAYOUT.set(Some(Box::new({
        let window_slot = window_slot.clone();
        move || {
            let mut borrow = window_slot.borrow_mut();
            let window = borrow.as_mut().unwrap();
            window.set_title("QueuedFirst");
            window.set_title("QueuedLatest");
            window.set_edited(true);
            window.set_document_path(Some(queued_path));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![&*host, layoutIfNeeded];
    }
    assert!(run_main_queue_until(|| unsafe {
        let borrow = window_slot.borrow();
        let window = borrow.as_ref().unwrap();
        let edited: Bool = msg_send![&*host, isDocumentEdited];
        let filename: *mut AnyObject = msg_send![&*host, representedFilename];
        let matches: Bool =
            msg_send![filename, isEqualToString: &*ns_string(c"/ardia-layout-test/queued.txt")];
        window.get_title() == "QueuedLatest" && edited.as_bool() && matches.as_bool()
    }));

    drop(window_slot.borrow_mut().take());
    let _: () = unsafe { msg_send![&*host, close] };
}

fn check_host_resize() {
    let platform = MacPlatform::new_attached();
    let host = offscreen_host_window();
    let content: *mut AnyObject = unsafe { msg_send![&*host, contentView] };
    let mut bounds: Rect = unsafe { msg_send![content, bounds] };
    let slot: Retained<AnyObject> =
        unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: bounds] };
    let probe = layout_probe();
    unsafe {
        let _: () = msg_send![content, addSubview: &*slot];
        let _: () = msg_send![content, addSubview: &*probe];
    }
    let original = close_button_frame(&host);
    let (window, _) = open_hosted(&platform, 97, &host, Some(&slot));
    let window: Rc<dyn PlatformWindow> = window.into();
    let _: () = unsafe { msg_send![&*host, layoutIfNeeded] };
    let page: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
    let sizes = Rc::new(RefCell::new(Vec::new()));
    window.on_resize(Box::new({
        let window = Rc::downgrade(&window);
        let page = page.clone();
        let sizes = sizes.clone();
        let mut attachment = None;
        move |size, _| {
            sizes.borrow_mut().push(size);
            attachment.get_or_insert_with(|| unsafe {
                window
                    .upgrade()
                    .unwrap()
                    .attach_native_view(NativeViewId::for_test(97), NonNull::from(&*page).cast())
                    .unwrap()
            });
        }
    }));
    let during = Rc::new(Cell::new(None));
    ON_LAYOUT.set(Some(Box::new({
        let during = during.clone();
        let page = page.clone();
        let sizes = sizes.clone();
        move || unsafe {
            for _ in 0..2 {
                bounds.width -= 10.;
                let _: () = msg_send![&*slot, setFrame: bounds];
            }
            let parent: *mut AnyObject = msg_send![&*page, window];
            during.set(Some((sizes.borrow().len(), !parent.is_null())));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![&*host, layoutIfNeeded];
    }
    let (callbacks, attached) = during.get().unwrap();
    println!("Host layout: resize callbacks={callbacks}, page attached={attached}");
    assert_eq!((callbacks, attached), (0, false));
    assert!(run_main_queue_until(|| !sizes.borrow().is_empty()));
    assert_eq!(&*sizes.borrow(), &[window.content_size()]);
    let parent: *mut AnyObject = unsafe { msg_send![&*page, window] };
    assert!(ptr::eq(parent, &*host));
    println!("After host layout: one final resize, page attached=true");
    let sibling = offscreen_host_window();
    let (moves, moved) = counter();
    window.on_moved(moved);
    let during = Rc::new(Cell::new(None));
    ON_LAYOUT.set(Some(Box::new({
        let during = during.clone();
        let moves = moves.clone();
        let host = host.clone();
        move || unsafe {
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let name = ns_string(c"NSWindowDidMoveNotification");
            for _ in 0..2 {
                let _: () = msg_send![center, postNotificationName: &*name, object: &*host];
            }
            during.set(Some(moves.get()));
        }
    })));
    unsafe {
        let content: *mut AnyObject = msg_send![&*sibling, contentView];
        let _: () = msg_send![content, addSubview: &*probe];
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![&*sibling, layoutIfNeeded];
    }
    assert_eq!(during.get(), Some(0));
    assert!(run_main_queue_until(|| moves.get() == 1));
    let _: () = unsafe { msg_send![&*sibling, close] };
    window.set_traffic_light_position(point(px(30.), px(20.)));
    let placed = close_button_frame(&host);
    assert_ne!(placed, original);
    let during = Rc::new(Cell::new(None));
    ON_LAYOUT.set(Some(Box::new({
        let host = host.clone();
        let during = during.clone();
        move || {
            drop(window);
            during.set(Some(close_button_frame(&host)));
        }
    })));
    unsafe {
        let _: () = msg_send![content, addSubview: &*probe];
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![&*host, layoutIfNeeded];
    }
    assert_eq!(during.get(), Some(placed));
    println!(
        "Host detach in layout: button x={}, y={}",
        placed.x, placed.y
    );
    assert!(run_main_queue_until(
        || close_button_frame(&host) == original
    ));
    let _: () = unsafe { msg_send![&*host, close] };
}

fn check_observed_host() {
    extern "C-unwind" fn layout_window(this: &AnyObject, _: Sel) {
        HOST_LAYOUTS.set(HOST_LAYOUTS.get() + 1);
        unsafe { msg_send![super(this, class!(NSWindow)), layoutIfNeeded] }
    }

    let mut class = ClassBuilder::new(c"GPUILayoutHost", class!(NSWindow)).unwrap();
    unsafe {
        class.add_method(
            sel!(layoutIfNeeded),
            layout_window as extern "C-unwind" fn(_, Sel),
        );
    }
    let host = host_window(class.register());
    let observer: Retained<AnyObject> = unsafe { msg_send![kvo_observer_class(), new] };
    let key = ns_string(c"title");
    unsafe {
        let content: *mut AnyObject = msg_send![&*host, contentView];
        let bounds: Rect = msg_send![content, bounds];
        let slot: Retained<AnyObject> =
            msg_send![msg_send![class!(NSView), alloc], initWithFrame: bounds];
        let _: () = msg_send![content, addSubview: &*slot];
        let _: () = msg_send![
            &*host,
            addObserver: &*observer,
            forKeyPath: &*key,
            options: 0usize,
            context: ptr::null_mut::<c_void>()
        ];
        let observed = host.class();
        let before = HOST_LAYOUTS.get();
        check_layout(hosted_params(&host, Some(&slot)));
        assert!(HOST_LAYOUTS.get() > before, "the host override still ran");
        assert_eq!(host.class(), observed);
        let notifications = KVO_NOTIFICATIONS.get();
        let _: () = msg_send![&*host, setTitle: &*ns_string(c"After GPUI detach")];
        assert!(KVO_NOTIFICATIONS.get() > notifications);
        let _: () = msg_send![&*host, removeObserver: &*observer, forKeyPath: &*key];
        let _: () = msg_send![&*host, close];
    }
}

fn check_layout(mut params: WindowParams) {
    let platform = MacPlatform::new_attached();
    let host = params.host_window;
    let host_class = host.map(|host| unsafe { (*host.window_ptr().cast::<AnyObject>()).class() });
    params.titlebar = Some(gpui::TitlebarOptions {
        appears_transparent: true,
        traffic_light_position: Some(point(px(22.), px(18.))),
        ..Default::default()
    });
    let window: Rc<dyn PlatformWindow> = platform
        .open_window(
            WindowHandle::<Blank>::new(WindowId::from(98)).into(),
            params,
        )
        .unwrap()
        .into();
    let ns = gpui_ns_window(&*window);
    if let Some(host) = host {
        assert_eq!(host.window_ptr(), ns.cast());
        assert_eq!(host_class, Some(unsafe { (*ns).class() }));
    }
    let view = match window.window_handle().unwrap().as_raw() {
        RawWindowHandle::AppKit(handle) => handle.ns_view.as_ptr().cast::<AnyObject>(),
        _ => unreachable!(),
    };
    let probe = layout_probe();
    unsafe {
        let content: *mut AnyObject = msg_send![ns, contentView];
        let _: () = msg_send![content, addSubview: &*probe];
        let _: () = msg_send![ns, layoutIfNeeded];
    }
    let (frames, mut frame) = counter();
    let (required, mut require) = counter();
    window.on_request_frame(Box::new(move |request| {
        frame();
        if request.require_presentation {
            require();
        }
    }));
    let (inputs, mut input) = counter();
    window.on_input(Box::new(move |event| {
        let pinched = matches!(event, PlatformInput::Pinch(_));
        if pinched || matches!(event, PlatformInput::MouseDown(_)) {
            input();
        }
        DispatchEventResult {
            invalidated: pinched,
            ..Default::default()
        }
    }));
    let (appearances, change) = counter();
    window.on_appearance_changed(change);
    set_window_appearance(ns, c"NSAppearanceNameAqua");
    unsafe {
        let _: () = msg_send![view, viewDidChangeEffectiveAppearance];
    }
    assert!(run_main_queue_until(|| appearances.get() == 1));
    let before = frames.get();
    let start = close_button_frame(unsafe { &*ns });
    let during = Rc::new(Cell::new(None));
    ON_LAYOUT.set(Some(Box::new({
        let window = window.clone();
        let during = during.clone();
        let frames = frames.clone();
        move || unsafe {
            window.set_traffic_light_position(point(px(30.), px(20.)));
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            let name = ns_string(c"NSWindowDidResizeNotification");
            let _: () = msg_send![center, postNotificationName: &*name, object: ns];
            let button = close_button_frame(&*ns);
            let pinch = magnify_event(&*ns, 300., 300., PHASE_BEGAN);
            let _: () = msg_send![view, magnifyWithEvent: &*pinch];
            let swipe = swipe_back_event(&*ns, 300., 300.);
            let _: () = msg_send![view, swipeWithEvent: &*swipe];
            let pinch_frames = frames.get() - before;
            window.draw_with_next_commit();
            let layer: *mut AnyObject = msg_send![view, layer];
            let _: () = msg_send![view, displayLayer: layer];
            let _: () = msg_send![view, displayLayer: layer];
            during.set(Some((button.x, pinch_frames, frames.get() - before)));
        }
    })));
    unsafe {
        let _: () = msg_send![&*probe, setNeedsLayout: Bool::YES];
        let _: () = msg_send![ns, layoutIfNeeded];
    }
    let (x, pinch, total) = during.get().expect("AppKit ran the probe's layout");
    let class = class_name(ns);
    println!("NSView layout: {class}, nested frames={total}, pinch frames={pinch}, button x={x}");
    assert_eq!(inputs.get(), 2);
    assert_eq!((x, pinch, total), (start.x, 0, 0));
    set_window_appearance(ns, c"NSAppearanceNameDarkAqua");
    unsafe {
        let _: () = msg_send![view, viewDidChangeEffectiveAppearance];
    }
    assert!(
        run_main_queue_until(|| required.get() == 1 && appearances.get() == 2),
        "required frames {}, appearance callbacks {}, frames {}: {}",
        required.get(),
        appearances.get(),
        frames.get(),
        window.debug_state()
    );
    let placed = close_button_frame(unsafe { &*ns });
    assert_eq!((placed.x, placed.y), (30., 20.));
    println!("After layout: required frames=1, Aqua/DarkAqua callbacks=2, button x=30");
    if window.debug_state()["frame_source"]["gesture_present"] == true {
        assert!(run_main_queue_until(|| !in_gesture_mode(&*window)));
        let key = ns_string(c"GPUITransactionProbe");
        let marker: Retained<AnyObject> = unsafe { msg_send![class!(NSObject), new] };
        let before = frames.get();
        unsafe {
            let pinch = magnify_event(&*ns, 300., 300., PHASE_BEGAN);
            let _: () = msg_send![class!(CATransaction), setValue: &*marker, forKey: &*key];
            let _: () = msg_send![view, magnifyWithEvent: &*pinch];
            let value: *mut AnyObject = msg_send![class!(CATransaction), valueForKey: &*key];
            assert!(
                ptr::eq(value, &*marker),
                "the gesture flushed the caller's transaction"
            );
        }
        assert_eq!(
            frames.get(),
            before + 1,
            "a normal pinch still draws immediately"
        );
        println!("Ordinary pinch: one synchronous draw, caller's CA transaction intact");
    }
    drop(window);
}
