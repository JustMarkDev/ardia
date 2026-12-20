#include "ardia/desktop/ac_desktop_sleep_core.h"

#include <algorithm>
#include <optional>
#include <vector>

#include "base/memory/weak_ptr.h"
#include "base/time/time.h"
#include "chrome/browser/performance_manager/policies/cannot_discard_reason.h"
#include "chrome/browser/performance_manager/policies/discard_eligibility_policy.h"
#include "chrome/browser/performance_manager/policies/page_discarding_helper.h"
#include "components/performance_manager/public/graph/graph.h"
#include "components/performance_manager/public/graph/page_node.h"
#include "components/performance_manager/public/performance_manager.h"
#include "content/public/browser/web_contents.h"

namespace ardia::desktop {

namespace policies = performance_manager::policies;

namespace {

struct SleepTarget {
  base::WeakPtr<performance_manager::PageNode> page;
  policies::DiscardEligibilityPolicy* eligibility = nullptr;
  policies::PageDiscardingHelper* discarding = nullptr;
};

std::optional<SleepTarget> TargetFor(content::WebContents* contents) {
  if (!performance_manager::PerformanceManager::IsAvailable()) {
    return std::nullopt;
  }
  auto page = performance_manager::PerformanceManager::
      GetPrimaryPageNodeForWebContents(contents);
  if (!page) {
    return std::nullopt;
  }
  performance_manager::Graph* graph = page->GetGraph();
  auto* eligibility = policies::DiscardEligibilityPolicy::GetFromGraph(graph);
  auto* discarding = policies::PageDiscardingHelper::GetFromGraph(graph);
  if (!eligibility || !discarding) {
    return std::nullopt;
  }
  return SleepTarget{page, eligibility, discarding};
}

bool IsSoftKeep(policies::CannotDiscardReason reason) {
  return reason == policies::CannotDiscardReason::kNotificationsEnabled ||
         reason == policies::CannotDiscardReason::kPinnedTab ||
         reason == policies::CannotDiscardReason::kBackgroundActivity;
}

std::vector<int> WithLiveWebRTC(const std::vector<int>& kept_awake,
                                const performance_manager::PageNode* page) {
  std::vector<int> codes = kept_awake;
  if (page->UsesWebRTC() &&
      std::ranges::find(codes, kDesktopKeptByLiveWebRTC) == codes.end()) {
    codes.push_back(kDesktopKeptByLiveWebRTC);
  }
  return codes;
}

base::ListValue CodesList(const std::vector<int>& codes) {
  base::ListValue result;
  for (int code : codes) {
    result.Append(base::Value(code));
  }
  return result;
}

base::ListValue SleepDesktopTab(content::WebContents* contents,
                                double seconds,
                                const std::vector<int>& kept_awake,
                                bool pass_soft_keeps,
                                bool short_circuit_kept_awake) {
  if (!contents || contents->WasDiscarded()) {
    return CodesList({kDesktopSleepUnavailable});
  }
  auto target = TargetFor(contents);
  if (!target) {
    return CodesList({kDesktopSleepUnavailable});
  }
  if (short_circuit_kept_awake && !kept_awake.empty()) {
    return CodesList(kept_awake);
  }
  const std::vector<int> platform_codes =
      WithLiveWebRTC(kept_awake, target->page.get());
  const auto reason =
      policies::DiscardEligibilityPolicy::DiscardReason::PROACTIVE;
  std::vector<policies::CannotDiscardReason> blocked;
  const bool eligible =
      target->eligibility->CanDiscardWithCustomRecentVisibilityWindow(
          target->page.get(), reason, base::Seconds(seconds), &blocked) ==
      policies::CanDiscardResult::kEligible;
  std::vector<int> browser_codes;
  for (policies::CannotDiscardReason keep : blocked) {
    browser_codes.push_back(static_cast<int>(keep));
  }
  std::vector<int> codes = KeptAwakeCodes(platform_codes, browser_codes);
  bool only_soft = platform_codes.empty() && !blocked.empty();
  for (policies::CannotDiscardReason keep : blocked) {
    only_soft = only_soft && IsSoftKeep(keep);
  }
  if (eligible && codes.empty()) {
    if (!target->discarding->ImmediatelyDiscardMultiplePages(
            {target->page.get()}, reason)) {
      return CodesList({kDesktopSleepUnavailable});
    }
    return base::ListValue();
  }
  if (codes.empty()) {
    return CodesList({kDesktopSleepUnavailable});
  }
  if (!pass_soft_keeps || !only_soft) {
    return CodesList(codes);
  }
  if (!target->discarding->ImmediatelyDiscardMultiplePages(
          {target->page.get()},
          policies::DiscardEligibilityPolicy::DiscardReason::EXTERNAL)) {
    return CodesList(codes);
  }
  return CodesList({kDesktopSleptPastSoftKeeps});
}

}

std::vector<int> KeptAwakeCodes(const std::vector<int>& platform_codes,
                                const std::vector<int>& browser_codes) {
  std::vector<int> result = platform_codes;
  result.insert(result.end(), browser_codes.begin(), browser_codes.end());
  return result;
}

base::ListValue SleepDesktopTabIfHidden(content::WebContents* contents,
                                        double seconds,
                                        const std::vector<int>& kept_awake,
                                        bool short_circuit_kept_awake) {
  return SleepDesktopTab(contents, seconds, kept_awake, false,
                         short_circuit_kept_awake);
}

base::ListValue SleepDesktopTabIfUnused(content::WebContents* contents,
                                        double seconds,
                                        const std::vector<int>& kept_awake) {
  return SleepDesktopTab(contents, seconds, kept_awake, true, false);
}

}
