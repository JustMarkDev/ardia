use std::os::unix::fs::PermissionsExt;

use super::archive::{Sink, parts};
use super::extract::{Extract, archive_payload_as};
use super::tests::{Entry, file, gz, tar};
use super::tree::tree_pinned_as;
use super::*;

fn executable_archive(tool: &[u8]) -> Vec<u8> {
    gz(&tar(&[
        Entry {
            path: "kit/",
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        Entry {
            path: "kit/bin/",
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        file("kit/plugin.json", br#"{"name":"kit"}"#),
        Entry {
            path: "kit/bin/cli",
            body: tool,
            mode: 0o755,
            kind: b'0',
        },
    ]))
}

fn saved(dir: &Path, bytes: &[u8]) -> File {
    let path = dir.join("kit.tar.gz");
    std::fs::write(&path, bytes).unwrap();
    File::open(path).unwrap()
}

fn as_windows_reports(root: &Path) {
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            as_windows_reports(&path);
        } else {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
    }
}

#[test]
fn the_windows_digest_ignores_execute_bits_but_still_pins_every_byte() {
    let scratch = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let bytes = executable_archive(b"#!/bin/sh\necho hi\n");
    let stage = scratch.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    unpack(
        &mut saved(scratch.path(), &bytes),
        "kit",
        &stage,
        scratch.path(),
        &limits,
    )
    .unwrap();
    as_windows_reports(&stage);
    let archived = |keeps| {
        archive_payload_as(
            &mut saved(scratch.path(), &bytes),
            "kit",
            scratch.path(),
            &limits,
            keeps,
        )
        .unwrap()
    };
    let on_disk = |keeps| tree_pinned_as(&stage, keeps).unwrap();
    assert_eq!(archived(false).payload(), on_disk(false).payload());
    assert!(!archived(false).file("bin/cli").unwrap().executable);
    assert_ne!(
        archived(true).payload(),
        on_disk(true).payload(),
        "unix still pins the execute bit"
    );
    std::fs::write(stage.join("bin/cli"), b"#!/bin/sh\necho hI\n").unwrap();
    assert_ne!(archived(false).payload(), on_disk(false).payload());
}

#[test]
fn paths_that_mean_something_else_on_windows_are_refused_before_extraction() {
    for path in [
        "kit/..\\escape",
        "kit/C:\\evil",
        "kit/C:evil",
        "kit/a\\b",
        "kit/foo:bar",
        "kit/bin/x:stream",
        "kit/CON",
        "kit/aux.js",
        "kit/com1.txt",
        "kit/trailing.",
        "kit/trailing ",
        "kit/nul\0byte",
        "kit/../up",
        "kit/./here",
        "/kit/rooted",
    ] {
        assert_eq!(parts(path, "kit", 8), None, "{path:?}");
    }
    assert_eq!(
        parts("kit/bin/console.js", "kit", 8),
        Some(vec!["bin".to_owned(), "console.js".to_owned()])
    );
}

#[test]
fn an_archive_with_a_backslash_path_never_writes_outside_its_stage() {
    let scratch = tempfile::tempdir().unwrap();
    let stage = scratch.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    for hostile in ["kit/..\\escape", "kit/C:evil", "kit/a\\b"] {
        let bytes = gz(&tar(&[
            Entry {
                path: "kit/",
                body: b"",
                mode: 0o755,
                kind: b'5',
            },
            file("kit/plugin.json", br#"{"name":"kit"}"#),
            file(hostile, b"boom"),
        ]));
        let refused = unpack(
            &mut saved(scratch.path(), &bytes),
            "kit",
            &stage,
            scratch.path(),
            &Limits::default(),
        )
        .unwrap_err();
        assert!(refused.contains("isn't inside"), "{hostile}: {refused}");
        let written: Vec<String> = std::fs::read_dir(&stage)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| name != "plugin.json")
            .collect();
        assert!(written.is_empty(), "{hostile}: {written:?}");
        let _ = std::fs::remove_file(stage.join("plugin.json"));
    }
}

#[test]
fn extraction_refuses_a_path_whose_parent_resolves_outside_the_stage() {
    let scratch = tempfile::tempdir().unwrap();
    let stage = scratch.path().join("stage");
    let outside = scratch.path().join("outside");
    std::fs::create_dir(&stage).unwrap();
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, stage.join("bin")).unwrap();
    let mut sink = Extract::new(&stage);
    let refused = sink.file("bin/tool").unwrap_err();
    assert!(refused.contains("outside"), "{refused}");
    assert!(sink.file("a\\b").is_err());
    assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
    assert!(sink.file("tool").is_ok());
}
