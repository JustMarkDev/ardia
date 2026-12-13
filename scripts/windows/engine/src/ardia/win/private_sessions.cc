#include "ardia/win/private_sessions.h"

#include <utility>

#include "ardia/win/host.h"
#include "base/functional/bind.h"
#include "chrome/browser/profiles/profile.h"

namespace ardia_win {

ardia::desktop::DesktopPrivateSessions* PrivateSessions::Get() {
  static ardia::desktop::DesktopPrivateSessions* sessions = [] {
    auto* instance = ardia::desktop::DesktopPrivateSessions::Get();
    ardia::desktop::DesktopPrivateSessionHooks hooks;
    hooks.forget_profile = base::BindRepeating([](Profile* profile) {
      Host::Get()->ForgetProfile(profile);
    });
    hooks.close_browsers = base::BindRepeating([](Profile* profile) {
      Host::Get()->CloseBrowsersOf(profile);
    });
    instance->SetHooks(std::move(hooks));
    return instance;
  }();
  return sessions;
}

bool PrivateSessions::IsPrivateName(std::string_view name) {
  return ardia::desktop::DesktopPrivateSessions::IsPrivateName(name);
}

}
