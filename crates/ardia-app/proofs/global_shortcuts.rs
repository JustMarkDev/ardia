#![cfg(kani)]

mod global_hotkey {
    pub mod chord {
        include!("../src/global_hotkey/chord.rs");
    }
    pub mod registry {
        include!("../src/global_hotkey/registry.rs");
    }
}
