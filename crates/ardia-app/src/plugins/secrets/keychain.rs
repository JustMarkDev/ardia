pub const INDEX_UNREADABLE: &str = "Secrets aren't available here.";

pub fn leftover(_plugin: &str, _count: usize) -> String {
    "Secrets aren't available here.".into()
}

pub fn get(_: &str) -> Result<Option<String>, String> {
    Err("Secrets aren't available here.".into())
}

pub fn set(_: &str, _: &str) -> Result<(), String> {
    Err("Secrets aren't available here.".into())
}

pub fn delete(_: &str) -> Result<(), String> {
    Err("Secrets aren't available here.".into())
}
