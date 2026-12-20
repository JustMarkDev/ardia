use std::path::Path;
use std::process::{Command, Output};

fn compiler(headers: &Path, pip: &Path) -> Command {
    let mut command = Command::new("c++");
    command
        .args([
            "-std=c++20",
            "-fobjc-arc",
            "-fobjc-exceptions",
            "-Wall",
            "-Wextra",
            "-Wno-unused-parameter",
            "-Wno-objc-protocol-method-implementation",
            "-Wno-incomplete-implementation",
            "-Werror",
            "-isystem",
        ])
        .arg(headers)
        .arg("-I")
        .arg(pip);
    command
}

fn build(scratch: &Path, executable: &Path, test_source: &str) -> Output {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let headers = std::env::var_os("ARDIACORE_HEADER_DIR")
        .map(|path| std::path::absolute(path).expect("headers path"))
        .unwrap_or_else(|| manifest.join("../../engine/ardiacore/src/ardia/core/public"));
    let pip = manifest.join("src/macos/pip");
    let mut sources: Vec<_> = std::fs::read_dir(&pip)
        .expect("pip sources")
        .map(|entry| entry.expect("pip source entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "mm"))
        .collect();
    sources.sort();
    let import = b"#import \"ArdiaPictureInPictureInternal.h\"\n";
    let mut shared = Vec::new();
    let mut inputs = Vec::new();
    for source in sources {
        if std::fs::read(&source)
            .expect("pip source")
            .starts_with(import)
        {
            inputs.push(
                scratch
                    .join(source.file_name().expect("source name"))
                    .with_extension("o"),
            );
            shared.push(source);
        } else {
            inputs.push(source);
        }
    }
    if !shared.is_empty() {
        let prefix = scratch.join("prefix.h");
        let pch = scratch.join("prefix.pch");
        std::fs::write(&prefix, import).expect("write pip prefix");
        let header = compiler(&headers, &pip)
            .args(["-x", "objective-c++-header"])
            .arg(prefix)
            .arg("-o")
            .arg(&pch)
            .output()
            .expect("precompile pip header");
        if !header.status.success() {
            return header;
        }
        let objects = compiler(&headers, &pip)
            .current_dir(scratch)
            .arg("-include-pch")
            .arg(pch)
            .arg("-c")
            .args(shared)
            .output()
            .expect("compile pip sources");
        if !objects.status.success() {
            return objects;
        }
    }
    compiler(&headers, &pip)
        .args(inputs)
        .arg(manifest.join("tests").join(test_source))
        .args([
            "-framework",
            "AppKit",
            "-framework",
            "QuartzCore",
            "-framework",
            "ApplicationServices",
            "-o",
        ])
        .arg(executable)
        .output()
        .expect("c++ runs")
}

pub fn build_and_run(name: &str, test_source: &str, env: &[(&str, &str)]) -> Output {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let scratch = std::path::absolute(std::env::temp_dir())
        .expect("temp path")
        .join(format!("ardia-{name}-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&scratch).expect("scratch directory");
    let executable = scratch.join(name);
    let built = build(&scratch, &executable, test_source);
    let ran = built.status.success().then(|| {
        let mut command = Command::new(&executable);
        command.env_remove("ARDIA_BACKGROUND");
        for (key, value) in env {
            command.env(key, value);
        }
        command.output()
    });
    std::fs::remove_dir_all(scratch).expect("remove scratch directory");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = ran.expect("compiled test").expect("test runs");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    ran
}
