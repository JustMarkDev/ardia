use super::*;

thread_local! {
    static TRANSITIONS: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
    static DELIVERIES: Cell<usize> = const { Cell::new(0) };
}

extern "C" fn forward(this: &AnyObject, selector: Sel, event: *mut AnyObject) {
    let count = DELIVERIES.get() + 1;
    DELIVERIES.set(count);
    if count == 1 {
        unsafe {
            if selector == sel!(cursorUpdate:) {
                let _: () = msg_send![super(this, class!(NSView)), cursorUpdate: event];
            } else {
                let _: () = msg_send![super(this, class!(NSView)), otherMouseDown: event];
            }
        }
    }
}

extern "C" fn transition(this: &AnyObject, selector: Sel) {
    let mut counts = TRANSITIONS.get();
    unsafe {
        if selector == sel!(viewDidMoveToWindow) {
            let _: () = msg_send![super(this, class!(NSView)), viewDidMoveToWindow];
            let window: *mut AnyObject = msg_send![this, window];
            counts[0] += usize::from(window.is_null());
        } else if selector == sel!(viewDidMoveToSuperview) {
            let _: () = msg_send![super(this, class!(NSView)), viewDidMoveToSuperview];
            counts[1] += 1;
        } else {
            let _: () = msg_send![super(this, class!(NSView)), viewDidHide];
            counts[2] += 1;
        }
    }
    TRANSITIONS.set(counts);
}

fn page_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"GPUIForwardingPage", class!(NSView)).unwrap();
        for selector in [sel!(cursorUpdate:), sel!(otherMouseDown:)] {
            unsafe {
                builder.add_method(selector, forward as extern "C" fn(_, Sel, *mut AnyObject));
            }
        }
        for selector in [
            sel!(viewDidMoveToWindow),
            sel!(viewDidMoveToSuperview),
            sel!(viewDidHide),
        ] {
            unsafe {
                builder.add_method(selector, transition as extern "C" fn(_, Sel));
            }
        }
        builder.register()
    })
}

fn deliveries(window: &AnyObject, page: &AnyObject, at: Point) -> [usize; 2] {
    unsafe {
        let number: isize = msg_send![window, windowNumber];
        let cursor: Retained<AnyObject> = msg_send![
            class!(NSEvent),
            enterExitEventWithType: 17usize,
            location: at,
            modifierFlags: 0usize,
            timestamp: 0f64,
            windowNumber: number,
            context: ptr::null_mut::<AnyObject>(),
            eventNumber: 0isize,
            trackingNumber: 0isize,
            userData: ptr::null_mut::<c_void>()
        ];
        let other = mouse_event(window, 25, at.x, at.y);
        DELIVERIES.set(0);
        let _: () = msg_send![page, cursorUpdate: &*cursor];
        let cursor_count = DELIVERIES.take();
        let _: () = msg_send![page, otherMouseDown: &*other];
        [cursor_count, DELIVERIES.take()]
    }
}

fn adopt(
    window: &dyn PlatformWindow,
    host: &AnyObject,
    page: &AnyObject,
    id: NativeViewId,
) -> Box<dyn std::any::Any> {
    let class = AnyClass::get(c"GPUINativeViewContainer").unwrap();
    let frame = Rect {
        x: 0.,
        y: 0.,
        width: 200.,
        height: 500.,
    };
    unsafe {
        let first: Retained<AnyObject> = msg_send![class!(NSObject), new];
        let second: Retained<AnyObject> = msg_send![class!(NSObject), new];
        let third: Retained<AnyObject> = msg_send![class!(NSObject), new];
        let stage = |token: &AnyObject| -> Retained<AnyObject> {
            msg_send![class, gpui_v1_pendingContainerForPage: page, host: host, frame: frame, token: token]
        };
        let cancel = |parent: &AnyObject, token: &AnyObject| -> Bool {
            msg_send![class, gpui_v1_cancelIfPending: parent, token: token]
        };
        let pending = |parent: &AnyObject| -> Bool { msg_send![class, gpui_v1_isPending: parent] };
        let parent = || -> *mut AnyObject { msg_send![page, superview] };
        let first_parent = stage(&first);
        assert_eq!(pending(&first_parent), Bool::YES);
        assert_eq!(cancel(&first_parent, &second), Bool::NO);
        assert_eq!(cancel(&first_parent, &first), Bool::YES);
        assert!(parent().is_null());
        assert!(TRANSITIONS.get()[0] > 0);
        let abandoned = stage(&third);
        assert_eq!(pending(&abandoned), Bool::YES);
        let _: () = msg_send![page, removeFromSuperview];
        assert!(parent().is_null());
        let staged = stage(&second);
        assert_eq!(pending(&staged), Bool::YES);
        let pointer = Retained::as_ptr(&staged).cast_mut();
        assert_eq!(parent(), pointer);
        let host_window: *mut AnyObject = msg_send![host, window];
        assert!(!host_window.is_null());
        let ax_hidden = || -> Bool { msg_send![&*staged, isAccessibilityHidden] };
        assert_eq!(ax_hidden(), Bool::YES);
        let hit: *mut AnyObject = msg_send![&*staged, hitTest: Point { x: 30., y: 80. }];
        assert!(hit.is_null());
        TRANSITIONS.take();
        let wrong_host: Bool =
            msg_send![class, gpui_v1_claim: &*staged, page: page, host: &*first_parent];
        assert_eq!(wrong_host, Bool::NO);
        let raw = NonNull::from(page).cast();
        let attachment = window
            .try_adopt_staged_native_view(id, raw)
            .unwrap()
            .unwrap();
        assert_eq!(pending(&staged), Bool::NO);
        assert!(
            window
                .try_adopt_staged_native_view(id, raw)
                .unwrap()
                .is_none()
        );
        assert_eq!(cancel(&staged, &second), Bool::NO);
        assert_eq!(cancel(&first_parent, &first), Bool::NO);
        assert_eq!(cancel(&abandoned, &third), Bool::YES);
        assert_eq!(pending(&abandoned), Bool::NO);
        assert_eq!(parent(), pointer);
        let page_window: *mut AnyObject = msg_send![page, window];
        assert_eq!(page_window, host_window);
        let hidden: Bool = msg_send![page, isHiddenOrHasHiddenAncestor];
        assert_eq!(hidden, Bool::NO);
        assert_eq!(ax_hidden(), Bool::YES);
        assert_eq!(TRANSITIONS.get(), [0; 3]);
        attachment
    }
}

pub(super) fn run() {
    let platform = MacPlatform::new_attached();
    let host = plain_host_window();
    unsafe {
        let content: *mut AnyObject = msg_send![&*host, contentView];
        let frame = Rect {
            x: 100.,
            y: 50.,
            width: 600.,
            height: 500.,
        };
        let embedded: Retained<AnyObject> =
            msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame];
        let _: () = msg_send![content, addSubview: &*embedded];
        let (window, gpui) = open_hosted(&platform, 9924, &host, Some(&embedded));
        let scale = window.scale_factor();
        let mut scene = Scene::default();
        let pages = [0, 1, 2].map(|i| {
            let id = NativeViewId::for_test(i);
            let page: Retained<AnyObject> = msg_send![page_class(), new];
            let attachment = if i == 0 {
                adopt(&*window, &embedded, &page, id)
            } else {
                window
                    .attach_native_view(id, NonNull::from(&*page).cast())
                    .unwrap()
            };
            let mut paint = page_view(
                i,
                scaled(i as f32 * 200. * scale, 0., 200. * scale, 500. * scale),
            );
            if i == 2 {
                paint.opacity = 0.5;
            }
            scene.insert_primitive(paint);
            window.set_native_view_corner_radius(id, px(24.).into());
            (page, attachment)
        });
        let routes = Rc::new(Cell::new(0));
        let calls = routes.clone();
        window.on_hit_test_native_view(Box::new(move |position| {
            calls.set(calls.get() + 1);
            let x = position.x.as_f32();
            (!(40. ..60.).contains(&x)).then(|| NativeViewId::for_test((x / 200.) as u64))
        }));
        scene.finish();
        assert!(drawn(&*window, &scene));
        assert!(run_main_queue_until(|| {
            window.debug_state()["renderer"]["deferred_presents_pending"] == 0
        }));
        gpui_macos::wait_for_last_frame(&*window).expect("the native hits frame completes");
        let siblings = subviews(&*embedded);
        let index = |view| siblings.iter().position(|v| *v == view).unwrap();
        let hit = |view: *mut AnyObject, point: Point| -> *mut AnyObject {
            msg_send![view, hitTest: point]
        };
        for (i, (page, _)) in pages.iter().enumerate() {
            let container: *mut AnyObject = msg_send![&**page, superview];
            let ax_hidden: Bool = msg_send![container, isAccessibilityHidden];
            assert_eq!(ax_hidden, Bool::NO);
            let promoted = i < 2;
            assert_eq!(index(container) > index(gpui), promoted);
            let point = Point {
                x: 80. + 200. * i as f64,
                y: 250.,
            };
            let at = Point {
                x: frame.x + point.x,
                y: frame.y + point.y,
            };
            let child = Retained::as_ptr(page).cast_mut();
            routes.set(0);
            assert_eq!(hit(content, at), child);
            assert_eq!(routes.get(), 1, "only the pane under the pointer asks GPUI");
            assert_eq!(
                deliveries(&host, page, at),
                [1, 1],
                "cursorUpdate: and otherMouseDown: on page {i}"
            );
            assert_eq!(
                hit(gpui, point),
                if promoted { ptr::null_mut() } else { child }
            );
            assert_eq!(
                hit(container, point),
                if promoted { child } else { ptr::null_mut() }
            );
        }
        let page = &*pages[0].0;
        for at in [Point { x: 101., y: 549. }, Point { x: 150., y: 300. }] {
            assert_eq!(hit(content, at), gpui);
            assert_eq!(deliveries(&host, page, at), [1, 1]);
        }
        let container: *mut AnyObject = msg_send![page, superview];
        let point = Point { x: 80., y: 250. };
        let at = Point { x: 180., y: 300. };
        let _: () = msg_send![container, setHidden: Bool::YES];
        routes.set(0);
        assert!(hit(container, point).is_null());
        assert_eq!(routes.get(), 0);
        assert_eq!(hit(gpui, point), gpui);
        assert_eq!(hit(content, at), gpui);
        assert_eq!(deliveries(&host, page, at), [1, 1]);
        let _: () = msg_send![container, setHidden: Bool::NO];
        let _: () =
            msg_send![&*embedded, addSubview: container, positioned: -1isize, relativeTo: gpui];
        assert!(hit(container, point).is_null());
        assert!(ptr::eq(hit(gpui, point), page));
        assert!(ptr::eq(hit(content, at), page));
        assert_eq!(deliveries(&host, page, at), [1, 1]);

        let page = &*pages[2].0;
        let container: *mut AnyObject = msg_send![page, superview];
        let _: () =
            msg_send![&*embedded, addSubview: container, positioned: 1isize, relativeTo: gpui];
        let point = Point { x: 480., y: 250. };
        let at = Point { x: 580., y: 300. };
        assert!(hit(gpui, point).is_null());
        assert!(ptr::eq(hit(container, point), page));
        assert!(ptr::eq(hit(content, at), page));
        assert_eq!(deliveries(&host, page, at), [1, 1]);
        drop(pages);
        let class = AnyClass::get(c"GPUINativeViewContainer").unwrap();
        let pending_page: Retained<AnyObject> = msg_send![page_class(), new];
        let token: Retained<AnyObject> = msg_send![class!(NSObject), new];
        let pending: Retained<AnyObject> = msg_send![class, gpui_v1_pendingContainerForPage: &*pending_page, host: &*embedded, frame: frame, token: &*token];
        let _: () = msg_send![&*host, close];
        let still_pending: Bool = msg_send![class, gpui_v1_isPending: &*pending];
        let cancelled: Bool = msg_send![class, gpui_v1_cancelIfPending: &*pending, token: &*token];
        let parent: *mut AnyObject = msg_send![&*pending_page, superview];
        assert_eq!(still_pending, Bool::NO);
        assert_eq!(cancelled, Bool::NO);
        assert!(parent.is_null());
        drop(window);
    }
}
