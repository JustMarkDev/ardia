use crate::sync_engine::store::durable::Durable;
use std::path::Path;

use super::counts::record_startup_failure;
use super::{
    ADOPTION_FAILURES, Adopted, Adoption, BESIDE_REFUSALS, INCOMPLETE_READS, MAX_ASKS,
    PendingCounts, QUIT_BUTTON, Refusal, SKIPPED_BACKUPS, TEST_REFUSAL_ANSWER_ENV, platform,
};

pub const RUNNING_TITLE: &str = "Ardia is already open";
pub const RUNNING_DETAIL: &str =
    "Another copy of Ardia is using your tabs and profiles. Quit it, then open Ardia again.";
pub const BACKUP_TITLE: &str = "Ardia couldn't start";

static START_FAILURE: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();

pub fn start_failure_line(title: &str, detail: &str) -> String {
    format!("{title}\n\n{detail}")
}

pub fn note_start_failure(title: &str, detail: &str) {
    let text = start_failure_line(title, detail).replace('\0', " ");
    if let Ok(text) = std::ffi::CString::new(text) {
        let _ = START_FAILURE.set(text);
    }
}

pub fn refuse_beside(pid: u32, background: bool) -> i32 {
    log::error!("another app (pid {pid}) holds this data folder's engine; not starting beside it");
    record_startup_failure(BESIDE_REFUSALS);
    note_start_failure(RUNNING_TITLE, RUNNING_DETAIL);
    if !background {
        platform::alert(RUNNING_TITLE, RUNNING_DETAIL);
    }
    3
}

pub const ENGINE_TITLE: &str = "Ardia couldn't start";
pub const ENGINE_DETAIL: &str = "Its browser engine is missing or doesn't match this version of Ardia. Nothing was changed. Download Ardia again from ardia.dev and install it over this copy.";
pub const ENGINE_REFUSALS: &str = "gpui_refused_without_engine";

pub fn refuse_without_engine(problem: &str, background: bool) -> i32 {
    log::error!("not starting on this data folder without its engine: {problem}");
    record_startup_failure(ENGINE_REFUSALS);
    note_start_failure(ENGINE_TITLE, ENGINE_DETAIL);
    if !background {
        platform::alert(ENGINE_TITLE, ENGINE_DETAIL);
    }
    5
}

pub const FOREIGN_REFUSALS: &str = "gpui_refused_foreign_profile";

pub const FOREIGN_DETAIL: &str = "Ardia's engine opened a different profile folder than Ardia's own, so Ardia stopped before using it. Nothing was changed. Quit any other copy of Ardia, then open Ardia again.";

pub fn refuse_foreign_profile(problem: &str, background: bool) -> i32 {
    log::error!("the engine took a profile this app didn't ask for, so not starting: {problem}");
    record_startup_failure(FOREIGN_REFUSALS);
    note_start_failure(BACKUP_TITLE, FOREIGN_DETAIL);
    if !background {
        platform::alert(BACKUP_TITLE, FOREIGN_DETAIL);
    }
    6
}

pub const SKIP_TITLE: &str = "Ardia couldn't back up your tabs and settings.";
pub const SKIP_DETAIL: &str = "Before its first start, this version of Ardia keeps a copy of the previous version's tabs and settings, so you can go back to it. Nothing was changed.";
pub const SKIP_WARNING: &str = "If you continue without a backup, going back to the previous version of Ardia won't be possible.";
pub const CONTINUE_BUTTON: &str = "Continue Without Backup";
pub const COPY_BUTTON: &str = "Copy Details";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Quit,
    ContinueWithoutBackup,
    CopyDetails,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub title: String,
    pub detail: String,
    pub buttons: Vec<(&'static str, Choice)>,
}

pub trait RefusalHost {
    fn ask(&mut self, dialog: &Dialog) -> Choice;
    fn copy(&mut self, text: &str);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Quit,
    ContinueWithoutBackup,
}

pub fn refusal_dialog(refusal: &Refusal) -> Dialog {
    Dialog {
        title: SKIP_TITLE.to_owned(),
        detail: format!(
            "{}\n\n{SKIP_DETAIL}\n\n{SKIP_WARNING}",
            refusal.reason.plain()
        ),
        buttons: vec![
            (QUIT_BUTTON, Choice::Quit),
            (CONTINUE_BUTTON, Choice::ContinueWithoutBackup),
            (COPY_BUTTON, Choice::CopyDetails),
        ],
    }
}

pub fn refusal_details(refusal: &Refusal) -> String {
    [
        format!(
            "Ardia {} couldn't back up the previous version's tabs and settings.",
            crate::cli::current_app_version()
        ),
        format!("Reason: {}", refusal.reason.plain()),
        format!("Kind: {}", refusal.reason.kind()),
        format!("Data folder: {}", refusal.data_dir.display()),
        format!("Cleanup: {}", refusal.cleanup.as_deref().unwrap_or("done")),
    ]
    .join("\n")
}

fn note_refusal(refusal: &Refusal, pending: Option<&PendingCounts>) {
    log::error!("couldn't keep a copy of the React Native documents: {refusal}");
    if let Some(pending) = pending {
        pending.note(ADOPTION_FAILURES);
        if refusal.reason.incomplete_read() {
            pending.note(INCOMPLETE_READS);
        }
    }
}

fn settle_choice(
    refusal: &Refusal,
    choice: Choice,
    pending: Option<&PendingCounts>,
) -> Option<Answer> {
    match choice {
        Choice::Quit => Some(Answer::Quit),
        Choice::CopyDetails => None,
        Choice::ContinueWithoutBackup => {
            log::warn!(
                "starting without a backup of {} this time, at the person's choice ({})",
                refusal.data_dir.display(),
                refusal.reason.kind()
            );
            if let Some(pending) = pending {
                pending.note(SKIPPED_BACKUPS);
            }
            Some(Answer::ContinueWithoutBackup)
        }
    }
}

pub fn answer_refusal(
    refusal: &Refusal,
    host: Option<&mut dyn RefusalHost>,
    pending: Option<&PendingCounts>,
) -> Answer {
    note_refusal(refusal, pending);
    let Some(host) = host else {
        return Answer::Quit;
    };
    let dialog = refusal_dialog(refusal);
    for _ in 0..MAX_ASKS {
        let choice = host.ask(&dialog);
        if let Some(answer) = settle_choice(refusal, choice, pending) {
            return answer;
        }
        host.copy(&refusal_details(refusal));
    }
    Answer::Quit
}

pub fn refusal_alert(dialog: &Dialog) -> ardia_ui::alert::AlertSpec {
    use ardia_ui::alert::{AlertButton, AlertSpec};
    use ardia_ui::primitives::controls::ButtonKind;
    let index_of = |wanted: Choice| {
        dialog
            .buttons
            .iter()
            .position(|(_, choice)| *choice == wanted)
            .unwrap_or(0)
    };
    AlertSpec {
        title: dialog.title.clone().into(),
        detail: dialog.detail.clone().into(),
        buttons: dialog
            .buttons
            .iter()
            .map(|(label, choice)| AlertButton {
                label: (*label).into(),
                kind: match choice {
                    Choice::Quit => ButtonKind::Primary,
                    Choice::ContinueWithoutBackup => ButtonKind::Destructive,
                    Choice::CopyDetails => ButtonKind::Plain,
                },
            })
            .collect(),
        default: index_of(Choice::Quit),
        cancel: index_of(Choice::Quit),
    }
}

pub type RefusalAnswered = Box<dyn FnOnce(Answer, Refusal, &mut gpui::App)>;

pub fn ask_in_window(
    cx: &mut gpui::App,
    refusal: Refusal,
    pending: Option<PendingCounts>,
    answered: impl FnOnce(Answer, Refusal, &mut gpui::App) + 'static,
) {
    let quit_mode = cx.quit_mode();
    cx.set_quit_mode(gpui::QuitMode::Explicit);
    note_refusal(&refusal, pending.as_ref());
    let dialog = refusal_dialog(&refusal);
    let spec = refusal_alert(&dialog);
    let details = refusal_details(&refusal);
    let shared = std::rc::Rc::new(std::cell::RefCell::new(Some((
        refusal,
        Box::new(answered) as RefusalAnswered,
    ))));
    let finish = {
        let shared = shared.clone();
        let carried = crate::counted::carried();
        move |answer: Answer, cx: &mut gpui::App| {
            let taken = shared.borrow_mut().take();
            if let Some((refusal, answered)) = taken {
                let carried = carried.clone();
                cx.defer(move |cx| {
                    let _counting = carried.enter();
                    answered(answer, refusal, cx)
                });
            }
        }
    };
    let mut asks = 0usize;
    let choices = dialog.buttons.clone();
    let on_choice = {
        let shared = shared.clone();
        let finish = finish.clone();
        move |index: usize, cx: &mut gpui::App| {
            let Some((_, choice)) = choices.get(index).copied() else {
                return ardia_ui::alert::AfterChoice::StayOpen;
            };
            asks += 1;
            let settled = match shared.borrow().as_ref() {
                Some((refusal, _)) => settle_choice(refusal, choice, pending.as_ref()),
                None => return ardia_ui::alert::AfterChoice::Close,
            };
            match settled {
                Some(answer) => {
                    finish(answer, cx);
                    ardia_ui::alert::AfterChoice::Close
                }
                None => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(details.clone()));
                    if asks >= MAX_ASKS {
                        finish(Answer::Quit, cx);
                        ardia_ui::alert::AfterChoice::Close
                    } else {
                        ardia_ui::alert::AfterChoice::StayOpen
                    }
                }
            }
        }
    };
    if let Err(problem) = ardia_ui::alert::open_alert(cx, spec, on_choice, move |cx| {
        cx.set_quit_mode(quit_mode);
    }) {
        log::error!("couldn't show the backup refusal dialog, so not starting: {problem:#}");
        cx.set_quit_mode(quit_mode);
        finish(Answer::Quit, cx);
    }
}

pub const TEST_BUILD: bool = cfg!(any(test, feature = "test-build"));

pub fn test_refusal_answer(
    test_hooks: bool,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<Choice> {
    test_refusal_answer_in(TEST_BUILD, test_hooks, env)
}

pub fn test_refusal_answer_in(
    test_build: bool,
    test_hooks: bool,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<Choice> {
    if !(test_build && test_hooks) {
        return None;
    }
    match env(TEST_REFUSAL_ANSWER_ENV).as_deref() {
        Some("quit") => Some(Choice::Quit),
        Some("continue") => Some(Choice::ContinueWithoutBackup),
        _ => None,
    }
}

struct Answering(Choice);

impl RefusalHost for Answering {
    fn ask(&mut self, _: &Dialog) -> Choice {
        self.0
    }

    fn copy(&mut self, _: &str) {}
}

pub fn take_or_ask(
    adoption: Adoption,
    fs: &dyn Durable,
    data_dir: &Path,
    host: Option<&mut dyn RefusalHost>,
    pending: Option<&PendingCounts>,
) -> Result<Option<Adopted>, Refusal> {
    match adoption.take(fs, data_dir) {
        Ok(adopted) => Ok(Some(adopted)),
        Err(refusal) => match answer_refusal(&refusal, host, pending) {
            Answer::ContinueWithoutBackup => Ok(None),
            Answer::Quit => Err(refusal),
        },
    }
}

pub fn take_for_start(
    adoption: Adoption,
    config: &crate::cli::LaunchConfig,
) -> Result<Option<Adopted>, Refusal> {
    let pending = PendingCounts::for_start(&config.data_dir);
    let test_hooks = crate::cli::test_hooks_allowed(config.scratch);
    let mut answering =
        test_refusal_answer(test_hooks, &|name| std::env::var(name).ok()).map(Answering);
    let mut system = SystemHost;
    let host: Option<&mut dyn RefusalHost> = match &mut answering {
        Some(answering) => Some(answering),
        None if config.background => None,
        None => Some(&mut system),
    };
    take_or_ask(
        adoption,
        &crate::sync_engine::store::durable::RealFs,
        &config.data_dir,
        host,
        pending.as_ref(),
    )
}

pub fn refuse_without_backup(refusal: &Refusal) -> i32 {
    log::error!(
        "not starting without a backup of {}: {refusal}",
        refusal.data_dir.display()
    );
    note_start_failure(
        SKIP_TITLE,
        &format!("{}\n\n{SKIP_DETAIL}", refusal.reason.plain()),
    );
    if let Some(queue) = crate::instance::launch_queue(&refusal.data_dir) {
        crate::instance::discard_queued(&queue);
    }
    4
}

struct SystemHost;

impl RefusalHost for SystemHost {
    fn ask(&mut self, dialog: &Dialog) -> Choice {
        platform::ask(dialog)
    }

    fn copy(&mut self, text: &str) {
        platform::copy_text(text);
    }
}
