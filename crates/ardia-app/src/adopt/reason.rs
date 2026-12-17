use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    TooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
        whole_copy: bool,
    },
    Grew {
        path: PathBuf,
        limit: u64,
    },
    TooMany {
        folder: PathBuf,
        limit: usize,
    },
    Unreadable {
        path: PathBuf,
        problem: String,
    },
    NotSaved {
        problem: String,
    },
}

fn shown_size(bytes: u64) -> String {
    let (value, unit) = match bytes {
        0..1_000 => return format!("{bytes} bytes"),
        1_000..1_000_000 => (bytes as f64 / 1e3, "KB"),
        1_000_000..1_000_000_000 => (bytes as f64 / 1e6, "MB"),
        _ => (bytes as f64 / 1e9, "GB"),
    };
    let rounded = format!("{value:.1}");
    let rounded = rounded.strip_suffix(".0").unwrap_or(&rounded);
    format!("{rounded} {unit}")
}

fn quoted(path: &Path) -> String {
    format!("\u{201C}{}\u{201D}", path.display())
}

impl Reason {
    pub fn incomplete_read(&self) -> bool {
        !matches!(self, Reason::NotSaved { .. })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Reason::TooLarge {
                whole_copy: false, ..
            } => "document_too_large",
            Reason::TooLarge { .. } => "copy_too_large",
            Reason::Grew { .. } => "document_grew",
            Reason::TooMany { .. } => "too_many_entries",
            Reason::Unreadable { .. } => "unreadable",
            Reason::NotSaved { .. } => "not_saved",
        }
    }

    pub fn plain(&self) -> String {
        match self {
            Reason::TooLarge {
                path,
                size,
                limit,
                whole_copy: false,
            } => format!(
                "{} is {}, larger than the {} Ardia can copy from one file.",
                quoted(path),
                shown_size(*size),
                shown_size(*limit)
            ),
            Reason::TooLarge { path, limit, .. } => format!(
                "Your tabs and settings take up more than the {} Ardia can copy. It reached that limit at {}.",
                shown_size(*limit),
                quoted(path)
            ),
            Reason::Grew { path, limit } => format!(
                "{} kept growing while Ardia copied it, past the {} Ardia can copy from one file.",
                quoted(path),
                shown_size(*limit)
            ),
            Reason::TooMany { folder, limit } => format!(
                "{} holds more than {limit} items, too many for Ardia to look through.",
                quoted(folder)
            ),
            Reason::Unreadable { path, problem } => {
                format!("Ardia couldn't read {}: {problem}.", quoted(path))
            }
            Reason::NotSaved { problem } => format!(
                "Ardia couldn't save the copy: {problem}. Check that your disk has free space."
            ),
        }
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.plain())
    }
}

#[derive(Debug)]
struct Incomplete(Reason);

impl std::fmt::Display for Incomplete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Incomplete {}

pub(super) fn incomplete(reason: Reason) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, Incomplete(reason))
}

pub(super) fn reason_of(problem: &std::io::Error) -> Option<Reason> {
    problem
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Incomplete>())
        .map(|inner| inner.0.clone())
}

fn storage_problem(problem: &std::io::Error) -> bool {
    matches!(
        problem.kind(),
        std::io::ErrorKind::StorageFull
            | std::io::ErrorKind::QuotaExceeded
            | std::io::ErrorKind::ReadOnlyFilesystem
            | std::io::ErrorKind::FileTooLarge
    )
}

pub(super) fn read_problem(problem: std::io::Error, path: &Path) -> std::io::Error {
    if reason_of(&problem).is_some() || storage_problem(&problem) {
        return problem;
    }
    incomplete(Reason::Unreadable {
        path: path.to_path_buf(),
        problem: problem.to_string(),
    })
}

pub(super) fn reason_for(problem: &std::io::Error) -> Reason {
    reason_of(problem).unwrap_or_else(|| Reason::NotSaved {
        problem: problem.to_string(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub data_dir: PathBuf,
    pub reason: Reason,
    pub cleanup: Option<String>,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.reason.kind(), self.reason.plain())?;
        if let Some(cleanup) = &self.cleanup {
            write!(f, " (cleaning up after it also failed: {cleanup})")?;
        }
        Ok(())
    }
}
