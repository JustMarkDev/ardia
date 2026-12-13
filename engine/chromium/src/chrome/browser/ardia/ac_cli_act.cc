// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_act.h"

#include <algorithm>
#include <deque>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <tuple>
#include <utility>

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "ui/gfx/geometry/size.h"

namespace ardia {
namespace {

constexpr base::TimeDelta kActPresentationCap = base::Milliseconds(500);
constexpr base::TimeDelta kActArmCap = base::Seconds(3);
constexpr base::TimeDelta kActTailReserve = base::Seconds(2);

std::set<content::WebContents*>& ActiveActTabs() {
  static std::set<content::WebContents*> active;
  return active;
}

class ActOp : public content::WebContentsObserver {
 public:
  static base::ScopedClosureRunner Start(content::WebContents* contents,
                                         ActArgs args,
                                         ActDone done) {
    ActOp* op = new ActOp(contents, std::move(args), std::move(done));
    base::WeakPtr<ActOp> weak = op->weak_factory_.GetWeakPtr();
    op->Begin();
    return base::ScopedClosureRunner(
        base::BindOnce(&ActOp::Fail, weak, std::string("cancelled")));
  }

  void WebContentsDestroyed() override { tab_gone_ = true; Fail("the tab closed"); }
  void PrimaryMainFrameRenderProcessGone(base::TerminationStatus) override {
    tab_gone_ = true;
    Fail("the page's process went away");
  }

  ~ActOp() override {
    ReleaseTabLock();
    if (op_id_) FinishCliOp(op_id_);
  }

 private:
  enum class Phase { kArming, kActing, kSettling, kPresenting, kObserving, kDone };

  ActOp(content::WebContents* contents, ActArgs args, ActDone done)
      : content::WebContentsObserver(contents),
        args_(std::move(args)),
        done_(std::move(done)) {}

  bool Refused() {
    auto refused = ActRefusal(web_contents(), args_);
    if (refused) Fail(*refused);
    return refused.has_value();
  }

  bool FocusedRefused() {
    auto refused = FocusedFrameRefusal(web_contents(), args_.allow_file_pages);
    if (refused) Fail(*refused);
    return refused.has_value();
  }

  void ReleaseBatchButtonIfNeeded() {
    if (!batch_button_down_) return;
    batch_button_down_ = false;
    content::WebContents* contents = web_contents();
    if (!cdp_ || js_dialog_.has_value() || tab_gone_ || !contents ||
        contents->IsBeingDestroyed() || ActRefusal(contents, args_).has_value()) {
      return;
    }
    cdp_->Send("Input.dispatchMouseEvent",
               BuildActBatchReleaseParams(args_, batch_last_point_),
               base::BindOnce([](CdpResult) {}));
  }

  void StopSteps() {
    queued_keys_.clear();
    batch_steps_.clear();
    step_timer_.Stop();
  }

  void ReleaseTabLock() {
    if (!locked_tab_) return;
    ActiveActTabs().erase(locked_tab_);
    locked_tab_ = nullptr;
  }

  void CancelChild() { ++child_epoch_; cancel_child_.RunAndReset(); }

  void CancelSettle() {
    ++settle_epoch_;
    release_settle_.Reset();
    cancel_settle_.RunAndReset();
  }

  void InstallChild(uint64_t epoch, base::ScopedClosureRunner runner) {
    if (phase_ != Phase::kDone && child_epoch_ == epoch) cancel_child_ = std::move(runner);
    else std::ignore = runner.Release();
  }

  void Begin() {
    ++CliCounts().acts;
    content::WebContents* contents = web_contents();
    if (Refused()) return;
    if (ActiveActTabs().contains(contents)) {
      return Fail("another tabs.act is already running on this tab");
    }
    ActiveActTabs().insert(contents);
    locked_tab_ = contents;
    if (!args_.owner.empty()) {
      op_id_ = RegisterCliOp(
          args_.owner, base::BindOnce(&ActOp::Fail, weak_factory_.GetWeakPtr(),
                                      std::string("cancelled")));
    }
    policy_ = std::make_unique<CliPolicyWatch>(
        contents, base::BindRepeating(&ActOp::PolicyChanged,
                                      weak_factory_.GetWeakPtr()));
    drawing_ = contents->IncrementCapturerCount(gfx::Size(), true, false, false);
    settle_timeout_ = args_.settle_args.timeout;
    const base::TimeDelta budget = ComputeActBudget(args_);
    total_deadline_ = base::TimeTicks::Now() + budget;
    deadline_.Start(
        FROM_HERE, budget,
        base::BindOnce(&ActOp::Fail, base::Unretained(this),
                       std::string("the action didn't finish in time")));
    cursors_ = CaptureActCursors(contents, args_);

    std::string error;
    cdp_ = CdpSession::Attach(
        contents, CdpAccess{.allow_file_pages = args_.allow_file_pages},
        &error);
    if (!cdp_) return Fail(error);
    cdp_->SetEventSink(
        base::BindRepeating(&ActOp::OnCdpEvent, weak_factory_.GetWeakPtr()));
    if (args_.settle) {
      SettleArgs settle_args = std::move(args_.settle_args);
      settle_args.on_armed =
          base::BindOnce(&ActOp::OnSettleArmed, weak_factory_.GetWeakPtr());
      settle_args.release_out = &release_settle_;
      const uint64_t epoch = ++settle_epoch_;
      base::ScopedClosureRunner runner = StartSettleOpCallback(
          contents, std::move(settle_args),
          base::BindOnce(&ActOp::OnSettled, weak_factory_.GetWeakPtr(), epoch));
      if (phase_ != Phase::kDone && settle_epoch_ == epoch) cancel_settle_ = std::move(runner);
      else std::ignore = runner.Release();
      if (phase_ == Phase::kDone) return;
      if (!settle_armed_) {
        step_timer_.Start(
            FROM_HERE, std::min(kActArmCap, settle_timeout_),
            base::BindOnce(&ActOp::OnSettleArmed, weak_factory_.GetWeakPtr()));
      }
    }
    cdp_->Send("Page.enable", base::DictValue(),
               base::BindOnce(&ActOp::OnPageEnabled, weak_factory_.GetWeakPtr()));
  }

  void PolicyChanged() { Refused(); }

  void OnPageEnabled(CdpResult) {
    if (phase_ != Phase::kArming) return;
    page_enabled_ = true;
    MaybeDispatch();
  }

  void OnSettleArmed() {
    if (phase_ != Phase::kArming) return;
    settle_armed_ = true;
    step_timer_.Stop();
    MaybeDispatch();
  }

  void MaybeDispatch() {
    if (phase_ != Phase::kArming || !page_enabled_ || (args_.settle && !settle_armed_)) return;
    step_timer_.Stop();
    phase_ = Phase::kActing;
    const bool has_target = !args_.ref.empty() || args_.point.has_value();
    switch (args_.action) {
      case ActAction::kClick: return RunClick(true);
      case ActAction::kClickBatch: return RunClickBatch();
      case ActAction::kType: return has_target ? RunClick(false) : RunTypeClear();
      case ActAction::kPress:
        return has_target ? RunClick(false) : RunPressKey(args_.key, args_.code, args_.modifiers, true);
      case ActAction::kNavigate: return RunNavigate();
    }
  }

  void OnCdpEvent(const std::string& method, base::DictValue params,
                  const std::string&, size_t, bool) {
    if (phase_ == Phase::kDone || method != "Page.javascriptDialogOpening" || js_dialog_.has_value()) {
      return;
    }
    js_dialog_ = ParseActDialog(web_contents(), params);
    const bool acting = phase_ == Phase::kActing;
    switch (input_.OnDialog(acting)) {
      case ActInputTracker::DialogEffect::kCompleted:
        if (acting && args_.action == ActAction::kClickBatch) {
          action_details_ = BuildActBatchDetails(args_, args_.points.size());
        }
        break;
      case ActInputTracker::DialogEffect::kInterrupted:
        action_details_ =
            BuildActReasonDetails(args_, batch_completed_, "interrupted by dialog");
        break;
      case ActInputTracker::DialogEffect::kNotDelivered:
        if (args_.action == ActAction::kClickBatch) {
          action_details_ = BuildActBatchDetails(args_, 0);
        }
        ++CliCounts().acts_not_delivered;
        break;
    }
    StopSteps();
    Complete(std::nullopt);
  }

  void OnClickInputDispatched(bool final_action, bool final_event) {
    if (phase_ != Phase::kActing) return;
    if (final_event) input_.MarkDelivered();
    input_.MarkDispatched(final_action && final_event);
  }

  void RunClickBatch() {
    if (Refused()) return;
    batch_completed_ = 0;
    batch_button_down_ = false;
    batch_steps_ = BuildActClickBatchSteps(args_);
    PumpClickBatch();
  }

  void PumpClickBatch() {
    if (phase_ != Phase::kActing || Refused()) return;
    if (batch_steps_.empty()) {
      action_details_ = BuildActBatchDetails(args_, batch_completed_);
      input_.MarkComplete();
      return StartSettle();
    }
    if (batch_steps_.front().delay_before) {
      batch_steps_.front().delay_before = false;
      step_timer_.Start(
          FROM_HERE, base::Milliseconds(args_.delay_ms),
          base::BindOnce(&ActOp::PumpClickBatch, weak_factory_.GetWeakPtr()));
      return;
    }
    ActBatchStep step = std::move(batch_steps_.front());
    batch_steps_.pop_front();
    batch_last_point_ = step.point;
    if (step.presses_button) batch_button_down_ = true;
    input_.MarkDispatched(batch_steps_.empty());
    cdp_->Send("Input.dispatchMouseEvent", std::move(step.params),
               base::BindOnce(&ActOp::OnBatchStepDone,
                              weak_factory_.GetWeakPtr(),
                              step.completes_point, step.releases_button));
  }

  void OnBatchStepDone(bool completes_point,
                       bool releases_button,
                       CdpResult result) {
    if (phase_ != Phase::kActing) return;
    if (!result.has_value()) return ActionFailed(result.error());
    if (releases_button) batch_button_down_ = false;
    if (completes_point) ++batch_completed_;
    input_.MarkDelivered();
    PumpClickBatch();
  }

  void RunClick(bool final_action) {
    const uint64_t epoch = ++child_epoch_;
    InstallChild(
        epoch,
        StartTabOpCallback(
            web_contents(),
            BuildActClickArgs(
                args_, final_action,
                base::BindRepeating(&ActOp::OnClickInputDispatched,
                                    weak_factory_.GetWeakPtr(), final_action)),
            base::BindOnce(&ActOp::OnClickDone, weak_factory_.GetWeakPtr(),
                           epoch, final_action)));
  }

  void OnClickDone(uint64_t epoch,
                   bool final_action,
                   base::expected<base::DictValue, std::string> outcome) {
    if (phase_ != Phase::kActing || epoch != child_epoch_) return;
    ++child_epoch_;
    std::ignore = cancel_child_.Release();
    if (!outcome.has_value()) {
      if (auto refused = CliReadRefusal(web_contents(), args_.allow_file_pages)) {
        return Fail(*refused);
      }
      action_details_ = base::DictValue()
                            .Set("clicked", false)
                            .Set("reason", outcome.error());
      return AbortAction();
    }
    const bool clicked = outcome->FindBool("clicked").value_or(false);
    action_details_ = std::move(*outcome);
    if (!clicked) {
      input_.Reset();
      ++CliCounts().acts_not_delivered;
      CancelSettle();
      return StartObserve();
    }
    if (final_action) {
      input_.MarkComplete();
      return StartSettle();
    }
    input_.MarkDelivered();
    if (args_.action == ActAction::kType) return RunTypeClear();
    RunPressKey(args_.key, args_.code, args_.modifiers, true);
  }

  void RunTypeClear() {
    if (FocusedRefused()) return;
    if (!args_.clear) return RunInsertText();
    queued_keys_ = BuildActClearKeys();
    PumpQueuedKeys(base::BindOnce(&ActOp::RunInsertText, weak_factory_.GetWeakPtr()),
                   args_.text.empty() && !args_.submit);
  }

  void PumpQueuedKeys(base::OnceClosure then, bool final_step) {
    if (phase_ != Phase::kActing || FocusedRefused()) return;
    if (queued_keys_.empty()) return std::move(then).Run();
    base::DictValue next = std::move(queued_keys_.front());
    queued_keys_.pop_front();
    input_.MarkDispatched(final_step && queued_keys_.empty());
    cdp_->Send("Input.dispatchKeyEvent", std::move(next),
               base::BindOnce(&ActOp::OnQueuedKeyDone, weak_factory_.GetWeakPtr(),
                              std::move(then), final_step));
  }

  void OnQueuedKeyDone(base::OnceClosure then, bool final_step, CdpResult result) {
    if (phase_ != Phase::kActing) return;
    if (!result.has_value()) return ActionFailed(result.error());
    input_.MarkDelivered();
    PumpQueuedKeys(std::move(then), final_step);
  }

  void RunInsertText() {
    if (phase_ != Phase::kActing || FocusedRefused()) return;
    if (args_.text.empty()) {
      if (args_.submit) return RunPressKey("Enter", "Enter", 0, true);
      if (input_.Delivered()) input_.MarkComplete();
      else ++CliCounts().acts_not_delivered;
      return StartSettle();
    }
    input_.MarkDispatched(!args_.submit);
    cdp_->Send("Input.insertText", base::DictValue().Set("text", args_.text),
               base::BindOnce(&ActOp::OnTextInserted, weak_factory_.GetWeakPtr()));
  }

  void OnTextInserted(CdpResult result) {
    if (phase_ != Phase::kActing) return;
    if (!result.has_value()) return ActionFailed(result.error());
    if (args_.submit) {
      input_.MarkDelivered();
      return RunPressKey("Enter", "Enter", 0, true);
    }
    input_.MarkComplete();
    StartSettle();
  }

  void RunPressKey(const std::string& key,
                   const std::string& code,
                   int modifiers,
                   bool final_step) {
    if (FocusedRefused()) return;
    queued_keys_ = BuildActPressKeys(key, code, modifiers);
    PumpQueuedKeys(base::BindOnce(&ActOp::OnKeySequenceDone,
                                  weak_factory_.GetWeakPtr(), final_step),
                   final_step);
  }

  void OnKeySequenceDone(bool final_step) {
    if (phase_ == Phase::kActing && final_step) {
      input_.MarkComplete();
      StartSettle();
    }
  }

  void RunNavigate() {
    input_.MarkDispatched(true);
    cdp_->Send("Page.navigate", base::DictValue().Set("url", args_.url),
               base::BindOnce(&ActOp::OnNavigated, weak_factory_.GetWeakPtr()));
  }

  void OnNavigated(CdpResult result) {
    if (phase_ != Phase::kActing) return;
    if (!result.has_value()) return ActionFailed(result.error());
    if (const std::string* err = result->FindString("errorText");
        err && !err->empty()) {
      return ActionFailed(*err);
    }
    input_.MarkComplete();
    StartSettle();
  }

  void ActionFailed(const std::string& reason) {
    ReleaseBatchButtonIfNeeded();
    action_details_ = BuildActReasonDetails(args_, batch_completed_, reason);
    StopSteps();
    AbortAction();
  }

  void AbortAction() {
    input_.MarkFailed();
    if (!input_.Delivered()) ++CliCounts().acts_not_delivered;
    CancelSettle();
    StartObserve();
  }

  void StartSettle() {
    if (phase_ == Phase::kDone) return;
    if (!args_.settle || js_dialog_.has_value() || !release_settle_) {
      CancelSettle();
      return StartPresentation();
    }
    if (Refused()) return;
    phase_ = Phase::kSettling;
    const base::TimeDelta budget_left =
        total_deadline_ - kActTailReserve - base::TimeTicks::Now();
    const base::TimeDelta timeout =
        std::min(settle_timeout_, std::max(base::TimeDelta(), budget_left));
    std::move(release_settle_).Run(timeout);
  }

  void OnSettled(uint64_t epoch,
                 base::expected<base::DictValue, std::string> outcome) {
    if (phase_ == Phase::kDone || epoch != settle_epoch_) return;
    ++settle_epoch_;
    std::ignore = cancel_settle_.Release();
    release_settle_.Reset();
    if (phase_ == Phase::kSettling) {
      if (outcome.has_value()) settle_summary_ = std::move(*outcome);
      else if (Refused()) return;
      return StartPresentation();
    }
    if (!outcome.has_value()) {
      if (phase_ == Phase::kArming) return Fail(outcome.error());
      Refused();
    }
  }

  void StartPresentation() {
    if (phase_ == Phase::kDone) return;
    if (js_dialog_.has_value() || !input_.Delivered()) {
      presented_ = false;
      return StartObserve();
    }
    content::RenderFrameHost* main = web_contents()->GetPrimaryMainFrame();
    content::RenderWidgetHost* widget =
        main ? main->GetRenderWidgetHost() : nullptr;
    if (!widget) {
      presented_ = false;
      return StartObserve();
    }
    phase_ = Phase::kPresenting;
    step_timer_.Start(
        FROM_HERE, kActPresentationCap,
        base::BindOnce(&ActOp::OnPresented, weak_factory_.GetWeakPtr(), false));
    widget->ForceRedrawAndNotifyPresentation(
        base::BindOnce(&ActOp::OnPresented, weak_factory_.GetWeakPtr()));
  }

  void OnPresented(bool presented) {
    if (phase_ != Phase::kPresenting) return;
    step_timer_.Stop();
    presented_ = presented;
    StartObserve();
  }

  void StartObserve() {
    if (phase_ == Phase::kDone) return;
    content::WebContents* contents = web_contents();
    if (!contents || contents->IsBeingDestroyed()) return Fail("the tab closed");
    if (Refused()) return;
    if (!args_.observe_page || js_dialog_.has_value()) {
      return Complete(std::nullopt);
    }
    phase_ = Phase::kObserving;
    const uint64_t epoch = ++child_epoch_;
    InstallChild(epoch,
                 StartTabOpCallback(
                     contents, BuildActPageDeltaArgs(args_, cursors_),
                     base::BindOnce(&ActOp::OnPageDelta, weak_factory_.GetWeakPtr(),
                                    epoch)));
  }

  void OnPageDelta(uint64_t epoch,
                   base::expected<base::DictValue, std::string> outcome) {
    if (phase_ != Phase::kObserving || epoch != child_epoch_) return;
    ++child_epoch_;
    std::ignore = cancel_child_.Release();
    Complete(outcome.has_value()
                 ? std::optional<base::DictValue>(std::move(*outcome))
                 : std::nullopt);
  }

  void Complete(std::optional<base::DictValue> page_delta) {
    auto result = BuildFinalActOutcome(
        web_contents(), args_, cursors_, input_.Complete(),
        input_.Delivered(), presented_, std::move(action_details_),
        std::move(settle_summary_), std::move(js_dialog_), std::move(page_delta));
    if (!result.has_value()) return Fail(result.error());
    Finish(std::move(*result));
  }

  void Fail(const std::string& why) {
    ++CliCounts().acts_failed;
    Finish(base::unexpected(why));
  }

  void Finish(base::expected<base::DictValue, std::string> outcome) {
    if (phase_ == Phase::kDone) return;
    phase_ = Phase::kDone;
    deadline_.Stop();
    StopSteps();
    ReleaseBatchButtonIfNeeded();
    CancelSettle();
    CancelChild();
    drawing_.RunAndReset();
    cdp_.reset();
    ReleaseTabLock();
    Observe(nullptr);
    if (done_) std::move(done_).Run(std::move(outcome));
    weak_factory_.InvalidateWeakPtrs();
    base::SequencedTaskRunner::GetCurrentDefault()->DeleteSoon(FROM_HERE, this);
  }

  ActArgs args_;
  ActDone done_;
  ActCursors cursors_;
  content::WebContents* locked_tab_ = nullptr;
  int op_id_ = 0;
  uint64_t child_epoch_ = 0;
  uint64_t settle_epoch_ = 0;
  Phase phase_ = Phase::kArming;
  ActInputTracker input_;
  bool page_enabled_ = false;
  bool settle_armed_ = false;
  bool presented_ = false;
  bool tab_gone_ = false;
  bool batch_button_down_ = false;
  gfx::PointF batch_last_point_;
  base::TimeDelta settle_timeout_;
  base::TimeTicks total_deadline_;
  base::OnceCallback<void(base::TimeDelta)> release_settle_;
  std::optional<ActDialog> js_dialog_;
  std::optional<base::DictValue> action_details_;
  std::optional<base::DictValue> settle_summary_;
  std::deque<base::DictValue> queued_keys_;
  std::deque<ActBatchStep> batch_steps_;
  size_t batch_completed_ = 0;
  base::ScopedClosureRunner drawing_;
  base::ScopedClosureRunner cancel_child_;
  base::ScopedClosureRunner cancel_settle_;
  std::unique_ptr<CliPolicyWatch> policy_;
  std::unique_ptr<CdpSession> cdp_;
  base::OneShotTimer deadline_;
  base::OneShotTimer step_timer_;
  base::WeakPtrFactory<ActOp> weak_factory_{this};
};

}

base::ScopedClosureRunner StartActOpCallback(content::WebContents* contents,
                                             ActArgs args,
                                             ActDone done) {
  return ActOp::Start(contents, std::move(args), std::move(done));
}

}
