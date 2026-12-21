use std::sync::Arc;

use ardia_theme::profile_theme::ShownLook;
use ardia_theme::{CustomBackdrop, ProfileTheme, WindowTreatment};
use gpui::{App, SharedString, Window};

use crate::primitives::theme_bridge::{backdrop_gradients, backdrop_spec_sized};
use crate::window::backdrop::BackdropDriver;

pub(crate) struct LiveTheme {
    pub(crate) profile: SharedString,
    owner: gpui::EntityId,
    draft: Option<Arc<ProfileTheme>>,
    shown: ShownLook,
    treatment: WindowTreatment,
}

impl gpui::Global for LiveTheme {}

impl LiveTheme {
    pub(crate) fn show(
        owner: gpui::EntityId,
        profile: &SharedString,
        draft: Arc<ProfileTheme>,
        shown: ShownLook,
        cx: &mut App,
    ) {
        let custom = CustomBackdrop::of(&shown.look.look, shown.dark, shown.look.mode);
        cx.set_global(Self {
            profile: profile.clone(),
            owner,
            draft: Some(draft),
            treatment: WindowTreatment::custom(custom, shown.dark),
            shown,
        });
    }

    pub(crate) fn clear(owner: gpui::EntityId, cx: &mut App) {
        if cx
            .try_global::<Self>()
            .is_some_and(|live| live.owner == owner && live.draft.is_some())
        {
            cx.global_mut::<Self>().draft = None;
        }
    }

    fn active<'a>(profile: &str, cx: &'a App) -> Option<&'a Self> {
        cx.try_global::<Self>()
            .filter(|live| live.profile.as_ref() == profile && live.draft.is_some())
    }

    pub(crate) fn draft<'a>(profile: &str, cx: &'a App) -> Option<&'a Arc<ProfileTheme>> {
        Self::active(profile, cx)?.draft.as_ref()
    }

    pub(crate) fn preview<'a>(
        profile: &str,
        cx: &'a App,
    ) -> Option<(&'a Arc<ProfileTheme>, &'a ShownLook)> {
        let live = Self::active(profile, cx)?;
        Some((live.draft.as_ref()?, &live.shown))
    }

    pub(crate) fn apply(
        driver: &mut BackdropDriver,
        profile: &str,
        window: &mut Window,
        cx: &App,
        now: std::time::Instant,
    ) -> bool {
        let preview = Self::active(profile, cx).map(|live| &live.treatment);
        let (Some(treatment), Some(original), Some([w, h, x, y])) =
            (preview, driver.target().copied(), driver.size())
        else {
            return driver.apply(window, now);
        };
        let gradients = driver.gradients();
        driver.aim(
            backdrop_spec_sized(treatment, true, [w, h], [x, y]),
            false,
            now,
        );
        driver.aim_gradients(backdrop_gradients(treatment, [w, h]));
        driver.apply(window, now);
        driver.retarget(original);
        driver.aim_gradients(gradients);
        false
    }
}
