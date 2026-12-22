mod cosmic_text_system;
mod fast;
mod wgpu_atlas;
mod wgpu_context;
mod wgpu_renderer;

pub use cosmic_text_system::*;
pub use fast::dynamic_textures::WgpuDynamicTexture;
pub use fast::pipelines::pipelines_built_on_this_thread;
#[cfg(not(target_family = "wasm"))]
pub use fast::wgpu_context::wgpu_context;
pub use wgpu;
pub use wgpu_atlas::*;
pub use wgpu_context::*;
#[cfg(all(
    not(target_family = "wasm"),
    any(test, feature = "bench-support", feature = "test-support")
))]
pub use wgpu_renderer::WgpuHeadlessRenderer;
pub use wgpu_renderer::{
    AcquiredFrame, GpuContext, NativeViewHoles, WgpuRenderer, WgpuSurfaceConfig, native_view_logical_rect,
};
