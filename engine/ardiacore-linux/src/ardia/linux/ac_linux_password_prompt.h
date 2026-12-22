#ifndef ARDIA_LINUX_AC_LINUX_PASSWORD_PROMPT_H_
#define ARDIA_LINUX_AC_LINUX_PASSWORD_PROMPT_H_

#include <cstdint>

namespace ardia::linux_password {

void InstallReauthFallback();
void HostWindowGone(uint64_t window);

}

#endif
