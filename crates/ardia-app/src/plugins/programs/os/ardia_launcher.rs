use std::io::Read;
use std::path::{Path, PathBuf};

const LAUNCH_SCRIPT: &str = "ardia-launch";
const BROWSER: &str = "ardia";
const RUNTIME: &str = "lib/ardia";
const STUB_LIMIT: u64 = 4096;
const INSTALLED_STUB_START: &str = "#!/usr/bin/env sh\nexec \"";
const INSTALLED_STUB_END: &str = "/lib/ardia/ardia-launch\" \"$@\"\n";
const PACKAGED_STUB: &str = "#!/usr/bin/env sh\nardia_bin_dir=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nexec \"$ardia_bin_dir/../lib/ardia/ardia-launch\" \"$@\"\n";

pub fn is_ardia_launcher(path: &Path) -> bool {
    launch_script(path).is_some()
}

pub fn installed_launcher(browser: &Path) -> Option<PathBuf> {
    let runtime = browser.parent()?;
    if browser.file_name()? != BROWSER || !runtime.ends_with(RUNTIME) {
        return None;
    }
    let prefix = runtime.parent()?.parent()?;
    if prefix.join("AppRun").is_symlink() || Path::new("/.flatpak-info").is_file() {
        return None;
    }
    let entry = prefix.join("bin/ardia");
    let launcher = launch_script(&entry)?;
    (launcher.parent()? == runtime).then_some(launcher)
}

pub fn launch_script(path: &Path) -> Option<PathBuf> {
    if path.file_name()? != BROWSER {
        return None;
    }
    runtime_script(path).or_else(|| runtime_script(&stub_target(path)?))
}

fn runtime_script(path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    let runtime = real.parent()?;
    (real.file_name()? == LAUNCH_SCRIPT
        && real.is_file()
        && runtime.ends_with(RUNTIME)
        && runtime.join(BROWSER).is_file())
    .then_some(real)
}

fn stub_target(path: &Path) -> Option<PathBuf> {
    let text = small_text(path)?;
    if text == PACKAGED_STUB {
        return Some(path.parent()?.join("..").join(RUNTIME).join(LAUNCH_SCRIPT));
    }
    let prefix = text
        .strip_prefix(INSTALLED_STUB_START)?
        .strip_suffix(INSTALLED_STUB_END)?;
    is_install_prefix(prefix).then(|| Path::new(prefix).join(RUNTIME).join(LAUNCH_SCRIPT))
}

fn is_install_prefix(prefix: &str) -> bool {
    prefix.starts_with('/')
        && prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._/+-".contains(&byte))
}

fn small_text(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > STUB_LIMIT {
        return None;
    }
    let mut text = String::new();
    file.take(STUB_LIMIT + 1).read_to_string(&mut text).ok()?;
    Some(text)
}

#[cfg(test)]
pub mod fixtures {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use super::{INSTALLED_STUB_END, INSTALLED_STUB_START, PACKAGED_STUB};

    pub fn executable(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub fn runtime(prefix: &Path) -> PathBuf {
        let runtime = prefix.join("lib/ardia");
        executable(&runtime.join("ardia"), "browser");
        executable(&runtime.join("ardia-launch"), "#!/usr/bin/env bash\n");
        runtime.join("ardia-launch")
    }

    pub fn installed_stub(prefix: &Path) -> String {
        format!(
            "{INSTALLED_STUB_START}{}{INSTALLED_STUB_END}",
            prefix.display()
        )
    }

    pub fn packaged_stub() -> &'static str {
        PACKAGED_STUB
    }
}

#[cfg(test)]
mod tests;
