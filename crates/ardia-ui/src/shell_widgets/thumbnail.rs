use super::*;
use crate::window::viewports::tab_viewport;
use ardia_state::TabId;

pub struct TabViewportWidget {
    pub allowed: bool,
}

impl NativeWidget for TabViewportWidget {
    fn props_type(&self) -> &str {
        "{ tabId: string; radius?: number }"
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Shows a live browser tab. The first viewport of a tab in a frame gets its page; later ones show a placeholder.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, _: &mut Window, _: &mut App) -> AnyElement {
        if !self.allowed {
            ardia_telemetry::counts::count("shell_tab_viewports_refused");
            return styled(
                div().debug_selector(|| "tab-viewport-refused".to_owned()),
                cx.style,
            )
            .into_any_element();
        }
        let Some(tab) = cx
            .prop_str("tabId")
            .filter(|tab| !tab.is_empty() && tab.len() <= 256)
        else {
            return styled(div(), cx.style).into_any_element();
        };
        let radius = finite(cx.prop_f64("radius"), 0.0, 64.0, 0.0);
        styled(div().relative(), cx.style)
            .child(tab_viewport(TabId::new(tab)).radius(radius))
            .into_any_element()
    }
}

pub(super) struct TabThumbnailWidget(pub(super) bool);

fn cached_picture(id: &str, window: &Window, app: &App) -> Option<Arc<gpui::RenderImage>> {
    let root = window.root::<crate::BrowserWindowView>()??;
    let view = root.read(app);
    let browser = view.state.window(view.window_id.as_str())?;
    let tab = view.state.tab(id)?;
    if browser.kind == ardia_state::windows::WindowKind::Incognito
        || tab.profile_id.is_incognito()
        || tab.profile_id != browser.profile_id
        || tab.window_id != browser.id
        || tab.url.is_empty()
        || !browser.tab_ids.contains(&tab.id)
    {
        return None;
    }
    view.thumbnail_visible.set(true);
    view.host.tab_picture(&tab.id)
}

fn thumbnail_corners(
    style: Option<&CompiledStyle>,
    radius: Option<f64>,
    rem: Pixels,
) -> gpui::Corners<Pixels> {
    let (Some(style), None) = (style, radius) else {
        return gpui::Corners::all(px(finite(radius, 0., 64., 0.)));
    };
    let base = &style.base;
    let edges = &base.border_widths;
    let corners = &base.corner_radii;
    let length = |length: Option<gpui::AbsoluteLength>| length.unwrap_or_default().to_pixels(rem);
    let inner = |outer, a, b| (length(outer) - length(a).max(length(b))).max(px(0.));
    gpui::Corners {
        top_left: inner(corners.top_left, edges.top, edges.left),
        top_right: inner(corners.top_right, edges.top, edges.right),
        bottom_left: inner(corners.bottom_left, edges.bottom, edges.left),
        bottom_right: inner(corners.bottom_right, edges.bottom, edges.right),
    }
}

impl NativeWidget for TabThumbnailWidget {
    fn props_type(&self) -> &str {
        "{ tabId: string; radius?: number }"
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Displays a cached preview of a tab in the current non-private window and profile. Empty if unavailable. Requires the same permission as TabViewport.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        let picture = cx
            .prop_str("tabId")
            .filter(|tab| self.0 && !tab.is_empty() && tab.len() <= 256)
            .and_then(|id| cached_picture(id, window, app));
        let corners = thumbnail_corners(cx.style, cx.prop_f64("radius"), window.rem_size());
        styled(div().relative().overflow_hidden(), cx.style)
            .when_some(picture, |element, picture| {
                element.debug_selector(|| "tab-thumbnail".into()).child(
                    gpui::img(gpui::ImageSource::Render(picture))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_tl(corners.top_left)
                        .rounded_tr(corners.top_right)
                        .rounded_bl(corners.bottom_left)
                        .rounded_br(corners.bottom_right)
                        .object_fit(gpui::ObjectFit::Cover),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_inherits_inner_corners_unless_radius_is_explicit() {
        let style = ardia_shell::style::compile(
            "rounded-lg rounded-tl-sm border-2 border-l-4",
            &ardia_shell::ThemePalette::dark(),
        );
        let corners = thumbnail_corners(Some(&style), None, px(16.));
        assert_eq!(corners.top_left, px(0.));
        assert_eq!(corners.top_right, px(6.));
        assert_eq!(corners.bottom_left, px(4.));
        assert_eq!(corners.bottom_right, px(6.));
        assert_eq!(
            thumbnail_corners(Some(&style), Some(0.), px(16.)),
            gpui::Corners::all(px(0.))
        );
        assert_eq!(
            thumbnail_corners(Some(&style), Some(5.), px(16.)),
            gpui::Corners::all(px(5.))
        );
    }
}
