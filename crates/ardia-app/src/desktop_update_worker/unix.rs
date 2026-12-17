use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;

pub(super) fn restrict_permissions(options: &mut OpenOptions) {
    options.mode(0o600);
}
