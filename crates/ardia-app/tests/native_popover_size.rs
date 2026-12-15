#[cfg(target_os = "macos")]
mod mac {
    use ardia_app::native_popover::downloads_panel_size;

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
    }
}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
