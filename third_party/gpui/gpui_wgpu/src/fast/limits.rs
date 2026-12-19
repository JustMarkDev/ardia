pub(crate) fn clamp_unused_limits(
    mut required: wgpu::Limits,
    adapter: &wgpu::Limits,
) -> wgpu::Limits {
    macro_rules! at_most_adapter {
        ($($field:ident),* $(,)?) => {
            $(required.$field = required.$field.min(adapter.$field);)*
        };
    }
    at_most_adapter!(
        max_storage_textures_per_shader_stage,
        max_storage_textures_in_vertex_stage,
        max_storage_textures_in_fragment_stage,
        max_compute_workgroup_storage_size,
        max_compute_invocations_per_workgroup,
        max_compute_workgroup_size_x,
        max_compute_workgroup_size_y,
        max_compute_workgroup_size_z,
        max_compute_workgroups_per_dimension,
    );
    required
}

#[cfg(test)]
mod tests {
    use super::clamp_unused_limits;

    fn gl_4_1_without_compute() -> wgpu::Limits {
        wgpu::Limits {
            max_storage_buffers_per_shader_stage: 8,
            max_storage_buffer_binding_size: 128 << 20,
            max_storage_textures_per_shader_stage: 0,
            max_storage_textures_in_vertex_stage: 0,
            max_storage_textures_in_fragment_stage: 0,
            max_compute_workgroup_storage_size: 0,
            max_compute_invocations_per_workgroup: 0,
            max_compute_workgroup_size_x: 0,
            max_compute_workgroup_size_y: 0,
            max_compute_workgroup_size_z: 0,
            max_compute_workgroups_per_dimension: 0,
            ..wgpu::Limits::downlevel_defaults()
        }
    }

    fn failing_limits(required: &wgpu::Limits, adapter: &wgpu::Limits) -> Vec<&'static str> {
        let mut failing = Vec::new();
        required.check_limits_with_fail_fn(adapter, false, |name, _, _| failing.push(name));
        failing
    }

    #[test]
    fn a_gl_adapter_without_compute_meets_the_clamped_limits() {
        let adapter = gl_4_1_without_compute();
        let required = wgpu::Limits::downlevel_defaults()
            .using_resolution(adapter.clone())
            .using_alignment(adapter.clone());
        assert!(
            !failing_limits(&required, &adapter).is_empty(),
            "downlevel_defaults() alone asks for compute"
        );
        let clamped = clamp_unused_limits(required, &adapter);
        assert_eq!(failing_limits(&clamped, &adapter), Vec::<&str>::new());
    }

    #[test]
    fn an_adapter_that_met_every_limit_gets_them_unchanged() {
        let adapter = wgpu::Limits::default();
        let required = wgpu::Limits::downlevel_defaults();
        assert_eq!(clamp_unused_limits(required.clone(), &adapter), required);
    }

    #[test]
    fn the_limits_gpui_uses_are_not_lowered() {
        let adapter = wgpu::Limits {
            max_storage_buffers_per_shader_stage: 0,
            ..gl_4_1_without_compute()
        };
        let clamped = clamp_unused_limits(wgpu::Limits::downlevel_defaults(), &adapter);
        assert_eq!(
            failing_limits(&clamped, &adapter),
            vec!["max_storage_buffers_per_shader_stage"]
        );
    }
}
