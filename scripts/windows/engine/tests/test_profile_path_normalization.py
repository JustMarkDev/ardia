import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
WIN = ROOT / 'src/ardia/win'

FIXTURE = r"""
#include <cassert>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

namespace base {
class FilePath {
 public:
  explicit FilePath(std::string value = {}) : value_(std::move(value)) {}

  static FilePath FromUTF8Unsafe(std::string_view value) {
    return FilePath(std::string(value));
  }

  bool IsAbsolute() const {
    if (value_.size() >= 3 &&
        ((value_[0] >= 'A' && value_[0] <= 'Z') || (value_[0] >= 'a' && value_[0] <= 'z')) &&
        value_[1] == ':' && (value_[2] == '\\' || value_[2] == '/')) {
      return true;
    }
    return value_.starts_with("\\\\") || value_.starts_with("/");
  }

  FilePath BaseName() const {
    std::string_view trimmed(value_);
    while (trimmed.size() > 1 && (trimmed.back() == '\\' || trimmed.back() == '/')) {
      trimmed.remove_suffix(1);
    }
    const size_t sep = trimmed.find_last_of("\\/");
    if (sep == std::string_view::npos) {
      return FilePath(std::string(trimmed));
    }
    return FilePath(std::string(trimmed.substr(sep + 1)));
  }

  std::string AsUTF8Unsafe() const { return value_; }

 private:
  std::string value_;
};
}

namespace ardia_win {

struct ProfileName {
  std::string directory;
  bool off_the_record = false;
};

"""

BRIDGE = r"""
ProfileName ParseProfileName(std::string_view name) {
  ProfileName parsed;
  std::string_view original = name;
  if (const size_t at = name.find('@'); at != std::string_view::npos) {
    parsed.off_the_record = true;
    original = name.substr(at + 1);
  }
  if (std::optional<std::string> dir = ProfileDirectory(original)) {
    parsed.directory = std::move(*dir);
  }
  return parsed;
}

std::string NameOfProfilePath(const base::FilePath& path) {
  const std::string base_name = path.BaseName().AsUTF8Unsafe();
  if (base_name.empty() || base_name == "Default") {
    return std::string();
  }
  return DecodedProfileDirectory(base_name);
}
"""

SCENARIOS = r"""
}

int main() {
  using ardia_win::CanonicalProfileNameFromPath;
  using ardia_win::ResolveEngineCallProfile;
  using base::FilePath;

  const auto check = [](const char* path) {
    return CanonicalProfileNameFromPath(FilePath::FromUTF8Unsafe(path));
  };

  assert(check("C:\\Data\\Default") == std::optional<std::string>(""));
  assert(check("C:\\Data\\Ardia a") == std::optional<std::string>("a"));
  assert(check("C:\\Data\\Ardia _57ork") == std::optional<std::string>("Work"));
  assert(check("C:\\Data\\Ardia my-profile-1") == std::optional<std::string>("my-profile-1"));
  assert(check("C:/Data/Ardia _57ork") == std::optional<std::string>("Work"));

  assert(!check("C:\\Data\\Ardia _61").has_value());
  assert(!check("C:\\Data\\Ardia _30").has_value());
  assert(!check("C:\\Data\\Ardia _2d").has_value());
  assert(!check("C:\\Data\\Ardia Work").has_value());
  assert(!check("C:\\Data\\Ardia _5A").has_value());
  assert(!check("C:\\Data\\Ardia ").has_value());
  assert(!check("C:\\Data\\Ardia _40work").has_value());
  assert(!check("C:\\Data\\Ardia _zz").has_value());
  assert(!check("C:\\Data\\Profile Work").has_value());
  assert(!check("relative\\Ardia a").has_value());

  assert(ResolveEngineCallProfile("") == std::optional<std::string>(""));
  assert(ResolveEngineCallProfile("Work") == std::optional<std::string>("Work"));
  assert(ResolveEngineCallProfile("Work/Home") == std::optional<std::string>("Work/Home"));
  assert(ResolveEngineCallProfile("C:\\Data\\Default") == std::optional<std::string>(""));
  assert(ResolveEngineCallProfile("C:\\Data\\Ardia _57ork") == std::optional<std::string>("Work"));
  assert(!ResolveEngineCallProfile("C:\\Data\\Ardia _61").has_value());
  assert(!ResolveEngineCallProfile("C:\\Data\\Ardia Work").has_value());
  assert(!ResolveEngineCallProfile("C:\\Data\\Profile Work").has_value());
  assert(!ResolveEngineCallProfile("\\\\server\\share\\Ardia _61").has_value());
  return 0;
}
"""


def function(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}', start) + 2]


class WindowsProfilePathNormalization(unittest.TestCase):
    def test_canonical_windows_profile_directory_encoding(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            if 'CI' in os.environ:
                self.fail('a C++ compiler is required for the profile path fixture in CI')
            self.skipTest('requires clang++ or c++')

        profiles = (WIN / 'profiles.cc').read_text()
        api = (WIN / 'api.cc').read_text()
        constants = profiles[profiles.index('constexpr char kDirectoryPrefix[]'):profiles.index('bool KeptAsIs(')]
        extracted = '\n'.join([
            constants,
            function(profiles, 'bool KeptAsIs('),
            function(profiles, 'int HexValue('),
            function(profiles, 'std::optional<std::string> ProfileDirectory('),
            function(profiles, 'std::optional<std::string> UnescapedDirectory('),
            function(profiles, 'std::string DecodedProfileDirectory('),
            BRIDGE,
            function(api, 'std::optional<std::string> CanonicalProfileNameFromPath('),
            function(api, 'std::optional<std::string> ResolveEngineCallProfile('),
        ])
        engine_call = function(api, 'void ARDIA_CALL EngineCall(')
        self.assertIn('ResolveEngineCallProfile(', engine_call)
        self.assertIn('app_reply->SendDict(Error("unknown profile"))', engine_call)

        with tempfile.TemporaryDirectory(prefix='ardia-windows-profile-path-') as directory:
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


if __name__ == '__main__':
    unittest.main()
