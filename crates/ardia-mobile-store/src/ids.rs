use uuid::Uuid;

#[must_use]
pub fn new_tab_id() -> String {
    Uuid::new_v4()
        .hyphenated()
        .encode_upper(&mut Uuid::encode_buffer())
        .to_owned()
}

#[must_use]
pub fn new_id() -> String {
    Uuid::new_v4().hyphenated().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_ids_are_uppercase_v4_uuids_and_unique() {
        let a = new_tab_id();
        let b = new_tab_id();
        assert_ne!(a, b);
        let parsed = Uuid::parse_str(&a).unwrap();
        assert_eq!(parsed.get_version_num(), 4);
        assert_eq!(a, a.to_uppercase());
    }
}
