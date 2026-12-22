use std::{cell::Cell, sync::Arc};

use super::deferred::Deferred;

pub(crate) type DeferredPipeline = Arc<Deferred<wgpu::RenderPipeline>>;
pub(crate) type DeferredShader = Arc<Deferred<wgpu::ShaderModule>>;

thread_local! {
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

pub fn pipelines_built_on_this_thread() -> usize {
    BUILT.get()
}

#[derive(Clone)]
pub(crate) struct Shaders {
    pub(crate) main: DeferredShader,
    pub(crate) subpixel: Option<DeferredShader>,
}

pub(crate) fn deferred_shader(
    device: &wgpu::Device,
    label: &'static str,
    source: &'static str,
) -> DeferredShader {
    let device = device.clone();
    Deferred::new(Box::new(move || {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: crate::fast::rounded_clip::shader_source(source),
        })
    }))
}

pub(crate) fn count_build() {
    BUILT.set(BUILT.get() + 1);
}
