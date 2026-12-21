#pragma once
#include "chrome/browser/profiles/profile_observer.h"
#include "content/public/browser/browser_context.h"

class Profile : public content::BrowserContext {
 public:
  static Profile* FromBrowserContext(content::BrowserContext* context) {
    return static_cast<Profile*>(context);
  }
  bool HasAnyOffTheRecordProfile() const { return false; }
  void AddObserver(ProfileObserver*) {}
  void RemoveObserver(ProfileObserver*) {}
};
