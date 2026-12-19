use crate::os_secrets::sealed_folder::CONNECTED_ACCOUNTS;
use crate::secrets::SecretRead;

fn folder() -> crate::os_secrets::sealed_folder::SealedFolder {
    crate::os_secrets::real_folder(CONNECTED_ACCOUNTS)
}

pub fn read(account: &str) -> SecretRead {
    match folder().load(account) {
        Ok(Some(bytes)) => match std::str::from_utf8(&bytes) {
            Ok(value) if !value.is_empty() => SecretRead::Found(value.to_owned()),
            Ok(_) => SecretRead::Missing,
            Err(_) => SecretRead::Error,
        },
        Ok(None) => SecretRead::Missing,
        Err(problem) => {
            log::warn!("[secrets] a connected account couldn't be read: {problem}");
            SecretRead::Error
        }
    }
}

pub fn set(account: &str, secret: &str) -> bool {
    folder()
        .save(account, secret.as_bytes())
        .inspect_err(|problem| {
            log::warn!("[secrets] a connected account couldn't be saved: {problem}")
        })
        .is_ok()
}

pub fn delete(account: &str) -> bool {
    folder()
        .delete(account)
        .inspect_err(|problem| {
            log::warn!("[secrets] a connected account couldn't be removed: {problem}")
        })
        .is_ok()
}
