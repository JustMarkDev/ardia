#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PackageSource {
    Listed,
    Bundled,
    Store,
}

pub(super) fn package_sources(
    has_listed_path: bool,
    bundled_blocker: bool,
) -> impl Iterator<Item = PackageSource> {
    [
        has_listed_path.then_some(PackageSource::Listed),
        bundled_blocker.then_some(PackageSource::Bundled),
        Some(PackageSource::Store),
    ]
    .into_iter()
    .flatten()
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn the_bundled_blocker_folder_is_read_before_the_store_and_only_for_the_blocker() {
    let has_listed_path: bool = kani::any();
    let bundled_blocker: bool = kani::any();
    let mut sources = package_sources(has_listed_path, bundled_blocker);
    let first = sources.next();
    let second = sources.next();
    let third = sources.next();
    assert!(sources.next().is_none());
    let order = [first, second, third];
    let position = |wanted: PackageSource| order.iter().position(|seen| *seen == Some(wanted));
    assert!(position(PackageSource::Store).is_some());
    assert_eq!(position(PackageSource::Listed).is_some(), has_listed_path);
    assert_eq!(position(PackageSource::Bundled).is_some(), bundled_blocker);
    if has_listed_path {
        assert_eq!(first, Some(PackageSource::Listed));
    }
    if let Some(bundled) = position(PackageSource::Bundled) {
        assert!(bundled < position(PackageSource::Store).unwrap());
    }
}
