pub(crate) struct ErrorScopes([wgpu::ErrorScopeGuard; 3]);

impl ErrorScopes {
    pub(crate) fn open(device: &wgpu::Device) -> Self {
        Self(
            [
                wgpu::ErrorFilter::Internal,
                wgpu::ErrorFilter::OutOfMemory,
                wgpu::ErrorFilter::Validation,
            ]
            .map(|kind| device.push_error_scope(kind)),
        )
    }

    pub(crate) async fn close(self) -> Option<wgpu::Error> {
        let [internal, out_of_memory, validation] = self.0;
        let validation = validation.pop().await;
        let out_of_memory = out_of_memory.pop().await;
        let internal = internal.pop().await;
        validation.or(out_of_memory).or(internal)
    }
}
