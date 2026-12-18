use ardia_engine::{EngineTabId, EngineWindowId};

pub(super) fn host_page(
    engine: &std::sync::Arc<dyn ardia_engine::BrowserEngine>,
    window: EngineWindowId,
    tab: EngineTabId,
) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSRect;
    let (Ok(page), Ok(host)) = (
        engine.native_view_handle(tab),
        engine.window_host_view(window),
    ) else {
        return;
    };
    let page = page.handle().as_ptr().cast::<AnyObject>();
    let host = host.handle().as_ptr().cast::<AnyObject>();
    if page.is_null() || host.is_null() {
        return;
    }
    unsafe {
        let _: () = msg_send![page, removeFromSuperview];
        let bounds: NSRect = msg_send![host, bounds];
        let _: () = msg_send![page, setFrame: bounds];
        let _: () = msg_send![page, setAutoresizingMask: 18usize];
        let _: () = msg_send![page, setHidden: false];
        let _: () = msg_send![host, addSubview: page];
    }
}
