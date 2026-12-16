use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Toast;

use crate::UiHost;
use crate::popovers::toast;

pub const HINT_LIMIT: u32 = 3;

pub fn after_copy(host: &dyn UiHost) -> Option<Toast> {
    let state = host.store().snapshot();
    let now = crate::sidebar::motion_clock::now_ms();
    let shown = state.settings.copy_url_hints_shown;
    if shown >= HINT_LIMIT {
        return Some(toast::copied(crate::i18n::t("Copied URL"), now));
    }
    let hint = toast::copy_url_hint(&state, now)?;
    ardia_telemetry::counts::count("copy_url_shortcut_hints");
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("copyUrlHintsShown", shown + 1),
        from_sync: false,
    });
    Some(hint)
}
