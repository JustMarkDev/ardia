use gpui::SharedString;

use crate::icon_picker::symbols::fallback_icon;
use crate::popovers::context_menu::{MenuEntry, MenuItem};

fn symbol_for(key: &str, table: &[(&str, &'static str)]) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, s)| *s)
}

fn item_with_symbol(mut item: MenuItem, table: &[(&str, &'static str)]) -> MenuItem {
    if let Some(symbol) = symbol_for(&item.key, table) {
        item.symbol = Some(SharedString::new_static(symbol));
        item.icon = fallback_icon(symbol).or(item.icon);
    }
    item.alternate = item
        .alternate
        .map(|alternate| Box::new(item_with_symbol(*alternate, table)));
    item
}

pub fn with_symbols(entries: Vec<MenuEntry>, table: &[(&str, &'static str)]) -> Vec<MenuEntry> {
    entries
        .into_iter()
        .map(|entry| match entry {
            MenuEntry::Item(item) => MenuEntry::Item(item_with_symbol(item, table)),
            MenuEntry::Submenu(mut sub) => {
                sub.children = with_symbols(std::mem::take(&mut sub.children), table);
                match symbol_for(&sub.key, table) {
                    Some(symbol) => {
                        sub.icon = fallback_icon(symbol).or(sub.icon);
                        MenuEntry::Submenu(sub).symbol(symbol)
                    }
                    None => MenuEntry::Submenu(sub),
                }
            }
            other => other,
        })
        .collect()
}
