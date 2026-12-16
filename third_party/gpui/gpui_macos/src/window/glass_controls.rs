use super::liquid_glass;
use futures::{StreamExt, channel::mpsc};
use gpui::{
    App, BackdropAppearance, Div, LiquidGlassStyle, NativeView, ParentElement, Pixels, Styled,
    Window, div,
};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, NSObject, NSObjectProtocol},
    sel,
};
use objc2_app_kit::{
    NSAppearanceCustomization, NSButton, NSColor, NSControlSize, NSFontWeightMedium, NSImage,
    NSImageSymbolConfiguration, NSSwitch, NSView,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};
use std::{cell::RefCell, ptr::NonNull, rc::Rc};

#[allow(missing_docs)]
#[derive(Clone, Copy, PartialEq)]
pub struct GlassButton {
    pub symbol: &'static str,
    pub label: &'static str,
}

#[allow(missing_docs)]
#[derive(Clone, Copy, PartialEq)]
pub struct GlassControls<const N: usize> {
    pub id: &'static str,
    pub dark: bool,
    pub width: Pixels,
    pub height: Pixels,
    pub buttons: [GlassButton; N],
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GPUIGlassControlTarget"]
    #[ivars = mpsc::UnboundedSender<usize>]
    struct ControlTarget;

    unsafe impl NSObjectProtocol for ControlTarget {}

    impl ControlTarget {
        #[unsafe(method(invoke:))]
        fn invoke(&self, sender: &NSButton) {
            if sender.isEnabled() {
                let _ = self.ivars().unbounded_send(sender.tag() as usize);
            }
        }

        #[unsafe(method(switchChanged:))]
        fn switch_changed(&self, sender: &NSSwitch) {
            if sender.isEnabled() {
                let on = sender.state() != 0;
                if sender.tag() != 0 {
                    sender.setState(isize::from(!on));
                }
                let _ = self.ivars().unbounded_send(usize::from(on));
            }
        }
    }
);

type Action = Rc<dyn Fn(usize, &mut Window, &mut App)>;

struct Host<const N: usize> {
    config: GlassControls<N>,
    view: NativeView,
    buttons: Vec<Retained<NSButton>>,
    bridge: ActionBridge,
}

struct ActionBridge {
    action: Rc<RefCell<Action>>,
    target: Retained<ControlTarget>,
    _task: gpui::Task<()>,
}

impl ActionBridge {
    fn new(mtm: MainThreadMarker, action: Action, window: &mut Window, cx: &mut App) -> Self {
        let (sender, mut receiver) = mpsc::unbounded();
        let target = ControlTarget::alloc(mtm).set_ivars(sender);
        let target: Retained<ControlTarget> = unsafe { msg_send![super(target), init] };
        let action = Rc::new(RefCell::new(action));
        let callback = action.clone();
        let task = window.spawn(cx, async move |cx| {
            while let Some(index) = receiver.next().await {
                let action = callback.borrow().clone();
                if cx.update(|window, cx| action(index, window, cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            action,
            target,
            _task: task,
        }
    }
}

fn configure_button(button: &NSButton, enabled: bool) {
    button.setEnabled(enabled);
    button.setBordered(enabled);
    button.setShowsBorderOnlyWhileMouseInside(enabled);
}

impl<const N: usize> GlassControls<N> {
    #[allow(missing_docs)]
    pub fn element(
        self,
        enabled: &[bool; N],
        action: Action,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        if self.buttons.is_empty()
            || !window.composites_liquid_glass()
            || !liquid_glass::liquid_glass_available()
        {
            return None;
        }
        let mtm = MainThreadMarker::new()?;
        let state = window.use_keyed_state(self.id, cx, |_, _| None::<Host<N>>);
        if state
            .read(cx)
            .as_ref()
            .is_none_or(|host| host.config != self)
        {
            let host = self.attach(mtm, action.clone(), window, cx)?;
            state.update(cx, |state, _| *state = Some(host));
        }
        let host = state.read(cx).as_ref()?;
        host.bridge.action.replace(action);
        for (button, enabled) in host.buttons.iter().zip(enabled) {
            if button.isEnabled() != *enabled {
                configure_button(button, *enabled);
            }
        }
        let radius = self.height / 2.;
        window.set_native_view_hole_radius(&host.view, radius);
        Some(
            div()
                .flex_none()
                .w(self.width)
                .h(self.height)
                .child(host.view.clone()),
        )
    }

    fn attach(
        self,
        mtm: MainThreadMarker,
        action: Action,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Host<N>> {
        let width = f64::from(f32::from(self.width));
        let height = f64::from(f32::from(self.height));
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(width, height));
        let class = AnyClass::get(c"NSGlassEffectView")?;
        let glass: Retained<NSView> = unsafe { msg_send![class, new] };
        glass.setFrame(frame);
        let side = if self.dark {
            BackdropAppearance::Dark
        } else {
            BackdropAppearance::Light
        };
        glass.setAppearance(liquid_glass::appearance(Some(side)).as_deref());
        liquid_glass::configure_glass(
            &glass,
            height / 2.,
            None,
            LiquidGlassStyle::InteractiveRegular,
        );
        let content = NSView::initWithFrame(NSView::alloc(mtm), frame);
        unsafe {
            let _: () = msg_send![&*glass, setContentView: &*content];
        }
        let bridge = ActionBridge::new(mtm, action, window, cx);
        let button_width = width / self.buttons.len() as f64;
        let diameter = (height.min(button_width) * 0.8).round();
        let size = NSImageSymbolConfiguration::configurationWithPointSize_weight(
            (diameter * 0.47).round(),
            unsafe { NSFontWeightMedium },
        );
        let palette = NSImageSymbolConfiguration::configurationWithPaletteColors(
            &NSArray::from_retained_slice(&[NSColor::labelColor()]),
        );
        let inset = (button_width - diameter) / 2.;
        let mut buttons = Vec::with_capacity(self.buttons.len());
        for (index, item) in self.buttons.iter().enumerate() {
            let label = NSString::from_str(item.label);
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(item.symbol),
                Some(&label),
            )?;
            let image = image.imageWithSymbolConfiguration(&size)?;
            let button = unsafe {
                NSButton::buttonWithImage_target_action(
                    &image,
                    Some(&bridge.target),
                    Some(sel!(invoke:)),
                    mtm,
                )
            };
            button.setBezelStyle(objc2_app_kit::NSBezelStyle::Circular);
            button.setSymbolConfiguration(Some(&palette));
            configure_button(&button, true);
            button.setTag(index as isize);
            button.setToolTip(Some(&label));
            button.setFrame(NSRect::new(
                NSPoint::new(
                    index as f64 * button_width + inset,
                    (height - diameter) / 2.,
                ),
                NSSize::new(diameter, diameter),
            ));
            content.addSubview(&button);
            buttons.push(button);
        }
        let view = unsafe { NativeView::new(NonNull::from(&*glass).cast(), window, cx) }.ok()?;
        window.set_native_view_corner_radius(&view, self.height / 2.);
        Some(Host {
            config: self,
            view,
            buttons,
            bridge,
        })
    }
}

#[allow(missing_docs)]
#[derive(Clone, Copy, PartialEq)]
pub enum GlassSwitch {
    Small,
    Mini,
}

struct SwitchHost {
    control: Retained<NSSwitch>,
    backing: Retained<objc2::runtime::AnyObject>,
    view: NativeView,
    bridge: ActionBridge,
    label: Option<gpui::SharedString>,
    style: Option<(BackdropAppearance, GlassSwitch, gpui::Rgba)>,
}

#[allow(missing_docs)]
pub struct SwitchState {
    pub id: gpui::ElementId,
    pub backing: gpui::Rgba,
    pub label: Option<gpui::SharedString>,
    pub on: bool,
    pub enabled: bool,
    pub asks_first: bool,
    pub appearance: BackdropAppearance,
}

#[allow(missing_docs)]
impl GlassSwitch {
    pub fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Small => (44., 20.),
            Self::Mini => (36., 16.),
        }
    }

    pub fn element(
        self,
        spec: SwitchState,
        action: Rc<dyn Fn(bool, &mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        if !window.composites_liquid_glass() || !liquid_glass::liquid_glass_available() {
            return None;
        }
        let mtm = MainThreadMarker::new()?;
        let (w, h) = self.dimensions();
        let key = gpui::ElementId::NamedChild(std::sync::Arc::new(spec.id), "native-switch".into());
        let callback: Action = Rc::new(move |value, window, cx| action(value != 0, window, cx));
        let state = window.use_keyed_state(key, cx, |window, cx| {
            let bridge = ActionBridge::new(mtm, callback.clone(), window, cx);
            let frame = NSRect::new(NSPoint::ZERO, NSSize::new(w.into(), h.into()));
            let container = NSView::initWithFrame(NSView::alloc(mtm), frame);
            container.setWantsLayer(true);
            let backing = unsafe { msg_send![&*container, layer] };
            let control = NSSwitch::initWithFrame(NSSwitch::alloc(mtm), frame);
            unsafe {
                control.setTarget(Some(&bridge.target));
                control.setAction(Some(sel!(switchChanged:)));
            }
            container.addSubview(&control);
            let view =
                unsafe { NativeView::new(NonNull::from(&*container).cast(), window, cx) }.ok()?;
            Some(SwitchHost {
                control,
                backing,
                view,
                bridge,
                label: None,
                style: None,
            })
        });
        state.update(cx, |state, _| {
            let host = state.as_mut()?;
            let control = &host.control;
            let style = (spec.appearance, self, spec.backing);
            if host.style != Some(style) {
                host.style = Some(style);
                let color = liquid_glass::ns_color(spec.backing, false);
                unsafe {
                    liquid_glass::set_layer_color(&host.backing, Some(&color));
                }
                control.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w.into(), h.into())));
                control.setAppearance(liquid_glass::appearance(Some(spec.appearance)).as_deref());
                control.setControlSize(match self {
                    Self::Small => NSControlSize::Small,
                    Self::Mini => NSControlSize::Mini,
                });
                let radius = gpui::px(h / 2.);
                window.set_native_view_corner_radius(&host.view, radius);
                window.set_native_view_hole_radius(&host.view, radius);
            }
            if host.label != spec.label {
                host.label = spec.label;
                let label = host.label.as_deref().map(NSString::from_str);
                unsafe {
                    let _: () = msg_send![&**control, setAccessibilityLabel: label.as_deref()];
                }
            }
            if control.isEnabled() != spec.enabled {
                control.setEnabled(spec.enabled);
            }
            if control.tag() != isize::from(spec.asks_first) {
                control.setTag(isize::from(spec.asks_first));
            }
            if control.state() != isize::from(spec.on) {
                control.setState(isize::from(spec.on));
            }
            host.bridge.action.replace(callback);
            Some(
                div()
                    .flex_none()
                    .w(gpui::px(w))
                    .h(gpui::px(h))
                    .child(host.view.clone()),
            )
        })
    }
}
