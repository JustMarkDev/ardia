#pragma once
#include <vector>
#include "chrome/browser/profiles/profile_manager_observer.h"

class ProfileManager {
 public:
  std::vector<Profile*> GetLoadedProfiles() const { return {}; }
  void AddObserver(ProfileManagerObserver*) {}
  void RemoveObserver(ProfileManagerObserver*) {}
};
