use super::ActionContext;
use crate::sync_engine::recovery_kit;

#[path = "clipboard.rs"]
mod clipboard;

pub fn copy_concealed(engine: &ActionContext, text: &str) -> bool {
    let text = zeroize::Zeroizing::new(text.to_owned());
    engine
        .on_main(move |app| !app.hidden_instance() && clipboard::copy_concealed(&text))
        .unwrap_or(false)
}

pub fn copy_file(engine: &ActionContext, mut kit: recovery_kit::TempKit) -> bool {
    engine
        .on_main(move |app| {
            let ok = !app.hidden_instance() && kit.path().is_some_and(clipboard::copy_file);
            if ok {
                kit.keep();
            }
            ok
        })
        .unwrap_or(false)
}
