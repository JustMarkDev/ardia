use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use ardia_state::TabId;
use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows_core::HSTRING;

use crate::coordinator::AppCoordinator;

pub(crate) fn share_url(app: &AppCoordinator, tab: &TabId, url: &str) -> Result<(), String> {
    let window = app
        .window_of(tab)
        .and_then(|window| app.engine_window(&window))
        .and_then(|window| app.engine()?.native_window_handle(window).ok())
        .ok_or("the tab has no window")?;
    let title = app
        .store()
        .snapshot()
        .tab(tab.as_str())
        .map(|tab| tab.display_title())
        .unwrap_or_default();
    show(HWND(window.handle().as_ptr()), &title, url).map_err(|problem| problem.to_string())
}

fn show(owner: HWND, title: &str, url: &str) -> windows_core::Result<()> {
    let dialog = windows_core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let manager: DataTransferManager = unsafe { dialog.GetForWindow(owner)? };
    let title = HSTRING::from(if title.is_empty() { url } else { title });
    let link = HSTRING::from(url);
    let registered = Arc::new(AtomicI64::new(0));
    let answered = Arc::clone(&registered);
    let asked = manager.DataRequested(&TypedEventHandler::new(
        move |manager: windows_core::Ref<DataTransferManager>,
              request: windows_core::Ref<DataRequestedEventArgs>| {
            manager
                .ok()?
                .RemoveDataRequested(answered.load(Ordering::Relaxed))?;
            let data = request.ok()?.Request()?.Data()?;
            data.Properties()?.SetTitle(&title)?;
            match Uri::CreateUri(&link).and_then(|address| data.SetWebLink(&address)) {
                Ok(()) => Ok(()),
                Err(_) => data.SetText(&link),
            }
        },
    ))?;
    registered.store(asked, Ordering::Relaxed);
    unsafe { dialog.ShowShareUIForWindow(owner) }.inspect_err(|_| {
        let _ = manager.RemoveDataRequested(asked);
    })
}
