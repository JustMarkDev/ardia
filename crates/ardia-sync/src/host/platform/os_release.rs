pub(crate) fn parse_linux_os_release(contents: &str) -> Option<String> {
    let mut name = None;
    for line in contents.lines() {
        let Some((key, raw)) = line.trim().split_once('=') else {
            continue;
        };
        let value = raw.trim().trim_matches('"').trim_matches('\'').trim();
        if value.is_empty() {
            continue;
        }
        if key == "PRETTY_NAME" {
            return Some(format_linux_os_label(value));
        }
        if key == "NAME" && name.is_none() {
            name = Some(format_linux_os_label(value));
        }
    }
    name
}

pub(crate) fn format_linux_os_label(distro: &str) -> String {
    if distro.to_ascii_lowercase().starts_with("linux") {
        distro.to_owned()
    } else {
        format!("Linux ({distro})")
    }
}
