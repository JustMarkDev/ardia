#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

#[path = "src/fast/rounded_clip_shader_build.rs"]
mod fast_rounded_clip_shader;
#[path = "src/fast/shader_build.rs"]
mod fast_shader_build;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/fast/rounded_clip_shader_build.rs");
    println!("cargo:rerun-if-changed=src/fast/shader_build.rs");
    crate::fast_rounded_clip_shader::stage();
    if crate::fast_shader_build::compiles_release_shaders() {
        compile_shaders();
    }
}

mod shader_compilation {
    use std::{
        fs,
        path::Path,
        process::{self, Command},
        thread,
    };

    pub fn compile_shaders() {
        let out_dir = std::env::var("OUT_DIR").unwrap();
        let shader_path = crate::fast_rounded_clip_shader::generated_path(&out_dir);
        let shader_path = shader_path.to_str().unwrap();
        let fxc_path = find_fxc_compiler();

        let modules = [
            "quad",
            "opaque_quad",
            "shadow",
            "path_tile",
            "underline",
            "monochrome_sprite",
            "subpixel_sprite",
            "polychrome_sprite",
            "native_view",
        ];

        let jobs: Vec<(String, String, String, &'static str)> = modules
            .iter()
            .flat_map(|module| {
                let upper = module.to_uppercase();
                [
                    (
                        format!("{upper}_VERTEX_BYTES"),
                        format!("{module}_vertex"),
                        format!("{out_dir}/{module}_vs.h"),
                        "vs_4_1",
                    ),
                    (
                        format!("{upper}_FRAGMENT_BYTES"),
                        format!("{module}_fragment"),
                        format!("{out_dir}/{module}_ps.h"),
                        "ps_4_1",
                    ),
                ]
            })
            .collect();

        let results: Vec<Result<String, String>> = thread::scope(|scope| {
            let handles: Vec<_> = jobs
                .iter()
                .map(|(const_name, entry_point, output_file, target)| {
                    scope.spawn(|| {
                        compile_shader_impl(
                            &fxc_path,
                            entry_point,
                            output_file,
                            const_name,
                            shader_path,
                            target,
                        )?;
                        Ok(generate_rust_binding(const_name, output_file))
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("shader compilation thread panicked"))
                .collect()
        });

        let mut combined = String::new();
        for result in results {
            match result {
                Ok(binding) => combined.push_str(&binding),
                Err(error) => {
                    println!("cargo::error={error}");
                    process::exit(1);
                }
            }
        }

        let rust_binding_path = format!("{out_dir}/shaders_bytes.rs");
        if fs::read_to_string(&rust_binding_path).ok().as_deref() != Some(combined.as_str()) {
            fs::write(&rust_binding_path, combined).expect("Failed to write Rust binding file");
        }
    }

    #[cfg(windows)]
    pub fn find_latest_windows_sdk_binary(
        binary: &str,
    ) -> Result<Option<std::path::PathBuf>, Box<dyn std::error::Error>> {
        let key = windows_registry::LOCAL_MACHINE
            .open("SOFTWARE\\WOW6432Node\\Microsoft\\Microsoft SDKs\\Windows\\v10.0")?;

        let install_folder: String = key.get_string("InstallationFolder")?;
        let install_folder_bin = Path::new(&install_folder).join("bin");

        let mut versions: Vec<_> = std::fs::read_dir(&install_folder_bin)?
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();

        versions.sort_by_key(|s| {
            s.split('.')
                .filter_map(|p| p.parse().ok())
                .collect::<Vec<u32>>()
        });

        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => Err(format!(
                "Unsupported architecture: {}",
                std::env::consts::ARCH
            ))?,
        };

        if let Some(highest_version) = versions.last() {
            return Ok(Some(
                install_folder_bin
                    .join(highest_version)
                    .join(arch)
                    .join(binary),
            ));
        }

        Ok(None)
    }

    fn find_fxc_compiler() -> String {
        if let Ok(path) = std::env::var("GPUI_FXC_PATH")
            && Path::new(&path).exists()
        {
            return path;
        }

        if let Ok(output) = std::process::Command::new("where.exe")
            .arg("fxc.exe")
            .output()
            && output.status.success()
        {
            let path = String::from_utf8_lossy(&output.stdout);
            return path.trim().to_string();
        }

        #[cfg(windows)]
        if let Ok(Some(path)) = find_latest_windows_sdk_binary("fxc.exe") {
            return path.to_string_lossy().into_owned();
        }

        panic!("Failed to find fxc.exe");
    }

    fn compile_shader_impl(
        fxc_path: &str,
        entry_point: &str,
        output_path: &str,
        var_name: &str,
        shader_path: &str,
        target: &str,
    ) -> Result<(), String> {
        let output = Command::new(fxc_path)
            .args([
                "/T",
                target,
                "/E",
                entry_point,
                "/Fh",
                output_path,
                "/Vn",
                var_name,
                "/O3",
                shader_path,
            ])
            .output();

        match output {
            Ok(result) => {
                if result.status.success() {
                    Ok(())
                } else {
                    Err(format!(
                        "Shader compilation failed for {}:\n{}",
                        entry_point,
                        String::from_utf8_lossy(&result.stderr)
                    ))
                }
            }
            Err(e) => Err(format!("Failed to run fxc for {}: {}", entry_point, e)),
        }
    }

    fn generate_rust_binding(const_name: &str, head_file: &str) -> String {
        let header_content = fs::read_to_string(head_file).expect("Failed to read header file");
        let const_definition = {
            let global_var_start = header_content.find("const BYTE").unwrap();
            let global_var = &header_content[global_var_start..];
            let equal = global_var.find('=').unwrap();
            global_var[equal + 1..].trim()
        };
        format!(
            "const {}: &[u8] = &{}\n",
            const_name,
            const_definition.replace('{', "[").replace('}', "]")
        )
    }
}

use shader_compilation::compile_shaders;
