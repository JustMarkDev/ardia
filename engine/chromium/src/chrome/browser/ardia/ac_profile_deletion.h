// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_PROFILE_DELETION_H_
#define CHROME_BROWSER_ARDIA_AC_PROFILE_DELETION_H_

#include <memory>
#include <optional>
#include <string>
#include <string_view>

#include "base/files/file_path.h"
#include "base/functional/callback.h"
#include "chrome/browser/chrome_browser_main_extra_parts.h"
#include "components/prefs/pref_change_registrar.h"

class Profile;

namespace ardia {

class ProfileDeletionHost {
 public:
  virtual ~ProfileDeletionHost() = default;
  virtual std::optional<std::string> FolderOnDisk(
      std::string_view app_folder) = 0;
  virtual void ReleaseProfile(Profile* profile) = 0;
};

bool IsProfileDeletionPending(const base::FilePath& path);
void LoadProfileUnlessDeleted(const base::FilePath& path,
                              base::OnceCallback<void(Profile*)> done);

class ProfileDeletionParts : public ChromeBrowserMainExtraParts {
 public:
  explicit ProfileDeletionParts(std::unique_ptr<ProfileDeletionHost> host);
  ~ProfileDeletionParts() override;

  void PreProfileInit() override;
  void PostMainMessageLoopRun() override;

 private:
  PrefChangeRegistrar deleted_profiles_;
};

}

#endif
