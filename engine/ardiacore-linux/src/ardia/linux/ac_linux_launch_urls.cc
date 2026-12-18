#include "ardia/linux/ac_linux_launch_urls.h"

#include <utility>

#include "ardia/core/ac_launch_switches.h"
#include "ardia/linux/ac_linux_launch_config.h"
#include "ardia/linux/ac_linux_open_urls.h"
#include "base/command_line.h"
#include "base/files/file_path.h"
#include "base/logging.h"
#include "base/nix/xdg_util.h"
#include "base/no_destructor.h"
#include "url/gurl.h"

namespace ardia {

namespace {

linux_open_urls::Inbox& Pending() {
  static base::NoDestructor<linux_open_urls::Inbox> inbox;
  return *inbox;
}

LinuxOpenUrlsSink& Sink() {
  static base::NoDestructor<LinuxOpenUrlsSink> sink;
  return *sink;
}

bool& WindowRequested() {
  static bool requested = false;
  return requested;
}

}

LinuxOpenUrlsSink::LinuxOpenUrlsSink() = default;
LinuxOpenUrlsSink::LinuxOpenUrlsSink(LinuxOpenUrlsSink&&) = default;
LinuxOpenUrlsSink& LinuxOpenUrlsSink::operator=(LinuxOpenUrlsSink&&) = default;
LinuxOpenUrlsSink::~LinuxOpenUrlsSink() = default;

void SetLinuxOpenUrlsSink(LinuxOpenUrlsSink sink) {
  Sink() = std::move(sink);
}

bool TakeLinuxLaunchUrls(const base::CommandLine& command_line, const std::vector<GURL>& urls, bool process_startup) {
  linux_open_urls::Launch launch;
  launch.background = ardiacore::BackgroundInstance();
  launch.process_startup = process_startup;
  launch.has_window = !process_startup && Sink().has_window && Sink().has_window.Run();
  const bool app_library = ardiacore::LinuxAppLibraryMode();
  if (app_library && process_startup) return false;
  for (const auto& [name, value] : command_line.GetSwitches()) {
    if (app_library && name == "no-startup-window") continue;
    launch.switches.push_back(name);
  }
  for (const GURL& url : urls) {
    if (!url.is_valid()) return false;
    launch.urls.push_back(url.spec());
  }
  if (app_library && linux_open_urls::ShellOpensWindowFor(launch)) {
    WindowRequested() = true;
    if (Sink().arrived) Sink().arrived.Run();
    return true;
  }
  if (!linux_open_urls::ShellTakesLaunch(launch)) return false;
  auto activation = linux_open_urls::LinkActivation(
      command_line.GetSwitchValueNative(base::nix::kXdgActivationTokenSwitch),
      command_line.GetSwitchValueNative(base::nix::kDesktopStartupIdSwitch),
      command_line.HasSwitch(ardiacore::kBackgroundSwitch) || command_line.HasSwitch("background") ||
          command_line.HasSwitch("open-in-background"));
  if (Pending().Add(launch.urls, std::move(activation)) != launch.urls.size()) {
    LOG(WARNING) << "Ardia dropped links from another app: too many are waiting for a window";
  }
  if (Sink().arrived) Sink().arrived.Run();
  return true;
}

base::CommandLine LinuxLaunchWithoutUrls(const base::CommandLine& command_line) {
  base::CommandLine launch(command_line.GetProgram());
  for (const auto& [name, value] : command_line.GetSwitches()) launch.AppendSwitchNative(name, value);
  return launch;
}

bool LinuxOpenUrlsPending() {
  return !Pending().empty() || WindowRequested();
}

std::vector<linux_open_urls::LinkBatch> TakeLinuxOpenUrls() {
  return Pending().Take();
}

bool TakeLinuxWindowRequest() {
  return std::exchange(WindowRequested(), false);
}

}
