#ifndef ARDIA_DESKTOP_AC_DESKTOP_WINDOW_OPS_H_
#define ARDIA_DESKTOP_AC_DESKTOP_WINDOW_OPS_H_

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>

#include "ardia/desktop/ac_desktop_profile_ops.h"
#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/values.h"

class Browser;
class Profile;

namespace content {
class WebContents;
}

namespace ardia::desktop {

class DesktopHostCore;
class DesktopTabObserver;

struct DesktopWindowOpHooks {
  DesktopWindowOpHooks();
  DesktopWindowOpHooks(DesktopWindowOpHooks&&);
  DesktopWindowOpHooks& operator=(DesktopWindowOpHooks&&);
  ~DesktopWindowOpHooks();

  raw_ptr<DesktopHostCore> core = nullptr;
  base::RepeatingCallback<bool(uint64_t)> is_window_open;
  base::RepeatingCallback<Browser*(uint64_t, Profile*)> existing_browser;
  base::RepeatingCallback<Browser*(uint64_t, Profile*)> create_browser;
  base::RepeatingCallback<void(Browser*)> close_browser;
  base::RepeatingCallback<DesktopTabObserver*(content::WebContents*,
                                              std::string)>
      attach_tab;
  base::RepeatingCallback<void(Browser*, const std::string&, const std::string&)>
      tab_attached;
  base::RepeatingCallback<void(Profile*, const std::string&)> note_profile_name;
  base::RepeatingCallback<bool(const std::string&)> tab_key_in_use;
  base::RepeatingCallback<bool()> is_shutting_down;
  ProfileDirectoryFn profile_directory;
};

Profile* FindLoadedDesktopProfile(std::string_view name,
                                  ProfileDirectoryFn directory = {});

std::optional<base::Value> DispatchDesktopWindowOp(
    std::string_view op,
    const base::DictValue& args,
    uint64_t window_handle,
    const DesktopWindowOpHooks& hooks);

}

#endif
