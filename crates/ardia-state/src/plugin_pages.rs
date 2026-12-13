fn valid_component(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub fn valid_key(key: &str) -> bool {
    key.split_once('/')
        .is_some_and(|(owner, name)| valid_component(owner) && valid_component(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_keys_are_exact_and_bounded() {
        assert!(valid_key("agent-spaces/task-2"));
        assert!(valid_key(&format!("{0}/{0}", "1".repeat(64))));
        assert!(!valid_key(&format!("a/{}", "x".repeat(65))));
        for invalid in [
            "", "host", "/page", "a/", "a/b/c", "a/../b", "a/%2fb", "A/home", "a/?", "a/b#c",
            "a/-", "a/a.b",
        ] {
            assert!(!valid_key(invalid), "{invalid}");
        }
    }
}
