use super::*;

thread_local! {
    static HOST_LAYOUTS: Cell<usize> = const { Cell::new(0) };
    static ON_LAYOUT: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

extern "C" fn layout(this: &AnyObject, _: Sel) {
    let _: () = unsafe { msg_send![super(this, class!(NSView)), layout] };
    if let Some(run) = ON_LAYOUT.take() {
        run();
    }
}

fn layout_probe() -> Retained<AnyObject> {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"GPUILayoutProbe", class!(NSView)).unwrap();
        unsafe { builder.add_method(sel!(layout), layout as extern "C" fn(_, Sel)) };
        builder.register()
    });
    unsafe { msg_send![*class, new] }
}

pub(super) fn run() {
    check_host_resize();
    check_layout(window_params(None));
    let host = offscreen_host_window();
    check_layout(hosted_params(&host, None));
    let _: () = unsafe { msg_send![&*host, close] };
    check_observed_host();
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
    assert!(run_main_queue_until(
        || required.get() == 1 && appearances.get() == 2
    ));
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
