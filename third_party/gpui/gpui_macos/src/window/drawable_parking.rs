//! Shrinks a hidden window's drawables so their memory goes back to the system.
//!
//! A `CAMetalLayer` keeps a pool of full-window drawables. Changing its
//! `drawableSize` releases the pooled drawables of the old size, while the one
//! on screen stays the layer's contents until the next frame replaces it. So a
//! hidden window parks at a tiny drawable size and keeps showing its last frame,
//! and it gets its full size back before drawing again.

use super::renderer::{self, Renderer};
use gpui::{DevicePixels, Size, size};

pub(super) const PARKED_DRAWABLE_SIZE: Size<DevicePixels> = size(DevicePixels(1), DevicePixels(1));

const PARK_DRAWABLES_ENV: &str = "ARDIA_GPUI_PARK_DRAWABLES";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParkReason {
    Occlusion,
    Idle,
    ResizedIdle,
}

#[derive(Debug)]
pub(super) struct DrawableParking {
    enabled: bool,
    parked: Option<(Size<DevicePixels>, ParkReason)>,
    pool_user: Option<renderer::InstanceBufferPoolUser>,
}

impl Default for DrawableParking {
    fn default() -> Self {
        Self {
            enabled: true,
            parked: None,
            pool_user: None,
        }
    }
}

impl DrawableParking {
    pub(super) fn from_env() -> Self {
        Self::from_setting(std::env::var(PARK_DRAWABLES_ENV).ok().as_deref())
    }

    pub(super) fn from_setting(setting: Option<&str>) -> Self {
        Self {
            enabled: setting != Some("0"),
            parked: None,
            pool_user: None,
        }
    }

    pub(super) fn sharing(mut self, instance_buffer_pool: &renderer::Context) -> Self {
        self.pool_user = Some(renderer::InstanceBufferPool::register_user(
            instance_buffer_pool,
        ));
        self
    }

    fn release_pool(&self, instance_buffer_pool: &renderer::Context) {
        if let Some(user) = &self.pool_user {
            user.set_idle(true);
        }
        instance_buffer_pool.lock().shrink_if_every_user_idle();
    }

    pub(super) fn is_parked(&self) -> bool {
        self.parked.is_some()
    }

    pub(super) fn is_occlusion_parked(&self) -> bool {
        matches!(self.parked, Some((_, ParkReason::Occlusion)))
    }

    pub(super) fn is_idle_parked(&self) -> bool {
        matches!(
            self.parked,
            Some((_, ParkReason::Idle | ParkReason::ResizedIdle))
        )
    }

    pub(super) fn park(&mut self, current: Size<DevicePixels>) -> Option<Size<DevicePixels>> {
        if !self.enabled {
            return None;
        }
        if let Some((_, reason)) = &mut self.parked {
            let upgraded = *reason != ParkReason::Occlusion;
            *reason = ParkReason::Occlusion;
            return upgraded.then_some(PARKED_DRAWABLE_SIZE);
        }
        if area(current) <= area(PARKED_DRAWABLE_SIZE) {
            return None;
        }
        self.parked = Some((current, ParkReason::Occlusion));
        Some(PARKED_DRAWABLE_SIZE)
    }

    pub(super) fn can_park_idle(&self) -> bool {
        self.enabled && !self.is_parked()
    }

    pub(super) fn park_idle(&mut self, current: Size<DevicePixels>) -> Option<Size<DevicePixels>> {
        if !self.can_park_idle() || area(current) <= area(PARKED_DRAWABLE_SIZE) {
            return None;
        }
        self.parked = Some((current, ParkReason::Idle));
        Some(PARKED_DRAWABLE_SIZE)
    }

    pub(super) fn unpark(&mut self) -> Option<(Size<DevicePixels>, bool)> {
        self.parked
            .take()
            .map(|(full_size, reason)| (full_size, reason != ParkReason::Idle))
    }

    pub(super) fn resize(&mut self, new_size: Size<DevicePixels>) -> Option<Size<DevicePixels>> {
        match &mut self.parked {
            Some((full_size, reason)) => {
                if *full_size != new_size && *reason == ParkReason::Idle {
                    *reason = ParkReason::ResizedIdle;
                }
                *full_size = new_size;
                None
            }
            None => Some(new_size),
        }
    }
}

pub(super) fn park_layer(
    parking: &mut DrawableParking,
    renderer: &mut Renderer,
    instance_buffer_pool: &renderer::Context,
) {
    let Some(current) = layer_drawable_size(renderer) else {
        return;
    };
    if let Some(parked_size) = parking.park(current) {
        renderer.update_drawable_size(parked_size);
        parking.release_pool(instance_buffer_pool);
    }
}

pub(super) fn park_layer_idle(
    parking: &mut DrawableParking,
    renderer: &mut Renderer,
    instance_buffer_pool: &renderer::Context,
) -> bool {
    let Some(current) = layer_drawable_size(renderer) else {
        return false;
    };
    if let Some(parked_size) = parking.park_idle(current) {
        renderer.set_drawable_size(parked_size, false);
        parking.release_pool(instance_buffer_pool);
        return true;
    }
    false
}

pub(super) fn unpark_layer(parking: &mut DrawableParking, renderer: &mut Renderer) -> bool {
    match parking.unpark() {
        Some((full_size, clear_layers)) => {
            if let Some(user) = &parking.pool_user {
                user.set_idle(false);
            }
            renderer.set_drawable_size(full_size, clear_layers);
            true
        }
        None => false,
    }
}

pub(super) fn update_can_draw(
    parking: &mut DrawableParking,
    renderer: &mut Renderer,
    drawable: Size<DevicePixels>,
) -> bool {
    if parking.is_idle_parked() {
        unpark_layer(parking, renderer);
        return false;
    }
    if parking.is_parked() || area(drawable) > area(PARKED_DRAWABLE_SIZE) {
        return true;
    }
    layer_drawable_size(renderer).is_none_or(|layer| area(layer) <= area(PARKED_DRAWABLE_SIZE))
}

pub(super) fn acquired_can_draw(
    parking: &mut DrawableParking,
    renderer: &mut Renderer,
    drawable: Size<DevicePixels>,
) -> bool {
    !parking.is_occlusion_parked() && update_can_draw(parking, renderer, drawable)
}

pub(super) fn layer_drawable_size(renderer: &Renderer) -> Option<Size<DevicePixels>> {
    let drawable_size = renderer.layer()?.drawableSize();
    Some(size(
        DevicePixels(drawable_size.width.round() as i32),
        DevicePixels(drawable_size.height.round() as i32),
    ))
}

fn area(size: Size<DevicePixels>) -> i64 {
    i64::from(size.width.0.max(0)) * i64::from(size.height.0.max(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::Message;

    fn device_size(width: i32, height: i32) -> Size<DevicePixels> {
        size(DevicePixels(width), DevicePixels(height))
    }

    #[test]
    fn parking_shrinks_the_drawables_and_unparking_restores_them() {
        let mut parking = DrawableParking::default();
        assert_eq!(
            parking.park(device_size(2400, 1520)),
            Some(PARKED_DRAWABLE_SIZE)
        );
        assert!(parking.is_parked());
        assert_eq!(parking.park(PARKED_DRAWABLE_SIZE), None, "already parked");
        assert_eq!(parking.unpark(), Some((device_size(2400, 1520), true)));
        assert!(!parking.is_parked());
        assert_eq!(parking.unpark(), None, "nothing left to restore");
    }

    #[test]
    fn disabled_parking_leaves_the_drawables_alone() {
        let mut parking = DrawableParking::from_setting(Some("0"));
        assert!(!parking.can_park_idle());
        assert_eq!(parking.park(device_size(2400, 1520)), None);
        assert_eq!(parking.park_idle(device_size(2400, 1520)), None);
        assert!(!parking.is_parked());
    }

    #[test]
    fn idle_wake_preserves_tiles_unless_the_window_resized() {
        let mut parking = DrawableParking::default();
        let full = device_size(640, 400);
        assert!(parking.can_park_idle());
        parking.park_idle(full);
        assert!(!parking.can_park_idle());
        assert_eq!(parking.resize(full), None);
        assert_eq!(parking.unpark(), Some((full, false)));
        parking.park_idle(full);
        assert_eq!(parking.resize(device_size(800, 500)), None);
        assert!(parking.is_idle_parked());
        assert_eq!(parking.unpark(), Some((device_size(800, 500), true)));
    }

    #[test]
    fn idle_parking_upgrades_to_occlusion_and_unparks_to_full_size() {
        let mut parking = DrawableParking::default();
        assert_eq!(
            parking.park_idle(device_size(2880, 1730)),
            Some(PARKED_DRAWABLE_SIZE)
        );
        assert!(parking.is_idle_parked());
        assert!(!parking.is_occlusion_parked());
        assert_eq!(
            parking.park(PARKED_DRAWABLE_SIZE),
            Some(PARKED_DRAWABLE_SIZE)
        );
        assert!(parking.is_occlusion_parked());
        assert!(!parking.is_idle_parked());
        assert_eq!(parking.unpark(), Some((device_size(2880, 1730), true)));
        assert!(!parking.is_parked());
    }

    #[test]
    fn a_layer_without_drawables_is_not_parked() {
        let mut parking = DrawableParking::default();
        assert_eq!(parking.park(device_size(0, 0)), None);
        assert_eq!(parking.park(PARKED_DRAWABLE_SIZE), None);
        assert!(!parking.is_parked());
    }

    fn layer_size(renderer: &Renderer) -> Size<DevicePixels> {
        let size = renderer.layer().unwrap().drawableSize();
        device_size(size.width as i32, size.height as i32)
    }

    #[test]
    fn a_parked_layer_draws_at_its_full_size_once_unparked() {
        let pool = renderer::Context::default();
        let mut renderer = renderer::new_renderer(pool.clone(), false, false, false).unwrap();
        renderer.update_drawable_size(device_size(640, 400));
        let mut parking = DrawableParking::default();

        park_layer(&mut parking, &mut renderer, &pool);
        assert_eq!(layer_size(&renderer), PARKED_DRAWABLE_SIZE);
        park_layer(&mut parking, &mut renderer, &pool);
        assert!(parking.is_parked(), "parking twice keeps the full size");

        assert!(unpark_layer(&mut parking, &mut renderer));
        assert_eq!(layer_size(&renderer), device_size(640, 400));
        let drawable = super::super::frame_drawable::Acquisition::default()
            .acquire(
                renderer.layer().unwrap().retain(),
                std::time::Duration::from_secs(5),
            )
            .unwrap();
        let texture = objc2_quartz_core::CAMetalDrawable::texture(&*drawable);
        assert_eq!(
            (
                objc2_metal::MTLTexture::width(&*texture),
                objc2_metal::MTLTexture::height(&*texture)
            ),
            (640, 400),
            "the first frame after unparking gets a full-size drawable"
        );
        assert!(!unpark_layer(&mut parking, &mut renderer));
    }

    fn texture_size(
        drawable: &objc2::runtime::ProtocolObject<dyn objc2_quartz_core::CAMetalDrawable>,
    ) -> Size<DevicePixels> {
        let texture = objc2_quartz_core::CAMetalDrawable::texture(drawable);
        device_size(
            objc2_metal::MTLTexture::width(&*texture) as i32,
            objc2_metal::MTLTexture::height(&*texture) as i32,
        )
    }

    #[test]
    fn a_display_link_update_never_draws_into_a_drawable_taken_while_parked() {
        let pool = renderer::Context::default();
        let mut renderer = renderer::new_renderer(pool.clone(), false, false, false).unwrap();
        renderer.update_drawable_size(device_size(640, 400));
        let mut parking = DrawableParking::default();
        assert!(park_layer_idle(&mut parking, &mut renderer, &pool));

        let waking = renderer.layer().unwrap().nextDrawable().unwrap();
        let queued = renderer.layer().unwrap().nextDrawable().unwrap();
        assert_eq!(texture_size(&waking), PARKED_DRAWABLE_SIZE);
        assert_eq!(texture_size(&queued), PARKED_DRAWABLE_SIZE);

        assert!(
            !update_can_draw(&mut parking, &mut renderer, texture_size(&waking)),
            "the update that wakes an idle window only unparks it"
        );
        assert!(!parking.is_parked());
        assert_eq!(layer_size(&renderer), device_size(640, 400));
        assert!(
            !update_can_draw(&mut parking, &mut renderer, texture_size(&queued)),
            "a drawable the link took before unparking would stretch one pixel over the window"
        );

        let fresh = renderer.layer().unwrap().nextDrawable().unwrap();
        assert_eq!(texture_size(&fresh), device_size(640, 400));
        assert!(update_can_draw(
            &mut parking,
            &mut renderer,
            texture_size(&fresh)
        ));
    }

    #[test]
    fn a_window_sized_like_a_parked_layer_still_draws() {
        let pool = renderer::Context::default();
        let mut renderer = renderer::new_renderer(pool.clone(), false, false, false).unwrap();
        renderer.update_drawable_size(PARKED_DRAWABLE_SIZE);
        let mut parking = DrawableParking::default();
        assert!(update_can_draw(
            &mut parking,
            &mut renderer,
            PARKED_DRAWABLE_SIZE
        ));
        assert!(acquired_can_draw(
            &mut parking,
            &mut renderer,
            PARKED_DRAWABLE_SIZE
        ));
    }

    #[test]
    fn acquired_drawables_taken_while_parked_never_draw() {
        let pool = renderer::Context::default();
        let mut renderer = renderer::new_renderer(pool.clone(), false, false, false).unwrap();
        renderer.update_drawable_size(device_size(640, 400));
        let mut parking = DrawableParking::default();

        park_layer(&mut parking, &mut renderer, &pool);
        let occluded = renderer.layer().unwrap().nextDrawable().unwrap();
        assert_eq!(texture_size(&occluded), PARKED_DRAWABLE_SIZE);
        assert!(!acquired_can_draw(
            &mut parking,
            &mut renderer,
            texture_size(&occluded)
        ));
        assert!(parking.is_occlusion_parked());

        assert!(unpark_layer(&mut parking, &mut renderer));
        assert!(!acquired_can_draw(
            &mut parking,
            &mut renderer,
            texture_size(&occluded)
        ));

        assert!(park_layer_idle(&mut parking, &mut renderer, &pool));
        let idle = renderer.layer().unwrap().nextDrawable().unwrap();
        assert_eq!(texture_size(&idle), PARKED_DRAWABLE_SIZE);
        assert!(!acquired_can_draw(
            &mut parking,
            &mut renderer,
            texture_size(&idle)
        ));
        assert!(!parking.is_parked());
        assert_eq!(layer_size(&renderer), device_size(640, 400));

        let fresh = renderer.layer().unwrap().nextDrawable().unwrap();
        assert_eq!(texture_size(&fresh), device_size(640, 400));
        assert!(acquired_can_draw(
            &mut parking,
            &mut renderer,
            texture_size(&fresh)
        ));
    }

    #[test]
    fn a_resize_while_parked_is_applied_on_unpark() {
        let mut parking = DrawableParking::default();
        parking.park(device_size(2400, 1520));
        assert_eq!(parking.resize(device_size(1800, 1200)), None);
        assert_eq!(parking.unpark(), Some((device_size(1800, 1200), true)));
        assert_eq!(
            parking.resize(device_size(1000, 800)),
            Some(device_size(1000, 800)),
            "an unparked layer resizes at once"
        );
    }

    #[test]
    fn one_window_parking_leaves_the_shared_pool_to_a_window_still_drawing() {
        let pool = renderer::Context::default();
        let mut windows = (0..3)
            .map(|_| {
                let mut renderer =
                    renderer::new_renderer(pool.clone(), false, false, false).unwrap();
                renderer.update_drawable_size(device_size(640, 400));
                (DrawableParking::default().sharing(&pool), renderer)
            })
            .collect::<Vec<_>>();
        let (first, rest) = windows.split_first_mut().unwrap();
        let (second, rest) = rest.split_first_mut().unwrap();
        let animating = &mut rest[0];

        park_layer_idle(&mut first.0, &mut first.1, &pool);
        assert!(!pool.lock().every_user_idle());
        park_layer(&mut second.0, &mut second.1, &pool);
        assert!(
            !pool.lock().every_user_idle(),
            "the animating window still draws from the pool"
        );

        park_layer_idle(&mut animating.0, &mut animating.1, &pool);
        assert!(pool.lock().every_user_idle());
        assert!(unpark_layer(&mut first.0, &mut first.1));
        assert!(!pool.lock().every_user_idle());
        drop(windows);
        assert!(pool.lock().every_user_idle());
    }
}
