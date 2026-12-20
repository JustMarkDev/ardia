// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_CLI_TAB_OPS_INTERNAL_H_
#define CHROME_BROWSER_ARDIA_AC_CLI_TAB_OPS_INTERNAL_H_

#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "base/functional/callback_helpers.h"
#include "base/memory/weak_ptr.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/types/expected.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_hit_tester.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_page_reader.h"
#include "chrome/browser/ardia/ac_cli_tab_probe_cache.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "content/public/browser/web_contents_observer.h"
#include "ui/gfx/geometry/point_f.h"
#include "ui/gfx/geometry/rect_f.h"

namespace ardia {

class TabOp : public content::WebContentsObserver {
 public:
  static constexpr base::TimeDelta kOpDeadline = base::Seconds(15);
  static constexpr size_t kMaxOcclusionChecks = 40;
  static constexpr int kMaxScrollTries = 4;
  static constexpr int kMaxEmptyTrees = 5;
  static constexpr int kMaxStaleRetakes = 3;
  static constexpr base::TimeDelta kFrameWait = base::Milliseconds(1000);
  static constexpr base::TimeDelta kScrollFrameCap = base::Milliseconds(120);
  static constexpr base::TimeDelta kQuickFrameCap = base::Milliseconds(50);

  using Outcome = base::expected<base::DictValue, std::string>;
  using HitDone = FrameHitTester::HitDone;

  static void Start(content::WebContents* contents, TabOpArgs args, Reply out);
  static base::ScopedClosureRunner StartCallback(content::WebContents* contents,
                                                 TabOpArgs args,
                                                 TabOpDone done);

  void WebContentsDestroyed() override;
  void PrimaryMainFrameRenderProcessGone(
      base::TerminationStatus status) override;
  void DidFinishNavigation(content::NavigationHandle* navigation) override;
  ~TabOp() override;

 private:
  TabOp(content::WebContents* contents, TabOpArgs args, TabOpDone done);

  void Begin();
  void TakeTree();
  void GotModel(base::expected<PageModel, std::string> model);
  void AttachProbe();
  void ProbeEvent(const std::string& method,
                  base::DictValue params,
                  const std::string& session_id,
                  size_t bytes,
                  bool cut);
  void PolicyChanged();
  void AutoAttached(CdpResult result);
  void Proceed();
  int ScopeRoot() const;
  void StartOcclusion();
  void OcclusionHit(int item, int hit);
  void HitAt(gfx::PointF point, int target, HitDone done);

  void LocateTarget();
  void Scrolled(CdpResult result);
  void RetakeAfterDelay();
  void RetakeAfterFrame(int frame_idx);
  void ScrollFrameReady(uint64_t gen, bool committed);
  void ScrollFrameTimedOut(uint64_t gen);
  void TargetHit(int hit);
  void WaitForFrame();
  void FrameReady(bool committed);
  void Recheck();
  void Rechecked(int hit);
  void Press(const std::string& type);
  void Pressed(std::string type, CdpResult result);
  void WaitQuickFrame();
  void QuickFrameReady(uint64_t gen, bool committed);
  void QuickFrameTimedOut(uint64_t gen);
  void RunQuickRecheck();
  void QuickHit(int hit);
  void QuickAxRead(CdpResult result);
  void QuickRechecked();
  void RepeatChecked(int hit);
  void StopRepeat();

  bool ModelFrameRefused();
  bool RetakeIfStale();
  void FinishSnapshot();
  void Fail(const std::string& why);
  void Finish(Outcome outcome);

  TabOpArgs args_;
  TabOpDone done_;
  int op_id_ = 0;
  bool finished_ = false;
  double scale_ = 1.0;
  std::optional<PageModel> model_;
  std::unique_ptr<CdpSession> probe_;
  TabProbeTargets targets_;
  FrameHitTester hits_;
  std::vector<int> checks_;
  size_t remaining_occlusion_ = 0;
  std::map<int, int> occluded_by_;
  bool occlusion_unavailable_ = false;
  int target_ = -1;
  bool rebound_ = false;
  bool scrolled_ = false;
  int scroll_tries_ = 0;
  std::optional<gfx::RectF> last_box_;
  gfx::PointF point_;
  base::DictValue result_;
  base::OneShotTimer deadline_;
  base::OneShotTimer frame_timer_;
  base::OneShotTimer scroll_timer_;
  base::OneShotTimer quick_timer_;
  base::ScopedClosureRunner drawing_;
  bool waiting_frame_ = false;
  bool waiting_scroll_frame_ = false;
  bool waiting_quick_frame_ = false;
  uint64_t scroll_frame_gen_ = 0;
  uint64_t quick_frame_gen_ = 0;
  bool auto_attach_ok_ = false;
  bool any_document_changed_ = false;
  bool model_document_changed_ = false;
  int stale_retakes_ = 0;
  bool structure_changed_ = false;
  bool pressing_ = false;
  int presses_ = 0;
  int empty_trees_ = 0;
  bool rechecking_ = false;
  std::string recheck_frame_;
  int recheck_dom_ = 0;
  std::string first_hit_frame_;
  int first_hit_dom_ = 0;
  std::optional<int> quick_hit_;
  std::optional<bool> quick_ax_live_;
  std::unique_ptr<PageReader> reader_;
  std::unique_ptr<CliPolicyWatch> policy_;
  base::WeakPtrFactory<TabOp> weak_factory_{this};
};

}

#endif
