#[cfg(target_os = "macos")]
mod mac {
    use ardia_app::native_popover::{downloads_open_work, downloads_panel_size};

    fn downloading(id: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": format!("{id}.tar.gz"),
            "status": "4.8 MB, 805 KB/s",
            "path": "",
            "progress": 0.02,
            "paused": false,
            "blocked": false,
            "done": false,
            "exists": false,
            "downloading": true,
        })
    }

    fn finished(id: &str, path: &std::path::Path) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": format!("{id}.pdf"),
            "status": "4.8 MB",
            "path": path.to_string_lossy(),
            "progress": null,
            "paused": false,
            "blocked": false,
            "done": true,
            "exists": true,
            "downloading": false,
        })
    }

    fn opening_builds_one_screen_of_rows_and_reads_no_file_icon() {
        let dir = std::env::temp_dir().join(format!("ardia-popover-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let rows: Vec<serde_json::Value> = (0..180)
            .map(|index| {
                let path = dir.join(format!("file-{index}.pdf"));
                std::fs::write(&path, b"%PDF-1.4").expect("scratch file");
                finished(&format!("done-{index}"), &path)
            })
            .collect();
        let before = downloads_open_work().expect("native popovers");
        let started = std::time::Instant::now();
        let (_, height) = downloads_panel_size(&panel(rows)).expect("a long history");
        let built = started.elapsed();
        let work = downloads_open_work().expect("native popovers");
        let _ = std::fs::remove_dir_all(&dir);
        let read = work.file_icons_read_on_main - before.file_icons_read_on_main;
        assert_eq!(
            read, 0,
            "opening the Downloads popover read {read} file icons on the main thread"
        );
        assert!(
            work.rows_built <= 12,
            "opening the Downloads popover laid out {} of 180 rows before showing",
            work.rows_built
        );
        assert!(
            height < 600.0,
            "a long history scrolls inside the popover: {height}"
        );
        eprintln!(
            "native_popover_size: 180 finished downloads open with {} rows built in {built:?}",
            work.rows_built
        );
    }

    fn panel(items: Vec<serde_json::Value>) -> String {
        serde_json::json!({
            "kind": "downloads",
            "dark": true,
            "glass": false,
            "anchor": [0.0, 0.0, 28.0, 28.0],
            "edge": "below",
            "body": {
                "items": items,
                "clearable": false,
                "clear": "downloads-clear",
                "all": "downloads-all",
            },
        })
        .to_string()
    }

    pub fn main() {
        let Some(empty) = downloads_panel_size(&panel(Vec::new())) else {
            eprintln!("native_popover_size: built without the native popovers, nothing to measure");
            return;
        };
        let one = downloads_panel_size(&panel(vec![downloading("first")])).expect("one row");
        let two = downloads_panel_size(&panel(vec![downloading("first"), downloading("second")]))
            .expect("two rows");
        for (label, (width, _)) in [("empty", empty), ("one", one), ("two", two)] {
            assert_eq!(width, 300.0, "{label} panel keeps the popover width");
        }
        assert!(
            empty.1 > 0.0,
            "the empty panel carries its own height, not a stale or zero one: {empty:?}"
        );
        assert!(
            one.1 > empty.1,
            "a download that starts while the panel is open grows it: {empty:?} -> {one:?}"
        );
        let row = two.1 - one.1;
        assert!(
            row > 40.0 && one.1 - empty.1 < row,
            "each new row adds one row's height: empty {empty:?}, one {one:?}, two {two:?}"
        );
        eprintln!(
            "native_popover_size: the Downloads popover is {empty:?} empty, {one:?} with one download, {two:?} with two"
        );
        opening_builds_one_screen_of_rows_and_reads_no_file_icon();
    }
}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
