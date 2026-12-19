pub fn country_name(code: &str) -> String {
    code.to_owned()
}

pub fn current_region() -> Option<String> {
    None
}

pub fn region_code(value: &str, _shown: &str) -> Option<String> {
    (value.len() == 2).then(|| value.to_uppercase())
}
