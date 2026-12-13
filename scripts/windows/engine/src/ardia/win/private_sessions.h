#ifndef ARDIA_WIN_PRIVATE_SESSIONS_H_
#define ARDIA_WIN_PRIVATE_SESSIONS_H_

#include "ardia/desktop/ac_desktop_profile_ops.h"

namespace ardia_win {

class PrivateSessions {
 public:
  static ardia::desktop::DesktopPrivateSessions* Get();
  static bool IsPrivateName(std::string_view name);
};

}

#endif
