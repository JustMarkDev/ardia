fn is_windows_absolute_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        return true;
    }
    if let Some(rest) = path.strip_prefix(r"\\") {
        let mut parts = rest.split(['\\', '/']);
        let Some(host) = parts.next() else {
            return false;
        };
        if host.is_empty() || host == "." {
            return false;
        }
        return parts.any(|segment| !segment.is_empty());
    }
    false
}

fn strip_windows_verbatim(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() > 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\'
        {
            return rest;
        }
    }
    path
}

const WINDOWS_RUN_COMMAND_MAX_UTF16: usize = 260;

pub(super) fn windows_run_command(exe: &str) -> Option<String> {
    if exe.is_empty()
        || !is_windows_absolute_path(exe)
        || exe.ends_with('\\')
        || exe.ends_with('/')
        || exe.contains('"')
        || exe.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return None;
    }
    let command = format!("\"{exe}\"");
    if command.encode_utf16().count() > WINDOWS_RUN_COMMAND_MAX_UTF16 {
        return None;
    }
    Some(command)
}

fn windows_parse_run_executable(stored: &str) -> Option<&str> {
    let trimmed = stored.trim_matches([' ', '\t']);
    if trimmed.is_empty() || trimmed.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let (exe, tail) = rest.split_once('"')?;
        if exe.is_empty() || !tail.trim_matches([' ', '\t']).is_empty() {
            return None;
        }
        Some(exe)
    } else if trimmed.contains('"') {
        None
    } else {
        Some(trimmed)
    }
}

pub(super) fn windows_run_value_matches(stored: &str, exe: &str) -> bool {
    if stored.encode_utf16().count() > WINDOWS_RUN_COMMAND_MAX_UTF16 {
        return false;
    }
    if windows_run_command(exe).is_none() {
        return false;
    }
    let Some(parsed) = windows_parse_run_executable(stored) else {
        return false;
    };
    strip_windows_verbatim(parsed).eq_ignore_ascii_case(strip_windows_verbatim(exe))
}

pub(super) fn windows_startup_approved_disabled(bytes: &[u8]) -> bool {
    bytes.first().is_some_and(|first| (first & 1) != 0)
}
