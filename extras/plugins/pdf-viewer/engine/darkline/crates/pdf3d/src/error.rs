//! Errors that cross the decoder's public boundary.
//!
//! A malformed document is a value, never a panic: the decoder is fed untrusted
//! bytes from a PDF stream, so every failure is one of these four kinds and the
//! caller can decide whether to show a placeholder or report a repair.

use core::fmt;

/// The decoder failed in one of four ways: the bytes are malformed, they use a
/// feature this build does not implement, they ask for more resources than the
/// [`Limits`](crate::Limits) allow, or the caller cancelled the work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The bytes contradict the format (a size runs past the block, a context is
    /// empty, an index is outside its array, a cycle in the node graph).
    Invalid(String),
    /// Structurally valid, but using a feature this decoder leaves out (an
    /// external image URL, an unknown texture codec, a non-tessellated B-rep).
    Unsupported(String),
    /// A count, byte budget or operation budget was exceeded.
    Limit(String),
    /// The caller's cancellation callback returned true.
    Cancelled,
}

impl Error {
    /// A malformed-input error with a short reason.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }

    /// An unsupported-feature error with a short reason.
    pub fn unsupported(reason: impl Into<String>) -> Self {
        Self::Unsupported(reason.into())
    }

    /// A budget error with a short reason.
    pub fn limit(reason: impl Into<String>) -> Self {
        Self::Limit(reason.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(f, "invalid 3D data: {reason}"),
            Self::Unsupported(reason) => write!(f, "unsupported 3D feature: {reason}"),
            Self::Limit(reason) => write!(f, "3D limit exceeded: {reason}"),
            Self::Cancelled => f.write_str("3D decoding cancelled"),
        }
    }
}

impl std::error::Error for Error {}

/// The decoder's result type.
pub type Result<T> = core::result::Result<T, Error>;
