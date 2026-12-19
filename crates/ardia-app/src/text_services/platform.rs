use crate::coordinator::AppCoordinator;
use gpui::App;
use std::sync::Arc;

pub fn install(cx: &mut App, coordinator: Arc<AppCoordinator>) {
    crate::text_services::install_commands(cx);
    if coordinator.backend() == ardia_engine::EngineBackend::Linux {
        cx.set_global(ardia_ui::primitives::text_input::EngineClipboard(
            std::rc::Rc::new(move || {
                let reply = coordinator
                    .engine()
                    .map(|engine| engine.read_clipboard_text());
                futures::FutureExt::boxed_local(async move { reply?.await.ok() })
            }),
        ));
    }
}
