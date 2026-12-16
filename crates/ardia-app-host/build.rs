fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => {
            println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
            println!("cargo:rustc-link-arg=-Wl,-weak_framework,Translation");
        }
        #[cfg(windows)]
        Ok("windows") => {
            println!("cargo:rerun-if-changed=resources/app-host.rc");
            println!("cargo:rerun-if-changed=resources/app-host.manifest.xml");
            embed_resource::compile_for_cdylib(
                "resources/app-host.rc",
                embed_resource::ParamsIncludeDirs(["resources"]),
            )
            .manifest_required()
            .expect("the app library's Common Controls manifest compiles");
        }
        _ => {}
    }
}
