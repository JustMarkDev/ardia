use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const LINUX_LAUNCHER_NAME: &str = "ardia-launch";
const LINUX_EXEC_RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`=";
const LINUX_EXEC_QUOTED_ESCAPES: &str = "\"`$\\";

fn is_posix_absolute(path: &OsStr) -> bool {
    path.as_encoded_bytes().starts_with(b"/")
}

pub(super) fn linux_is_flatpak(flatpak_id: Option<&OsStr>, flatpak_info_exists: bool) -> bool {
    flatpak_info_exists || flatpak_id.is_some_and(|id| !id.is_empty())
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
    }
}

pub(super) fn linux_login_executable(
    appimage: Option<&OsStr>,
    current_exe: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(appimage) = appimage.filter(|path| !path.is_empty() && is_posix_absolute(path)) {
        return Some(PathBuf::from(appimage));
    }
    let exe = current_exe?;
    if let Some(launcher) = exe.parent().map(|dir| dir.join(LINUX_LAUNCHER_NAME))
        && is_executable_file(&launcher)
    {
        return Some(launcher);
    }
    Some(exe.to_path_buf())
}

pub(super) fn linux_autostart_dir(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(config) = xdg_config_home.filter(|dir| !dir.is_empty() && is_posix_absolute(dir)) {
        return Some(PathBuf::from(config).join("autostart"));
    }
    let home = home.filter(|dir| !dir.is_empty() && is_posix_absolute(dir))?;
    Some(PathBuf::from(home).join(".config").join("autostart"))
}

pub(super) fn linux_escape_exec(path: &str) -> Option<String> {
    if path.is_empty()
        || !path.starts_with('/')
        || path.contains('=')
        || path.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return None;
    }
    let mut argument = String::with_capacity(path.len());
    for ch in path.chars() {
        if ch == '%' {
            argument.push_str("%%");
        } else {
            argument.push(ch);
        }
    }
    if !path.chars().any(|ch| LINUX_EXEC_RESERVED.contains(ch)) {
        return Some(argument);
    }
    let mut quoted = String::with_capacity(argument.len() + 2);
    quoted.push('"');
    for ch in argument.chars() {
        if LINUX_EXEC_QUOTED_ESCAPES.contains(ch) {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    let mut escaped = String::with_capacity(quoted.len());
    for ch in quoted.chars() {
        if ch == '\\' {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    Some(escaped)
}

fn unescape_desktop_string(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next()? {
                's' => out.push(' '),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                _ => return None,
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

fn unescape_exec_field_codes(token: &str) -> Option<String> {
    let mut out = String::with_capacity(token.len());
    let mut chars = token.chars();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            if chars.next() != Some('%') {
                return None;
            }
            out.push('%');
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

pub(super) fn linux_parse_exec_executable(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return None;
    }
    let unescaped = unescape_desktop_string(raw)?;
    let trimmed = unescaped.trim_matches([' ', '\t']);
    if trimmed.is_empty() {
        return None;
    }
    let (token, tail) = if let Some(rest) = trimmed.strip_prefix('"') {
        let mut token = String::with_capacity(rest.len());
        let mut chars = rest.chars();
        let mut closed = false;
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => {
                    let esc = chars.next()?;
                    if !LINUX_EXEC_QUOTED_ESCAPES.contains(esc) {
                        return None;
                    }
                    token.push(esc);
                }
                '"' => {
                    closed = true;
                    break;
                }
                _ => token.push(ch),
            }
        }
        if !closed {
            return None;
        }
        let tail = chars.as_str();
        if !tail.is_empty() && !tail.starts_with([' ', '\t']) {
            return None;
        }
        (token, tail)
    } else {
        let split = trimmed.find([' ', '\t']).unwrap_or(trimmed.len());
        let token = &trimmed[..split];
        if token.chars().any(|ch| LINUX_EXEC_RESERVED.contains(ch)) {
            return None;
        }
        (token.to_owned(), &trimmed[split..])
    };
    if !tail
        .split([' ', '\t'])
        .all(|arg| arg.is_empty() || matches!(arg, "%u" | "%U" | "%f" | "%F"))
    {
        return None;
    }
    let exe = unescape_exec_field_codes(&token)?;
    if exe.is_empty()
        || !exe.starts_with('/')
        || exe.contains('=')
        || exe.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return None;
    }
    Some(exe)
}

#[cfg(unix)]
mod autostart_fs {
    use std::fs::{File, OpenOptions};
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{is_executable_file, linux_escape_exec, linux_parse_exec_executable};
    use crate::system_probe::LoginItem;

    static LINUX_AUTOSTART_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
    pub(in crate::system_probe) const LINUX_AUTOSTART_FILE: &str = "ardia.desktop";
    const MAX_DESKTOP_ENTRY_BYTES: u64 = 64 * 1024;

    fn linux_autostart_entry(exe: &Path) -> Option<String> {
        let raw = exe.to_str()?;
        let exec = linux_escape_exec(raw)?;
        Some(format!(
            "[Desktop Entry]\nType=Application\nName=Ardia\nExec={exec}\nIcon=ardia\nTerminal=false\nStartupNotify=false\nX-GNOME-Autostart-enabled=true\n"
        ))
    }

    fn linux_paths_match(actual: &Path, expected: &Path) -> bool {
        let (Ok(left), Ok(right)) = (
            std::fs::canonicalize(actual),
            std::fs::canonicalize(expected),
        ) else {
            return false;
        };
        left == right && is_executable_file(&left)
    }

    fn linux_autostart_enabled(text: &str, expected_exe: &Path) -> bool {
        if text.len() as u64 > MAX_DESKTOP_ENTRY_BYTES || text.contains('\0') {
            return false;
        }
        let mut seen_entry = false;
        let mut in_entry = false;
        let mut is_application = false;
        let mut exec: Option<String> = None;
        let mut hidden = false;
        let mut gnome_disabled = false;
        for raw_line in text.split('\n') {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let content = line.trim_matches([' ', '\t']);
            if content.is_empty() || content.starts_with('#') {
                continue;
            }
            if content.starts_with('[') {
                if !content.ends_with(']') {
                    return false;
                }
                let group = &content[1..content.len() - 1];
                let entry = group == "Desktop Entry";
                if entry && seen_entry {
                    return false;
                }
                in_entry = entry;
                seen_entry |= entry;
                continue;
            }
            if !in_entry {
                if !seen_entry {
                    return false;
                }
                continue;
            }
            let Some((raw_key, raw_value)) = line.split_once('=') else {
                return false;
            };
            let key = raw_key.trim_matches([' ', '\t']);
            if key.is_empty() || key.contains('[') {
                continue;
            }
            let value = raw_value.trim_matches([' ', '\t']);
            match key {
                "Type" => is_application = value == "Application",
                "Exec" => exec = linux_parse_exec_executable(value),
                "Hidden" => hidden = value.eq_ignore_ascii_case("true"),
                "X-GNOME-Autostart-enabled" => {
                    gnome_disabled = value.eq_ignore_ascii_case("false");
                }
                _ => {}
            }
        }
        seen_entry
            && is_application
            && !hidden
            && !gnome_disabled
            && exec
                .as_deref()
                .is_some_and(|path| linux_paths_match(Path::new(path), expected_exe))
    }

    fn read_desktop_entry(path: &Path) -> Option<String> {
        let mut options = OpenOptions::new();
        options.read(true).custom_flags(libc::O_NONBLOCK);
        let file = options.open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_DESKTOP_ENTRY_BYTES {
            return None;
        }
        let mut buf = Vec::new();
        file.take(MAX_DESKTOP_ENTRY_BYTES + 1)
            .read_to_end(&mut buf)
            .ok()?;
        if buf.len() as u64 > MAX_DESKTOP_ENTRY_BYTES {
            return None;
        }
        String::from_utf8(buf).ok()
    }

    pub(in crate::system_probe) fn linux_login_item_in(
        autostart_dir: &Path,
        expected_exe: &Path,
    ) -> LoginItem {
        if expected_exe.to_str().and_then(linux_escape_exec).is_none() {
            return LoginItem::NotFound;
        }
        let path = autostart_dir.join(LINUX_AUTOSTART_FILE);
        match read_desktop_entry(&path) {
            Some(text) if linux_autostart_enabled(&text, expected_exe) => LoginItem::Enabled,
            _ => LoginItem::NotRegistered,
        }
    }

    fn create_temp_autostart_file(autostart_dir: &Path) -> Option<(PathBuf, File)> {
        let pid = std::process::id();
        for _ in 0..16 {
            let seq = LINUX_AUTOSTART_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = autostart_dir.join(format!(".{LINUX_AUTOSTART_FILE}.{pid}.{seq}.tmp"));
            let mut options = OpenOptions::new();
            options
                .write(true)
                .create_new(true)
                .mode(0o644)
                .custom_flags(libc::O_NOFOLLOW);
            match options.open(&path) {
                Ok(file) => return Some((path, file)),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    log::warn!("open-at-login: couldn't create staging desktop entry: {err}");
                    return None;
                }
            }
        }
        log::warn!("open-at-login: couldn't allocate a unique staging desktop entry");
        None
    }

    pub(in crate::system_probe) fn linux_set_open_at_login_in(
        autostart_dir: &Path,
        exe: &Path,
        on: bool,
    ) -> bool {
        let target = autostart_dir.join(LINUX_AUTOSTART_FILE);
        if !on {
            return match std::fs::remove_file(&target) {
                Ok(()) => true,
                Err(err) if err.kind() == ErrorKind::NotFound => true,
                Err(err) => {
                    log::warn!("open-at-login: couldn't remove desktop entry: {err}");
                    false
                }
            };
        }
        let Ok(resolved_exe) = std::fs::canonicalize(exe) else {
            log::warn!("open-at-login: refusing nonexistent executable path for desktop entry");
            return false;
        };
        if !is_executable_file(&resolved_exe) {
            log::warn!("open-at-login: refusing non-executable path for desktop entry");
            return false;
        }
        let Some(contents) = linux_autostart_entry(exe) else {
            log::warn!("open-at-login: refusing invalid executable path for desktop entry");
            return false;
        };
        if let Err(err) = std::fs::create_dir_all(autostart_dir) {
            log::warn!("open-at-login: couldn't create autostart folder: {err}");
            return false;
        }
        let Some((staging, mut file)) = create_temp_autostart_file(autostart_dir) else {
            return false;
        };
        let written = file
            .write_all(contents.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(err) = written {
            let _ = std::fs::remove_file(&staging);
            log::warn!("open-at-login: couldn't write desktop entry: {err}");
            return false;
        }
        if let Err(err) = std::fs::rename(&staging, &target) {
            let _ = std::fs::remove_file(&staging);
            log::warn!("open-at-login: couldn't install desktop entry: {err}");
            return false;
        }
        true
    }
}

#[cfg(all(test, unix))]
pub(super) use autostart_fs::LINUX_AUTOSTART_FILE;
#[cfg(unix)]
pub(super) use autostart_fs::{linux_login_item_in, linux_set_open_at_login_in};

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use super::{
        linux_autostart_dir, linux_is_flatpak, linux_login_executable, linux_login_item_in,
        linux_set_open_at_login_in,
    };
    use crate::system_probe::{LoginItem, is_login_item_isolated};

    pub fn is_flatpak() -> bool {
        static IN_FLATPAK: OnceLock<bool> = OnceLock::new();
        *IN_FLATPAK.get_or_init(|| {
            linux_is_flatpak(
                std::env::var_os("FLATPAK_ID").as_deref(),
                Path::new("/.flatpak-info").exists(),
            )
        })
    }

    fn autostart_dir() -> Option<PathBuf> {
        let xdg = std::env::var_os("XDG_CONFIG_HOME");
        let home = std::env::var_os("HOME");
        linux_autostart_dir(xdg.as_deref(), home.as_deref())
    }

    fn resolved_executable() -> Option<PathBuf> {
        let appimage = std::env::var_os("APPIMAGE");
        let current = std::env::current_exe().ok();
        linux_login_executable(appimage.as_deref(), current.as_deref())
    }

    pub fn login_item() -> LoginItem {
        if is_login_item_isolated() || is_flatpak() {
            return LoginItem::NotRegistered;
        }
        let Some(dir) = autostart_dir() else {
            return LoginItem::NotRegistered;
        };
        let Some(exe) = resolved_executable() else {
            return LoginItem::NotFound;
        };
        linux_login_item_in(&dir, &exe)
    }

    pub fn set_open_at_login(on: bool) -> bool {
        if is_flatpak() {
            log::info!("open-at-login: unsupported inside Flatpak");
            return false;
        }
        if is_login_item_isolated() {
            log::info!("open-at-login: refused in a scratch data-dir instance");
            return false;
        }
        let Some(dir) = autostart_dir() else {
            log::warn!("open-at-login: no XDG_CONFIG_HOME or HOME available");
            return false;
        };
        if !on {
            return linux_set_open_at_login_in(&dir, Path::new(""), false);
        }
        let Some(exe) = resolved_executable() else {
            log::warn!("open-at-login: couldn't resolve current executable");
            return false;
        };
        linux_set_open_at_login_in(&dir, &exe, true)
    }
}

#[cfg(target_os = "linux")]
pub use linux::{is_flatpak, login_item, set_open_at_login};
