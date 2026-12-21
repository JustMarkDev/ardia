#pragma once
#include "chrome/browser/profiles/profile_manager.h"

class BrowserProcess {
 public:
  ProfileManager* profile_manager() { return &profiles; }
  ProfileManager profiles;
};

inline BrowserProcess* g_browser_process = new BrowserProcess;
