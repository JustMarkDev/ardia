#include "ardia/linux/ac_linux_tab_sleep.h"

#include <cmath>
#include <vector>

#include "ardia/desktop/ac_desktop_sleep_core.h"

namespace ardiacore {

namespace {

std::vector<int> LinuxKeptAwakeCodes(const LinuxTabKeptAwake& kept_awake) {
  std::vector<int> codes;
  if (kept_awake.posted_document) {
    codes.push_back(kLinuxKeptByPostedDocument);
  }
  if (kept_awake.before_unload) {
    codes.push_back(kLinuxKeptByBeforeUnload);
  }
  if (kept_awake.download) {
    codes.push_back(kLinuxKeptByDownload);
  }
  return codes;
}

}

std::optional<double> ParseLinuxSleepSeconds(const base::ListValue& args) {
  if (args.size() != 1 || !(args[0].is_int() || args[0].is_double())) {
    return std::nullopt;
  }
  const double seconds = args[0].GetDouble();
  if (!std::isfinite(seconds) || seconds < 0 ||
      seconds > kLinuxSleepLongestHiddenSeconds) {
    return std::nullopt;
  }
  return seconds;
}

base::ListValue SleepLinuxTabIfHidden(
    content::WebContents* contents,
    double seconds,
    const LinuxTabKeptAwake& kept_awake) {
  return ardia::desktop::SleepDesktopTabIfHidden(
      contents, seconds, LinuxKeptAwakeCodes(kept_awake));
}

base::ListValue SleepLinuxTabIfUnused(
    content::WebContents* contents,
    double seconds,
    const LinuxTabKeptAwake& kept_awake) {
  return ardia::desktop::SleepDesktopTabIfUnused(
      contents, seconds, LinuxKeptAwakeCodes(kept_awake));
}

}
