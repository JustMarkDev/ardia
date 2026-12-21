import pathlib
import re
import tempfile
import unittest

from support import VALUES, compile_and_run, method as extract, ROOT

APP_HOST = (ROOT / 'src/ardia/linux/ac_linux_app_host.cc').read_text()
SHUTDOWN_PATHS = ('  void StopLibrary() {', '  void FailStart(const std::string& reason) {', '  void CommitQuit(bool restart) {',
                  '  void WatchCommittedQuit(bool restart) {', '  void CheckCommittedQuit() {',
                  '  void StopWatchingCommittedQuit() {')

HARNESS = r'''#include <cassert>
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>
#include "base/values.h"
#include "ardia/desktop/ac_desktop_quit_stall.h"

#define FROM_HERE 0
struct NullLog {
  template <class T> NullLog& operator<<(const T&) { return *this; }
};
#define LOG(severity) NullLog()

enum class KeepAliveOrigin { APP_CONTROLLER, REMOTE_DEBUGGING };
enum class KeepAliveRestartOption { DISABLED };
int live_keep_alives = 0;
struct ScopedKeepAlive {
  ScopedKeepAlive(KeepAliveOrigin, KeepAliveRestartOption) { ++live_keep_alives; }
  ~ScopedKeepAlive() { --live_keep_alives; }
};

std::unique_ptr<ScopedKeepAlive> remote_debugging_keep_alive;
struct ChromeDevToolsManagerDelegate {
  static void AllowBrowserToClose() { remote_debugging_keep_alive.reset(); }
};

std::vector<std::string> engine_calls;
void (*g_ardia_linux_before_shutdown)() = nullptr;
namespace chrome {
void AttemptRestart() { engine_calls.push_back("restart"); }
void CloseAllBrowsersAndQuit() {
  engine_calls.push_back(remote_debugging_keep_alive ? "quit-held-by-devtools" : "quit");
}
void CloseBrowsersIgnoringUnload() {
  if (g_ardia_linux_before_shutdown) g_ardia_linux_before_shutdown();
}
void ExitIgnoreUnloadHandlers() {
  engine_calls.push_back("exit-ignoring-unload");
  CloseBrowsersIgnoringUnload();
}
void RelaunchIgnoreUnloadHandlers() {
  engine_calls.push_back("relaunch-ignoring-unload");
  CloseBrowsersIgnoringUnload();
}
}

ardia::desktop::CommittedQuitState committed_quit_state;
bool linux_asks_about_downloads = true;
int blocking_downloads = 0;
std::vector<bool> watch_reads_asked;
int live_watches = 0;
namespace ardia {
bool LinuxQuitAsksAboutDownloads() { return linux_asks_about_downloads; }
}
namespace ardia::desktop {
struct CommittedQuitWatch {
  CommittedQuitWatch() { ++live_watches; }
  ~CommittedQuitWatch() { --live_watches; }
  CommittedQuitState Read(bool host_asks_about_downloads) const {
    watch_reads_asked.push_back(host_asks_about_downloads);
    CommittedQuitState state = committed_quit_state;
    state.dialog_waiting = state.dialog_waiting ||
                           NativeDownloadsPromptMayWait(host_asks_about_downloads, blocking_downloads);
    return state;
  }
};
}

int64_t now_ms = 0;
namespace base {
inline std::function<void()> BindOnce(void (*fn)()) { return fn; }
template <class T> std::function<void()> BindOnce(void (T::*fn)(), T* self) {
  return [fn, self] { if (self) (self->*fn)(); };
}
template <class T> std::function<void()> BindRepeating(void (T::*fn)(), T* self) {
  return [fn, self] { if (self) (self->*fn)(); };
}
struct TimeDelta {
  int64_t ms = 0;
  int64_t InMilliseconds() const { return ms; }
};
inline TimeDelta Milliseconds(int64_t ms) { return {ms}; }
struct TimeTicks {
  int64_t ms = 0;
  static TimeTicks Now() { return {now_ms}; }
  TimeDelta operator-(const TimeTicks& other) const { return {ms - other.ms}; }
};
struct RepeatingTimer {
  bool running = false;
  int64_t every_ms = 0;
  std::function<void()> task;
  void Start(int, TimeDelta delay, std::function<void()> fired) {
    running = true;
    every_ms = delay.ms;
    task = std::move(fired);
  }
  void Stop() { running = false; }
  void Fire() { if (running) task(); }
};
struct SingleThreadTaskRunner {
  std::vector<std::function<void()>> posted;
  void PostTask(int, std::function<void()> task) { posted.push_back(std::move(task)); }
  void RunAll() {
    auto tasks = std::move(posted);
    for (auto& task : tasks) task();
  }
};
}

struct Lifecycle {
  int stops_begun = 0;
  int stops_finished = 0;
  bool BeginStop() { ++stops_begun; return true; }
  void FinishStop() { ++stops_finished; }
};
Lifecycle& TheLifecycle() { static Lifecycle lifecycle; return lifecycle; }

struct WaylandHooks {};
void InstallWaylandHooks(WaylandHooks) {}
int extension_install_prompt_uninstalls = 0;
namespace ardia::desktop {
void UninstallDesktopExtensionInstallPrompt() { ++extension_install_prompt_uninstalls; }
}
void ac_engine_set_event_sink(void*, void*) {}
class BrowserWindowInterface;
bool (*g_ardia_linux_defer_quit)() = nullptr;
bool (*g_ardia_linux_automation_window)(const BrowserWindowInterface*) = nullptr;
namespace content { class WebContents; }
int (*g_ardia_linux_tab_shown)(content::WebContents*) = nullptr;
bool (*g_ardia_show_tab_for_extension)(content::WebContents*, void*) = nullptr;
bool (*g_ardia_linux_present_companion)(BrowserWindowInterface*, bool) = nullptr;
bool PresentsEveryPage(BrowserWindowInterface*, bool) { return true; }

struct Stoppable { void Stop() {} void StopAll() {} void Clear() {} };
template <class T> struct WeakFactory {
  T* self;
  T* GetWeakPtr() { return self; }
  void InvalidateWeakPtrs() { self = nullptr; }
};
int app_stops = 0;
void AppStop() { ++app_stops; }

struct LinuxAppHost {
  bool library_stopped_ = false;
  bool quit_committed_ = false;
  std::optional<uint64_t> restart_attempt_ = 3;
  int closing_all_browsers_subscription_ = 1;
  bool page_shortcuts_watched_ = true;
  Stoppable terminate_check_timer_;
  ardia::desktop::CommittedQuitStall committed_quit_stall_;
  std::unique_ptr<ardia::desktop::CommittedQuitWatch> committed_quit_watch_;
  base::RepeatingTimer committed_quit_timer_;
  base::TimeTicks committed_quit_checked_;
  bool committed_quit_restarts_ = false;
  Stoppable fd_watches_;
  Stoppable page_notices_;
  Stoppable wanted_keyboard_pages_;
  std::optional<uint64_t> pending_terminate_attempt_ = 7;
  std::unique_ptr<int> page_watch_ = std::make_unique<int>(1);
  std::vector<int> app_attached_pages_ = {1};
  void (*stop_fn_)() = &AppStop;
  void* event_sink_ = this;
  void* event_sink_context_ = this;
  void* question_handler_ = this;
  void* question_handler_context_ = this;
  void* display_dispatch_ = this;
  void* display_dispatch_context_ = this;
  base::SingleThreadTaskRunner* ui_task_runner_ = nullptr;
  std::unique_ptr<ScopedKeepAlive> keep_alive_ = std::make_unique<ScopedKeepAlive>(
      KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
  WeakFactory<LinuxAppHost> weak_factory_{this};
  std::vector<std::string> bridge_events;

  void WatchPageShortcuts(bool watch) { page_shortcuts_watched_ = watch; }
  void CallIntoApp(void (*fn)()) { fn(); }
  void DetachAllWindows() {}
  void StopWatchingBrowsers() {}
  static bool PrepareX11Relaunch() { return false; }
  void Emit(std::string_view topic, base::DictValue payload) {
    assert(topic == "bridge");
    bridge_events.push_back(*payload.FindString("event"));
  }

SHUTDOWN_METHODS
};

LinuxAppHost* stopping_host = nullptr;
void StopHostBeforeShutdown() { stopping_host->StopLibrary(); }

constexpr int kTicksToBound =
    static_cast<int>(ardia::desktop::kCommittedQuitStallLimitMs / ardia::desktop::kCommittedQuitStallCheckMs);

void Tick(LinuxAppHost& host, int ticks) {
  for (int tick = 0; tick < ticks; ++tick) {
    now_ms += host.committed_quit_timer_.every_ms;
    host.committed_quit_timer_.Fire();
  }
}

void LaunchedWithRemoteDebugging() {
  remote_debugging_keep_alive = std::make_unique<ScopedKeepAlive>(
      KeepAliveOrigin::REMOTE_DEBUGGING, KeepAliveRestartOption::DISABLED);
  engine_calls.clear();
}

int main() {
  {
    LaunchedWithRemoteDebugging();
    LinuxAppHost host;
    assert(live_keep_alives == 2);
    g_ardia_linux_present_companion = &PresentsEveryPage;
    host.StopLibrary();
    assert(app_stops == 1 && host.library_stopped_ && host.quit_committed_);
    assert(!g_ardia_linux_present_companion);
    assert(extension_install_prompt_uninstalls == 1);
    assert(!host.keep_alive_ && !remote_debugging_keep_alive && live_keep_alives == 0);
    LaunchedWithRemoteDebugging();
    host.StopLibrary();
    assert(app_stops == 1 && remote_debugging_keep_alive && live_keep_alives == 1);
    remote_debugging_keep_alive.reset();
  }
  {
    LaunchedWithRemoteDebugging();
    LinuxAppHost host;
    g_ardia_linux_present_companion = &PresentsEveryPage;
    host.FailStart("library missing");
    assert(extension_install_prompt_uninstalls == 2);
    assert(!g_ardia_linux_present_companion);
    assert(!host.keep_alive_ && !remote_debugging_keep_alive && live_keep_alives == 0);
  }
  {
    LaunchedWithRemoteDebugging();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    host.FailStart("refused");
    runner.RunAll();
    assert(engine_calls == std::vector<std::string>{"quit"} && live_keep_alives == 0);
  }
  {
    LaunchedWithRemoteDebugging();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    host.CommitQuit(false);
    assert(host.bridge_events == std::vector<std::string>{"willShutDown"});
    runner.RunAll();
    assert(engine_calls == std::vector<std::string>{"quit"} && live_keep_alives == 0);
  }
  {
    LaunchedWithRemoteDebugging();
    LinuxAppHost host;
    host.CommitQuit(false);
    assert(!host.keep_alive_ && !remote_debugging_keep_alive && live_keep_alives == 0);
    assert(!host.committed_quit_timer_.running);
  }
  {
    engine_calls.clear();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    stopping_host = &host;
    g_ardia_linux_before_shutdown = &StopHostBeforeShutdown;
    committed_quit_state = {.dialog_waiting = false, .open = 3};
    const int stops = app_stops;
    host.CommitQuit(false);
    runner.RunAll();
    assert(host.committed_quit_timer_.running);
    assert(host.committed_quit_timer_.every_ms == ardia::desktop::kCommittedQuitStallCheckMs);
    assert(engine_calls == std::vector<std::string>{"quit"});
    Tick(host, kTicksToBound - 1);
    assert(engine_calls == std::vector<std::string>{"quit"} && app_stops == stops && !host.library_stopped_);
    Tick(host, 1);
    assert((engine_calls == std::vector<std::string>{"quit", "exit-ignoring-unload"}));
    assert(app_stops == stops + 1 && host.library_stopped_ && TheLifecycle().stops_finished > 0);
    assert(!host.committed_quit_timer_.running && !g_ardia_linux_before_shutdown);
    Tick(host, kTicksToBound * 4);
    assert(engine_calls.size() == 2 && app_stops == stops + 1);
  }
  {
    engine_calls.clear();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    stopping_host = &host;
    g_ardia_linux_before_shutdown = &StopHostBeforeShutdown;
    committed_quit_state = {.dialog_waiting = false, .open = 4};
    const int stops = app_stops;
    host.CommitQuit(false);
    runner.RunAll();
    Tick(host, kTicksToBound - 2);
    committed_quit_state.dialog_waiting = true;
    Tick(host, 60 * 60 * 4);
    assert(engine_calls == std::vector<std::string>{"quit"} && app_stops == stops);
    assert(host.committed_quit_timer_.running && !host.library_stopped_);
    committed_quit_state.dialog_waiting = false;
    Tick(host, kTicksToBound - 1);
    assert(engine_calls == std::vector<std::string>{"quit"} && app_stops == stops);
    Tick(host, 1);
    assert((engine_calls == std::vector<std::string>{"quit", "exit-ignoring-unload"}));
    assert(app_stops == stops + 1 && host.library_stopped_);
  }
  {
    engine_calls.clear();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    stopping_host = &host;
    g_ardia_linux_before_shutdown = &StopHostBeforeShutdown;
    committed_quit_state = {.dialog_waiting = false, .open = 9};
    host.CommitQuit(true);
    runner.RunAll();
    for (uint64_t open = 9; open > 1; --open) {
      committed_quit_state.open = open;
      Tick(host, kTicksToBound - 1);
    }
    assert(engine_calls == std::vector<std::string>{"restart"});
    Tick(host, kTicksToBound);
    assert((engine_calls == std::vector<std::string>{"restart", "relaunch-ignoring-unload"}));
    assert(host.library_stopped_);
  }
  {
    engine_calls.clear();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    g_ardia_linux_before_shutdown = nullptr;
    committed_quit_state = {.dialog_waiting = false, .open = 2};
    host.CommitQuit(false);
    runner.RunAll();
    Tick(host, 3);
    assert(live_watches == 1);
    host.StopLibrary();
    assert(!host.committed_quit_timer_.running && live_watches == 0);
    Tick(host, kTicksToBound * 2);
    assert(engine_calls == std::vector<std::string>{"quit"});
  }
  {
    engine_calls.clear();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    stopping_host = &host;
    g_ardia_linux_before_shutdown = &StopHostBeforeShutdown;
    committed_quit_state = {.dialog_waiting = false, .open = 31, .answered = 0};
    host.CommitQuit(false);
    runner.RunAll();
    for (int tab = 0; tab < 30; ++tab) {
      Tick(host, 2);
      ++committed_quit_state.answered;
    }
    Tick(host, 1);
    assert(engine_calls == std::vector<std::string>{"quit"} && !host.library_stopped_);
    Tick(host, kTicksToBound - 1);
    assert(engine_calls == std::vector<std::string>{"quit"});
    Tick(host, 1);
    assert((engine_calls == std::vector<std::string>{"quit", "exit-ignoring-unload"}));
    assert(host.library_stopped_ && live_watches == 0);
  }
  {
    engine_calls.clear();
    watch_reads_asked.clear();
    base::SingleThreadTaskRunner runner;
    LinuxAppHost host;
    host.ui_task_runner_ = &runner;
    stopping_host = &host;
    g_ardia_linux_before_shutdown = &StopHostBeforeShutdown;
    committed_quit_state = {.dialog_waiting = false, .open = 2, .answered = 0};
    linux_asks_about_downloads = false;
    blocking_downloads = 2;
    host.CommitQuit(false);
    runner.RunAll();
    Tick(host, 60 * 60 * 4);
    assert(engine_calls == std::vector<std::string>{"quit"} && !host.library_stopped_);
    assert(!watch_reads_asked.empty());
    for (bool asked : watch_reads_asked) assert(!asked);
    blocking_downloads = 0;
    Tick(host, kTicksToBound);
    assert((engine_calls == std::vector<std::string>{"quit", "exit-ignoring-unload"}));
    linux_asks_about_downloads = true;
  }
}
'''


class LinuxAppHostShutdownTests(unittest.TestCase):
    def test_every_shutdown_path_lets_a_remote_debugging_launch_exit(self):
        methods = '\n'.join(extract(APP_HOST, signature) for signature in (*SHUTDOWN_PATHS, '  void ReleaseKeepAliveForQuit()'))
        with tempfile.TemporaryDirectory(prefix='ardia-app-host-shutdown-') as directory:
            root = pathlib.Path(directory)
            (root / 'base').mkdir()
            (root / 'base/values.h').write_text(VALUES)
            (root / 'main.cc').write_text(HARNESS.replace('SHUTDOWN_METHODS', methods))
            compile_and_run(self, 'app-host-shutdown', [root / 'main.cc'], extra_includes=[root])

    def test_every_method_that_commits_the_quit_releases_the_devtools_keep_alive(self):
        bodies = {found.group(1): extract(APP_HOST[found.start():], found.group(0))
                  for found in re.finditer(r'\n  (?:static )?void (\w+)\([^)]*\) \{', APP_HOST)}
        quitting = sorted(name for name, body in bodies.items() if 'quit_committed_ = true;' in body)
        self.assertEqual(quitting, ['CommitQuit', 'FailStart', 'StopLibrary'])
        for name in quitting:
            self.assertIn('ChromeDevToolsManagerDelegate::AllowBrowserToClose();', bodies[name], name)


if __name__ == '__main__':
    unittest.main()
