// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_hit_tester.h"

#include <cmath>
#include <optional>
#include <utility>

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "chrome/browser/ardia/ac_cli_hit_probe_internal.h"

namespace ardia {
namespace {

constexpr int kMaxHitDepth = 24;
constexpr char kTargetAtPoint[] =
    "function(x,y){const r=this.getRootNode();"
    "if(!r.elementsFromPoint)return false;"
    "let n=r.elementsFromPoint(x-scrollX,y-scrollY)[0];"
    "for(let i=0;n&&i<4096;i++){if(n===this)return true;"
    "n=n.assignedSlot||n.parentNode||(n instanceof ShadowRoot?n.host:null)}"
    "return false}";

}

FrameHitTester::FrameHitTester() = default;

FrameHitTester::~FrameHitTester() = default;

void FrameHitTester::Use(CdpSession* probe, const PageModel* model) {
  const bool changed = probe_ != probe || model_ != model;
  probe_ = probe;
  model_ = model;
  if (changed) {
    ForgetScroll();
  }
}

void FrameHitTester::ForgetScroll() {
  ++generation_;
  scrolls_.clear();
  auto dropped = std::move(pending_metrics_);
  pending_metrics_.clear();
  for (auto& [session, waiters] : dropped) {
    for (PendingHit& waiter : waiters) {
      std::move(waiter.done).Run(kHitUnavailable);
    }
  }
}

void FrameHitTester::HitAt(gfx::PointF global, int target, HitDone done) {
  if (!probe_ || !model_) {
    return std::move(done).Run(kHitUnavailable);
  }
  HitIn({generation_, global, target, std::move(done)});
}

void FrameHitTester::HitIn(PendingHit hit) {
  const std::string session = model_->frames[hit.frame].session;
  auto scroll = scrolls_.find(session);
  if (scroll != scrolls_.end()) {
    return Locate(std::move(hit), scroll->second);
  }
  auto& waiters = pending_metrics_[session];
  const bool first = waiters.empty();
  waiters.push_back(std::move(hit));
  if (!first) {
    return;
  }
  probe_->Send("Page.getLayoutMetrics", base::DictValue(),
               base::BindOnce(&FrameHitTester::GotMetrics, weak_factory_.GetWeakPtr(),
                              generation_, session),
               session);
}

void FrameHitTester::GotMetrics(uint64_t generation,
                                std::string session,
                                CdpResult result) {
  if (generation != generation_) {
    return;
  }
  const base::DictValue* visual =
      result.has_value() ? result->FindDict("cssVisualViewport") : nullptr;
  const std::optional<double> page_x =
      visual ? visual->FindDouble("pageX") : std::nullopt;
  const std::optional<double> page_y =
      visual ? visual->FindDouble("pageY") : std::nullopt;
  const bool known = page_x && page_y && std::isfinite(*page_x) &&
                     std::isfinite(*page_y);
  const gfx::Vector2dF scroll =
      known ? gfx::Vector2dF(*page_x, *page_y) : gfx::Vector2dF();
  if (known) {
    scrolls_[session] = scroll;
  }
  auto it = pending_metrics_.find(session);
  if (it == pending_metrics_.end()) {
    return;
  }
  std::vector<PendingHit> waiters = std::move(it->second);
  pending_metrics_.erase(it);
  auto self = weak_factory_.GetWeakPtr();
  for (PendingHit& waiter : waiters) {
    if (!self || generation != generation_ || !known) {
      std::move(waiter.done).Run(kHitUnavailable);
      continue;
    }
    Locate(std::move(waiter), scroll);
  }
}

void FrameHitTester::Locate(PendingHit hit, gfx::Vector2dF scroll) {
  const int frame = hit.frame;
  const gfx::PointF global = hit.global;
  const AxFrame& at = model_->frames[frame];
  const float zoom = frame == 0 || !(at.zoom > 0) ? 1.0f : at.zoom;
  const gfx::Vector2dF origin = frame == 0 ? gfx::Vector2dF() : at.origin;
  const double x =
      std::round((global.x() - origin.x()) / zoom + scroll.x());
  const double y =
      std::round((global.y() - origin.y()) / zoom + scroll.y());
  if (!std::isfinite(x) || !std::isfinite(y) || std::abs(x) > 1e6 ||
      std::abs(y) > 1e6) {
    return std::move(hit.done).Run(-1);
  }
  hit.x = static_cast<int>(x);
  hit.y = static_cast<int>(y);
  auto params = cli_hit_probe_internal::LocationParams(hit.x, hit.y);
  probe_->Send("DOM.getNodeForLocation", std::move(params),
               base::BindOnce(&FrameHitTester::Located,
                              weak_factory_.GetWeakPtr(), std::move(hit)),
               at.session);
}

void FrameHitTester::Located(PendingHit hit, CdpResult result) {
  if (hit.generation != generation_ || !probe_ || !model_ ||
      !result.has_value()) {
    return std::move(hit.done).Run(kHitUnavailable);
  }
  std::optional<int> node = result->FindInt("backendNodeId");
  const std::string* token = result->FindString("frameId");
  const int in_frame = token ? model_->FrameWithToken(*token) : -1;
  const int item =
      node && in_frame >= 0 ? model_->Find(in_frame, *node) : -1;
  if (item < 0 || hit.depth >= kMaxHitDepth) {
    return std::move(hit.done).Run(item);
  }
  const int child = model_->items[item].frame_host
                        ? model_->ChildFrameOfHost(item)
                        : -1;
  if (child > 0 && model_->frames[child].reachable &&
      model_->frames[child].session != model_->frames[hit.frame].session) {
    hit.frame = child;
    ++hit.depth;
    return HitIn(std::move(hit));
  }
  const int target = hit.target;
  if (target < 0 || item == target || in_frame != hit.frame ||
      model_->items[target].frame != in_frame || model_->items[target].dom <= 0 ||
      !model_->IsAncestor(item, target)) {
    return std::move(hit.done).Run(item);
  }
  hit.ancestor = item;
  const AxFrame& frame = model_->frames[in_frame];
  probe_->Send("Page.createIsolatedWorld",
               cli_hit_probe_internal::WorldParams(frame.token),
               base::BindOnce(&FrameHitTester::WorldCreated,
                              weak_factory_.GetWeakPtr(), std::move(hit)),
               frame.session);
}

void FrameHitTester::WorldCreated(PendingHit hit, CdpResult result) {
  if (hit.generation != generation_) {
    return std::move(hit.done).Run(kHitUnavailable);
  }
  const int world = result.has_value()
                        ? result->FindInt("executionContextId").value_or(0)
                        : 0;
  if (world <= 0) {
    return std::move(hit.done).Run(hit.ancestor);
  }
  const AxItem& target = model_->items[hit.target];
  const AxFrame& frame = model_->frames[hit.frame];
  hit.session = frame.session;
  probe_->Send("DOM.resolveNode",
               cli_hit_probe_internal::ResolveBackendParams(target.dom, world),
               base::BindOnce(&FrameHitTester::TargetResolved,
                              weak_factory_.GetWeakPtr(), std::move(hit)),
               frame.session);
}

void FrameHitTester::TargetResolved(PendingHit hit, CdpResult result) {
  const std::string* object =
      result.has_value() ? cli_hit_probe_internal::ObjectId(*result) : nullptr;
  if (object) {
    hit.object = *object;
  }
  if (hit.generation != generation_) {
    ReleaseTarget(hit);
    return std::move(hit.done).Run(kHitUnavailable);
  }
  if (hit.object.empty()) {
    return std::move(hit.done).Run(hit.ancestor);
  }
  const AxFrame& frame = model_->frames[hit.frame];
  base::ListValue args;
  args.Append(base::DictValue().Set("value", hit.x));
  args.Append(base::DictValue().Set("value", hit.y));
  probe_->Send("Runtime.callFunctionOn",
               base::DictValue()
                   .Set("objectId", *object)
                   .Set("functionDeclaration", kTargetAtPoint)
                   .Set("arguments", std::move(args))
                   .Set("returnByValue", true)
                   .Set("silent", true),
               base::BindOnce(&FrameHitTester::TargetChecked,
                              weak_factory_.GetWeakPtr(), std::move(hit)),
               frame.session);
}

void FrameHitTester::ReleaseTarget(const PendingHit& hit) {
  if (probe_ && !hit.object.empty()) {
    probe_->Send("Runtime.releaseObject",
                 base::DictValue().Set("objectId", hit.object),
                 base::DoNothingAs<void(CdpResult)>(), hit.session);
  }
}

void FrameHitTester::TargetChecked(PendingHit hit, CdpResult result) {
  ReleaseTarget(hit);
  if (hit.generation != generation_) {
    return std::move(hit.done).Run(kHitUnavailable);
  }
  const base::DictValue* value =
      result.has_value() && !result->Find("exceptionDetails")
          ? result->FindDict("result")
          : nullptr;
  const bool confirmed = value && value->FindBool("value").value_or(false);
  std::move(hit.done).Run(confirmed ? hit.target : hit.ancestor);
}

}
