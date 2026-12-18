use super::{App, AppCoordinator, Arc};

pub fn install(cx: &mut App, coordinator: Arc<AppCoordinator>) {
    super::install_commands(cx);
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
