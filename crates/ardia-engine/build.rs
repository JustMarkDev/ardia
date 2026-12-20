use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SERVICE_MACROS: [&str; 3] = ["AC_ENGINE_CALL(", "AC_PROFILE_CALL(", "AC_ARGS_CALL("];
const SERVICE_SOURCES: [&str; 2] = [
    "engine/chromium/src/chrome/browser/ardia",
    "engine/ardiacore/src/ardia/core",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=ARDIACORE_HEADER_DIR");
    let manifest =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let repo = manifest.join("../..");
    write_service_registry(&repo);
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_bridge(&manifest, &repo);
    }
}

fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            source_files(&path, out);
        } else if path
            .extension()
            .is_some_and(|ext| ext == "cc" || ext == "mm")
        {
            out.push(path);
        }
    }
}

fn registered_services(text: &str) -> impl Iterator<Item = String> + '_ {
    text.lines().filter_map(|line| {
        let rest = SERVICE_MACROS
            .iter()
            .find_map(|mac| line.strip_prefix(mac))?;
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        name.starts_with("ac_").then_some(name)
    })
}

fn write_service_registry(repo: &Path) {
    let mut services = BTreeSet::new();
    for source in SERVICE_SOURCES {
        let dir = repo.join(source);
        if !dir.is_dir() {
            panic!("engine service sources not found at {}", dir.display());
        }
        println!("cargo:rerun-if-changed=../../{source}");
        let mut files = Vec::new();
        source_files(&dir, &mut files);
        files.sort();
        for file in files {
            if let Ok(rel) = file.strip_prefix(repo) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                println!("cargo:rerun-if-changed=../../{rel_str}");
            } else {
                println!("cargo:rerun-if-changed={}", file.display());
            }
            if let Ok(text) = fs::read_to_string(&file) {
                services.extend(registered_services(&text));
            }
        }
    }
    if services.is_empty() {
        panic!(
            "no engine services were registered under {}",
            repo.display()
        );
    }
    let list: Vec<String> = services
        .iter()
        .map(|name| format!("    {name:?},"))
        .collect();
    let registry = format!(
        "pub const ENGINE_SERVICES: &[&str] = &[\n{}\n];\n",
        list.join("\n")
    );
    let out =
        PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("engine_services.rs");
    if fs::read_to_string(&out).ok().as_deref() != Some(registry.as_str()) {
        fs::write(out, registry).expect("OUT_DIR is writable");
    }
}

fn emit_relative_dir_files(dir: &Path, rel_prefix: &str, extensions: &[&str]) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map(|iter| {
            iter.flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| extensions.contains(&ext))
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    for path in &entries {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            println!("cargo:rerun-if-changed={rel_prefix}/{name}");
        }
    }
    entries
}

fn build_bridge(manifest: &Path, repo: &Path) {
    let custom_header_dir = env::var_os("ARDIACORE_HEADER_DIR").map(PathBuf::from);
    let header_dir = custom_header_dir
        .clone()
        .unwrap_or_else(|| repo.join("engine/ardiacore/src/ardia/core/public"));
    let header = header_dir.join("ArdiaCore.h");
    if !header.is_file() {
        panic!(
            "ArdiaCore.h not found at {}; set ARDIACORE_HEADER_DIR to the folder holding it",
            header.display()
        );
    }
    let bridge_dir = manifest.join("src/macos");
    for file in [
        "answers.h",
        "bridge.h",
        "bridge.mm",
        "code_range.h",
        "tab_adopt.h",
    ] {
        println!("cargo:rerun-if-changed=src/macos/{file}");
    }
    let pip_dir = bridge_dir.join("pip");
    let pip_sources: Vec<PathBuf> =
        emit_relative_dir_files(&pip_dir, "src/macos/pip", &["h", "mm"])
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "mm"))
            .collect();
    let capture_dir = bridge_dir.join("capture");
    let capture_sources: Vec<PathBuf> =
        emit_relative_dir_files(&capture_dir, "src/macos/capture", &["h", "mm"])
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "mm"))
            .collect();
    let sheets_dir = bridge_dir.join("sheets");
    let sheets_sources: Vec<PathBuf> =
        emit_relative_dir_files(&sheets_dir, "src/macos/sheets", &["h", "mm"])
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "mm"))
            .collect();
    if custom_header_dir.is_some() {
        println!("cargo:rerun-if-changed={}", header.display());
    } else {
        println!("cargo:rerun-if-changed=../../engine/ardiacore/src/ardia/core/public/ArdiaCore.h");
    }
    let mut bridge = cc::Build::new();
    bridge
        .cpp(true)
        .file(bridge_dir.join("bridge.mm"))
        .files(&pip_sources)
        .files(&capture_sources)
        .files(&sheets_sources)
        .include(&bridge_dir)
        .include(&pip_dir)
        .link_lib_modifier("+whole-archive")
        .flag("-isystem")
        .flag(
            header_dir
                .to_str()
                .expect("ArdiaCore.h folder is valid UTF-8"),
        )
        .flag("-std=c++20")
        .flag("-fobjc-arc")
        .flag("-fobjc-exceptions")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Wno-unused-parameter")
        .flag("-Wno-objc-protocol-method-implementation")
        .flag("-Wno-incomplete-implementation")
        .flag("-Werror");
    bridge.compile("ardia_engine_bridge");
    link_clang_runtime(&bridge);
    for framework in [
        "AppKit",
        "Foundation",
        "UniformTypeIdentifiers",
        "QuartzCore",
        "ApplicationServices",
        "ImageIO",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rustc-link-lib=objc");
}

fn link_clang_runtime(bridge: &cc::Build) {
    let compiler = bridge.get_compiler();
    let printed = Command::new(compiler.path())
        .arg("-print-runtime-dir")
        .output()
        .unwrap_or_else(|error| {
            panic!("{} -print-runtime-dir: {error}", compiler.path().display())
        });
    let runtime_dir = PathBuf::from(String::from_utf8_lossy(&printed.stdout).trim());
    let runtime = runtime_dir.join("libclang_rt.osx.a");
    if !printed.status.success() || !runtime.is_file() {
        panic!(
            "{} has no clang runtime at {}, so @available checks above the deployment target can't link",
            compiler.path().display(),
            runtime.display()
        );
    }
    println!("cargo:rerun-if-changed={}", runtime.display());
    println!("cargo:rustc-link-search=native={}", runtime_dir.display());
    println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
}
