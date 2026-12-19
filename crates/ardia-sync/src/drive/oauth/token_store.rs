use zeroize::Zeroizing;

use crate::drive::oauth::{PlatformRefreshTokenStore, RefreshTokenStore};

impl RefreshTokenStore for PlatformRefreshTokenStore {
    fn load(&self, _: &str, _: &str) -> Option<Zeroizing<Vec<u8>>> {
        None
    }

    fn save(&self, _: &str, _: &str, _: &[u8]) -> bool {
        false
    }

    fn delete(&self, _: &str, _: &str) -> bool {
        false
    }
}
