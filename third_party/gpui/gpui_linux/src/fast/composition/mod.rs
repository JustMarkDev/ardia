#[cfg(feature = "wayland")]
pub(crate) mod wayland;
#[cfg(feature = "x11")]
pub(crate) mod x11;

#[cfg(feature = "x11")]
mod occluders;

use gpui::whole_scene_layer;

#[cfg(test)]
mod tests;
