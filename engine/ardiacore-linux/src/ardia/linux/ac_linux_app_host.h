#ifndef ARDIA_LINUX_AC_LINUX_APP_HOST_H_
#define ARDIA_LINUX_AC_LINUX_APP_HOST_H_

#include <cstdint>
#include <memory>
#include <optional>
#include <string>

#include "base/values.h"

namespace content {
class WebContents;
}

namespace input {
struct NativeWebKeyboardEvent;
}

namespace ardia {
class ProfileDeletionHost;
}

namespace ardiacore {

struct LinuxDialogParent {
  uint64_t window = 0;
  void* toplevel = nullptr;
};

bool LinuxAppHostActive();
LinuxDialogParent LinuxAppDialogParent(uint64_t asked_from);
void PrepareLinuxAppHost();
bool StartLinuxAppHost();
void StopLinuxAppHost();
std::unique_ptr<ardia::ProfileDeletionHost> LinuxProfileDeletionHost();
bool HandleLinuxAppUnhandledKey(content::WebContents* contents,
                                const input::NativeWebKeyboardEvent& event);
bool LinuxAppHostTakesOpenUrls();
void DeliverLinuxAppOpenUrls();

}

#endif
