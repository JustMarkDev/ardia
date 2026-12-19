#[cfg(all(test, feature = "external-cmaps", not(feature = "embed-cmaps")))]
mod tests {
    use crate::{CMap, CMapName, install_embedded_bundle, load_embedded};

    #[test]
    fn the_bundle_installs_from_its_asset_and_loads() {
        assert!(!install_embedded_bundle(b"not a bundle"));
        assert!(install_embedded_bundle(include_bytes!("../../assets/cmaps.brotli")));
        let data = load_embedded(CMapName::H).expect("the H cmap after installing the bundle");
        assert!(CMap::parse(data, load_embedded).is_some());
    }
}