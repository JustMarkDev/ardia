use super::*;

thread_local! {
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

fn page_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"GPUIForwardingPage", class!(NSView)).unwrap();
        for selector in [sel!(cursorUpdate:), sel!(otherMouseDown:)] {
            unsafe {
                builder.add_method(selector, forward as extern "C" fn(_, Sel, *mut AnyObject));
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
            let attachment = window
                .attach_native_view(id, NonNull::from(&*page).cast())
                .unwrap();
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
        assert!(window.draw(&scene));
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
        drop(window);
        let _: () = msg_send![&*host, close];
    }
}
