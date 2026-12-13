#ifndef ARDIA_DESKTOP_AC_DESKTOP_PROFILE_OPS_H_
#define ARDIA_DESKTOP_AC_DESKTOP_PROFILE_OPS_H_

#include <cstdint>
#include <deque>
#include <functional>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <vector>

#include "base/files/file_path.h"
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_sensitive_args.h"

class Profile;
class ProfileManager;

namespace ardia::desktop {

using ProfileDirectoryFn = base::RepeatingCallback<std::optional<std::string>(
    std::string_view)>;
using ProfileDisplayNameFn =
    base::RepeatingCallback<std::string(std::string_view)>;
using DesktopProfileCallback = base::OnceCallback<void(Profile*)>;
using DesktopProfileOpReply = base::OnceCallback<void(base::DictValue)>;
using BundledFolderFn =
    base::OnceCallback<std::optional<base::FilePath>()>;
using CanonicalPathFn = base::RepeatingCallback<std::optional<base::FilePath>(
    const base::FilePath&)>;
using PathMatchFn = base::RepeatingCallback<bool(const base::FilePath&,
                                                 const base::FilePath&)>;
using DesktopProfileServiceCall = base::RepeatingCallback<void(
    std::string_view,
    const std::string&,
    const std::string&)>;

struct ParsedDesktopProfile {
  std::string directory;
  bool off_the_record = false;
};

struct CheckedDesktopComponentExtension {
  base::FilePath root;
  base::DictValue manifest;
};

struct DesktopPrivateSessionHooks {
  base::RepeatingCallback<void(Profile*)> forget_profile;
  base::RepeatingCallback<void(Profile*)> close_browsers;
};

struct DesktopProfileOpOptions {
  BundledFolderFn bundled_folder;
  CanonicalPathFn canonical_path;
  PathMatchFn inside_folder;
  PathMatchFn is_manifest_of;
  PathMatchFn same_path;
  ProfileDirectoryFn profile_directory;
  DesktopProfileServiceCall service_call;
  base::RepeatingCallback<void(std::string_view)> release_session;
  base::RepeatingCallback<bool()> is_shutting_down;
};

bool SafeProfileDirectoryComponent(std::string_view name);
std::optional<ParsedDesktopProfile> ParseDesktopProfile(
    std::string_view name,
    ProfileDirectoryFn directory = {});
std::string DesktopNameOfProfilePath(
    const base::FilePath& path,
    ProfileDisplayNameFn display_name = {});
std::string DesktopNameOfProfile(
    Profile* profile,
    ProfileDisplayNameFn display_name = {},
    std::string_view private_prefix = "@");
base::FilePath DesktopProfilePath(ProfileManager* manager,
                                  const ParsedDesktopProfile& parsed);
void ResolveDesktopProfile(std::string_view name,
                           bool create_otr_if_needed,
                           DesktopProfileCallback done,
                           ProfileDirectoryFn directory = {},
                           std::string session_name = {});
void WithDesktopProfile(std::string_view name,
                        DesktopProfileCallback done,
                        ProfileDirectoryFn directory = {},
                        std::string session_name = {});
std::optional<CheckedDesktopComponentExtension> BundledComponentExtension(
    std::string requested,
    BundledFolderFn bundled_folder,
    CanonicalPathFn canonical_path,
    PathMatchFn inside_folder = {},
    PathMatchFn is_manifest_of = {});
void LoadDesktopComponentExtension(
    CheckedDesktopComponentExtension checked,
    base::OnceCallback<void(base::DictValue)> done,
    Profile* profile,
    base::RepeatingCallback<bool()> is_shutting_down = {},
    PathMatchFn same_path = {});
void DispatchDesktopProfileOp(const base::DictValue& args,
                              DesktopProfileOpReply done,
                              DesktopProfileOpOptions options);

class DesktopPrivateSessions {
 public:
  using Opened = base::OnceCallback<void(Profile*)>;

  struct Waiting {
    Waiting(std::string name, base::WeakPtr<Profile> original, Opened opened);
    Waiting(Waiting&&);
    Waiting& operator=(Waiting&&);
    ~Waiting();

    std::string name;
    base::WeakPtr<Profile> original;
    Opened opened;
  };

  class Session;

  DesktopPrivateSessions(const DesktopPrivateSessions&) = delete;
  DesktopPrivateSessions& operator=(const DesktopPrivateSessions&) = delete;

  static DesktopPrivateSessions* Get();
  static bool IsPrivateName(std::string_view name);

  void SetHooks(DesktopPrivateSessionHooks hooks);
  std::string IssueName(std::string_view profile);
  bool IsReleased(std::string_view name) const;
  std::optional<std::string> NameForOffer(Profile* profile,
                                          std::string preferred) const;
  bool IsEnding(Profile* profile) const;
  void Open(const std::string& name, Profile* original, Opened opened);
  void Release(const std::string& name,
               bool close_unowned_bare = false,
               ProfileDirectoryFn directory = {});
  int SessionNumber(Profile* profile) const;
  int LiveSessions() const;
  void SessionGone(Session* session, std::vector<Waiting> waiting);

 private:
  friend class base::NoDestructor<DesktopPrivateSessions>;

  DesktopPrivateSessions();
  ~DesktopPrivateSessions();

  void End(Session* session);
  void Resume();
  void Overdue(base::WeakPtr<Profile> profile);
  static void Refuse(std::vector<Waiting> waiting);

  uint64_t next_token_ = 1;
  std::set<std::string, std::less<>> active_names_;
  std::set<Session*> sessions_;
  std::set<std::string> released_;
  std::deque<Waiting> resuming_;
  bool resume_posted_ = false;
  DesktopPrivateSessionHooks hooks_;
  base::WeakPtrFactory<DesktopPrivateSessions> weak_factory_{this};
};

}

#endif
