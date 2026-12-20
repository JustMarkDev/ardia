use crate::auto_clean_up::{RETRY_FLOOR_MS, timer_delay};
use crate::history::HistoryEntry;
use crate::model::Frame;
use crate::window_fit::{Display, Rect, fit_on_displays};

#[kani::proof]
#[kani::unwind(1)]
fn cleanup_delay() {
    let at: i64 = kani::any();
    let now: i64 = kani::any();
    let swept = kani::any();
    let floor = if swept { RETRY_FLOOR_MS } else { 0 };
    let delta = i128::from(at) - i128::from(now);
    let expected = delta.clamp(i128::from(floor), i128::from(i64::MAX));
    assert_eq!(i128::from(timer_delay(at, now, swept)), expected);
}

#[kani::proof]
#[kani::unwind(3)]
fn history_frecency() {
    let entry = HistoryEntry {
        url: String::new(),
        title: String::new(),
        favicon: None,
        visits: kani::any(),
        last_visit: kani::any(),
        visit_times: Vec::new(),
    };
    let score = entry.frecency(kani::any());
    assert!(score.is_finite() && score >= 10.0 && score <= 100.0 * f64::from(u32::MAX));
}

#[kani::proof]
#[kani::unwind(5)]
fn frame_bounds() {
    let frame = Frame::new(kani::any(), kani::any(), kani::any(), kani::any());
    let finite = |v: f64| v.to_bits() >> 52 & 0x7ff != 0x7ff;
    assert_eq!(
        frame.is_valid(),
        finite(frame.x)
            && finite(frame.y)
            && frame.width > 0.0
            && frame.width <= f64::MAX
            && frame.height > 0.0
            && frame.height <= f64::MAX
    );
}

#[allow(dead_code)]
pub fn hash_seed() -> std::hash::RandomState {
    let seeds = kani::arbitrary::any_slice_ref_unbounded::<std::hash::RandomState>();
    kani::assume(seeds.len() == 1);
    seeds[0].clone()
}

#[allow(dead_code)]
pub fn hasher(_: &std::hash::RandomState) -> std::hash::DefaultHasher {
    std::hash::DefaultHasher::new()
}

#[kani::proof]
#[kani::unwind(4)]
fn percent_triplet() {
    let bytes: [u8; 3] = kani::any();
    let at: usize = kani::any();
    let result = ardia_browsing_core::air_traffic::hex_byte_for_proof(&bytes, at);
    assert_eq!(
        result.is_some(),
        at == 0 && bytes[0] == b'%' && bytes[1].is_ascii_hexdigit() && bytes[2].is_ascii_hexdigit()
    );
    if let Some(value) = result {
        let nibble = |b: u8| {
            if b.is_ascii_digit() {
                b - b'0'
            } else {
                b.to_ascii_lowercase() - b'a' + 10
            }
        };
        assert_eq!(value, (nibble(bytes[1]) << 4) | nibble(bytes[2]));
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn counter_digits() {
    let bytes: [u8; 4] = kani::any();
    kani::assume(bytes.is_ascii());
    let text = std::str::from_utf8(&bytes).unwrap();
    let parsed = crate::sync_engine::hlc::counter_for_proof(text);
    let mut expected = 0u64;
    for byte in bytes {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'z' => byte - b'a' + 10,
            _ => {
                assert!(parsed.is_none());
                return;
            }
        };
        expected = expected * 36 + u64::from(digit);
    }
    assert_eq!(parsed, Some(expected));
    assert!(expected < 36u64.pow(4));
}

#[kani::proof]
#[kani::unwind(10)]
fn engine_mute_settles() {
    use crate::mute::engine_mute_model::{STEPS, World};
    let mut world = World::fresh(kani::any(), kani::any());
    for _ in 0..5 {
        let pick: usize = kani::any_where(|pick: &usize| *pick < STEPS.len());
        world.step(STEPS[pick]);
    }
    world.check_settles();
}

#[kani::proof]
#[kani::unwind(10)]
fn engine_zoom_settles() {
    use crate::zoom::engine_zoom_model::{STEPS, World};
    let mut world = World::fresh();
    for _ in 0..4 {
        let pick: usize = kani::any_where(|pick: &usize| *pick < STEPS.len());
        world.step(STEPS[pick]);
    }
    world.check_settles();
}

fn small(lowest: i8) -> f64 {
    let value: i8 = kani::any();
    kani::assume((lowest..=6).contains(&value));
    f64::from(value)
}

fn small_rect(lowest_side: i8) -> Rect {
    Rect {
        x: small(-4),
        y: small(-4),
        w: small(lowest_side),
        h: small(lowest_side),
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn saved_frames_land_inside_a_connected_visible_area() {
    let saved = small_rect(-1);
    let first = small_rect(1);
    let second = small_rect(1);
    let displays = [
        Display {
            bounds: first,
            visible: first,
        },
        Display {
            bounds: second,
            visible: second,
        },
    ];
    let connected: bool = kani::any();
    let displays = if connected {
        &displays[..]
    } else {
        &displays[..1]
    };
    let primary: Option<bool> = kani::any();
    let fitted = fit_on_displays(saved, displays, primary.map(usize::from));
    if saved.w > 0.0 && saved.h > 0.0 {
        let (index, placed) = fitted.expect("a connected display");
        let visible = displays[index].visible;
        assert!(visible.holds(placed));
        assert!(placed.w == saved.w.min(visible.w) && placed.h == saved.h.min(visible.h));
        if visible.holds(saved)
            && displays
                .iter()
                .all(|other| other.bounds.overlap(saved) <= visible.overlap(saved))
        {
            assert!(placed == saved);
        }
    } else {
        assert!(fitted.is_none());
    }
}

#[kani::proof]
#[kani::unwind(4)]
#[kani::stub(std::hash::RandomState::new, crate::proofs::hash_seed)]
fn window_equality_ignores_only_the_command_bar() {
    use crate::ids::{ProfileId, TabId, WindowId};
    use crate::windows::{BrowserWindow, CommandBarPlacementState, WindowKind};
    let symbolic = || {
        let kind = if kani::any() {
            WindowKind::Main
        } else {
            WindowKind::Incognito
        };
        let mut window = BrowserWindow {
            id: WindowId::new("w"),
            kind,
            profile_id: ProfileId::new("p"),
            tab_ids: Vec::new(),
            active_tab_ids: Default::default(),
            tab_layout: None,
            auto_hide_tabs: kani::any(),
            frame: None,
            restored_frame: None,
            maximized: kani::any(),
            full_screen: kani::any(),
            display: None,
            created_at: kani::any(),
            opens_behind: None,
            profiles_left_at: Default::default(),
            emptied_profiles: Vec::new(),
            docks: Default::default(),
            chrome: Default::default(),
            extra: Default::default(),
        };
        if kani::any() {
            window.tab_ids.push(TabId::new("t"));
        }
        window.chrome.sidebar_peeking = kani::any();
        window.chrome.pager_offset = kani::any();
        window.chrome.popover_generation = kani::any();
        window.chrome.downloads_open = kani::any();
        window.chrome.link_pointer = kani::any();
        window.chrome.command_bar.open = kani::any();
        window.chrome.command_bar.placement = if kani::any() {
            CommandBarPlacementState::Centred
        } else {
            CommandBarPlacementState::Field
        };
        if kani::any() {
            window.chrome.command_bar.initial_text.push('x');
        }
        window
    };
    let new = symbolic();
    let old = symbolic();
    let mut put_back = new.clone();
    put_back.chrome.command_bar = old.chrome.command_bar.clone();
    assert_eq!(new.eq_ignoring_command_bar(&old), put_back == old);
}
