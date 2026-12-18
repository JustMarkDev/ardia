use std::path::Path;

use super::{CoordinationError, Writing};

pub fn read<T>(_path: &Path, body: impl FnOnce() -> T) -> Result<T, CoordinationError> {
    Ok(body())
}

pub fn write<T>(
    _path: &Path,
    _writing: Writing,
    body: impl FnOnce() -> T,
) -> Result<T, CoordinationError> {
    Ok(body())
}

pub fn moving<T>(
    _from: &Path,
    _to: &Path,
    body: impl FnOnce() -> T,
) -> Result<T, CoordinationError> {
    Ok(body())
}
