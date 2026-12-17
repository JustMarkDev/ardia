use super::*;
use objc2::{ffi, rc::Weak as WeakObject};
use std::sync::atomic::Ordering;

static TOKEN_KEY: u8 = 0;

thread_local! {
    static PENDING: RefCell<Vec<Rc<Ticket>>> = const { RefCell::new(Vec::new()) };
}

struct Ticket {
    owner: Weak<Mutex<MacWindowState>>,
    foreground_executor: gpui::ForegroundExecutor,
    container: WeakObject<NSView>,
    page: WeakObject<NSView>,
    host: WeakObject<NSView>,
    window: WeakObject<NSWindow>,
    token: WeakObject<AnyObject>,
}

fn associate(container: &NSView, token: *mut AnyObject) {
    unsafe {
        ffi::objc_setAssociatedObject(
            ptr::from_ref(container).cast_mut().cast(),
            ptr::from_ref(&TOKEN_KEY).cast(),
            token,
            ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
    }
}

fn pending(container: &NSView) -> Option<Rc<Ticket>> {
    if !ptr::eq(container.class(), container_class()) {
        return None;
    }
    let token = unsafe {
        ffi::objc_getAssociatedObject(
            ptr::from_ref(container).cast(),
            ptr::from_ref(&TOKEN_KEY).cast(),
        )
    };
    if token.is_null() {
        return None;
    }
    PENDING.with_borrow(|tickets| {
        tickets
            .iter()
            .find(|ticket| {
                ticket
                    .token
                    .load()
                    .is_some_and(|stored| ptr::eq(&*stored, token))
                    && ticket
                        .container
                        .load()
                        .is_some_and(|view| ptr::eq(&*view, container))
            })
            .cloned()
    })
}

impl Ticket {
    fn retire(self: &Rc<Self>, container: &NSView) -> bool {
        let retired = PENDING.with_borrow_mut(|tickets| {
            let Some(index) = tickets.iter().position(|ticket| Rc::ptr_eq(self, ticket)) else {
                return false;
            };
            tickets.swap_remove(index);
            true
        });
        if retired {
            associate(container, ptr::null_mut());
        }
        retired
    }

    fn same_host(&self, container: &NSView, host: &NSView) -> bool {
        self.host
            .load()
            .is_some_and(|expected| ptr::eq(&*expected, host))
            && is_in_container(container, host)
            && self.window.load().is_some_and(|expected| {
                host.window()
                    .is_some_and(|window| ptr::eq(&*window, &*expected))
                    && container
                        .window()
                        .is_some_and(|window| ptr::eq(&*window, &*expected))
            })
    }

    fn matches(&self, container: &NSView, page: &NSView, host: &NSView) -> bool {
        self.same_host(container, host)
            && self
                .page
                .load()
                .is_some_and(|expected| ptr::eq(&*expected, page))
            && is_in_container(page, container)
            && container.subviews().len() == 1
            && page.window().is_some_and(|window| {
                self.window
                    .load()
                    .is_some_and(|expected| ptr::eq(&*window, &*expected))
            })
    }

    fn owned_by(&self, state: &Rc<Mutex<MacWindowState>>) -> bool {
        self.owner.as_ptr() == Rc::as_ptr(state)
    }

    fn live_host(&self, host: &NSView) -> bool {
        let Some(owner) = self.owner.upgrade() else {
            return false;
        };
        let gpui = {
            let Some(lock) = owner.try_lock() else {
                return false;
            };
            if lock.closed.load(Ordering::Acquire) {
                return false;
            }
            lock.native_view
        };
        is_in_container(unsafe { gpui.cast::<NSView>().as_ref() }, host)
    }

    fn removable(
        &self,
        container: &NSView,
    ) -> Option<(Retained<NSView>, Option<Retained<NSView>>)> {
        let host = self
            .host
            .load()
            .filter(|host| self.same_host(container, host))?;
        let page = self
            .page
            .load()
            .filter(|page| self.matches(container, page, &host));
        (page.is_some() || container.subviews().is_empty()).then_some((host, page))
    }

    fn tear_down(container: &NSView, host: &NSView, page: Option<Retained<NSView>>) {
        with_disabled_actions(|| {
            if let Some(page) = page
                && is_in_container(&page, container)
            {
                page.removeFromSuperview();
            }
            if container.subviews().is_empty() && is_in_container(container, host) {
                container.removeFromSuperview();
            }
        });
    }

    fn cancel(self: &Rc<Self>, container: &NSView) -> bool {
        if layout_writes::in_layout_or_display_callback() {
            if !self.retire(container) {
                return false;
            }
            let ticket = self.clone();
            self.foreground_executor
                .spawn(async move {
                    layout_writes::after_callbacks().await;
                    if let Some(container) = ticket.container.load()
                        && let Some((host, page)) = ticket.removable(&container)
                    {
                        Self::tear_down(&container, &host, page);
                    }
                })
                .detach();
            return true;
        }
        let Some((host, page)) = self.removable(container) else {
            return false;
        };
        if !self.retire(container) {
            return false;
        }
        Self::tear_down(container, &host, page);
        true
    }
}

pub(in crate::window) fn cancel_pending(state: &Rc<Mutex<MacWindowState>>) {
    let tickets = PENDING.with_borrow(|tickets| {
        tickets
            .iter()
            .filter(|ticket| ticket.owned_by(state))
            .cloned()
            .collect::<Vec<_>>()
    });
    for ticket in tickets {
        if let Some(container) = ticket.container.load() {
            ticket.cancel(&container);
        }
    }
}

fn valid_call(class: &AnyClass) -> bool {
    crate::main_thread_marker().is_some() && ptr::eq(class, container_class())
}

extern "C" fn create(
    class: &AnyClass,
    _: Sel,
    page: Option<&NSView>,
    host: Option<&NSView>,
    frame: NSRect,
    token: Option<&AnyObject>,
) -> *mut NSView {
    let (Some(page), Some(host), Some(token)) = (page, host, token) else {
        return ptr::null_mut();
    };
    if !valid_call(class)
        || layout_writes::in_layout_or_display_callback()
        || ![
            frame.origin.x,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
        ]
        .into_iter()
        .all(f64::is_finite)
        || frame.size.width <= 0.
        || frame.size.height <= 0.
        || !ptr::eq(token.class(), class!(NSObject))
        || unsafe { page.superview() }.is_some()
        || page.window().is_some()
        || is_full_screen_placeholder(page)
    {
        return ptr::null_mut();
    }
    let Some(window) = host.window() else {
        return ptr::null_mut();
    };
    let Some(owner) = host
        .subviews()
        .iter()
        .find(|view| view.isKindOfClass(class!(GPUIView)))
        .and_then(|view| unsafe { window_state_if_set(&view) })
    else {
        return ptr::null_mut();
    };
    let foreground_executor = {
        let Some(lock) = owner.try_lock() else {
            return ptr::null_mut();
        };
        if lock.closed.load(Ordering::Acquire)
            || lock
                .native_views
                .views
                .iter()
                .any(|view| ptr::eq(&*view.view, page))
        {
            return ptr::null_mut();
        }
        lock.foreground_executor.clone()
    };
    with_disabled_actions(|| {
        let container = new_container();
        container.setFrame(frame);
        container.setAlphaValue(0.);
        set_accessibility_hidden(&container, true);
        let ticket = Rc::new(Ticket {
            owner: Rc::downgrade(&owner),
            foreground_executor,
            container: WeakObject::new(&container),
            page: WeakObject::new(page),
            host: WeakObject::new(host),
            window: WeakObject::new(&window),
            token: WeakObject::new(token),
        });
        associate(&container, ptr::from_ref(token).cast_mut());
        PENDING.with_borrow_mut(|tickets| {
            tickets.retain(|ticket| ticket.container.load().is_some());
            tickets.push(ticket.clone());
        });
        layout_writes::record_in_window(Writer::PageView, &window);
        unsafe {
            let _: () = msg_send![host, addSubview: &*container, positioned: NSWindowOrderingMode::Below, relativeTo: ptr::null_mut::<NSView>()];
        }
        page.setFrame(container.bounds());
        if !ticket.same_host(&container, host) || unsafe { page.superview() }.is_some() {
            ticket.cancel(&container);
            return ptr::null_mut();
        }
        container.addSubview(page);
        fit_render_widget_layers(page);
        if !ticket.matches(&container, page, host) {
            ticket.cancel(&container);
            return ptr::null_mut();
        }
        Retained::autorelease_return(container)
    })
}

extern "C" fn is_pending(class: &AnyClass, _: Sel, container: Option<&NSView>) -> Bool {
    Bool::new(valid_call(class) && container.and_then(pending).is_some())
}

extern "C" fn claim(
    class: &AnyClass,
    _: Sel,
    container: Option<&NSView>,
    page: Option<&NSView>,
    host: Option<&NSView>,
) -> Bool {
    let (Some(container), Some(page), Some(host)) = (container, page, host) else {
        return Bool::NO;
    };
    Bool::new(
        valid_call(class)
            && pending(container).is_some_and(|ticket| {
                ticket.live_host(host)
                    && ticket.matches(container, page, host)
                    && ticket.retire(container)
            }),
    )
}

extern "C" fn cancel(
    class: &AnyClass,
    _: Sel,
    container: Option<&NSView>,
    token: Option<&AnyObject>,
) -> Bool {
    let (Some(container), Some(token)) = (container, token) else {
        return Bool::NO;
    };
    Bool::new(
        valid_call(class)
            && pending(container).is_some_and(|ticket| {
                ticket
                    .token
                    .load()
                    .is_some_and(|stored| ptr::eq(&*stored, token))
                    && ticket.cancel(container)
            }),
    )
}

pub(super) fn register(decl: &mut ClassBuilder) {
    unsafe {
        decl.add_class_method(
            sel!(gpui_v1_pendingContainerForPage:host:frame:token:),
            create as extern "C" fn(_, Sel, _, _, NSRect, _) -> *mut NSView,
        );
        decl.add_class_method(
            sel!(gpui_v1_isPending:),
            is_pending as extern "C" fn(_, Sel, _) -> Bool,
        );
        decl.add_class_method(
            sel!(gpui_v1_claim:page:host:),
            claim as extern "C" fn(_, Sel, _, _, _) -> Bool,
        );
        decl.add_class_method(
            sel!(gpui_v1_cancelIfPending:token:),
            cancel as extern "C" fn(_, Sel, _, _) -> Bool,
        );
    }
}

pub(in crate::window) fn try_adopt(
    state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    raw: NonNull<c_void>,
) -> anyhow::Result<Option<Box<dyn Any>>> {
    let page = PENDING.with_borrow(|tickets| {
        tickets.iter().rev().find_map(|ticket| {
            let page = ticket.page.load()?;
            let container = ticket.container.load()?;
            (Retained::as_ptr(&page).cast::<c_void>() == raw.as_ptr()
                && unsafe { page.superview() }.is_some_and(|parent| ptr::eq(&*parent, &*container)))
            .then_some((ticket.clone(), page))
        })
    });
    let Some((ticket, page)) = page else {
        return Ok(None);
    };
    anyhow::ensure!(
        ticket.owned_by(state),
        "staged page belongs to another window"
    );
    let gpui = {
        let lock = state.lock();
        anyhow::ensure!(
            !lock.closed.load(Ordering::Acquire)
                && !lock
                    .native_views
                    .views
                    .iter()
                    .any(|view| { view.id == id || ptr::eq(&*view.view, &*page) }),
            "native view is already attached or the window has closed"
        );
        lock.native_view
    };
    let host = unsafe { gpui.cast::<NSView>().as_ref().superview() };
    let container = unsafe { page.superview() };
    let (Some(host), Some(container)) = (host, container) else {
        anyhow::bail!("staged native view left its host");
    };
    anyhow::ensure!(
        ticket
            .container
            .load()
            .is_some_and(|expected| ptr::eq(&*expected, &*container)),
        "staged page changed containers"
    );
    let claimed: Bool = unsafe {
        msg_send![container_class(), gpui_v1_claim: &*container, page: &*page, host: &*host]
    };
    anyhow::ensure!(
        claimed.as_bool(),
        "staged native view is owned by another host"
    );
    Ok(Some(register_attachment(state, id, page, container, true)))
}
