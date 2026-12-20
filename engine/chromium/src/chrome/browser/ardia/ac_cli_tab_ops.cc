// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_tab_ops_internal.h"

#include <memory>
#include <optional>
#include <string>
#include <utility>

#include "base/functional/bind.h"
#include "base/location.h"
#include "base/task/sequenced_task_runner.h"
#include "content/public/browser/host_zoom_map.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/web_contents.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "ui/gfx/geometry/size.h"

namespace ardia {

void TabOp::Start(content::WebContents* contents, TabOpArgs args, Reply out) {
  std::ignore = StartCallback(
      contents, std::move(args),
      base::BindOnce(
          [](Reply out, Outcome outcome) {
            if (outcome.has_value()) {
              out.Send(std::move(outcome.value()));
            } else {
              out.Error(outcome.error());
            }
          },
          std::move(out)))
                    .Release();
}

base::ScopedClosureRunner TabOp::StartCallback(content::WebContents* contents,
                                               TabOpArgs args,
                                               TabOpDone done) {
  TabOp* op = new TabOp(contents, std::move(args), std::move(done));
  base::WeakPtr<TabOp> weak = op->weak_factory_.GetWeakPtr();
  op->Begin();
  return base::ScopedClosureRunner(base::BindOnce(
      [](base::WeakPtr<TabOp> op) {
        if (op) {
          op->Fail("cancelled");
        }
      },
      weak));
}

void TabOp::WebContentsDestroyed() {
  Fail("the tab closed");
}

void TabOp::PrimaryMainFrameRenderProcessGone(base::TerminationStatus status) {
  Fail("the page's process went away");
}

void TabOp::DidFinishNavigation(content::NavigationHandle* navigation) {
  if (navigation->HasCommitted() && !navigation->IsSameDocument()) {
    any_document_changed_ = true;
    content::RenderFrameHost* frame = navigation->GetRenderFrameHost();
    if (model_ && frame &&
        model_->FrameWithToken(frame->GetDevToolsFrameToken().ToString()) >=
            0) {
      model_document_changed_ = true;
    }
    if (!pressing_ && navigation->IsInPrimaryMainFrame()) {
      Fail("the page navigated before Ardia finished reading it");
    }
  }
}

TabOp::~TabOp() {
  if (op_id_) {
    FinishCliOp(op_id_);
  }
}

TabOp::TabOp(content::WebContents* contents, TabOpArgs args, TabOpDone done)
    : content::WebContentsObserver(contents),
      args_(std::move(args)),
      done_(std::move(done)) {}

void TabOp::Begin() {
  content::WebContents* contents = web_contents();
  if (std::optional<std::string> refused = CliTabRefusal(contents)) {
    return Fail(*refused);
  }
  switch (args_.kind) {
    case TabOpKind::kSnapshot:
      ++CliCounts().snapshots;
      break;
    case TabOpKind::kPageDelta:
      ++CliCounts().page_deltas;
      break;
    case TabOpKind::kHitTest:
      ++CliCounts().hit_tests;
      break;
    case TabOpKind::kClick:
      ++CliCounts().clicks;
      break;
  }
  if (!args_.owner.empty()) {
    op_id_ = RegisterCliOp(
        args_.owner,
        base::BindOnce(&TabOp::Fail, weak_factory_.GetWeakPtr(),
                       std::string("cancelled")));
  }
  policy_ = std::make_unique<CliPolicyWatch>(
      contents,
      base::BindRepeating(&TabOp::PolicyChanged, weak_factory_.GetWeakPtr()));
  if (args_.kind == TabOpKind::kClick) {
    drawing_ = contents->IncrementCapturerCount(gfx::Size(), true, false,
                                                false);
  }
  deadline_.Start(FROM_HERE, kOpDeadline,
                  base::BindOnce(&TabOp::Fail, base::Unretained(this),
                                 std::string("the page didn't answer in "
                                             "time")));
  TakeTree();
}

void TabOp::TakeTree() {
  content::WebContents* contents = web_contents();
  if (!contents || contents->IsBeingDestroyed()) {
    return Fail("the tab closed");
  }
  if (std::optional<std::string> refused =
          CliReadRefusal(contents, args_.allow_file_pages)) {
    return Fail(*refused);
  }
  any_document_changed_ = false;
  model_document_changed_ = false;
  structure_changed_ = false;
  content::RenderWidgetHostView* view = contents->GetRenderWidgetHostView();
  const double dsf = view ? view->GetDeviceScaleFactor() : 1.0;
  const double zoom = blink::ZoomLevelToZoomFactor(
      content::HostZoomMap::GetZoomLevel(contents));
  scale_ = dsf * zoom;
  if (!probe_) {
    LeasedProbe leased = args_.allow_file_pages ? TakePooledTabProbe(contents)
                                                : LeasedProbe();
    if (leased.probe) {
      ++CliCounts().probes_reused;
      auto_attach_ok_ = true;
      probe_ = std::move(leased.probe);
      targets_ = std::move(leased.targets);
      probe_->SetEventSink(
          base::BindRepeating(&TabOp::ProbeEvent, weak_factory_.GetWeakPtr()));
    } else {
      ++CliCounts().probes_missed;
      return AttachProbe();
    }
  }
  reader_ = std::make_unique<PageReader>(contents, probe_.get(),
                                         &targets_.children, scale_);
  reader_->Read(base::BindOnce(&TabOp::GotModel, weak_factory_.GetWeakPtr()));
}

void TabOp::GotModel(base::expected<PageModel, std::string> model) {
  if (!model.has_value()) {
    if (empty_trees_ < kMaxEmptyTrees && !reader_->failed_permanently()) {
      ++empty_trees_;
      return RetakeAfterDelay();
    }
    return Fail(model.error());
  }
  if (std::optional<std::string> refused =
          CliReadRefusal(web_contents(), args_.allow_file_pages)) {
    return Fail(*refused);
  }
  model_ = std::move(model.value());
  hits_.Use(probe_.get(), &*model_);
  hits_.ForgetScroll();
  model_document_changed_ = model_->documents_changed;
  if (RetakeIfStale()) {
    return;
  }
  if (rechecking_) {
    return Recheck();
  }
  Proceed();
}

void TabOp::AttachProbe() {
  std::string error;
  probe_ = CdpSession::Attach(
      web_contents(), CdpAccess{.allow_file_pages = args_.allow_file_pages},
      &error);
  if (!probe_) {
    return Fail(error);
  }
  probe_->SetEventSink(
      base::BindRepeating(&TabOp::ProbeEvent, weak_factory_.GetWeakPtr()));
  probe_->Send("Target.setAutoAttach", TabProbeAutoAttachParams(),
               base::BindOnce(&TabOp::AutoAttached,
                              weak_factory_.GetWeakPtr()));
}

void TabOp::ProbeEvent(const std::string& method,
                       base::DictValue params,
                       const std::string& session_id,
                       size_t bytes,
                       bool cut) {
  if (cut && method.starts_with("Target.")) {
    structure_changed_ = true;
  }
  if (HandleTabTargetEvent(probe_.get(), targets_, session_id, method,
                           params, cut)) {
    structure_changed_ = true;
    if (reader_ && method == "Target.attachedToTarget") {
      reader_->NotifySessionAttached();
    }
  }
}

void TabOp::PolicyChanged() {
  if (std::optional<std::string> refused =
          CliReadRefusal(web_contents(), args_.allow_file_pages)) {
    return Fail(*refused);
  }
  if (ModelFrameRefused()) {
    Fail("a frame in this tab can't be used");
  }
}

void TabOp::AutoAttached(CdpResult result) {
  auto_attach_ok_ = result.has_value();
  TakeTree();
}

void TabOp::Proceed() {
  switch (args_.kind) {
    case TabOpKind::kSnapshot:
    case TabOpKind::kPageDelta:
      return StartOcclusion();
    case TabOpKind::kHitTest:
    case TabOpKind::kClick:
      return LocateTarget();
  }
}

int TabOp::ScopeRoot() const {
  return model_->modal >= 0 && !args_.whole_page ? model_->modal : 0;
}

void TabOp::StartOcclusion() {
  if (!args_.occlusion || !probe_) {
    return FinishSnapshot();
  }
  checks_ = OcclusionCandidates(*model_, ScopeRoot(), kMaxOcclusionChecks);
  if (checks_.empty()) {
    return FinishSnapshot();
  }
  remaining_occlusion_ = checks_.size();
  for (int item : checks_) {
    if (finished_) {
      return;
    }
    HitAt(model_->ClickPoint(item), item,
          base::BindOnce(&TabOp::OcclusionHit, weak_factory_.GetWeakPtr(),
                         item));
  }
}

void TabOp::OcclusionHit(int item, int hit) {
  if (finished_) {
    return;
  }
  occlusion_unavailable_ = occlusion_unavailable_ || hit == kHitUnavailable;
  const int blocker = BlockerOf(*model_, hit, item);
  if (blocker >= 0) {
    occluded_by_[item] = blocker;
    ++CliCounts().occluded_refs;
  }
  if (--remaining_occlusion_ == 0) {
    FinishSnapshot();
  }
}

void TabOp::HitAt(gfx::PointF point, int target, HitDone done) {
  hits_.Use(probe_.get(), &*model_);
  hits_.HitAt(point, target, std::move(done));
}

bool TabOp::RetakeIfStale() {
  bool stale = model_document_changed_;
  for (size_t f = 0; !stale && model_ && f < model_->frames.size(); ++f) {
    stale = !FrameWithToken(web_contents(), model_->frames[f].token);
  }
  if (!stale) {
    return false;
  }
  if (++stale_retakes_ > kMaxStaleRetakes) {
    Fail("the page's frames kept changing while Ardia read them");
    return true;
  }
  checks_.clear();
  occluded_by_.clear();
  occlusion_unavailable_ = false;
  remaining_occlusion_ = 0;
  RetakeAfterDelay();
  return true;
}

bool TabOp::ModelFrameRefused() {
  return model_ && ModelFramesRefused(web_contents(), *model_);
}

void TabOp::FinishSnapshot() {
  if (RetakeIfStale()) {
    return;
  }
  if (ModelFrameRefused()) {
    return Fail("a frame in this tab can't be read");
  }
  RefStore::CreateForWebContents(web_contents());
  RefStore* refs = RefStore::FromWebContents(web_contents());
  std::optional<gfx::RectF> ref_rect;
  bool ref_offscreen = false;
  if (args_.geometry_only && !args_.ref.empty()) {
    RefStore::Resolved resolved = refs->Resolve(args_.ref, *model_);
    if (resolved.item < 0 ||
        static_cast<size_t>(resolved.item) >= model_->items.size()) {
      return Fail(resolved.error.empty() ? "stale ref" : resolved.error);
    }
    const AxItem& item = model_->items[resolved.item];
    const gfx::RectF& rect = item.visible.IsEmpty() ? item.box : item.visible;
    ref_offscreen = item.offscreen || rect.IsEmpty();
    ref_rect = rect;
  }
  SnapshotRender render;
  render.scope = ScopeRoot();
  render.max_refs = args_.max_refs;
  render.max_text = args_.max_text;
  render.interactive_only = args_.interactive_only;
  render.occlusion = args_.occlusion;
  render.occlusion_unavailable = occlusion_unavailable_;
  render.checks = checks_.size();
  base::DictValue out = FinalizeTabSnapshot(
      web_contents(), *model_, refs, occluded_by_, render, args_.since_gen,
      args_.kind == TabOpKind::kPageDelta, args_.max_delta_bytes,
      args_.allow_file_pages, args_.geometry_only);
  if (ref_rect) {
    out.Set("refOffscreen", ref_offscreen);
    out.Set("refBox", base::DictValue()
                          .Set("x", ref_rect->x())
                          .Set("y", ref_rect->y())
                          .Set("width", ref_rect->width())
                          .Set("height", ref_rect->height()));
  }
  Finish(std::move(out));
}

void TabOp::Fail(const std::string& why) {
  if (args_.kind == TabOpKind::kSnapshot ||
      args_.kind == TabOpKind::kPageDelta) {
    ++CliCounts().snapshots_failed;
  }
  Finish(base::unexpected(why));
}

void TabOp::Finish(Outcome outcome) {
  if (finished_) {
    return;
  }
  finished_ = true;
  waiting_frame_ = false;
  waiting_scroll_frame_ = false;
  waiting_quick_frame_ = false;
  deadline_.Stop();
  frame_timer_.Stop();
  scroll_timer_.Stop();
  quick_timer_.Stop();
  drawing_.RunAndReset();
  weak_factory_.InvalidateWeakPtrs();
  hits_.Use(nullptr, nullptr);
  reader_.reset();
  content::WebContents* contents = web_contents();
  if (outcome.has_value() && args_.allow_file_pages && auto_attach_ok_ &&
      probe_ && probe_->attached() &&
      !any_document_changed_ && contents && !contents->IsBeingDestroyed() &&
      !CliTabRefusal(contents) && !CliAnyFrameRefused(contents) &&
      !ModelFrameRefused()) {
    PutPooledTabProbe(contents, std::move(probe_), std::move(targets_));
  } else {
    probe_.reset();
  }
  Observe(nullptr);
  if (outcome.has_value() && !args_.allow_file_pages) {
    outcome.value().Set("allowFilePages", false);
  }
  if (done_) {
    std::move(done_).Run(std::move(outcome));
  }
  base::SequencedTaskRunner::GetCurrentDefault()->DeleteSoon(FROM_HERE, this);
}

void StartTabOp(content::WebContents* contents, TabOpArgs args, Reply out) {
  TabOp::Start(contents, std::move(args), std::move(out));
}

base::ScopedClosureRunner StartTabOpCallback(content::WebContents* contents,
                                             TabOpArgs args,
                                             TabOpDone done) {
  return TabOp::StartCallback(contents, std::move(args), std::move(done));
}

}
