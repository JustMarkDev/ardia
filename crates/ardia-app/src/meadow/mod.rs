use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
pub mod mac;
#[cfg(target_os = "macos")]
pub use mac::{Shown, shown};

pub const PAGE: &str = include_str!("../../assets/meadow/index.html");
pub const HANDLER: &str = "meadow";
pub const COVER_LEVEL: isize = 25;

static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn page_path(data_dir: &Path) -> PathBuf {
    data_dir.join("Meadow").join("index.html")
}

pub fn write_page(data_dir: &Path) -> Option<PathBuf> {
    let path = page_path(data_dir);
    let current = std::fs::read_to_string(&path).ok();
    if current.as_deref() != Some(PAGE) {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, PAGE).ok()?;
    }
    Some(path)
}

pub fn fragment(night: bool, creeper: bool) -> &'static str {
    match (night, creeper) {
        (true, true) => "#night-creeper",
        (true, false) => "#night",
        _ => "#day",
    }
}

pub fn said(state: &str) {
    EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(state.to_owned());
}

pub fn drain() -> Vec<String> {
    std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::{PAGE, drain, fragment, said, write_page};

    #[test]
    fn the_page_is_written_once_and_fragments_pick_the_scene() {
        let dir = tempfile::tempdir().expect("dir");
        let path = write_page(dir.path()).expect("written");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), PAGE);
        assert_eq!(fragment(true, true), "#night-creeper");
        assert_eq!(fragment(false, true), "#day");
        said("ready");
        said("boom");
        assert_eq!(drain(), vec!["ready".to_owned(), "boom".to_owned()]);
        assert!(drain().is_empty());
    }

    #[test]
    fn the_sun_keeps_moving_through_the_day_after_the_sunrise_or_a_drag() {
        assert!(PAGE.contains(r#"?"rest":"cycle""#));
        assert!(PAGE.contains(r#"mode==="cycle""#));
    }
}
