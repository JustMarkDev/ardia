use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use parking_lot::RwLock;

#[cfg(unix)]
#[path = "loader/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "loader/windows.rs"]
mod platform;
#[cfg(not(any(unix, windows)))]
#[path = "loader/unsupported.rs"]
mod platform;

pub const PROBE_EXTENSIONS: &[&str] = &["tsx", "ts", "jsx", "js", "mjs"];

pub trait ModuleSource: Send + Sync {
    fn read(&self, path: &str) -> Option<String>;

    fn exists(&self, path: &str) -> bool {
        self.read(path).is_some()
    }
}

#[derive(Default)]
pub struct MemorySource {
    files: RwLock<HashMap<String, String>>,
}

impl MemorySource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(self, path: impl Into<String>, source: impl Into<String>) -> Self {
        self.insert(path, source);
        self
    }

    pub fn insert(&self, path: impl Into<String>, source: impl Into<String>) {
        self.files.write().insert(path.into(), source.into());
    }
}

impl ModuleSource for MemorySource {
    fn read(&self, path: &str) -> Option<String> {
        self.files.read().get(path).cloned()
    }

    fn exists(&self, path: &str) -> bool {
        self.files.read().contains_key(path)
    }
}

pub const MAX_MODULE_BYTES: u64 = 4 * 1024 * 1024;
pub const RELOAD_MARK: &str = "?ardia-reload=";

pub fn split_revision(name: &str) -> (&str, &str) {
    match name.find(RELOAD_MARK) {
        Some(at) => name.split_at(at),
        None => (name, ""),
    }
}

pub fn with_revision(path: &str, revision: u64) -> String {
    if revision == 0 {
        path.to_owned()
    } else {
        format!("{path}{RELOAD_MARK}{revision}")
    }
}

pub struct DirectorySource {
    root: platform::Root,
}

impl DirectorySource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: platform::open_root_dir(root.into()),
        }
    }

    fn components(path: &str) -> Option<Vec<&str>> {
        let parts: Vec<&str> = path.split('/').collect();
        parts
            .iter()
            .all(|part| is_safe_component(part))
            .then_some(parts)
    }

    fn open_contained(&self, path: &str) -> Option<File> {
        let parts = Self::components(path)?;
        platform::open_beneath(&self.root, &parts)
    }
}

impl ModuleSource for DirectorySource {
    fn read(&self, path: &str) -> Option<String> {
        let file = self.open_contained(path)?;
        let mut text = String::new();
        file.take(MAX_MODULE_BYTES + 1)
            .read_to_string(&mut text)
            .ok()?;
        (text.len() as u64 <= MAX_MODULE_BYTES).then_some(text)
    }

    fn exists(&self, path: &str) -> bool {
        self.open_contained(path).is_some()
    }
}

fn is_safe_component(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && !part.contains(['\\', ':', '\0', '?'])
        && !part.chars().any(char::is_control)
        && !part.starts_with('~')
}

pub fn normalize(base: &str, name: &str) -> Option<String> {
    if name.is_empty()
        || name.contains(['\\', '\0', '?'])
        || name.chars().any(char::is_control)
        || name.len() > 1024
    {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let relative = name.starts_with("./") || name.starts_with("../");
    if relative && let Some((directory, _)) = base.rsplit_once('/') {
        parts.extend(directory.split('/').filter(|part| !part.is_empty()));
    }
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => {
                if other.contains(':') {
                    return None;
                }
                parts.push(other);
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub fn probe(source: &dyn ModuleSource, path: &str) -> Option<String> {
    if source.exists(path) {
        return Some(path.to_owned());
    }
    for extension in PROBE_EXTENSIONS {
        let candidate = format!("{path}.{extension}");
        if source.exists(&candidate) {
            return Some(candidate);
        }
    }
    for extension in PROBE_EXTENSIONS {
        let candidate = format!("{path}/index.{extension}");
        if source.exists(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_resolve_against_the_importer() {
        assert_eq!(normalize("ui/a.tsx", "./b").as_deref(), Some("ui/b"));
        assert_eq!(
            normalize("ui/deep/a.tsx", "../b.ts").as_deref(),
            Some("ui/b.ts")
        );
        assert_eq!(normalize("a.tsx", "./b").as_deref(), Some("b"));
        assert_eq!(
            normalize("<ardia>", "main.tsx").as_deref(),
            Some("main.tsx")
        );
        assert_eq!(normalize("a.tsx", "../escape"), None);
        assert_eq!(normalize("a.tsx", "c:/windows"), None);
        assert_eq!(normalize("a.tsx", "a\\b"), None);
    }

    #[test]
    fn probing_finds_extensions_and_index_files() {
        let source = MemorySource::new()
            .with("a.tsx", "")
            .with("lib/index.ts", "");
        assert_eq!(probe(&source, "a").as_deref(), Some("a.tsx"));
        assert_eq!(probe(&source, "lib").as_deref(), Some("lib/index.ts"));
        assert_eq!(probe(&source, "missing"), None);
    }

    #[test]
    fn directory_source_refuses_escapes() {
        assert!(DirectorySource::components("../etc/passwd").is_none());
        assert!(DirectorySource::components("a/./b").is_none());
        assert!(DirectorySource::components("a//b").is_none());
        assert!(DirectorySource::components("a/\u{7}b").is_none());
        assert_eq!(
            DirectorySource::components("ok/file.ts"),
            Some(vec!["ok", "file.ts"])
        );
        assert!(DirectorySource::components("ok/file.ts?ardia-reload=1").is_none());
    }

    fn scratch(label: &str) -> PathBuf {
        let unique = format!(
            "ardia-shell-loader-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn directory_source_reads_real_files_under_the_root() {
        let base = scratch("plain");
        let root = base.join("plugin");
        std::fs::create_dir_all(root.join("ui")).unwrap();
        std::fs::write(root.join("ui/main.tsx"), "export default 1;").unwrap();
        std::fs::write(base.join("secret.ts"), "secret").unwrap();
        let source = DirectorySource::new(&root);
        assert_eq!(
            source.read("ui/main.tsx").as_deref(),
            Some("export default 1;")
        );
        assert!(source.exists("ui/main.tsx"));
        assert!(!source.exists("ui"));
        assert!(source.read("ui").is_none());
        assert!(source.read("ui/main.tsx/x").is_none());
        assert!(!source.exists("ui/main.tsx/x"));
        assert!(source.read("../secret.ts").is_none());
        assert!(source.read("missing.ts").is_none());
        std::fs::write(
            root.join("huge.js"),
            vec![b' '; MAX_MODULE_BYTES as usize + 1],
        )
        .unwrap();
        assert!(source.read("huge.js").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn directory_source_refuses_every_symlink_and_special_file_under_the_root() {
        let base = scratch("symlink");
        let root = base.join("plugin");
        std::fs::create_dir_all(root.join("lib")).unwrap();
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.ts"), "export const secret = 1;").unwrap();
        std::fs::write(root.join("lib/inside.ts"), "export const inside = 1;").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.ts"), root.join("escape.ts")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("outdir")).unwrap();
        std::os::unix::fs::symlink(root.join("lib/inside.ts"), root.join("alias.ts")).unwrap();
        let source = DirectorySource::new(&root);
        assert!(source.read("escape.ts").is_none());
        assert!(!source.exists("escape.ts"));
        assert!(source.read("outdir/secret.ts").is_none());
        assert!(!source.exists("outdir/secret.ts"));
        assert_eq!(probe(&source, "escape"), None);
        assert!(source.read("alias.ts").is_none());
        assert!(!source.exists("alias.ts"));
        std::os::unix::fs::symlink(root.join("lib"), root.join("libalias")).unwrap();
        assert!(source.read("libalias/inside.ts").is_none());
        assert!(source.read("lib/inside.ts").is_some());
        let fifo = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(
            root.join("pipe.ts").as_os_str(),
        ))
        .unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert!(source.read("pipe.ts").is_none());
        assert!(!source.exists("pipe.ts"));
        let linked_root = base.join("linked-plugin");
        std::os::unix::fs::symlink(&root, &linked_root).unwrap();
        let through_link = DirectorySource::new(&linked_root);
        assert!(through_link.read("lib/inside.ts").is_some());
        assert!(through_link.read("escape.ts").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn revisions_round_trip_and_user_specifiers_cannot_forge_them() {
        assert_eq!(with_revision("main.tsx", 0), "main.tsx");
        let named = with_revision("ui/main.tsx", 3);
        assert_eq!(split_revision(&named), ("ui/main.tsx", "?ardia-reload=3"));
        assert_eq!(split_revision("ui/main.tsx"), ("ui/main.tsx", ""));
        assert_eq!(normalize("a.tsx", "./b?ardia-reload=9"), None);
    }
}
