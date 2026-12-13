use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::Tab;
use serde_json::Value;

use crate::msg::Msg;
use crate::pages::reader;
use crate::popovers::context_menu::{MenuEntry, MenuItem};
use crate::primitives::icons::Icon;
use crate::window::chrome::Chrome;

pub fn reader_entries(c: &Chrome, tab: &Tab) -> Vec<MenuEntry> {
    let status = c.host.reader_status(&tab.id);
    if !status.row_shown() || !reader::has_origin(&tab.url) {
        return Vec::new();
    }
    let mut entries = vec![
        MenuItem::new("site-reader", status.toggle_title())
            .icon(Icon::DocPlaintext)
            .msg(Msg::CloseOverlays)
            .msg(Msg::command("toggleReader"))
            .entry(),
    ];
    if status.active {
        entries.push(reader_text_menu(c));
    }
    entries
}

fn reader_look_change(key: &str, value: Value) -> Vec<Msg> {
    vec![
        Msg::Count("reader_look_changes"),
        Msg::Store(Action::UpdateSettings {
            patch: SettingsPatch::new().set(key, value),
            from_sync: false,
        }),
    ]
}

fn reader_text_menu(c: &Chrome) -> MenuEntry {
    let settings = &c.state.settings;
    let size = settings.reader_text_size;
    let font = settings.reader_font;
    let step = |key: &'static str, title: &'static str, delta: i32| {
        let mut item = MenuItem::new(key, title);
        if let Some(next) = reader::stepped_reader_size(size, delta) {
            for msg in reader_look_change(
                "readerTextSize",
                serde_json::to_value(next).unwrap_or_default(),
            ) {
                item = item.msg(msg);
            }
        }
        item.entry()
    };
    let mut switch = MenuItem::new("site-reader-font", reader::font_switch_title(font));
    for msg in reader_look_change(
        "readerFont",
        serde_json::to_value(reader::other_reader_font(font)).unwrap_or_default(),
    ) {
        switch = switch.msg(msg);
    }
    MenuEntry::submenu(
        "site-reader-text",
        "Reader Text",
        Some(Icon::TextFormat),
        vec![
            step("site-reader-larger", "Larger Text", 1),
            step("site-reader-smaller", "Smaller Text", -1),
            MenuEntry::Separator,
            switch.entry(),
        ],
    )
}
