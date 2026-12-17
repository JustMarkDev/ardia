use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn swift_sources(dir: &Path) -> Vec<PathBuf> {
    let mut sources: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "swift"))
                .collect()
        })
        .unwrap_or_default();
    sources.sort();
    sources
}

struct SwiftModule {
    directory: &'static str,
    module: &'static str,
    library: &'static str,
    cfg: &'static str,
    env: &'static str,
    weak_frameworks: &'static [&'static str],
    failure: &'static str,
}

fn modules() -> Vec<SwiftModule> {
    vec![
        SwiftModule {
            directory: "swift/translate",
            module: "ArdiaTranslate",
            library: "ardia_translate",
            cfg: "translate_shim",
            env: "ARDIA_TRANSLATE_DYLIB",
            weak_frameworks: &["Translation"],
            failure: "swiftc couldn't build the translation shim, so page translation is off",
        },
        SwiftModule {
            directory: "swift/popovers",
            module: "ArdiaPopovers",
            library: "ardia_popovers",
            cfg: "popover_shim",
            env: "ARDIA_POPOVERS_DYLIB",
            weak_frameworks: &[],
            failure: "swiftc couldn't build the native popovers, so they fall back to the built-in panels",
        },
    ]
}

fn dylib_name(module: &SwiftModule) -> String {
    format!("lib{}.dylib", module.library)
}

fn link_flags(module: &SwiftModule) -> Vec<String> {
    let install_name = format!("@rpath/{}", dylib_name(module));
    let mut flags = vec!["-install_name", install_name.as_str()];
    for framework in module.weak_frameworks {
        flags.extend(["-weak_framework", framework]);
    }
    flags
        .iter()
        .flat_map(|flag| ["-Xlinker".to_owned(), (*flag).to_owned()])
        .collect()
}

fn profile_dir(out_dir: &str) -> Option<&Path> {
    Path::new(out_dir)
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
}

fn beside_binary(module: &SwiftModule, out_dir: &str, library: &Path) {
    let Some(profile) = profile_dir(out_dir) else {
        return;
    };
    if let Err(problem) = std::fs::copy(library, profile.join(dylib_name(module))) {
        println!(
            "cargo:warning={} didn't reach {}: {problem}",
            dylib_name(module),
            profile.display()
        );
    }
}

fn drop_stale(module: &SwiftModule, out_dir: &str, library: &Path) {
    let _ = std::fs::remove_file(library);
    if let Some(profile) = profile_dir(out_dir) {
        let _ = std::fs::remove_file(profile.join(dylib_name(module)));
    }
}

fn build_module(module: &SwiftModule, manifest: &str, out_dir: &str, arch: &str) {
    let library = Path::new(out_dir).join(dylib_name(module));
    let sources = swift_sources(&Path::new(manifest).join(module.directory));
    if sources.is_empty() {
        drop_stale(module, out_dir, &library);
        return;
    }
    let target = format!("{arch}-apple-macos12.0");
    let built = Command::new("xcrun")
        .args(["swiftc", "-parse-as-library", "-emit-library"])
        .args(link_flags(module))
        .args([
            "-module-name",
            module.module,
            "-target",
            &target,
            "-O",
            "-swift-version",
            "5",
            "-o",
        ])
        .arg(&library)
        .args(&sources)
        .status()
        .is_ok_and(|status| status.success());
    if !built {
        drop_stale(module, out_dir, &library);
        println!("cargo:warning={}", module.failure);
        return;
    }
    println!("cargo:rustc-cfg={}", module.cfg);
    println!("cargo:rustc-env={}={}", module.env, library.display());
    beside_binary(module, out_dir, &library);
}

fn dev_dylib_rpaths() {
    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let target = env::var("TARGET").unwrap_or_default();
    if let Some(libdir) = output(&rustc, &["--print", "target-libdir", "--target", &target]) {
        println!("cargo:rustc-link-arg-bin=ardia=-Wl,-rpath,{libdir}");
    }
    if let Ok(out_dir) = env::var("OUT_DIR")
        && let Some(profile_dir) = profile_dir(&out_dir)
    {
        println!(
            "cargo:rustc-link-arg-bin=ardia=-Wl,-rpath,{}",
            profile_dir.display()
        );
        println!(
            "cargo:rustc-link-arg-bin=ardia=-Wl,-rpath,{}",
            profile_dir.join("deps").display()
        );
    }
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(translate_shim)");
    println!("cargo:rustc-check-cfg=cfg(popover_shim)");
    println!("cargo:rerun-if-changed=swift/translate");
    println!("cargo:rerun-if-changed=swift/popovers");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=ARDIA_LINK_CHROMIUM_FRAMEWORK");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    println!("cargo:rustc-link-arg-bin=ardia=-Wl,-exported_symbol,__mh_execute_header");
    if let Ok(framework) = env::var("ARDIA_LINK_CHROMIUM_FRAMEWORK")
        && !framework.is_empty()
        && Path::new(&framework).is_file()
    {
        println!("cargo:rustc-link-arg-bin=ardia=-Wl,-weak_library,{framework}");
    }
    build_swift_shims();
    println!("cargo:rustc-link-arg-bin=ardia=-Wl,-rpath,@executable_path/../Frameworks");
    if env::var_os("CARGO_FEATURE_DEV_DYLIB").is_some() {
        dev_dylib_rpaths();
    }
}

fn build_swift_shims() {
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        _ => return,
    };
    let (Ok(manifest), Ok(out_dir)) = (env::var("CARGO_MANIFEST_DIR"), env::var("OUT_DIR")) else {
        return;
    };
    for module in modules() {
        build_module(&module, &manifest, &out_dir, arch);
    }
}
