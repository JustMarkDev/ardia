pub fn back_on_tab(
    user_in: bool,
    window: Option<usize>,
    key: Option<usize>,
    owner: impl Fn(usize) -> Option<usize>,
) -> bool {
    let Some(window) = window.filter(|_| user_in) else {
        return false;
    };
    std::iter::successors(key, |&key| owner(key)).any(|key| key == window)
}
