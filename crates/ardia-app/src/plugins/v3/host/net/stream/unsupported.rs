use std::time::Instant;

use super::StreamParts;

pub(super) fn unix_stream(
    _path: &str,
    _data_dir: Option<&std::path::Path>,
    _deadline: Instant,
    _canceled: &dyn Fn() -> bool,
) -> Result<StreamParts, String> {
    Err("Unix sockets aren't available on this platform; connect with { host, port }".into())
}
