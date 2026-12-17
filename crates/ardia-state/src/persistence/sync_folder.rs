use std::fs::File;
use std::io;
use std::path::Path;

pub(super) fn sync_dir(root: &Path) -> io::Result<()> {
    let dir = File::open(root)?;
    match dir.sync_all() {
        Ok(()) => Ok(()),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        Err(e) => Err(e),
    }
}
