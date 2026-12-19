use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};

use crate::secrets::{KEYCHAIN_SERVICE, SecretRead};

const NOT_FOUND: i32 = -25300;

pub fn read(account: &str) -> SecretRead {
    match get_generic_password(KEYCHAIN_SERVICE, account) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(value) if !value.is_empty() => SecretRead::Found(value),
            Ok(_) => SecretRead::Missing,
            Err(_) => SecretRead::Error,
        },
        Err(e) if e.code() == NOT_FOUND => SecretRead::Missing,
        Err(_) => SecretRead::Error,
    }
}

pub fn set(account: &str, secret: &str) -> bool {
    set_generic_password(KEYCHAIN_SERVICE, account, secret.as_bytes()).is_ok()
}

pub fn delete(account: &str) -> bool {
    match delete_generic_password(KEYCHAIN_SERVICE, account) {
        Ok(()) => true,
        Err(e) => e.code() == NOT_FOUND,
    }
}
