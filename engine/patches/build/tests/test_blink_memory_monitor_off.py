from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-blink-memory-monitor-off.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
TARGET = 'third_party/blink/renderer/controller/blink_initializer.cc'
DESKTOP = ('IS_APPLE', 'IS_LINUX', 'IS_WIN')
KEPT_WATCHERS = ('CrashMemoryMetricsReporterImpl', 'MemorySaverController', 'OomInterventionImpl',
                 'UserLevelMemoryPressureSignalGenerator', 'PrivateMemoryFootprintProvider', 'MemoryUsageMonitor')
ANDROID_WATCHERS = tuple(watcher for watcher in KEPT_WATCHERS if watcher != 'OomInterventionImpl')

CHROMIUM_159_REGISTER_MEMORY_WATCHERS = r'''void BlinkInitializer::RegisterMemoryWatchers(Platform* platform) {
  scoped_refptr<base::SingleThreadTaskRunner> main_thread_task_runner =
      Thread::MainThread()->GetTaskRunner(MainThreadTaskRunnerRestricted());
  // Initialize CrashMemoryMetricsReporterImpl in order to assure that memory
  // allocation does not happen in OnOOMCallback.
  CrashMemoryMetricsReporterImpl::Instance();

#if BUILDFLAG(IS_ANDROID)
  // RenderProcessHostImpl initializes applied_priority_.visible to false
  // (!kLaunchingProcessIsBackgrounded) on Android and only sends
  // SetProcessState when visibility or priority changes from that initial
  // state.
  MemoryUsageMonitor::Instance().SetRendererVisible(false);

  // Initialize UserLevelMemoryPressureSignalGenerator so it starts monitoring.
  if (platform->IsUserLevelMemoryPressureSignalEnabled()) {
    UserLevelMemoryPressureSignalGenerator::Initialize(main_thread_task_runner);
  }
#endif
  MemorySaverController::Initialize();

#if BUILDFLAG(IS_LINUX) || BUILDFLAG(IS_CHROMEOS) || BUILDFLAG(IS_ANDROID) || \
    BUILDFLAG(IS_APPLE) || BUILDFLAG(IS_WIN)
  // Start reporting the highest private memory footprint after the first
  // navigation.
  HighestPmfReporter::Initialize(main_thread_task_runner);
#endif

#if BUILDFLAG(IS_ANDROID)
  // Initialize PrivateMemoryFootprintProvider to start providing the value
  // for the browser process.
  PrivateMemoryFootprintProvider::Initialize(main_thread_task_runner);
#endif
}
'''

HARNESS = r'''#include <cstdio>
#include <map>
#include <string>

#define BUILDFLAG(flag) (BUILDFLAG_##flag)

std::map<std::string, int> started;

namespace base {
struct SingleThreadTaskRunner {};
}
template <class T> struct scoped_refptr {
  T* value = nullptr;
};
struct MainThreadTaskRunnerRestricted {};
struct TaskRunnerSource {
  scoped_refptr<base::SingleThreadTaskRunner> GetTaskRunner(MainThreadTaskRunnerRestricted) { return {}; }
};
struct Thread {
  static TaskRunnerSource* MainThread() {
    static TaskRunnerSource source;
    return &source;
  }
};
struct Platform {
  bool IsUserLevelMemoryPressureSignalEnabled() { return true; }
};
struct CrashMemoryMetricsReporterImpl {
  static void Instance() { ++started["CrashMemoryMetricsReporterImpl"]; }
};
struct MemoryUsageMonitor {
  static MemoryUsageMonitor& Instance() {
    static MemoryUsageMonitor monitor;
    return monitor;
  }
  void SetRendererVisible(bool) { ++started["MemoryUsageMonitor"]; }
};
#define WATCHER(name) \
  struct name { \
    template <class... Args> static void Initialize(Args...) { ++started[#name]; } \
  };
WATCHER(UserLevelMemoryPressureSignalGenerator)
WATCHER(MemorySaverController)
WATCHER(HighestPmfReporter)
WATCHER(PrivateMemoryFootprintProvider)
struct BlinkInitializer {
  void RegisterMemoryWatchers(Platform* platform);
};

#include "register_memory_watchers.inc"

int main() {
  Platform platform;
  BlinkInitializer().RegisterMemoryWatchers(&platform);
  for (const auto& [name, count] : started) {
    std::printf("%s %d\n", name.c_str(), count);
  }
}
'''


def patch_text():
    return PATCH.read_text()


def file_sections(text):
    return re.findall(r'^--- a/(\S+)\n\+\+\+ b/(\S+)$', text, re.M)


def hunks(text):
    body = text.split('\n+++ ', 1)[1].split('\n', 1)[1]
    return [chunk.split('\n', 1)[1] for chunk in re.split(r'^(?=@@ )', body, flags=re.M) if chunk.startswith('@@ ')]


def side(hunk, keep):
    return ''.join(line[1:] + '\n' for line in hunk.splitlines() if line[:1] in (' ', keep))


def changed(text, sign):
    return [line[1:] for hunk in hunks(text) for line in hunk.splitlines() if line.startswith(sign)]


def patched_function(text):
    function = CHROMIUM_159_REGISTER_MEMORY_WATCHERS
    for hunk in hunks(text):
        before, after = side(hunk, '-'), side(hunk, '+')
        if 'MemorySaverController::Initialize();' in before:
            if function.count(before) != 1:
                raise AssertionError(f'{NAME} no longer matches Chromium 159 RegisterMemoryWatchers exactly once')
            function = function.replace(before, after)
    return function


def started_watchers(function, platform):
    flags = ('IS_ANDROID', 'IS_APPLE', 'IS_CHROMEOS', 'IS_LINUX', 'IS_WIN')
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        (root / 'register_memory_watchers.inc').write_text(function)
        (root / 'harness.cc').write_text(HARNESS)
        defines = [f'-DBUILDFLAG_{flag}={int(flag == platform)}' for flag in flags]
        subprocess.run(['clang++', '-std=c++20', *defines, '-o', str(root / 'harness'), str(root / 'harness.cc')],
                       check=True, capture_output=True, text=True)
        output = subprocess.run([str(root / 'harness')], check=True, capture_output=True, text=True).stdout
    return {name: int(count) for name, count in (line.split() for line in output.splitlines())}


class BlinkMemoryMonitorOffTest(unittest.TestCase):
    def test_series_applies_it_on_every_platform(self):
        lines = [raw.split() for raw in SERIES.read_text().splitlines() if NAME in raw.split()]
        self.assertEqual(lines, [['chromium', NAME]])

    def test_patch_changes_only_blink_initializer(self):
        self.assertEqual(file_sections(patch_text()), [(TARGET, TARGET)])

    def test_patch_drops_every_highest_pmf_reporter_reference(self):
        text = patch_text()
        removed = changed(text, '-')
        self.assertIn('  HighestPmfReporter::Initialize(main_thread_task_runner);', removed)
        self.assertIn('#include "third_party/blink/renderer/controller/highest_pmf_reporter.h"', removed)
        self.assertEqual(changed(text, '+'), [])
        for hunk in hunks(text):
            self.assertNotIn('HighestPmfReporter', side(hunk, '+'))
            self.assertNotIn('highest_pmf_reporter.h', side(hunk, '+'))

    def test_patch_keeps_oom_and_memory_pressure_watchers(self):
        removed = '\n'.join(changed(patch_text(), '-'))
        for watcher in KEPT_WATCHERS:
            self.assertNotIn(watcher, removed)

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_chromium_starts_the_reporter_on_every_desktop_platform(self):
        for platform in DESKTOP:
            with self.subTest(platform=platform):
                started = started_watchers(CHROMIUM_159_REGISTER_MEMORY_WATCHERS, platform)
                self.assertEqual(started.get('HighestPmfReporter'), 1)

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_patched_renderers_start_no_memory_ping_on_any_desktop_platform(self):
        function = patched_function(patch_text())
        for platform in DESKTOP:
            with self.subTest(platform=platform):
                started = started_watchers(function, platform)
                self.assertNotIn('HighestPmfReporter', started)
                self.assertEqual(started.get('CrashMemoryMetricsReporterImpl'), 1)
                self.assertEqual(started.get('MemorySaverController'), 1)

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_patched_android_keeps_its_memory_pressure_watchers(self):
        started = started_watchers(patched_function(patch_text()), 'IS_ANDROID')
        self.assertNotIn('HighestPmfReporter', started)
        for watcher in ANDROID_WATCHERS:
            self.assertEqual(started.get(watcher), 1, watcher)


if __name__ == '__main__':
    unittest.main()
