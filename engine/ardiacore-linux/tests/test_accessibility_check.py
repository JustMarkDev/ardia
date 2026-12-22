import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest
from support import ROOT

PATCHES = ROOT.parent / 'patches'
NAME = 'chromium-linux-accessibility-check-never-blocks.patch'
SOURCE = 'ui/accessibility/platform/atk_util_auralinux.cc'

HARNESS = r'''#include <climits>
#include <cstdio>
#include <cstdlib>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#define USE_GIO 1
#define G_MAXINT INT_MAX
#define G_BUS_TYPE_SESSION 2
#define G_DBUS_CALL_FLAGS_NONE 0
#define G_DBUS_CONNECTION(object) reinterpret_cast<GDBusConnection*>(object)
#define G_VARIANT_TYPE(text) (text)
#define G_VARIANT_TYPE_BOOLEAN "b"

using gpointer = void*;
struct GObject {};
struct GDBusConnection {};
struct GVariant { std::string type; bool value = false; };
struct GAsyncResult { bool works = false; GVariant* reply = nullptr; };
using Ready = void (*)(GObject*, GAsyncResult*, gpointer);

static GDBusConnection g_connection;
static int g_refs = 0, g_variants = 0, g_bridges = 0, g_blocked = 0, g_limit = 0;
static Ready g_bus_waiting = nullptr, g_call_waiting = nullptr;
static std::optional<bool> g_environment, g_setting;

GVariant* Made(const char* type, bool value) { ++g_variants; return new GVariant{type, value}; }
void g_variant_unref(GVariant* variant) { --g_variants; delete variant; }
GVariant* g_variant_new(const char*, const char*, const char*) { return nullptr; }
void g_variant_get(GVariant* reply, const char*, GVariant** out) { *out = Made(reply->type.c_str(), reply->value); }
bool g_variant_is_of_type(GVariant* variant, const char* type) { return variant->type == type; }
bool g_variant_get_boolean(GVariant* variant) { return variant->value; }
void g_object_unref(GDBusConnection*) { --g_refs; }
void g_bus_get(int, void*, Ready ready, gpointer) {
  if (g_bus_waiting || g_call_waiting) { std::puts("a second question was asked while one was open"); std::exit(1); }
  g_bus_waiting = ready;
}
GDBusConnection* g_bus_get_finish(GAsyncResult* found, void*) {
  if (!found->works) return nullptr;
  ++g_refs;
  return &g_connection;
}
void g_dbus_connection_call(GDBusConnection*, const char* name, const char*, const char*, const char*, GVariant*,
                            const char*, int, int timeout, void*, Ready ready, gpointer) {
  if (std::string(name) != "org.a11y.Bus") std::exit(2);
  g_limit = timeout;
  g_call_waiting = ready;
}
GVariant* g_dbus_connection_call_finish(GDBusConnection*, GAsyncResult* replied, void*) { return replied->reply; }
GDBusConnection* g_bus_get_sync(int, void*, void*) { ++g_blocked; ++g_refs; return &g_connection; }
GVariant* g_dbus_connection_call_sync(GDBusConnection*, const char*, const char*, const char*, const char*, GVariant*,
                                      const char*, int, int, void*, void*) { ++g_blocked; return nullptr; }

struct Settings { bool value; };
namespace ui {
struct SettingsHolder {
  std::optional<Settings> settings;
  explicit operator bool() const { return settings.has_value(); }
  operator Settings() const { return *settings; }
};
SettingsHolder GSettingsNew(const char*) {
  return g_setting ? SettingsHolder{Settings{*g_setting}} : SettingsHolder{};
}
}
bool g_settings_get_boolean(const Settings& settings, const char*) { return settings.value; }
int atk_util_auralinux_get_type() { return 1; }
int g_type_class_ref(int type) { return type; }
void g_type_class_unref(int) {}

class AtkUtilAuraLinux {
 public:
  static AtkUtilAuraLinux* GetInstance() { return instance; }
  static AtkUtilAuraLinux* instance;
  void InitializeAsync();
  bool on() const { return initialized_; }

 private:
  std::optional<bool> AccessibilityFromEnvironment() { return g_environment; }
  void Answer(std::optional<bool> enabled);
  void PlatformInitializeAsync() { ++g_bridges; }
  bool initialized_ = false;
  bool asking_ = false;
};
AtkUtilAuraLinux* AtkUtilAuraLinux::instance = nullptr;

@PATCHED@

enum Event { kAsk, kBusFound, kBusMissing, kOn, kOff, kError, kOddReply, kEvents };
static const char* kNames[] = {"ask", "bus found", "bus missing", "on", "off", "error", "odd reply"};

void Fail(const char* what, const std::vector<int>& trace) {
  std::printf("%s after:", what);
  for (int event : trace) std::printf(" [%s]", kNames[event]);
  std::puts("");
  std::exit(1);
}

void Play(const std::vector<int>& trace) {
  g_bus_waiting = g_call_waiting = nullptr;
  g_refs = g_variants = g_bridges = g_blocked = g_limit = 0;
  AtkUtilAuraLinux util;
  AtkUtilAuraLinux::instance = &util;
  bool should_be_on = false;
  for (int event : trace) {
    if (event == kAsk) {
      const bool was_open = g_bus_waiting || g_call_waiting;
      util.InitializeAsync();
      should_be_on |= g_environment.value_or(false);
      if (!g_environment && !should_be_on && !was_open && !g_bus_waiting) Fail("nothing was asked", trace);
    } else if (event == kBusFound || event == kBusMissing) {
      if (!g_bus_waiting) return;
      const Ready ready = std::exchange(g_bus_waiting, nullptr);
      GAsyncResult result{event == kBusFound};
      ready(nullptr, &result, nullptr);
      if (event == kBusMissing) should_be_on |= g_setting.value_or(false);
      else if (g_limit != G_MAXINT) Fail("the question gives up before a late answer", trace);
    } else {
      if (!g_call_waiting) return;
      const Ready ready = std::exchange(g_call_waiting, nullptr);
      GAsyncResult result;
      if (event != kError) result.reply = Made(event == kOddReply ? "s" : "b", event == kOn);
      ready(reinterpret_cast<GObject*>(&g_connection), &result, nullptr);
      should_be_on |= event == kOn || ((event == kError || event == kOddReply) && g_setting.value_or(false));
    }
    if (g_blocked) Fail("the UI thread waited for D-Bus", trace);
    if (util.on() != should_be_on) Fail(should_be_on ? "accessibility stayed off" : "accessibility turned on", trace);
    if (g_bridges != (should_be_on ? 1 : 0)) Fail("the bridge didn't start exactly once", trace);
    if (g_refs || g_variants) Fail("something leaked", trace);
  }
}

int main() {
  const std::optional<bool> answers[] = {std::nullopt, false, true};
  long played = 0;
  for (auto environment : answers) {
    for (auto setting : answers) {
      g_environment = environment;
      g_setting = setting;
      long runs = 1;
      for (int length = 1; length <= 6; ++length) {
        runs *= kEvents;
        for (long run = 0; run < runs; ++run) {
          std::vector<int> trace;
          for (long rest = run, i = 0; i < length; ++i, rest /= kEvents) trace.push_back(rest % kEvents);
          Play(trace);
          ++played;
        }
      }
    }
  }
  std::printf("played %ld runs\n", played);
}
'''


def patched_functions(text):
    section = text.split(f'+++ b/{SOURCE}\n', 1)[1].split('\n--- a/', 1)[0]
    after = '\n'.join(line[1:] for line in section.split('\n') if line[:1] in ('+', ' ') and not line.startswith('+++'))
    found = re.search(r'^void AtkUtilAuraLinux::InitializeAsync\(\) \{.*?g_type_class_unref\([^\n]*', after, re.S | re.M)
    if 'PlatformInitializeAsync' in after:
        raise AssertionError('the patch starts the bridge somewhere this test never runs')
    return found.group(0) + '\n  PlatformInitializeAsync();\n}\n'


class AccessibilityCheckTest(unittest.TestCase):
    def play(self, functions):
        compiler = shutil.which('clang++') or shutil.which('g++')
        if not compiler:
            self.skipTest('no C++ compiler')
        with tempfile.TemporaryDirectory() as folder:
            source = pathlib.Path(folder) / 'check.cc'
            source.write_text(HARNESS.replace('@PATCHED@', functions))
            program = pathlib.Path(folder) / 'check'
            subprocess.run([compiler, '-std=c++20', '-O1', '-o', str(program), str(source)], check=True)
            return subprocess.run([str(program)], capture_output=True, text=True, timeout=60)

    def setUp(self):
        self.functions = patched_functions((PATCHES / NAME).read_text())

    def test_no_order_of_answers_blocks_the_app_or_loses_a_late_yes(self):
        played = self.play(self.functions)
        self.assertEqual(played.returncode, 0, played.stdout)
        self.assertIn('played', played.stdout)

    def test_the_check_notices_a_time_limit_and_a_blocking_call(self):
        limited = self.play(self.functions.replace('G_MAXINT', '500'))
        self.assertIn('gives up before a late answer', limited.stdout)
        blocking = self.play(self.functions.replace(
            '  asking_ = true;\n', '  asking_ = true;\n  g_object_unref(g_bus_get_sync(G_BUS_TYPE_SESSION, nullptr, nullptr));\n'))
        self.assertIn('the UI thread waited for D-Bus', blocking.stdout)

    def test_the_series_applies_it_on_linux_only(self):
        steps = [line.split() for line in (PATCHES / 'series').read_text().splitlines()]
        self.assertEqual([step for step in steps if NAME in step], [['chromium', NAME, 'linux']])


if __name__ == '__main__':
    unittest.main()
