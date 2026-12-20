fn restricted_port_policy(
    delegate: &PageDelegate,
    web: &WKWebView,
    url: &str,
) -> Option<WKNavigationActionPolicy> {
    let error_page_loading =
        with_safety(delegate, |s| s.restricted_port_page.take()).as_deref() == Some(url);
    if error_page_loading {
        return Some(WKNavigationActionPolicy::Allow);
    }
    if !crate::restricted_port::is_restricted_port(url) {
        return None;
    }
    with_safety(delegate, |s| s.restricted_port_page = Some(url.to_owned()));
    show_error_page(
        delegate,
        web,
        crate::restricted_port::WEBKIT_ERROR_DOMAIN,
        crate::restricted_port::RESTRICTED_PORT,
        url,
    );
    delegate.queue_navigation();
    Some(WKNavigationActionPolicy::Cancel)
}
