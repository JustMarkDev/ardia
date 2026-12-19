#[cfg(windows)]
pub mod dpapi;
#[cfg(any(windows, test))]
pub mod sealed_folder;

#[cfg(windows)]
pub fn real_data_dir() -> std::path::PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|home| !home.is_empty())
        .map(std::path::PathBuf::from);
    crate::cli::default_data_dir(home.as_deref(), &|name| std::env::var(name).ok())
}

#[cfg(windows)]
pub fn real_folder(layout: sealed_folder::Layout) -> sealed_folder::SealedFolder {
    sealed_folder::SealedFolder::new(&real_data_dir(), layout, false, Box::new(dpapi::Dpapi))
}
