#ifndef ARDIA_LINUX_AC_LINUX_HOST_H_
#define ARDIA_LINUX_AC_LINUX_HOST_H_

class ChromeBrowserMainParts;

namespace ardia {

void AddLinuxParts(ChromeBrowserMainParts* parts);
void PrepareLinuxHost();
void StartLinuxHost();
void StopLinuxHost();

}

#endif
