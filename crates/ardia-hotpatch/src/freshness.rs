use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::ast_guard::{self, Change, FileShape};

pub(crate) fn identity_mismatch(
    indexed: Option<&str>,
    running: Option<&str>,
    binary: &Path,
) -> Option<String> {
    let indexed = indexed?;
    (running != Some(indexed)).then(|| {
        format!(
            "the connected Ardia (build {}) isn't {} (build {indexed}), so patches built against it could corrupt the app",
            running.unwrap_or("unknown"),
            binary.display()
        )
    })
}

pub(crate) fn newer_than(roots: &[PathBuf], binary: &Path) -> Option<PathBuf> {
    let built = fs::metadata(binary).and_then(|meta| meta.modified()).ok()?;
    let mut files = Vec::new();
    for root in roots {
        ast_guard::rust_files(root, &mut files);
    }
    files.into_iter().find(|file| {
        fs::metadata(file)
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| modified > built)
    })
}

pub(crate) fn drifted(
    source: &Path,
    shapes: &HashMap<PathBuf, FileShape>,
) -> Option<(PathBuf, String)> {
    let mut files = Vec::new();
    ast_guard::rust_files(source, &mut files);
    files.sort();
    let present: HashSet<&PathBuf> = files.iter().collect();
    let mut baseline: Vec<&PathBuf> = shapes
        .keys()
        .filter(|path| path.starts_with(source) && !present.contains(path))
        .collect();
    baseline.sort();
    if let Some(gone) = baseline.first() {
        return Some(((*gone).clone(), "it was deleted".to_owned()));
    }
    let parsed = ast_guard::snapshot(&[source.to_path_buf()]);
    files.into_iter().find_map(|path| {
        let reason = match parsed.get(&path) {
            None => "it no longer parses".to_owned(),
            Some(shape) => match shapes.get(&path).cloned().unwrap_or_default().diff(shape) {
                Change::BodyOnly => return None,
                Change::Structural(reason) => reason,
            },
        };
        Some((path, reason))
    })
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn only_the_indexed_build_may_take_patches() {
        let binary = Path::new("/t/Ardia.app/Contents/MacOS/ardia");
        assert_eq!(identity_mismatch(Some("aa"), Some("aa"), binary), None);
        assert_eq!(identity_mismatch(None, Some("bb"), binary), None);
        let other = identity_mismatch(Some("aa"), Some("bb"), binary).expect("refused");
        assert!(
            other.contains("build bb") && other.contains("build aa"),
            "{other}"
        );
        assert!(
            identity_mismatch(Some("aa"), None, binary)
                .expect("refused")
                .contains("build unknown")
        );
    }

    #[test]
    fn sources_edited_after_the_build_are_found() {
        let dir = std::env::temp_dir().join(format!("hr-wave5-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).expect("made");
        let binary = dir.join("ardia");
        let source = dir.join("src/row.rs");
        fs::write(&source, "fn a() {}").expect("written");
        fs::write(&binary, "binary").expect("written");
        let stamp = |path: &Path, seconds: u64| {
            let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            fs::File::options()
                .write(true)
                .open(path)
                .and_then(|file| file.set_modified(at))
                .expect("stamped");
        };
        stamp(&source, 1_000);
        stamp(&binary, 2_000);
        assert_eq!(newer_than(&[dir.join("src")], &binary), None);
        stamp(&source, 3_000);
        assert_eq!(newer_than(&[dir.join("src")], &binary), Some(source));
        fs::remove_dir_all(&dir).expect("cleaned");
    }

    #[test]
    fn every_file_of_the_crate_is_checked_against_the_running_build() {
        let dir = std::env::temp_dir().join(format!("hr-wave5-drift-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("made");
        let row = dir.join("row.rs");
        let other = dir.join("other.rs");
        fs::write(&row, "pub struct Row { a: u8 }\nfn f() { 1; }").expect("written");
        fs::write(&other, "pub struct Other { a: u8 }").expect("written");
        let shapes = HashMap::from([
            (
                row.clone(),
                FileShape::parse("pub struct Row { a: u8 }\nfn f() { 1; }").expect("parses"),
            ),
            (
                other.clone(),
                FileShape::parse("pub struct Other { a: u8 }").expect("parses"),
            ),
        ]);
        let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        assert_eq!(drifted(&dir, &shapes), None);
        fs::write(&row, "pub struct Row { a: u8 }\nfn f() { 2; }").expect("written");
        assert_eq!(drifted(&dir, &shapes), None);
        fs::write(&other, "pub struct Other { a: u8, b: u8 }").expect("written");
        fs::File::options()
            .write(true)
            .open(&other)
            .and_then(|file| file.set_modified(old))
            .expect("stamped");
        let (path, reason) =
            drifted(&dir, &shapes).expect("an old-mtime structural edit is caught");
        assert_eq!(path, other);
        assert!(reason.contains("`b`"), "{reason}");
        fs::write(&other, "pub struct Other { a: u8 }").expect("written");
        fs::write(&row, "pub struct Row { a: u8").expect("written");
        assert_eq!(
            drifted(&dir, &shapes).map(|(path, _)| path),
            Some(row.clone())
        );
        fs::remove_file(&row).expect("removed");
        assert_eq!(
            drifted(&dir, &shapes),
            Some((row, "it was deleted".to_owned()))
        );
        fs::remove_dir_all(&dir).expect("cleaned");
    }
}
