use ardia_theme::{LookSource, ProfileColor, Theme};
use gpui::Hsla;

use super::Look;
use crate::primitives::theme_bridge::hsla;

impl Look {
    pub(crate) fn preview_chrome(
        &self,
        state: &ardia_state::BrowserState,
        cx: &gpui::App,
        cached: &mut Option<Box<Look>>,
    ) {
        let Some((profile, draft, shown)) = self.key.profile.as_ref().and_then(|profile| {
            if self.key.incognito {
                return None;
            }
            let (draft, shown) = crate::theme_editor::LiveTheme::preview(profile.id.as_str(), cx)?;
            Some((profile, draft, shown))
        }) else {
            *cached = None;
            return;
        };
        let adaptive = state.settings.adapt_text_to_color;
        let tint = shown.look.look.opaque_tint(shown.dark);
        let matches = |look: &Look| {
            look.dark == shown.dark
                && look.theme.window_tint == tint
                && look.theme.custom.as_ref().is_some_and(|previous| {
                    previous.look.stops == draft.look.stops && previous.dark == draft.dark
                })
        };
        if matches(self) {
            *cached = None;
            return;
        }
        if cached
            .as_deref()
            .is_some_and(|look| look.key.same(&self.key) && matches(look))
        {
            return;
        }
        let source = if state.settings.spaces_follow_appearance {
            LookSource::App
        } else {
            LookSource::Own
        };
        let mut theme = Theme::custom_shown(draft, profile.color.preset(), shown, source, adaptive);
        if self.high_contrast {
            theme = theme.high_contrast();
        }
        *cached = Some(Box::new(Self::with_theme(
            state,
            self.key.clone(),
            theme,
            false,
        )));
    }

    pub fn profile_accent(&self) -> Hsla {
        hsla(
            self.key
                .profile
                .as_ref()
                .map_or(ProfileColor::Plum.spec().swatch, |profile| {
                    ardia_theme::profile_accent(profile.look())
                }),
        )
    }

    pub fn theme_in(&self, dark: bool) -> Theme {
        let (color, custom) = self
            .key
            .profile
            .as_ref()
            .map_or((ProfileColor::Plum, None), |profile| {
                (profile.color.preset(), profile.theme.as_ref())
            });
        Theme::for_profile(
            color,
            custom,
            dark,
            LookSource::Utility,
            self.key.settings.adapt_text_to_color,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::UiHost as _;
    use ardia_state::actions::{Action, ProfilePatch};
    use ardia_theme::ProfileTheme;
    use gpui::{AppContext as _, WindowAppearance};
    use std::sync::Arc;

    #[test]
    fn theme_previews_follow_the_profile_color_in_both_modes() {
        let host = crate::mock::MockUiHost::fresh();
        let tints = |color: ProfileColor| {
            let profile = host.store().snapshot().last_active_profile();
            host.store()
                .dispatch(Action::UpdateProfile {
                    profile,
                    patch: ProfilePatch {
                        color: Some(color),
                        ..ProfilePatch::default()
                    },
                })
                .expect("the active profile takes the new color");
            let state = host.store().snapshot();
            let look = Look::new(&state, "", WindowAppearance::Dark);
            assert_eq!(look.theme_in(true).window_tint, look.theme.window_tint);
            assert_eq!(look.profile_accent(), hsla(color.spec().swatch));
            [false, true].map(|dark| {
                let theme = look.theme_in(dark);
                assert_eq!(theme.dark(), dark);
                theme.window_tint[0]
            })
        };
        let blue = tints(ProfileColor::Blue);
        let green = tints(ProfileColor::Green);
        assert_ne!(blue[0], green[0]);
        assert_ne!(blue[1], green[1]);
    }

    #[gpui::test]
    fn the_chrome_preview_follows_every_draft_not_just_mode_flips(cx: &mut gpui::TestAppContext) {
        let host = crate::mock::MockUiHost::fresh();
        let profile = host.store().snapshot().last_active_profile();
        let mut stored = crate::theme_editor::preset_starting_theme(ardia_theme::RgbaColor::WHITE);
        stored.mode = ardia_theme::profile_theme::ThemeMode::Dark;
        stored.look.intensity = 0.;
        host.store()
            .dispatch(Action::UpdateProfile {
                profile: profile.clone(),
                patch: ProfilePatch {
                    theme: Some(Some(Arc::new(stored.clone()))),
                    ..ProfilePatch::default()
                },
            })
            .expect("the profile takes the stored theme");
        let state = host.store().snapshot();
        let look = Look::new(&state, "", WindowAppearance::Dark);
        let source = if state.settings.spaces_follow_appearance {
            LookSource::App
        } else {
            LookSource::Own
        };
        let app_dark = state.app_dark(true);
        let color = state
            .profile(profile.as_str())
            .expect("the active profile")
            .color
            .preset();
        let draft = |intensity: f64| {
            let mut theme = stored.clone();
            theme.look.intensity = intensity;
            Arc::new(theme)
        };
        let expected = |draft: &Arc<ProfileTheme>| {
            let shown = draft.shown(app_dark, source);
            Theme::custom_shown(draft, color, &shown, source, true)
        };
        let (dim, bright) = (draft(0.3), draft(1.));
        assert_ne!(expected(&dim).window_tint, expected(&bright).window_tint);
        let subject = gpui::SharedString::from(profile.as_str().to_owned());
        let mut cached = None;
        cx.update(|cx| {
            let owner = cx.new(|_| ()).entity_id();
            for shown in [&dim, &bright] {
                crate::theme_editor::LiveTheme::show(
                    owner,
                    &subject,
                    Arc::clone(shown),
                    shown.shown(app_dark, source),
                    cx,
                );
                look.preview_chrome(&state, cx, &mut cached);
                let preview = cached.as_deref().expect("a live draft previews the chrome");
                let wanted = expected(shown);
                assert_eq!(preview.theme.window_tint, wanted.window_tint);
                assert_eq!(
                    preview.ink().theme.roles.text_tab,
                    wanted.sidebar_ink().roles.text_tab,
                    "the chrome's text contrast comes from the current draft"
                );
            }
            crate::theme_editor::LiveTheme::clear(owner, cx);
            look.preview_chrome(&state, cx, &mut cached);
            assert!(cached.is_none(), "the preview ends with the drag");
        });
    }
}
