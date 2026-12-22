use std::path::{Path, PathBuf};

use ardia_ui::host_data::ImportSidebar;

use super::{BROWSERS, Platform, windows_data_path, windows_roaming_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
    Safari,
    Arc,
}

#[derive(Clone, Copy, Debug)]
pub struct BrowserDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub family: Family,
    pub bundle_ids: &'static [&'static str],
    pub data_path: Option<&'static str>,
    pub linux_path: Option<&'static str>,
    pub keychain: Option<(&'static str, &'static str)>,
    pub root_is_profile: bool,
    pub sidebar: ImportSidebar,
}

impl BrowserDefinition {
    pub fn is_chromium_based(&self) -> bool {
        matches!(self.family, Family::Chromium | Family::Arc)
    }

    pub fn keychain_items(&self) -> Vec<(String, String)> {
        let Some((service, account)) = self.keychain else {
            return Vec::new();
        };
        let mut items = vec![(service.to_owned(), account.to_owned())];
        if self.is_chromium_based()
            && service == format!("{account} Safe Storage")
            && self.name != account
        {
            items.push((format!("{} Safe Storage", self.name), self.name.to_owned()));
        }
        items
    }

    pub(super) fn data_dir(&self, home: &Path) -> Option<PathBuf> {
        self.data_dir_in(&Places::current(home))
    }

    pub fn data_dir_in(&self, places: &Places) -> Option<PathBuf> {
        match places.platform {
            Platform::Mac => Some(
                places
                    .home
                    .join("Library/Application Support")
                    .join(self.data_path?),
            ),
            Platform::Windows => match self.family {
                Family::Firefox => Some(
                    places
                        .roaming_app_data()
                        .join(windows_roaming_path(self.id)?),
                ),
                Family::Arc | Family::Chromium | Family::Safari => {
                    let local = places.local_app_data();
                    windows_store_package(self.id)
                        .and_then(|package| windows_package_folder(&local, package))
                        .map(|folder| folder.join("User Data"))
                        .or_else(|| Some(local.join(windows_data_path(self.id)?)))
                }
            },
            Platform::Linux => Some(places.home.join(self.linux_path?)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    pub platform: Platform,
    pub home: PathBuf,
    pub local: Option<PathBuf>,
    pub roaming: Option<PathBuf>,
}

impl Places {
    pub fn on(platform: Platform, home: &Path) -> Self {
        Places {
            platform,
            home: home.to_path_buf(),
            local: None,
            roaming: None,
        }
    }

    pub fn current(home: &Path) -> Self {
        Places {
            local: configured_app_data("LOCALAPPDATA"),
            roaming: configured_app_data("APPDATA"),
            ..Places::on(Platform::current(), home)
        }
    }

    fn local_app_data(&self) -> PathBuf {
        self.local
            .clone()
            .unwrap_or_else(|| self.home.join("AppData/Local"))
    }

    fn roaming_app_data(&self) -> PathBuf {
        self.roaming
            .clone()
            .unwrap_or_else(|| self.home.join("AppData/Roaming"))
    }
}

pub const ARC_PACKAGE_PREFIX: &str = "thebrowsercompany.arc_";
pub const ARC_PACKAGE_FOLDER: &str = "LocalCache/Local/Arc";
pub const DIA_PACKAGE_PREFIX: &str = "thebrowsercompany.dia_";
pub const DIA_PACKAGE_FOLDER: &str = "LocalCache/Local/Dia";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsStorePackage {
    pub prefix: &'static str,
    pub folder: &'static str,
}

pub const ARC_PACKAGE: WindowsStorePackage = WindowsStorePackage {
    prefix: ARC_PACKAGE_PREFIX,
    folder: ARC_PACKAGE_FOLDER,
};

pub const DIA_PACKAGE: WindowsStorePackage = WindowsStorePackage {
    prefix: DIA_PACKAGE_PREFIX,
    folder: DIA_PACKAGE_FOLDER,
};

pub fn windows_store_package(id: &str) -> Option<WindowsStorePackage> {
    match id {
        "arc" => Some(ARC_PACKAGE),
        "dia" => Some(DIA_PACKAGE),
        _ => None,
    }
}

pub(super) fn windows_package_folder(
    local: &Path,
    package: WindowsStorePackage,
) -> Option<PathBuf> {
    let packages = local.join("Packages");
    let real_packages = packages.canonicalize().ok()?;
    let mut folders: Vec<(PathBuf, PathBuf)> = std::fs::read_dir(&packages)
        .ok()?
        .flatten()
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && entry
                    .file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with(package.prefix)
        })
        .filter_map(|entry| {
            let real_package = entry.path().canonicalize().ok()?;
            let folder = entry.path().join(package.folder);
            (real_package.parent() == Some(real_packages.as_path())
                && resolves_inside(&folder, &real_package))
            .then_some((folder, real_package))
        })
        .collect();
    folders.sort();
    let holds = |(folder, package): &&(PathBuf, PathBuf), name: &str| {
        resolves_inside(&folder.join(name), package)
    };
    let sidebar = crate::import_readers::arc_sidebar::SIDEBAR_FILE;
    folders
        .iter()
        .find(|found| found.0.join("User Data").is_dir() && holds(found, "User Data"))
        .or_else(|| {
            folders.iter().find(|found| {
                std::fs::symlink_metadata(found.0.join("User Data")).is_err()
                    && holds(found, sidebar)
            })
        })
        .map(|(folder, _)| folder.clone())
}

fn resolves_inside(path: &Path, real_root: &Path) -> bool {
    path.canonicalize()
        .is_ok_and(|real| real.starts_with(real_root) && real != real_root)
}

pub fn arc_folder_of(user_data: &Path) -> Option<&Path> {
    user_data.parent()
}

pub fn arc_folder(places: &Places) -> Option<PathBuf> {
    let user_data = definition("arc")?.data_dir_in(places)?;
    arc_folder_of(&user_data).map(Path::to_path_buf)
}

pub fn user_data_of_profile<'a>(path: &'a Path, id: &str) -> Option<&'a Path> {
    let id = Path::new(id);
    let depth = id
        .components()
        .filter(|part| matches!(part, std::path::Component::Normal(_)))
        .count();
    (depth == 0 || path.ends_with(id))
        .then(|| path.ancestors().nth(depth))
        .flatten()
}

fn configured_app_data(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

pub fn user_home() -> Option<PathBuf> {
    std::env::var_os(match Platform::current() {
        Platform::Windows => "USERPROFILE",
        Platform::Mac | Platform::Linux => "HOME",
    })
    .or_else(|| std::env::var_os("HOME"))
    .filter(|home| !home.is_empty())
    .map(PathBuf::from)
}

pub fn browser_data_dir(id: &str) -> Option<PathBuf> {
    definition(id)?.data_dir(&user_home()?)
}

pub fn definition(id: &str) -> Option<&'static BrowserDefinition> {
    BROWSERS.iter().find(|d| d.id == id)
}
