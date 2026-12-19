//! Remote destinations: which file a `/GoToR` names, whether it may be opened, and where in the
//! target to land. Parsing is pure; `resolve` touches the filesystem only for a relative name
//! that stayed inside the document's folder.
//!
//! A remote link is untrusted input that names a local file, so the parser refuses rather than
//! repairs: no scheme, UNC, device path, alternate data stream, reserved name, control, bidi or
//! non-PDF name is ever turned into a path. A relative name that stays inside the folder opens on
//! a click; anything else is classified lexically and, if it exists, asked about once by the UI.

use std::path::{Path, PathBuf};

/// The longest name a link may carry, and the deepest path.
pub const MAX_BYTES: usize = 4096;
pub const MAX_DEPTH: usize = 64;

/// A file specification dictionary, already decoded to Unicode. Every key is kept; `choose`
/// applies one fixed precedence, so two viewers never disagree about which name a file means.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FileSpec {
    /// `/UF`, the Unicode name (first choice).
    pub unicode: Option<String>,
    /// `/F`, the platform name (second choice).
    pub platform: Option<String>,
    /// `/Unix`.
    pub unix: Option<String>,
    /// `/Mac`: a classic colon path is a different grammar, and is refused.
    pub mac: Option<String>,
    /// `/DOS`.
    pub dos: Option<String>,
    /// `/FS`: only `/URL` matters, as a refusal.
    pub system: Option<String>,
}

impl FileSpec {
    /// A plain string, as `/F` is often written.
    pub fn from_plain(s: impl Into<String>) -> Self {
        Self { platform: Some(s.into()), ..Self::default() }
    }

    /// The string to use and the key it came from. Empty values count as absent. A `/FS /URL`
    /// (or any spelling of URL) is refused: a link to the web is not a file.
    pub fn choose(&self) -> Result<(&'static str, &str), Refusal> {
        if let Some(system) = self.system.as_deref()
            && !system.is_empty()
            && system.eq_ignore_ascii_case("URL")
        {
            return Err(Refusal::UnsupportedFs);
        }
        for (key, value) in [("UF", &self.unicode), ("F", &self.platform), ("Unix", &self.unix), ("Mac", &self.mac), ("DOS", &self.dos)] {
            if let Some(value) = value.as_deref()
                && !value.is_empty()
            {
                return Ok((key, value));
            }
        }
        Err(Refusal::Empty)
    }

    /// The first non-empty name, for a pill or a log line: never used to open anything.
    pub fn raw_display(&self) -> &str {
        for value in [&self.unicode, &self.platform, &self.unix, &self.mac, &self.dos, &self.system] {
            if let Some(value) = value.as_deref()
                && !value.is_empty()
            {
                return value;
            }
        }
        ""
    }
}

/// A remote `/D`: a page of the other document (0-based, exactly as the file wrote it) or a
/// named destination in it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum RemoteDest {
    Explicit { page: usize, top: Option<f32> },
    Named(String),
}

/// Why a name cannot be used. `code()` is the stable CLI/JSON spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    Nul,
    Control,
    Bidi,
    Scheme,
    Unc,
    DevicePath,
    DriveRelative,
    AlternateDataStream,
    ReservedName,
    NotPdf,
    TooLong,
    TooDeep,
    Malformed,
    UnsupportedFs,
    /// From resolution: the name is fine, the disk says no.
    Unreadable,
    Folder,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Nul => "nul",
            Self::Control => "control",
            Self::Bidi => "bidi",
            Self::Scheme => "scheme",
            Self::Unc => "unc",
            Self::DevicePath => "device_path",
            Self::DriveRelative => "drive_relative",
            Self::AlternateDataStream => "alternate_data_stream",
            Self::ReservedName => "reserved_name",
            Self::NotPdf => "not_pdf",
            Self::TooLong => "too_long",
            Self::TooDeep => "too_deep",
            Self::Malformed => "malformed",
            Self::UnsupportedFs => "unsupported_fs",
            Self::Unreadable => "unreadable",
            Self::Folder => "folder",
        }
    }
}

/// The root a parsed name has: relative to the document's folder, absolute, or a drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Root {
    Relative,
    Absolute,
    Drive(char),
}

/// A parsed, normalised name: no `.`/`..`, no empty components, no refusals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePath {
    pub root: Root,
    /// Each component, normalised and validated.
    pub parts: Vec<String>,
    /// The last component, raw: matched against open documents by name.
    pub name: String,
    /// The last component, as the dialog and the pill show it.
    pub display_name: String,
    /// The whole path, re-joined for display; never used for opening.
    pub display: String,
    /// A relative hint for a sandboxed platform (`reports/q3.pdf`), or "" for an absolute name.
    pub hint: String,
    /// How many `..` climbed above the start of a relative path.
    pub parent_escapes: usize,
}

/// Why a file outside the folder needs a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outside {
    Absolute,
    ParentEscape,
    Symlink,
}

/// The whole answer: every arm is a UI state and a CLI outcome.
#[derive(Clone, Debug, PartialEq)]
pub enum Resolution {
    /// Inside the document's folder; already verified to exist.
    SameDirectory(PathBuf),
    /// Needs a confirmation naming `resolved`.
    OutsideDirectory { resolved: PathBuf, reason: Outside },
    /// The exact path does not exist. Nothing was scanned.
    NotFound { display_name: String, expected_path: PathBuf },
    /// Refused on the name alone; no dialog ever offers to continue.
    Blocked { reason: Refusal },
    /// No directory to resolve against (web, iOS, Android, stdin): match by name or pick.
    Sandboxed { file_name: String, relative_hint: String },
}

fn is_control(c: char) -> bool {
    (c as u32) < 0x20 || c == '\u{7F}'
}

fn is_bidi(c: char) -> bool {
    matches!(
        c as u32,
        0x061C | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060 | 0x2066..=0x2069 | 0xFEFF
    )
}

/// A component whose stem is a Windows device name is refused on every platform, so a document
/// behaves the same when it is opened on Windows.
fn is_reserved(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component).to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let bytes = stem.as_bytes();
    bytes.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && bytes[3].is_ascii_digit()
        && bytes[3] != b'0'
}

/// Parse without touching the disk.
pub fn parse(spec: &FileSpec) -> Result<RemotePath, Refusal> {
    let (key, raw) = spec.choose()?;
    if raw.len() > MAX_BYTES {
        return Err(Refusal::TooLong);
    }
    if raw.contains('\0') {
        return Err(Refusal::Nul);
    }
    if raw.chars().any(is_control) {
        return Err(Refusal::Control);
    }
    if raw.chars().any(is_bidi) {
        return Err(Refusal::Bidi);
    }
    // Normalise slashes for prefix checks so mixed forms like `\/?\/` or `\/server` cannot slip past.
    let norm_slashes = raw.replace('\\', "/");
    // Device paths before UNC, so the reason is precise: both start with two separators.
    if norm_slashes.starts_with("//?/") || norm_slashes.starts_with("//./") {
        return Err(Refusal::DevicePath);
    }
    if norm_slashes.starts_with("//") {
        return Err(Refusal::Unc);
    }
    // A scheme is a prefix of at least two characters ending at the first colon (`C:` is a
    // drive, not a scheme). Classic Mac `/Mac` strings use `:` as separator, so skip generic
    // scheme rejection there unless it looks like a URL (`scheme://`).
    if let Some(colon) = norm_slashes.find(':') {
        let prefix = &norm_slashes[..colon];
        let is_scheme_prefix = prefix.len() >= 2 && prefix.as_bytes()[0].is_ascii_alphabetic() && prefix.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
        let url_slashes = norm_slashes[colon + 1..].starts_with("//");
        if is_scheme_prefix && (key != "Mac" || url_slashes) {
            return Err(Refusal::Scheme);
        }
    }
    // `/` and `\` separate; only a classic Mac name is colon-separated.
    let mut text = norm_slashes;
    if key == "Mac" {
        text = text.replace(':', "/");
    }
    let bytes = text.as_bytes();
    let (root, rest) = if text.starts_with('/') {
        (Root::Absolute, text.trim_start_matches('/'))
    } else if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.len() >= 3 && bytes[2] == b'/' {
            (Root::Drive(bytes[0].to_ascii_uppercase() as char), &text[3..])
        } else {
            return Err(Refusal::DriveRelative);
        }
    } else {
        (Root::Relative, text.as_str())
    };
    // A trailing separator names a directory, not a file: the final component is empty.
    if rest.ends_with('/') {
        return Err(Refusal::Malformed);
    }
    let mut parts: Vec<String> = Vec::new();
    let mut parent_escapes = 0usize;
    for component in rest.split('/') {
        if component.is_empty() {
            continue;
        }
        if component == "." {
            continue;
        }
        if component == ".." {
            if parts.pop().is_none() && root == Root::Relative {
                parent_escapes += 1;
            }
            continue;
        }
        if component.ends_with('.') || component.ends_with(' ') {
            return Err(Refusal::Malformed);
        }
        if component.contains(':') {
            return Err(Refusal::AlternateDataStream);
        }
        if is_reserved(component) {
            return Err(Refusal::ReservedName);
        }
        parts.push(component.to_string());
        if parts.len() > MAX_DEPTH {
            return Err(Refusal::TooDeep);
        }
    }
    let Some(name) = parts.last().cloned() else { return Err(Refusal::Malformed) };
    let lower = name.to_ascii_lowercase();
    match lower.strip_suffix(".pdf") {
        Some(stem) if !stem.is_empty() => {}
        _ => return Err(Refusal::NotPdf),
    }
    let head = match root {
        Root::Relative => "../".repeat(parent_escapes),
        Root::Absolute => "/".to_string(),
        Root::Drive(c) => format!("{c}:/"),
    };
    let display = format!("{head}{}", parts.join("/"));
    let hint = if root == Root::Relative && parent_escapes == 0 { display.clone() } else { String::new() };
    Ok(RemotePath { root, parts, name: name.clone(), display_name: name, display, hint, parent_escapes })
}

/// Parse and classify. `current_doc_dir` is the containing document's directory, or `None` on a
/// platform that has no path to give (web, iOS, Android, stdin).
pub fn resolve(spec: &FileSpec, current_doc_dir: Option<&Path>) -> Resolution {
    let path = match parse(spec) {
        Ok(path) => path,
        Err(reason) => return Resolution::Blocked { reason },
    };
    let Some(dir) = current_doc_dir else {
        return Resolution::Sandboxed { file_name: path.display_name, relative_hint: path.hint };
    };
    if path.root != Root::Relative {
        let mut resolved = match path.root {
            Root::Absolute => PathBuf::from("/"),
            Root::Drive(c) => PathBuf::from(format!("{c}:/")),
            Root::Relative => PathBuf::new(),
        };
        for part in &path.parts {
            resolved.push(part);
        }
        return Resolution::OutsideDirectory { resolved, reason: Outside::Absolute };
    }
    if path.parent_escapes > 0 {
        // Lexical only: a path that climbs out is never probed before the person agrees.
        let mut resolved = dir.to_path_buf();
        for _ in 0..path.parent_escapes {
            if !resolved.pop() {
                break;
            }
        }
        for part in &path.parts {
            resolved.push(part);
        }
        return Resolution::OutsideDirectory { resolved, reason: Outside::ParentEscape };
    }
    let joined = path.parts.iter().fold(dir.to_path_buf(), |mut p, part| {
        p.push(part);
        p
    });
    match std::fs::symlink_metadata(&joined) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Resolution::NotFound { display_name: path.display_name, expected_path: joined },
        Err(_) => return Resolution::Blocked { reason: Refusal::Unreadable },
        Ok(_) => {}
    }
    let Ok(canon_dir) = std::fs::canonicalize(dir) else { return Resolution::Blocked { reason: Refusal::Unreadable } };
    let Ok(canon) = std::fs::canonicalize(&joined) else { return Resolution::Blocked { reason: Refusal::Unreadable } };
    if canon.is_dir() {
        return Resolution::Blocked { reason: Refusal::Folder };
    }
    // Component-wise, so a sibling folder whose name starts with the base's is not "inside".
    if !canon.starts_with(&canon_dir) {
        return Resolution::OutsideDirectory { resolved: canon, reason: Outside::Symlink };
    }
    Resolution::SameDirectory(canon)
}

/// Open a file whose name was approved, checking it is a PDF from its header and handing back a
/// handle positioned at the start. The caller still bounds the file's size and pages.
pub fn verify_pdf_file(path: &Path) -> Result<std::fs::File, Refusal> {
    use std::io::{Read, Seek, SeekFrom};
    // Windows won't open a folder as a file at all; say what it is rather than "unreadable".
    let mut file = std::fs::File::open(path).map_err(|_| if path.is_dir() { Refusal::Folder } else { Refusal::Unreadable })?;
    let meta = file.metadata().map_err(|_| Refusal::Unreadable)?;
    if !meta.is_file() {
        return Err(Refusal::Folder);
    }
    let mut head = [0u8; 1024];
    let n = file.read(&mut head).map_err(|_| Refusal::Unreadable)?;
    let is_pdf = head[..n].windows(5).any(|w| w == b"%PDF-");
    file.seek(SeekFrom::Start(0)).map_err(|_| Refusal::Unreadable)?;
    if !is_pdf {
        return Err(Refusal::NotPdf);
    }
    Ok(file)
}