use std::path::Path;
use std::{env, fs, io, process};

const ENCODERS: &str = ".newEncoder()";
const STRICT: &str = "encode(CharBuffer.wrap(value))";
const REPAIRED: &str = "encode(CharBuffer.wrap(validUnicode(value)))";

fn main() {
    uniffi::uniffi_bindgen_main();
    let args: Vec<String> = env::args().skip(1).collect();
    if let Err(problem) = repair_kotlin(&args) {
        eprintln!("{problem}");
        process::exit(1);
    }
}

fn repair_kotlin(args: &[String]) -> io::Result<()> {
    if !args.iter().any(|arg| arg.ends_with("kotlin")) {
        return Ok(());
    }
    let folder = args.iter().skip_while(|arg| *arg != "--out-dir").nth(1);
    repair_folder(Path::new(folder.ok_or_else(|| {
        io::Error::other("generating Kotlin needs --out-dir <folder>")
    })?))
}

fn repair_folder(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            repair_folder(&path)?;
        } else if path.extension().is_some_and(|extension| extension == "kt") {
            let repaired = with_valid_strings(&fs::read_to_string(&path)?).ok_or_else(|| {
                io::Error::other(format!(
                    "{}: UniFFI's Kotlin no longer encodes every string in one place, so text could reach Rust without validUnicode",
                    path.display()
                ))
            })?;
            fs::write(&path, repaired)?;
        }
    }
    Ok(())
}

fn with_valid_strings(kotlin: &str) -> Option<String> {
    let encodes_once = kotlin.matches(ENCODERS).count() == 1 && kotlin.matches(STRICT).count() == 1;
    encodes_once.then(|| kotlin.replace(STRICT, REPAIRED))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENERATED: &str = "Charsets.UTF_8.newEncoder().run { encode(CharBuffer.wrap(value)) }";

    #[test]
    fn the_one_string_encoder_takes_valid_unicode() {
        assert_eq!(
            with_valid_strings(GENERATED).as_deref(),
            Some(
                "Charsets.UTF_8.newEncoder().run { encode(CharBuffer.wrap(validUnicode(value))) }"
            )
        );
    }

    #[test]
    fn a_missing_changed_or_second_encoder_is_refused() {
        for kotlin in [
            String::new(),
            GENERATED.replace("value", "text"),
            GENERATED.repeat(2),
            format!("{GENERATED} Charsets.UTF_8.newEncoder().encode(other)"),
            with_valid_strings(GENERATED).unwrap(),
        ] {
            assert_eq!(with_valid_strings(&kotlin), None, "{kotlin}");
        }
    }

    #[test]
    fn a_kotlin_run_without_a_folder_to_rewrite_is_refused() {
        let run =
            |line: &str| repair_kotlin(&line.split(' ').map(String::from).collect::<Vec<_>>());
        assert!(run("generate --language swift --out-dir missing core.so").is_ok());
        assert!(run("generate --language kotlin core.so").is_err());
        assert!(run("generate --language=kotlin --out-dir=out core.so").is_err());
    }
}
