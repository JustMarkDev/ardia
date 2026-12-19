#[path = "../abi/direct.rs"]
pub(crate) mod direct;
#[path = "../launch/macos.rs"]
pub(crate) mod launch;
#[path = "../loader/macos.rs"]
pub(crate) mod loader;
#[path = "../types/macos.rs"]
mod native_types;
#[path = "../types/retained.rs"]
mod retained;
#[path = "../abi/macos.rs"]
mod sink;
#[path = "../wire_engine/macos.rs"]
pub(crate) mod wire;

#[path = "../macos/mod.rs"]
pub mod macos;

pub(crate) mod host {
    pub use super::macos;
}

pub(crate) mod services {
    pub(crate) use super::direct::*;
    pub(crate) use super::sink::*;
}

pub(crate) const XDG_ACTIVATION: bool = false;
