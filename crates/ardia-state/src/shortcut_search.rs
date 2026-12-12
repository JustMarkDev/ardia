use crate::shortcuts::{Key, Modifiers, Platform, Shortcut};

impl Shortcut {
    pub fn parse_search(text: &str, platform: Platform) -> Option<Shortcut> {
        let text = text.trim();
        let spaced = text.split_whitespace().collect::<Vec<_>>().join("+");
        Shortcut::parse_glyphs(text)
            .into_iter()
            .chain(Shortcut::parse_combo(text, platform))
            .chain(Shortcut::parse_combo(&spaced, platform))
            .find(|found| {
                found.modifiers != Modifiers::NONE || matches!(found.key, Key::Function(_))
            })
    }
}
