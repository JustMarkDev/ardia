use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FILEOPERATION_FLAGS, FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
    FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
    IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows_core::{HRESULT, PCWSTR, Ref};

const ABORTED: HRESULT = HRESULT(0x8000_4004_u32 as i32);

pub fn recycles(flags: u32) -> bool {
    flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0
}

#[windows_core::implement(IFileOperationProgressSink)]
pub struct RecycleOnly {
    pub refused: Arc<AtomicBool>,
    pub landed: Arc<Mutex<Option<PathBuf>>>,
}

impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn StartOperations(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _result: HRESULT) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _name: &PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _name: &PCWSTR,
        _result: HRESULT,
        _created: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _folder: Ref<IShellItem>,
        _name: &PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _folder: Ref<IShellItem>,
        _name: &PCWSTR,
        _result: HRESULT,
        _created: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _folder: Ref<IShellItem>,
        _name: &PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _folder: Ref<IShellItem>,
        _name: &PCWSTR,
        _result: HRESULT,
        _created: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, _item: Ref<IShellItem>) -> windows_core::Result<()> {
        if recycles(flags) {
            return Ok(());
        }
        self.refused.store(true, Ordering::SeqCst);
        Err(ABORTED.into())
    }
    fn PostDeleteItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        result: HRESULT,
        created: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        if result.is_ok()
            && let Some(item) = created.as_ref()
            && let Ok(name) = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
        {
            let path = PathBuf::from(OsString::from_wide(unsafe { name.as_wide() }));
            unsafe { CoTaskMemFree(Some(name.0.cast())) };
            if let Ok(mut slot) = self.landed.lock() {
                *slot = Some(path);
            }
        }
        Ok(())
    }
    fn PreNewItem(
        &self,
        _flags: u32,
        _folder: Ref<IShellItem>,
        _name: &PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _flags: u32,
        _folder: Ref<IShellItem>,
        _name: &PCWSTR,
        _template: &PCWSTR,
        _attributes: u32,
        _result: HRESULT,
        _created: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _total: u32, _done: u32) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
}

pub(super) struct Apartment;

#[cfg(test)]
thread_local! {
    pub(super) static LEFT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Apartment {
    pub(super) fn enter() -> Option<Apartment> {
        Apartment::admit(unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
        })
    }

    pub(super) fn admit(entered: HRESULT) -> Option<Apartment> {
        if entered.is_ok() {
            Some(Apartment)
        } else {
            None
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        #[cfg(test)]
        LEFT.with(|left| left.set(left.get() + 1));
        unsafe { CoUninitialize() };
    }
}

pub fn recycle(path: &Path) -> Option<Option<PathBuf>> {
    let _apartment = Apartment::enter()?;
    recycle_in_apartment(path).ok().flatten()
}

fn recycle_in_apartment(path: &Path) -> windows_core::Result<Option<Option<PathBuf>>> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)? };
    let operation: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL)? };
    let flags = FILEOPERATION_FLAGS(
        FOF_ALLOWUNDO.0 | FOF_NO_UI.0 | FOFX_RECYCLEONDELETE.0 | FOFX_EARLYFAILURE.0,
    );
    unsafe { operation.SetOperationFlags(flags)? };
    let refused = Arc::new(AtomicBool::new(false));
    let landed = Arc::new(Mutex::new(None));
    let sink: IFileOperationProgressSink = RecycleOnly {
        refused: Arc::clone(&refused),
        landed: Arc::clone(&landed),
    }
    .into();
    let cookie = unsafe { operation.Advise(&sink)? };
    let deleted = unsafe { operation.DeleteItem(&item, None::<&IFileOperationProgressSink>) }
        .and_then(|()| unsafe { operation.PerformOperations() });
    let _ = unsafe { operation.Unadvise(cookie) };
    let aborted =
        unsafe { operation.GetAnyOperationsAborted() }.map_or(true, |aborted| aborted.as_bool());
    if deleted.is_ok() && !aborted && !refused.load(Ordering::SeqCst) {
        Ok(Some(landed.lock().ok().and_then(|mut slot| slot.take())))
    } else {
        Ok(None)
    }
}
