use std::io::Read as _;
use std::path::Path;

pub(super) fn load_bounded_file_bytes(path: &Path, max_bytes: usize) -> anyhow::Result<Vec<u8>> {
    use crate::fs_modes::OpenFlags as _;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .open_flags(crate::fs_modes::NO_WAIT)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        anyhow::bail!("image path is not a regular file");
    }
    if meta.len() > max_bytes as u64 {
        anyhow::bail!("image file exceeds byte limit");
    }
    let mut bytes = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        anyhow::bail!("image file exceeds byte limit");
    }
    Ok(bytes)
}
