//! Errors with stable, machine-readable codes (the CLI prints `code()`).

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Reading the file failed.
    Io,
    /// The bytes are not a PDF the engine can parse.
    InvalidPdf,
    /// The file is a PDF cut short, and none of its pages are in the part that's there.
    Truncated,
    /// The document is encrypted and the password is missing or wrong.
    Encrypted,
    /// A page index past the end.
    PageOutOfRange,
    /// A malformed argument (page range, scale, region).
    InvalidArgument,
    /// The work was cancelled before it finished.
    Cancelled,
    /// The engine failed to render.
    Render,
    /// The engine cannot do this.
    Unsupported,
    /// A count, byte or operation budget was exceeded (a 3D model past its limits).
    Limit,
    /// The document's file changed on disk since it was opened (another app wrote it): not
    /// written over unless the person chooses to.
    Changed,
}

impl ErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            ErrorKind::Io => "io",
            ErrorKind::InvalidPdf => "invalid_pdf",
            ErrorKind::Truncated => "truncated",
            ErrorKind::Encrypted => "encrypted",
            ErrorKind::PageOutOfRange => "page_out_of_range",
            ErrorKind::InvalidArgument => "invalid_argument",
            ErrorKind::Cancelled => "cancelled",
            ErrorKind::Render => "render_failed",
            ErrorKind::Unsupported => "unsupported",
            ErrorKind::Limit => "limit",
            ErrorKind::Changed => "changed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
    pub fn code(&self) -> &'static str {
        self.kind.code()
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "cancelled")
    }
    pub fn page(index: usize, count: usize) -> Self {
        Self::new(ErrorKind::PageOutOfRange, format!("page index {index} is out of range (the document has {count} pages)"))
    }
}

/// `f`'s result, with a panic inside it (a bug in the engine on this file or page) as a `kind`
/// error, so it fails that call and not the thread, the render worker or the app; the panic hook
/// has logged it.
pub(crate) fn contained<T>(kind: ErrorKind, what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(Error::new(kind, format!("{what} failed: an engine bug"))))
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code(), self.message)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::new(ErrorKind::Io, e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
