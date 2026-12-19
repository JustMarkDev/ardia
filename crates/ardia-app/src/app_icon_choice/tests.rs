use super::*;

#[test]
fn variants_match_the_old_list_and_unknown_ids_fall_back() {
    let ids: Vec<&str> = VARIANTS.iter().map(|variant| variant.id).collect();
    assert_eq!(ids.len(), 14);
    assert_eq!(ids[0], "default");
    assert_eq!(VARIANTS.iter().filter(|variant| variant.flat).count(), 7);
    assert!(VARIANTS.iter().skip(1).all(|variant| {
        variant
            .artwork
            .is_some_and(|art| art.starts_with(b"\x89PNG"))
    }));
    assert_eq!(checked(Some("plum")), "plum");
    assert_eq!(checked(Some("nope")), "default");
    assert_eq!(checked(None), "default");
}

#[test]
fn tinted_clear_and_dev_builds_show_the_default_icon() {
    assert_eq!(shown_for("plum", None, None), "plum");
    assert_eq!(shown_for("plum", Some("TintedDark"), None), "default");
    assert_eq!(shown_for("plum", Some("ClearLight"), None), "default");
    assert_eq!(shown_for("plum", Some("RegularDark"), None), "plum");
    assert_eq!(shown_for("plum", None, Some(DEV_BUNDLE_ICON)), "default");
}

#[test]
fn every_picked_icon_has_a_taskbar_icon_with_every_windows_size() {
    assert!(taskbar_ico("default").is_none());
    assert!(taskbar_ico("not-an-icon").is_none());
    for variant in VARIANTS.iter().filter(|variant| variant.artwork.is_some()) {
        let ico = taskbar_ico(variant.id).unwrap();
        assert_eq!(&ico[..4], &[0, 0, 1, 0], "{}", variant.id);
        let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
        assert_eq!(count, TASKBAR_ICON_SIDES.len(), "{}", variant.id);
        let sides: Vec<u32> = (0..count)
            .map(|entry| match ico[6 + entry * 16] {
                0 => 256,
                side => u32::from(side),
            })
            .collect();
        assert_eq!(sides, TASKBAR_ICON_SIDES.to_vec(), "{}", variant.id);
        let largest = image::load_from_memory_with_format(&ico, image::ImageFormat::Ico)
            .unwrap()
            .to_rgba8();
        assert_eq!((largest.width(), largest.height()), (256, 256));
        assert!(largest.pixels().any(|pixel| pixel[3] == 255));
    }
}

#[test]
fn shrinking_keeps_the_colour_of_edges_that_fade_into_transparency() {
    let half_red = image::RgbaImage::from_fn(8, 8, |x, _| {
        if x < 4 {
            image::Rgba([255, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    let small = shrink_premultiplied(&half_red, 3);
    assert!(small.pixels().any(|pixel| pixel[3] > 0 && pixel[3] < 255));
    for pixel in small.pixels() {
        match pixel[3] {
            0 => assert_eq!(pixel.0, [0, 0, 0, 0]),
            _ => assert_eq!((pixel[0] >= 250, pixel[1], pixel[2]), (true, 0, 0)),
        }
    }
    assert_eq!(shrink_premultiplied(&half_red, 8), half_red);
}

#[test]
fn the_plum_icon_keeps_bright_edges_when_shrunk_for_windows_and_settings() {
    let plum = VARIANTS
        .iter()
        .find(|variant| variant.id == "plum")
        .and_then(|variant| variant.artwork)
        .unwrap();
    let source = image::load_from_memory_with_format(plum, image::ImageFormat::Png)
        .unwrap()
        .to_rgba8();
    let straight =
        image::imageops::resize(&source, 128, 128, image::imageops::FilterType::Triangle);
    let shrunk = shrink_premultiplied(&source, 128);
    let edge_brightness = |image: &image::RgbaImage| {
        let edges: Vec<u32> = image
            .pixels()
            .filter(|pixel| (32..224).contains(&pixel[3]))
            .map(|pixel| u32::from(pixel[0].max(pixel[1]).max(pixel[2])))
            .collect();
        assert!(!edges.is_empty(), "plum has translucent edges at 128 px");
        edges.iter().sum::<u32>() / edges.len() as u32
    };
    let opaque_brightness = {
        let opaque: Vec<u32> = shrunk
            .pixels()
            .filter(|pixel| pixel[3] == 255)
            .map(|pixel| u32::from(pixel[0].max(pixel[1]).max(pixel[2])))
            .collect();
        opaque.iter().sum::<u32>() / opaque.len() as u32
    };
    let darkened = edge_brightness(&straight);
    let kept = edge_brightness(&shrunk);
    assert!(
        kept > darkened + 20,
        "premultiplied edges {kept}, straight edges {darkened}"
    );
    assert!(
        kept * 10 >= opaque_brightness * 7,
        "edges {kept} stay near the opaque body {opaque_brightness}"
    );
}

#[test]
fn stale_publication_after_invalidation_is_rejected() {
    let state = AtomicU64::new(pack_current(0, UNSET_SLOT));
    let (stale_epoch, slot) = unpack_current(state.load(Ordering::Acquire));
    assert_eq!(stale_epoch, 0);
    assert_eq!(slot, UNSET_SLOT);

    invalidate_state(&state);
    assert!(!try_publish_state(&state, stale_epoch, 2));
    let (fresh_epoch, slot) = unpack_current(state.load(Ordering::Acquire));
    assert_eq!(fresh_epoch, 1);
    assert_eq!(slot, UNSET_SLOT);

    assert!(try_publish_state(&state, fresh_epoch, 3));
    assert_eq!(unpack_current(state.load(Ordering::Acquire)), (1, 3));
    assert!(!try_publish_state(&state, fresh_epoch, 4));
}

#[test]
fn every_preview_is_a_downscaled_rgba8_png() {
    let side = PREVIEW_PIXELS as u32;
    let preview = |id: &str| {
        let variant = VARIANTS.iter().find(|variant| variant.id == id)?;
        Some(render_preview(variant, 0))
    };
    for variant in &VARIANTS {
        let image = preview(variant.id).expect("every variant has a preview");
        assert!(image.bytes.starts_with(b"\x89PNG"));
        let decoded = image::load_from_memory_with_format(&image.bytes, image::ImageFormat::Png)
            .expect("valid png");
        assert_eq!(decoded.width(), side, "preview width for {}", variant.id);
        assert_eq!(decoded.height(), side, "preview height for {}", variant.id);
        assert_eq!(decoded.color(), image::ColorType::Rgba8);
    }
    let default_img = preview("default").expect("default preview");
    let plum_img = preview("plum").expect("plum preview");
    let flat_img = preview("default-flat").expect("default-flat preview");
    assert_ne!(default_img.bytes, plum_img.bytes);
    assert_ne!(default_img.bytes, flat_img.bytes);
}

type RenderLog = Vec<(&'static str, std::thread::ThreadId)>;
static RENDERED_ON: crate::control_scope::PerScope<RenderLog> =
    crate::control_scope::PerScope::new();

fn tiny_preview(variant: &Variant, _: u64) -> Arc<gpui::Image> {
    RENDERED_ON.with(|log| log.push((variant.id, std::thread::current().id())));
    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1]))
}

fn ready_signal() -> (Ready, std::sync::mpsc::Receiver<()>) {
    let (send, receive) = std::sync::mpsc::channel();
    (Box::new(move || send.send(()).expect("ready")), receive)
}

#[test]
fn a_cold_picker_renders_placeholders_and_every_preview_arrives_from_a_worker() {
    static COLD: Previews = Previews::new(tiny_preview);
    let caller = std::thread::current().id();
    let (ready, arrived) = ready_signal();
    let cold = COLD.choices(ready);
    assert_eq!(cold.len(), VARIANTS.len());
    assert!(cold.iter().all(|choice| choice.preview.is_none()));
    arrived
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the worker announces the previews");
    let (ready, _) = ready_signal();
    let warm = COLD.choices(ready);
    assert!(warm.iter().all(|choice| choice.preview.is_some()));
    let rendered = RENDERED_ON.with(|log| log.clone());
    assert!(rendered.iter().any(|(id, _)| *id == "default"));
    assert!(rendered.iter().all(|(_, thread)| *thread != caller));
}

fn restyled_mid_render(variant: &Variant, bits: u64) -> Arc<gpui::Image> {
    if variant.artwork.is_none() {
        RESTYLED.clear_default();
    }
    tiny_preview(variant, bits)
}

static RESTYLED: Previews = Previews::new(restyled_mid_render);

#[test]
fn a_default_preview_rendered_before_a_restyle_is_dropped() {
    let (ready, arrived) = ready_signal();
    RESTYLED.warm(vec![(&VARIANTS[0], 0), (&VARIANTS[1], 0)], Some(ready));
    arrived
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the worker finishes");
    assert!(RESTYLED.cached(("default", 0)).is_none());
    assert!(RESTYLED.cached((VARIANTS[1].id, 0)).is_some());
}

#[test]
fn a_default_preview_cannot_land_after_a_restyle_that_raced_its_store() {
    static RACED: Previews = Previews::new(tiny_preview);
    let epoch = RACED.default_epoch().expect("epoch");
    RACED.clear_default();
    let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![2]));
    assert!(!RACED.store(("default", 0), epoch, Arc::clone(&image)));
    assert!(RACED.cached(("default", 0)).is_none());
    assert!(RACED.store((VARIANTS[1].id, 0), epoch, image));
    let fresh = RACED.default_epoch().expect("epoch");
    let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![3]));
    assert!(RACED.store(("default", 0), fresh, image));
}
