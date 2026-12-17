use std::cell::RefCell;
use std::sync::OnceLock;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use serde_json::{Value, json};

use super::{Point, WINDOW};

const NONACTIVATING_PANEL: usize = 1 << 7;
const BUFFERED: usize = 2;
const TRANSIENT: usize = 1 << 3;
const IGNORES_CYCLE: usize = 1 << 6;
const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
const ABOVE: isize = 1;
const ROUND: usize = 1;
const LINE_WIDTH: f64 = 4.0;
const BADGE_RADIUS: f64 = 8.0;
const BADGE_PAD_X: f64 = 14.0;
const BADGE_PAD_Y: f64 = 7.0;
const LABEL_SIZE: f64 = 15.0;
const SEMIBOLD: f64 = 0.3;

struct Trail {
    panel: Retained<AnyObject>,
    view: Retained<AnyObject>,
    label: Retained<AnyObject>,
    title: Option<&'static str>,
}

#[derive(Default)]
struct Drawn {
    points: Vec<NSPoint>,
    badge: Option<NSRect>,
}

thread_local! {
    static TRAIL: RefCell<Option<Trail>> = const { RefCell::new(None) };
    static DRAWN: RefCell<Drawn> = RefCell::new(Drawn::default());
}

fn registered(name: &std::ffi::CStr, build: impl FnOnce() -> Option<&'static AnyClass>) -> usize {
    AnyClass::get(name)
        .or_else(build)
        .map_or(0, |class| class as *const AnyClass as usize)
}

fn class_at(raw: usize) -> Option<&'static AnyClass> {
    (raw != 0).then(|| unsafe { &*(raw as *const AnyClass) })
}

extern "C" fn never(_: &AnyObject, _: Sel) -> Bool {
    Bool::NO
}

fn panel_class() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<usize> = OnceLock::new();
    class_at(*CLASS.get_or_init(|| {
        registered(c"ArdiaGpuiGestureTrailPanel", || {
            let mut builder =
                ClassBuilder::new(c"ArdiaGpuiGestureTrailPanel", AnyClass::get(c"NSPanel")?)?;
            unsafe {
                builder.add_method(sel!(canBecomeKeyWindow), never as extern "C" fn(_, _) -> _);
                builder.add_method(sel!(canBecomeMainWindow), never as extern "C" fn(_, _) -> _);
            }
            Some(builder.register())
        })
    }))
}

extern "C" fn draw_trail(_: &AnyObject, _: Sel, _: NSRect) {
    DRAWN.with_borrow(|drawn| unsafe {
        if let Some((first, rest)) = drawn.points.split_first()
            && !rest.is_empty()
        {
            let path: Retained<AnyObject> = msg_send![class!(NSBezierPath), bezierPath];
            let _: () = msg_send![&*path, moveToPoint: *first];
            for next in rest {
                let _: () = msg_send![&*path, lineToPoint: *next];
            }
            let _: () = msg_send![&*path, setLineWidth: LINE_WIDTH];
            let _: () = msg_send![&*path, setLineCapStyle: ROUND];
            let _: () = msg_send![&*path, setLineJoinStyle: ROUND];
            let accent: Retained<AnyObject> = msg_send![class!(NSColor), controlAccentColor];
            let color: Retained<AnyObject> = msg_send![&*accent, colorWithAlphaComponent: 0.9f64];
            let _: () = msg_send![&*color, setStroke];
            let _: () = msg_send![&*path, stroke];
        }
        if let Some(badge) = drawn.badge {
            let shape: Retained<AnyObject> = msg_send![
                class!(NSBezierPath),
                bezierPathWithRoundedRect: badge,
                xRadius: BADGE_RADIUS,
                yRadius: BADGE_RADIUS
            ];
            let fill: Retained<AnyObject> =
                msg_send![class!(NSColor), colorWithWhite: 0.0f64, alpha: 0.72f64];
            let _: () = msg_send![&*fill, setFill];
            let _: () = msg_send![&*shape, fill];
        }
    });
}

fn view_class() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<usize> = OnceLock::new();
    class_at(*CLASS.get_or_init(|| {
        registered(c"ArdiaGpuiGestureTrailView", || {
            let mut builder =
                ClassBuilder::new(c"ArdiaGpuiGestureTrailView", AnyClass::get(c"NSView")?)?;
            unsafe {
                builder.add_method(sel!(drawRect:), draw_trail as extern "C" fn(_, _, _));
            }
            Some(builder.register())
        })
    }))
}

impl Trail {
    fn over(window: &AnyObject) -> Option<Trail> {
        let panel_class = panel_class()?;
        let view_class = view_class()?;
        unsafe {
            let frame: NSRect = msg_send![window, frame];
            let allocated: Allocated<AnyObject> = msg_send![panel_class, alloc];
            let panel: Option<Retained<AnyObject>> = msg_send![
                allocated,
                initWithContentRect: frame,
                styleMask: NONACTIVATING_PANEL,
                backing: BUFFERED,
                defer: Bool::NO
            ];
            let panel = panel?;
            let _: () = msg_send![&*panel, setReleasedWhenClosed: Bool::NO];
            let _: () = msg_send![&*panel, setOpaque: Bool::NO];
            let clear: Retained<AnyObject> = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![&*panel, setBackgroundColor: &*clear];
            let _: () = msg_send![&*panel, setHasShadow: Bool::NO];
            let _: () = msg_send![&*panel, setIgnoresMouseEvents: Bool::YES];
            let behavior = TRANSIENT | IGNORES_CYCLE | FULL_SCREEN_AUXILIARY;
            let _: () = msg_send![&*panel, setCollectionBehavior: behavior];
            let allocated: Allocated<AnyObject> = msg_send![view_class, alloc];
            let bounds = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
            let view: Option<Retained<AnyObject>> = msg_send![allocated, initWithFrame: bounds];
            let view = view?;
            let empty = NSString::from_str("");
            let label: Option<Retained<AnyObject>> =
                msg_send![class!(NSTextField), labelWithString: &*empty];
            let label = label?;
            let font: Retained<AnyObject> =
                msg_send![class!(NSFont), systemFontOfSize: LABEL_SIZE, weight: SEMIBOLD];
            let _: () = msg_send![&*label, setFont: &*font];
            let white: Retained<AnyObject> = msg_send![class!(NSColor), whiteColor];
            let _: () = msg_send![&*label, setTextColor: &*white];
            let _: () = msg_send![&*label, setHidden: Bool::YES];
            let _: () = msg_send![&*view, addSubview: &*label];
            let _: () = msg_send![&*panel, setContentView: &*view];
            let _: () = msg_send![window, addChildWindow: &*panel, ordered: ABOVE];
            Some(Trail {
                panel,
                view,
                label,
                title: None,
            })
        }
    }

    fn show_title(&mut self, title: Option<&'static str>) -> Option<NSRect> {
        let Some(title) = title else {
            if self.title.take().is_some() {
                let _: () = unsafe { msg_send![&*self.label, setHidden: Bool::YES] };
            }
            return None;
        };
        unsafe {
            if self.title != Some(title) {
                let text = NSString::from_str(title);
                let _: () = msg_send![&*self.label, setStringValue: &*text];
                let _: () = msg_send![&*self.label, sizeToFit];
                self.title = Some(title);
            }
            let label: NSRect = msg_send![&*self.label, frame];
            let bounds: NSRect = msg_send![&*self.view, bounds];
            let size = NSSize::new(
                label.size.width + 2.0 * BADGE_PAD_X,
                label.size.height + 2.0 * BADGE_PAD_Y,
            );
            let origin = NSPoint::new(
                (bounds.size.width - size.width) / 2.0,
                (bounds.size.height - size.height) / 2.0,
            );
            let at = NSPoint::new(origin.x + BADGE_PAD_X, origin.y + BADGE_PAD_Y);
            let _: () = msg_send![&*self.label, setFrameOrigin: at];
            let _: () = msg_send![&*self.label, setHidden: Bool::NO];
            Some(NSRect::new(origin, size))
        }
    }

    fn close(self) {
        unsafe {
            let parent: *mut AnyObject = msg_send![&*self.panel, parentWindow];
            if !parent.is_null() {
                let _: () = msg_send![parent, removeChildWindow: &*self.panel];
            }
            let _: () = msg_send![&*self.panel, orderOut: std::ptr::null::<AnyObject>()];
        }
    }
}

pub(super) fn draw(points: &[Point], title: Option<&'static str>) {
    let window = WINDOW.with_borrow(Clone::clone);
    TRAIL.with_borrow_mut(|trail| {
        if trail.is_none() {
            *trail = window.as_deref().and_then(Trail::over);
        }
        let Some(trail) = trail.as_mut() else {
            return;
        };
        let frame: NSRect = unsafe { msg_send![&*trail.panel, frame] };
        let badge = trail.show_title(title);
        DRAWN.with_borrow_mut(|drawn| {
            drawn.points = points
                .iter()
                .map(|p| NSPoint::new(p.x - frame.origin.x, p.y - frame.origin.y))
                .collect();
            drawn.badge = badge;
        });
        let _: () = unsafe { msg_send![&*trail.view, setNeedsDisplay: Bool::YES] };
    });
}

pub(super) fn close_trail() {
    if let Some(trail) = TRAIL.take() {
        trail.close();
    }
    DRAWN.set(Drawn::default());
}

pub fn trail_report() -> Value {
    TRAIL.with_borrow(|trail| {
        let Some(trail) = trail else {
            return Value::Null;
        };
        unsafe {
            let number: isize = msg_send![&*trail.panel, windowNumber];
            let parent: *mut AnyObject = msg_send![&*trail.panel, parentWindow];
            let parent_number: isize = if parent.is_null() {
                0
            } else {
                msg_send![parent, windowNumber]
            };
            let key: Bool = msg_send![&*trail.panel, canBecomeKeyWindow];
            let main: Bool = msg_send![&*trail.panel, canBecomeMainWindow];
            let ignores: Bool = msg_send![&*trail.panel, ignoresMouseEvents];
            let visible: Bool = msg_send![&*trail.panel, isVisible];
            json!({
                "window": number,
                "parent": parent_number,
                "title": trail.title,
                "points": DRAWN.with_borrow(|drawn| drawn.points.len()),
                "canBecomeKey": key.as_bool(),
                "canBecomeMain": main.as_bool(),
                "ignoresMouseEvents": ignores.as_bool(),
                "visible": visible.as_bool(),
            })
        }
    })
}
