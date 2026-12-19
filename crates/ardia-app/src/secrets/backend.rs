use crate::secrets::SecretRead;

pub fn read(_account: &str) -> SecretRead {
    SecretRead::Missing
}

pub fn set(_account: &str, _secret: &str) -> bool {
    false
}

pub fn delete(_account: &str) -> bool {
    false
}
