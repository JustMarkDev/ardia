import itertools
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PATCHES = ROOT / 'patches'

FIXTURE = r"""
#include <cassert>
#include <cwchar>
#include <cwctype>
#include <iostream>
#include <map>
#include <string>
#include <vector>

using HANDLE = void*;
using DWORD = unsigned long;
constexpr int CSTR_EQUAL = 2;
constexpr int TRUE = 1;

int CompareStringOrdinal(const wchar_t* a, int a_size, const wchar_t* b, int b_size, int) {
  const std::wstring first(a, a_size), second(b, b_size);
  if (first.size() != second.size()) return 1;
  for (size_t i = 0; i < first.size(); ++i) {
    if (towlower(first[i]) != towlower(second[i])) return 1;
  }
  return CSTR_EQUAL;
}

std::map<std::wstring, std::wstring> g_environment;
bool g_app_beside_exe = true;

std::vector<std::wstring> TokenizeCommandLineToArray(const std::wstring& line) {
  std::vector<std::wstring> tokens(1);
  for (wchar_t c : line) {
    if (c == L' ') tokens.emplace_back();
    else tokens.back().push_back(c);
  }
  return tokens;
}

std::wstring ResolvedFolder(std::wstring path) {
  if (path == L"C:") return L"C:\\Scratch\\Chromium";
  return path.find(L'\\') == std::wstring::npos ? std::wstring() : path;
}
"""

INSTALL_STATIC = r"""
namespace install_static {
std::wstring GetEnvironmentString(const std::wstring& name) { return g_environment[name]; }
bool ReactNativeAppLibraryBesideExe() { return g_app_beside_exe; }
std::wstring g_profile;
std::wstring GetCrashDumpLocation() { return g_profile + L"\\Crashpad"; }
"""

CLIENT = r"""
}

struct ChromeCrashReporterClient {
  bool GetAlternativeCrashDumpLocation(std::wstring* crash_dir) {
    *crash_dir = install_static::GetEnvironmentString(L"BREAKPAD_DUMP_LOCATION");
    return !crash_dir->empty();
  }
  bool GetCrashDumpLocation(std::wstring* crash_dir);
};
"""

MAIN = r"""
int main() {
  using namespace install_static;
  std::string text;
  while (std::getline(std::cin, text)) {
    std::vector<std::wstring> fields(1);
    for (char c : text) {
      if (c == '\t') fields.emplace_back();
      else fields.back().push_back(c);
    }
    assert(fields.size() == 7);
    const bool set_by_policy = !fields[2].empty();
    const std::wstring policy = fields[2] == L"empty" ? std::wstring() : fields[2];
    g_environment[L"ARDIA_DATA_DIR"] = fields[3];
    g_environment[L"BREAKPAD_DUMP_LOCATION"] = fields[4];
    g_app_beside_exe = fields[5] == L"app";
    const ProfileChoice choice =
        ChooseProfile(set_by_policy ? policy : fields[1], set_by_policy,
                      GetEnvironmentString(L"ARDIA_DATA_DIR"), HostsReactNativeApp(fields[0]));
    if (choice.end_launch) {
      std::cout << "ended\n";
      continue;
    }
    g_profile = choice.folder.empty() ? fields[6] : choice.folder;
    std::wstring folder;
    assert(ChromeCrashReporterClient().GetCrashDumpLocation(&folder));
    std::cout << std::string(folder.begin(), folder.end()) << "\n";
  }
  return 0;
}
"""

EVERYDAY = 'C:\\Users\\me\\Ardia\\User Data'
SCRATCH = 'C:\\Scratch'
OTHER = 'C:\\Other'
OWN = SCRATCH + '\\Chromium'


def patched(patch, path):
    text = (PATCHES / patch).read_text()
    start = text.index(f'+++ b/{path}\n')
    end = text.find('\n--- a/', start)
    lines = text[start:end if end > 0 else None].splitlines()[1:]
    return '\n'.join(line[1:] for line in lines if line[:1] in ('+', ' '))


def function(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}', start) + 2]


def block(source, first, last):
    start = source.index(first)
    return source[start:source.index(last, start) + len(last)]


class WindowsCrashFolder(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            if 'CI' in os.environ:
                raise AssertionError('a C++ compiler is required for the crash folder fixture in CI')
            raise unittest.SkipTest('requires clang++ or c++')
        shell = patched('chromium-win-webui-user-data-dir.patch', 'chrome/install_static/user_data_dir.cc')
        cls.choice = patched('chromium-win-data-dir-picks-profile.patch', 'chrome/install_static/user_data_dir.cc')
        cls.client = patched('chromium-win-data-dir-picks-profile.patch', 'chrome/app/chrome_crash_reporter_client_win.cc')
        extracted = '\n'.join([
            FIXTURE,
            INSTALL_STATIC,
            function(shell, 'bool WithinOrSameFolder('),
            block(shell, 'constexpr wchar_t kBaseWhitespace[]', '};'),
            function(shell, 'std::wstring TrimmedLikeBase('),
            function(shell, 'size_t SwitchPrefixLength('),
            function(shell, 'std::wstring AsciiLower('),
            block(shell, 'struct LaunchSwitches {', '};'),
            function(shell, 'LaunchSwitches ParseLaunchSwitches('),
            function(cls.choice, 'std::wstring WithoutTrailingSlashes('),
            function(cls.choice, 'std::wstring ResolvedForComparison('),
            function(cls.choice, 'bool SameFolder('),
            function(cls.choice, 'bool HostsReactNativeApp('),
            block(cls.choice, 'struct ProfileChoice {', '};'),
            function(cls.choice, 'ProfileChoice ChooseProfile('),
            CLIENT,
            function(cls.client, 'bool ChromeCrashReporterClient::GetCrashDumpLocation('),
            MAIN,
        ])
        folder = tempfile.TemporaryDirectory(prefix='ardia-windows-crash-folder-')
        cls.addClassCleanup(folder.cleanup)
        source, binary = Path(folder.name) / 'fixture.cc', Path(folder.name) / 'fixture'
        source.write_text(extracted)
        built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', str(source), '-o', str(binary)],
                               capture_output=True, text=True)
        if built.returncode != 0:
            raise AssertionError(built.stdout + built.stderr)
        cls.fixture = subprocess.Popen([str(binary)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        cls.addClassCleanup(cls.fixture.communicate)

    def crash_folder(self, switches='', switched='', policy='', data_dir='', breakpad='', app=True):
        line = ' '.join(filter(None, ['Ardia.exe', switches]))
        fields = [line, switched, policy, data_dir, breakpad, 'app' if app else 'none', EVERYDAY]
        self.fixture.stdin.write('\t'.join(fields) + '\n')
        landed = self.fixture.stdout.readline().removesuffix('\n')
        self.assertNotEqual(landed, '', f'the fixture stopped at {fields}')
        return landed

    def test_an_app_launch_with_its_own_data_folder_crashes_into_it_or_ends(self):
        profiles = ['', EVERYDAY, OTHER]
        elsewhere = [EVERYDAY, 'C:\\', 'C:/']
        policies = ['', 'empty', *elsewhere, OWN, OWN + '\\', OWN.upper(), OWN.replace('\\', '/')]
        breakpads = ['', EVERYDAY + '\\Crashpad']
        for switched, policy, data_dir, breakpad in itertools.product(profiles, policies, [SCRATCH, SCRATCH + '\\'], breakpads):
            with self.subTest(switched=switched, policy=policy, data_dir=data_dir, breakpad=breakpad):
                landed = self.crash_folder(switched=switched, policy=policy, data_dir=data_dir, breakpad=breakpad)
                if policy in elsewhere:
                    self.assertEqual(landed, 'ended')
                else:
                    self.assertEqual(landed.replace('/', '\\').replace('\\\\', '\\').lower(), (OWN + '\\Crashpad').lower())

    def test_without_a_data_folder_crashes_go_to_the_profile_the_engine_opens(self):
        for breakpad in ('', OTHER):
            self.assertEqual(self.crash_folder(breakpad=breakpad), EVERYDAY + '\\Crashpad')
            self.assertEqual(self.crash_folder(switched=OTHER, breakpad=breakpad), OTHER + '\\Crashpad')
            self.assertEqual(self.crash_folder(policy=OTHER, breakpad=breakpad), OTHER + '\\Crashpad')

    def test_a_root_data_folder_never_leaves_the_switch_in_charge(self):
        self.assertEqual(self.crash_folder(switched=EVERYDAY, data_dir='\\'), '\\Chromium\\Crashpad')

    def test_launches_without_the_app_keep_chromiums_own_order(self):
        for switches in ('--headless', '--type=renderer', '--ardia-shell=webui'):
            with self.subTest(switches):
                self.assertEqual(self.crash_folder(switches, switched=OTHER, data_dir=SCRATCH, breakpad=EVERYDAY), OTHER + '\\Crashpad')
                self.assertEqual(self.crash_folder(switches, policy='empty', data_dir=SCRATCH), OWN + '\\Crashpad')
        self.assertEqual(self.crash_folder(switched=OTHER, data_dir=SCRATCH, breakpad=EVERYDAY, app=False), EVERYDAY)

    def test_the_engine_uses_the_choice_and_ends_the_launch_before_crashpad_starts(self):
        chosen = self.choice.index('ChooseProfile(user_data_dir, set_by_policy, data_dir, hosts_app);')
        ends = [found.start() for found in re.finditer(r'::TerminateProcess\(::GetCurrentProcess\(\), 1\);', self.choice)]
        self.assertEqual(len(ends), 3)
        for condition in ('if (choice.end_launch) {', 'if (!got_valid_directory && hosts_app && !data_dir.empty()) {', 'if (result->empty() && hosts_app) {'):
            self.assertGreater(self.choice.index(condition), chosen)
            self.assertRegex(self.choice, re.escape(condition) + r'\n\s+::TerminateProcess')
        self.assertIn('user_data_dir = choice.folder;', self.choice)


if __name__ == '__main__':
    unittest.main()
