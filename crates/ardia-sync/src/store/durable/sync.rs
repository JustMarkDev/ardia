use std::io;

pub(crate) fn full_fsync(file: &std::fs::File) -> io::Result<()> {
    file.sync_all()
}
