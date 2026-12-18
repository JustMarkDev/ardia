#ifndef ARDIA_LINUX_AC_LINUX_HAND_OFF_H_
#define ARDIA_LINUX_AC_LINUX_HAND_OFF_H_

#include <poll.h>
#include <sys/types.h>

#include <cstddef>
#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "ardia/linux/ac_linux_open_urls.h"

namespace ardiacore::linux_hand_off {

inline constexpr std::string_view kMarker = "Ardia hand-off: ";
inline constexpr std::string_view kEngineLockFileName = "ardia-engine.lock";
inline constexpr std::string_view kProfileLockFileName = "ardia-profile.lock";
inline constexpr std::string_view kLockFileName = "ardia.lock";
inline constexpr std::string_view kSocketName = "ArdiaControl.sock";
inline constexpr std::string_view kSingletonLockName = "SingletonLock";
inline constexpr std::string_view kSingletonSocketName = "SingletonSocket";
inline constexpr std::string_view kProfileOwnerName = "ardia-profile-owner";
inline constexpr std::string_view kChromiumBrowserName = "chrome";
inline constexpr std::string_view kBrowserName = "ardia";
inline constexpr std::string_view kLaunchOnlyRefusal = "This connection can only open links.";
inline constexpr size_t kLineLimit = 1024 * 1024;
inline constexpr size_t kJsonDepth = 32;
inline constexpr int64_t kWaitMilliseconds = 15000;
inline constexpr int64_t kRetryMilliseconds = 100;
inline constexpr int64_t kGraceMilliseconds = 3000;
inline constexpr int64_t kGraceRetryMilliseconds = 50;
inline constexpr int64_t kSettledOwnerMilliseconds = 10000;
inline constexpr int kAncestorHops = 16;
inline constexpr size_t kCommandLineLimit = 64 * 1024;

extern const char kHandOffSentinel[];

class Pacer {
 public:
  virtual ~Pacer() = default;
  virtual int64_t Now() = 0;
  virtual void Sleep(int64_t milliseconds) = 0;
  virtual int Poll(pollfd* fds, nfds_t count, int milliseconds) = 0;
};

Pacer& SystemPacer();

class Descriptor {
 public:
  Descriptor() = default;
  explicit Descriptor(int fd) : fd_(fd) {}
  Descriptor(Descriptor&& other) noexcept;
  Descriptor& operator=(Descriptor&& other) noexcept;
  Descriptor(const Descriptor&) = delete;
  Descriptor& operator=(const Descriptor&) = delete;
  ~Descriptor();

  int get() const { return fd_; }
  bool valid() const { return fd_ >= 0; }

 private:
  int fd_ = -1;
};

enum class LockState { kOurs, kHeld, kMissing, kRefused };
enum class LockNeed { kRequired, kBestEffort };

using LockCall = int (*)(int fd, int operation);

struct LockFile {
  Descriptor fd;
  bool missing = false;
  std::string problem;
};

std::string FolderFile(const std::string& data_dir, std::string_view name);
std::string Printable(std::string_view text);
LockFile OpenLockFile(const std::string& path, bool create);
LockFile OpenLockFileOwnedBy(const std::string& path, bool create, uid_t owner);
LockState TakeExclusive(int fd, const std::string& path, std::string* problem);
LockState ProbeShared(int fd, const std::string& path, std::string* problem);
void WriteHolder(int fd);
std::optional<pid_t> HolderPid(int fd);

std::vector<std::string> LaunchArgs(std::vector<std::string> args, const std::vector<std::string>& argv);
std::optional<std::string> SwitchNeedingOwnLaunch(const std::vector<std::string>& argv);

struct Takeable {
  std::vector<std::string> urls;
  size_t asked = 0;
  size_t unsupported = 0;
  size_t over_cap = 0;
};

Takeable TakeableUrls(const std::vector<std::string>& candidates);
std::string OpenUrlRequest(size_t id, std::string_view url,
                           const ardia::linux_open_urls::Activation& activation = {});
std::string OpenUrlsRequest(size_t id, const std::vector<std::string>& urls,
                            const ardia::linux_open_urls::Activation& activation = {});
std::string OpenWindowRequest(size_t id, bool private_window, const std::vector<std::string>& urls);
bool SentAsOneBatch(const std::vector<std::string>& urls,
                    const ardia::linux_open_urls::Activation& activation = {});
std::string LinksRequest(size_t id, const std::vector<std::string>& urls,
                         const ardia::linux_open_urls::Activation& activation = {});

struct Plan {
  enum class Kind { kLinks, kWindow, kRefuse };
  Kind kind = Kind::kLinks;
  Takeable takeable;
  bool private_window = false;
  std::vector<std::string> window_urls;
  size_t unread = 0;
  bool switched = false;
  bool bare = false;
  std::string reason;
};

Plan PlanLaunch(const std::vector<std::string>& argv, const std::vector<std::string>& candidates);

using Recheck = std::function<LockState(std::string* problem)>;
using Holder = std::function<std::optional<pid_t>()>;

struct Reach {
  Descriptor socket;
  bool released = false;
  std::string problem;
};

Reach ReachSocket(const std::string& socket_path,
                  Pacer& pacer,
                  int64_t deadline,
                  const Recheck& recheck,
                  const Holder& holder);

struct Sent {
  size_t opened = 0;
  std::string problem;
};

Sent SendUrls(int connection, const std::vector<std::string>& urls, Pacer& pacer, int64_t deadline);

enum class Verdict { kContinue, kHandedOff, kFailed };

struct Outcome {
  Verdict verdict = Verdict::kContinue;
  std::string out;
  std::string err;
};

struct Launch {
  std::string data_dir;
  std::vector<std::string> argv;
  std::function<std::vector<std::string>()> candidate_urls;
  ardia::linux_open_urls::Activation activation = {};
};

struct ProfileLock {
  std::string dir;
  Descriptor fd;
  bool ours = false;
};

struct SeenOwner {
  pid_t pid = 0;
  std::string target;
  std::optional<uint64_t> start_ticks;
  bool remembered = false;
};

struct EngineLock {
  Descriptor fd;
  bool ours = false;
  bool profile_owner_seen = false;
  std::optional<SeenOwner> seen_owner;
  ProfileLock profile;
};

struct SingletonOwner {
  std::string host;
  pid_t pid = 0;
};

struct ProfileProbe {
  std::string host;
  pid_t self = 0;
  std::string own_executable;
  std::function<std::optional<std::string>(pid_t)> executable_of;
  std::function<std::optional<pid_t>(pid_t)> parent_of;
  std::function<std::optional<std::string>(pid_t)> command_line_of;
  std::function<std::optional<uint64_t>(pid_t)> start_ticks_of;
};

using Owner = std::function<std::optional<pid_t>()>;
using OwnerAge = std::function<std::optional<int64_t>(pid_t)>;

enum class OwnerSocket { kUnknown, kAnswered, kSilent };

struct OwnerCheck {
  std::function<bool(pid_t)> still_misjudged;
  std::function<std::optional<SeenOwner>()> current;
  std::function<bool(const SeenOwner&)> remember;
  std::function<void()> forget;
  OwnerAge age_of;
};

std::optional<SingletonOwner> ParseSingletonLock(std::string_view target);
bool MisjudgedByChromium(std::string_view owner_executable, std::string_view own_executable);
bool ChildProcessCommandLine(std::string_view command_line);
bool MisjudgedProcess(pid_t pid, const ProfileProbe& probe);
std::optional<SeenOwner> SeenMisjudgedOwner(const std::string& profile_dir, const ProfileProbe& probe);
std::optional<pid_t> MisjudgedOwner(const std::string& profile_dir, const ProfileProbe& probe);
struct LockHolder {
  pid_t pid = 0;
  int64_t claimed_milliseconds = 0;
};
std::optional<LockHolder> ProfileLockHolder(int fd);
std::optional<pid_t> LiveSingletonOwner(const std::string& profile_dir,
                                        const ProfileProbe& probe,
                                        std::optional<LockHolder> holder);
std::optional<int64_t> LockFileAge(int fd, int64_t now_realtime_milliseconds);
bool RememberOwner(const std::string& profile_dir, const SeenOwner& owner);
void ForgetOwner(const std::string& profile_dir);
std::optional<uint64_t> StartTicks(std::string_view stat);
std::optional<int64_t> MillisecondsSinceStart(uint64_t start_ticks, int64_t ticks_per_second, int64_t boot_milliseconds);
using HolderAge = std::function<std::optional<int64_t>()>;
void AwaitStartingHolder(const ProfileLock& profile, const Owner& owner, const HolderAge& holder_age, Pacer& pacer);
OwnerSocket GuardProfile(const std::string& profile_dir,
                         const Owner& owner,
                         const OwnerAge& age_of,
                         Pacer& pacer,
                         bool* owner_seen);

Outcome ClaimEngine(const std::string& data_dir, EngineLock* lock, bool take = true);
Outcome RefuseBesideSilentOwner(const EngineLock& lock, OwnerSocket socket);
Outcome ClaimProfile(const std::string& profile_dir,
                     ProfileLock* lock,
                     LockNeed need = LockNeed::kRequired,
                     LockCall call = nullptr);
Outcome ClaimLocks(const std::string& profile_dir, const std::string& data_dir, EngineLock* lock, LockCall call = nullptr);
Outcome HandOffAfterSingleton(const Launch& launch,
                              Pacer& pacer,
                              EngineLock* lock,
                              const std::function<void()>& release_singleton,
                              const OwnerCheck& owner = OwnerCheck());
Outcome HandOffToEarlier(const Launch& launch,
                         Pacer& pacer,
                         const std::function<void()>& release_singleton,
                         bool grace);

}

#endif
