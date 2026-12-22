#[cfg(not(target_family = "wasm"))]
use crate::{
    WgpuRenderer,
    wgpu_renderer::{RendererState, WgpuRendererCore},
};

pub(crate) fn configure(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> anyhow::Result<()> {
    #[cfg(not(target_family = "wasm"))]
    {
        let errors = crate::fast::error_scopes::ErrorScopes::open(device);
        surface.configure(device, config);
        if let Some(error) = gpui::block_on(errors.close()) {
            anyhow::bail!("surface configuration failed: {error}");
        }
    }
    #[cfg(target_family = "wasm")]
    surface.configure(device, config);
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn configure_moved(
    renderer: &mut WgpuRenderer,
    surface: wgpu::Surface<'static>,
    core: WgpuRendererCore,
) -> anyhow::Result<()> {
    match configure(&surface, &core.resources.device, &renderer.surface_config) {
        Ok(()) => {
            renderer.state = RendererState::Ready { surface, core };
            Ok(())
        }
        Err(error) => {
            drop(surface);
            renderer.state = RendererState::Unconfigured { core };
            Err(error)
        }
    }
}
