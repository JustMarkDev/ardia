#ifndef ARDIA_DESKTOP_AC_DESKTOP_ENGINE_OPS_H_
#define ARDIA_DESKTOP_AC_DESKTOP_ENGINE_OPS_H_

#include <optional>
#include <string>
#include <string_view>

#include "ardia/desktop/ac_desktop_profile_ops.h"
#include "base/functional/callback.h"
#include "base/values.h"

namespace ardia::desktop {

using DesktopBridgeEventEmitter = base::RepeatingCallback<void(base::DictValue)>;

struct DesktopEngineOpHooks {
  DesktopEngineOpHooks();
  DesktopEngineOpHooks(DesktopEngineOpHooks&&);
  DesktopEngineOpHooks& operator=(DesktopEngineOpHooks&&);
  ~DesktopEngineOpHooks();

  base::RepeatingCallback<void(bool)> set_pip_close_pauses_video;
};

void SetDesktopAutoPictureInPicture(bool enabled);

void InstallDesktopExtensionInstallPrompt(
    DesktopBridgeEventEmitter emit,
    ProfileDisplayNameFn display_name = {});

void UninstallDesktopExtensionInstallPrompt();

void ResolveDesktopExtensionInstall(const std::string& request_id,
                                    bool accepted);

std::optional<base::Value> DispatchDesktopEngineOp(
    std::string_view op,
    const base::DictValue& args,
    const DesktopEngineOpHooks& hooks);

}

#endif
