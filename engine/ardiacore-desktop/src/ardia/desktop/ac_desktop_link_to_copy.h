#ifndef ARDIA_DESKTOP_AC_DESKTOP_LINK_TO_COPY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_LINK_TO_COPY_H_

#include <optional>
#include <string>

#include "base/functional/callback.h"
#include "base/values.h"

namespace ardia::desktop {

using DesktopQuestion = base::RepeatingCallback<std::optional<std::string>(
    const base::DictValue&)>;

void InstallDesktopLinkToCopy(DesktopQuestion ask);

}

#endif
