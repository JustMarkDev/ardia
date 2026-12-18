use std::path::PathBuf;
use std::sync::Mutex;

use ardia_state::platform_copy::PLATFORM;

mod files;
mod page;
#[cfg_attr(target_os = "macos", path = "recovery_kit/macos.rs")]
mod platform;

pub use files::TempKit;
use files::{still_running, write_private_atomic};
pub use page::{intro_on, moving_text_on, moving_title_on, png_size};
pub use platform::{created_date, pdf, preview_png, qr_png};

pub const PDF_NAME: &str = "Ardia Recovery Kit.pdf";
pub const TEXT_NAME: &str = "Ardia Recovery Kit.txt";
pub const TEMPORARY_FOLDER: &str = "Ardia Recovery Kit";
pub const HIDDEN_WORD: &str = "••••••";
pub const QR_SCALE: f64 = 8.0;

pub const INTRO: &str = "If you don’t have access to the Mac on which you first turned on sync, you can still get your synced data on another Mac:";
pub const STEPS: [&str; 3] = [
    "Open Ardia › Settings › General › Sync, and choose the same sync folder.",
    "Click Enter Recovery Phrase.",
    "Paste the 24 words below.",
];
pub const WARNING: &str = "Keep this kit somewhere safe, like a password manager or a printed copy. Anyone with these words and your sync folder can read your synced data. Ardia can’t recover the words for you: there’s no server and no other copy.";
pub const MOVING_TITLE: &str = "Moving to a new Mac?";
pub const MOVING_TEXT: &str = "Scan this code with your iPhone’s camera to copy the words, then paste them on the new Mac with Universal Clipboard.";

pub fn hidden_words() -> Vec<String> {
    vec![HIDDEN_WORD.to_owned(); 24]
}

pub fn text(words: &[String], date: &str, device: &str) -> String {
    let mut lines: Vec<String> = vec![
        "Ardia Recovery Kit".into(),
        format!("Created {date} on {device}"),
        String::new(),
        intro_on(PLATFORM).into(),
        String::new(),
    ];
    lines.extend(
        STEPS
            .iter()
            .enumerate()
            .map(|(i, step)| format!("{}. {step}", i + 1)),
    );
    lines.extend(["".into(), "Recovery phrase:".into(), "".into()]);
    lines.extend(
        words
            .iter()
            .enumerate()
            .map(|(i, word)| format!("{:>2}. {word}", i + 1)),
    );
    lines.extend(["".into(), WARNING.into(), "".into()]);
    lines.join("\n")
}

fn temporary_root() -> PathBuf {
    std::env::temp_dir().join(TEMPORARY_FOLDER)
}

pub fn temporary_folder() -> PathBuf {
    temporary_root().join(std::process::id().to_string())
}

static KIT_WRITTEN: Mutex<bool> = Mutex::new(false);

pub fn remove_temporary_kits() -> u64 {
    let written = KIT_WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    remove_kits_in(&temporary_root(), std::process::id(), *written)
}

fn remove_kits_in(root: &std::path::Path, mine: u32, written: bool) -> u64 {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut kept_for_others = 0;
    for entry in entries.flatten() {
        let Some(owner) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if owner == mine {
            if !written {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        } else if still_running(owner) {
            kept_for_others += 1;
        } else {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    kept_for_others
}

pub fn remove_temporary_kits_in_background() {
    let consent = ardia_telemetry::counts::consent_in_scope();
    let spawned = std::thread::Builder::new()
        .name("ardia-recovery-kit-cleanup".into())
        .spawn(move || {
            let kept = remove_temporary_kits();
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "sync_recovery_kits_kept_for_other_instances",
                kept,
            );
        });
    if let Err(problem) = spawned {
        log::warn!("old recovery kits stay until the next launch: {problem}");
    }
}

pub fn write_temporary_kit(pdf: &[u8]) -> std::io::Result<PathBuf> {
    let mut written = KIT_WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    *written = true;
    let dir = temporary_folder();
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let path = dir.join(PDF_NAME);
    write_private_atomic(&dir, &path, "", pdf)?;
    Ok(path)
}

pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    write_private_atomic(&dir, path, ".tmp", bytes)
}

#[cfg(test)]
mod tests {
    use ardia_state::platform_copy::Platform;

    use super::*;

    #[test]
    fn the_text_kit_matches_the_swift_sheet() {
        let words: Vec<String> = (1..=24).map(|i| format!("w{i}")).collect();
        let kit = text(&words, "November 26, 2026", "Studio");
        let lines: Vec<&str> = kit.split('\n').collect();
        assert_eq!(lines[0], "Ardia Recovery Kit");
        assert_eq!(lines[1], "Created November 26, 2026 on Studio");
        assert_eq!(lines[3], intro_on(PLATFORM));
        assert_eq!(
            lines[5],
            "1. Open Ardia › Settings › General › Sync, and choose the same sync folder."
        );
        assert_eq!(lines[9], "Recovery phrase:");
        assert_eq!(lines[11], " 1. w1");
        assert_eq!(lines[34], "24. w24");
        assert_eq!(lines[36], WARNING);
        assert_eq!(*lines.last().unwrap(), "");
    }

    #[test]
    fn the_kit_only_mentions_the_mac_on_a_mac() {
        assert_eq!(
            (
                intro_on(Platform::Mac),
                moving_title_on(Platform::Mac),
                moving_text_on(Platform::Mac)
            ),
            (INTRO, MOVING_TITLE, MOVING_TEXT)
        );
        for platform in [Platform::Windows, Platform::Linux] {
            for copy in [
                intro_on(platform),
                moving_title_on(platform),
                moving_text_on(platform),
            ] {
                assert!(
                    ardia_state::platform_copy::mac_only_words_in(copy).is_empty()
                        && !copy.contains("Mac"),
                    "{platform:?}: {copy}"
                );
            }
        }
    }

    #[test]
    fn failed_atomic_write_cleans_up_staging_file_and_detects_current_process() {
        let dir = tempfile::tempdir().unwrap();
        let target_dir = dir.path().join("existing-directory");
        std::fs::create_dir(&target_dir).unwrap();
        assert!(write_atomic(&target_dir, b"secret words").is_err());
        let remaining: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| Some(e.ok()?.file_name()))
            .collect();
        assert_eq!(
            remaining,
            vec![std::ffi::OsString::from("existing-directory")]
        );
        assert!(still_running(std::process::id()) && !still_running(0));
    }

    #[test]
    fn the_pdf_qr_and_preview_render() {
        let words: Vec<String> = ["abandon"; 24].iter().map(|w| (*w).to_owned()).collect();
        let pdf = pdf(&words, "November 26, 2026", "Studio");
        assert!(pdf.starts_with(b"%PDF"));
        let png = qr_png(&words, QR_SCALE).expect("qr");
        let (w, h) = png_size(&png).expect("png");
        assert_eq!(w, h);
        assert_eq!(w % 8, 0);
        let preview = preview_png(168.0, 2.0, "November 26, 2026", "Studio").expect("preview");
        assert_eq!(png_size(&preview), Some((336, 434)));
        assert!(!created_date(1_795_000_000_000).is_empty());
    }

    #[test]
    fn startup_cleanup_never_removes_a_kit_written_this_session() {
        let path = write_temporary_kit(b"%PDF-1.4 kit").expect("the kit is written");
        remove_temporary_kits();
        assert!(path.exists(), "a kit made this session stays");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[cfg(unix)]
    fn startup_cleanup_keeps_kits_another_running_copy_made_and_removes_a_closed_ones() {
        let mut running = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .expect("another copy runs");
        let mut closed = std::process::Command::new("/usr/bin/true")
            .spawn()
            .expect("another copy ran");
        let closed_pid = closed.id();
        closed.wait().expect("that copy quit");
        let root = tempfile::tempdir().unwrap();
        let kit_of = |pid: u32| {
            let dir = root.path().join(pid.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            let kit = dir.join(PDF_NAME);
            std::fs::write(&kit, b"%PDF-1.4 theirs").unwrap();
            kit
        };
        let theirs = kit_of(running.id());
        let left = kit_of(closed_pid);
        let mine = kit_of(std::process::id());
        assert_eq!(
            remove_kits_in(root.path(), std::process::id(), true),
            1,
            "one kit belongs to another copy that is still open"
        );
        assert!(theirs.exists(), "a kit a running copy of Ardia made stays");
        assert!(mine.exists(), "a kit made this session stays");
        assert!(
            !left.exists(),
            "a kit a closed copy of Ardia left behind goes"
        );
        remove_kits_in(root.path(), std::process::id(), false);
        assert!(
            !mine.exists(),
            "a kit from an earlier session of this copy goes"
        );
        let _ = running.kill();
        let _ = running.wait();
    }

    #[test]
    fn each_copy_of_ardia_writes_its_kit_in_its_own_folder() {
        let path = write_temporary_kit(b"%PDF-1.4 kit").expect("the kit is written");
        assert_eq!(path.parent(), Some(temporary_folder().as_path()));
        assert_eq!(
            temporary_folder().file_name().and_then(|n| n.to_str()),
            Some(std::process::id().to_string().as_str())
        );
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some(PDF_NAME));
        let _ = std::fs::remove_file(&path);
    }
}
