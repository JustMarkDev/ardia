use std::path::Path;

pub(crate) fn bundle_version(app: &Path) -> Option<String> {
    let text = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let after_key = text.split_once("<key>CFBundleVersion</key>")?.1;
    let after_start = after_key.split_once("<string>")?.1;
    let version = after_start.split_once("</string>")?.0;
    (!version.is_empty()).then(|| version.to_owned())
}
