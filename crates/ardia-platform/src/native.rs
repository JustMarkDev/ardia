use crate::{HostCapabilities, OsKind};

pub(crate) const fn os_kind() -> OsKind {
    OsKind::Linux
}

pub(crate) const fn capabilities() -> HostCapabilities {
    HostCapabilities::current()
}

pub(crate) fn set_thread_role(_: crate::scheduling::ThreadRole) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}
