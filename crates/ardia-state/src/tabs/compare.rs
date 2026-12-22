use super::Tab;
#[cfg(any(kani, test))]
use crate::model::TabPin;
#[cfg(any(kani, test))]
use crate::{ProfileId, TabId, WindowId};

impl Tab {
    pub fn eq_ignoring_last_active(&self, other: &Tab) -> bool {
        let Tab {
            id,
            window_id,
            profile_id,
            profile_generation,
            url,
            opening_link,
            title,
            favicon,
            pin,
            muted,
            zoom,
            custom_title,
            custom_icon,
            tile_letters,
            pinned_url,
            pinned_favicon,
            reopen_at_pinned_url,
            page,
            opener_id,
            close_return_to,
            link_opener_id,
            live_item,
            pin_key,
            container_id,
            engine,
            chrome_opened,
            created_at,
            last_active_at: _,
            restored_at,
            unseen,
            live,
            extra,
        } = self;
        *id == other.id
            && *window_id == other.window_id
            && *profile_id == other.profile_id
            && *profile_generation == other.profile_generation
            && *url == other.url
            && *opening_link == other.opening_link
            && *title == other.title
            && *favicon == other.favicon
            && *pin == other.pin
            && *muted == other.muted
            && *zoom == other.zoom
            && *custom_title == other.custom_title
            && *custom_icon == other.custom_icon
            && *tile_letters == other.tile_letters
            && *pinned_url == other.pinned_url
            && *pinned_favicon == other.pinned_favicon
            && *reopen_at_pinned_url == other.reopen_at_pinned_url
            && *page == other.page
            && *opener_id == other.opener_id
            && *close_return_to == other.close_return_to
            && *link_opener_id == other.link_opener_id
            && *live_item == other.live_item
            && *pin_key == other.pin_key
            && *container_id == other.container_id
            && *engine == other.engine
            && *chrome_opened == other.chrome_opened
            && *created_at == other.created_at
            && *restored_at == other.restored_at
            && *unseen == other.unseen
            && *live == other.live
            && *extra == other.extra
    }
}

#[cfg(any(kani, test))]
fn perturb(tab: &mut Tab, field: u8, value: i64) {
    let text = || Some(String::from("x"));
    match field {
        0 => tab.id = TabId::new("u"),
        1 => tab.window_id = WindowId::new("v"),
        2 => tab.profile_id = ProfileId::new("q"),
        3 => tab.profile_generation = value as u64,
        4 => tab.url = String::from("x"),
        5 => tab.title = String::from("x"),
        6 => tab.favicon = text(),
        7 => tab.pin = Some(TabPin::Row),
        8 => tab.muted = value != 0,
        9 => tab.zoom = f64::from_bits(value as u64),
        10 => tab.custom_title = text(),
        11 => tab.custom_icon = text(),
        12 => tab.tile_letters = text(),
        13 => tab.pinned_url = text(),
        14 => tab.reopen_at_pinned_url = Some(value != 0),
        15 => tab.opener_id = Some(TabId::new("o")),
        16 => tab.close_return_to = Some(TabId::new("o")),
        17 => tab.link_opener_id = Some(TabId::new("o")),
        18 => tab.pin_key = text(),
        19 => tab.chrome_opened = value != 0,
        20 => tab.created_at = value,
        21 => tab.restored_at = Some(value),
        22 => tab.unseen = value != 0,
        23 => tab.live.peek = value != 0,
        24 => tab.live.progress = f32::from_bits(value as u32),
        25 => tab.live.unread_count = value as u32,
        26 => tab.opening_link = crate::duplicate_tabs::OpeningLink::QueryAdded([0; 16]),
        _ => {}
    }
}

#[cfg(any(kani, test))]
fn check_eq_ignoring_last_active(field: u8, value: i64, stamp: i64) {
    let base = Tab::new(
        TabId::new("t"),
        WindowId::new("w"),
        ProfileId::new("p"),
        "",
        0,
    );
    let mut unstamped = base.clone();
    perturb(&mut unstamped, field, value);
    let reference = unstamped == base;
    let mut stamped = unstamped.clone();
    stamped.last_active_at = stamp;
    assert_eq!(base.eq_ignoring_last_active(&stamped), reference);
    assert_eq!(stamped.eq_ignoring_last_active(&base), reference);
    assert_eq!(
        stamped.eq_ignoring_last_active(&stamped),
        !unstamped.zoom.is_nan() && !unstamped.live.progress.is_nan()
    );
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(18)]
#[kani::stub(std::hash::RandomState::new, crate::proofs::hash_seed)]
#[kani::stub(<std::hash::RandomState as std::hash::BuildHasher>::build_hasher, crate::proofs::hasher)]
fn eq_ignoring_last_active_matches_restamped_compare() {
    check_eq_ignoring_last_active(kani::any(), kani::any(), kani::any());
}

#[cfg(test)]
mod tests {
    use super::check_eq_ignoring_last_active;

    #[test]
    fn eq_ignoring_last_active_matches_a_restamped_clone_for_every_field() {
        let values = [
            0,
            1,
            -1,
            i64::MAX,
            i64::MIN,
            0x7ff8_0000_0000_0000,
            0x7fc0_0000,
        ];
        for field in 0..=26 {
            for value in values {
                for stamp in [0, 1, i64::MAX] {
                    check_eq_ignoring_last_active(field, value, stamp);
                }
            }
        }
    }
}
