use ardia_state::platform_copy::{PLATFORM, Platform, file_manager};

use crate::host::NativeMenuItem;

pub fn more_menu_items(has_data: bool, no_icloud: bool) -> Vec<NativeMenuItem> {
    let mut items = vec![
        NativeMenuItem::new("folder", "Choose Sync Folder…", "folder"),
        NativeMenuItem::separator(),
    ];
    if has_data {
        items.push(
            NativeMenuItem::new("new", "Set Up Without Another Device", "plus.app")
                .enabled(!no_icloud),
        );
    }
    items.push(NativeMenuItem::new(
        "phrase",
        "Enter Recovery Phrase…",
        "key",
    ));
    items
}

pub fn advanced_menu_items(locked: bool, folder_exists: bool) -> Vec<NativeMenuItem> {
    advanced_menu_items_on(PLATFORM, locked, folder_exists)
}

pub fn advanced_menu_items_on(
    platform: Platform,
    locked: bool,
    folder_exists: bool,
) -> Vec<NativeMenuItem> {
    let mut items =
        vec![NativeMenuItem::new("kit", "Save Recovery Kit…", "arrow.down.doc").enabled(!locked)];
    if !matches!(platform, Platform::Linux) {
        items
            .push(NativeMenuItem::new("copy", "Copy Recovery Code", "doc.on.doc").enabled(!locked));
    }
    items.extend([
        NativeMenuItem::separator(),
        NativeMenuItem::new("now", "Sync Now", "arrow.triangle.2.circlepath"),
        NativeMenuItem::new(
            "reveal",
            format!("Show Sync Folder in {}", file_manager(platform)),
            "folder",
        )
        .enabled(folder_exists),
        NativeMenuItem::separator(),
        NativeMenuItem::new("stop", "Stop Syncing…", "xmark.circle"),
    ]);
    items
}

pub fn kit_menu_items() -> Vec<NativeMenuItem> {
    kit_menu_items_on(PLATFORM)
}

pub fn kit_menu_items_on(platform: Platform) -> Vec<NativeMenuItem> {
    let text = NativeMenuItem::new("kitText", "Save as Text…", "doc.plaintext");
    let copy = NativeMenuItem::new("kitCopy", "Copy", "doc.on.doc");
    match platform {
        Platform::Mac => vec![
            copy,
            NativeMenuItem::new("kitShare", "Share…", "square.and.arrow.up"),
            NativeMenuItem::separator(),
            text,
        ],
        Platform::Windows => vec![copy, NativeMenuItem::separator(), text],
        Platform::Linux => vec![text],
    }
}
