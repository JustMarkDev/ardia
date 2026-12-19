use ardia_engine::NativeViewHandle;

use super::{Evaluated, PageSpec, PathBuf, Pictured, Rgba, TabId};

#[cfg(any(test, feature = "test-hooks"))]
#[path = "paint.rs"]
mod paint;

pub(super) mod presentation {
    #[cfg(any(test, feature = "test-hooks"))]
    pub use super::paint::PaintMark;
    pub use super::{page_frame, show_unpainted};
}

pub fn open(spec: PageSpec) -> Option<NativeViewHandle> {
    let _ = spec;
    None
}

pub fn adopt_held(held: &str, spec: PageSpec) -> Option<NativeViewHandle> {
    let _ = (held, spec);
    None
}

pub fn hold_retiring(tab: &TabId) -> Option<NativeViewHandle> {
    let _ = tab;
    None
}

pub fn retiring_view(tab: &TabId) -> Option<NativeViewHandle> {
    let _ = tab;
    None
}

pub fn retiring_tabs() -> Vec<TabId> {
    Vec::new()
}

pub fn release_retiring(tab: &TabId) {
    let _ = tab;
}

pub fn show_unpainted(tab: &TabId) {
    let _ = tab;
}

pub fn page_frame(tab: &TabId) -> Option<ardia_engine::PageFrame> {
    let _ = tab;
    None
}

pub fn recolor_backdrop(tab: &TabId, color: Rgba) {
    let _ = (tab, color);
}

pub fn drop_held(held: &str) {
    let _ = held;
}

pub fn clear_browsing_data(
    profile: &str,
    history: bool,
    site_data: bool,
    cache: bool,
    since_ms: Option<f64>,
    done: Box<dyn FnOnce(bool) + Send>,
) {
    let _ = (profile, history, site_data, cache, since_ms);
    done(true);
}

pub fn view(tab: &TabId) -> Option<NativeViewHandle> {
    let _ = tab;
    None
}

pub fn shown_in_window(tab: &TabId) -> bool {
    let _ = tab;
    false
}

pub fn is_in_fullscreen(tab: &TabId) -> bool {
    let _ = tab;
    false
}

pub fn is_held_in_fullscreen(tab: &TabId) -> bool {
    let _ = tab;
    false
}

pub fn view_has_fullscreen_window(view: NativeViewHandle) -> bool {
    let _ = view;
    false
}

pub fn exit_fullscreen(tab: &TabId) -> bool {
    let _ = tab;
    false
}

pub fn when_fullscreen_exits(tab: &TabId, then: impl FnOnce() + Send + 'static) -> bool {
    let _ = (tab, then);
    false
}

pub fn focus_fullscreen_window(
    tab: &TabId,
    owner_window: Option<ardia_engine::NativeWindowHandle>,
    pip_key_window: Option<usize>,
) -> bool {
    let _ = (tab, owner_window, pip_key_window);
    false
}

pub fn has(tab: &TabId) -> bool {
    let _ = tab;
    false
}

pub fn document_count(tab: &TabId) -> i32 {
    let _ = tab;
    0
}

pub fn committed_document(tab: &TabId) -> Option<(i32, String)> {
    let _ = tab;
    None
}

pub fn close(tab: &TabId) {
    let _ = tab;
}

pub fn load(tab: &TabId, url: &str) {
    let _ = (tab, url);
}

pub fn go_back(tab: &TabId) {
    let _ = tab;
}

pub fn go_forward(tab: &TabId) {
    let _ = tab;
}

pub fn reload(tab: &TabId, ignore_cache: bool) {
    let _ = (tab, ignore_cache);
}

pub fn stop(tab: &TabId) {
    let _ = tab;
}

pub fn zoom_step(tab: &TabId, direction: i32) {
    let _ = (tab, direction);
}

pub fn set_zoom(tab: &TabId, zoom: f64) {
    let _ = (tab, zoom);
}

pub fn set_muted(tab: &TabId, muted: bool) {
    let _ = (tab, muted);
}

pub fn find(tab: &TabId, query: &str, forward: bool) {
    let _ = (tab, query, forward);
}

pub fn stop_finding(tab: &TabId) {
    let _ = tab;
}

pub fn evaluate(tab: &TabId, script: &str, done: Evaluated) {
    let _ = (tab, script);
    done(None);
}

pub fn picture(tab: &TabId, scale: f64, done: Pictured) {
    let _ = (tab, scale);
    done(None);
}

pub fn set_visible(tab: &TabId, visible: bool) {
    let _ = (tab, visible);
}

pub fn stop_capture(tab: &TabId, kind: &str) {
    let _ = (tab, kind);
}

pub fn focus(tab: &TabId) -> Option<bool> {
    let _ = tab;
    None
}

pub fn end_private_session(base_profile: &str) {
    let _ = base_profile;
}

pub fn count() -> usize {
    0
}

pub fn held_count() -> usize {
    0
}

pub fn held_in_store(held: &str, profile: &str, private: bool) -> bool {
    let _ = (held, profile, private);
    false
}

pub fn generation(tab: &TabId) -> Option<u64> {
    let _ = tab;
    None
}

pub fn popup_decisions_waiting() -> usize {
    0
}

pub fn holds(held: &str) -> bool {
    let _ = held;
    false
}

pub fn closed_before_adoption(held: &str) -> bool {
    let _ = held;
    false
}

pub fn live_tab_for(profile: &str, origin: Option<&str>) -> Option<(TabId, crate::WebKitSink)> {
    let _ = (profile, origin);
    None
}

pub fn open_blocked(_: &TabId, _: &str, _: bool) -> bool {
    false
}

pub fn resolve_external(_: &str, _: bool, _: bool) {}

pub fn forget_external_asks(_: &TabId) {}

pub fn set_history_dir(_: Option<PathBuf>) {}

pub fn flush_history() {}

pub fn capture_history() {}

pub fn copy_history(_: &TabId, _: &TabId, _: &str) {}

pub fn keep_copied_history(_: impl Fn(&TabId) -> bool) {}

pub fn close_main_pump() {}

pub fn history_save_scheduled(_: &TabId) -> bool {
    false
}

pub fn history_saved_by(_: std::time::Instant) -> ardia_state::settled::Settled {
    ardia_state::settled::Settled::DONE
}

pub fn profile_of(_: &TabId) -> Option<String> {
    None
}

pub(super) fn apply_fraud_warnings(_: bool) {}
pub(super) fn follow_default_zoom(_: f64) {}
