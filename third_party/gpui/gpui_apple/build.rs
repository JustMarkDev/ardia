#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

#[allow(dead_code)]
#[path = "src/fast/rounded_clip_shader.rs"]
mod fast_rounded_clip_shader;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/fast/rounded_clip_shader.rs");
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("macos" | "ios")
    ) {
        apple_build::run();
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple_build {
    #[cfg(not(feature = "runtime_shaders"))]
    use std::ffi::OsString;
    use std::{
        env,
        path::{Path, PathBuf},
    };

    use cbindgen::Config;

    pub fn run() {
        let header_path = generate_shader_bindings();

        #[cfg(feature = "runtime_shaders")]
        emit_stitched_shaders(&header_path);
        #[cfg(not(feature = "runtime_shaders"))]
        compile_metal_shaders(&header_path);
    }

    fn write_if_changed(path: &Path, bytes: &[u8]) -> bool {
        if std::fs::read(path).ok().as_deref() == Some(bytes) {
            return false;
        }
        std::fs::write(path, bytes).unwrap();
        true
    }

    fn generate_shader_bindings() -> PathBuf {
        let output_path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("scene.h");

        let mut config = Config {
            include_guard: Some("SCENE_H".into()),
            language: cbindgen::Language::C,
            no_includes: true,
            ..Default::default()
        };
        config.export.include.extend([
            "Bounds".into(),
            "Corners".into(),
            "Edges".into(),
            "Size".into(),
            "Pixels".into(),
            "Hsla".into(),
            "ContentMask".into(),
            "Uniforms".into(),
            "AtlasTile".into(),
            "GlobalInputIndex".into(),
            "PathTileInputIndex".into(),
            "PathTile".into(),
            "PathCurve".into(),
            "PathPaint".into(),
            "ShadowInputIndex".into(),
            "Shadow".into(),
            "QuadInputIndex".into(),
            "Underline".into(),
            "UnderlineInputIndex".into(),
            "Quad".into(),
            "BorderStyle".into(),
            "SpriteInputIndex".into(),
            "MonochromeSprite".into(),
            "PolychromeSprite".into(),
            "SurfaceInputIndex".into(),
            "SurfaceBounds".into(),
            "NativeViewBounds".into(),
            "GroupInputIndex".into(),
            "GroupComposite".into(),
            "TransformationMatrix".into(),
        ]);
        config.no_includes = true;
        config.enumeration.prefix_with_name = true;

        let mut builder = cbindgen::Builder::new();
        let crate_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
        let relative_src_paths = [
            "../gpui/src/scene.rs",
            "../gpui/src/geometry.rs",
            "../gpui/src/color.rs",
            "../gpui/src/window.rs",
            "../gpui/src/platform.rs",
            "src/metal_renderer.rs",
        ];

        for rel_path in relative_src_paths {
            println!("cargo:rerun-if-changed={rel_path}");
            builder = builder.with_src(crate_dir.join(rel_path));
        }

        let mut generated = Vec::new();
        builder
            .with_config(config)
            .generate()
            .expect("Unable to generate bindings")
            .write(&mut generated);

        write_if_changed(&output_path, &generated);
        output_path
    }

    #[cfg(feature = "runtime_shaders")]
    fn emit_stitched_shaders(header_path: &Path) {
        let shader_source_path = "src/shaders.metal";
        println!("cargo:rerun-if-changed={shader_source_path}");
        let header_contents = std::fs::read_to_string(header_path).unwrap();
        let shader_contents = crate::fast_rounded_clip_shader::source(
            &std::fs::read_to_string(shader_source_path).unwrap(),
        );
        let stitched_contents = format!("{header_contents}\n{shader_contents}");
        let out_path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("stitched_shaders.metal");
        write_if_changed(&out_path, stitched_contents.as_bytes());
    }

    #[cfg(not(feature = "runtime_shaders"))]
    fn compile_metal_shaders(header_path: &Path) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        use std::process::{self, Command};

        println!("cargo:rerun-if-env-changed=SDKROOT");
        println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");

        let target_os = env::var("CARGO_CFG_TARGET_OS")
            .expect("Cargo sets CARGO_CFG_TARGET_OS for build scripts");
        let target_env = env::var("CARGO_CFG_TARGET_ENV")
            .expect("Cargo sets CARGO_CFG_TARGET_ENV for build scripts");
        let (sdk, minimum_version_argument) = match (target_os.as_str(), target_env.as_str()) {
            ("macos", _) => ("macosx", "-mmacosx-version-min=12.0"),
            ("ios", "sim") => ("iphonesimulator", "-mios-simulator-version-min=15.0"),
            ("ios", "") => ("iphoneos", "-mios-version-min=15.0"),
            _ => {
                println!(
                    "cargo::error=unsupported Metal shader target: target_os={target_os}, target_env={target_env}"
                );
                process::exit(1);
            }
        };

        let sdk = if target_os == "macos" {
            env::var_os("SDKROOT").unwrap_or_else(|| OsString::from(sdk))
        } else {
            OsString::from(sdk)
        };

        let shader_path = "src/shaders.metal";
        let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
        let air_output_path = out_dir.join("shaders.air");
        let metallib_output_path = out_dir.join("shaders.metallib");
        let stamp_path = out_dir.join("shaders.stamp");
        println!("cargo:rerun-if-changed={shader_path}");

        let staged_shader_path = out_dir.join("shaders.metal");
        let staged_source =
            crate::fast_rounded_clip_shader::source(&std::fs::read_to_string(shader_path).unwrap());
        write_if_changed(&staged_shader_path, staged_source.as_bytes());

        let mut inputs = DefaultHasher::new();
        std::fs::read(header_path).unwrap().hash(&mut inputs);
        staged_source.as_bytes().hash(&mut inputs);
        let developer_dir = env::var("DEVELOPER_DIR").unwrap_or_default();
        let stamp = format!(
            "{target_os}\n{target_env}\n{}\n{minimum_version_argument}\n{developer_dir}\n{:016x}\n",
            sdk.to_string_lossy(),
            inputs.finish()
        );
        let stamp_matches =
            std::fs::read_to_string(&stamp_path).ok().as_deref() == Some(stamp.as_str());
        if stamp_matches && metallib_output_path.is_file() {
            return;
        }
        match std::fs::remove_file(&stamp_path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("couldn't clear {}: {error}", stamp_path.display()),
        }

        let output = Command::new("xcrun")
            .current_dir(&out_dir)
            .arg("-sdk")
            .arg(&sdk)
            .args([
                "metal",
                "-gline-tables-only",
                minimum_version_argument,
                "-MO",
                "-c",
            ])
            .arg(&staged_shader_path)
            .args(["-include", header_path.to_str().unwrap(), "-o"])
            .arg(&air_output_path)
            .output()
            .unwrap();

        if !output.status.success() {
            println!(
                "cargo::error=metal shader compilation failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            process::exit(1);
        }

        let output = Command::new("xcrun")
            .current_dir(&out_dir)
            .arg("-sdk")
            .arg(&sdk)
            .arg("metallib")
            .arg(&air_output_path)
            .arg("-o")
            .arg(&metallib_output_path)
            .output()
            .unwrap();

        if !output.status.success() {
            println!(
                "cargo::error=metallib compilation failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            process::exit(1);
        }

        std::fs::remove_file(&air_output_path).unwrap();
        std::fs::write(&stamp_path, stamp).unwrap();
    }
}
