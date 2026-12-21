use ardia_engine::{EngineTabId, PipState};
use ardia_state::TabId;
use ardia_ui::host_data::HostTopics;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(super) fn note_pip_changed(&self, tab: EngineTabId, state: &PipState) {
        let Some(tab) = self.engine_media_tab(tab) else {
            return;
        };
        let changed = {
            let mut bridge = self.bridge.lock();
            if state.active {
                bridge.media.pip_kinds.insert(tab.clone(), state.kind);
            } else {
                bridge.media.pip_kinds.remove(&tab);
            }
            bridge.media.book.set_pip(&tab, state.active)
        };
        if !changed {
            return;
        }
        self.publish_tab_uses();
        if state.active {
            self.refocus_after_hidden_pip_entry(&tab);
        }
        self.signal.emit(HostTopics::PAGE);
        self.wake_lifecycle();
    }

    fn refocus_after_hidden_pip_entry(&self, source: &TabId) {
        let snapshot = self.store.snapshot();
        let Some(window) = snapshot
            .tab(source.as_str())
            .and_then(|tab| snapshot.window(tab.window_id.as_str()))
        else {
            return;
        };
        let hidden = self
            .bridge
            .lock()
            .shown
            .get(&window.id)
            .is_some_and(|shown| !shown.contains(source));
        let target = snapshot
            .shown_peek(window.id.as_str())
            .map(|peek| &peek.tab_id)
            .or_else(|| window.active_tab());
        if hidden && let Some(target) = target {
            self.ask_to_refocus_page(target);
        }
    }
}

const NATIVE_PIP_CAPTIONS: bool = ardia_platform::OsKind::current().is_mac();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CaptionStyle {
    size: u8,
    opacity: u8,
    weight: ardia_state::settings::CaptionWeight,
    position: ardia_state::settings::Placement,
    lines: u8,
}

impl AppCoordinator {
    pub(crate) fn apply_pip_captions(
        &self,
        settings: &ardia_state::settings::Settings,
        engine: &dyn ardia_engine::BrowserEngine,
    ) {
        if !NATIVE_PIP_CAPTIONS {
            return;
        }
        let style = CaptionStyle {
            size: settings.pip_caption_size,
            opacity: settings.pip_caption_opacity,
            weight: settings.pip_caption_weight,
            position: settings.pip_caption_position,
            lines: settings.pip_caption_lines,
        };
        if self.bridge.lock().media.pip_caption_style == Some(style) {
            return;
        }
        match engine.global(ardia_engine::GlobalCommand::SetPipCaptionStyle {
            size: style.size,
            opacity: style.opacity,
            weight: style.weight.key().into(),
            position: style.position.key().into(),
            lines: style.lines,
        }) {
            Ok(()) => self.bridge.lock().media.pip_caption_style = Some(style),
            Err(problem) => log::debug!("the engine didn't take the PiP caption style: {problem}"),
        }
    }

    pub(super) fn pip_caption_menu(&self, tab: EngineTabId, payload: &serde_json::Value) {
        use crate::coordinator::ShellEffect;
        use ardia_state::settings::SettingsPatch;
        use ardia_ui::settings::SettingsDestination;

        if !NATIVE_PIP_CAPTIONS {
            return;
        }
        let Some(tab) = self.engine_media_tab(tab) else {
            return;
        };
        if self.bridge.lock().media.pip_kinds.get(&tab) != Some(&ardia_engine::PipKind::Video) {
            return;
        }
        let Some(fields) = payload.as_object().filter(|fields| fields.len() == 1) else {
            return;
        };
        let patch = if let Some(style) = fields.get("style").and_then(|v| v.as_str()) {
            let (opacity, weight) = match style {
                "shadow" => (0, "medium"),
                "classic" => (76, "medium"),
                "contrast" => (100, "bold"),
                _ => return,
            };
            SettingsPatch::new()
                .set("pipCaptionOpacity", opacity)
                .set("pipCaptionWeight", weight)
        } else if let Some(size @ (85 | 100 | 115 | 130)) =
            fields.get("size").and_then(|v| v.as_u64())
        {
            SettingsPatch::new().set("pipCaptionSize", size)
        } else {
            match fields.get("action").and_then(|v| v.as_str()) {
                Some("customize") => {
                    self.effect(ShellEffect::open_settings(
                        SettingsDestination::from_section("captions", None),
                    ));
                    return;
                }
                Some("reset") => SettingsPatch::reset_pip_captions(),
                _ => return,
            }
        };
        if let Err(problem) = self.dispatch_action(ardia_state::Action::UpdateSettings {
            patch,
            from_sync: false,
        }) {
            log::warn!("couldn't update PiP captions: {problem}");
        }
    }
}
