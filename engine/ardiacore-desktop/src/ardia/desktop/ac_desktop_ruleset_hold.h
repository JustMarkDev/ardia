#ifndef ARDIA_DESKTOP_AC_DESKTOP_RULESET_HOLD_H_
#define ARDIA_DESKTOP_AC_DESKTOP_RULESET_HOLD_H_

#include <string>

class Profile;

namespace content {
class NavigationThrottleRegistry;
}

namespace ardia::desktop {

using DesktopNavigationThrottleSource =
    void (*)(content::NavigationThrottleRegistry& registry);

void AddDesktopNavigationThrottleSource(DesktopNavigationThrottleSource source);
void InstallDesktopNavigationHold();
bool HoldDesktopNavigationsForRulesets(Profile* profile,
                                       const std::string& extension_id);
void ReleaseDesktopNavigationHold(Profile* profile, const std::string& reason);
void ReleaseDesktopNavigationHoldReady(Profile* profile);

}

#endif
