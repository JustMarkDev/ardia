//! Finds out whether an adapter's driver can compile a render pipeline that
//! reads a storage buffer from the vertex stage. If a GL driver can't, the
//! renderer draws with texture instance data on it. Any other adapter that
//! can't is rejected, and adapter selection moves on to the next one.
//!
//! Ported from zed-industries/zed#62302. Every gpui shader on the storage
//! buffer path reads its instance data from a vertex-stage storage buffer.
//! Adapter caps can't be trusted for this: on TeraScale 2 GPUs (AMD PALM /
//! CEDAR / REDWOOD) wgpu-hal reports `VERTEX_STORAGE` despite a real GL limit
//! of zero, and the first real pipeline then dies in wgpu's fatal error
//! handler ("Too many vertex shader storage blocks (1/0)"). wgpu reports that
//! link failure as an internal error, not a validation error, so the probe
//! has to catch both.
//!
//! Upstream also bails before creating a device when the adapter doesn't
//! report `VERTEX_STORAGE`. That isn't ported: a GL adapter without it draws
//! with texture instance data (`WgpuContext::requires_texture_instance_data`),
//! which never reads a storage buffer, so it is usable and needs no probe.
//!
//! See <https://github.com/zed-industries/zed/issues/50996> and
//! <https://github.com/gfx-rs/wgpu/issues/9487>.

use crate::WgpuContext;
use crate::fast::error_scopes::ErrorScopes;

const PROBE_SHADER: &str = "
    struct Probe { v: vec4<f32> }
    @group(0) @binding(0) var<storage, read> b_probe: array<Probe>;

    @vertex
    fn vs_probe(@builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {
        return b_probe[i].v;
    }

    @fragment
    fn fs_probe() -> @location(0) vec4<f32> {
        return vec4<f32>(1.0);
    }
";

/// Whether the renderer has to draw with texture instance data on `adapter`,
/// or an error if it can't draw there at all.
pub(crate) async fn needs_texture_instance_data(
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> anyhow::Result<bool> {
    if WgpuContext::requires_texture_instance_data(adapter) {
        return Ok(true);
    }
    let info = adapter.get_info();
    without_vertex_storage(info.backend, probe_pipeline(device, format).await)
}

fn without_vertex_storage(
    backend: wgpu::Backend,
    probed: anyhow::Result<()>,
) -> anyhow::Result<bool> {
    match probed {
        Ok(()) => Ok(false),
        Err(error) if backend == wgpu::Backend::Gl => {
            log::warn!("drawing with texture instance data: {error:#}");
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

async fn probe_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> anyhow::Result<()> {
    let errors = ErrorScopes::open(device);

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vertex_storage_probe"),
        source: wgpu::ShaderSource::Wgsl(PROBE_SHADER.into()),
    });
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vertex_storage_probe_bind_group_layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vertex_storage_probe_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let _pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("vertex_storage_probe"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_probe"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_probe"),
            targets: &[Some(format.into())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    if let Some(error) = errors.close().await {
        anyhow::bail!("vertex-storage pipeline probe failed: {error}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{needs_texture_instance_data, probe_pipeline, without_vertex_storage};

    /// The first adapter wgpu offers without a surface and a device on it, or
    /// `None` when there is none (the test then skips).
    fn device() -> Option<(wgpu::Adapter, wgpu::Device)> {
        let instance = crate::fast::rounded_clip::headless_instance();
        let adapter = gpui::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let (device, _, _, _) = gpui::block_on(crate::WgpuContext::create_device(&adapter)).ok()?;
        Some((adapter, device))
    }

    #[test]
    fn probe_passes_on_an_adapter_with_vertex_storage() {
        let Some((adapter, device)) = device() else {
            return;
        };
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let has_vertex_storage = adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::VERTEX_STORAGE);
        if has_vertex_storage {
            gpui::block_on(probe_pipeline(&device, format)).expect("probe pipeline compiles");
        }
        let needs_textures = gpui::block_on(needs_texture_instance_data(&adapter, &device, format))
            .expect("adapter can draw");
        assert_eq!(needs_textures, !has_vertex_storage);
    }

    #[test]
    fn only_a_gl_adapter_draws_without_vertex_storage() {
        let failed = || {
            Err(anyhow::anyhow!(
                "Too many vertex shader storage blocks (1/0)"
            ))
        };
        assert!(without_vertex_storage(wgpu::Backend::Gl, failed()).expect("GL has textures"));
        assert!(without_vertex_storage(wgpu::Backend::Vulkan, failed()).is_err());
        for backend in [wgpu::Backend::Gl, wgpu::Backend::Vulkan] {
            assert!(!without_vertex_storage(backend, Ok(())).expect("the probe passed"));
        }
    }
}
