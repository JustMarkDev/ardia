use std::path::Path;
use std::process::Command;

use ardia_omnibox::safety::{
    LONGEST_URL, UrlSource, clean_file_name, display_url, is_bidi_control, shown_file_name,
    validate_external_url,
};

fn corpus() -> Vec<String> {
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/security/hostile-inputs.mjs");
    let script =
        std::fs::canonicalize(&script).expect("the shared hostile corpus is in the repository");
    let program = "const { pathToFileURL } = await import('node:url'); \
        const corpus = await import(pathToFileURL(process.argv[1]).href); \
        process.stdout.write(JSON.stringify(corpus.HOSTILE_STRINGS.map((entry) => [...Buffer.from(String(entry.value), 'utf8')])));";
    let output = Command::new("node")
        .args(["--input-type=module", "-e", program])
        .arg(&script)
        .output()
        .expect("node reads the shared hostile corpus");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes: Vec<Vec<u8>> = serde_json::from_slice(&output.stdout).expect("json");
    bytes
        .into_iter()
        .map(|value| String::from_utf8_lossy(&value).into_owned())
        .collect()
}

const SOURCES: [UrlSource; 13] = [
    UrlSource::Typed,
    UrlSource::Pasted,
    UrlSource::DeepLinkSigned,
    UrlSource::DeepLinkUnsigned,
    UrlSource::DefaultBrowser,
    UrlSource::ShareExtension,
    UrlSource::ActionExtension,
    UrlSource::Widget,
    UrlSource::Intent,
    UrlSource::Handoff,
    UrlSource::Sync,
    UrlSource::Outbox,
    UrlSource::Page,
];

#[test]
fn hostile_corpus_never_yields_an_unsafe_url_or_file_name() {
    let corpus = corpus();
    assert!(corpus.len() > 20, "{}", corpus.len());
    let mut variants = Vec::new();
    for value in &corpus {
        variants.push(value.clone());
        variants.push(format!("https://example.com/{value}"));
        variants.push(format!("https://{value}.example.com/"));
        variants.push(format!("{value}https://example.com"));
    }
    for text in &variants {
        for source in SOURCES {
            if let Ok(valid) = validate_external_url(text, source) {
                assert!(valid.url.len() <= LONGEST_URL);
                assert!(
                    !valid
                        .url
                        .chars()
                        .any(|c| c.is_control() || is_bidi_control(c)),
                    "{text:?}"
                );
                let lower = valid.url.to_ascii_lowercase();
                for blocked in ["javascript:", "data:", "blob:", "file:", "vbscript:"] {
                    assert!(
                        !lower.starts_with(blocked),
                        "{source:?} {text:?} -> {}",
                        valid.url
                    );
                }
            }
        }
        let name = clean_file_name(text);
        assert!(!name.chars().any(|c| c.is_control() || is_bidi_control(c)));
        assert!(!name.contains('/'));
        let _ = shown_file_name(text);
        let _ = display_url(text);
    }
}
