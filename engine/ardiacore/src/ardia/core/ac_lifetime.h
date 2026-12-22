#ifndef ARDIA_CORE_AC_LIFETIME_H_
#define ARDIA_CORE_AC_LIFETIME_H_

#include <memory>

namespace ardia {
class ProfileDeletionHost;
}

namespace ardiacore {

void InstallAppOverrides();

void StartLifetimeObservers();

void QuitEngine();
bool IsQuitting();

void HostQuitCancelled();

std::unique_ptr<ardia::ProfileDeletionHost> MacProfileDeletionHost();

}

#endif
