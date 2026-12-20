#ifndef ARDIA_LINUX_AC_LINUX_LAUNCH_URLS_H_
#define ARDIA_LINUX_AC_LINUX_LAUNCH_URLS_H_

#include <string>
#include <vector>

#include "ardia/linux/ac_linux_open_urls.h"
#include "base/command_line.h"
#include "base/functional/callback.h"

class GURL;

namespace ardia {

struct LinuxOpenUrlsSink {
  LinuxOpenUrlsSink();
  LinuxOpenUrlsSink(LinuxOpenUrlsSink&&);
  LinuxOpenUrlsSink& operator=(LinuxOpenUrlsSink&&);
  ~LinuxOpenUrlsSink();
  base::RepeatingCallback<bool()> has_window;
  base::RepeatingClosure arrived;
};

void SetLinuxOpenUrlsSink(LinuxOpenUrlsSink sink);
bool TakeLinuxLaunchUrls(const base::CommandLine& command_line, const std::vector<GURL>& urls, bool process_startup);
base::CommandLine LinuxLaunchWithoutUrls(const base::CommandLine& command_line);
base::CommandLine LinuxLaunchForChromium(const base::CommandLine& command_line);
bool LinuxOpenUrlsPending();
std::vector<linux_open_urls::LinkBatch> TakeLinuxOpenUrls();
std::vector<linux_open_urls::WindowAsk> TakeLinuxWindowRequests();

}

#endif
