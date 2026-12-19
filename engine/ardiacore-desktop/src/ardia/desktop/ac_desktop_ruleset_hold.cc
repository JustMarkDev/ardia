#include "ardia/desktop/ac_desktop_ruleset_hold.h"

#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_ruleset_hold_policy.h"
#include "base/functional/bind.h"
#include "base/logging.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/navigation_throttle.h"
#include "content/public/browser/navigation_throttle_registry.h"
#include "content/public/browser/web_contents.h"
#include "extensions/browser/api/declarative_net_request/rules_monitor_service.h"
#include "extensions/browser/api/declarative_net_request/ruleset_manager.h"
#include "url/gurl.h"

extern void (*g_ardia_linux_navigation_throttles)(
    content::NavigationThrottleRegistry& registry);

namespace ardia::desktop {

namespace {

namespace policy = ardia::desktop_ruleset_hold;

class HoldThrottle;

void EndHold(Profile* profile, policy::Ending ending, const std::string& why);

class HoldGuard : public ProfileObserver {
 public:
  explicit HoldGuard(Profile* profile) : profile_(profile) {
    observation_.Observe(profile);
    Arm(policy::kDeadlineMs);
  }

  void OnProfileWillBeDestroyed(Profile* profile) override {
    observation_.Reset();
    deadline_.Stop();
    EndHold(profile_, policy::Ending::kProfileGone, "");
  }

 private:
  void Arm(int64_t delay_ms) {
    deadline_.Start(FROM_HERE, base::Milliseconds(delay_ms),
                    base::BindOnce(&HoldGuard::DeadlinePassed,
                                   weak_factory_.GetWeakPtr()));
  }

  void DeadlinePassed();

  raw_ptr<Profile> profile_;
  base::OneShotTimer deadline_;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
  base::WeakPtrFactory<HoldGuard> weak_factory_{this};
};

using HoldBook = policy::Book<Profile*,
                              base::WeakPtr<HoldThrottle>,
                              std::unique_ptr<HoldGuard>>;

HoldBook& Holds() {
  static base::NoDestructor<HoldBook> holds;
  return *holds;
}

policy::ThrottleSources<DesktopNavigationThrottleSource>& Sources() {
  static base::NoDestructor<
      policy::ThrottleSources<DesktopNavigationThrottleSource>>
      sources;
  return *sources;
}

int64_t NowMs() {
  return (base::TimeTicks::Now() - base::TimeTicks()).InMilliseconds();
}

Profile* HeldProfileOf(content::BrowserContext* context) {
  if (Holds().empty() || !context) {
    return nullptr;
  }
  Profile* original =
      Profile::FromBrowserContext(context)->GetOriginalProfile();
  return Holds().Holds(original) ? original : nullptr;
}

class HoldThrottle : public content::NavigationThrottle {
 public:
  explicit HoldThrottle(content::NavigationThrottleRegistry& registry)
      : content::NavigationThrottle(registry) {}

  ThrottleCheckResult WillStartRequest() override {
    content::WebContents* contents = navigation_handle()->GetWebContents();
    Profile* held =
        contents ? HeldProfileOf(contents->GetBrowserContext()) : nullptr;
    if (!held ||
        !policy::HoldsScheme(navigation_handle()->GetURL().scheme())) {
      return PROCEED;
    }
    Holds().Defer(held, weak_factory_.GetWeakPtr(), NowMs());
    return DEFER;
  }

  const char* GetNameForLogging() override {
    return "ArdiaDesktopNavigationHoldThrottle";
  }

  void ResumeHeld() { Resume(); }

 private:
  base::WeakPtrFactory<HoldThrottle> weak_factory_{this};
};

void EndOverdueHolds() {
  for (Profile* overdue : Holds().Overdue(NowMs())) {
    EndHold(overdue, policy::Ending::kTimedOut, "timed out");
  }
}

void HoldGuard::DeadlinePassed() {
  const std::optional<int64_t> left = Holds().RemainingMs(profile_, NowMs());
  if (left && *left > 0) {
    Arm(*left);
    return;
  }
  EndOverdueHolds();
}

void EndHold(Profile* profile, policy::Ending ending, const std::string& why) {
  std::optional<HoldBook::Ended> ended = Holds().End(profile, ending, NowMs());
  if (!ended) {
    return;
  }
  switch (ending) {
    case policy::Ending::kReady:
      if (ended->waiters.empty()) {
        VLOG(1) << "Ardia: " << ended->extension_id << " ready "
                << ended->held_ms
                << " ms after the navigation hold began; no navigation waited";
      } else {
        VLOG(1) << "Ardia: held " << ended->waiters.size()
                << " navigations for " << ended->extension_id
                << ", the first " << ended->first_waited_ms
                << " ms (ready " << ended->held_ms
                << " ms after the hold began)";
      }
      break;
    case policy::Ending::kGaveUp:
    case policy::Ending::kTimedOut:
      LOG(ERROR) << "Ardia: navigation hold for " << ended->extension_id
                 << " ended before it was ready (" << why << ") after "
                 << ended->held_ms << " ms; " << ended->waiters.size()
                 << " held navigations go ahead without its blocking";
      break;
    case policy::Ending::kProfileGone:
      break;
  }
  for (base::WeakPtr<HoldThrottle>& throttle : ended->waiters) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&HoldThrottle::ResumeHeld,
                                  std::move(throttle)));
  }
}

void MaybeAddHoldThrottle(content::NavigationThrottleRegistry& registry) {
  content::WebContents* contents =
      registry.GetNavigationHandle().GetWebContents();
  if (contents && HeldProfileOf(contents->GetBrowserContext())) {
    registry.AddThrottle(std::make_unique<HoldThrottle>(registry));
  }
}

void AddDesktopNavigationThrottles(
    content::NavigationThrottleRegistry& registry) {
  Sources().RunAll(registry);
}

}

void AddDesktopNavigationThrottleSource(
    DesktopNavigationThrottleSource source) {
  Sources().Add(source);
  g_ardia_linux_navigation_throttles = &AddDesktopNavigationThrottles;
}

void InstallDesktopNavigationHold() {
  AddDesktopNavigationThrottleSource(&MaybeAddHoldThrottle);
}

bool HoldDesktopNavigationsForRulesets(Profile* profile,
                                       const std::string& extension_id) {
  if (!profile || extension_id.empty()) {
    return false;
  }
  InstallDesktopNavigationHold();
  Profile* original = profile->GetOriginalProfile();
  if (Holds().Holds(original)) {
    return true;
  }
  auto* rules =
      extensions::declarative_net_request::RulesMonitorService::Get(original);
  if (!rules ||
      rules->ruleset_manager()->GetMatcherForExtension(extension_id)) {
    return false;
  }
  const int64_t began_ms = NowMs();
  return Holds().Begin(original, extension_id, began_ms,
                       std::make_unique<HoldGuard>(original));
}

void ReleaseDesktopNavigationHold(Profile* profile, const std::string& reason) {
  if (profile) {
    EndHold(profile->GetOriginalProfile(), policy::Ending::kGaveUp, reason);
  }
}

void ReleaseDesktopNavigationHoldReady(Profile* profile) {
  if (profile) {
    EndHold(profile->GetOriginalProfile(), policy::Ending::kReady, "");
  }
}

}
