use zeroize::Zeroizing;

use crate::drive::oauth::{PlatformRefreshTokenStore, RefreshTokenStore};

impl RefreshTokenStore for PlatformRefreshTokenStore {
    fn load(&self, service: &str, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        security_framework::passwords::get_generic_password(service, account)
            .ok()
            .map(Zeroizing::new)
    }

    fn save(&self, service: &str, account: &str, value: &[u8]) -> bool {
        security_framework::passwords::set_generic_password(service, account, value).is_ok()
    }

    fn delete(&self, service: &str, account: &str) -> bool {
        match security_framework::passwords::delete_generic_password(service, account) {
            Ok(()) => true,
            Err(error) => error.code() == -25300,
        }
    }
}
