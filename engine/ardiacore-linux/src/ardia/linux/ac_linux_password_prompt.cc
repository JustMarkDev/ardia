#include "ardia/linux/ac_linux_password_prompt.h"

#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <utility>

#include "ardia/linux/ac_linux_app_host.h"
#include "ardia/linux/ac_linux_password_check.h"
#include "ardia/linux/ac_linux_password_field.h"
#include "ardia/linux/ac_linux_password_turn.h"
#include "ardia/linux/ac_linux_secret_text.h"
#include "ardia/linux/ac_linux_wayland_host.h"
#include "ardia/linux/ac_linux_x11_host.h"
#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_reauth_linux.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface_iterator.h"
#include "ui/base/base_window.h"
#include "content/public/browser/browser_thread.h"
#include "ui/base/mojom/dialog_button.mojom.h"
#include "ui/base/mojom/ui_base_types.mojom.h"
#include "ui/views/controls/message_box_view.h"
#include "ui/views/border.h"
#include "ui/views/layout/layout_provider.h"
#include "ui/views/view_class_properties.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_observer.h"
#include "ui/views/window/dialog_delegate.h"

namespace ardia::linux_password {
namespace {

struct Checker {
  bool probed = false;
  std::optional<std::string> helper;
  std::optional<std::string> user;
};

Checker& TheChecker() {
  static base::NoDestructor<Checker> checker;
  return *checker;
}

Throttle& TheThrottle() {
  static Throttle throttle;
  return throttle;
}

int64_t NowMs() {
  return (base::TimeTicks::Now() - base::TimeTicks()).InMilliseconds();
}

std::string WaitText(int64_t wait_ms) {
  if (wait_ms <= 0) {
    return std::string();
  }
  return " Wait " + base::NumberToString((wait_ms + 999) / 1000) + " seconds, then try again.";
}

void Finish(Profile* profile, uint64_t request, Next next);
ardiacore::LinuxDialogParent ParentInApp(Profile* profile, uint64_t request);

FallbackAnswer AnswerFor(Next next) {
  switch (next) {
    case Next::kGranted:
      return FallbackAnswer::kGranted;
    case Next::kCancelled:
      return FallbackAnswer::kCancelled;
    case Next::kIgnore:
    case Next::kAskAgain:
    case Next::kCheck:
    case Next::kUnavailable:
      return FallbackAnswer::kUnavailable;
  }
  return FallbackAnswer::kUnavailable;
}

views::Widget* ParentFor(Profile* profile) {
  views::Widget* parent = nullptr;
  ForEachCurrentBrowserWindowInterfaceOrderedByActivation([&](BrowserWindowInterface* browser) {
    if (browser->GetProfile() != profile || !browser->GetWindow()) {
      return true;
    }
    parent = views::Widget::GetWidgetForNativeWindow(browser->GetWindow()->GetNativeWindow());
    return !parent;
  });
  return parent;
}

class Confirmation : public views::WidgetObserver {
 public:
  Confirmation(Profile* profile,
               uint64_t request,
               std::u16string purpose,
               base::OnceCallback<void(FallbackAnswer)> done)
      : profile_(profile), request_(request), purpose_(std::move(purpose)), done_(std::move(done)) {}

  ~Confirmation() override {
    weak_factory_.InvalidateWeakPtrs();
    Close();
  }

  base::OnceCallback<void(FallbackAnswer)> Retire() {
    turn_.Withdrawn();
    weak_factory_.InvalidateWeakPtrs();
    profile_ = nullptr;
    return std::move(done_);
  }

  void Show(const std::string& problem) {
    DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
    const bool own_window = ardiacore::LinuxAppHostActive();
    views::Widget* parent = own_window ? nullptr : ParentFor(profile_);
    if (!own_window && (!parent || parent->IsClosed() || parent->is_destroying())) {
      return End(turn_.CouldNotShow());
    }
    delegate_ = std::make_unique<views::DialogDelegate>();
    delegate_->SetOwnershipOfNewWidget(views::Widget::InitParams::CLIENT_OWNS_WIDGET);
    delegate_->SetTitle(u"Confirm It's You");
    delegate_->SetModalType(own_window ? ui::mojom::ModalType::kNone : ui::mojom::ModalType::kWindow);
    delegate_->SetButtonLabel(ui::mojom::DialogButton::kOk, u"Confirm");
    delegate_->SetButtonLabel(ui::mojom::DialogButton::kCancel, u"Cancel");
    std::u16string text = u"Ardia is trying to ";
    text += purpose_;
    text += u".\n\n";
    text += base::UTF8ToUTF16(problem.empty() ? "Enter the password you use to log in to this computer." : problem);
    auto field = std::make_unique<PasswordField>(u"Login password");
    if (!field->usable()) {
      return End(turn_.CouldNotShow());
    }
    const views::LayoutProvider* layout = views::LayoutProvider::Get();
    gfx::Insets sides = layout->GetInsetsMetric(views::INSETS_DIALOG);
    sides.set_top_bottom(0, 0);
    gfx::Insets edges =
        layout->GetDialogInsetsForContentType(views::DialogContentType::kText, views::DialogContentType::kControl);
    edges.set_left_right(0, 0);
    field->SetProperty(views::kMarginsKey, sides);
    auto message = std::make_unique<views::MessageBoxView>(text);
    message->SetBorder(views::CreateEmptyBorder(edges));
    field_ = message->AddChildView(std::move(field));
    delegate_->SetInitiallyFocusedView(field_);
    delegate_->SetContentsView(std::move(message));
    widget_.reset(views::DialogDelegate::CreateDialogWidget(
        delegate_.get(), own_window ? gfx::NativeWindow() : parent->GetNativeWindow(),
        own_window ? gfx::NativeView() : parent->GetNativeView()));
    observation_.Observe(widget_.get());
    widget_->MakeCloseSynchronous(
        base::BindOnce(&Confirmation::OnClose, weak_factory_.GetWeakPtr()));
    if (!own_window) {
      return widget_->Show();
    }
    const ardiacore::LinuxDialogParent asked_from = ParentInApp(profile_, request_);
    const gfx::NativeWindow dialog = widget_->GetNativeWindow();
    ardiacore::linux_app::SetX11DialogParent(dialog, asked_from.window);
    widget_->Show();
    ardiacore::linux_app::SetWaylandDialogParent(dialog, asked_from.toplevel);
  }

  void OnWidgetDestroying(views::Widget* widget) override {
    if (field_) {
      field_->Clear();
    }
    Forced();
  }
  void OnWidgetDestroyed(views::Widget* widget) override { Forced(); }

 private:
  void End(Next next) {
    if (next != Next::kIgnore) {
      Finish(profile_, request_, next);
    }
  }

  void Close() {
    observation_.Reset();
    if (field_) {
      field_->Clear();
    }
    field_ = nullptr;
    widget_.reset();
    delegate_.reset();
  }

  void Forced() {
    observation_.Reset();
    field_ = nullptr;
    if (const Next next = turn_.Closed(); next != Next::kIgnore) {
      base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce(&Confirmation::End, weak_factory_.GetWeakPtr(), next));
    }
  }

  void OnClose(views::Widget::ClosedReason reason) {
    DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
    const bool accepted = reason == views::Widget::ClosedReason::kAcceptButtonClicked;
    std::unique_ptr<SecretBytes> password;
    if (accepted && field_) {
      password = field_->TakeUtf8();
    }
    observation_.Reset();
    Close();
    if (!accepted) {
      return End(turn_.Closed());
    }
    const Checker& checker = TheChecker();
    const int64_t wait = TheThrottle().WaitMs(NowMs());
    std::string problem;
    Submission submission = Submission::kReady;
    if (!password) {
      problem = "That password is too long to check.";
      submission = Submission::kUnusable;
    } else if (std::optional<std::string> unusable = UnusablePassword(password->view())) {
      problem = *unusable;
      submission = Submission::kUnusable;
    } else if (wait > 0) {
      problem = "Too many wrong passwords." + WaitText(wait);
      submission = Submission::kTooSoon;
    } else if (!checker.helper || !checker.user) {
      submission = Submission::kNoHelper;
    }
    const Next next = turn_.Submitted(submission);
    if (next == Next::kAskAgain) {
      return Show(problem);
    }
    if (next != Next::kCheck) {
      return End(next);
    }
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE,
        {base::MayBlock(), base::TaskPriority::USER_BLOCKING,
         base::TaskShutdownBehavior::CONTINUE_ON_SHUTDOWN},
        base::BindOnce(
            [](std::string helper, std::string user, std::unique_ptr<SecretBytes> password) {
              return RunHelper(helper, user, password->view());
            },
            *checker.helper, *checker.user, std::move(password)),
        base::BindOnce(&Confirmation::Checked, weak_factory_.GetWeakPtr(), turn_.check()));
  }

  void Checked(uint64_t check, Verdict verdict) {
    const Next next = turn_.Checked(check, verdict);
    if (next == Next::kGranted) {
      TheThrottle().NoteRight();
    }
    if (next == Next::kAskAgain) {
      TheThrottle().NoteWrong(NowMs());
      return Show("That isn't your login password." + WaitText(TheThrottle().WaitMs(NowMs())));
    }
    End(next);
  }

  raw_ptr<Profile> profile_;
  const uint64_t request_;
  std::u16string purpose_;
  base::OnceCallback<void(FallbackAnswer)> done_;
  std::unique_ptr<views::DialogDelegate> delegate_;
  std::unique_ptr<views::Widget> widget_;
  raw_ptr<PasswordField> field_ = nullptr;
  PromptTurn turn_;
  base::ScopedObservation<views::Widget, views::WidgetObserver> observation_{this};
  base::WeakPtrFactory<Confirmation> weak_factory_{this};
};

PendingPrompts<Profile, Confirmation>& Pending() {
  static base::NoDestructor<PendingPrompts<Profile, Confirmation>> pending;
  return *pending;
}

ardiacore::LinuxDialogParent ParentInApp(Profile* profile, uint64_t request) {
  const ardiacore::LinuxDialogParent parent =
      ardiacore::LinuxAppDialogParent(Pending().AskedFrom(profile));
  Pending().AskFrom(profile, request, parent.window);
  return parent;
}

void Finish(Profile* profile, uint64_t request, Next next) {
  std::unique_ptr<Confirmation> confirmation = Pending().Take(profile, request);
  if (!confirmation) {
    return;
  }
  base::OnceCallback<void(FallbackAnswer)> done = confirmation->Retire();
  base::SequencedTaskRunner::GetCurrentDefault()->DeleteSoon(FROM_HERE, std::move(confirmation));
  if (done) {
    std::move(done).Run(AnswerFor(next));
  }
}

void Cancel(Profile* profile) {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
  Finish(profile, Pending().Current(profile), Next::kCancelled);
}

void Confirm(Profile* profile,
             const std::u16string& purpose,
             base::OnceCallback<void(FallbackAnswer)> done) {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
  Cancel(profile);
  const uint64_t request = Pending().NextRequest();
  Pending()
      .Open(profile, request, std::make_unique<Confirmation>(profile, request, purpose, std::move(done)))
      ->Show(std::string());
}

bool Available() {
  const Checker& checker = TheChecker();
  return checker.probed && checker.helper && checker.user;
}

}

void HostWindowGone(uint64_t window) {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
  for (const auto& [profile, request] : Pending().AskedFromWindow(window)) {
    Finish(profile, request, Next::kCancelled);
  }
}

void InstallReauthFallback() {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce([] {
        Checker found;
        found.probed = true;
        found.helper = FindHelper();
        found.user = CurrentUser();
        return found;
      }),
      base::BindOnce([](Checker found) { TheChecker() = std::move(found); }));
  ardia::SetReauthFallback({base::BindRepeating(&Available), base::BindRepeating(&Confirm),
                            base::BindRepeating(&Cancel)});
}

}
