use ardia_state::WindowId;

#[derive(Default)]
pub(crate) struct GeometryCache;

impl GeometryCache {
    pub(crate) fn remove(&mut self, _: &WindowId) {}
}
