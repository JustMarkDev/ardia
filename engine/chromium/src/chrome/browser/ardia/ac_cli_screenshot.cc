// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_screenshot.h"

#include <algorithm>
#include <cmath>
#include <deque>
#include <memory>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_screenshot_budget.h"
#include "chrome/browser/ardia/ac_cli_screenshot_frames.h"
#include "chrome/browser/ardia/ac_cli_screenshot_som.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "components/viz/common/frame_sinks/copy_output_result.h"
#include "content/public/browser/host_zoom_map.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/visibility.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/geometry/rect_conversions.h"
#include "ui/gfx/geometry/size_conversions.h"

namespace ardia {
namespace {

constexpr base::TimeDelta kFrameWait = base::Milliseconds(1500);
constexpr base::TimeDelta kCopyDeadline = base::Seconds(4);
constexpr base::TimeDelta kCopyWatchdog = kCopyDeadline + base::Seconds(2);
constexpr base::TimeDelta kQueueDeadline = base::Seconds(10);
constexpr size_t kMaxActiveScreenshots = 4;
constexpr size_t kMaxQueuedScreenshots = 16;

class ScreenshotJob;

size_t& ActiveScreenshots() {
  static size_t active = 0;
  return active;
}

std::deque<base::WeakPtr<ScreenshotJob>>& QueuedScreenshots() {
  static base::NoDestructor<std::deque<base::WeakPtr<ScreenshotJob>>> queue;
  return *queue;
}

struct BudgetWaiter {
  base::WeakPtr<ScreenshotJob> job;
  int64_t bytes = 0;
};

std::deque<BudgetWaiter>& BudgetWaiters() {
  static base::NoDestructor<std::deque<BudgetWaiter>> waiters;
  return *waiters;
}

void PumpScreenshotQueue();
void PumpBudgetWaiters();

void ReleaseScreenshotSlot() {
  if (ActiveScreenshots() > 0) {
    --ActiveScreenshots();
  }
  PumpScreenshotQueue();
}

class ScreenshotSlot {
 public:
  explicit ScreenshotSlot(scoped_refptr<base::SequencedTaskRunner> runner)
      : runner_(std::move(runner)) {
    ++ActiveScreenshots();
  }

  ~ScreenshotSlot() {
    runner_->PostTask(FROM_HERE, base::BindOnce(&ReleaseScreenshotSlot));
  }

 private:
  scoped_refptr<base::SequencedTaskRunner> runner_;
};

base::expected<EncodedScreenshot, std::string> Encode(
    [[maybe_unused]] std::shared_ptr<ScreenshotSlot> slot,
    [[maybe_unused]] ScreenshotReservation reservation,
    SkBitmap bitmap,
    ScreenshotFormat format,
    int quality,
    size_t max_encoded,
    bool draw_marks,
    std::vector<SomMark> marks,
    std::string if_hash_matches) {
  return ProcessScreenshotBitmap(bitmap, format, quality, max_encoded,
                                 draw_marks, marks, if_hash_matches);
}

void PruneDeadQueuedScreenshots() {
  std::erase_if(QueuedScreenshots(),
                [](const base::WeakPtr<ScreenshotJob>& job) { return !job; });
}

class ScreenshotJob : public content::WebContentsObserver {
 public:
  static void Start(content::WebContents* contents,
                    ScreenshotOptions options,
                    ScreenshotDone done) {
    (new ScreenshotJob(contents, std::move(options), std::move(done)))->Begin();
  }

  void WebContentsDestroyed() override { Fail("the tab closed"); }

  ~ScreenshotJob() override {
    if (op_id_) FinishCliOp(op_id_);
    slot_.reset();
  }

  void ActivateFromQueue() {
    queue_timer_.Stop();
    if (!done_) {
      slot_.reset();
      return;
    }
    StartCapture();
  }
  void AcquireSlotForQueue(std::shared_ptr<ScreenshotSlot> slot) { slot_ = std::move(slot); }
  void GrantBudget(ScreenshotReservation granted) { granted_ = std::move(granted); }
  void BudgetGranted() {
    queue_timer_.Stop();
    if (!done_) return;
    if (!options_.ref.empty() || options_.marks) {
      geometry_ready_for_copy_ = false;
      refreshed_geometry_.reset();
      return RefreshGeometryBeforeCopy();
    }
    Copy();
  }

 private:
  ScreenshotJob(content::WebContents* contents,
                ScreenshotOptions options,
                ScreenshotDone done)
      : content::WebContentsObserver(contents),
        options_(std::move(options)),
        done_(std::move(done)),
        runner_(base::SequencedTaskRunner::GetCurrentDefault()) {}

  void Begin() {
    ++CliCounts().screenshots;
    content::WebContents* contents = web_contents();
    content::RenderWidgetHostView* view =
        contents ? contents->GetRenderWidgetHostView() : nullptr;
    if (!view) return Fail("the tab has no page view to capture");
    if (auto refused = Refusal()) return Fail(*refused);
    policy_ = std::make_unique<CliPolicyWatch>(
        contents, base::BindRepeating(&ScreenshotJob::PolicyChanged,
                                      weak_factory_.GetWeakPtr()));
    if (!options_.owner.empty()) {
      op_id_ = RegisterCliOp(
          options_.owner, base::BindOnce(&ScreenshotJob::Fail,
                                         weak_factory_.GetWeakPtr(),
                                         std::string(kScreenshotCancelled)));
    }
    const bool queued = ActiveScreenshots() >= kMaxActiveScreenshots;
    if (queued) {
      PruneDeadQueuedScreenshots();
      if (QueuedScreenshots().size() >= kMaxQueuedScreenshots) {
        return Fail(kScreenshotQueueFull);
      }
      QueuedScreenshots().push_back(weak_factory_.GetWeakPtr());
      queue_timer_.Start(
          FROM_HERE, kQueueDeadline,
          base::BindOnce(&ScreenshotJob::Fail, weak_factory_.GetWeakPtr(),
                         std::string(kScreenshotQueueTimedOut)));
    }
    if (options_.timeout && *options_.timeout > base::TimeDelta()) {
      overall_timer_.Start(
          FROM_HERE, *options_.timeout,
          base::BindOnce(&ScreenshotJob::Fail, weak_factory_.GetWeakPtr(),
                         std::string(kScreenshotTimedOut)));
    }
    if (queued) return;
    slot_ = std::make_shared<ScreenshotSlot>(runner_);
    StartCapture();
  }

  void StartCapture() {
    content::WebContents* contents = web_contents();
    content::RenderWidgetHostView* view =
        contents ? contents->GetRenderWidgetHostView() : nullptr;
    if (!view) return Fail("the tab has no page view to capture");
    if (auto refused = Refusal()) return Fail(*refused);
    ScreenshotFrameTracker& tracker = ScreenshotFrameTracker::For(contents);
    hidden_ = !TabDrawsOnScreen(contents);
    if (hidden_) ++CliCounts().screenshots_hidden;
    capture_ = contents->IncrementCapturerCount(gfx::Size(), true, false, false);
    tracker.NoteGeometry(Geometry(view));
    if (!options_.fresh_frame && options_.ref.empty() && !options_.marks) {
      if (!hidden_ && tracker.CanReuseCommittedFrame(Geometry(view))) {
        instant_attempted_ = true;
        start_generation_ = tracker.generation();
        return Copy();
      }
      ++CliCounts().screenshots_instant_fallbacks;
    }
    RequestFrame();
  }

  void RefreshGeometryBeforeCopy() {
    content::WebContents* contents = web_contents();
    if (!contents || contents->IsBeingDestroyed()) return Fail("the tab closed");
    refresh_started_gen_ = ScreenshotFrameTracker::For(contents).generation();
    geometry_cancel_ = RefreshScreenshotGeometry(
        contents, options_,
        base::BindOnce(&ScreenshotJob::GeometryReady, weak_factory_.GetWeakPtr()));
  }

  void GeometryReady(
      base::expected<RefreshedScreenshotGeometry, std::string> result) {
    std::ignore = geometry_cancel_.Release();
    if (!done_) return;
    if (!result.has_value()) return Fail(result.error());
    content::WebContents* contents = web_contents();
    if (!contents || contents->IsBeingDestroyed()) return Fail("the tab closed");
    if (ScreenshotFrameTracker::For(contents).generation() != refresh_started_gen_) {
      if (!geometry_retried_) {
        geometry_retried_ = true;
        return RefreshGeometryBeforeCopy();
      }
      return Fail("the page changed during capture");
    }
    refreshed_geometry_ = std::move(*result);
    geometry_ready_for_copy_ = true;
    Copy();
  }

  void RequestFrame() {
    content::WebContents* contents = web_contents();
    if (!contents || contents->IsBeingDestroyed()) return Fail("the tab closed");
    geometry_ready_for_copy_ = false;
    refreshed_geometry_.reset();
    const uint64_t request_id = ++frame_request_id_;
    ScreenshotFrameTracker& tracker = ScreenshotFrameTracker::For(contents);
    const uint64_t started_generation = tracker.generation();
    if (!hidden_) tracker.WatchPresentation();
    waiting_frame_ = true;
    frame_timer_.Start(FROM_HERE, kFrameWait,
                       base::BindOnce(&ScreenshotJob::FrameReady,
                                      weak_factory_.GetWeakPtr(), request_id,
                                      started_generation, false));
    contents->GetPrimaryMainFrame()->InsertVisualStateCallback(base::BindOnce(
        &ScreenshotJob::FrameReady, weak_factory_.GetWeakPtr(), request_id,
        started_generation));
  }

  void FrameReady(uint64_t request_id,
                  uint64_t started_generation,
                  bool committed) {
    if (!waiting_frame_ || request_id != frame_request_id_) return;
    waiting_frame_ = false;
    frame_timer_.Stop();
    frame_committed_ = frame_committed_ || committed;
    fresh_generation_ = committed ? started_generation : 0;
    if ((!options_.ref.empty() || options_.marks) && !geometry_ready_for_copy_) {
      return RefreshGeometryBeforeCopy();
    }
    Copy();
  }

  ScreenshotGeometry Geometry(content::RenderWidgetHostView* view) {
    return ScreenshotGeometry{
        view->GetViewBounds().size(), view->GetDeviceScaleFactor(),
        blink::ZoomLevelToZoomFactor(
            content::HostZoomMap::GetZoomLevel(web_contents()))};
  }

  std::optional<std::string> Refusal() {
    if (auto refused = CliTabRefusal(web_contents())) return refused;
    if (CliAnyFrameRefused(web_contents())) return "a frame in this tab can't be captured";
    return std::nullopt;
  }

  void Copy() {
    content::WebContents* contents = web_contents();
    content::RenderWidgetHostView* view =
        contents ? contents->GetRenderWidgetHostView() : nullptr;
    if (!view) return Fail("the tab lost its page view");
    if (auto refused = Refusal()) return Fail(*refused);
    const gfx::Size view_size = view->GetViewBounds().size();
    if (view_size.IsEmpty()) return Fail("the tab's page view has no size");
    const double zoom = blink::ZoomLevelToZoomFactor(
        content::HostZoomMap::GetZoomLevel(contents));
    ScreenshotFrameTracker& tracker = ScreenshotFrameTracker::For(contents);
    tracker.NoteGeometry(
        ScreenshotGeometry{view_size, view->GetDeviceScaleFactor(), zoom});
    if (instant_attempted_ && tracker.generation() != start_generation_) {
      instant_attempted_ = false;
      ++CliCounts().screenshots_instant_fallbacks;
      granted_.reset();
      return RequestFrame();
    }
    std::string source_error;
    std::optional<gfx::Rect> resolved = ResolveScreenshotSourceRect(
        contents, options_, view_size, zoom, &source_error,
        refreshed_geometry_ ? &*refreshed_geometry_ : nullptr);
    if (!resolved) return Fail(source_error);
    const gfx::Rect source = *resolved;
    const float scale = static_cast<float>(view->GetDeviceScaleFactor() *
                                           std::clamp(options_.scale, 0.1, 4.0));
    const gfx::Size natural =
        ComputeScreenshotOutputSize(source.size(), scale, 0);
    const gfx::Size output =
        ComputeScreenshotOutputSize(source.size(), scale, options_.max_edge);
    downscaled_ = options_.max_edge > 0 &&
                  (output.width() < natural.width() ||
                   output.height() < natural.height());
    ScreenshotReservation reservation =
        TakeReservation(ScreenshotReservationBytes(output));
    if (!reservation) return;
    copied_source_ = source;
    copied_geometry_ = ScreenshotGeometry{view_size,
                                          view->GetDeviceScaleFactor(), zoom};
    copied_nav_seq_ = RefStore::MainNavSeqOf(contents);
    copied_tracker_gen_ = tracker.generation();
    som_marks_.clear();
    if (options_.marks) {
      if (refreshed_geometry_) {
        if (!RefreshedGeometryMatches(contents, *refreshed_geometry_, view_size,
                                      zoom)) {
          return Fail("mark geometry is stale; take a new snapshot");
        }
        som_marks_ = ComputeSomMarks(refreshed_geometry_->som_items, source,
                                     zoom, output, kMaxSomMarks);
      } else {
        bool stale = false;
        som_marks_ = CollectTabSomMarks(contents, source, view_size, zoom,
                                        output, &stale);
        if (stale) return Fail("mark geometry is stale; take a new snapshot");
      }
    }
    const uint64_t attempt = ++copy_attempt_;
    copy_pending_ = true;
    copy_timer_.Start(
        FROM_HERE, kCopyWatchdog,
        base::BindOnce(&ScreenshotJob::Copied, weak_factory_.GetWeakPtr(),
                       attempt, ScreenshotReservation(),
                       std::optional<SkBitmap>(), std::string("timeout")));
    view->CopyFromSurface(
        source, output, kCopyDeadline,
        base::BindOnce(
            [](scoped_refptr<base::SequencedTaskRunner> runner,
               base::WeakPtr<ScreenshotJob> job, uint64_t attempt,
               ScreenshotReservation reservation,
               const content::CopyFromSurfaceResult& result) {
              std::optional<SkBitmap> bitmap;
              std::string error;
              if (result.has_value()) {
                bitmap = result->bitmap;
              } else {
                error = CopyErrorText(result.error());
              }
              runner->PostTask(
                  FROM_HERE,
                  base::BindOnce(&ScreenshotJob::Copied, job, attempt,
                                 std::move(reservation), std::move(bitmap),
                                 error));
            },
            runner_, weak_factory_.GetWeakPtr(), attempt,
            std::move(reservation)));
  }

  ScreenshotReservation TakeReservation(int64_t bytes) {
    ScreenshotReservation granted = std::move(granted_);
    if (granted && granted->bytes() >= bytes) {
      return granted;
    }
    granted.reset();
    if (BudgetWaiters().empty() && ScreenshotBytes::Fit(bytes)) {
      return ScreenshotBytes::Reserve(bytes, &PumpBudgetWaiters);
    }
    BudgetWaiters().push_back({weak_factory_.GetWeakPtr(), bytes});
    queue_timer_.Start(
        FROM_HERE, kQueueDeadline,
        base::BindOnce(&ScreenshotJob::Fail, weak_factory_.GetWeakPtr(),
                       std::string(kScreenshotQueueTimedOut)));
    return nullptr;
  }

  void PolicyChanged() {
    if (auto* tracker = ScreenshotFrameTracker::Find(web_contents())) tracker->MarkDirty();
    if (auto refused = Refusal()) Fail(*refused);
  }

  void Copied(uint64_t attempt,
              ScreenshotReservation reservation,
              std::optional<SkBitmap> bitmap,
              std::string error) {
    if (!copy_pending_ || attempt != copy_attempt_) {
      return;
    }
    copy_pending_ = false;
    copy_timer_.Stop();
    ScreenshotFrameTracker* tracker =
        ScreenshotFrameTracker::Find(web_contents());
    const bool instant_stale =
        instant_attempted_ && !frame_committed_ &&
        (!tracker || tracker->generation() != start_generation_);
    if (!bitmap || bitmap->drawsNothing() || instant_stale) {
      reservation.reset();
      if (instant_attempted_) {
        instant_attempted_ = false;
        ++CliCounts().screenshots_instant_fallbacks;
        return RequestFrame();
      }
      if (!retried_) {
        retried_ = true;
        return RequestFrame();
      }
      return Fail(std::string(kScreenshotSurfaceCopyFailed) + " (" +
                  (error.empty() ? std::string("empty") : error) + ")");
    }
    if (instant_attempted_) {
      ++CliCounts().screenshots_instant;
    } else {
      MarkFreshFrameReusable();
    }
    if (downscaled_) {
      ++CliCounts().screenshots_downscaled;
    }
    width_ = bitmap->width();
    height_ = bitmap->height();
    if ((options_.marks || !options_.ref.empty()) &&
        (RefStore::MainNavSeqOf(web_contents()) != copied_nav_seq_ ||
         (tracker && tracker->generation() != copied_tracker_gen_))) {
      reservation.reset();
      if (!geometry_retried_ &&
          RefStore::MainNavSeqOf(web_contents()) == copied_nav_seq_) {
        geometry_retried_ = true;
        geometry_ready_for_copy_ = false;
        refreshed_geometry_.reset();
        return RefreshGeometryBeforeCopy();
      }
      return Fail("the page changed during capture");
    }
    capture_.RunAndReset();
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE,
        {base::TaskPriority::USER_VISIBLE,
         base::TaskShutdownBehavior::SKIP_ON_SHUTDOWN},
        base::BindOnce(&Encode, slot_, std::move(reservation),
                       std::move(*bitmap), options_.format, options_.quality,
                       options_.max_encoded_bytes, options_.marks, som_marks_,
                       options_.if_hash_matches),
        base::BindOnce(&ScreenshotJob::Encoded, weak_factory_.GetWeakPtr()));
  }

  void MarkFreshFrameReusable() {
    content::WebContents* contents = web_contents();
    if (!fresh_generation_ || hidden_ || !contents ||
        !TabDrawsOnScreen(contents) || Refusal()) {
      return;
    }
    ScreenshotFrameTracker::For(contents).MarkCopiedFreshFrame(
        fresh_generation_, copied_geometry_);
  }

  void Encoded(base::expected<EncodedScreenshot, std::string> result) {
    if (!result.has_value()) return Fail(result.error());
    if (auto refused = Refusal()) return Fail(*refused);
    Finish(BuildScreenshotReply(*result, options_, som_marks_, width_, height_,
                                hidden_, frame_committed_));
  }

  void Fail(const std::string& why) {
    if (!done_) return;
    ++CliCounts().screenshots_failed;
    Finish(base::unexpected(why));
  }

  void Finish(base::expected<base::DictValue, std::string> outcome) {
    if (!done_) return;
    ScreenshotDone done = std::move(done_);
    waiting_frame_ = false;
    copy_pending_ = false;
    frame_timer_.Stop();
    copy_timer_.Stop();
    queue_timer_.Stop();
    overall_timer_.Stop();
    geometry_cancel_.RunAndReset();
    weak_factory_.InvalidateWeakPtrs();
    Observe(nullptr);
    capture_.RunAndReset();
    slot_.reset();
    granted_.reset();
    PumpBudgetWaiters();
    runner_->PostTask(FROM_HERE, base::BindOnce(std::move(done), std::move(outcome)));
    runner_->DeleteSoon(FROM_HERE, this);
  }

  ScreenshotOptions options_;
  ScreenshotDone done_;
  scoped_refptr<base::SequencedTaskRunner> runner_;
  base::ScopedClosureRunner capture_;
  base::OneShotTimer frame_timer_;
  base::OneShotTimer queue_timer_;
  base::OneShotTimer copy_timer_;
  base::OneShotTimer overall_timer_;
  bool waiting_frame_ = false;
  bool copy_pending_ = false;
  uint64_t copy_attempt_ = 0;
  bool frame_committed_ = false;
  bool retried_ = false;
  bool hidden_ = false;
  bool instant_attempted_ = false;
  bool downscaled_ = false;
  uint64_t start_generation_ = 0;
  uint64_t fresh_generation_ = 0;
  uint64_t frame_request_id_ = 0;
  std::shared_ptr<ScreenshotSlot> slot_;
  ScreenshotReservation granted_;
  ScreenshotGeometry copied_geometry_;
  gfx::Rect copied_source_;
  std::vector<SomMark> som_marks_;
  std::optional<RefreshedScreenshotGeometry> refreshed_geometry_;
  base::ScopedClosureRunner geometry_cancel_;
  bool geometry_ready_for_copy_ = false;
  bool geometry_retried_ = false;
  uint64_t refresh_started_gen_ = 0;
  uint64_t copied_nav_seq_ = 0;
  uint64_t copied_tracker_gen_ = 0;
  int op_id_ = 0;
  std::unique_ptr<CliPolicyWatch> policy_;
  int width_ = 0;
  int height_ = 0;
  base::WeakPtrFactory<ScreenshotJob> weak_factory_{this};
};

void PumpScreenshotQueue() {
  auto& queue = QueuedScreenshots();
  auto runner = base::SequencedTaskRunner::GetCurrentDefault();
  while (ActiveScreenshots() < kMaxActiveScreenshots && !queue.empty()) {
    base::WeakPtr<ScreenshotJob> next = std::move(queue.front());
    queue.pop_front();
    if (!next) continue;
    next->AcquireSlotForQueue(std::make_shared<ScreenshotSlot>(runner));
    runner->PostTask(FROM_HERE, base::BindOnce(&ScreenshotJob::ActivateFromQueue, next));
  }
}

void PumpBudgetWaiters() {
  auto& waiters = BudgetWaiters();
  auto runner = base::SequencedTaskRunner::GetCurrentDefault();
  while (!waiters.empty()) {
    BudgetWaiter& next = waiters.front();
    if (next.job && !ScreenshotBytes::Fit(next.bytes)) return;
    base::WeakPtr<ScreenshotJob> job = std::move(next.job);
    const int64_t bytes = next.bytes;
    waiters.pop_front();
    if (job) {
      job->GrantBudget(ScreenshotBytes::Reserve(bytes, &PumpBudgetWaiters));
      runner->PostTask(FROM_HERE, base::BindOnce(&ScreenshotJob::BudgetGranted, job));
    }
  }
}

}

int64_t ScreenshotBytesInFlightForTesting() { return ScreenshotBytes::InFlight(); }
size_t ScreenshotSlotsInUseForTesting() { return ActiveScreenshots(); }

bool ScreenshotFailureIsFinal(std::string_view error) {
  return error == kScreenshotTooBig || error == kScreenshotQueueFull ||
         error == kScreenshotQueueTimedOut || error == kScreenshotTimedOut ||
         error == kScreenshotCancelled ||
         error.starts_with(kScreenshotSurfaceCopyFailed);
}

void CaptureTabScreenshot(content::WebContents* contents,
                          ScreenshotOptions options,
                          ScreenshotDone done) {
  if (!contents || contents->IsBeingDestroyed()) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(std::move(done), base::unexpected("the tab is gone")));
    return;
  }
  ScreenshotJob::Start(contents, std::move(options), std::move(done));
}

}
