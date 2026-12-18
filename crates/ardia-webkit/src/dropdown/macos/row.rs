use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSEvent, NSResponder, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::{Row, class, clicked, color, hovered};

type Part = Option<Retained<AnyObject>>;
type Parts = (Part, Part, Part);

pub struct RowIvars {
    index: Cell<usize>,
    enabled: Cell<bool>,
    muted: Cell<bool>,
    highlighted: Cell<bool>,
    notice: RefCell<String>,
    parts: RefCell<Vec<Retained<AnyObject>>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiAutofillRow"]
    #[ivars = RowIvars]
    pub struct RowView;

    impl RowView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            self.ivars().enabled.get()
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            unsafe {
                let _: () = msg_send![super(self), updateTrackingAreas];
                let areas: Retained<AnyObject> = msg_send![self, trackingAreas];
                let count: usize = msg_send![&*areas, count];
                for index in (0..count).rev() {
                    let area: Retained<AnyObject> = msg_send![&*areas, objectAtIndex: index];
                    let _: () = msg_send![self, removeTrackingArea: &*area];
                }
            }
            if !self.ivars().enabled.get() {
                return;
            }
            let Some(class) = AnyClass::get(c"NSTrackingArea") else {
                return;
            };
            let options: usize = 0x01 | 0x02 | 0x80 | 0x200;
            unsafe {
                let allocated: objc2::rc::Allocated<AnyObject> = msg_send![class, alloc];
                let area: Option<Retained<AnyObject>> = msg_send![
                    allocated,
                    initWithRect: NSRect::ZERO,
                    options: options,
                    owner: self,
                    userInfo: std::ptr::null::<AnyObject>()
                ];
                if let Some(area) = area {
                    let _: () = msg_send![self, addTrackingArea: &*area];
                }
            }
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            hovered(self.ivars().index.get());
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, _event: &NSEvent) {
            if !self.ivars().highlighted.get() {
                hovered(self.ivars().index.get());
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {}

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let inside = unsafe {
                let at: NSPoint = msg_send![event, locationInWindow];
                let local: NSPoint = msg_send![self, convertPoint: at, fromView: std::ptr::null::<NSView>()];
                let bounds: NSRect = msg_send![self, bounds];
                local.x >= bounds.origin.x
                    && local.y >= bounds.origin.y
                    && local.x <= bounds.origin.x + bounds.size.width
                    && local.y <= bounds.origin.y + bounds.size.height
            };
            if inside && self.ivars().enabled.get() {
                clicked(self.ivars().index.get());
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds: NSRect = unsafe { msg_send![self, bounds] };
            let notice = self.ivars().notice.borrow().clone();
            if !notice.is_empty() {
                draw_notice(&notice, bounds);
            }
            if !self.ivars().highlighted.get() {
                return;
            }
            unsafe {
                let Some(colors) = AnyClass::get(c"NSColor") else {
                    return;
                };
                let Some(paths) = AnyClass::get(c"NSBezierPath") else {
                    return;
                };
                let color: Retained<AnyObject> = msg_send![colors, selectedContentBackgroundColor];
                let _: () = msg_send![&*color, setFill];
                let path: Retained<AnyObject> = msg_send![paths, bezierPathWithRoundedRect: bounds, xRadius: 4.0f64, yRadius: 4.0f64];
                let _: () = msg_send![&*path, fill];
            }
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            unsafe {
                let _: () = msg_send![super(self), layout];
            }
            self.place();
        }
    }
);

fn menu_font(size: f64) -> Option<Retained<AnyObject>> {
    let fonts = class(c"NSFont")?;
    unsafe { msg_send![fonts, menuFontOfSize: size] }
}

fn draw_notice(text: &str, bounds: NSRect) {
    let Some(dictionary) = class(c"NSMutableDictionary") else {
        return;
    };
    unsafe {
        let attributes: Retained<AnyObject> = msg_send![dictionary, new];
        if let Some(font) = menu_font(12.0) {
            let _: () =
                msg_send![&*attributes, setObject: &*font, forKey: &*NSString::from_str("NSFont")];
        }
        if let Some(color) = color("secondaryLabelColor") {
            let _: () = msg_send![&*attributes, setObject: &*color, forKey: &*NSString::from_str("NSColor")];
        }
        let rect = NSRect::new(
            NSPoint::new(32.0, 6.0),
            NSSize::new(bounds.size.width - 42.0, bounds.size.height - 12.0),
        );
        let options: isize = 1 | (1 << 5);
        let string = NSString::from_str(text);
        let _: () =
            msg_send![&*string, drawWithRect: rect, options: options, attributes: &*attributes];
    }
}

fn label(text: &str, size: f64) -> Option<Retained<AnyObject>> {
    let fields = class(c"NSTextField")?;
    unsafe {
        let field: Option<Retained<AnyObject>> =
            msg_send![fields, labelWithString: &*NSString::from_str(text)];
        let field = field?;
        if let Some(font) = menu_font(size) {
            let _: () = msg_send![&*field, setFont: &*font];
        }
        let _: () = msg_send![&*field, setLineBreakMode: 4usize];
        Some(field)
    }
}

fn symbol_view(name: &str) -> Option<Retained<AnyObject>> {
    let images = class(c"NSImage")?;
    let views = class(c"NSImageView")?;
    unsafe {
        let image: Option<Retained<AnyObject>> = msg_send![
            images,
            imageWithSystemSymbolName: &*NSString::from_str(name),
            accessibilityDescription: std::ptr::null::<NSString>()
        ];
        let image = image?;
        if let Some(configs) = class(c"NSImageSymbolConfiguration") {
            let config: Option<Retained<AnyObject>> =
                msg_send![configs, configurationWithPointSize: 13.0f64, weight: 0.0f64];
            if let Some(config) = config {
                let configured: Option<Retained<AnyObject>> =
                    msg_send![&*image, imageWithSymbolConfiguration: &*config];
                if let Some(configured) = configured {
                    return msg_send![views, imageViewWithImage: &*configured];
                }
            }
        }
        msg_send![views, imageViewWithImage: &*image]
    }
}

impl RowView {
    pub(super) fn make(mtm: MainThreadMarker, index: usize, row: &Row) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RowIvars {
            index: Cell::new(index),
            enabled: Cell::new(row.enabled),
            muted: Cell::new(row.muted),
            highlighted: Cell::new(false),
            notice: RefCell::new(if row.enabled {
                String::new()
            } else {
                row.title.clone()
            }),
            parts: RefCell::new(Vec::new()),
        });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        let mut parts = Vec::new();
        if let Some(icon) = symbol_view(&row.symbol) {
            parts.push(icon);
        }
        let title = label(&row.title, if row.enabled { 13.0 } else { 12.0 });
        let detail = label(&row.detail, 11.0);
        unsafe {
            if let Some(icon) = parts.first() {
                let _: () = msg_send![&*view, addSubview: &**icon];
            }
            if let Some(title) = &title {
                let _: () = msg_send![&**title, setHidden: Bool::new(!row.enabled)];
                let _: () = msg_send![&*view, addSubview: &**title];
            }
            if let Some(detail) = &detail {
                let _: () = msg_send![&**detail, setHidden: Bool::new(row.detail.is_empty())];
                let _: () = msg_send![&*view, addSubview: &**detail];
            }
            let spoken = if row.detail.is_empty() {
                row.title.clone()
            } else {
                format!("{}, {}", row.title, row.detail)
            };
            let _: () = msg_send![&*view, setAccessibilityElement: Bool::YES];
            let role = if row.enabled {
                "AXMenuItem"
            } else {
                "AXStaticText"
            };
            let _: () = msg_send![&*view, setAccessibilityRole: &*NSString::from_str(role)];
            let _: () = msg_send![&*view, setAccessibilityLabel: &*NSString::from_str(&spoken)];
        }
        if parts.is_empty() {
            parts.push(unsafe { Retained::cast_unchecked::<AnyObject>(NSObject::new()) });
        }
        parts.extend(title);
        parts.extend(detail);
        *view.ivars().parts.borrow_mut() = parts;
        view.paint();
        view
    }

    fn parts(&self) -> Parts {
        let parts = self.ivars().parts.borrow();
        (
            parts.first().cloned(),
            parts.get(1).cloned(),
            parts.get(2).cloned(),
        )
    }

    fn place(&self) {
        let bounds: NSRect = unsafe { msg_send![self, bounds] };
        let enabled = self.ivars().enabled.get();
        let (icon, title, detail) = self.parts();
        let left = 32.0;
        let width = bounds.size.width - left - 10.0;
        unsafe {
            if let Some(icon) = icon
                && msg_send![&*icon, respondsToSelector: objc2::sel!(setFrame:)]
            {
                let y = if enabled {
                    (bounds.size.height - 16.0) / 2.0
                } else {
                    8.0
                };
                let target = NSRect::new(NSPoint::new(8.0, y), NSSize::new(16.0, 16.0));
                let current: NSRect = msg_send![&*icon, frame];
                if current != target {
                    let _: () = msg_send![&*icon, setFrame: target];
                }
            }
            if !enabled {
                let _: () = msg_send![self, setNeedsDisplay: Bool::YES];
                return;
            }
            let detail_hidden = detail.as_ref().is_none_or(|d| {
                let hidden: Bool = msg_send![&**d, isHidden];
                hidden.as_bool()
            });
            if let Some(title) = title {
                let y = if detail_hidden {
                    (bounds.size.height - 16.0) / 2.0
                } else {
                    4.0
                };
                let target = NSRect::new(NSPoint::new(left, y), NSSize::new(width, 16.0));
                let current: NSRect = msg_send![&*title, frame];
                if current != target {
                    let _: () = msg_send![&*title, setFrame: target];
                }
            }
            if let Some(detail) = detail
                && !detail_hidden
            {
                let target = NSRect::new(NSPoint::new(left, 20.0), NSSize::new(width, 13.0));
                let current: NSRect = msg_send![&*detail, frame];
                if current != target {
                    let _: () = msg_send![&*detail, setFrame: target];
                }
            }
        }
    }

    pub(super) fn set_highlighted(&self, on: bool) {
        if self.ivars().highlighted.replace(on) == on {
            return;
        }
        unsafe {
            let _: () = msg_send![self, setNeedsDisplay: Bool::YES];
        }
        self.paint();
    }

    fn paint(&self) {
        let highlighted = self.ivars().highlighted.get();
        let enabled = self.ivars().enabled.get();
        let muted = self.ivars().muted.get();
        let (icon, title, detail) = self.parts();
        let selected = color("alternateSelectedControlTextColor");
        let secondary = color("secondaryLabelColor");
        let primary = color("labelColor");
        unsafe {
            let title_color = if highlighted {
                selected.clone()
            } else if enabled && !muted {
                primary
            } else {
                secondary.clone()
            };
            if let (Some(title), Some(c)) = (title, title_color) {
                let _: () = msg_send![&*title, setTextColor: &*c];
            }
            let detail_color = if highlighted {
                selected.clone().map(|c| -> Retained<AnyObject> {
                    msg_send![&*c, colorWithAlphaComponent: 0.8f64]
                })
            } else {
                secondary.clone()
            };
            if let (Some(detail), Some(c)) = (detail, detail_color) {
                let _: () = msg_send![&*detail, setTextColor: &*c];
            }
            let icon_color = if highlighted { selected } else { secondary };
            if let (Some(icon), Some(c)) = (icon, icon_color)
                && msg_send![&*icon, respondsToSelector: objc2::sel!(setContentTintColor:)]
            {
                let _: () = msg_send![&*icon, setContentTintColor: &*c];
            }
        }
    }
}
