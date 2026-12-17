use std::rc::Rc;

use super::*;

pub(super) type TileArt = Rc<dyn Fn(f32) -> AnyElement>;

pub(super) fn tile_art(c: &Chrome, tab: &Tab, width: f32) -> TileArt {
    let mut look = c.look.clone();
    look.glass = false;
    let style = TileStyle::of(c);
    let active = c.is_active(&tab.id);
    let selected = pinned_split::draws_selected(c.is_selected(&tab.id), active, false);
    let bare = row_look::closed_top_app(c.state, tab);
    let theme = icon_theme(c, tab);
    let selection = (active && !style.quiet).then(|| selected_face(theme, &look, style.mode));
    let favicon = c.tile_favicon(tab);
    let backdrop = selected_backdrop(
        c.host.as_ref(),
        &favicon,
        selection,
        theme,
        &look,
        style.mode,
        width,
    );
    let letters = (style.quiet
        && c.state.settings.minimalism_pinned_icons != MinimalismPinnedIcons::Logos)
        .then(|| crate::sidebar::tile_letters::tile_letters_of(tab));
    let asleep = tab.page.is_asleep();
    let dimmed = row_look::row_marks(c.state, tab).icon_dimmed();
    let custom_icon = tab.custom_icon.is_some();
    let id = tab.id.clone();
    Rc::new(move |w| {
        let glyph = match &letters {
            Some(letters) => letter_face(&look, style.tokens, letters.clone(), w, active, asleep),
            None => {
                let side = look.icon_points(16.);
                tile_glyph(
                    &look,
                    w,
                    TileGlyph {
                        favicon: &favicon,
                        selection,
                        custom_icon,
                        dimmed,
                        tab: Some(id.clone()),
                    },
                    render_favicon(&favicon, side, &look.p),
                    None,
                )
            }
        };
        tile_face(
            row_id("drag-ghost-tile", id.as_str()),
            w,
            &look,
            style,
            TileState {
                seat: None,
                active,
                selected,
                bare,
                hover: Some(false),
                selection,
                theme,
                glass_group: 0,
                backdrop: backdrop.clone(),
                transition: None,
            },
        )
        .child(glyph)
        .into_any_element()
    })
}
