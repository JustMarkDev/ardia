#include "ardia/linux/ac_linux_hand_off_launch.h"

#include <stdio.h>
#include <time.h>
#include <unistd.h>

#include <optional>
#include <sstream>
#include <utility>

#include "ardia/linux/ac_linux_hand_off.h"
#include "base/command_line.h"
#include "base/environment.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/nix/xdg_util.h"
#include "base/no_destructor.h"
#include "chrome/common/chrome_result_codes.h"
#include "components/url_formatter/url_fixer.h"
#include "url/gurl.h"

namespace ardiacore {

namespace {

struct HandOffLaunch {
  std::string data_dir;
  std::vector<std::string> argv;
  ardia::linux_open_urls::Activation activation;
};

HandOffLaunch& Launch() {
  static base::NoDestructor<HandOffLaunch> launch;
  return *launch;
}

linux_hand_off::EngineLock& EngineLock() {
  static base::NoDestructor<linux_hand_off::EngineLock> lock;
  return *lock;
}

std::vector<std::string> CandidateUrls() {
  const base::CommandLine& command = *base::CommandLine::ForCurrentProcess();
  base::FilePath current;
  base::GetCurrentDirectory(&current);
  std::vector<std::string> urls;
  for (const std::string& arg : linux_hand_off::LaunchArgs(command.GetArgs(), Launch().argv)) {
    if (arg.starts_with("? ")) {
      urls.push_back(arg);
      continue;
    }
    const base::FilePath path(arg);
    GURL url(path.MaybeAsASCII());
    if (!url.is_valid() || url.SchemeIsFile()) {
      url = url_formatter::FixupRelativeFile(current, path);
    }
    urls.push_back(url.is_valid() ? url.spec() : std::string());
  }
  return urls;
}

std::optional<std::string> ExecutableOf(const std::string& process) {
  base::FilePath executable;
  if (!base::ReadSymbolicLink(base::FilePath("/proc/" + process + "/exe"), &executable)) return std::nullopt;
  return executable.value();
}

std::optional<std::string> StatOf(pid_t pid) {
  std::string stat;
  if (!base::ReadFileToStringWithMaxSize(base::FilePath("/proc/" + std::to_string(pid) + "/stat"), &stat, 4096)) {
    return std::nullopt;
  }
  return stat;
}

std::optional<uint64_t> StartTicksOf(pid_t pid) {
  const std::optional<std::string> stat = StatOf(pid);
  if (!stat) return std::nullopt;
  return linux_hand_off::StartTicks(*stat);
}

std::optional<int64_t> AgeOf(pid_t pid) {
  const std::optional<uint64_t> start_ticks = StartTicksOf(pid);
  timespec boot = {};
  if (!start_ticks || clock_gettime(CLOCK_BOOTTIME, &boot) != 0) return std::nullopt;
  return linux_hand_off::MillisecondsSinceStart(*start_ticks, sysconf(_SC_CLK_TCK),
                                                static_cast<int64_t>(boot.tv_sec) * 1000 + boot.tv_nsec / 1000000);
}

std::optional<pid_t> ParentOf(pid_t pid) {
  const std::optional<std::string> read = StatOf(pid);
  if (!read) return std::nullopt;
  const std::string& stat = *read;
  const size_t name_end = stat.rfind(')');
  if (name_end == std::string::npos) return std::nullopt;
  std::istringstream fields(stat.substr(name_end + 1));
  std::string state;
  pid_t parent = 0;
  if (!(fields >> state >> parent)) return std::nullopt;
  return parent;
}

std::optional<std::string> CommandLineOf(pid_t pid) {
  std::string command_line;
  const bool whole = base::ReadFileToStringWithMaxSize(base::FilePath("/proc/" + std::to_string(pid) + "/cmdline"),
                                                       &command_line, linux_hand_off::kCommandLineLimit);
  if (command_line.empty() || (!whole && command_line.size() < linux_hand_off::kCommandLineLimit)) return std::nullopt;
  return command_line;
}

linux_hand_off::ProfileProbe Probe() {
  linux_hand_off::ProfileProbe probe;
  char host[256] = {};
  if (gethostname(host, sizeof(host) - 1) == 0) probe.host = host;
  probe.self = getpid();
  probe.own_executable = ExecutableOf("self").value_or(std::string());
  probe.executable_of = [](pid_t pid) { return ExecutableOf(std::to_string(pid)); };
  probe.parent_of = &ParentOf;
  probe.command_line_of = &CommandLineOf;
  probe.start_ticks_of = &StartTicksOf;
  return probe;
}

linux_hand_off::Launch CoreLaunch() {
  return linux_hand_off::Launch{Launch().data_dir, Launch().argv, &CandidateUrls, std::move(Launch().activation)};
}

int Report(const linux_hand_off::Outcome& outcome) {
  if (!outcome.out.empty()) {
    fprintf(stdout, "%s\n", outcome.out.c_str());
    fflush(stdout);
  }
  if (!outcome.err.empty()) {
    fprintf(stderr, "%s\n", outcome.err.c_str());
  }
  switch (outcome.verdict) {
    case linux_hand_off::Verdict::kContinue:
      return 0;
    case linux_hand_off::Verdict::kHandedOff:
      return CHROME_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED;
    case linux_hand_off::Verdict::kFailed:
      return CHROME_RESULT_CODE_PROFILE_IN_USE;
  }
  return CHROME_RESULT_CODE_PROFILE_IN_USE;
}

}

void SetLinuxHandOffLaunch(std::string data_dir, std::vector<std::string> launch_argv) {
  Launch().data_dir = std::move(data_dir);
  Launch().argv = std::move(launch_argv);
  const auto env = base::Environment::Create();
  const auto& command = *base::CommandLine::ForCurrentProcess();
  Launch().activation = ardia::linux_open_urls::LinkActivation(
      env->GetVar(base::nix::kXdgActivationTokenEnvVar).value_or(""),
      env->GetVar(base::nix::kDesktopStartupIdEnvVar).value_or(""),
      command.HasSwitch("ardia-background") || command.HasSwitch("background") ||
          command.HasSwitch("open-in-background"));
}

int ClaimArdiaEngine(const base::FilePath& user_data_dir) {
  linux_hand_off::EngineLock& lock = EngineLock();
  const std::string profile_dir = user_data_dir.value();
  const linux_hand_off::Outcome claimed = linux_hand_off::ClaimLocks(profile_dir, Launch().data_dir, &lock);
  if (claimed.verdict != linux_hand_off::Verdict::kContinue) {
    return Report(claimed);
  }
  const linux_hand_off::ProfileProbe probe = Probe();
  const linux_hand_off::Owner owner = [&profile_dir, &probe, &lock]() -> std::optional<pid_t> {
    std::optional<linux_hand_off::SeenOwner> seen = linux_hand_off::SeenMisjudgedOwner(profile_dir, probe);
    if (!seen) return std::nullopt;
    const pid_t pid = seen->pid;
    lock.seen_owner = std::move(seen);
    return pid;
  };
  const int profile_fd = lock.profile.fd.get();
  linux_hand_off::AwaitStartingHolder(
      lock.profile,
      [&profile_dir, &probe, profile_fd] {
        return linux_hand_off::LiveSingletonOwner(profile_dir, probe, linux_hand_off::ProfileLockHolder(profile_fd));
      },
      [profile_fd]() -> std::optional<int64_t> {
        timespec now = {};
        if (clock_gettime(CLOCK_REALTIME, &now) != 0) return std::nullopt;
        return linux_hand_off::LockFileAge(profile_fd,
                                           static_cast<int64_t>(now.tv_sec) * 1000 + now.tv_nsec / 1000000);
      },
      linux_hand_off::SystemPacer());
  const linux_hand_off::OwnerSocket socket =
      linux_hand_off::GuardProfile(profile_dir, owner, &AgeOf, linux_hand_off::SystemPacer(), &lock.profile_owner_seen);
  return Report(linux_hand_off::RefuseBesideSilentOwner(lock, socket));
}

int HandOffAfterSingleton(void (*release_singleton)()) {
  const linux_hand_off::EngineLock& lock = EngineLock();
  const bool engine = !Launch().data_dir.empty() && lock.fd.valid();
  if (!engine && lock.profile.dir.empty()) {
    return 0;
  }
  linux_hand_off::OwnerCheck owner;
  const linux_hand_off::ProfileProbe probe = Probe();
  owner.still_misjudged = [probe](pid_t pid) { return linux_hand_off::MisjudgedProcess(pid, probe); };
  owner.current = [dir = lock.profile.dir, probe] { return linux_hand_off::SeenMisjudgedOwner(dir, probe); };
  owner.remember = [dir = lock.profile.dir](const linux_hand_off::SeenOwner& seen) {
    return linux_hand_off::RememberOwner(dir, seen);
  };
  owner.forget = [dir = lock.profile.dir] { linux_hand_off::ForgetOwner(dir); };
  owner.age_of = &AgeOf;
  return Report(linux_hand_off::HandOffAfterSingleton(CoreLaunch(), linux_hand_off::SystemPacer(), &EngineLock(),
                                                      release_singleton, owner));
}

}
