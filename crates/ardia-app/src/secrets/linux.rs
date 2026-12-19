use crate::os_secrets::secret_service::{self, CONNECTED_ACCOUNTS};
use crate::secrets::SecretRead;

pub fn read(account: &str) -> SecretRead {
    match secret_service::lookup(&CONNECTED_ACCOUNTS, account) {
        Ok(Some(bytes)) => match std::str::from_utf8(&bytes) {
            Ok(value) if !value.is_empty() => SecretRead::Found(value.to_owned()),
            Ok(_) => SecretRead::Missing,
            Err(_) => SecretRead::Error,
        },
        Ok(None) => SecretRead::Missing,
        Err(failure) => {
            log::warn!("[secrets] a connected account couldn't be read: {failure}");
            SecretRead::Error
        }
    }
}

pub fn set(account: &str, secret: &str) -> bool {
    secret_service::store(&CONNECTED_ACCOUNTS, account, secret.as_bytes())
        .inspect_err(|failure| {
            log::warn!("[secrets] a connected account couldn't be saved: {failure}")
        })
        .is_ok()
}

pub fn delete(account: &str) -> bool {
    secret_service::clear(&CONNECTED_ACCOUNTS, account)
        .inspect_err(|failure| {
            log::warn!("[secrets] a connected account couldn't be removed: {failure}")
        })
        .is_ok()
}
