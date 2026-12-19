use std::io;

pub(super) fn full_fsync(file: &std::fs::File) -> io::Result<()> {
    file.sync_all()
}
