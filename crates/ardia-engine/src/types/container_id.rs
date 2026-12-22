pub const MAX_CONTAINER_ID_BYTES: usize = 128;

pub fn valid_container_id(container: &str) -> bool {
    !container.is_empty()
        && container.len() <= MAX_CONTAINER_ID_BYTES
        && !container.chars().any(char::is_control)
}
