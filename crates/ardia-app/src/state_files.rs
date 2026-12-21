use std::path::Path;

use ardia_fs::durable::{self, Options, Recovered, Source, Validate};

pub const RESTORED_FROM_BACKUP: &str = "state_file_restored_from_backup";

pub fn string_map(bytes: &[u8]) -> bool {
    serde_json::from_slice::<std::collections::BTreeMap<String, String>>(bytes).is_ok()
}

pub fn json_object(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|doc| doc.is_object())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restore {
    Queued,
    NowUnderCallersLock,
}

pub fn read_recovering(
    path: &Path,
    max_bytes: u64,
    valid: Validate,
    restore: Restore,
) -> std::io::Result<Recovered> {
    let recovered = durable::read_recovering(path, max_bytes, valid)?;
    if recovered.from == Source::Backup
        && let Some(bytes) = recovered.bytes.as_deref()
    {
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        log::warn!("[state] {name} was unreadable; read its last good copy");
        ardia_telemetry::counts::count(RESTORED_FROM_BACKUP);
        let options = Options::PLAIN.private();
        match restore {
            Restore::Queued => {
                durable::restore_later(path.to_path_buf(), bytes.to_vec(), options, valid);
            }
            Restore::NowUnderCallersLock => {
                if let Err(problem) = durable::replace(path, bytes, options) {
                    log::warn!("[state] couldn't put the last good copy of {name} back: {problem}");
                }
            }
        }
    }
    Ok(recovered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_truncated_file_restores_its_last_good_copy_and_counts_it_once() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("doc.json");
        let options = durable::Options::keeping_backup(json_object);
        durable::replace(&path, br#"{"a": 1}"#, options).expect("first");
        durable::replace(&path, br#"{"a": 2}"#, options).expect("second");
        std::fs::write(&path, br#"{"a": "#).expect("truncate");
        let _telemetry = ardia_telemetry::test_client::start_isolated(true);
        let first =
            read_recovering(&path, 1024, json_object, Restore::NowUnderCallersLock).expect("read");
        let second =
            read_recovering(&path, 1024, json_object, Restore::NowUnderCallersLock).expect("read");
        assert_eq!(first.bytes.as_deref(), Some(&br#"{"a": 1}"#[..]));
        assert_eq!(first.from, Source::Backup);
        assert_eq!(second.from, Source::Primary, "the good copy was put back");
        assert_eq!(second.bytes, first.bytes);
        let counts = ardia_telemetry::counts::take(crate::counted::current_period().as_ref());
        assert_eq!(
            counts
                .get(RESTORED_FROM_BACKUP)
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );
    }

    #[test]
    fn a_queued_restore_never_overwrites_a_newer_queued_save() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("doc.json");
        let options = durable::Options::keeping_backup(json_object);
        durable::replace(&path, br#"{"a": 1}"#, options).expect("first");
        durable::replace(&path, br#"{"a": 2}"#, options).expect("second");
        std::fs::write(&path, br#"{"a": "#).expect("truncate");
        let held = durable::refuse_writes_to(&path);
        let read = read_recovering(&path, 1024, json_object, Restore::Queued).expect("read");
        assert_eq!(read.bytes.as_deref(), Some(&br#"{"a": 1}"#[..]));
        drop(held);
        durable::save_later(path.clone(), br#"{"a": 3}"#.to_vec(), options);
        assert!(durable::flush_path(
            &path,
            std::time::Duration::from_secs(10)
        ));
        assert_eq!(std::fs::read(&path).expect("read"), br#"{"a": 3}"#);
    }

    #[test]
    fn a_queued_restore_puts_the_good_copy_back_when_nothing_newer_landed() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("doc.json");
        let options = durable::Options::keeping_backup(json_object);
        durable::replace(&path, br#"{"a": 1}"#, options).expect("first");
        durable::replace(&path, br#"{"a": 2}"#, options).expect("second");
        std::fs::write(&path, br#"{"a": "#).expect("truncate");
        let other = dir.path().join("other.json");
        let stuck = durable::refuse_writes_to(&other);
        durable::save_later(other.clone(), br#"{"b": 1}"#.to_vec(), options);
        read_recovering(&path, 1024, json_object, Restore::Queued).expect("read");
        assert!(
            durable::flush_path(&path, std::time::Duration::from_secs(10)),
            "another file's refused save held this restore"
        );
        assert_eq!(std::fs::read(&path).expect("read"), br#"{"a": 1}"#);
        drop(stuck);
        assert!(durable::flush_path(
            &other,
            std::time::Duration::from_secs(10)
        ));
    }
}
