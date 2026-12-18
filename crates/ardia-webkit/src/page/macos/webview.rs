use super::*;

thread_local! {
    pub(super) static COUNTED_OVERLAYS: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
    pub(super) static PLAIN_ESCAPE_PENDING: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
}

fn event_is_plain_escape(event: &NSEvent) -> bool {
    let is_key_down = event.r#type() == NSEventType::KeyDown;
    let is_repeat = is_key_down && event.isARepeat();
    let blocked = event.modifierFlags().intersects(
        NSEventModifierFlags::Command
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Shift,
    );
    let key_code = if is_key_down { event.keyCode() } else { 0 };
    let chars = is_key_down
        .then(|| event.charactersIgnoringModifiers().map(|s| s.to_string()))
        .flatten();
    is_plain_escape_key(is_key_down, is_repeat, key_code, chars.as_deref(), blocked)
}

define_class!(
    #[unsafe(super(WKWebView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaWKWebView"]
    #[ivars = Cell<PaintMark>]
    pub(super) struct ArdiaWKWebView;

    unsafe impl NSObjectProtocol for ArdiaWKWebView {}

    impl ArdiaWKWebView {
        #[unsafe(method(viewDidHide))]
        fn view_did_hide(&self) {
            let mut mark = self.ivars().get();
            mark.hidden();
            self.ivars().set(mark);
            unsafe {
                let _: () = msg_send![super(self), viewDidHide];
            }
        }

        #[unsafe(method(viewDidUnhide))]
        fn view_did_unhide(&self) {
            let showing = self.next_showing();
            unsafe {
                let _: () = msg_send![super(self), viewDidUnhide];
            }
            self.mark_next_presentation(showing);
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            let showing = self.next_showing();
            unsafe {
                let _: () = msg_send![super(self), viewDidMoveToWindow];
            }
            if web_shown_in_window(self) {
                self.mark_next_presentation(showing);
            }
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
            if let Some(view) = unsafe { hit.as_ref() } {
                let name = view.class().name().to_string_lossy();
                if swallows_paused_video_click(&name) {
                    let fresh = COUNTED_OVERLAYS.with(|seen| {
                        let mut seen = seen.borrow_mut();
                        if seen.len() >= 256 {
                            seen.clear();
                        }
                        seen.insert(hit as usize)
                    });
                    if fresh {
                        ardia_telemetry::counts::count(
                            "webkit_paused_video_overlay_clicks_passed",
                        );
                    }
                    return (self as *const Self).cast::<NSView>().cast_mut();
                }
            }
            hit
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> Bool {
            let became: Bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if became.as_bool() {
                dialog_takes_focus_from(self);
            }
            became
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            note_person_input(self);
            unsafe {
                let _: () = msg_send![super(self), mouseDown: event];
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if dialog_takes_key(self, event) {
                return;
            }
            note_person_input(self);
            let key = self as *const Self as usize;
            let plain = event_is_plain_escape(event);
            PLAIN_ESCAPE_PENDING.with(|pending| {
                let mut pending = pending.borrow_mut();
                if plain {
                    pending.insert(key);
                } else {
                    pending.remove(&key);
                }
            });
            unsafe {
                let _: () = msg_send![super(self), keyDown: event];
            }
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> Bool {
            if dialog_holds_keys(self) {
                return Bool::NO;
            }
            if !event_is_plain_escape(event) {
                let key = self as *const Self as usize;
                PLAIN_ESCAPE_PENDING.with(|pending| {
                    pending.borrow_mut().remove(&key);
                });
            }
            unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> Bool {
            let key = self as *const Self as usize;
            PLAIN_ESCAPE_PENDING.with(|pending| {
                pending.borrow_mut().remove(&key);
            });
            unsafe { msg_send![super(self), resignFirstResponder] }
        }

        #[unsafe(method_id(accessibilityAttributeValue:))]
        fn accessibility_attribute_value(
            &self,
            attribute: &NSString,
        ) -> Option<Retained<AnyObject>> {
            let base: Option<Retained<AnyObject>> =
                unsafe { msg_send![super(self), accessibilityAttributeValue: attribute] };
            if attribute.to_string() == "AXChildren" {
                dialog_accessibility_children(self, base)
            } else {
                base
            }
        }

        #[unsafe(method_id(accessibilityFocusedUIElement))]
        fn accessibility_focused_element(&self) -> Option<Retained<AnyObject>> {
            match dialog_accessibility_focus(self) {
                Some(focused) => Some(focused),
                None => unsafe { msg_send![super(self), accessibilityFocusedUIElement] },
            }
        }

        #[unsafe(method_id(accessibilityHitTest:))]
        fn accessibility_hit_test(&self, point: NSPoint) -> Option<Retained<AnyObject>> {
            match dialog_accessibility_hit(self, point) {
                Some(hit) => Some(hit),
                None => unsafe { msg_send![super(self), accessibilityHitTest: point] },
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            let key = self as *const Self as usize;
            let had_plain =
                PLAIN_ESCAPE_PENDING.with(|pending| pending.borrow_mut().remove(&key));
            if !had_plain {
                return;
            }
            if let Some((tab, sink)) = owner_of(self) {
                sink(tab, WebKitEvent::UnclaimedEscape);
            }
        }
    }
);

pub(super) fn make_view(
    mtm: MainThreadMarker,
    configuration: &WKWebViewConfiguration,
) -> Retained<WKWebView> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0));
    let web = ArdiaWKWebView::alloc(mtm).set_ivars(Cell::new(PaintMark::default()));
    let web: Retained<ArdiaWKWebView> = unsafe {
        msg_send![
            super(web),
            initWithFrame: frame,
            configuration: configuration
        ]
    };
    Retained::into_super(web)
}

impl ArdiaWKWebView {
    fn next_showing(&self) -> u64 {
        let mut mark = self.ivars().get();
        let showing = mark.shown();
        self.ivars().set(mark);
        showing
    }

    fn mark_next_presentation(&self, showing: u64) {
        if !responds(self, sel!(_doAfterNextPresentationUpdate:)) {
            return;
        }
        let weak = Weak::new(self);
        let carried = crate::counted::carried();
        let completion = RcBlock::new(move || {
            let _counting = carried.enter();
            if let Some(web) = weak.load() {
                web.presented(showing);
            }
        });
        let _: () = unsafe { msg_send![self, _doAfterNextPresentationUpdate: &*completion] };
    }

    fn presented(&self, showing: u64) {
        let mut mark = self.ivars().get();
        mark.presented(showing);
        self.ivars().set(mark);
    }
}

pub(super) fn web_shown_in_window(web: &WKWebView) -> bool {
    web.window().is_some() && !web.isHiddenOrHasHiddenAncestor()
}

pub fn page_frame(tab: &TabId) -> Option<ardia_engine::PageFrame> {
    with_page(tab, |page| {
        let web = page.web.downcast_ref::<ArdiaWKWebView>()?;
        if !responds(web, sel!(_doAfterNextPresentationUpdate:)) {
            return None;
        }
        Some(web.ivars().get().frame(!web_shown_in_window(web)))
    })
    .flatten()
}

pub(super) fn reveal_initial_page(web: &WKWebView) {
    show_hidden(web);
    lift_backdrop(web);
}

fn show_hidden(web: &WKWebView) {
    if web.alphaValue() == 0.0 {
        web.setAlphaValue(1.0);
    }
}

const BACKDROP_LAYER: &str = "ardia.unpaintedBackdrop";
const LAYER_FILLS_WIDTH_AND_HEIGHT: u32 = 2 | 16;

fn paint_backdrop(backdrop: &AnyObject, wanted: Rgba) {
    if backdrop_color(backdrop).is_some_and(|shown| {
        [shown.r - wanted.r, shown.g - wanted.g, shown.b - wanted.b]
            .iter()
            .all(|gap| gap.abs() < 1e-3)
    }) {
        return;
    }
    unsafe {
        let color: Retained<AnyObject> = msg_send![
            objc2::class!(NSColor),
            colorWithSRGBRed: wanted.r,
            green: wanted.g,
            blue: wanted.b,
            alpha: 1.0f64
        ];
        let cg: *const objc2_core_graphics::CGColor = msg_send![&*color, CGColor];
        let _: () = msg_send![backdrop, setBackgroundColor: cg];
    }
}

fn backdrop_color(backdrop: &AnyObject) -> Option<Rgba> {
    unsafe {
        let cg: *const objc2_core_graphics::CGColor = msg_send![backdrop, backgroundColor];
        if cg.is_null() {
            return None;
        }
        let color: Option<Retained<AnyObject>> =
            msg_send![objc2::class!(NSColor), colorWithCGColor: cg];
        let color: Option<Retained<AnyObject>> =
            msg_send![&*color?, colorUsingColorSpace: &*srgb()];
        let color = color?;
        Some(Rgba {
            r: msg_send![&*color, redComponent],
            g: msg_send![&*color, greenComponent],
            b: msg_send![&*color, blueComponent],
            a: msg_send![&*color, alphaComponent],
        })
    }
}

fn srgb() -> Retained<AnyObject> {
    unsafe { msg_send![objc2::class!(NSColorSpace), sRGBColorSpace] }
}

pub(super) fn lay_backdrop(web: &WKWebView, color: Rgba) {
    let layer: Option<Retained<AnyObject>> = unsafe {
        let _: () = msg_send![web, setWantsLayer: true];
        msg_send![web, layer]
    };
    let Some(layer) = layer else {
        return;
    };
    unsafe {
        let backdrop: Retained<AnyObject> = msg_send![objc2::class!(CALayer), layer];
        let _: () = msg_send![&*backdrop, setName: &*NSString::from_str(BACKDROP_LAYER)];
        paint_backdrop(&backdrop, color);
        let bounds: NSRect = msg_send![&*layer, bounds];
        let _: () = msg_send![&*backdrop, setFrame: bounds];
        let _: () = msg_send![&*backdrop, setAutoresizingMask: LAYER_FILLS_WIDTH_AND_HEIGHT];
        let _: () = msg_send![&*layer, insertSublayer: &*backdrop, atIndex: 0u32];
    }
}

fn backdrops(web: &WKWebView) -> Vec<Retained<AnyObject>> {
    let layer: Option<Retained<AnyObject>> = unsafe { msg_send![web, layer] };
    let Some(layer) = layer else {
        return Vec::new();
    };
    unsafe {
        let sublayers: Option<Retained<AnyObject>> = msg_send![&*layer, sublayers];
        let Some(sublayers) = sublayers else {
            return Vec::new();
        };
        let count: usize = msg_send![&*sublayers, count];
        (0..count)
            .filter_map(|index| {
                let sublayer: Retained<AnyObject> = msg_send![&*sublayers, objectAtIndex: index];
                let name: Option<Retained<NSString>> = msg_send![&*sublayer, name];
                name.is_some_and(|name| name.to_string() == BACKDROP_LAYER)
                    .then_some(sublayer)
            })
            .collect()
    }
}

pub(super) fn has_backdrop(web: &WKWebView) -> bool {
    !backdrops(web).is_empty()
}

fn lift_backdrop(web: &WKWebView) {
    for backdrop in backdrops(web) {
        let _: () = unsafe { msg_send![&*backdrop, removeFromSuperlayer] };
    }
}

pub fn show_unpainted(tab: &TabId) {
    with_page(tab, |page| show_hidden(&page.web));
}

pub fn recolor_backdrop(tab: &TabId, color: Rgba) {
    let recolor = |page: &Page| {
        for backdrop in backdrops(&page.web) {
            paint_backdrop(&backdrop, color);
        }
    };
    RETIRING.with(|retiring| retiring.borrow().get(tab).map(&recolor));
    with_page(tab, recolor);
}
