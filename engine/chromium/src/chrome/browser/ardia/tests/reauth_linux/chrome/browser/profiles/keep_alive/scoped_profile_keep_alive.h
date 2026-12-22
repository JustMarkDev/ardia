#pragma once
#include <memory>
#include <vector>
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/profiles/keep_alive/profile_keep_alive_types.h"
class ScopedProfileKeepAlive {
 public:
  static std::unique_ptr<ScopedProfileKeepAlive> TryAcquire(Profile* profile, ProfileKeepAliveOrigin origin) {
    if (profile->keep_alives == 0) return nullptr;
    ++profile->keep_alives;
    if (origin == ProfileKeepAliveOrigin::kBrowserWindow && profile->waiting_for_first_window) {
      profile->waiting_for_first_window = false;
      --profile->keep_alives;
    }
    return std::unique_ptr<ScopedProfileKeepAlive>(new ScopedProfileKeepAlive(profile));
  }
  ~ScopedProfileKeepAlive() { released.push_back(profile_); }
  static void RunReleases() {
    for (Profile* profile : std::exchange(released, {})) profile->RemoveKeepAlive();
  }
  static inline std::vector<Profile*> released;

 private:
  explicit ScopedProfileKeepAlive(Profile* profile) : profile_(profile) {}
  Profile* profile_;
};
