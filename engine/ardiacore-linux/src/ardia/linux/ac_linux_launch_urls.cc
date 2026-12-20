#include "ardia/linux/ac_linux_launch_urls.h"

#include <optional>
#include <utility>
#include <vector>

#include "ardia/core/ac_launch_switches.h"
#include "ardia/linux/ac_linux_launch_config.h"
#include "ardia/linux/ac_linux_open_urls.h"
#include "base/command_line.h"
#include "base/files/file_path.h"
#include "base/logging.h"
#include "base/nix/xdg_util.h"
#include "base/no_destructor.h"
#include "content/public/browser/child_process_security_policy.h"
#include "url/gurl.h"
#include "url/url_constants.h"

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

bool IsAppUrl(const base::CommandLine& command_line) {
  const GURL url(command_line.GetSwitchValueASCII("app"));
  if (url.is_empty() || !url.is_valid()) return false;
  return url.SchemeIsHTTPOrHTTPS() || url.SchemeIs(url::kFileScheme) ||
         content::ChildProcessSecurityPolicy::GetInstance()->IsWebSafeScheme(url.GetScheme());
}

std::vector<linux_open_urls::WindowAsk>& WindowRequests() {
  static base::NoDestructor<std::vector<linux_open_urls::WindowAsk>> requests;
  return *requests;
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
  auto activation = linux_open_urls::LinkActivation(
      command_line.GetSwitchValueNative(base::nix::kXdgActivationTokenSwitch),
      command_line.GetSwitchValueNative(base::nix::kDesktopStartupIdSwitch),
      command_line.HasSwitch(ardiacore::kBackgroundSwitch) || command_line.HasSwitch("background") ||
          command_line.HasSwitch("open-in-background"));
  std::optional<linux_open_urls::WindowAsk> window;
  if (app_library) window = linux_open_urls::ShellWindowFor(launch);
  if (window) {
    window->activation = std::move(activation);
    if (WindowRequests().size() < linux_open_urls::kPendingWindows) {
      WindowRequests().push_back(std::move(*window));
    } else {
      LOG(WARNING) << "Ardia dropped a window another launch asked for: too many are waiting";
    }
    if (Sink().arrived) Sink().arrived.Run();
    return true;
  }
  if (!linux_open_urls::ShellTakesLaunch(launch)) return false;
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

base::CommandLine LinuxLaunchForChromium(const base::CommandLine& command_line) {
  base::CommandLine launch(command_line);
  launch.RemoveSwitch(linux_open_urls::kAddedNoStartupWindow);
  const bool background = ardiacore::BackgroundInstance() || launch.HasSwitch(ardiacore::kBackgroundSwitch);
  if (linux_open_urls::ChromiumOpensWebApp(background, launch.GetSwitchValueASCII("app-id"), IsAppUrl(launch))) {
    launch.RemoveSwitch("no-startup-window");
  }
  return launch;
}

bool LinuxOpenUrlsPending() {
  return !Pending().empty() || !WindowRequests().empty();
}

std::vector<linux_open_urls::LinkBatch> TakeLinuxOpenUrls() {
  return Pending().Take();
}

std::vector<linux_open_urls::WindowAsk> TakeLinuxWindowRequests() {
  return std::exchange(WindowRequests(), {});
}

}
