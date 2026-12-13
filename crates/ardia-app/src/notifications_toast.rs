use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastDismissalReason, ToastDismissedEventArgs, ToastFailedEventArgs, ToastNotification,
    ToastNotificationManager, ToastNotifier,
};
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_POINTER};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, CoRegisterClassObject,
    CoRevokeClassObject, CoTaskMemFree, IClassFactory, IClassFactory_Impl, IPersistFile,
    REGCLS_MULTIPLEUSE, STGM_READ,
    StructuredStorage::{
        InitPropVariantFromCLSID, PROPVARIANT, PVCHF_DEFAULT, PropVariantChangeType,
    },
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl,
    NOTIFICATION_USER_INPUT_DATA,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Programs, IShellLinkW, KF_FLAG_CREATE, PropertiesSystem::IPropertyStore,
    SHGetKnownFolderPath, ShellLink,
};
use windows::core::{
    BOOL, BSTR, GUID, HSTRING, IInspectable, IUnknown, Interface as _, PCWSTR, Ref, h,
};

use crate::counted;

use super::has_pending_capacity;
use super::{
    IconPosted, NotificationResponse, Notifier, PostCancellation, PostDone, PostFailure,
    PostReport, Responder, RichNotification,
};
pub use super::{MAX_BODY_BYTES, MAX_TITLE_BYTES, cut, shown_body};

pub const APP_ID: &str = crate::shell::WINDOWS_APP_ID;

const ACTIVATOR: GUID = GUID::from_u128(0xb4e95e49_a320_41ae_a1cf_5bfa4517fcd5);
const GROUP: &HSTRING = h!("ardia");
const MAX_ACTIVE: usize = 64;
const ICON_LIFETIME: Duration = Duration::from_secs(24 * 3600);
fn tag(id: &str) -> HSTRING {
    let hex = format!("{:x}", Sha256::digest(id.as_bytes()));
    hex[..64].into()
}

fn xml_text(text: &str) -> HSTRING {
    text.chars()
        .filter(|c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}'))
        .collect::<String>()
        .into()
}

fn document(
    note: &RichNotification,
    icon: Option<&str>,
    launch: &str,
) -> windows::core::Result<XmlDocument> {
    let doc = XmlDocument::new()?;
    let toast = doc.CreateElement(h!("toast"))?;
    toast.SetAttribute(h!("launch"), &launch.into())?;
    doc.AppendChild(&toast)?;
    let visual = doc.CreateElement(h!("visual"))?;
    toast.AppendChild(&visual)?;
    let binding = doc.CreateElement(h!("binding"))?;
    binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;
    visual.AppendChild(&binding)?;
    for text in [cut(&note.title, MAX_TITLE_BYTES), shown_body(note)] {
        let element = doc.CreateElement(h!("text"))?;
        element.SetInnerText(&xml_text(&text))?;
        binding.AppendChild(&element)?;
    }
    if let Some(icon) = icon {
        let image = doc.CreateElement(h!("image"))?;
        image.SetAttribute(h!("placement"), h!("appLogoOverride"))?;
        image.SetAttribute(h!("src"), &icon.into())?;
        binding.AppendChild(&image)?;
    }
    if note.silent {
        let audio = doc.CreateElement(h!("audio"))?;
        audio.SetAttribute(h!("silent"), h!("true"))?;
        toast.AppendChild(&audio)?;
    }
    Ok(doc)
}

fn programs_folder() -> windows::core::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;
    unsafe {
        let folder = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_CREATE, None)?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(folder.as_wide()));
        CoTaskMemFree(Some(folder.0.cast()));
        Ok(path)
    }
}

fn shortcut_identity(path: &Path) -> windows::core::Result<BSTR> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
        let identity = link
            .cast::<IPropertyStore>()?
            .GetValue(&PKEY_AppUserModel_ID)?;
        BSTR::try_from(&identity)
    }
}

fn save_shortcut(path: &Path, executable: &Path, app_id: &str) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(executable.as_os_str()))?;
        let properties = link.cast::<IPropertyStore>()?;
        let mut identity = PROPVARIANT::default();
        PropVariantChangeType(
            &mut identity,
            &PROPVARIANT::from(app_id),
            PVCHF_DEFAULT,
            VT_LPWSTR,
        )?;
        properties.SetValue(&PKEY_AppUserModel_ID, &identity)?;
        if app_id == APP_ID {
            properties.SetValue(
                &PKEY_AppUserModel_ToastActivatorCLSID,
                &InitPropVariantFromCLSID(&ACTIVATOR)?,
            )?;
        }
        properties.Commit()?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(path.as_os_str()), true)
    }
}

fn ensure_shortcut(folder: &Path, executable: &Path) -> windows::core::Result<()> {
    let primary = folder.join("Ardia.lnk");
    let path = if primary.exists() {
        if shortcut_identity(&primary).is_ok_and(|id| id == APP_ID) {
            return Ok(());
        }
        folder.join("Ardia Notifications.lnk")
    } else {
        primary
    };
    if shortcut_identity(&path).is_ok_and(|id| id == APP_ID) {
        return Ok(());
    }
    save_shortcut(&path, executable, APP_ID)
}

fn notifier() -> anyhow::Result<ToastNotifier> {
    let key = windows_registry::CURRENT_USER
        .create(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))?;
    key.set_string("DisplayName", "Ardia")?;
    key.set_string("CustomActivator", format!("{{{ACTIVATOR:?}}}"))?;
    ensure_shortcut(&programs_folder()?, &std::env::current_exe()?)?;
    Ok(ToastNotificationManager::CreateToastNotifierWithId(
        &APP_ID.into(),
    )?)
}

fn withdraw(id: &str) -> windows::core::Result<()> {
    ToastNotificationManager::History()?.RemoveGroupedTagWithId(&tag(id), GROUP, &APP_ID.into())
}

#[windows_core::implement(INotificationActivationCallback)]
struct ToastActivation(mpsc::Sender<counted::Counted<Job>>);

impl INotificationActivationCallback_Impl for ToastActivation_Impl {
    fn Activate(
        &self,
        app_id: &PCWSTR,
        launch: &PCWSTR,
        _input: *const NOTIFICATION_USER_INPUT_DATA,
        _count: u32,
    ) -> windows::core::Result<()> {
        if app_id.is_null()
            || launch.is_null()
            || unsafe { app_id.to_string() }.ok().as_deref() != Some(APP_ID)
        {
            return Ok(());
        }
        if let Ok(token) = unsafe { launch.to_string() }
            && let Ok(token) = uuid::Uuid::parse_str(&token)
        {
            let _ = self.0.send(counted::Counted::new(Job::Activated(token)));
        }
        Ok(())
    }
}

#[windows_core::implement(IClassFactory)]
struct ToastFactory(mpsc::Sender<counted::Counted<Job>>);

impl IClassFactory_Impl for ToastFactory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut std::ffi::c_void,
    ) -> windows::core::Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { object.write(std::ptr::null_mut()) };
        if outer.as_ref().is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let activation: INotificationActivationCallback = ToastActivation(self.0.clone()).into();
        unsafe { activation.query(iid, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

struct RegisteredActivator(u32);

impl RegisteredActivator {
    fn new(jobs: &mpsc::Sender<counted::Counted<Job>>) -> windows::core::Result<Self> {
        let factory: IClassFactory = ToastFactory(jobs.clone()).into();
        unsafe {
            CoRegisterClassObject(
                &ACTIVATOR,
                &factory,
                CLSCTX_LOCAL_SERVER,
                REGCLS_MULTIPLEUSE,
            )
        }
        .map(Self)
    }
}

impl Drop for RegisteredActivator {
    fn drop(&mut self) {
        let _ = unsafe { CoRevokeClassObject(self.0) };
    }
}

fn dismissal_action(
    reason: ToastDismissalReason,
    dismissible: bool,
) -> Option<Option<&'static str>> {
    if reason == ToastDismissalReason::TimedOut {
        None
    } else {
        Some((dismissible && reason == ToastDismissalReason::UserCanceled).then_some("close"))
    }
}

type PostCancellations = Arc<Mutex<HashMap<(String, u64), Arc<PostCancellation>>>>;

enum Job {
    Post(
        RichNotification,
        PostDone,
        Option<PostFailure>,
        Arc<PostCancellation>,
    ),
    Activated(uuid::Uuid),
    Failed {
        generation: u64,
        code: i32,
    },
    Remove(Vec<String>),
    Finished {
        id: String,
        generation: u64,
        action: Option<&'static str>,
    },
    Stop,
}

struct Active {
    toast: ToastNotification,
    handlers: [i64; 3],
    id: String,
    generation: u64,
    activation: uuid::Uuid,
    failure: Option<PostFailure>,
    info: Vec<(String, String)>,
    icon: Option<PathBuf>,
    posted: Instant,
}

impl Drop for Active {
    fn drop(&mut self) {
        let _ = self.toast.RemoveActivated(self.handlers[0]);
        let _ = self.toast.RemoveDismissed(self.handlers[1]);
        let _ = self.toast.RemoveFailed(self.handlers[2]);
        if let Some(path) = self.icon.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn show(
    notifier: &ToastNotifier,
    note: &RichNotification,
    generation: u64,
    jobs: &mpsc::Sender<counted::Counted<Job>>,
    cancellation: &PostCancellation,
) -> windows::core::Result<Option<Active>> {
    let icon = note
        .icon
        .as_ref()
        .and_then(|path| url::Url::from_file_path(path).ok());
    let activation = uuid::Uuid::new_v4();
    let document = document(
        note,
        icon.as_ref().map(url::Url::as_str),
        &activation.to_string(),
    )?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.SetTag(&tag(&note.id))?;
    toast.SetGroup(GROUP)?;
    let finished = {
        let jobs = jobs.clone();
        let id = note.id.clone();
        move |action| {
            let _ = jobs.send(counted::Counted::new(Job::Finished {
                id: id.clone(),
                generation,
                action,
            }));
            Ok(())
        }
    };
    let activated = finished.clone();
    let dismissed = finished.clone();
    let dismissible = note.dismissible;
    let mut active = Active {
        handlers: [0; 3],
        toast,
        id: note.id.clone(),
        generation,
        activation,
        failure: None,
        info: note.info.clone(),
        icon: None,
        posted: Instant::now(),
    };
    active.handlers[0] = active.toast.Activated(&TypedEventHandler::<
        ToastNotification,
        IInspectable,
    >::new(move |_, _| {
        activated(Some("click"))
    }))?;
    active.handlers[1] = active.toast.Dismissed(&TypedEventHandler::<
        ToastNotification,
        ToastDismissedEventArgs,
    >::new(move |_, args| {
        if let Some(action) = args
            .as_ref()
            .and_then(|args| args.Reason().ok())
            .and_then(|reason| dismissal_action(reason, dismissible))
        {
            dismissed(action)?;
        }
        Ok(())
    }))?;
    let failures = jobs.clone();
    active.handlers[2] = active.toast.Failed(&TypedEventHandler::<
        ToastNotification,
        ToastFailedEventArgs,
    >::new(move |_, args| {
        let code = args
            .as_ref()
            .and_then(|args| args.ErrorCode().ok())
            .map_or(windows::Win32::Foundation::E_FAIL.0, |code| code.0);
        let _ = failures.send(counted::Counted::new(Job::Failed { generation, code }));
        Ok(())
    }))?;
    if !cancellation.commit() {
        return Ok(None);
    }
    notifier.Show(&active.toast)?;
    if icon.is_some() {
        active.icon.clone_from(&note.icon);
    }
    Ok(Some(active))
}

fn respond(posted: &Active, action: Option<&str>, responder: Option<&Responder>) {
    if let (Some(action), Some(answer)) = (action, responder) {
        answer(NotificationResponse {
            id: posted.id.clone(),
            action: action.into(),
            activation_token: None,
            info: posted.info.clone(),
        });
    }
}

struct WinRtApartment(std::marker::PhantomData<*const ()>);

impl WinRtApartment {
    fn enter() -> windows::core::Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        Ok(Self(std::marker::PhantomData))
    }
}

impl Drop for WinRtApartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn worker(
    inbox: mpsc::Receiver<counted::Counted<Job>>,
    jobs: mpsc::Sender<counted::Counted<Job>>,
    pending: Arc<AtomicUsize>,
    cancellations: PostCancellations,
    responder: Option<Responder>,
) {
    let apartment = WinRtApartment::enter();
    let mut notifier_handle = None;
    let mut activator = None;
    let mut active = VecDeque::<Active>::new();
    let mut generation = 0u64;
    loop {
        while active
            .front()
            .is_some_and(|item| item.posted.elapsed() >= ICON_LIFETIME)
        {
            if let Some(oldest) = active.pop_front() {
                let _ = withdraw(&oldest.id);
            }
        }
        let job = match inbox.recv_timeout(Duration::from_secs(60)) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        };
        let _counting = job.enter();
        match job.into_inner() {
            Job::Post(note, done, failure, cancellation) => {
                pending.fetch_sub(1, Ordering::Relaxed);
                generation += 1;
                let result = (|| -> anyhow::Result<Option<Active>> {
                    if cancellation.explicitly_cancelled() {
                        return Ok(None);
                    }
                    apartment.as_ref().map_err(Clone::clone)?;
                    if responder.is_some() && activator.is_none() {
                        activator = Some(RegisteredActivator::new(&jobs)?);
                    }
                    if notifier_handle.is_none() {
                        notifier_handle = Some(notifier()?);
                    }
                    Ok(show(
                        notifier_handle.as_ref().unwrap(),
                        &note,
                        generation,
                        &jobs,
                        &cancellation,
                    )?)
                })();
                if let Some(token) = note.post_token() {
                    cancellations.lock().remove(&(note.id.clone(), token));
                }
                if cancellation.explicitly_cancelled() {
                    continue;
                }
                match result {
                    Ok(None) => {}
                    Ok(Some(mut posted)) => {
                        posted.failure = failure;
                        active.retain(|old| old.id != posted.id);
                        let icon = if posted.icon.is_some() {
                            IconPosted::Attached
                        } else if note.icon.is_some() {
                            IconPosted::Rejected(None)
                        } else {
                            IconPosted::None
                        };
                        active.push_back(posted);
                        if active.len() > MAX_ACTIVE
                            && let Some(oldest) = active.pop_front()
                        {
                            let _ = withdraw(&oldest.id);
                        }
                        done(PostReport {
                            icon,
                            ..PostReport::default()
                        });
                    }
                    Err(problem) => {
                        log::warn!("[notifications] a toast wasn't shown: {problem}");
                        done(PostReport {
                            failed: true,
                            ..PostReport::default()
                        });
                    }
                }
            }
            Job::Remove(ids) => {
                for id in ids {
                    if let Err(problem) = withdraw(&id) {
                        log::warn!("[notifications] a toast wasn't removed: {problem}");
                    }
                    active.retain(|old| old.id != id);
                }
            }
            Job::Activated(token) => {
                if let Some(at) = active.iter().position(|note| note.activation == token)
                    && let Some(posted) = active.remove(at)
                {
                    respond(&posted, Some("click"), responder.as_ref());
                }
            }
            Job::Finished {
                id,
                generation,
                action,
            } => {
                if let Some(at) = active
                    .iter()
                    .position(|old| old.id == id && old.generation == generation)
                    && let Some(posted) = active.remove(at)
                {
                    respond(&posted, action, responder.as_ref());
                }
            }
            Job::Failed { generation, code } => {
                log::warn!("[notifications] WinRT toast failed with HRESULT {code:#010x}");
                if let Some(at) = active.iter().position(|old| old.generation == generation)
                    && let Some(mut posted) = active.remove(at)
                    && let Some(failure) = posted.failure.take()
                {
                    failure(PostReport {
                        failed: true,
                        error_domain: Some("WinRT".into()),
                        error_code: Some(i64::from(code)),
                        icon: if posted.icon.is_some() {
                            IconPosted::Attached
                        } else {
                            IconPosted::None
                        },
                    });
                }
            }
            Job::Stop => break,
        }
    }
    for item in active {
        let _ = withdraw(&item.id);
    }
    drop(notifier_handle);
    drop(activator);
    drop(apartment);
}

#[derive(Default)]
pub struct DesktopNotifications {
    jobs: Mutex<Option<mpsc::Sender<counted::Counted<Job>>>>,
    pending: Arc<AtomicUsize>,
    cancellations: PostCancellations,
    responder: Option<Responder>,
}

impl Drop for DesktopNotifications {
    fn drop(&mut self) {
        if let Some(jobs) = self.jobs.get_mut() {
            let _ = jobs.send(counted::Counted::new(Job::Stop));
        }
    }
}

impl DesktopNotifications {
    pub(super) fn answering(responder: Option<Responder>) -> Self {
        Self {
            jobs: Mutex::new(None),
            pending: Arc::default(),
            cancellations: Arc::default(),
            responder,
        }
    }

    fn sender(&self) -> std::io::Result<mpsc::Sender<counted::Counted<Job>>> {
        let mut jobs = self.jobs.lock();
        if let Some(jobs) = jobs.as_ref() {
            return Ok(jobs.clone());
        }
        let (send, receive) = mpsc::channel();
        let responses = send.clone();
        let pending = self.pending.clone();
        let responder = self.responder.clone();
        let cancellations = self.cancellations.clone();
        crate::counted::thread_under("ardia-toast-worker", crate::counted::token(), move || {
            worker(receive, responses, pending, cancellations, responder)
        })?;
        *jobs = Some(send.clone());
        Ok(send)
    }
}

impl Notifier for DesktopNotifications {
    fn post(&self, id: &str, title: &str, body: &str) {
        self.post_rich(&RichNotification {
            id: id.into(),
            title: title.into(),
            body: body.into(),
            ..RichNotification::default()
        });
    }

    fn post_rich(&self, note: &RichNotification) {
        self.post_rich_reporting(note, Box::new(|_| {}));
    }

    fn post_rich_reporting(&self, note: &RichNotification, done: PostDone) {
        self.enqueue(note, done, None);
    }

    fn post_rich_with_failure(
        &self,
        note: &RichNotification,
        done: PostDone,
        failure: PostFailure,
    ) {
        self.enqueue(note, done, Some(failure));
    }

    fn cancel_queued_post(&self, id: &str, token: u64) -> bool {
        self.cancellations
            .lock()
            .get(&(id.to_owned(), token))
            .is_some_and(|cancellation| cancellation.cancel())
    }

    fn remove(&self, ids: &[String]) {
        if let Some(jobs) = self.jobs.lock().as_ref() {
            let _ = jobs.send(counted::Counted::new(Job::Remove(ids.to_vec())));
        }
    }

    fn app_active(&self) -> bool {
        false
    }
}

impl DesktopNotifications {
    fn enqueue(&self, note: &RichNotification, done: PostDone, failure: Option<PostFailure>) {
        let failed = PostReport {
            failed: true,
            ..PostReport::default()
        };
        let Ok(jobs) = self.sender() else {
            done(failed);
            return;
        };
        if self
            .pending
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                has_pending_capacity(n).then_some(n + 1)
            })
            .is_err()
        {
            done(failed);
            return;
        }
        let cancellation = Arc::new(PostCancellation::default());
        if let Some(token) = note.post_token() {
            self.cancellations
                .lock()
                .insert((note.id.clone(), token), cancellation.clone());
        }
        let job = counted::Counted::new(Job::Post(note.clone(), done, failure, cancellation));
        if let Err(mpsc::SendError(job)) = jobs.send(job) {
            if let Some(token) = note.post_token() {
                self.cancellations.lock().remove(&(note.id.clone(), token));
            }
            self.pending.fetch_sub(1, Ordering::Relaxed);
            job.run(|job| {
                if let Job::Post(_, done, _, _) = job {
                    done(failed);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APARTMENT_CHILD: &str = "ARDIA_APARTMENT_TEST_CHILD";
    const RUNS: usize = 20;
    const RUNS_DEADLINE: Duration = Duration::from_secs(180);

    trait AmbiguousWhenSendOrSync<Which> {
        const PINNED: () = ();
    }
    struct WhenSend;
    struct WhenSync;
    impl<T: ?Sized> AmbiguousWhenSendOrSync<()> for T {}
    impl<T: ?Sized + Send> AmbiguousWhenSendOrSync<WhenSend> for T {}
    impl<T: ?Sized + Sync> AmbiguousWhenSendOrSync<WhenSync> for T {}
    const _: () = <WinRtApartment as AmbiguousWhenSendOrSync<_>>::PINNED;

    const RUNS_POLL: Duration = Duration::from_millis(50);

    struct ReapedOnDrop(Vec<std::process::Child>);

    impl Drop for ReapedOnDrop {
        fn drop(&mut self) {
            for child in &mut self.0 {
                if !matches!(child.try_wait(), Ok(Some(_))) {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }

    struct Run {
        status: Option<std::process::ExitStatus>,
        stdout: String,
        stderr: String,
    }

    fn named_child(name: &str) -> bool {
        std::env::var_os(APARTMENT_CHILD).is_some_and(|child| child == name)
    }

    fn alone_in_its_apartment(name: &str, body: fn()) {
        if named_child(name) {
            body();
            return;
        }
        let failures = run_alone(name, RUNS, RUNS_DEADLINE);
        assert!(
            failures.is_empty(),
            "{} of {RUNS} runs of {name} failed:\n{}",
            failures.len(),
            failures.join("\n\n")
        );
        println!("{RUNS} of {RUNS} runs of {name} passed alone");
    }

    fn run_processes(
        name: &str,
        child: &str,
        extra: &[&str],
        runs: usize,
        deadline: Duration,
    ) -> Vec<Run> {
        let module = module_path!().split_once("::").map_or("", |(_, rest)| rest);
        let exe = std::env::current_exe().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let output = |index: usize, stream: &str| folder.path().join(format!("{index}.{stream}"));
        let mut children = ReapedOnDrop(Vec::with_capacity(runs));
        for index in 0..runs {
            let stdout = std::fs::File::create(output(index, "out")).unwrap();
            let stderr = std::fs::File::create(output(index, "err")).unwrap();
            children.0.push(
                std::process::Command::new(&exe)
                    .args([&format!("{module}::{name}"), "--exact", "--test-threads=1"])
                    .args(extra)
                    .env(APARTMENT_CHILD, child)
                    .stdout(stdout)
                    .stderr(stderr)
                    .spawn()
                    .unwrap_or_else(|problem| {
                        panic!("run {index} of {name} didn't start: {problem}")
                    }),
            );
        }
        let ends = Instant::now() + deadline;
        let mut statuses = vec![None; runs];
        loop {
            for (status, child) in statuses.iter_mut().zip(children.0.iter_mut()) {
                if status.is_none() {
                    *status = child.try_wait().unwrap_or_else(|problem| {
                        panic!("a run of {name} couldn't be checked: {problem}")
                    });
                }
            }
            if statuses.iter().all(Option::is_some) || Instant::now() >= ends {
                break;
            }
            std::thread::sleep(RUNS_POLL);
        }
        drop(children);
        statuses
            .into_iter()
            .enumerate()
            .map(|(index, status)| Run {
                status,
                stdout: std::fs::read_to_string(output(index, "out")).unwrap_or_default(),
                stderr: std::fs::read_to_string(output(index, "err")).unwrap_or_default(),
            })
            .collect()
    }

    fn run_alone(name: &str, runs: usize, deadline: Duration) -> Vec<String> {
        run_processes(name, name, &[], runs, deadline)
            .into_iter()
            .enumerate()
            .filter_map(|(index, run)| {
                let Run { status, stdout, stderr } = run;
                match status {
                    Some(status) if status.success() && stdout.contains("1 passed") => None,
                    Some(status) => Some(format!(
                        "run {index} exited with {status:?}\nstdout:\n{stdout}\nstderr:\n{stderr}"
                    )),
                    None => Some(format!(
                        "run {index} was still running after {deadline:?} and was stopped\nstdout:\n{stdout}\nstderr:\n{stderr}"
                    )),
                }
            })
            .collect()
    }

    const FIXTURE_READY: &str = "ardia-apartment-fixture-ready";

    fn mark_fixture_ready() {
        use std::io::Write as _;

        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "{FIXTURE_READY}").unwrap();
        stdout.flush().unwrap();
    }

    fn close_standard_streams() {
        use std::io::Write as _;
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
        };

        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();

        let mut detached: Vec<HANDLE> = Vec::with_capacity(2);
        for stream in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let handle = unsafe { GetStdHandle(stream) };
            assert!(!handle.is_null() && handle != INVALID_HANDLE_VALUE);
            assert_ne!(unsafe { SetStdHandle(stream, INVALID_HANDLE_VALUE) }, 0);
            if !detached.contains(&handle) {
                detached.push(handle);
            }
        }
        for handle in detached {
            assert_ne!(unsafe { CloseHandle(handle) }, 0);
        }
    }

    #[test]
    fn fixture_child_that_never_finishes() {
        if named_child("fixture_child_that_never_finishes") {
            mark_fixture_ready();
            loop {
                std::thread::park();
            }
        }
    }

    #[test]
    fn fixture_child_that_closes_its_streams_and_never_finishes() {
        if named_child("fixture_child_that_closes_its_streams_and_never_finishes") {
            mark_fixture_ready();
            close_standard_streams();
            loop {
                std::thread::park();
            }
        }
    }

    #[test]
    fn runs_that_never_finish_are_stopped_at_the_deadline_with_their_output() {
        let started = Instant::now();
        for fixture in [
            "fixture_child_that_never_finishes",
            "fixture_child_that_closes_its_streams_and_never_finishes",
        ] {
            let failures = run_alone(fixture, 2, Duration::from_secs(5));
            assert_eq!(failures.len(), 2, "{fixture}: {failures:?}");
            assert!(
                failures.iter().all(|failure| {
                    failure.contains("was still running after") && failure.contains(FIXTURE_READY)
                }),
                "{fixture}: {failures:?}"
            );
        }
        assert!(started.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn running_one_apartment_test_by_name_still_runs_its_body_in_children() {
        let name = "toast_xml_contains_safe_text_site_icon_and_silence";
        let runs = run_processes(name, "", &["--nocapture"], 1, RUNS_DEADLINE * 2);
        let run = &runs[0];
        assert!(
            run.status.is_some_and(|status| status.success())
                && run
                    .stdout
                    .contains(&format!("{RUNS} of {RUNS} runs of {name} passed alone")),
            "{:?}\nstdout:\n{}\nstderr:\n{}",
            run.status,
            run.stdout,
            run.stderr
        );
    }

    #[test]
    fn a_child_is_chosen_only_by_its_own_name() {
        assert!(!named_child("a_test_no_child_names"));
    }

    #[test]
    fn timed_out_toasts_keep_their_activation_and_com_reports_the_live_token() {
        assert_eq!(dismissal_action(ToastDismissalReason::TimedOut, true), None);
        assert_eq!(
            dismissal_action(ToastDismissalReason::UserCanceled, true),
            Some(Some("close"))
        );
        assert_eq!(
            dismissal_action(ToastDismissalReason::ApplicationHidden, true),
            Some(None)
        );
        let (send, receive) = mpsc::channel();
        let activation: INotificationActivationCallback = ToastActivation(send).into();
        let token = uuid::Uuid::new_v4();
        unsafe {
            activation.Activate(
                &HSTRING::from(APP_ID),
                &HSTRING::from(token.to_string()),
                &[],
            )
        }
        .unwrap();
        assert!(
            matches!(receive.try_recv().unwrap().into_inner(), Job::Activated(received) if token == received)
        );
    }

    #[test]
    fn toast_tags_are_stable_and_distinguish_notifications() {
        let id = "界".repeat(100);
        assert_eq!(tag(&id).len(), 64);
        assert_eq!(tag(&id), tag(&id.clone()));
        assert_ne!(tag(&id), tag("another"));
    }

    #[test]
    fn a_clean_start_menu_gets_an_ardia_app_id_without_replacing_other_shortcuts() {
        alone_in_its_apartment(
            "a_clean_start_menu_gets_an_ardia_app_id_without_replacing_other_shortcuts",
            start_menu_shortcuts_in_the_apartment,
        );
    }

    fn start_menu_shortcuts_in_the_apartment() {
        let _apartment = WinRtApartment::enter().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let primary = folder.path().join("Ardia.lnk");
        save_shortcut(&primary, &exe, "Ardia.Other").unwrap();
        ensure_shortcut(folder.path(), &exe).unwrap();
        assert_eq!(
            shortcut_identity(&primary).unwrap().to_string(),
            "Ardia.Other"
        );
        let fallback = folder.path().join("Ardia Notifications.lnk");
        assert_eq!(shortcut_identity(&fallback).unwrap().to_string(), APP_ID);
        std::fs::remove_file(&primary).unwrap();
        ensure_shortcut(folder.path(), &exe).unwrap();
        assert_eq!(shortcut_identity(&primary).unwrap().to_string(), APP_ID);
    }

    #[test]
    fn posting_and_removing_are_queued_for_the_worker() {
        let desktop = DesktopNotifications::default();
        let (send, receive) = mpsc::channel();
        *desktop.jobs.lock() = Some(send);
        desktop.post("web:one", "One", "body");
        desktop.remove(&["web:one".into()]);
        let Job::Post(note, _, _, _) = receive.try_recv().unwrap().into_inner() else {
            panic!("expected a queued post");
        };
        assert_eq!(note.id, "web:one");
        assert!(
            matches!(receive.try_recv().unwrap().into_inner(), Job::Remove(ids) if ids == ["web:one"])
        );
    }

    #[test]
    fn cancelling_a_queued_toast_only_blocks_its_own_show() {
        let desktop = DesktopNotifications::default();
        let (send, receive) = mpsc::channel();
        *desktop.jobs.lock() = Some(send);
        for token in [1, 2] {
            desktop.post_rich(&RichNotification {
                id: "web:same-tag".into(),
                info: vec![("postToken".into(), token.to_string())],
                ..RichNotification::default()
            });
        }
        assert!(desktop.cancel_queued_post("web:same-tag", 2));
        let Job::Post(_, _, _, first) = receive.try_recv().unwrap().into_inner() else {
            panic!("expected the predecessor");
        };
        let Job::Post(_, _, _, second) = receive.try_recv().unwrap().into_inner() else {
            panic!("expected the replacement");
        };
        assert!(first.commit());
        assert!(!second.commit());
        assert!(!desktop.cancel_queued_post("web:same-tag", 1));
    }

    #[test]
    fn toast_xml_contains_safe_text_site_icon_and_silence() {
        alone_in_its_apartment(
            "toast_xml_contains_safe_text_site_icon_and_silence",
            toast_xml_in_the_apartment,
        );
    }

    fn toast_xml_in_the_apartment() {
        let _apartment = WinRtApartment::enter().unwrap();
        let note = RichNotification {
            title: "a\0<&".into(),
            subtitle: Some("Site".into()),
            body: "b".into(),
            silent: true,
            ..RichNotification::default()
        };
        let doc = document(&note, Some("file:///C:/site%20icon.png"), "test-click").unwrap();
        let texts = doc.GetElementsByTagName(h!("text")).unwrap();
        assert_eq!(texts.Length().unwrap(), 2);
        assert_eq!(
            texts.Item(0).unwrap().InnerText().unwrap().to_string(),
            "a<&"
        );
        assert_eq!(
            texts.Item(1).unwrap().InnerText().unwrap().to_string(),
            "Site\nb"
        );
        let xml = doc.GetXml().unwrap().to_string().replace("\r\n", "\n");
        assert!(xml.contains("a&lt;&amp;"), "unexpected xml: {xml:?}");
        assert!(xml.contains("Site\nb"), "unexpected xml: {xml:?}");
        assert!(xml.contains("appLogoOverride"), "unexpected xml: {xml:?}");
        assert!(
            xml.contains("file:///C:/site%20icon.png"),
            "unexpected xml: {xml:?}"
        );
        assert!(xml.contains("silent=\"true\""), "unexpected xml: {xml:?}");
    }
}
