use std::task::Poll;

use ardia_state::WindowId;
use ardia_ui::{Confirmation, NativeMenuItem};
use futures::channel::oneshot;
use futures::future::{Either, select};

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub fn native_menu(&self, items: Vec<NativeMenuItem>) -> oneshot::Receiver<Option<String>> {
        self.native_menu_at(items, None)
    }

    pub(crate) fn native_menu_at(
        &self,
        items: Vec<NativeMenuItem>,
        bounds: Option<gpui::Bounds<gpui::Pixels>>,
    ) -> oneshot::Receiver<Option<String>> {
        let (answer, reply) = oneshot::channel();
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        let test_file = crate::menu_test::test_file(
            self.config.scratch,
            self.config.data_dir.as_deref(),
            test.as_deref(),
        );
        if let Some(file) = test_file {
            let _ = answer.send(crate::menu_test::answer(&items, &file));
            return reply;
        }
        if self.config.background {
            log::info!(
                "pop-up menu (not shown): {}",
                crate::menu_test::describe(&items)
            );
        }
        let art = crate::native_ui::platform::prepare_menu_art(&items).map(|decode| {
            crate::counted::prepare_in_background(
                self.background_executor.get(),
                "menu-art",
                decode,
            )
        });
        self.spawn_under(crate::counted::token(), async move {
            let art = match art {
                Some(art) => art.await.ok(),
                None => None,
            };
            crate::native_ui::platform::with_menu_art(art, || {
                crate::popup_host::popup_menu(
                    &items,
                    bounds,
                    Box::new(move |chosen| {
                        let _ = answer.send(chosen);
                    }),
                );
            });
        });
        reply
    }

    fn test_confirm(&self, question: &Confirmation) -> Option<oneshot::Receiver<bool>> {
        self.test_confirm_titled(question, "Cancel")
    }

    pub(crate) fn a_person_can_see_questions(&self) -> bool {
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        !self.config.background
            || crate::menu_test::dialog_test_file(
                self.config.scratch,
                self.config.data_dir.as_deref(),
                test.as_deref(),
            )
            .is_some()
    }

    fn test_confirm_titled(
        &self,
        question: &Confirmation,
        cancel: &str,
    ) -> Option<oneshot::Receiver<bool>> {
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        let file = crate::menu_test::dialog_test_file(
            self.config.scratch,
            self.config.data_dir.as_deref(),
            test.as_deref(),
        )?;
        let (answer, reply) = oneshot::channel();
        let _ = answer.send(crate::menu_test::confirm_answer_titled(
            question, cancel, &file,
        ));
        Some(reply)
    }

    pub fn ask_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        if let Some(reply) = self.test_confirm(&question) {
            return reply;
        }
        self.prompt_attached(window, cx, question)
    }

    pub fn hold_confirmations(&self) {
        self.bridge.lock().confirm_hold.get_or_insert_with(Vec::new);
    }

    pub fn held_confirmations(&self) -> usize {
        self.bridge.lock().confirm_hold.as_ref().map_or(0, |held| {
            held.iter().filter(|answer| !answer.is_canceled()).count()
        })
    }

    pub fn answer_held_confirmations(&self, yes: bool) {
        let held = self.bridge.lock().confirm_hold.take().unwrap_or_default();
        for answer in held {
            let _ = answer.send(yes);
        }
    }

    pub fn ask_in_window(
        &self,
        window: &WindowId,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        self.ask_in_window_titled(window, question, "Cancel")
    }

    pub fn ask_in_window_titled(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
    ) -> oneshot::Receiver<bool> {
        self.ask_in_window_unless_unshown(window, question, cancel, false)
    }

    pub fn ask_in_window_unless_unshown(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
        unshown: bool,
    ) -> oneshot::Receiver<bool> {
        if let Some(reply) = self.test_confirm_titled(&question, cancel) {
            return reply;
        }
        let (answer, reply) = oneshot::channel();
        let answer = {
            let mut bridge = self.bridge.lock();
            match bridge.confirm_hold.as_mut() {
                Some(held) => {
                    held.push(answer);
                    return reply;
                }
                None => answer,
            }
        };
        self.prompt_in_window(window, question, cancel, unshown, answer);
        reply
    }

    pub fn ask_in_window_seen(
        &self,
        window: &WindowId,
        question: Confirmation,
    ) -> oneshot::Receiver<Option<bool>> {
        let (mut answer, reply) = oneshot::channel();
        let given = self.test_confirm_titled(&question, "Cancel").or_else(|| {
            let mut bridge = self.bridge.lock();
            let held = bridge.confirm_hold.as_mut()?;
            let (said, given) = oneshot::channel();
            held.push(said);
            Some(given)
        });
        if let Some(given) = given {
            self.spawn_under(crate::counted::token(), async move {
                let given = match select(given, answer.cancellation()).await {
                    Either::Left((given, _)) => given,
                    Either::Right(_) => return,
                };
                let _ = answer.send(given.ok());
            });
            return reply;
        }
        self.prompt_in_window_seen(window, question, answer);
        reply
    }

    pub(crate) fn confirm_wanted(&self, id: u64) -> bool {
        self.bridge
            .lock()
            .webkit
            .confirms
            .get(&id)
            .is_some_and(|answer| !answer.is_canceled())
    }

    pub(crate) fn confirm_unwanted(&self, id: u64) -> impl Future<Output = ()> + use<> {
        let weak = self.weak();
        std::future::poll_fn(move |cx| {
            weak.upgrade().map_or(Poll::Ready(()), |coordinator| {
                coordinator
                    .bridge
                    .lock()
                    .webkit
                    .confirms
                    .get_mut(&id)
                    .map_or(Poll::Ready(()), |answer| answer.poll_canceled(cx))
            })
        })
    }
}
