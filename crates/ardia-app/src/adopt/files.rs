use std::path::Path;

use super::reason::{incomplete, read_problem};
use super::{Limits, MAX_SCAN, MAX_SMALL_DOC, Reason, platform};

struct Charged<'a, R> {
    inner: R,
    used: &'a mut u64,
}

impl<R: std::io::Read> std::io::Read for Charged<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        *self.used += read as u64;
        Ok(read)
    }
}

pub(super) struct Budget {
    limits: Limits,
    pub(super) used: u64,
}

impl Budget {
    pub(super) fn new(limits: Limits) -> Self {
        Budget { limits, used: 0 }
    }

    pub(super) fn allowance(&self) -> u64 {
        self.limits
            .document
            .min(self.limits.total.saturating_sub(self.used))
    }

    pub(super) fn stream(
        &mut self,
        root: &Path,
        relative: &str,
        sink: &mut dyn std::io::Write,
    ) -> std::io::Result<u64> {
        let path = root.join(relative);
        let (file, declared) =
            open_regular(root, relative).map_err(|problem| read_problem(problem, &path))?;
        self.stream_open(file, declared, &path, sink)
    }

    pub(super) fn stream_open(
        &mut self,
        mut file: std::fs::File,
        declared: u64,
        path: &Path,
        sink: &mut dyn std::io::Write,
    ) -> std::io::Result<u64> {
        use std::io::Read;
        let allowance = self.allowance();
        let total = self.limits.total;
        let whole_copy = allowance < self.limits.document;
        if declared > allowance {
            return Err(incomplete(Reason::TooLarge {
                path: path.to_path_buf(),
                size: declared,
                limit: if whole_copy { total } else { allowance },
                whole_copy,
            }));
        }
        let mut charged = Charged {
            inner: &mut file,
            used: &mut self.used,
        };
        let copied = std::io::copy(&mut (&mut charged).take(allowance), sink)
            .map_err(|problem| read_problem(problem, path))?;
        if copied == allowance
            && charged
                .read(&mut [0u8; 1])
                .map_err(|problem| read_problem(problem, path))?
                > 0
        {
            return Err(incomplete(if whole_copy {
                Reason::TooLarge {
                    path: path.to_path_buf(),
                    size: copied + 1,
                    limit: total,
                    whole_copy,
                }
            } else {
                Reason::Grew {
                    path: path.to_path_buf(),
                    limit: allowance,
                }
            }));
        }
        Ok(copied)
    }
}

pub(super) fn scan(
    dir: &Path,
) -> std::io::Result<impl Iterator<Item = std::io::Result<std::fs::DirEntry>>> {
    scan_up_to(dir, MAX_SCAN)
}

pub(super) fn scan_up_to(
    dir: &Path,
    limit: usize,
) -> std::io::Result<impl Iterator<Item = std::io::Result<std::fs::DirEntry>>> {
    let mut entries = std::fs::read_dir(dir)?;
    let mut seen = 0usize;
    let mut over = false;
    let dir = dir.to_path_buf();
    Ok(std::iter::from_fn(move || {
        if over {
            return None;
        }
        let next = entries.next()?;
        seen += 1;
        if seen > limit {
            over = true;
            return Some(Err(incomplete(Reason::TooMany {
                folder: dir.clone(),
                limit,
            })));
        }
        Some(next)
    }))
}

pub(crate) fn real_dir(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_dir()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(problem) => Err(problem),
    }
}

pub(crate) fn regular_file(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_file()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(problem) => Err(problem),
    }
}

pub(super) fn not_regular(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("{} isn't a regular file inside its folder", path.display()),
    )
}

pub(crate) fn open_regular(root: &Path, relative: &str) -> std::io::Result<(std::fs::File, u64)> {
    let parts: Vec<&str> = relative.split('/').collect();
    let mut at = root.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        at.push(part);
        if !real_dir(&at)? {
            return Err(not_regular(&root.join(relative)));
        }
    }
    let path = root.join(relative);
    let file = platform::open_read(&path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_regular(&path));
    }
    Ok((file, meta.len()))
}

pub(crate) fn read_regular(root: &Path, relative: &str) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let (file, declared) = open_regular(root, relative)?;
    let mut bytes = Vec::new();
    if declared <= MAX_SMALL_DOC {
        file.take(MAX_SMALL_DOC + 1).read_to_end(&mut bytes)?;
    }
    if declared > MAX_SMALL_DOC || bytes.len() as u64 > MAX_SMALL_DOC {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} is over {MAX_SMALL_DOC} bytes",
                root.join(relative).display()
            ),
        ));
    }
    Ok(bytes)
}
