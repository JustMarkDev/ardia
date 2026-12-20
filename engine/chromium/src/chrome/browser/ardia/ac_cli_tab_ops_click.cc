// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_tab_ops_internal.h"

#include <cmath>
#include <string>
#include <utility>

#include "base/functional/bind.h"
#include "base/location.h"
#include "base/strings/stringprintf.h"
#include "base/task/sequenced_task_runner.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"

namespace ardia {
namespace {

bool AxNodeDisabled(const base::DictValue& node) {
  const base::ListValue* properties = node.FindList("properties");
  if (!properties) {
    return false;
  }
  for (const base::Value& property : *properties) {
    const base::DictValue* dict = property.GetIfDict();
    const std::string* name = dict ? dict->FindString("name") : nullptr;
    const base::DictValue* holder = dict ? dict->FindDict("value") : nullptr;
    const base::Value* value = holder ? holder->Find("value") : nullptr;
    if (name && *name == "disabled" && value &&
        ((value->is_bool() && value->GetBool()) ||
         (value->is_string() && value->GetString() == "true"))) {
      return true;
    }
  }
  return false;
}

bool LiveAxNodeMatches(const CdpResult& result,
                       int dom,
                       const AxItem& cached) {
  const base::ListValue* nodes =
      result.has_value() ? result->FindList("nodes") : nullptr;
  if (!nodes) {
    return false;
  }
  for (const base::Value& entry : *nodes) {
    const base::DictValue* node = entry.GetIfDict();
    if (!node || node->FindInt("backendDOMNodeId") != dom) {
      continue;
    }
    const base::DictValue* role = node->FindDict("role");
    const std::string* live_role = role ? role->FindString("value") : nullptr;
    return !node->FindBool("ignored").value_or(false) && live_role &&
           !live_role->empty() && *live_role != "none" &&
           *live_role != "presentation" && *live_role == cached.role &&
           !AxNodeDisabled(*node);
  }
  return false;
}

}

void TabOp::LocateTarget() {
  if (!args_.ref.empty()) {
    RefStore::CreateForWebContents(web_contents());
    RefStore::Resolved resolved =
        RefStore::FromWebContents(web_contents())->Resolve(args_.ref, *model_);
    if (resolved.item < 0) {
      ++CliCounts().refs_stale;
      return Fail(resolved.error);
    }
    if (resolved.rebound) {
      ++CliCounts().refs_rebound;
      rebound_ = true;
    }
    target_ = resolved.item;
    const AxItem& item = model_->items[target_];
    if (!model_->InViewport(target_) && scroll_tries_ < kMaxScrollTries &&
        item.dom > 0 && model_->frames[item.frame].reachable) {
      ++scroll_tries_;
      scrolled_ = true;
      return probe_->Send(
          "DOM.scrollIntoViewIfNeeded",
          base::DictValue().Set("backendNodeId", item.dom),
          base::BindOnce(&TabOp::Scrolled, weak_factory_.GetWeakPtr()),
          model_->frames[item.frame].session);
    }
    if (scrolled_ && last_box_ &&
        (item.box.origin() - last_box_->origin()).Length() > 1.0f &&
        scroll_tries_ < kMaxScrollTries) {
      ++scroll_tries_;
      last_box_ = item.box;
      return RetakeAfterDelay();
    }
    if (!model_->InViewport(target_)) {
      return Fail("the element isn't in view and couldn't be scrolled to");
    }
    point_ = model_->ClickPoint(target_);
  } else if (args_.point) {
    point_ = *args_.point;
  } else {
    return Fail("give a ref or a point");
  }
  HitAt(point_, target_,
        base::BindOnce(&TabOp::TargetHit, weak_factory_.GetWeakPtr()));
}

void TabOp::Scrolled(CdpResult result) {
  last_box_ = model_->items[target_].box;
  RetakeAfterFrame(model_->items[target_].frame);
}

void TabOp::RetakeAfterDelay() {
  base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE, base::BindOnce(&TabOp::TakeTree, weak_factory_.GetWeakPtr()),
      kScrollFrameCap);
}

void TabOp::RetakeAfterFrame(int frame_idx) {
  content::WebContents* contents = web_contents();
  if (!contents || contents->IsBeingDestroyed()) {
    return Fail("the tab closed");
  }
  const uint64_t gen = ++scroll_frame_gen_;
  waiting_scroll_frame_ = true;
  scroll_timer_.Start(FROM_HERE, kScrollFrameCap,
                      base::BindOnce(&TabOp::ScrollFrameTimedOut,
                                     weak_factory_.GetWeakPtr(), gen));
  content::RenderFrameHost* target_rfh = nullptr;
  if (model_ && frame_idx >= 0 &&
      static_cast<size_t>(frame_idx) < model_->frames.size()) {
    target_rfh = FrameWithToken(contents, model_->frames[frame_idx].token);
  }
  if (!target_rfh) {
    target_rfh = contents->GetPrimaryMainFrame();
  }
  target_rfh->InsertVisualStateCallback(base::BindOnce(
      &TabOp::ScrollFrameReady, weak_factory_.GetWeakPtr(), gen));
}

void TabOp::ScrollFrameReady(uint64_t gen, bool committed) {
  if (!waiting_scroll_frame_ || finished_ || gen != scroll_frame_gen_ ||
      !committed) {
    return;
  }
  waiting_scroll_frame_ = false;
  scroll_timer_.Stop();
  TakeTree();
}

void TabOp::ScrollFrameTimedOut(uint64_t gen) {
  if (!waiting_scroll_frame_ || finished_ || gen != scroll_frame_gen_) {
    return;
  }
  waiting_scroll_frame_ = false;
  TakeTree();
}

void TabOp::TargetHit(int hit) {
  if (RetakeIfStale()) {
    return;
  }
  RefStore::CreateForWebContents(web_contents());
  RefStore* refs = RefStore::FromWebContents(web_contents());
  base::DictValue out;
  out.Set("point", base::ListValue()
                       .Append(std::round(point_.x() * 10) / 10)
                       .Append(std::round(point_.y() * 10) / 10));
  out.Set("verified", hit >= 0);
  if (hit >= 0) {
    out.Set("hit", DescribeItem(*model_, refs, hit));
  }
  if (target_ >= 0) {
    out.Set("target", DescribeItem(*model_, refs, target_));
    if (rebound_) {
      out.Set("rebound", true);
    }
  }
  const int blocker = ReportBlocker(*model_, refs, hit, target_, &out);
  if (args_.kind == TabOpKind::kHitTest) {
    return Finish(std::move(out));
  }
  if (blocker >= 0 && !args_.force) {
    ++CliCounts().clicks_blocked;
    out.Set("clicked", false);
    return Finish(std::move(out));
  }
  if (hit < 0 && !args_.force) {
    ++CliCounts().clicks_unverified;
    out.Set("clicked", false);
    out.Set("reason", "unverified");
    return Finish(std::move(out));
  }
  if (HitFrameRefused(web_contents(), *model_, hit)) {
    out.Set("clicked", false);
    out.Set("reason", "refused");
    return Finish(std::move(out));
  }
  if (target_ >= 0) {
    recheck_frame_ = model_->frames[model_->items[target_].frame].token;
    recheck_dom_ = model_->items[target_].dom;
  }
  if (hit >= 0) {
    first_hit_frame_ = model_->frames[model_->items[hit].frame].token;
    first_hit_dom_ = model_->items[hit].dom;
  }
  result_ = std::move(out);
  WaitForFrame();
}

void TabOp::WaitForFrame() {
  waiting_frame_ = true;
  frame_timer_.Start(FROM_HERE, kFrameWait,
                     base::BindOnce(&TabOp::FrameReady,
                                    weak_factory_.GetWeakPtr(), false));
  web_contents()->GetPrimaryMainFrame()->InsertVisualStateCallback(
      base::BindOnce(&TabOp::FrameReady, weak_factory_.GetWeakPtr()));
}

void TabOp::FrameReady(bool committed) {
  if (!waiting_frame_) {
    return;
  }
  waiting_frame_ = false;
  frame_timer_.Stop();
  Press("mouseMoved");
}

void TabOp::Recheck() {
  rechecking_ = false;
  target_ = -1;
  if (!recheck_frame_.empty()) {
    const int frame = model_->FrameWithToken(recheck_frame_);
    target_ = frame >= 0 ? model_->Find(frame, recheck_dom_) : -1;
    if (target_ < 0) {
      return Rechecked(-1);
    }
  }
  HitAt(point_, target_,
        base::BindOnce(&TabOp::Rechecked, weak_factory_.GetWeakPtr()));
}

void TabOp::Rechecked(int hit) {
  const bool same_hit =
      hit >= 0 && model_->frames[model_->items[hit].frame].token ==
                      first_hit_frame_ &&
                  model_->items[hit].dom == first_hit_dom_;
  const bool modal_blocks = hit >= 0 && model_->modal >= 0 &&
                            !model_->IsAncestor(model_->modal, hit);
  const bool moved =
      hit < 0 || (target_ >= 0 ? BlockerOf(*model_, hit, target_) >= 0
                               : !same_hit || modal_blocks);
  if (!moved && !HitFrameRefused(web_contents(), *model_, hit)) {
    return Press("mousePressed");
  }
  ++CliCounts().clicks_blocked;
  RefStore::CreateForWebContents(web_contents());
  base::DictValue out =
      DescribeClick(*model_, RefStore::FromWebContents(web_contents()), point_,
                    hit, target_);
  out.Set("clicked", false);
  out.Set("reason", moved ? "moved" : "refused");
  Finish(std::move(out));
}

void TabOp::Press(const std::string& type) {
  if (std::optional<std::string> refused = CliTabRefusal(web_contents())) {
    return Fail(*refused);
  }
  if (type == "mousePressed") {
    pressing_ = true;
    ++presses_;
    if (args_.on_input_dispatched) {
      args_.on_input_dispatched.Run(false);
    }
  } else if (type == "mouseReleased" && presses_ >= args_.click_count &&
             args_.on_input_dispatched) {
    args_.on_input_dispatched.Run(true);
  }
  base::DictValue params;
  params.Set("type", type);
  params.Set("x", point_.x());
  params.Set("y", point_.y());
  params.Set("modifiers", args_.modifiers);
  if (type != "mouseMoved") {
    params.Set("button", args_.button);
    params.Set("clickCount", presses_);
    params.Set("buttons", type == "mousePressed"
                              ? (args_.button == "right"    ? 2
                                 : args_.button == "middle" ? 4
                                                            : 1)
                              : 0);
  }
  probe_->Send("Input.dispatchMouseEvent", std::move(params),
               base::BindOnce(&TabOp::Pressed, weak_factory_.GetWeakPtr(),
                              type));
}

void TabOp::Pressed(std::string type, CdpResult result) {
  if (!result.has_value()) {
    return Fail("the click didn't reach the page: " +
                ClippedUtf8(result.error(), 200));
  }
  if (type == "mouseMoved") {
    if (args_.force) {
      if (HitFrameRefused(web_contents(), *model_, -1)) {
        return Fail("a frame in this tab can't be used");
      }
      return Press("mousePressed");
    }
    const bool main_frame_hit =
        model_ && !model_->frames.empty() && !first_hit_frame_.empty() &&
        first_hit_frame_ == model_->frames[0].token;
    const bool exact_target_hit =
        target_ >= 0 && recheck_dom_ > 0 && first_hit_dom_ == recheck_dom_;
    if (!any_document_changed_ && !structure_changed_ && main_frame_hit &&
        exact_target_hit) {
      return WaitQuickFrame();
    }
    ++CliCounts().quick_recheck_fallbacks;
    rechecking_ = true;
    return TakeTree();
  }
  if (type == "mousePressed") {
    return Press("mouseReleased");
  }
  if (presses_ < args_.click_count) {
    const bool frame_gone =
        !first_hit_frame_.empty() &&
        !FrameWithToken(web_contents(), first_hit_frame_);
    if (frame_gone || CliAnyFrameRefused(web_contents())) {
      return StopRepeat();
    }
    hits_.ForgetScroll();
    return HitAt(point_, -1, base::BindOnce(&TabOp::RepeatChecked,
                                            weak_factory_.GetWeakPtr()));
  }
  result_.Set("clicked", true);
  Finish(std::move(result_));
}

void TabOp::WaitQuickFrame() {
  content::WebContents* contents = web_contents();
  if (!contents || contents->IsBeingDestroyed()) {
    return Fail("the tab closed");
  }
  const uint64_t gen = ++quick_frame_gen_;
  waiting_quick_frame_ = true;
  quick_timer_.Start(FROM_HERE, kQuickFrameCap,
                     base::BindOnce(&TabOp::QuickFrameTimedOut,
                                    weak_factory_.GetWeakPtr(), gen));
  contents->GetPrimaryMainFrame()->InsertVisualStateCallback(base::BindOnce(
      &TabOp::QuickFrameReady, weak_factory_.GetWeakPtr(), gen));
}

void TabOp::QuickFrameReady(uint64_t gen, bool committed) {
  if (!waiting_quick_frame_ || finished_ || gen != quick_frame_gen_ ||
      !committed) {
    return;
  }
  waiting_quick_frame_ = false;
  quick_timer_.Stop();
  RunQuickRecheck();
}

void TabOp::QuickFrameTimedOut(uint64_t gen) {
  if (!waiting_quick_frame_ || finished_ || gen != quick_frame_gen_) {
    return;
  }
  waiting_quick_frame_ = false;
  ++CliCounts().quick_recheck_fallbacks;
  rechecking_ = true;
  TakeTree();
}

void TabOp::RunQuickRecheck() {
  if (any_document_changed_ || structure_changed_ || !model_ || target_ < 0) {
    ++CliCounts().quick_recheck_fallbacks;
    rechecking_ = true;
    return TakeTree();
  }
  hits_.ForgetScroll();
  quick_hit_.reset();
  quick_ax_live_.reset();
  probe_->Send("Accessibility.getPartialAXTree",
               base::DictValue()
                   .Set("backendNodeId", first_hit_dom_)
                   .Set("fetchRelatives", false),
               base::BindOnce(&TabOp::QuickAxRead, weak_factory_.GetWeakPtr()));
  HitAt(point_, target_,
        base::BindOnce(&TabOp::QuickHit, weak_factory_.GetWeakPtr()));
}

void TabOp::QuickHit(int hit) {
  quick_hit_ = hit;
  if (quick_ax_live_.has_value()) {
    QuickRechecked();
  }
}

void TabOp::QuickAxRead(CdpResult result) {
  quick_ax_live_ =
      LiveAxNodeMatches(result, first_hit_dom_, model_->items[target_]);
  if (quick_hit_.has_value()) {
    QuickRechecked();
  }
}

void TabOp::QuickRechecked() {
  const int hit = *quick_hit_;
  const bool same_hit =
      *quick_ax_live_ && !any_document_changed_ && !structure_changed_ &&
      hit >= 0 && static_cast<size_t>(hit) < model_->items.size() &&
      model_->frames[model_->items[hit].frame].token == first_hit_frame_ &&
      model_->items[hit].dom == first_hit_dom_ &&
      FrameWithToken(web_contents(), first_hit_frame_) != nullptr;
  if (same_hit && BlockerOf(*model_, hit, target_) < 0 &&
      !HitFrameRefused(web_contents(), *model_, hit)) {
    ++CliCounts().quick_rechecks;
    return Press("mousePressed");
  }
  ++CliCounts().quick_recheck_fallbacks;
  rechecking_ = true;
  TakeTree();
}

void TabOp::RepeatChecked(int hit) {
  const bool other_frame =
      hit < 0 ||
      model_->frames[model_->items[hit].frame].token != first_hit_frame_;
  const bool frame_gone = !first_hit_frame_.empty() &&
                          !FrameWithToken(web_contents(), first_hit_frame_);
  if (HitFrameRefused(web_contents(), *model_, hit) ||
      (!args_.force && other_frame) || frame_gone) {
    return StopRepeat();
  }
  Press("mousePressed");
}

void TabOp::StopRepeat() {
  ++CliCounts().clicks_blocked;
  Fail(base::StringPrintf(
      "stopped after %d of %d clicks: the clicked frame went away or can't "
      "be used",
      presses_, args_.click_count));
}

}
