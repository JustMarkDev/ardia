#[test]
fn native_classes_match_their_protocols() {
    use objc2::ClassType as _;
    crate::platform::native_audit::assert_conforms(
        super::PageDelegate::class(),
        &[c"WKNavigationDelegate", c"WKUIDelegate", c"_WKFindDelegate"],
    );
    crate::platform::native_audit::assert_conforms(
        super::Bridge::class(),
        &[c"WKScriptMessageHandler"],
    );
    crate::platform::native_audit::assert_signatures(
        super::PageDelegate::class(),
        &[
            ("_webView:didCountMatches:forString:", "v@:@Q@"),
            (
                "_webView:didFindMatches:forString:withMatchIndex:",
                "v@:@Q@q",
            ),
            ("_webView:didFailToFindString:", "v@:@@"),
            (
                "observeValueForKeyPath:ofObject:change:context:",
                "v@:@@@^v",
            ),
            (
                "_webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:completionHandler:",
                "v@:@@@@@?",
            ),
            (
                "webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:",
                "v@:@@@@?",
            ),
            ("_webViewFullscreenMayReturnToInline:", "v@:@"),
        ],
    );
    crate::platform::native_audit::assert_signatures(
        super::ArdiaWKWebView::class(),
        &[
            ("hitTest:", "@@:{CGPoint=dd}"),
            ("viewDidHide", "v@:"),
            ("viewDidUnhide", "v@:"),
            ("viewDidMoveToWindow", "v@:"),
        ],
    );
}

fn drawn_pixels(width: isize, height: isize) -> objc2::rc::Retained<objc2_core_graphics::CGImage> {
    use objc2::AllocAnyThread as _;
    let bitmap = unsafe {
        objc2_app_kit::NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            objc2_app_kit::NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            width,
            height,
            8,
            4,
            true,
            false,
            objc2_app_kit::NSDeviceRGBColorSpace,
            0,
            0,
        )
    }
    .expect("a bitmap was made");
    bitmap.CGImage().expect("the bitmap has pixels")
}

#[test]
fn a_tab_snapshot_encodes_to_jpeg_on_a_worker_thread() {
    let pixels = drawn_pixels(4, 3);
    let caller = std::thread::current().id();
    let (encoded_on, jpeg) = std::thread::spawn(move || {
        (
            std::thread::current().id(),
            super::commands::jpeg_of_for_test(pixels),
        )
    })
    .join()
    .expect("the worker finished");
    assert_ne!(encoded_on, caller);
    let jpeg = jpeg.expect("the snapshot encoded");
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
}

#[test]
fn an_empty_snapshot_hands_no_pixels_to_the_worker() {
    let empty = objc2_app_kit::NSImage::new();
    assert!(super::commands::snapshot_pixels_for_test(&empty).is_none());
}

#[test]
fn a_drawn_snapshot_hands_its_pixels_to_the_worker() {
    let pixels = drawn_pixels(2, 2);
    let image = objc2_app_kit::NSImage::initWithCGImage_size(
        <objc2_app_kit::NSImage as objc2::AllocAnyThread>::alloc(),
        &pixels,
        objc2_foundation::NSSize::new(2.0, 2.0),
    );
    let handed =
        super::commands::snapshot_pixels_for_test(&image).expect("pixels were handed over");
    assert_eq!(objc2_core_graphics::CGImage::width(Some(&handed)), 2);
}
