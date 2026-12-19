fn looks_like_url(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    ["http://", "https://", "file://", "about:", "ardia://"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

pub(super) fn open_url_arg(arg: &str) -> Option<String> {
    if looks_like_url(arg) {
        return Some(arg.to_owned());
    }
    ardia_state::omnibox::local_file::file_url_of_path(arg)
}
