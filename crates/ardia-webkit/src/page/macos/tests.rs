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
