#include "ardia/core/ac_launch_switches.h"

#include <sys/stat.h>

#include <algorithm>
#include <map>
#include <string>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_memory_policy.h"
#include "ardia/linux/ac_linux_app_launch_policy.h"
#include "ardia/linux/ac_linux_cast_core.h"
#include "ardia/linux/ac_linux_hand_off_launch.h"
#include "ardia/linux/ac_linux_launch_config.h"
#include "ardia/linux/ac_linux_open_urls.h"
#include "base/base_paths.h"
#include "base/command_line.h"
#include "base/environment.h"
#include "base/files/file_util.h"
#include "base/logging.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "base/strings/string_split.h"
#include "base/strings/string_util.h"
#include "chrome/common/chrome_switches.h"
#include "content/public/common/content_switches.h"

namespace ardiacore {

namespace {

constexpr size_t kVersionFileLimit = 256;
constexpr char kEnableFeaturesSwitch[] = "enable-features";
constexpr char kDisableFeaturesSwitch[] = "disable-features";
constexpr char kApprovalDebuggingFeature[] = "DevToolsAcceptDebuggingConnections";
constexpr char kFrozenTabMemoryPollFeature[] = "MemoryMeasurementInFreezingPolicy";
constexpr char kV8HighPriorityFeatures[] =
    "V8ConcurrentSparkplug,V8ConcurrentSparkplugHighPriorityThreads,"
    "V8ConcurrentMaglevHighPriorityThreads,"
    "V8ConcurrentMarkingHighPriorityThreads";
constexpr char kCanvasDeferredFlushFeature[] = "Canvas2dDeferredFlush";
constexpr char kProfileDiskCacheBytes[] = "536870912";
constexpr size_t kVersionLimit = 64;

LinuxPackageInfo& PackageStorage() {
  static base::NoDestructor<LinuxPackageInfo> package;
  return *package;
}

LinuxCliEnvironment& CliStorage() {
  static base::NoDestructor<LinuxCliEnvironment> cli;
  return *cli;
}

LinuxDesktopEnvironment& DesktopStorage() {
  static base::NoDestructor<LinuxDesktopEnvironment> desktop;
  return *desktop;
}

struct LinuxAppLibraryState {
  bool active = false;
  base::FilePath path;
};

LinuxAppLibraryState& AppLibraryStorage() {
  static base::NoDestructor<LinuxAppLibraryState> state;
  return *state;
}

std::vector<std::string>& OriginalLaunchArgs() {
  static base::NoDestructor<std::vector<std::string>> args;
  return *args;
}

std::vector<std::string>& AppLaunchArgs() {
  static base::NoDestructor<std::vector<std::string>> args;
  return *args;
}

std::optional<std::string> NonEmptyVariable(base::Environment& environment, const std::string& name) {
  auto value = environment.GetVar(name);
  if (!value || value->empty()) {
    return std::nullopt;
  }
  return value;
}

std::optional<std::string> AbsoluteVariable(base::Environment& environment, const std::string& name) {
  auto value = NonEmptyVariable(environment, name);
  if (!value || value->front() != '/') {
    return std::nullopt;
  }
  return value;
}

void ReadPackage(base::Environment& environment, bool isolated) {
  LinuxPackageInfo& package = PackageStorage();
  base::FilePath executable_directory;
  base::PathService::Get(base::DIR_EXE, &executable_directory);
  package.directory = executable_directory;
  if (isolated) {
    if (const auto directory = AbsoluteVariable(environment, "ARDIA_PACKAGE_DIR")) {
      package.directory = base::FilePath(*directory);
    }
  }
  std::string text;
  if (!package.directory.empty() &&
      base::ReadFileToStringWithMaxSize(package.directory.Append("VERSION"), &text, kVersionFileLimit)) {
    package.version = WellFormedLinuxVersion(text);
  }
}

void ReadCliEnvironment(base::Environment& environment, bool isolated) {
  LinuxCliEnvironment& cli = CliStorage();
  cli.isolated = isolated;
  cli.home = AbsoluteVariable(environment, "ARDIA_CLI_HOME");
  cli.bin_dir = AbsoluteVariable(environment, "ARDIA_CLI_BIN_DIR");
  cli.url = NonEmptyVariable(environment, "ARDIA_CLI_URL");
  if (const auto data = AbsoluteVariable(environment, "XDG_DATA_HOME")) {
    cli.default_home = *data + "/ardia/cli";
  } else if (const auto home = AbsoluteVariable(environment, "HOME")) {
    cli.default_home = *home + "/.local/share/ardia/cli";
  }
}

std::string Below(std::string directory, std::string_view name) {
  while (directory.size() > 1 && directory.back() == '/') {
    directory.pop_back();
  }
  if (directory.back() != '/') {
    directory += "/";
  }
  return directory.append(name);
}

std::vector<std::string> AbsoluteDirectories(std::string_view list) {
  std::vector<std::string> directories;
  for (std::string& entry : base::SplitString(list, ":", base::TRIM_WHITESPACE, base::SPLIT_WANT_NONEMPTY)) {
    while (entry.size() > 1 && entry.back() == '/') {
      entry.pop_back();
    }
    if (entry.front() == '/') {
      directories.push_back(std::move(entry));
    }
  }
  return directories;
}

void ReadDesktopEnvironment(base::Environment& environment) {
  LinuxDesktopEnvironment& desktop = DesktopStorage();
  const auto home = AbsoluteVariable(environment, "HOME");
  if (const auto config = AbsoluteVariable(environment, "XDG_CONFIG_HOME")) {
    desktop.autostart_directory = Below(*config, "autostart");
  } else if (home) {
    desktop.autostart_directory = Below(*home, ".config/autostart");
  }
  if (const auto data = AbsoluteVariable(environment, "XDG_DATA_HOME")) {
    desktop.application_directories.push_back(Below(*data, "applications"));
  } else if (home) {
    desktop.application_directories.push_back(Below(*home, ".local/share/applications"));
  }
  const std::string shared = NonEmptyVariable(environment, "XDG_DATA_DIRS").value_or("/usr/local/share:/usr/share");
  for (const std::string& directory : AbsoluteDirectories(shared)) {
    desktop.application_directories.push_back(Below(directory, "applications"));
  }
  desktop.search_path = AbsoluteDirectories(environment.GetVar("PATH").value_or(""));
  desktop.current_desktop = environment.GetVar("XDG_CURRENT_DESKTOP").value_or("");
}

const base::CommandLine& CommandLine() {
  return *base::CommandLine::ForCurrentProcess();
}

std::map<std::string, bool, std::less<>> SwitchEntries() {
  std::map<std::string, bool, std::less<>> entries;
  for (const std::string& listed : base::SplitString(
           CommandLine().GetSwitchValueASCII(kSwitchesSwitch), ",",
           base::TRIM_WHITESPACE, base::SPLIT_WANT_NONEMPTY)) {
    const std::string_view entry(listed);
    const size_t equals = entry.find('=');
    if (equals == std::string::npos) {
      continue;
    }
    const std::string_view name =
        base::TrimWhitespaceASCII(entry.substr(0, equals), base::TRIM_ALL);
    const std::string_view value =
        base::TrimWhitespaceASCII(entry.substr(equals + 1), base::TRIM_ALL);
    if (name.empty()) {
      continue;
    }
    if (value == "on" || value == "1" || value == "true") {
      entries[std::string(name)] = true;
    } else if (value == "off" || value == "0" || value == "false") {
      entries[std::string(name)] = false;
    }
  }
  entries["newTabPrewarm"] = false;
  return entries;
}

bool ExplicitUserDataDirectory(const base::FilePath& actual) {
  const base::FilePath requested =
      CommandLine().GetSwitchValuePath(switches::kUserDataDir);
  if (requested.empty() || actual.empty()) {
    return false;
  }
  const base::FilePath resolved = base::MakeAbsoluteFilePath(requested);
  return !resolved.empty() && resolved == base::MakeAbsoluteFilePath(actual);
}

bool KnownInstanceKey(std::string_view key) {
  return key == "jsLocation" || key == "chromiumSwitches" ||
         key == "downloadsDir" || key == "updateFeed" || key == "allowAudio" ||
         key == "allowOcclusion" || key == "releaseNotes" || key == "cliHome" ||
         key == "cliBinDir" || key == "cliUrl" || key == "syncFolder" ||
         key == "importSourceDir" || key == "importSafariHome";
}

std::optional<std::string> DownloadsDirectory(std::string_view text) {
  std::optional<std::string> value;
  bool collecting = false;
  while (true) {
    const size_t comma = text.find(',');
    const std::string_view piece = text.substr(0, comma);
    const size_t equals = piece.find('=');
    const std::string_view key =
        base::TrimWhitespaceASCII(piece.substr(0, equals), base::TRIM_ALL);
    if (KnownInstanceKey(key)) {
      collecting = key == "downloadsDir";
      if (collecting) {
        value = equals == std::string_view::npos
                    ? "1"
                    : std::string(piece.substr(equals + 1));
      }
    } else if (collecting) {
      value->append(",").append(piece);
    }
    if (comma == std::string_view::npos) {
      break;
    }
    text.remove_prefix(comma + 1);
  }
  if (value) {
    *value = std::string(base::TrimWhitespaceASCII(*value, base::TRIM_ALL));
  }
  return value;
}

}

LinuxPackageInfo::LinuxPackageInfo() = default;
LinuxPackageInfo::LinuxPackageInfo(const LinuxPackageInfo&) = default;
LinuxPackageInfo::~LinuxPackageInfo() = default;
LinuxCliEnvironment::LinuxCliEnvironment() = default;
LinuxCliEnvironment::LinuxCliEnvironment(const LinuxCliEnvironment&) = default;
LinuxCliEnvironment::~LinuxCliEnvironment() = default;
LinuxDesktopEnvironment::LinuxDesktopEnvironment() = default;
LinuxDesktopEnvironment::LinuxDesktopEnvironment(const LinuxDesktopEnvironment&) = default;
LinuxDesktopEnvironment::~LinuxDesktopEnvironment() = default;

std::optional<std::string> WellFormedLinuxVersion(std::string_view text) {
  const size_t newline = text.find('\n');
  const std::string_view rest = newline == std::string_view::npos ? std::string_view() : text.substr(newline + 1);
  if (!base::TrimWhitespaceASCII(rest, base::TRIM_ALL).empty()) {
    return std::nullopt;
  }
  const std::string_view line = base::TrimWhitespaceASCII(text.substr(0, newline), base::TRIM_ALL);
  if (line.empty() || line.size() > kVersionLimit || line.front() < '0' || line.front() > '9') {
    return std::nullopt;
  }
  for (const char c : line) {
    const bool allowed = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                         c == '.' || c == '-' || c == '+';
    if (!allowed) {
      return std::nullopt;
    }
  }
  return std::string(line);
}

const LinuxPackageInfo& LinuxPackage() {
  return PackageStorage();
}

const LinuxCliEnvironment& LinuxCli() {
  return CliStorage();
}

const LinuxDesktopEnvironment& LinuxDesktop() {
  return DesktopStorage();
}

bool LinuxAppLibraryMode() {
  return AppLibraryStorage().active;
}

const std::vector<std::string>& LinuxLaunchArgs() {
  return AppLaunchArgs();
}

base::FilePath LinuxAppLibraryPath() {
  return AppLibraryStorage().path;
}

void CaptureLinuxLaunchArgs() {
  std::string cmdline;
  if (base::ReadFileToString(base::FilePath("/proc/self/cmdline"), &cmdline)) {
    OriginalLaunchArgs() = base::SplitString(
        cmdline, std::string_view("\0", 1), base::KEEP_WHITESPACE,
        base::SPLIT_WANT_ALL);
  }
}

namespace {

std::string_view TrimTrailingASCII(std::string_view entry) {
  const size_t last = entry.find_last_not_of(" \t\r\n\v\f");
  return last == std::string_view::npos ? std::string_view()
                                        : entry.substr(0, last + 1);
}

std::string_view FeatureName(std::string_view list, std::string_view entry) {
  const std::string_view delimiters = list == kEnableFeaturesSwitch
                                          ? ":<."
                                          : (list == kDisableFeaturesSwitch ? "<" : "");
  if (delimiters.empty()) {
    return entry;
  }
  entry = base::TrimWhitespaceASCII(entry, base::TRIM_ALL);
  if (!entry.empty() && entry.front() == '*') {
    entry.remove_prefix(1);
  }
  const size_t cut = entry.find_first_of(delimiters);
  const std::string_view name =
      cut == std::string_view::npos ? entry : entry.substr(0, cut);
  return list == kEnableFeaturesSwitch ? TrimTrailingASCII(name) : name;
}

std::vector<std::string> AllLinuxFeatureEntries(
    const base::CommandLine& command_line,
    std::string_view list,
    size_t* occurrences) {
  std::vector<std::string> entries;
  size_t count = 0;
  const auto& argv = command_line.argv();
  for (size_t i = 1; i < argv.size(); ++i) {
    std::string_view arg(argv[i]);
    if (arg == "--") {
      break;
    }
    if (arg.starts_with("--")) {
      arg.remove_prefix(2);
    } else if (arg.starts_with("-")) {
      arg.remove_prefix(1);
    } else {
      continue;
    }
    const size_t eq = arg.find('=');
    const std::string_view name =
        eq == std::string_view::npos ? arg : arg.substr(0, eq);
    if (name != list) {
      continue;
    }
    ++count;
    if (eq == std::string_view::npos) {
      continue;
    }
    const std::string_view raw_value = arg.substr(eq + 1);
    if (!base::IsStringASCII(raw_value)) {
      continue;
    }
    for (std::string& part : base::SplitString(
             raw_value, ",", base::TRIM_WHITESPACE,
             base::SPLIT_WANT_NONEMPTY)) {
      entries.push_back(std::move(part));
    }
  }
  if (count > 1) {
    std::vector<std::string> deduped;
    deduped.reserve(entries.size());
    for (auto it = entries.rbegin(); it != entries.rend(); ++it) {
      const std::string_view name = FeatureName(list, *it);
      const bool seen = std::any_of(
          deduped.begin(), deduped.end(),
          [list, name](const std::string& kept) {
            return FeatureName(list, kept) == name;
          });
      if (!seen) {
        deduped.push_back(std::move(*it));
      }
    }
    std::reverse(deduped.begin(), deduped.end());
    entries = std::move(deduped);
  }
  if (count == 0) {
    entries = base::SplitString(command_line.GetSwitchValueASCII(list), ",",
                                base::TRIM_WHITESPACE,
                                base::SPLIT_WANT_NONEMPTY);
  }
  if (occurrences) {
    *occurrences = count;
  }
  return entries;
}

void MergeLinuxFeaturesUnlessListed(base::CommandLine* command_line,
                                    std::string_view list,
                                    std::string_view features,
                                    std::string_view opposite_list) {
  std::vector<std::string> merged =
      AllLinuxFeatureEntries(*command_line, list, nullptr);
  size_t opposite_count = 0;
  const std::vector<std::string> opposite =
      opposite_list.empty()
          ? std::vector<std::string>()
          : AllLinuxFeatureEntries(*command_line, opposite_list,
                                   &opposite_count);
  if (opposite_count > 1) {
    command_line->RemoveSwitch(opposite_list);
    if (!opposite.empty()) {
      command_line->AppendSwitchASCII(opposite_list,
                                      base::JoinString(opposite, ","));
    }
  }
  for (std::string& feature : base::SplitString(
           features, ",", base::TRIM_WHITESPACE, base::SPLIT_WANT_NONEMPTY)) {
    const std::string_view name = FeatureName(list, feature);
    const bool present = std::any_of(
        merged.begin(), merged.end(),
        [list, name](const std::string& existing) { return FeatureName(list, existing) == name; });
    const bool overridden = std::any_of(
        opposite.begin(), opposite.end(),
        [opposite_list, name](const std::string& other) {
          return FeatureName(opposite_list, other) == name;
        });
    if (!present && !overridden) {
      merged.push_back(std::move(feature));
    }
  }
  command_line->RemoveSwitch(list);
  if (!merged.empty()) {
    command_line->AppendSwitchASCII(list, base::JoinString(merged, ","));
  }
}

}

void MergeLinuxFeatures(base::CommandLine* command_line,
                        std::string_view list,
                        std::string_view features) {
  MergeLinuxFeaturesUnlessListed(command_line, list, features, "");
}

void InitializeLinuxLaunchConfig() {
  static bool initialized = false;
  if (std::exchange(initialized, true)) {
    return;
  }
  const auto original_args = std::exchange(OriginalLaunchArgs(), {});
  if (CommandLine().HasSwitch(switches::kProcessType)) {
    return;
  }
  auto* command = base::CommandLine::ForCurrentProcess();
  AppLaunchArgs() =
      linux_app::LaunchArgsFromProgram(original_args, command->argv().front());
  const std::vector<std::string> launch_argv =
      AppLaunchArgs().empty() ? command->argv() : AppLaunchArgs();
  const std::string cli_data_dir = linux_app::DataDirSwitchValue(
      launch_argv,
      command->GetSwitchValueNative(
          std::string(linux_app::kDataDirSwitchName)));
  const auto environment = base::Environment::Create();
  if (!command->HasSwitch(kBackgroundSwitch) &&
      environment->GetVar("ARDIA_BACKGROUND").value_or("") == "1") {
    command->AppendSwitch(kBackgroundSwitch);
  }
  base::FilePath executable_directory;
  if (base::PathService::Get(base::DIR_EXE, &executable_directory)) {
    const base::FilePath library_path = executable_directory.Append(
        std::string(linux_app::kAppLibraryFilename));
    linux_app::LaunchEnvironment launch_env;
    launch_env.is_browser_process = true;
    launch_env.headless =
        command->HasSwitch(std::string(linux_app::kHeadlessSwitchName));
    launch_env.shell_switch =
        command->GetSwitchValueASCII(std::string(linux_app::kShellSwitch));
    struct stat library_stat = {};
    launch_env.library_exists =
        ::stat(library_path.value().c_str(), &library_stat) == 0 &&
        S_ISREG(library_stat.st_mode);
    if (linux_app::ShouldLoadAppLibrary(launch_env)) {
      AppLibraryStorage().active = true;
      AppLibraryStorage().path = library_path;
      if (!command->HasSwitch(switches::kNoStartupWindow)) {
        command->AppendSwitch(switches::kNoStartupWindow);
        command->AppendSwitch(ardia::linux_open_urls::kAddedNoStartupWindow);
      }
      command->AppendSwitch(switches::kNoFirstRun);
      command->AppendSwitch(switches::kNoDefaultBrowserCheck);
      command->AppendSwitch(switches::kHideCrashRestoreBubble);
      command->AppendSwitch("keep-old-history");
      const auto data_dir = linux_app::ResolveAppDataDir(
          cli_data_dir,
          environment->GetVar("ARDIA_DATA_DIR").value_or(""),
          environment->GetVar("XDG_DATA_HOME").value_or(""),
          environment->GetVar("HOME").value_or(""));
      if (data_dir && !data_dir->empty()) {
        if (!command->HasSwitch(kDataDirSwitch)) {
          command->AppendSwitchNative(kDataDirSwitch, *data_dir);
        }
        if (!command->HasSwitch(switches::kUserDataDir)) {
          command->AppendSwitchNative(
              switches::kUserDataDir,
              linux_app::ChromiumUserDataDirFor(*data_dir));
        }
        SetLinuxHandOffLaunch(*data_dir, launch_argv);
      }
      if (command->HasSwitch(kBackgroundSwitch)) {
        command->AppendSwitch("mute-audio");
        command->AppendSwitch("use-fake-device-for-media-stream");
      }
    }
  }
  if (!command->HasSwitch(kSwitchesSwitch)) {
    const auto value = environment->GetVar("ARDIA_SWITCHES");
    if (value && base::IsStringASCII(*value)) {
      command->AppendSwitchASCII(kSwitchesSwitch, *value);
    }
  }
  const auto hyprland = environment->GetVar("HYPRLAND_INSTANCE_SIGNATURE");
  if (hyprland && !hyprland->empty()) {
    if (!command->HasSwitch("ardia-hyprland-instance")) {
      command->AppendSwitchNative("ardia-hyprland-instance", *hyprland);
    }
    const auto runtime = environment->GetVar("XDG_RUNTIME_DIR");
    if (runtime && !command->HasSwitch("ardia-hyprland-runtime-dir")) {
      command->AppendSwitchNative("ardia-hyprland-runtime-dir", *runtime);
    }
  }
  MergeLinuxFeatures(command, kEnableFeaturesSwitch, kV8HighPriorityFeatures);
  MergeLinuxFeaturesUnlessListed(command, kEnableFeaturesSwitch,
                                 kCanvasDeferredFlushFeature,
                                 kDisableFeaturesSwitch);
  MergeLinuxFeatures(command, kDisableFeaturesSwitch, kApprovalDebuggingFeature);
  MergeLinuxFeaturesUnlessListed(command, kDisableFeaturesSwitch,
                                 kFrozenTabMemoryPollFeature,
                                 kEnableFeaturesSwitch);
  ardia::desktop_memory::Apply(
      command, [](base::CommandLine* line, std::string_view features) {
        MergeLinuxFeaturesUnlessListed(line, kDisableFeaturesSwitch, features,
                                       kEnableFeaturesSwitch);
      });
  if (!command->HasSwitch(switches::kDiskCacheSize)) {
    command->AppendSwitchASCII(switches::kDiskCacheSize,
                               kProfileDiskCacheBytes);
  }
  if (!command->HasSwitch("energy-saver-fps-limit")) {
    command->AppendSwitchASCII("energy-saver-fps-limit", "9001");
  }
  const bool isolated = command->HasSwitch(switches::kUserDataDir);
  ReadPackage(*environment, isolated);
  ReadCliEnvironment(*environment, isolated);
  ReadDesktopEnvironment(*environment);
  if (!command->HasSwitch("ardia-downloads-dir")) {
    const auto downloads =
        DownloadsDirectory(environment->GetVar("ARDIA_INSTANCE").value_or(""));
    if (downloads) {
      command->AppendSwitchNative("ardia-downloads-dir", *downloads);
    }
  }
}

bool BackgroundInstance() {
  return CommandLine().HasSwitch(kBackgroundSwitch);
}

std::optional<std::string> InstanceValue(std::string_view key) {
  const std::string name = "ardia-" + std::string(key);
  if (!CommandLine().HasSwitch(name)) {
    return std::nullopt;
  }
  return CommandLine().GetSwitchValueNative(name);
}

bool SignedForDistribution() {
  return true;
}

bool TestInstance() {
  return false;
}

std::optional<std::string> TestValue(std::string_view) {
  return std::nullopt;
}

bool TestFlag(std::string_view key) {
  return key == linux_cast::kTestProviderFlag &&
         linux_cast::TestSinkAllowed(!CommandLine().HasSwitch(switches::kProcessType),
                                     CommandLine().HasSwitch(linux_cast::kTestSinkSwitch),
                                     !CommandLine().GetSwitchValuePath(switches::kUserDataDir).empty());
}

bool Traced(std::string_view) {
  return false;
}

std::optional<bool> SwitchOverride(std::string_view name) {
  const auto entries = SwitchEntries();
  const auto found = entries.find(name);
  return found == entries.end() ? std::nullopt
                                : std::optional<bool>(found->second);
}

bool SwitchOn(std::string_view name) {
  return SwitchOverride(name).value_or(true);
}

void DecideTestGateAtStartup() {
  if (!CommandLine().HasSwitch(switches::kProcessType) &&
      (CommandLine().HasSwitch(kTestSwitch) ||
       CommandLine().HasSwitch(kTraceSwitch))) {
    LOG(WARNING) << "[ardiacore] test and trace switches ignored: "
                    "secure test mode is unavailable on Linux";
  }
}

base::FilePath LinuxConfigFolder(const base::FilePath& user_data_directory) {
  return user_data_directory.Append("config");
}

base::DictValue LinuxLaunchConfig(const base::FilePath& data_directory,
                                 const base::FilePath& user_data_directory) {
  base::DictValue instance;
  if (const auto downloads = InstanceValue("downloads-dir");
      downloads && !downloads->empty()) {
    instance.Set("downloadsDir", *downloads);
  }
  base::DictValue switches;
  for (const auto& [name, on] : SwitchEntries()) {
    switches.Set(name, on);
  }
  base::DictValue snapshot;
  snapshot.Set("dataDirectory", data_directory.empty()
                                    ? base::Value()
                                    : base::Value(data_directory.value()));
  snapshot.Set("configDirectory",
               LinuxConfigFolder(user_data_directory).value());
  snapshot.Set("background", BackgroundInstance());
  snapshot.Set("isolated", ExplicitUserDataDirectory(user_data_directory));
  snapshot.Set("testInstance", TestInstance());
  snapshot.Set("instance", std::move(instance));
  snapshot.Set("switches", std::move(switches));
  snapshot.Set("trace", base::ListValue());
  snapshot.Set("test", base::DictValue());
  return snapshot;
}

}
