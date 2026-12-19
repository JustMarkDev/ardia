mod bundle_script;
#[path = "../control_areas/files.rs"]
mod control_files;
#[cfg(debug_assertions)]
mod dev_hot_tokens;
mod menu_find;
mod menu_marks;
mod private_pasteboard;
mod toast_icons;

#[path = "../coordinator"]
mod coordinator {
    #[path = "macos.rs"]
    mod platform;

    include!("../coordinator.rs");
}

#[path = "."]
mod control_doorbell {
    mod real_peers;

    include!("../control_doorbell.rs");
}
