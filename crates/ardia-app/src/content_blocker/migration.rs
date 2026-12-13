use std::path::Path;

use super::scripts;

const LEGACY_EXTENSION_ID: &str = "fajbdaomknpkicfjcpipdmcpoamdmilh";

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

fn copy_storage_files(source: &Path, destination: &Path) -> std::io::Result<()> {
    let entries = std::fs::read_dir(source)?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if name == "LOCK" {
            continue;
        }
        let from = entry.path();
        let meta = std::fs::symlink_metadata(&from)?;
        if !meta.file_type().is_file() {
            continue;
        }
        std::fs::copy(&from, destination.join(name))?;
    }
    Ok(())
}

pub fn migrate_legacy_storage(chromium_data_dir: &Path) {
    let Ok(profiles) = std::fs::read_dir(chromium_data_dir) else {
        return;
    };
    for entry in profiles.flatten() {
        let profile_dir = entry.path();
        if !is_real_dir(&profile_dir) {
            continue;
        }
        let settings_root = profile_dir.join("Local Extension Settings");
        if !is_real_dir(&settings_root) {
            continue;
        }
        let legacy = settings_root.join(LEGACY_EXTENSION_ID);
        let current = settings_root.join(scripts::EXTENSION_ID);
        if !is_real_dir(&legacy) || std::fs::symlink_metadata(&current).is_ok() {
            continue;
        }
        let staging = settings_root.join(format!(
            ".{}.migrating.{}",
            scripts::EXTENSION_ID,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&staging);
        if let Err(err) = std::fs::create_dir(&staging) {
            log::warn!("[blocker] legacy storage staging failed: {err}");
            continue;
        }
        if let Err(err) = copy_storage_files(&legacy, &staging) {
            log::warn!("[blocker] legacy storage copy failed: {err}");
            let _ = std::fs::remove_dir_all(&staging);
            continue;
        }
        if let Err(err) = std::fs::rename(&staging, &current) {
            log::warn!("[blocker] legacy storage move failed: {err}");
            let _ = std::fs::remove_dir_all(&staging);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_storage_migrates_once_without_lock_or_overwriting() {
        let root =
            std::env::temp_dir().join(format!("ardia-blocker-migrate-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let default_settings = root.join("Default").join("Local Extension Settings");
        let default_legacy = default_settings.join(LEGACY_EXTENSION_ID);
        std::fs::create_dir_all(&default_legacy).expect("default legacy dir");
        std::fs::write(default_legacy.join("CURRENT"), "MANIFEST-000001\n").expect("current");
        std::fs::write(default_legacy.join("000003.log"), b"saved-rules").expect("log");
        std::fs::write(default_legacy.join("LOCK"), b"").expect("lock");

        let work_settings = root.join("Profile 1").join("Local Extension Settings");
        let work_legacy = work_settings.join(LEGACY_EXTENSION_ID);
        let work_current = work_settings.join(scripts::EXTENSION_ID);
        std::fs::create_dir_all(&work_legacy).expect("work legacy dir");
        std::fs::create_dir_all(&work_current).expect("work current dir");
        std::fs::write(work_legacy.join("000003.log"), b"old-data").expect("old data");
        std::fs::write(work_current.join("000003.log"), b"existing-data").expect("existing");

        migrate_legacy_storage(&root);

        let migrated = default_settings.join(scripts::EXTENSION_ID);
        assert_eq!(
            std::fs::read_to_string(migrated.join("CURRENT")).expect("migrated current"),
            "MANIFEST-000001\n"
        );
        assert_eq!(
            std::fs::read(migrated.join("000003.log")).expect("migrated log"),
            b"saved-rules"
        );
        assert!(!migrated.join("LOCK").exists());
        assert_eq!(
            std::fs::read(work_current.join("000003.log")).expect("preserved existing"),
            b"existing-data"
        );

        std::fs::write(default_legacy.join("000003.log"), b"mutated-legacy").expect("mutate");
        migrate_legacy_storage(&root);
        assert_eq!(
            std::fs::read(migrated.join("000003.log")).expect("idempotent"),
            b"saved-rules"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn legacy_storage_migration_skips_symlinks() {
        use std::os::unix::fs::symlink;

        let root =
            std::env::temp_dir().join(format!("ardia-blocker-symlink-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let secret = root.join("secret.txt");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(&secret, b"do-not-copy").expect("secret");

        let settings = root.join("Default").join("Local Extension Settings");
        let legacy = settings.join(LEGACY_EXTENSION_ID);
        std::fs::create_dir_all(&legacy).expect("legacy");
        std::fs::write(legacy.join("CURRENT"), "MANIFEST-000001\n").expect("current");
        symlink(&secret, legacy.join("linked.ldb")).expect("file symlink");

        let linked_settings = root.join("Profile 2").join("Local Extension Settings");
        std::fs::create_dir_all(&linked_settings).expect("linked settings");
        symlink(&legacy, linked_settings.join(LEGACY_EXTENSION_ID)).expect("dir symlink");

        migrate_legacy_storage(&root);

        let migrated = settings.join(scripts::EXTENSION_ID);
        assert!(migrated.join("CURRENT").exists());
        assert!(!migrated.join("linked.ldb").exists());
        assert!(!linked_settings.join(scripts::EXTENSION_ID).exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
