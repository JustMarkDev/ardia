use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("ardia-code-range-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).expect("scratch directory");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn manifest() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn compile(args: &[&std::ffi::OsStr]) {
    let built = Command::new("c++")
        .args(["-std=c++20", "-fobjc-arc", "-Wall", "-Wextra", "-Werror"])
        .args(args)
        .output()
        .expect("c++ runs");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
}

fn report() -> Value {
    let scratch = Scratch::new();
    let probe = scratch.0.join("libardiaprobe.dylib");
    let executable = scratch.0.join("code-range");
    let rpath = format!("-Wl,-rpath,{}", scratch.0.display());
    let tests = manifest().join("tests");
    compile(&[
        "-dynamiclib".as_ref(),
        "-install_name".as_ref(),
        "@rpath/libardiaprobe.dylib".as_ref(),
        tests.join("code_range_probe.mm").as_os_str(),
        "-framework".as_ref(),
        "Foundation".as_ref(),
        "-o".as_ref(),
        probe.as_os_str(),
    ]);
    compile(&[
        "-I".as_ref(),
        manifest().join("src/macos").as_os_str(),
        tests.join("code_range.mm").as_os_str(),
        probe.as_os_str(),
        rpath.as_ref(),
        "-framework".as_ref(),
        "AppKit".as_ref(),
        "-o".as_ref(),
        executable.as_os_str(),
    ]);
    let ran = Command::new(&executable).output().expect("harness runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    serde_json::from_slice(&ran.stdout).expect("harness prints JSON")
}

#[test]
fn text_range_of_a_loaded_image_finds_its_frames_without_symbolicating() {
    let report = report();
    let truth = |key: &str| {
        report[key]
            .as_bool()
            .unwrap_or_else(|| panic!("{key}: {report}"))
    };
    assert_eq!(report["probeImage"], "libardiaprobe.dylib", "{report}");
    for key in [
        "probeSlid",
        "probeMatchesDyld",
        "probeStartsAtHeader",
        "hostMatchesDyld",
        "collectionsMatchesDyld",
        "appKitMatchesDyld",
        "probeCodeInside",
        "hostCodeOutside",
        "throughProbe",
        "symbolsThroughProbe",
        "throughCollections",
        "symbolsThroughCollections",
        "emptyRangeSeesNothing",
        "nullHoldsNothing",
        "heapHoldsNothing",
    ] {
        assert!(truth(key), "{key} should hold: {report}");
    }
    for key in ["direct", "symbolsDirect"] {
        assert!(!truth(key), "{key} should not hold: {report}");
    }
}

fn function_body<'a>(source: &'a str, signature: &str) -> &'a str {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("{signature} is in bridge.mm"));
    let rest = &source[start..];
    let end = rest.find("\n}\n").expect("function ends");
    &rest[..end]
}

fn native_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("bridge sources") {
        let path = entry.expect("bridge source").path();
        if path.is_dir() {
            native_sources(&path, out);
        } else if path
            .extension()
            .is_some_and(|ext| ["h", "m", "mm", "cc"].iter().any(|native| ext == *native))
        {
            out.push(path);
        }
    }
}

#[test]
fn armed_panels_never_symbolicate_the_main_thread_stack() {
    let macos = manifest().join("src/macos");
    let mut sources = Vec::new();
    native_sources(&macos, &mut sources);
    assert!(sources.contains(&macos.join("bridge.mm")), "{sources:?}");
    for path in &sources {
        let text = std::fs::read_to_string(path).expect("bridge source is UTF-8");
        for symbolicates in ["callStackSymbols", "backtrace_symbols"] {
            assert!(
                !text.contains(symbolicates),
                "{} calls {symbolicates}, which symbolicates the whole stack on the main thread",
                path.display()
            );
        }
    }

    let bridge = std::fs::read_to_string(macos.join("bridge.mm")).expect("bridge.mm");
    let from_chromium = function_body(&bridge, "bool FromChromium() {");
    assert!(from_chromium.contains("NSThread.callStackReturnAddresses"));
    assert!(from_chromium.contains("ardia_code_range::TextOfImageHolding"));
    assert!(
        from_chromium.contains("if (!chromium.end)"),
        "an unresolved range must be looked up again, never cached empty"
    );
    let answered = function_body(
        &bridge,
        "bool Answered(NSSavePanel *panel, NSWindow *parent, NSModalResponse *response) {",
    );
    let open_panel = answered
        .find("NSOpenPanel.class")
        .expect("open panels are skipped");
    let parent = answered.find("ParentIdent(").expect("parent lookup");
    let stack = answered.find("FromChromium()").expect("stack check");
    assert!(
        open_panel < parent && open_panel < stack,
        "open panels must return before any window lookup or stack walk"
    );
}
