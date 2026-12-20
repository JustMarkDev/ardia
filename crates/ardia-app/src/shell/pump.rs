use super::Shell;
use tokio::sync::mpsc;

pub type WakeReceiver = mpsc::Receiver<()>;

pub(crate) fn wake_channel() -> (mpsc::Sender<()>, WakeReceiver) {
    mpsc::channel(1)
}

pub(super) const PLATFORM_TURN: std::time::Duration = std::time::Duration::from_millis(1);

pub(super) async fn keep_pumping(
    mut shell: Shell,
    mut wakes: WakeReceiver,
    opened_first: bool,
    cx: &mut gpui::AsyncApp,
) {
    if opened_first {
        cx.background_executor().timer(PLATFORM_TURN).await;
    }
    loop {
        let _ = wakes.try_recv();
        if cx.update(|cx| shell.run_pump(cx)) || shell.coordinator.has_pending_work() {
            cx.background_executor().timer(PLATFORM_TURN).await;
            continue;
        }
        let awake = shell
            .wait_for_pump(&mut wakes, |shell| cx.update(|cx| shell.sync_menu(cx)))
            .await;
        if !awake {
            break;
        }
    }
}
