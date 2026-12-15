import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
WIN = ROOT / 'src/ardia/win'

FIXTURE = r"""
#include <cassert>
#include <initializer_list>
#include <map>
#include <string>
#include <string_view>
#include <vector>

#include "ardia/win/launch_features.h"

namespace base {
class CommandLine {
 public:
  bool HasSwitch(std::string_view name) const {
    return switches_.contains(std::string(name));
  }

  std::string GetSwitchValueASCII(std::string_view name) const {
    const auto found = switches_.find(std::string(name));
    return found == switches_.end() ? std::string() : found->second;
  }

  std::wstring GetSwitchValueNative(std::string_view name) const {
    const std::string value = GetSwitchValueASCII(name);
    return {value.begin(), value.end()};
  }

  void AppendSwitchASCII(std::string_view name, const std::string& value) {
    switches_[std::string(name)] = value;
    std::string argument = "--" + std::string(name);
    if (!value.empty()) {
      argument += "=" + value;
    }
    argv_.push_back(std::move(argument));
  }

  void RemoveSwitch(std::string_view name) {
    switches_.erase(std::string(name));
    const std::string bare = "--" + std::string(name);
    for (size_t i = 1; i < argv_.size();) {
      if (argv_[i] == bare || argv_[i].starts_with(bare + "=")) {
        argv_.erase(argv_.begin() + i);
      } else {
        ++i;
      }
    }
  }

  const std::vector<std::string>& argv() const { return argv_; }

  size_t SwitchCount(std::string_view name) const {
    const std::string bare = "--" + std::string(name);
    size_t count = 0;
    for (size_t i = 1; i < argv_.size(); ++i) {
      if (argv_[i] == bare || argv_[i].starts_with(bare + "=")) {
        ++count;
      }
    }
    return count;
  }

  void InitFromArguments(std::initializer_list<std::string_view> args) {
    switches_.clear();
    argv_ = {"ardia.exe"};
    for (auto arg : args) {
      if (arg == "--") {
        argv_.emplace_back("--");
        break;
      }
      if (arg.starts_with("--") && arg.size() > 2) {
        arg.remove_prefix(2);
        const size_t equals = arg.find('=');
        std::string name(arg.substr(0, equals));
        for (char& ch : name) {
          if (ch >= 'A' && ch <= 'Z') {
            ch += 'a' - 'A';
          }
        }
        const std::string value =
            equals == std::string_view::npos ? std::string() : std::string(arg.substr(equals + 1));
        AppendSwitchASCII(name, value);
      }
    }
  }

 private:
  std::map<std::string, std::string> switches_;
  std::vector<std::string> argv_;
};
}

namespace switches {
inline constexpr char kDiskCacheSize[] = "disk-cache-size";
inline constexpr char kDisableFeatures[] = "disable-features";
inline constexpr char kEnableFeatures[] = "enable-features";
inline constexpr char kProcessType[] = "type";
}

namespace ardia_win {
"""

SCENARIOS = r"""
}

int main() {
  using namespace ardia_win;
  base::CommandLine command_line;

  command_line.InitFromArguments({});
  assert(BrowserProcess(command_line));
  AddDiskCacheSizeSwitch(&command_line);
  AddDiskCacheSizeSwitch(&command_line);
  assert(command_line.HasSwitch(switches::kDiskCacheSize));
  assert(command_line.GetSwitchValueASCII(switches::kDiskCacheSize) == "536870912");
  assert(command_line.SwitchCount(switches::kDiskCacheSize) == 1);

  command_line.InitFromArguments({"--disk-cache-size=1048576"});
  AddDiskCacheSizeSwitch(&command_line);
  assert(command_line.HasSwitch(switches::kDiskCacheSize));
  assert(command_line.GetSwitchValueASCII(switches::kDiskCacheSize) == "1048576");
  assert(command_line.SwitchCount(switches::kDiskCacheSize) == 1);

  command_line.InitFromArguments({"--disk-cache-size=0"});
  AddDiskCacheSizeSwitch(&command_line);
  assert(command_line.HasSwitch(switches::kDiskCacheSize));
  assert(command_line.GetSwitchValueASCII(switches::kDiskCacheSize) == "0");
  assert(command_line.SwitchCount(switches::kDiskCacheSize) == 1);

  command_line.InitFromArguments({"--disk-cache-size"});
  AddDiskCacheSizeSwitch(&command_line);
  assert(command_line.HasSwitch(switches::kDiskCacheSize));
  assert(command_line.GetSwitchValueASCII(switches::kDiskCacheSize).empty());
  assert(command_line.SwitchCount(switches::kDiskCacheSize) == 1);

  command_line.InitFromArguments({"--DISK-CACHE-SIZE=2097152"});
  AddDiskCacheSizeSwitch(&command_line);
  assert(command_line.HasSwitch(switches::kDiskCacheSize));
  assert(command_line.GetSwitchValueASCII(switches::kDiskCacheSize) == "2097152");
  assert(command_line.SwitchCount(switches::kDiskCacheSize) == 1);

  command_line.InitFromArguments({"--", "--disk-cache-size=1048576"});
  AddDiskCacheSizeSwitch(&command_line);
  assert(command_line.HasSwitch(switches::kDiskCacheSize));
  assert(command_line.GetSwitchValueASCII(switches::kDiskCacheSize) == "536870912");
  assert(command_line.SwitchCount(switches::kDiskCacheSize) == 1);

  command_line.InitFromArguments({"--type=renderer"});
  assert(!BrowserProcess(command_line));

  command_line.InitFromArguments({});
  AddFeatures(&command_line, switches::kDisableFeatures,
              "CalculateNativeWinOcclusion,SettingsGlowupJourneys");
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
         "CalculateNativeWinOcclusion,SettingsGlowupJourneys,"
         "MemoryMeasurementInFreezingPolicy");
  assert(command_line.SwitchCount(switches::kDisableFeatures) == 1);

  for (const std::string_view enable_arg : {
           std::string_view("--enable-features=MemoryMeasurementInFreezingPolicy"),
           std::string_view("--enable-features=Example,MemoryMeasurementInFreezingPolicy:p/1"),
           std::string_view("--enable-features=MemoryMeasurementInFreezingPolicy<Trial"),
           std::string_view("--enable-features=MemoryMeasurementInFreezingPolicy <Trial"),
           std::string_view("--enable-features=MemoryMeasurementInFreezingPolicy.Group:p/1"),
           std::string_view("--enable-features=*MemoryMeasurementInFreezingPolicy"),
       }) {
    command_line.InitFromArguments({"--disable-features=HardwareMediaKeyHandling", enable_arg});
    AddFeatures(&command_line, switches::kDisableFeatures,
                "CalculateNativeWinOcclusion,SettingsGlowupJourneys");
    AddDefaultDisabledFeatures(&command_line,
                               ardia_win::launch_features::kFrozenTabMemoryPoll);
    AddFeatures(&command_line, switches::kEnableFeatures, "WebContentsDiscard");
    assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
           "HardwareMediaKeyHandling,CalculateNativeWinOcclusion,SettingsGlowupJourneys");
    assert(command_line.SwitchCount(switches::kDisableFeatures) == 1);
    assert(command_line.GetSwitchValueASCII(switches::kEnableFeatures)
               .find("MemoryMeasurementInFreezingPolicy") != std::string::npos);
    assert(command_line.SwitchCount(switches::kEnableFeatures) == 1);
  }

  command_line.InitFromArguments({"--enable-features=MemoryMeasurementInFreezingPolicyExtra"});
  AddFeatures(&command_line, switches::kDisableFeatures, "CalculateNativeWinOcclusion");
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
         "CalculateNativeWinOcclusion,MemoryMeasurementInFreezingPolicy");
  assert(command_line.SwitchCount(switches::kDisableFeatures) == 1);

  command_line.InitFromArguments({"--disable-features=MemoryMeasurementInFreezingPolicy<Trial"});
  AddFeatures(&command_line, switches::kDisableFeatures, "CalculateNativeWinOcclusion");
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
         "MemoryMeasurementInFreezingPolicy<Trial,CalculateNativeWinOcclusion");
  assert(command_line.SwitchCount(switches::kDisableFeatures) == 1);

  command_line.InitFromArguments({"--enable-features=MemoryMeasurementInFreezingPolicy"});
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  assert(!command_line.HasSwitch(switches::kDisableFeatures));
  assert(command_line.SwitchCount(switches::kDisableFeatures) == 0);

  command_line.InitFromArguments({
      "--enable-features=MemoryMeasurementInFreezingPolicy",
      "--enable-features=Example",
  });
  AddFeatures(&command_line, switches::kDisableFeatures, "CalculateNativeWinOcclusion");
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  AddFeatures(&command_line, switches::kEnableFeatures, "WebContentsDiscard");
  assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
         "CalculateNativeWinOcclusion");
  assert(command_line.GetSwitchValueASCII(switches::kEnableFeatures) ==
         "MemoryMeasurementInFreezingPolicy,Example,WebContentsDiscard");
  assert(command_line.SwitchCount(switches::kEnableFeatures) == 1);

  command_line.InitFromArguments({"--enable-features=* MemoryMeasurementInFreezingPolicy"});
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
         "MemoryMeasurementInFreezingPolicy");

  command_line.InitFromArguments({"--disable-features=MemoryMeasurementInFreezingPolicy <Trial"});
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
         "MemoryMeasurementInFreezingPolicy <Trial,MemoryMeasurementInFreezingPolicy");

  command_line.InitFromArguments({"--disable-features=\xC3\x89xample"});
  AddDefaultDisabledFeatures(&command_line,
                             ardia_win::launch_features::kFrozenTabMemoryPoll);
  assert(command_line.GetSwitchValueASCII(switches::kDisableFeatures) ==
         "MemoryMeasurementInFreezingPolicy");
}
"""


def function(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}', start) + 2]


class LaunchSwitches(unittest.TestCase):
    def test_both_windows_launch_paths_apply_disk_cache_size_cap_and_disable_frozen_memory_poll(self):
        main = (WIN / 'main.cc').read_text()
        for signature in ('void AddLaunchSwitches(', 'void BeforeWebUIChromeMain('):
            startup = function(main, signature)
            self.assertIn('AddDiskCacheSizeSwitch(command_line);', startup)
            self.assertRegex(
                startup,
                r'AddDefaultDisabledFeatures\(\s*command_line,\s*ardia_win::launch_features::kFrozenTabMemoryPoll\)',
            )

    def test_disk_cache_size_and_feature_switches_preserve_explicit_overrides(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            if 'CI' in os.environ:
                self.fail('a C++ compiler is required for the launch switches fixture in CI')
            self.skipTest('requires clang++ or c++')

        main = (WIN / 'main.cc').read_text()
        constant = re.search(r'^constexpr char kProfileDiskCacheBytes\[\]\s*=\s*"[^"]+";$', main, re.M)
        self.assertIsNotNone(constant, 'main.cc defines kProfileDiskCacheBytes')
        extracted = '\n'.join([
            constant.group(0),
            function(main, 'void AddFeatures('),
            function(main, 'void AddDefaultDisabledFeatures('),
            function(main, 'bool BrowserProcess('),
            function(main, 'void AddDiskCacheSizeSwitch('),
        ])

        with tempfile.TemporaryDirectory(prefix='ardia-windows-launch-switches-') as directory:
            cpp = Path(directory) / 'fixture.cc'
            binary = Path(directory) / 'fixture'
            cpp.write_text(FIXTURE + extracted + SCENARIOS)
            built = subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(ROOT / 'src'), str(cpp), '-o', str(binary)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
