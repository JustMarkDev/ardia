use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

pub fn bundle_id(browser: &str) -> Option<&'static str> {
    if browser == "safari-export" {
        return Some("com.apple.Safari");
    }
    let definition = crate::import::definition(browser)?;
    definition
        .bundle_ids
        .iter()
        .copied()
        .find(|bundle| app_path_for_bundle(bundle).is_some())
        .or_else(|| definition.bundle_ids.first().copied())
}

static PATHS: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
type PidIcons = HashMap<(i32, u32), Option<Arc<gpui::Image>>>;

static PIDS: Mutex<Option<PidIcons>> = Mutex::new(None);

pub fn browser_app_path(browser: &str) -> Option<String> {
    app_path_for_bundle(bundle_id(browser)?)
}

pub fn app_path_for_bundle(bundle: &str) -> Option<String> {
    let mut guard = PATHS.lock();
    let cache = guard.get_or_insert_with(HashMap::new);
    if let Some(known) = cache.get(bundle) {
        return known.clone();
    }
    let found = platform::app_path(bundle);
    cache.insert(bundle.to_owned(), found.clone());
    found
}

pub fn running_app_icon(pid: i32, points: f32) -> Option<Arc<gpui::Image>> {
    let key = (pid, points.round() as u32);
    let mut guard = PIDS.lock();
    let cache = guard.get_or_insert_with(HashMap::new);
    if let Some(known) = cache.get(&key) {
        return known.clone();
    }
    let found = platform::running_icon(pid, f64::from(points))
        .map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(key, found.clone());
    found
}

#[cfg(test)]
mod tests {
    use super::bundle_id;

    #[test]
    fn browsers_map_to_their_bundles() {
        assert_eq!(bundle_id("chrome"), Some("com.google.Chrome"));
        assert_eq!(bundle_id("safari-export"), Some("com.apple.Safari"));
        assert_eq!(bundle_id("firefox"), Some("org.mozilla.firefox"));
        assert_eq!(bundle_id("helium"), Some("net.imput.helium"));
        assert_eq!(bundle_id("aside"), Some("at.studio.AsideBrowser"));
        assert_eq!(bundle_id("netscape"), None);
    }
}
