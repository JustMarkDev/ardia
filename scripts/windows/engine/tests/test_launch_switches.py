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

  size_t SwitchCount(std::string_view name) const {
    const std::string bare = "--" + std::string(name);
    size_t count = 0;
    for (const std::string& arg : argv_) {
      if (arg == bare || arg.starts_with(bare + "=")) {
        ++count;
      }
    }
    return count;
  }

  void InitFromArguments(std::initializer_list<std::string_view> args) {
    switches_.clear();
    argv_.clear();
    for (auto arg : args) {
      if (arg == "--") {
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
}
"""


def function(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}', start) + 2]


class LaunchSwitches(unittest.TestCase):
    def test_both_windows_launch_paths_apply_disk_cache_size_cap(self):
        main = (WIN / 'main.cc').read_text()
        for signature in ('void AddLaunchSwitches(', 'void BeforeWebUIChromeMain('):
            startup = function(main, signature)
            self.assertIn('AddDiskCacheSizeSwitch(command_line);', startup)

    def test_disk_cache_size_defaults_to_512_mb_and_preserves_explicit_override(self):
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
            function(main, 'bool BrowserProcess('),
            function(main, 'void AddDiskCacheSizeSwitch('),
        ])

        with tempfile.TemporaryDirectory(prefix='ardia-windows-launch-switches-') as directory:
            cpp = Path(directory) / 'fixture.cc'
            binary = Path(directory) / 'fixture'
            cpp.write_text(FIXTURE + extracted + SCENARIOS)
            built = subprocess.run(
                [compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', str(cpp), '-o', str(binary)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
