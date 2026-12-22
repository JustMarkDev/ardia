import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
SOURCE = ROOT / 'src'
DESKTOP = SOURCE / 'ardia' / 'desktop'
LINUX = REPO / 'engine/ardiacore-linux/src/ardia/linux'
WIN = REPO / 'scripts/windows/engine/src/ardia/win'
CHROMIUM_HEADERS = ('ac_desktop_clipboard.h', 'ac_desktop_crash.h', 'ac_desktop_document_reducer.h',
                    'ac_desktop_engine_api.h', 'ac_desktop_engine_ops.h', 'ac_desktop_extension_view.h',
                    'ac_desktop_host_core.h', 'ac_desktop_link_to_copy.h',
                    'ac_desktop_pip.h', 'ac_desktop_platform.h', 'ac_desktop_profile_ops.h',
                    'ac_desktop_sleep_core.h', 'ac_desktop_tab_observer.h',
                    'ac_desktop_tab_calls.h', 'ac_desktop_tab_policy.h',
                    'ac_desktop_window_ops.h')
FORBIDDEN_INCLUDE = re.compile(r'#include [<"](unistd\.h|fcntl\.h|sys/|windows\.h|dwmapi\.h|gtk|gio/|glib|dbus/|ui/ozone|ui/gtk|'
                               r'wayland|X11/|ardia/linux/|ardia/win/|libsecret|base/posix/|base/win/)')


def layer_files():
    return sorted(path.name for path in DESKTOP.iterdir() if path.is_file())


def gn_sources(text):
    return re.findall(r'^\s*"([^"/:]+\.(?:h|cc))",$', text, re.M)


class DesktopLayerTests(unittest.TestCase):
    def test_both_hosts_resolve_extension_source_at_open(self):
        for path, arg, window in ((LINUX / 'ac_linux_app_host.cc', 'StringArg', 'window_handle'),
                                  (WIN / 'host.cc', 'Text', 'parent')):
            with self.subTest(host=path.name):
                host = path.read_text()
                start = host.index('void ' + ('Host::' if path.parent == WIN else '') + 'OpenExtensionView(')
                opening = host[start:host.index('DesktopExtensionView::Open(' if path.parent == WIN
                                               else 'AppExtensionView::Open(', start)]
                self.assertIn(f'{arg}(args, "source")', opening)
                self.assertRegex(opening, rf'Browser\* browser = ardia::desktop::ExtensionViewBrowser\(\s*'
                                          rf'hosted_, extension_view_browsers_, {window}, profile, source,')
                self.assertNotIn('ShownBrowserIn(', opening)
                self.assertNotIn('.shown.empty()', opening)

    def test_devtools_lifetime_reaches_both_desktop_hosts(self):
        patches = REPO / 'engine/patches'
        name = 'chromium-desktop-devtools-lifecycle.patch'
        self.assertIn(f'chromium {name} linux,win', (patches / 'series').read_text().splitlines())
        lifecycle = (patches / name).read_text()
        for edge in ('Observe(inspected_web_contents);', 'instances.erase(it);'):
            self.assertIn('NotifyArdiaDevToolsChanged();', lifecycle.split(edge, 1)[1].split('@@')[0])
        observer = (DESKTOP / 'ac_desktop_tab_observer.cc').read_text()
        self.assertIn('DevToolsWindow::ardia_devtools_changed =', observer)
        self.assertIn('event.Set("event", "devToolsChanged")', observer)
        calls = (DESKTOP / 'ac_desktop_tab_calls.cc').read_text()
        self.assertNotIn('ToggleDevToolsWindow(', calls)
        self.assertIn('tools->CloseWindow();', calls)

    def test_every_source_is_built_exactly_once(self):
        listed = gn_sources((DESKTOP / 'BUILD.gn').read_text())
        self.assertEqual(len(listed), len(set(listed)))
        self.assertEqual(sorted(listed), [name for name in layer_files() if name != 'BUILD.gn'])

    def test_the_layer_names_no_operating_system(self):
        for name in layer_files():
            text = (DESKTOP / name).read_text()
            with self.subTest(name=name):
                self.assertIsNone(FORBIDDEN_INCLUDE.search(text))
                self.assertNotRegex(text, r'\bnamespace [a-z_:]*linux|\bIS_LINUX\b|\bIS_WIN\b|\bOS_LINUX\b|_WIN32\b')
                if name.endswith('.h'):
                    self.assertIn(f'#define ARDIA_DESKTOP_{name[:-2].upper()}_H_', text)

    def test_the_build_serves_linux_and_windows_only(self):
        build = (DESKTOP / 'BUILD.gn').read_text()
        self.assertTrue(build.startswith('assert(is_linux || is_win)\n'))
        self.assertNotIn('$', build)

    def test_the_hosts_link_the_layer_and_no_moved_copy_is_left(self):
        moved = {name[len('ac_desktop_'):] for name in layer_files() if name.startswith('ac_desktop_')}
        for name in moved:
            with self.subTest(name=name):
                self.assertFalse((LINUX / f'ac_linux_{name}').exists())
        self.assertIn('"//ardia/desktop",', (LINUX / 'BUILD.gn').read_text())
        win_build = (WIN / 'BUILD.gn').read_text()
        self.assertIn('"//ardia/desktop",', win_build)
        self.assertIn('"webui/desktop_platform_win.cc",', win_build)

    def test_each_host_provides_the_platform_once(self):
        for host in (LINUX, WIN):
            found = [path for path in host.rglob('*.cc') if 'CreateDesktopPlatform() {' in path.read_text()]
            with self.subTest(host=host.name):
                self.assertEqual(len(found), 1, found)

    def test_every_platform_method_has_a_linux_and_a_windows_implementation(self):
        header = (DESKTOP / 'ac_desktop_platform.h').read_text()
        platform = header[header.index('class DesktopPlatform {'):]
        methods = re.findall(r'virtual [^;(]*?\b(\w+)\(.*= 0;', platform[:platform.index('};')])
        self.assertEqual(len(methods), 9)
        for path in (LINUX / 'ac_linux_desktop_platform.cc', WIN / 'webui/desktop_platform_win.cc'):
            text = path.read_text()
            for method in methods:
                with self.subTest(host=path.name, method=method):
                    self.assertRegex(text, rf'\b{method}\(.*\boverride\b')

    def test_the_capabilities_cover_the_design(self):
        header = (DESKTOP / 'ac_desktop_platform.h').read_text()
        names = re.findall(r'return "(\w+)";', header)
        self.assertEqual(names, ['secrets', 'reauth', 'defaultBrowser', 'loginItem', 'calendar', 'location', 'power',
                                 'openExternal', 'selfUpdate', 'windowDecorations'])

    def test_linux_routes_exactly_its_system_calls_through_the_platform(self):
        platform = (LINUX / 'ac_linux_desktop_platform.h').read_text()
        routed = re.findall(r'"(Ardia[A-Za-z]+\.[A-Za-z]+)"', platform)
        core = (LINUX / 'ac_linux_desktop_core.h').read_text()
        listed = core[core.index('kSystemCapabilities[] = {'):]
        system = re.findall(r'"(Ardia[A-Za-z]+\.[A-Za-z]+)"', listed[:listed.index('};')])
        self.assertEqual(sorted(routed), sorted(system))


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class StandaloneHeaderTests(unittest.TestCase):
    def test_extension_view_ownership_for_integer_and_pointer_windows(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-extension-view-') as scratch:
            binary = pathlib.Path(scratch, 'extension_view_policy_test')
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(SOURCE),
                            str(ROOT / 'tests/extension_view_policy_test.cc'), '-o', str(binary)],
                           check=True, timeout=120)
            subprocess.run([str(binary)], check=True, timeout=60)

    def test_each_plain_header_compiles_on_its_own(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-headers-') as scratch:
            for name in layer_files():
                if not name.endswith('.h') or name in CHROMIUM_HEADERS:
                    continue
                unit = pathlib.Path(scratch, f'{name}.cc')
                unit.write_text(f'#include "ardia/desktop/{name}"\n#include "ardia/desktop/{name}"\n')
                with self.subTest(name=name):
                    result = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-fsyntax-only',
                                             '-I', str(SOURCE), str(unit)], capture_output=True, text=True, timeout=120)
                    self.assertEqual(result.returncode, 0, result.stderr)


PATHS_PROGRAM = r"""
#include <cassert>
#include <string>
#include <string_view>

#include "ardia/desktop/ac_desktop_paths.h"

namespace paths = ardia::desktop_paths;

struct NarrowPath {
  using StringType = std::string;
  explicit NarrowPath(std::string_view text) : text(text) {}
  const std::string& value() const { return text; }
  std::string AsUTF8Unsafe() const { return "converted"; }
  static NarrowPath FromUTF8Unsafe(std::string_view) { return NarrowPath("converted"); }
  std::string text;
};

struct WidePath {
  using StringType = std::wstring;
  const std::wstring& value() const { return text; }
  std::string AsUTF8Unsafe() const {
    std::string out;
    for (wchar_t c : text) out.push_back(c < 0x80 ? static_cast<char>(c) : '?');
    return out;
  }
  static WidePath FromUTF8Unsafe(std::string_view text) {
    WidePath path;
    for (char c : text) path.text.push_back(static_cast<wchar_t>(static_cast<unsigned char>(c)));
    return path;
  }
  std::wstring text;
};

int main() {
  const std::string raw("/home/u/\xff\xfe not utf-8");
  assert(paths::Text(NarrowPath(raw)) == raw);
  assert(paths::FromText<NarrowPath>(raw).value() == raw);
  assert(paths::FromText<NarrowPath>("").value().empty());
  const WidePath wide = paths::FromText<WidePath>("C:\\Users\\u\\Report Drafts");
  assert(wide.value() == L"C:\\Users\\u\\Report Drafts");
  assert(paths::Text(wide) == "C:\\Users\\u\\Report Drafts");
  return 0;
}
"""


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class PathTextTests(unittest.TestCase):
    def test_narrow_paths_keep_their_bytes_and_wide_paths_convert_through_utf8(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-paths-') as scratch:
            unit = pathlib.Path(scratch, 'paths_test.cc')
            unit.write_text(PATHS_PROGRAM)
            binary = pathlib.Path(scratch, 'paths_test')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(SOURCE), str(unit),
                                    '-o', str(binary)], capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)



HOSTS = (LINUX / 'ac_linux_host.cc', WIN / 'webui/webui_host_view.cc')

HOST_HARNESS = r"""
#include <cassert>
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_webui_process_policy.h"

#define FROM_HERE 0

struct Profile {
  bool off_the_record = false;
  bool IsOffTheRecord() const { return off_the_record; }
};

namespace base {
enum TerminationStatus {
  TERMINATION_STATUS_NORMAL_TERMINATION,
  TERMINATION_STATUS_ABNORMAL_TERMINATION,
  TERMINATION_STATUS_PROCESS_WAS_KILLED,
  TERMINATION_STATUS_PROCESS_CRASHED,
  TERMINATION_STATUS_STILL_RUNNING,
  TERMINATION_STATUS_LAUNCH_FAILED,
  TERMINATION_STATUS_OOM,
};
template <typename Signature>
class RepeatingCallback;
template <typename R, typename... Args>
class RepeatingCallback<R(Args...)> {
 public:
  RepeatingCallback() = default;
  explicit RepeatingCallback(std::function<R(Args...)> run) : run_(std::move(run)) {}
  R Run(Args... args) const { return run_(args...); }
 private:
  std::function<R(Args...)> run_;
};
template <typename T>
struct WeakPtr {
  T* target = nullptr;
  std::shared_ptr<bool> alive;
  T* get() const { return alive && *alive ? target : nullptr; }
  explicit operator bool() const { return get() != nullptr; }
  T* operator->() const { return get(); }
};
class CallbackListSubscription {
 public:
  CallbackListSubscription() = default;
  explicit CallbackListSubscription(std::function<void()> cancel) : cancel_(std::move(cancel)) {}
  CallbackListSubscription(CallbackListSubscription&& other) : cancel_(std::exchange(other.cancel_, nullptr)) {}
  CallbackListSubscription& operator=(CallbackListSubscription&& other) {
    if (cancel_) cancel_();
    cancel_ = std::exchange(other.cancel_, nullptr);
    return *this;
  }
  ~CallbackListSubscription() {
    if (cancel_) cancel_();
  }
 private:
  std::function<void()> cancel_;
};
template <typename F, typename T>
RepeatingCallback<void(bool)> BindRepeating(F run, WeakPtr<T> weak) {
  return RepeatingCallback<void(bool)>([run, weak](bool value) { run(weak, value); });
}
template <typename T>
class WeakPtrFactory {
 public:
  explicit WeakPtrFactory(T* target) : target_(target), alive_(std::make_shared<bool>(true)) {}
  ~WeakPtrFactory() { *alive_ = false; }
  WeakPtr<T> GetWeakPtr() { return {target_, alive_}; }
 private:
  T* target_;
  std::shared_ptr<bool> alive_;
};
using OnceClosure = std::function<void()>;
template <typename T>
OnceClosure BindOnce(void (T::*method)(), WeakPtr<T> weak) {
  return [method, weak] {
    if (T* target = weak.get()) (target->*method)();
  };
}
inline std::vector<OnceClosure>& Tasks() {
  static std::vector<OnceClosure> tasks;
  return tasks;
}
struct TaskRunner {
  void PostTask(int, OnceClosure task) { Tasks().push_back(std::move(task)); }
};
struct SequencedTaskRunner {
  static TaskRunner* GetCurrentDefault() {
    static TaskRunner runner;
    return &runner;
  }
};
struct TimeDelta {
  double seconds;
  double InSecondsF() const { return seconds; }
};
inline TimeDelta Milliseconds(int milliseconds) { return {milliseconds / 1000.0}; }
using RepeatingClosure = RepeatingCallback<void()>;
inline std::vector<std::shared_ptr<OnceClosure>>& Timers() {
  static std::vector<std::shared_ptr<OnceClosure>> timers;
  return timers;
}
class OneShotTimer {
 public:
  ~OneShotTimer() { Stop(); }
  void Start(int, TimeDelta delay, OnceClosure task) {
    assert(delay.seconds > 0 && delay.seconds <= 1);
    Stop();
    pending_ = std::make_shared<OnceClosure>(std::move(task));
    Timers().push_back(pending_);
  }
  void Stop() {
    if (pending_) *pending_ = nullptr;
    pending_.reset();
  }
  bool IsRunning() const { return pending_ && *pending_; }
 private:
  std::shared_ptr<OnceClosure> pending_;
};
inline size_t LiveTimers() {
  size_t live = 0;
  for (const auto& timer : Timers()) live += *timer ? 1 : 0;
  return live;
}
inline size_t FireTimers() {
  auto timers = std::move(Timers());
  Timers().clear();
  size_t fired = 0;
  for (auto& timer : timers) {
    if (!*timer) continue;
    auto task = std::move(*timer);
    *timer = nullptr;
    task();
    ++fired;
  }
  return fired;
}
struct TimeTicks {
  double seconds = 0;
  static double& Clock() {
    static double clock = 100;
    return clock;
  }
  static TimeTicks Now() { return {Clock()}; }
  TimeDelta operator-(TimeTicks other) const { return {seconds - other.seconds}; }
};
}

namespace browser_shutdown {
inline bool& Quitting() {
  static bool quitting = false;
  return quitting;
}
inline bool IsTryingToQuit() { return Quitting(); }
inline bool& ShutdownStarted() {
  static bool started = false;
  return started;
}
inline bool HasShutdownStarted() { return ShutdownStarted(); }
}

namespace chrome {
inline std::vector<std::pair<int, base::RepeatingCallback<void(bool)>>>& ClosingAllBrowsersCallbacks() {
  static std::vector<std::pair<int, base::RepeatingCallback<void(bool)>>> callbacks;
  return callbacks;
}
inline base::CallbackListSubscription AddClosingAllBrowsersCallback(base::RepeatingCallback<void(bool)> callback) {
  static int next = 0;
  const int id = ++next;
  ClosingAllBrowsersCallbacks().emplace_back(id, std::move(callback));
  return base::CallbackListSubscription([id] {
    auto& callbacks = ClosingAllBrowsersCallbacks();
    std::erase_if(callbacks, [id](const auto& entry) { return entry.first == id; });
  });
}
inline void OnClosingAllBrowsers(bool closing) {
  auto callbacks = ClosingAllBrowsersCallbacks();
  for (auto& [id, callback] : callbacks) callback.Run(closing);
}
}

struct GURL {
  explicit GURL(const char* spec) : spec(spec) {}
  std::string spec;
};

namespace ui {
enum PageTransition { PAGE_TRANSITION_AUTO_TOPLEVEL };
}

namespace content {
struct Referrer {};
enum class ReloadType { NORMAL };
struct NavigationEntry {
  bool initial = false;
  bool IsInitialEntry() const { return initial; }
};
struct NavigationController {
  NavigationEntry* last = nullptr;
  int reloads = 0;
  std::vector<std::string> loads;
  NavigationEntry* GetLastCommittedEntry() { return last; }
  void Reload(ReloadType, bool check_for_repost) {
    assert(!check_for_repost);
    ++reloads;
  }
  void LoadURL(const GURL& url, const Referrer&, ui::PageTransition, const std::string&) { loads.push_back(url.spec); }
};
struct RenderFrameHost {
  bool live = true;
  bool IsRenderFrameLive() const { return live; }
};
struct NavigationHandle {
  bool primary = true;
  bool same_document = false;
  bool committed = false;
  bool error_page = false;
  bool IsInPrimaryMainFrame() const { return primary; }
  bool IsSameDocument() const { return same_document; }
  bool HasCommitted() const { return committed; }
  bool IsErrorPage() const { return error_page; }
};
struct WebContents {
  struct PrivilegedParams {
    int32_t feature_id = 0;
    bool disallow_service_worker_control = false;
    bool disallow_shared_workers = false;
  };
  struct CreateParams {
    explicit CreateParams(Profile* context) : browser_context(context) {}
    Profile* browser_context;
    std::optional<PrivilegedParams> privileged_params;
  };
  static std::unique_ptr<WebContents> Create(const CreateParams& params) {
    auto contents = std::make_unique<WebContents>();
    contents->privileged = params.privileged_params;
    return contents;
  }
  NavigationController& GetController() { return controller; }
  RenderFrameHost* GetPrimaryMainFrame() { return &frame; }
  RenderFrameHost frame;
  std::optional<PrivilegedParams> privileged;
  NavigationController controller;
};
struct Page {};
class WebContentsObserver {
 public:
  explicit WebContentsObserver(WebContents* contents) : contents_(contents) {}
  virtual ~WebContentsObserver() = default;
  WebContents* web_contents() const { return contents_; }
  virtual void PrimaryMainFrameRenderProcessGone(base::TerminationStatus) {}
  virtual void PrimaryPageChanged(Page&) {}
  virtual void DidFinishNavigation(NavigationHandle*) {}
 private:
  WebContents* contents_;
};
}

namespace ardia {
@HOST@
}

namespace {

using ardia::desktop_webui_process::WindowState;

void RunTasks() {
  auto tasks = std::move(base::Tasks());
  base::Tasks().clear();
  for (auto& task : tasks) task();
}

struct Shell {
  content::NavigationEntry committed;
  content::WebContents contents;
  WindowState window = WindowState::kOpen;
  std::vector<int> navigations_at_recovery;
  std::vector<ardia::desktop_webui_process::RecoveryOutcome> outcomes;
  ardia::ShellRecovery recovery{&contents, base::RepeatingCallback<WindowState()>([this] { return window; }),
                                base::RepeatingClosure([this] {
                                  navigations_at_recovery.push_back(
                                      contents.controller.reloads + static_cast<int>(contents.controller.loads.size()));
                                }),
                                base::RepeatingCallback<void(ardia::desktop_webui_process::RecoveryOutcome)>(
                                    [this](ardia::desktop_webui_process::RecoveryOutcome outcome) {
                                      outcomes.push_back(outcome);
                                    })};
  explicit Shell(bool booted = true) {
    contents.controller.last = &committed;
    if (!booted) return;
    content::NavigationHandle initial{true, false, true};
    recovery.DidFinishNavigation(&initial);
  }
  void Crash(base::TerminationStatus status = base::TERMINATION_STATUS_PROCESS_CRASHED) {
    recovery.PrimaryMainFrameRenderProcessGone(status);
    RunTasks();
  }
  int reloads() const { return contents.controller.reloads; }
};

void TestOnlyRegularWindowsGetTheSharedRenderer() {
  Profile regular;
  Profile incognito{true};
  const auto shared = ardia::CreateShellContents(&regular, false);
  assert(shared->privileged && shared->privileged->feature_id == ardia::desktop_webui_process::kSharedShellRendererFeature);
  assert(!shared->privileged->disallow_service_worker_control && !shared->privileged->disallow_shared_workers);
  assert(!ardia::CreateShellContents(&regular, true)->privileged);
  assert(!ardia::CreateShellContents(&incognito, false)->privileged);
  assert(!ardia::CreateShellContents(&incognito, true)->privileged);
}

void TestACrashReloadsTheShell() {
  Shell shell;
  shell.Crash();
  assert(shell.reloads() == 1 && shell.contents.controller.loads.empty());
  shell.Crash(base::TERMINATION_STATUS_NORMAL_TERMINATION);
  shell.Crash(base::TERMINATION_STATUS_STILL_RUNNING);
  assert(shell.reloads() == 1);
}

void TestACrashBeforeTheFirstCommitLoadsTheShellUrl() {
  Shell none;
  none.contents.controller.last = nullptr;
  none.Crash(base::TERMINATION_STATUS_LAUNCH_FAILED);
  assert(none.reloads() == 0 && none.contents.controller.loads == std::vector<std::string>{"chrome://ardia/"});
  Shell initial;
  initial.committed.initial = true;
  initial.Crash(base::TERMINATION_STATUS_OOM);
  assert(initial.reloads() == 0 && initial.contents.controller.loads == std::vector<std::string>{"chrome://ardia/"});
}

void TestACrashDuringAReversibleCloseResumesWhenTheCloseIsCancelled() {
  Shell shell;
  shell.window = WindowState::kPaused;
  for (int crash = 0; crash < 6; ++crash) shell.Crash();
  assert(shell.reloads() == 0);
  shell.recovery.Resume();
  RunTasks();
  assert(shell.reloads() == 0);
  shell.window = WindowState::kOpen;
  shell.recovery.Resume();
  RunTasks();
  assert(shell.reloads() == 1);
  shell.recovery.Resume();
  RunTasks();
  assert(shell.reloads() == 1);
}

void TestANewDocumentSettlesAWaitingRecovery() {
  Shell shell;
  shell.window = WindowState::kPaused;
  shell.Crash();
  content::NavigationHandle committed{true, false, true};
  shell.recovery.DidFinishNavigation(&committed);
  shell.window = WindowState::kOpen;
  shell.recovery.Resume();
  RunTasks();
  assert(shell.reloads() == 0);
}

void TestNoReloadWhenGoneAndAQuitOnlyPauses() {
  Shell gone;
  gone.window = WindowState::kGone;
  gone.Crash();
  assert(gone.reloads() == 0);
  Shell quitting;
  browser_shutdown::Quitting() = true;
  quitting.Crash();
  quitting.recovery.Resume();
  RunTasks();
  assert(quitting.reloads() == 0);
  browser_shutdown::Quitting() = false;
  quitting.recovery.Resume();
  RunTasks();
  assert(quitting.reloads() == 1);
}

void TestACancelledQuitResumesEveryWaitingShell() {
  Shell first;
  Shell second;
  browser_shutdown::Quitting() = true;
  first.Crash();
  second.Crash(base::TERMINATION_STATUS_OOM);
  assert(first.reloads() == 0 && second.reloads() == 0);
  chrome::OnClosingAllBrowsers(true);
  RunTasks();
  assert(first.reloads() == 0 && second.reloads() == 0);
  assert(base::LiveTimers() == 2);
  browser_shutdown::Quitting() = false;
  chrome::OnClosingAllBrowsers(false);
  RunTasks();
  assert(first.reloads() == 1 && second.reloads() == 1);
  assert(base::LiveTimers() == 0);
  chrome::OnClosingAllBrowsers(false);
  RunTasks();
  assert(first.reloads() == 1 && second.reloads() == 1);
}

void TestAStartedShutdownNeverReloads() {
  Shell shell;
  browser_shutdown::Quitting() = true;
  browser_shutdown::ShutdownStarted() = true;
  shell.Crash();
  browser_shutdown::Quitting() = false;
  browser_shutdown::ShutdownStarted() = false;
  chrome::OnClosingAllBrowsers(false);
  RunTasks();
  assert(shell.reloads() == 0);
}

void TestAClosedShellStopsListeningForQuitCancels() {
  const size_t before = chrome::ClosingAllBrowsersCallbacks().size();
  {
    Shell shell;
    assert(chrome::ClosingAllBrowsersCallbacks().size() == before + 1);
  }
  assert(chrome::ClosingAllBrowsersCallbacks().size() == before);
  chrome::OnClosingAllBrowsers(false);
  RunTasks();
}

void TestARecoveryNavigationThatDiesBeforeCommitIsRetried() {
  Shell shell;
  shell.Crash();
  assert(shell.reloads() == 1);
  shell.contents.frame.live = false;
  content::NavigationHandle aborted;
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 2);
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 3);
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 3);
}

void TestOnlyAFailedPrimaryRecoveryNavigationRetries() {
  Shell shell;
  shell.contents.frame.live = false;
  content::NavigationHandle unrelated;
  shell.recovery.DidFinishNavigation(&unrelated);
  RunTasks();
  assert(shell.reloads() == 0);
  shell.Crash();
  assert(shell.reloads() == 1);
  content::NavigationHandle subframe{false};
  content::NavigationHandle same_document{true, true};
  shell.recovery.DidFinishNavigation(&subframe);
  shell.recovery.DidFinishNavigation(&same_document);
  RunTasks();
  assert(shell.reloads() == 1);
  content::NavigationHandle aborted;
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 2);
}

void TestARecoveryWithAnEarlySwappedLiveFrameThatNeverCommitsRetries() {
  Shell shell;
  shell.Crash();
  assert(shell.reloads() == 1);
  shell.contents.frame.live = true;
  content::NavigationHandle aborted;
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 2);
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 3);
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 3);
}

void TestAQuitClearedWithoutTheCallbackIsFoundByPolling() {
  Shell first;
  Shell second;
  browser_shutdown::Quitting() = true;
  first.Crash();
  second.Crash();
  assert(first.reloads() == 0 && second.reloads() == 0);
  assert(base::LiveTimers() == 2);
  assert(base::FireTimers() == 2);
  RunTasks();
  assert(first.reloads() == 0 && second.reloads() == 0);
  assert(base::LiveTimers() == 2);
  browser_shutdown::Quitting() = false;
  assert(base::FireTimers() == 2);
  RunTasks();
  assert(first.reloads() == 1 && second.reloads() == 1);
  assert(base::FireTimers() == 0);
}

void TestPollingStopsWhenShutdownStartsOrTheShellCloses() {
  Shell shell;
  browser_shutdown::Quitting() = true;
  shell.Crash();
  assert(base::LiveTimers() == 1);
  browser_shutdown::ShutdownStarted() = true;
  base::FireTimers();
  RunTasks();
  assert(base::FireTimers() == 0);
  browser_shutdown::ShutdownStarted() = false;
  browser_shutdown::Quitting() = false;
  assert(shell.reloads() == 0);

  auto closing = std::make_unique<Shell>();
  browser_shutdown::Quitting() = true;
  closing->Crash();
  browser_shutdown::Quitting() = false;
  closing.reset();
  assert(base::FireTimers() == 0);
  RunTasks();
}

void TestAReversibleCloseIsNotPolled() {
  Shell shell;
  shell.window = WindowState::kPaused;
  shell.Crash();
  assert(base::LiveTimers() == 0);
}

void TestTheLaunchBootstrapIsDisarmedBeforeEveryRecoveryNavigation() {
  Shell reload;
  reload.Crash();
  assert(reload.navigations_at_recovery == std::vector<int>{0});
  Shell early;
  early.contents.controller.last = nullptr;
  early.Crash();
  assert(early.navigations_at_recovery == std::vector<int>{0});
  assert(early.contents.controller.loads.size() == 1);
  Shell untouched;
  untouched.Crash(base::TERMINATION_STATUS_NORMAL_TERMINATION);
  assert(untouched.navigations_at_recovery.empty());
}

void TestACommittedRecoveryEndsIt() {
  Shell shell;
  shell.Crash();
  content::NavigationHandle committed{true, false, true};
  shell.recovery.DidFinishNavigation(&committed);
  shell.contents.frame.live = false;
  content::NavigationHandle aborted;
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 1);
}

void TestAPageChangeWithoutACommitKeepsTheRecoveryInFlight() {
  Shell shell;
  shell.Crash();
  assert(shell.reloads() == 1);
  content::Page reinitialized;
  shell.recovery.PrimaryPageChanged(reinitialized);
  content::NavigationHandle aborted;
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 2);
  shell.recovery.PrimaryPageChanged(reinitialized);
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 3);
  shell.recovery.PrimaryPageChanged(reinitialized);
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 3);
}

void TestOnlyACommittedCrossDocumentMainFrameNavigationSettlesARecovery() {
  Shell shell;
  shell.Crash();
  content::NavigationHandle subframe{false, false, true};
  content::NavigationHandle same_document{true, true, true};
  shell.recovery.DidFinishNavigation(&subframe);
  shell.recovery.DidFinishNavigation(&same_document);
  content::NavigationHandle aborted;
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 2);
  content::NavigationHandle committed{true, false, true};
  shell.recovery.DidFinishNavigation(&committed);
  shell.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(shell.reloads() == 2);
}

using Outcome = ardia::desktop_webui_process::RecoveryOutcome;

void TestAnInitialShellLoadThatNeverCommitsIsRecovered() {
  Shell fresh(false);
  fresh.contents.controller.last = nullptr;
  content::NavigationHandle aborted;
  fresh.recovery.DidFinishNavigation(&aborted);
  RunTasks();
  assert(fresh.contents.controller.loads == std::vector<std::string>{"chrome://ardia/"});
  assert(fresh.outcomes == std::vector<Outcome>{Outcome::kAttempted});
  content::NavigationHandle committed{true, false, true};
  fresh.recovery.DidFinishNavigation(&committed);
  assert((fresh.outcomes == std::vector<Outcome>{Outcome::kAttempted, Outcome::kRecovered}));
}

void TestAnInitialShellLoadThatCommitsAnErrorPageIsRecovered() {
  Shell fresh(false);
  content::NavigationHandle error_page{true, false, true, true};
  fresh.recovery.DidFinishNavigation(&error_page);
  RunTasks();
  assert(fresh.reloads() == 1);
  assert(fresh.outcomes == std::vector<Outcome>{Outcome::kAttempted});
}

void TestANormalBootIsNotARecovery() {
  Shell booted;
  assert(booted.outcomes.empty());
  content::NavigationHandle aborted;
  content::NavigationHandle error_page{true, false, true, true};
  booted.recovery.DidFinishNavigation(&aborted);
  booted.recovery.DidFinishNavigation(&error_page);
  RunTasks();
  assert(booted.reloads() == 0 && booted.contents.controller.loads.empty());
  assert(booted.outcomes.empty());
}

void TestAnErrorPageDuringARecoveryRetriesAndIsNotRecovered() {
  Shell shell;
  shell.Crash();
  assert(shell.reloads() == 1);
  content::NavigationHandle error_page{true, false, true, true};
  shell.recovery.DidFinishNavigation(&error_page);
  RunTasks();
  assert(shell.reloads() == 2);
  assert((shell.outcomes == std::vector<Outcome>{Outcome::kAttempted, Outcome::kAttempted}));
  content::NavigationHandle committed{true, false, true};
  shell.recovery.DidFinishNavigation(&committed);
  assert((shell.outcomes == std::vector<Outcome>{Outcome::kAttempted, Outcome::kAttempted, Outcome::kRecovered}));
}

void TestEachOutcomeIsReported() {
  Shell shell;
  for (int crash = 0; crash < 4; ++crash) {
    base::TimeTicks::Clock() += 0.25;
    shell.Crash();
  }
  assert((shell.outcomes == std::vector<Outcome>{Outcome::kAttempted, Outcome::kAttempted, Outcome::kAttempted,
                                                 Outcome::kExhausted}));
  Shell gone;
  gone.window = WindowState::kGone;
  gone.Crash();
  assert(gone.outcomes.empty());
  Shell paused;
  paused.window = WindowState::kPaused;
  paused.Crash();
  assert(paused.outcomes.empty());
  Shell recovered;
  recovered.Crash();
  content::NavigationHandle committed{true, false, true};
  recovered.recovery.DidFinishNavigation(&committed);
  assert((recovered.outcomes == std::vector<Outcome>{Outcome::kAttempted, Outcome::kRecovered}));
}

void TestACrashLoopStops() {
  Shell shell;
  for (int crash = 0; crash < 20; ++crash) {
    base::TimeTicks::Clock() += 0.5;
    shell.Crash(base::TERMINATION_STATUS_PROCESS_WAS_KILLED);
  }
  assert(shell.reloads() == static_cast<int>(ardia::desktop_webui_process::kShellReloadsAllowed));
  base::TimeTicks::Clock() += ardia::desktop_webui_process::kShellReloadWindowSeconds;
  shell.Crash();
  assert(shell.reloads() == static_cast<int>(ardia::desktop_webui_process::kShellReloadsAllowed) + 1);
}

void TestAPostedRecoveryOutlivesItsWindowSafely() {
  auto shell = std::make_unique<Shell>();
  shell->recovery.PrimaryMainFrameRenderProcessGone(base::TERMINATION_STATUS_PROCESS_CRASHED);
  shell.reset();
  RunTasks();
}

}

int main() {
  TestOnlyRegularWindowsGetTheSharedRenderer();
  TestACrashReloadsTheShell();
  TestACrashBeforeTheFirstCommitLoadsTheShellUrl();
  TestACrashDuringAReversibleCloseResumesWhenTheCloseIsCancelled();
  TestANewDocumentSettlesAWaitingRecovery();
  TestNoReloadWhenGoneAndAQuitOnlyPauses();
  TestACancelledQuitResumesEveryWaitingShell();
  TestAStartedShutdownNeverReloads();
  TestAClosedShellStopsListeningForQuitCancels();
  TestARecoveryNavigationThatDiesBeforeCommitIsRetried();
  TestOnlyAFailedPrimaryRecoveryNavigationRetries();
  TestACommittedRecoveryEndsIt();
  TestAnInitialShellLoadThatNeverCommitsIsRecovered();
  TestAnInitialShellLoadThatCommitsAnErrorPageIsRecovered();
  TestANormalBootIsNotARecovery();
  TestAnErrorPageDuringARecoveryRetriesAndIsNotRecovered();
  TestEachOutcomeIsReported();
  TestAPageChangeWithoutACommitKeepsTheRecoveryInFlight();
  TestOnlyACommittedCrossDocumentMainFrameNavigationSettlesARecovery();
  TestARecoveryWithAnEarlySwappedLiveFrameThatNeverCommitsRetries();
  TestAQuitClearedWithoutTheCallbackIsFoundByPolling();
  TestPollingStopsWhenShutdownStartsOrTheShellCloses();
  TestAReversibleCloseIsNotPolled();
  TestTheLaunchBootstrapIsDisarmedBeforeEveryRecoveryNavigation();
  TestACrashLoopStops();
  TestAPostedRecoveryOutlivesItsWindowSafely();
  return 0;
}
"""


def host_recovery_source(host):
    text = host.read_text()
    start = text.index('std::unique_ptr<content::WebContents> CreateShellContents(')
    end = text.index('\n};\n', text.index('class ShellRecovery : public content::WebContentsObserver {', start)) + 4
    return text[start:end]


class WebUIProcessPolicyTests(unittest.TestCase):
    def test_no_chromium_patch_changes_the_process_model(self):
        self.assertFalse((REPO / 'engine/patches/chromium-linux-webui-process-per-site.patch').exists())
        self.assertNotIn('webui-process-per-site', (REPO / 'engine/patches/series').read_text())
        self.assertNotIn('webui-process-per-site', (REPO / 'scripts/windows/engine/series-win').read_text())

    def test_each_host_builds_its_shell_contents_from_the_policy(self):
        for host in HOSTS:
            text = host.read_text()
            with self.subTest(host=host.name):
                self.assertIn('#include "ardia/desktop/ac_desktop_webui_process_policy.h"', text)
                self.assertEqual(text.count('"chrome://ardia/"'), 0)
                owned = text.index('SetOwnedWebContents(')
                self.assertRegex(text[owned:owned + 120], r'CreateShellContents\(app_profile[^,]*,\s*private_window\(\)\)')
                self.assertLess(owned, text.index('LoadInitialURL(GURL('))
                self.assertRegex(text, r'LoadInitialURL\(GURL\((ardia::)?desktop_webui_process::kShellUrl\)\)')
                self.assertRegex(text, r'privileged_params =\s*content::WebContents::PrivilegedParams\{\.feature_id = \*feature\}')
                self.assertRegex(text, r'std::make_unique<ShellRecovery>\(')
        for config in (LINUX / 'ac_linux_host.cc', WIN / 'webui/webui_shell.cc'):
            with self.subTest(config=config.name):
                self.assertRegex(config.read_text(), r'DefaultWebUIConfig\((ardia::)?desktop_webui_process::kShellScheme,'
                                                     r'\s*(ardia::)?desktop_webui_process::kShellHost\)')

    def test_linux_resumes_a_recovery_when_a_close_is_cancelled(self):
        text = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertRegex(text, r'if \(!host->close_\.Cancelled\(identity\)\) return;\n\s*'
                               r'if \(host->shell_recovery_\) host->shell_recovery_->Resume\(\);')
        window_state = text[text.index('desktop_webui_process::WindowState ShellHostView::RecoveryWindowState() const {'):]
        window_state = window_state[:window_state.index('\n}\n')]
        self.assertRegex(window_state, r'close_\.Irreversible\(\)\)\s*return desktop_webui_process::WindowState::kGone;')
        self.assertRegex(window_state, r'return closing\(\) \? desktop_webui_process::WindowState::kPaused')

    def test_a_windows_close_is_final(self):
        text = (WIN / 'webui/webui_host_view.cc').read_text()
        self.assertNotIn('WindowState::kPaused', text)
        self.assertNotRegex(text, r'closing_ = false')

    def test_only_the_first_shell_bootstrap_of_the_launch_window_says_startup(self):
        hosts = ((LINUX / 'ac_linux_host.cc', LINUX / 'ac_linux_host.cc', 'host->Bootstrap();', 'NoteAssetServed(AssetPath(url));'),
                 (WIN / 'webui/webui_host_view.cc', WIN / 'webui/webui_shell.cc', 'host->BootstrapJson(),',
                  'host->NoteAssetServed(path);'))
        for host, source, built, served in hosts:
            text = host.read_text()
            with self.subTest(host=host.name):
                self.assertEqual(len(re.findall(r'"startup", launch_bootstrap_\.startup\(\)', text)), 1)
                self.assertNotRegex(text, r'"startup", (startup_|config_\.startup)\)')
                data = source.read_text()
                self.assertEqual(data.count(served), 1)
                self.assertLess(data.index(built), data.index(served))
        header = (WIN / 'webui/webui_host_view.h').read_text()
        self.assertIn('launch_bootstrap_.Served(asset);', header)
        self.assertIn('void NoteAssetServed(std::string_view asset) { launch_bootstrap_.Served(asset); }',
                      (LINUX / 'ac_linux_host.cc').read_text())

    def test_each_host_settles_a_recovery_only_on_a_committed_navigation(self):
        for host in HOSTS:
            text = host_recovery_source(host)
            with self.subTest(host=host.name):
                self.assertNotIn('PrimaryPageChanged', text)
                self.assertEqual(text.count('state_.DocumentCommitted()'), 1)
                self.assertRegex(text, r'if \(handle->HasCommitted\(\) && !handle->IsErrorPage\(\)\) \{\s*'
                                       r'if \(state_\.DocumentCommitted\(\)\)')
                self.assertRegex(text, r'\{\s*state_\.InitialLoadStarted\(\);\s*quit_cancelled_ =')

    def test_each_host_keeps_a_recovery_tally_for_the_next_launch(self):
        hosts = ((LINUX / 'ac_linux_host.cc', 'RotateShellRecoveryDocuments(DocumentDirectory(app_profile));',
                  'base::BindRepeating(&NoteShellRecovery, DocumentDirectory(app_profile))'),
                 (WIN / 'webui/webui_host_view.cc', 'RotateShellRecoveryDocuments();',
                  'base::BindRepeating(&NoteShellRecovery)'))
        for host, rotate, note in hosts:
            text = host.read_text()
            with self.subTest(host=host.name):
                initialize = text[text.index('void ShellHostView::Initialize() {'):]
                initialize = initialize[:initialize.index('\n}\n')]
                self.assertEqual(initialize.count(rotate), 1)
                self.assertLess(initialize.index(rotate), initialize.index('LoadInitialURL('))
                self.assertEqual(text.count(note), 1)
                rotation = text[text.index('void RotateShellRecoveryDocuments('):]
                rotation = rotation[:rotation.index('\n}\n')]
                self.assertIn('static bool rotated = false;', rotation)
                self.assertRegex(rotation, r'RecoveryArchive\(\)\.Rotate\(\s*ReadRecoveryDocument\(directory\),\s*'
                                           r'WriteRecoveryDocument\(directory\)\)')
                noted = text[text.index('void NoteShellRecovery('):]
                noted = noted[:noted.index('\n}\n')]
                self.assertIn('RecoveryTally().Record(outcome);', noted)
                self.assertRegex(noted, r'RecoveryArchive\(\)\.Save\(ReadRecoveryDocument\(directory\),\s*'
                                        r'WriteRecoveryDocument\(directory\), tally\)')
                self.assertIn('RecoveryTally().Json()', noted)
                self.assertNotIn('kShellRecoveryDocument', text)
                self.assertNotIn('kPreviousShellRecoveryDocument', text)
                self.assertEqual(text.count('desktop_webui_process::RecoveryDocuments archive;'), 1)
        linux = (LINUX / 'ac_linux_host.cc').read_text()
        guard = linux[linux.index('if (method == "ArdiaShell.writeDocument" || method == "ArdiaShell.saveDocument" ||'):]
        self.assertIn('desktop_webui_process::ShellRecoveryDocument(name)', guard[:guard.index('return std::move(done)')])
        policy = (WIN / 'webui/webui_policy.h').read_text()
        owned = policy[policy.index('kEngineOwnedWindowsDocumentNames[] = {'):]
        owned = owned[:owned.index('};')]
        for name in ('"shell-recovery.json"', '"shell-recovery-previous.json"', '"launch-guard.json"'):
            self.assertIn(name, owned)

    def test_each_host_disarms_the_launch_bootstrap_before_a_recovery(self):
        for host in HOSTS:
            text = host.read_text()
            with self.subTest(host=host.name):
                made = text.index('std::make_unique<ShellRecovery>(')
                self.assertRegex(text[made:made + 900], r'host->launch_bootstrap_\.NoteRecovery\(\);')

    def test_each_host_waits_out_a_quit_and_resumes_when_it_is_cancelled(self):
        for host in HOSTS:
            text = host_recovery_source(host)
            with self.subTest(host=host.name):
                self.assertIn('chrome::AddClosingAllBrowsersCallback(', text)
                for pattern in (r'const bool shutdown_started = browser_shutdown::HasShutdownStarted\(\);',
                                r'const bool trying_to_quit = browser_shutdown::IsTryingToQuit\(\);',
                                r'ShellWindowState\(\s*shutdown_started, trying_to_quit,\s*window_state_\.Run\(\)\)',
                                r'QuitMayStillBeCancelled\(\s*shutdown_started, trying_to_quit\)',
                                r'quit_poll_\.Start\(',
                                r'void Step\(\) \{\n\s*quit_poll_\.Stop\(\);'):
                    self.assertTrue(re.search(pattern, text), pattern)
                self.assertIn('#include "chrome/browser/lifetime/application_lifetime_desktop.h"', host.read_text())

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_the_policy_program_passes(self):
        self.compile_and_run((ROOT / 'tests/webui_process_policy_test.cc').read_text())

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_each_hosts_shell_recovery_runs_against_stubbed_content(self):
        for host in HOSTS:
            with self.subTest(host=host.name):
                self.compile_and_run(HOST_HARNESS.replace('@HOST@', host_recovery_source(host)), '-Wno-unused-parameter')

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_private_release_cancels_pending_opens_and_retires_only_the_issued_name(self):
        header = (DESKTOP / 'ac_desktop_profile_ops.h').read_text()
        source = (DESKTOP / 'ac_desktop_profile_ops.cc').read_text()
        fields = header[header.index('  uint64_t next_token_'):header.index('  DesktopPrivateSessionHooks hooks_')]
        parser = source[source.index('std::optional<uint64_t> IssuedPrivateToken'):]
        parser = parser[:parser.index('\n}') + 2]
        issue = source[source.index('std::string DesktopPrivateSessions::IssueName'):
                       source.index('bool DesktopPrivateSessions::IsEnding')]
        release = source[source.index('void DesktopPrivateSessions::Release'):]
        release = release[:release.index(' else if (close_unowned_bare && at == 0 && !matched)')]
        resume = source[source.index('void DesktopPrivateSessions::Resume()'):
                        source.index('void DesktopPrivateSessions::Overdue(')]
        refuse = source[source.index('void DesktopPrivateSessions::Refuse('):]
        refuse = refuse[:refuse.index('\n}') + 2]
        self.compile_and_run(r"""
#include <cassert>
#include <charconv>
#include <cstdint>
#include <deque>
#include <functional>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <utility>
#include <vector>
namespace base {
std::string NumberToString(uint64_t value) { return std::to_string(value); }
bool StringToUint64(std::string_view text, uint64_t* value) {
  auto end = text.data() + text.size();
  auto result = std::from_chars(text.data(), end, *value);
  return result.ec == std::errc() && result.ptr == end;
}
}
using ProfileDirectoryFn = int;
struct Session;
struct Profile { Session* session; };
struct Original {
  Profile* profile;
  Profile* get() const { return profile; }
};
struct Opened {
  std::function<void(Profile*)> callback;
  void Run(Profile* profile) { callback(profile); }
};
struct Waiting { std::string name; Original original; Opened opened; };
struct Session {
  static Session* Of(Profile* profile) { return profile->session; }
  std::set<std::string> names;
  std::vector<Waiting> waiting;
  bool ending = false;
};
struct DesktopPrivateSessions {
  std::string IssueName(std::string_view);
  bool IsReleased(std::string_view) const;
  std::optional<std::string> NameForOffer(Profile*, std::string) const;
  void Release(const std::string&, bool, ProfileDirectoryFn);
  void Resume();
  static void Refuse(std::vector<Waiting>);
  void Open(const std::string& name, Profile* profile, Opened opened) {
    opened.Run(IsReleased(name) ? nullptr : profile);
  }
  void End(Session* session) { session->ending = true; }
""" + fields + '};\n' + parser + issue + release + r"""
  (void)matched;
  (void)directory;
  Refuse(std::move(refused));
}
""" + resume + refuse + r"""
int main() {
  {
    DesktopPrivateSessions profiles;
    Profile profile{nullptr};
    std::vector<int> events;
    profiles.resuming_.push_back({"@", {&profile}, {[&](Profile* first) {
      assert(first == &profile);
      events.push_back(1);
      profiles.Release("@", true, 0);
      profiles.Open("@", &profile, {[&](Profile* later) {
        assert(later == &profile);
        events.push_back(3);
      }});
    }}});
    profiles.resuming_.push_back({"@", {&profile}, {[&](Profile* pending) {
      assert(!pending);
      events.push_back(2);
    }}});
    profiles.resuming_.push_back({"@Work", {&profile}, {[&](Profile* other) {
      assert(other == &profile);
      events.push_back(4);
    }}});
    profiles.Resume();
    assert((events == std::vector<int>{1, 2, 3, 4}));
  }
  {
    DesktopPrivateSessions profiles;
    Session session;
    profiles.sessions_.insert(&session);
    Profile private_profile{&session};
    Profile regular{nullptr};
    auto latest = profiles.IssueName("");
    auto opener = profiles.IssueName("");
    session.names = {latest, opener};
    assert(profiles.NameForOffer(&regular, "Work") == "Work");
    assert(profiles.NameForOffer(&private_profile, opener) == opener);
    profiles.Release(latest, true, 0);
    assert(profiles.NameForOffer(&private_profile, latest) == opener);
    profiles.Release(opener, true, 0);
    assert(!profiles.NameForOffer(&private_profile, opener));
  }
  for (bool bare : {false, true}) {
    DesktopPrivateSessions profiles;
    Session session;
    profiles.sessions_.insert(&session);
    auto name = profiles.IssueName("");
    auto other = profiles.IssueName("Work");
    session.names.insert(name);
    profiles.Release(name + "Work", bare, 0);
    assert(!profiles.IsReleased(name));
    assert(profiles.IsReleased(name + "Work"));
    assert(!session.ending && session.names.contains(name));
    profiles.Release(name, bare, 0);
    assert(profiles.IsReleased(name));
    assert(session.ending && session.names.empty());
    assert(!profiles.IsReleased(other));
  }
}
""")

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_tab_offer_omits_an_opener_with_a_different_profile(self):
        core = (DESKTOP / 'ac_desktop_host_core.cc').read_text()
        build = core[core.index('DesktopOpenedTab DesktopHostCore::BuildOpenedTab('):]
        select = build[build.index('  if (opener) {'):build.index('  opened.payload.Set("opener"')]
        self.compile_and_run(r"""
#include <cassert>
#include <string>
struct DesktopTabObserver {
  std::string name;
  const std::string& profile_name() const { return name; }
  std::string key() const { return "source"; }
  static DesktopTabObserver* FromWebContents(DesktopTabObserver* tab) { return tab; }
};
std::string Select(DesktopTabObserver* opener, [[maybe_unused]] const std::string& profile_name) {
  struct { std::string opener_key; } opened;
""" + select + r"""
  return opened.opener_key;
}
int main() {
  DesktopTabObserver tab{"private-1@"};
  assert(Select(&tab, "private-1@") == "source");
  assert(Select(&tab, "private-2@").empty());
  assert(Select(nullptr, "private-1@").empty());
  tab.name.clear();
  assert(Select(&tab, "") == "source");
}
""")

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_delayed_offer_rechecks_the_original_tab_and_profile_before_click_attribution(self):
        host = (WIN / 'host.cc').read_text()
        emit = host[host.index('void Host::EmitOpened('):]
        checks = emit[emit.index('  if (!contents)'):emit.index('  OpenRequest* request')]
        self.compile_and_run(r"""
#include <cassert>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
struct Profile {
  static Profile* FromBrowserContext(Profile* profile) { return profile; }
};
struct TabState {
  Profile profile;
  Profile* GetBrowserContext() { return &profile; }
  static int TabIdOf(TabState*) { return 7; }
};
struct PrivateSessions {
  std::optional<std::string> live;
  static PrivateSessions* Get() { static PrivateSessions sessions; return &sessions; }
  std::optional<std::string> NameForOffer(Profile*, std::string) { return live; }
};
struct Core {
  TabState* offered;
  bool expired = false;
  TabState* FindOfferedInOffers(std::string id) { assert(id == "offer"); return offered; }
  void ExpireOffer(int id) { assert(id == 7); expired = true; }
};
std::string Text(std::string name, std::string_view key) { return key == "profile" ? name : "offer"; }
int main() {
  auto contents = std::make_unique<TabState>();
  Core core_{contents.get()};
  bool delivered = false;
  auto retry = [&]([[maybe_unused]] int tries, [[maybe_unused]] std::string payload) {
""" + checks + r"""
    delivered = true;
  };
  PrivateSessions::Get()->live = "private-2@";
  retry(1, "private-1@");
  assert(!delivered && core_.expired);
  core_.expired = false;
  core_.offered = nullptr;
  retry(2, "private-2@");
  assert(!delivered && !core_.expired);
  core_.offered = contents.get();
  retry(3, "private-2@");
  assert(delivered && !core_.expired);
}
""")

    def test_web_modals_follow_the_live_host_before_navigation_commits(self):
        source = (REPO / 'engine/chromium/src/chrome/browser/ardia/ac_page_commands.cc').read_text()
        start = source.index('void RefreshWebModalDialogs(')
        refresh = source[start:source.index('\n}', start) + 2]
        self.compile_and_run(r"""
#include <cassert>
#include <functional>
#include <optional>

std::function<void()> pending;
constexpr int FROM_HERE = 0;
namespace base {
template<class T> struct WeakPtr {
  T* value;
  T* get() const { return value->alive ? value : nullptr; }
  explicit operator bool() const { return get(); }
  T* operator->() const { assert(get()); return get(); }
};
template<class F, class T> auto BindOnce(F f, T page) { return [=] { f(page); }; }
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() {
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostNonNestableTask(int, std::function<void()> task) { pending = task; }
};
}
namespace content {
enum class Visibility { HIDDEN, OCCLUDED, VISIBLE };
struct WebContents {
  bool alive = true, active = true, attached = true;
  std::optional<bool> shown = true;
  int host = 1, dialog_host = 0;
  Visibility visibility = Visibility::HIDDEN;
  base::WeakPtr<WebContents> GetWeakPtr() { return {this}; }
  Visibility GetVisibility() { return visibility; }
  void UpdateWebContentsVisibility(Visibility next) {
    assert(dialog_host == host);
    visibility = next;
  }
};
}
namespace ardiacore {
auto ShownByHost(content::WebContents* page) { return page->shown; }
}
namespace web_modal {
struct WebContentsModalDialogManager {
  content::WebContents* page;
  static WebContentsModalDialogManager* FromWebContents(content::WebContents* page) {
    static WebContentsModalDialogManager manager;
    manager.page = page;
    return &manager;
  }
  bool IsDialogActive() { return page->active; }
  bool delegate() { return page->attached; }
  void UpdateDialogHost() { page->dialog_host = page->host; }
};
}
""" + refresh + r"""
int main() {
  using content::Visibility;
  content::WebContents page;
  page.active = false;
  RefreshWebModalDialogs(&page);
  assert(!pending);
  page.active = true;
  RefreshWebModalDialogs(&page);
  assert(pending && !page.dialog_host);
  page.host = 2;
  pending();
  assert(page.dialog_host == 2 && page.visibility == Visibility::VISIBLE);
  for (int scenario = 0; scenario < 6; ++scenario) {
    page = {};
    RefreshWebModalDialogs(&page);
    if (scenario == 0) page.alive = false;
    if (scenario == 1) page.active = false;
    if (scenario == 2) page.shown = false;
    if (scenario == 3) page.attached = false;
    if (scenario == 4) page.visibility = Visibility::OCCLUDED;
    if (scenario == 5) page.shown.reset();
    const auto before = page.visibility;
    pending();
    assert(page.dialog_host == (scenario < 4 ? 0 : 1));
    assert(page.visibility == before);
  }
}
""")

    def compile_and_run(self, program, *flags):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-webui-process-') as scratch:
            unit = pathlib.Path(scratch, 'program.cc')
            unit.write_text(program)
            binary = pathlib.Path(scratch, 'program')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', *flags, '-I', str(SOURCE),
                                    str(unit), '-o', str(binary)], capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class LayoutSyncTests(unittest.TestCase):
    def test_the_layout_and_surface_sync_program_passes(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-layout-sync-') as scratch:
            binary = pathlib.Path(scratch, 'layout_sync_test')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(SOURCE),
                                    str(DESKTOP / 'ac_desktop_layout_sync.cc'), str(ROOT / 'tests/layout_sync_test.cc'),
                                    '-o', str(binary)], capture_output=True, text=True, timeout=180)

            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)


class PagerEngineTests(unittest.TestCase):
    def test_the_pager_spring_and_gesture_router_match_the_mac_pager(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-pager-') as scratch:
            binary = pathlib.Path(scratch, 'pager_engine_test')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-Wconversion', '-Wshadow',
                                    '-I', str(SOURCE), str(ROOT / 'tests' / 'pager_engine_test.cc'), '-o', str(binary)],
                                   capture_output=True, text=True, timeout=180)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
            self.assertIn('0 failure(s)', ran.stdout)

    def test_the_pager_constants_are_the_old_mac_pagers(self):
        spring = (DESKTOP / 'ac_desktop_pager_spring.h').read_text()
        expected = {'kTrackingScale': 0.5, 'kRubberDimension': 255.0, 'kRubberCoefficient': 0.15, 'kFlickVelocity': 5.0,
                    'kRestDisplacement': 0.003, 'kRestSpeed': 0.1, 'kHistoryWindow': 0.1}
        for desktop, value in expected.items():
            with self.subTest(constant=desktop):
                desktop_value = float(re.search(rf'inline constexpr double {desktop} = ([0-9.]+);', spring).group(1))
                self.assertEqual(desktop_value, value)
        self.assertIn('inline constexpr double kOmega = 2 * std::numbers::pi / 0.25;', spring)



def compiler_is_clang(compiler):
    found = subprocess.run([compiler, '--version'], capture_output=True, text=True, timeout=60)
    return 'clang' in found.stdout


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class TabRevealTests(unittest.TestCase):
    def build_and_run(self, scratch, name, extra):
        compiler = os.environ.get('CXX', 'c++')
        flags = ['-std=c++20', '-Wall', '-Wextra', '-Werror', '-Wconversion']
        if compiler_is_clang(compiler):
            flags += ['-Wshorten-64-to-32', '-Wunsafe-buffer-usage']
        binary = pathlib.Path(scratch, name)
        built = subprocess.run([compiler, *flags, *extra, '-I', str(SOURCE), str(ROOT / 'tests/tab_reveal_test.cc'), '-o',
                                str(binary)], capture_output=True, text=True, timeout=300)
        self.assertEqual(built.returncode, 0, built.stderr)
        ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertRegex(ran.stdout, r'^\d+ tests, \d+ checks, 0 failures$')

    def test_the_coordinator_passes_its_unit_tests(self):
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-reveal-') as scratch:
            self.build_and_run(scratch, 'tab_reveal_test', ['-O1'])

    def test_the_coordinator_passes_under_sanitizers(self):
        compiler = os.environ.get('CXX', 'c++')
        sanitize = ['-g', '-fsanitize=address,undefined', '-fno-sanitize-recover=all']
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-reveal-san-') as scratch:
            probe = pathlib.Path(scratch, 'probe.cc')
            probe.write_text('int main() { return 0; }\n')
            linked = subprocess.run([compiler, *sanitize, str(probe), '-o', str(pathlib.Path(scratch, 'probe'))],
                                    capture_output=True, text=True, timeout=120)
            if linked.returncode != 0:
                self.skipTest('the compiler has no address and undefined sanitizers')
            self.build_and_run(scratch, 'tab_reveal_test_sanitized', sanitize)


HOLD_OPS = ('holdNavigationsUntilRulesetsOf', 'releaseNavigationHold', 'releaseNavigationHoldReady')


class RulesetHoldTests(unittest.TestCase):
    def build_and_run(self, scratch, name, extra):
        compiler = os.environ.get('CXX', 'c++')
        flags = ['-std=c++20', '-Wall', '-Wextra', '-Werror', '-Wconversion']
        if compiler_is_clang(compiler):
            flags += ['-Wshorten-64-to-32', '-Wunsafe-buffer-usage']
        binary = pathlib.Path(scratch, name)
        built = subprocess.run([compiler, *flags, *extra, '-I', str(SOURCE), str(ROOT / 'tests/ruleset_hold_policy_test.cc'),
                                '-o', str(binary)], capture_output=True, text=True, timeout=300)
        self.assertEqual(built.returncode, 0, built.stderr)
        ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=120)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertRegex(ran.stdout, r'^8 tests, \d+ checks, 0 failures$')

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_the_hold_state_machine_walks_every_reachable_sequence(self):
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-ruleset-hold-') as scratch:
            self.build_and_run(scratch, 'ruleset_hold_policy_test', ['-O1'])

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_the_hold_state_machine_passes_under_sanitizers(self):
        compiler = os.environ.get('CXX', 'c++')
        sanitize = ['-O1', '-g', '-fsanitize=address,undefined', '-fno-sanitize-recover=all']
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-ruleset-hold-san-') as scratch:
            probe = pathlib.Path(scratch, 'probe.cc')
            probe.write_text('int main() { return 0; }\n')
            linked = subprocess.run([compiler, *sanitize, str(probe), '-o', str(pathlib.Path(scratch, 'probe'))],
                                    capture_output=True, text=True, timeout=120)
            if linked.returncode != 0:
                self.skipTest('the compiler has no address and undefined sanitizers')
            self.build_and_run(scratch, 'ruleset_hold_policy_test_sanitized', sanitize)

    def test_the_deadline_and_unheld_schemes_match_the_mac_hold(self):
        mac = (REPO / 'engine/ardiacore/src/ardia/core/ac_navigation_hold.mm').read_text()
        seconds = int(re.search(r'constexpr base::TimeDelta kDeadline = base::Seconds\((\d+)\);', mac).group(1))
        policy = (DESKTOP / 'ac_desktop_ruleset_hold_policy.h').read_text()
        self.assertIn(f'inline constexpr int64_t kDeadlineMs = {seconds * 1000};', policy)
        held = mac[mac.index('bool IsHeld(const GURL& url) {'):]
        held = held[:held.index('\n}\n')]
        mac_schemes = {'kExtensionScheme': 'chrome-extension', 'kChromeUIScheme': 'chrome',
                       'kChromeUIUntrustedScheme': 'chrome-untrusted', 'kChromeDevToolsScheme': 'devtools',
                       'kAboutScheme': 'about'}
        named = re.findall(r'SchemeIs\((?:[a-z]+::)?(k[A-Za-z]+)\)', held)
        self.assertEqual(sorted(named), sorted(mac_schemes))
        listed = re.search(r'kUnheldSchemes = \{([^}]*)\}', policy).group(1)
        self.assertEqual(sorted(re.findall(r'"([a-z-]+)"', listed)), sorted(mac_schemes.values()))
        linux = (LINUX / 'ac_linux_site_controls.cc').read_text()
        self.assertIn('return ardia::desktop_ruleset_hold::HoldsScheme(scheme);', linux)

    def test_both_hosts_ask_the_app_which_address_copy_link_address_copies(self):
        patches = REPO / 'engine/patches'
        steps = (patches / 'series').read_text().splitlines()
        self.assertIn('chromium chromium-link-to-copy.patch linux,win', steps)
        patch = (patches / 'chromium-link-to-copy.patch').read_text()
        self.assertIn('-      WriteURLToClipboard(params_.unfiltered_link_url, id);', patch)
        self.assertIn('? g_ardia_link_to_copy(source_web_contents_,', patch)
        hook = (DESKTOP / 'ac_desktop_link_to_copy.cc').read_text()
        self.assertIn('question.Set("question", "linkToCopy");', hook)
        self.assertIn('return cleaned.is_valid() && cleaned.SchemeIsHTTPOrHTTPS() ? cleaned : link;', hook)
        app_host = (LINUX / 'ac_linux_app_host.cc').read_text()
        start = app_host[app_host.index('bool StartLibrary('):]
        start = start[:start.index('const int32_t status = CallIntoApp(start_fn')]
        self.assertIn('ardia::desktop::InstallDesktopLinkToCopy(', start)
        menus = (WIN / 'context_menu.cc').read_text()
        self.assertIn('ardia::desktop::InstallDesktopLinkToCopy(base::BindRepeating(&AskQuestion));',
                      menus[menus.index('void InstallHostedPageMenus() {'):])

    def test_both_hosts_install_the_hold_once_through_the_shared_throttle_hook(self):
        assigning = []
        for tree in (REPO / 'engine/ardiacore-linux/src', SOURCE, REPO / 'scripts/windows/engine/src'):
            for path in sorted(tree.rglob('*.cc')):
                if re.search(r'\bg_ardia_linux_navigation_throttles\s*=', path.read_text()):
                    assigning.append(path.name)
        self.assertEqual(assigning, ['ac_desktop_ruleset_hold.cc'])
        linux_hold = (LINUX / 'ac_linux_navigation_hold.cc').read_text()
        self.assertIn('ardia::desktop::AddDesktopNavigationThrottleSource(&MaybeAddHoldThrottle);', linux_hold)
        app_host = (LINUX / 'ac_linux_app_host.cc').read_text()
        start = app_host[app_host.index('bool StartLibrary('):]
        start = start[:start.index('const int32_t status = CallIntoApp(start_fn')]
        self.assertIn('ardia::desktop::InstallDesktopNavigationHold();', start)
        win_host = (WIN / 'host.cc').read_text()
        win_start = win_host[win_host.index('void Host::Start() {'):win_host.index('void Host::Stop() {')]
        self.assertIn('ardia::desktop::InstallDesktopNavigationHold();', win_start)
        glue = (DESKTOP / 'ac_desktop_ruleset_hold.cc').read_text()
        self.assertIn('g_ardia_linux_navigation_throttles = &AddDesktopNavigationThrottles;', glue)
        self.assertIn('Sources().RunAll(registry);', glue)
        self.assertIn('if (!source || std::find(sources_.begin(), sources_.end(), source) !=',
                      (DESKTOP / 'ac_desktop_ruleset_hold_policy.h').read_text())

    def test_holds_end_on_their_deadline_and_with_their_profile(self):
        glue = (DESKTOP / 'ac_desktop_ruleset_hold.cc').read_text()
        guard = glue[glue.index('class HoldGuard : public ProfileObserver {'):]
        guard = guard[:guard.index('\n};\n')]
        self.assertIn('observation_.Observe(profile);', guard)
        self.assertIn('Arm(policy::kDeadlineMs);', guard)
        self.assertIn('deadline_.Start(FROM_HERE, base::Milliseconds(delay_ms),', guard)
        passed = glue[glue.index('void HoldGuard::DeadlinePassed() {'):]
        passed = passed[:passed.index('\n}\n')]
        self.assertIn('Holds().RemainingMs(profile_, NowMs())', passed)
        self.assertRegex(passed, r'if \(left && \*left > 0\) \{\s*Arm\(\*left\);\s*return;')
        self.assertTrue(passed.rstrip().endswith('EndOverdueHolds();'))
        begin = glue[glue.index('bool HoldDesktopNavigationsForRulesets('):]
        self.assertRegex(begin, r'const int64_t began_ms = NowMs\(\);\s*return Holds\(\)\.Begin\(original, extension_id, began_ms,')
        gone = guard[guard.index('void OnProfileWillBeDestroyed('):]
        self.assertLess(gone.index('observation_.Reset();'), gone.index('EndHold(profile_, policy::Ending::kProfileGone'))
        self.assertIn('deadline_.Stop();', gone)
        self.assertRegex(glue, r'std::make_unique<HoldGuard>\(original\)\);')
        self.assertIn('BindOnce(&HoldThrottle::ResumeHeld,', glue)
        self.assertIn('base::WeakPtr<HoldThrottle>', glue)
        self.assertNotIn('base::Unretained', glue)

    def test_the_shared_profile_ops_answer_every_hold_op(self):
        ops = (DESKTOP / 'ac_desktop_profile_ops.cc').read_text()
        dispatch = ops[ops.index('void DispatchDesktopProfileOp('):]
        handled = dispatch[dispatch.index('if (op == "holdNavigationsUntilRulesetsOf" ||'):]
        handled = handled[:handled.index('  if (op == "fetchIcon") {')]
        for op in HOLD_OPS:
            self.assertIn(f'op == "{op}"', handled)
        for call in ('HoldDesktopNavigationsForRulesets(target, extension_id);',
                     'ReleaseDesktopNavigationHold(target, StringArg(args, "reason"));',
                     'ReleaseDesktopNavigationHoldReady(target);'):
            self.assertIn(call, handled)
        unsupported = json.loads((REPO / 'engine/desktop-unsupported-ops.json').read_text())
        for platform in ('linux', 'windows'):
            for op in HOLD_OPS:
                with self.subTest(platform=platform, op=op):
                    self.assertNotIn(f'profile.{op}', unsupported[platform])


WIN_QUIT_HARNESS = r'''#include <cassert>
#include <cstdint>
#include <cstdio>
#include <functional>
#include <memory>
#include <string>
#include <string_view>
#include <type_traits>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_quit_stall.h"

#define FROM_HERE 0
struct NullLog {
  template <class T> NullLog& operator<<(const T&) { return *this; }
};
#define LOG(severity) NullLog()

int64_t now_ms = 0;
bool trying_to_quit = true;
int exits_ignoring_unload = 0;
int blocking_downloads = 0;
bool dialog_waiting = false;
uint64_t open_tabs = 3;
uint64_t answered = 0;
std::vector<bool> reads_asked;
std::vector<std::string> emitted;

namespace base {
struct TimeDelta {
  int64_t ms = 0;
  int64_t InMilliseconds() const { return ms; }
};
constexpr TimeDelta Milliseconds(int64_t ms) { return {ms}; }
struct TimeTicks {
  int64_t ms = 0;
  static TimeTicks Now() { return {now_ms}; }
  TimeDelta operator-(const TimeTicks& other) const { return {ms - other.ms}; }
};
template <class T> struct NoDestructor {
  static_assert(!std::is_trivially_destructible_v<T>,
                "T is trivially destructible; please use a function-local static of type T directly instead");
  T value{};
  T& operator*() { return value; }
};
struct CallbackListSubscription {
  CallbackListSubscription() = default;
  CallbackListSubscription(CallbackListSubscription&&) = default;
  CallbackListSubscription& operator=(CallbackListSubscription&&) = default;
  ~CallbackListSubscription() {}
};
inline std::function<void()> BindRepeating(void (*fn)()) { return fn; }
inline std::function<void(bool)> BindRepeating(void (*fn)(bool)) { return fn; }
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
struct DictValue {
  std::string event;
  void Set(std::string_view, std::string_view value) { event = std::string(value); }
};
}

namespace browser_shutdown {
bool IsTryingToQuit() { return trying_to_quit; }
}
std::function<void(bool)> closing_all_browsers;
namespace chrome {
void ExitIgnoreUnloadHandlers() { ++exits_ignoring_unload; }
base::CallbackListSubscription AddClosingAllBrowsersCallback(std::function<void(bool)> fn) {
  closing_all_browsers = std::move(fn);
  return {};
}
}

enum class KeepAliveOrigin { APP_CONTROLLER };
enum class KeepAliveRestartOption { DISABLED };
struct ScopedKeepAlive {
  ScopedKeepAlive(KeepAliveOrigin, KeepAliveRestartOption) {}
};
std::unique_ptr<ScopedKeepAlive>& KeepAlive() {
  static std::unique_ptr<ScopedKeepAlive> keep_alive;
  return keep_alive;
}
void Emit(std::string_view, base::DictValue payload) { emitted.push_back(payload.event); }

namespace ardia::desktop {
struct CommittedQuitWatch {
  CommittedQuitState Read(bool host_asks_about_downloads) const {
    reads_asked.push_back(host_asks_about_downloads);
    return {.dialog_waiting = dialog_waiting ||
                              NativeDownloadsPromptMayWait(host_asks_about_downloads, blocking_downloads),
            .open = open_tabs,
            .answered = answered};
  }
};
}

namespace {
WINDOWS_QUIT_WATCH
}

constexpr int kTicksToBound =
    static_cast<int>(ardia::desktop::kCommittedQuitStallLimitMs / ardia::desktop::kCommittedQuitStallCheckMs);

void Tick(int ticks) {
  for (int tick = 0; tick < ticks; ++tick) {
    now_ms += QuitStillGoingWatch().every_ms;
    QuitStillGoingWatch().Fire();
  }
}

int main() {
  WatchQuitCancelled();
  assert(QuitStillGoingWatch().running && QuitStillGoingWatch().every_ms == ardia::desktop::kCommittedQuitStallCheckMs);
  Tick(kTicksToBound - 1);
  assert(exits_ignoring_unload == 0);
  Tick(1);
  assert(exits_ignoring_unload == 1 && !QuitWatch());
  Tick(kTicksToBound * 3);
  assert(exits_ignoring_unload == 1);

  blocking_downloads = 2;
  WatchQuitCancelled();
  Tick(60 * 60 * 4);
  assert(exits_ignoring_unload == 1 && QuitWatch());
  blocking_downloads = 0;
  Tick(kTicksToBound - 1);
  assert(exits_ignoring_unload == 1);
  Tick(1);
  assert(exits_ignoring_unload == 2);

  WatchQuitCancelled();
  for (int tab = 0; tab < 40; ++tab) {
    Tick(2);
    ++answered;
  }
  Tick(kTicksToBound);
  assert(exits_ignoring_unload == 2);
  Tick(1);
  assert(exits_ignoring_unload == 3);

  dialog_waiting = true;
  WatchQuitCancelled();
  Tick(kTicksToBound * 10);
  assert(exits_ignoring_unload == 3);
  trying_to_quit = false;
  Tick(1);
  assert(!QuitStillGoingWatch().running && !QuitWatch() && !QuitStall().counting());
  assert(!emitted.empty() && emitted.back() == "quitCancelled" && KeepAlive());
  assert(exits_ignoring_unload == 3);

  for (bool asked : reads_asked) assert(!asked);
  std::printf("windows quit watch passed\\n");
  return 0;
}
'''


class CommittedQuitStallTests(unittest.TestCase):
    def build_and_run(self, scratch, name, extra):
        compiler = os.environ.get('CXX', 'c++')
        flags = ['-std=c++20', '-Wall', '-Wextra', '-Werror', '-Wconversion']
        if compiler_is_clang(compiler):
            flags += ['-Wshorten-64-to-32']
        binary = pathlib.Path(scratch, name)
        built = subprocess.run([compiler, *flags, *extra, '-I', str(SOURCE), str(ROOT / 'tests/quit_stall_test.cc'),
                                '-o', str(binary)], capture_output=True, text=True, timeout=300)
        self.assertEqual(built.returncode, 0, built.stderr)
        ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=120)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertRegex(ran.stdout, r'^8 tests, \d+ checks, 0 failures$')

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_a_stalled_committed_quit_ends_at_the_bound_and_never_while_a_dialog_waits(self):
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-quit-stall-') as scratch:
            self.build_and_run(scratch, 'quit_stall_test', ['-O1'])

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_windows_waits_out_its_native_downloads_prompt_and_ends_a_stalled_quit(self):
        win = (WIN / 'main.cc').read_text()
        start = win.index('constexpr base::TimeDelta kQuitCheckEvery =')
        end = win.index('\n}\n\nvoid QuitApp() {', start)
        with tempfile.TemporaryDirectory(prefix='ardia-win-quit-stall-') as scratch:
            unit = pathlib.Path(scratch, 'win_quit.cc')
            unit.write_text(WIN_QUIT_HARNESS.replace('WINDOWS_QUIT_WATCH', win[start:end]))
            binary = pathlib.Path(scratch, 'win_quit')
            compiler = os.environ.get('CXX', 'c++')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(SOURCE), str(unit),
                                    '-o', str(binary)], capture_output=True, text=True, timeout=300)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
            self.assertIn('windows quit watch passed', ran.stdout)

    def test_both_hosts_bound_their_committed_quit_and_drop_it_when_the_quit_ends(self):
        linux = (LINUX / 'ac_linux_app_host.cc').read_text()
        win = (WIN / 'main.cc').read_text()
        core = (DESKTOP / 'ac_desktop_host_core.cc').read_text()
        self.assertIn('TabModalDialogManager::FromWebContents', core)
        self.assertIn('HasDialogOrPendingDialog()', core)
        self.assertRegex(core, r'AppModalDialogQueue::GetInstance\(\)\s*->HasActiveDialog\(\)')
        self.assertRegex(core, r'NativeDownloadsPromptMayWait\(\s*host_asks_about_downloads,\s*'
                               r'DownloadCoreService::BlockingShutdownCountAllProfiles\(\)\)')
        self.assertIn('void BeforeUnloadFired(bool proceed) override { ++*answered_; }', core)
        self.assertIn('state.answered = answered_;', core)
        commit = linux[linux.index('  void CommitQuit(bool restart) {'):]
        commit = commit[:commit.index('\n  }\n')]
        self.assertIn('WatchCommittedQuit(restart);', commit)
        check = linux[linux.index('  void CheckCommittedQuit() {'):]
        check = check[:check.index('\n  }\n')]
        self.assertRegex(check, r'committed_quit_stall_\.Advance\(\s*elapsed_ms,\s*'
                                r'committed_quit_watch_->Read\(ardia::LinuxQuitAsksAboutDownloads\(\)\)\)')
        self.assertIn('chrome::ExitIgnoreUnloadHandlers();', check)
        self.assertIn('chrome::RelaunchIgnoreUnloadHandlers();', check)
        for name in ('  void StopLibrary() {', '  void FailStart(const std::string& reason) {',
                     '  void OnClosingAllBrowsers(bool closing) {'):
            body = linux[linux.index(name):]
            self.assertIn('StopWatchingCommittedQuit();', body[:body.index('\n  }\n')], name)
        watch = win[win.index('void WatchQuitCancelled() {'):]
        self.assertIn('QuitStall().Commit(QuitWatch()->Read(kWindowsAsksAboutDownloadsItself));', watch[:watch.index('\n}\n')])
        self.assertIn('constexpr bool kWindowsAsksAboutDownloadsItself = false;', win)
        still = win[win.index('void CheckQuitStillGoing() {'):]
        still = still[:still.index('\n}\n')]
        self.assertRegex(still, r'QuitStall\(\)\.Advance\(elapsed_ms,\s*QuitWatch\(\)->Read\(kWindowsAsksAboutDownloadsItself\)\)')
        self.assertIn('chrome::ExitIgnoreUnloadHandlers();', still)
        cancelled = win[win.index('void QuitWasCancelled() {'):]
        self.assertIn('QuitStall().Stop();', cancelled[:cancelled.index('\n}\n')])
        self.assertIn('QuitApp();', win[win.index('void QuitAppWithExitCode('):])
        quit_app = win[win.index('void QuitApp() {'):]
        quit_app = quit_app[:quit_app.index('\n}\n')]
        self.assertLess(quit_app.index('WatchQuitCancelled();'), quit_app.index('chrome::CloseAllBrowsersAndQuit();'))


class DesktopProfileOpsTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_profile_info_set_flag_warm_spare_load_and_fetch_icon_policy(self):
        core = (DESKTOP / 'ac_desktop_host_core.cc').read_text()
        create = core[core.index('Browser* DesktopHostCore::CreateHostedBrowser('):]
        prepare = create[create.index('{') + 1:create.index('  Browser* browser = nullptr;')]
        source = (DESKTOP / 'ac_desktop_profile_ops.cc').read_text()
        helpers = source[source.index('bool BoolPref('):source.index('constexpr base::TimeDelta kIconFetchTimeout')]
        icon_helpers = source[source.index('base::DictValue NoIconDict('):source.index('class DesktopIconFetch')]
        dispatch = source[source.index('void DispatchDesktopProfileOp('):source.index('  if (op == "clearBrowsingData"')]
        program = r"""
#include <algorithm>
#include <cassert>
#include <cmath>
#include <cstdint>
#include <functional>
#include <limits>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <tuple>
#include <type_traits>
#include <utility>
#include <variant>
#include <vector>

#define FROM_HERE 0

namespace base {
struct FilePath {
  std::string value;
  FilePath() = default;
  explicit FilePath(std::string v) : value(std::move(v)) {}
  FilePath BaseName() const {
    const size_t slash = value.find_last_of('/');
    return FilePath(slash == std::string::npos ? value : value.substr(slash + 1));
  }
  bool operator==(const FilePath& other) const = default;
  bool operator<(const FilePath& other) const { return value < other.value; }
};

struct Value {
  std::variant<std::monostate, bool, int, double, std::string> data;
  Value() = default;
  explicit Value(bool v) : data(v) {}
  explicit Value(int v) : data(v) {}
  explicit Value(double v) : data(v) {}
  explicit Value(std::string v) : data(std::move(v)) {}
  bool is_bool() const { return std::holds_alternative<bool>(data); }
  bool GetBool() const { return std::get<bool>(data); }
};

class DictValue {
 public:
  void Set(std::string_view key, bool v) { entries_[std::string(key)] = Value(v); }
  void Set(std::string_view key, int v) { entries_[std::string(key)] = Value(v); }
  void Set(std::string_view key, double v) { entries_[std::string(key)] = Value(v); }
  void Set(std::string_view key, std::string v) { entries_[std::string(key)] = Value(std::move(v)); }
  void Set(std::string_view key, std::string_view v) { entries_[std::string(key)] = Value(std::string(v)); }
  void Set(std::string_view key, const char* v) { entries_[std::string(key)] = Value(std::string(v)); }
  const std::string* FindString(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    return it != entries_.end() && std::holds_alternative<std::string>(it->second.data)
               ? &std::get<std::string>(it->second.data)
               : nullptr;
  }
  std::optional<bool> FindBool(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    return it != entries_.end() && std::holds_alternative<bool>(it->second.data)
               ? std::optional<bool>(std::get<bool>(it->second.data))
               : std::nullopt;
  }
  std::optional<int> FindInt(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    return it != entries_.end() && std::holds_alternative<int>(it->second.data)
               ? std::optional<int>(std::get<int>(it->second.data))
               : std::nullopt;
  }
  std::optional<double> FindDouble(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    if (it == entries_.end()) return std::nullopt;
    if (std::holds_alternative<double>(it->second.data)) return std::get<double>(it->second.data);
    if (std::holds_alternative<int>(it->second.data)) return static_cast<double>(std::get<int>(it->second.data));
    return std::nullopt;
  }
  size_t size() const { return entries_.size(); }
 private:
  std::map<std::string, Value> entries_;
};

template <typename Signature>
class OnceCallback;
template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  OnceCallback() = default;
  template <typename Fn>
  OnceCallback(Fn fn)
      : fn_([box = std::make_shared<std::decay_t<Fn>>(std::move(fn))](Args... args) {
          return (*box)(std::forward<Args>(args)...);
        }) {}
  explicit operator bool() const { return static_cast<bool>(fn_); }
  R Run(Args... args) && { return fn_(std::forward<Args>(args)...); }
 private:
  std::function<R(Args...)> fn_;
};

template <typename Signature>
class RepeatingCallback;
template <typename R, typename... Args>
class RepeatingCallback<R(Args...)> {
 public:
  RepeatingCallback() = default;
  template <typename Fn>
  RepeatingCallback(Fn fn) : fn_(std::move(fn)) {}
  explicit operator bool() const { return static_cast<bool>(fn_); }
  R Run(Args... args) const { return fn_(std::forward<Args>(args)...); }
 private:
  std::function<R(Args...)> fn_;
};

template <typename Fn, typename... Bound>
auto BindOnce(Fn fn, Bound&&... bound) {
  return [fn, tup = std::make_tuple(std::forward<Bound>(bound)...)](auto&&... call_args) mutable {
    return std::apply(
        [&](auto&&... b) { return fn(std::move(b)..., std::forward<decltype(call_args)>(call_args)...); },
        std::move(tup));
  };
}
}

namespace ardia::desktop_paths {
std::string Text(const base::FilePath& path) { return path.value; }
}

namespace password_manager::prefs {
constexpr char kCredentialsEnableService[] = "credentials_enable_service";
}

namespace prefs {
constexpr char kDownloadBubblePartialViewEnabled[] = "download_bubble.partial_view_enabled";
}

namespace autofill::prefs {
constexpr char kAutofillProfileEnabled[] = "autofill.profile_enabled";
constexpr char kAutofillCreditCardEnabled[] = "autofill.credit_card_enabled";
}

class PrefService {
 public:
  struct Preference {
    base::Value value;
    const base::Value* GetValue() const { return &value; }
  };
  void RegisterBool(std::string name, bool value) { prefs_[std::move(name)] = Preference{base::Value(value)}; }
  const Preference* FindPreference(const char* name) const {
    auto it = prefs_.find(name);
    return it == prefs_.end() ? nullptr : &it->second;
  }
  void SetBoolean(const char* name, bool value) {
    auto it = prefs_.find(name);
    if (it != prefs_.end()) it->second.value = base::Value(value);
  }
  int preload_state = 0;
 private:
  std::map<std::string, Preference> prefs_;
};

namespace prefetch {
enum class PreloadPagesState { kNoPreloading = 0, kStandardPreloading = 1 };
PreloadPagesState GetPreloadPagesState(const PrefService& prefs) {
  return prefs.preload_state == 0 ? PreloadPagesState::kNoPreloading : PreloadPagesState::kStandardPreloading;
}
void SetPreloadPagesState(PrefService* prefs, PreloadPagesState state) {
  prefs->preload_state = state == PreloadPagesState::kStandardPreloading ? 1 : 0;
}
}

struct Profile {
  base::FilePath path;
  bool off_the_record = false;
  bool shutdown_started = false;
  PrefService prefs;
  Profile* otr = nullptr;
  base::FilePath GetPath() const { return path; }
  base::FilePath GetBaseName() const { return path.BaseName(); }
  bool IsOffTheRecord() const { return off_the_record; }
  bool ShutdownStarted() const { return shutdown_started; }
  PrefService* GetPrefs() { return &prefs; }
  Profile* GetPrimaryOTRProfile(bool) { return otr; }
};

struct ProfileManager {
  std::map<base::FilePath, Profile*> loaded;
  Profile* GetProfileByPath(const base::FilePath& path) const {
    auto it = loaded.find(path);
    return it == loaded.end() ? nullptr : it->second;
  }
};

struct BrowserProcess {
  ProfileManager* manager = nullptr;
  ProfileManager* profile_manager() { return manager; }
};
BrowserProcess* g_browser_process = nullptr;

namespace content {
struct SpareRenderProcessHostManager {
  std::vector<Profile*> warmed;
  static SpareRenderProcessHostManager& Get() {
    static SpareRenderProcessHostManager instance;
    return instance;
  }
  void WarmupSpare(Profile* profile) { warmed.push_back(profile); }
};
}

namespace network::SimpleURLLoader {
constexpr size_t kMaxBoundedStringDownloadSize = 1024 * 1024;
}

struct GURL {
  std::string spec;
  explicit GURL(std::string s) : spec(std::move(s)) {}
  bool SchemeIsHTTPOrHTTPS() const { return spec.starts_with("http://") || spec.starts_with("https://"); }
};

namespace blink {
bool IsSupportedImageMimeType(std::string_view mime) { return mime == "image/avif"; }
}

namespace crx_file::id_util {
bool IdIsValid(std::string_view id) {
  return id.size() == 32 && std::all_of(id.begin(), id.end(), [](char c) { return c >= 'a' && c <= 'p'; });
}
}

namespace net {
bool SniffMimeTypeFromLocalData(std::string_view body, std::string* out) {
  if (body.starts_with("\x89PNG")) {
    *out = "image/png";
    return true;
  }
  return false;
}
}

namespace ardia::desktop {

using ProfileDirectoryFn = base::RepeatingCallback<std::optional<std::string>(std::string_view)>;
using DesktopProfileCallback = base::OnceCallback<void(Profile*)>;
using DesktopProfileOpReply = base::OnceCallback<void(base::DictValue)>;

struct ParsedDesktopProfile {
  std::string directory;
  bool off_the_record = false;
};

struct DesktopProfileOpOptions {
  ProfileDirectoryFn profile_directory;
  base::RepeatingCallback<bool()> is_shutting_down;
};

struct DesktopPrivateSessions {
  std::set<std::string> released;
  std::set<Profile*> ending;
  static DesktopPrivateSessions* Get() {
    static DesktopPrivateSessions instance;
    return &instance;
  }
  bool IsReleased(std::string_view name) const { return released.contains(std::string(name)); }
  bool IsEnding(Profile* profile) const { return ending.contains(profile); }
};

base::DictValue OkDict() {
  base::DictValue d;
  d.Set("ok", true);
  return d;
}

base::DictValue ErrorDict(std::string_view message) {
  base::DictValue d;
  d.Set("error", message);
  return d;
}

std::string StringArg(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

std::optional<ParsedDesktopProfile> ParseDesktopProfile(std::string_view name, ProfileDirectoryFn) {
  if (name.find("..") != std::string_view::npos || name.find('/') != std::string_view::npos) {
    return std::nullopt;
  }
  ParsedDesktopProfile parsed;
  std::string_view original = name;
  if (const size_t at = name.find('@'); at != std::string_view::npos) {
    parsed.off_the_record = true;
    original = name.substr(at + 1);
  }
  parsed.directory = (original.empty() || original == "Default") ? "Default" : "Profile " + std::string(original);
  return parsed;
}

base::FilePath DesktopProfilePath(ProfileManager*, const ParsedDesktopProfile& parsed) {
  return base::FilePath("/data/" + parsed.directory);
}

Profile* g_resolved_profile = nullptr;
std::vector<std::string> g_resolve_calls;
void ResolveDesktopProfile(std::string_view name,
                           bool create_otr_if_needed,
                           DesktopProfileCallback done,
                           ProfileDirectoryFn = {}) {
  assert(!create_otr_if_needed);
  g_resolve_calls.emplace_back(name);
  std::move(done).Run(g_resolved_profile);
}

std::vector<std::pair<std::string, size_t>> g_icon_fetches;
void StartDesktopIconFetch(GURL target,
                           size_t max_bytes,
                           DesktopProfileOpReply done,
                           base::RepeatingCallback<bool()>,
                           Profile* profile) {
  if (!profile) {
    base::DictValue d;
    d.Set("bytes", false);
    std::move(done).Run(std::move(d));
    return;
  }
  g_icon_fetches.emplace_back(target.spec, max_bytes);
  base::DictValue d;
  d.Set("bytes", true);
  d.Set("data", "AQID");
  std::move(done).Run(std::move(d));
}

std::vector<std::tuple<std::string, Profile*, std::string>> g_navigation_hold_calls;
bool HoldDesktopNavigationsForRulesets(Profile* profile, const std::string& extension_id) {
  g_navigation_hold_calls.emplace_back("hold", profile, extension_id);
  return true;
}
void ReleaseDesktopNavigationHold(Profile* profile, const std::string& reason) {
  g_navigation_hold_calls.emplace_back("release", profile, reason);
}
void ReleaseDesktopNavigationHoldReady(Profile* profile) {
  g_navigation_hold_calls.emplace_back("ready", profile, "");
}

constexpr uint64_t kMaxIconBytesArg = 1ULL << 40;

""" + helpers + icon_helpers + dispatch + r"""
  std::move(done).Run(ErrorDict("unsupported"));
}

void PrepareHostedProfile([[maybe_unused]] Profile* profile) {
""" + prepare + r"""
}

}

int main() {
  using namespace ardia::desktop;
  ProfileManager manager;
  BrowserProcess process{&manager};
  g_browser_process = &process;

  for (bool private_window : {false, true}) {
    Profile hosted;
    hosted.off_the_record = private_window;
    hosted.prefs.RegisterBool(prefs::kDownloadBubblePartialViewEnabled, true);
    PrepareHostedProfile(&hosted);
    assert(!BoolPref(&hosted, prefs::kDownloadBubblePartialViewEnabled));
  }

  Profile regular;
  regular.path = base::FilePath("/data/Default");
  regular.prefs.RegisterBool(password_manager::prefs::kCredentialsEnableService, true);
  regular.prefs.RegisterBool(autofill::prefs::kAutofillProfileEnabled, true);
  regular.prefs.RegisterBool(autofill::prefs::kAutofillCreditCardEnabled, false);
  manager.loaded[regular.path] = &regular;

  auto run = [](const base::DictValue& args) {
    base::DictValue out;
    bool called = false;
    DispatchDesktopProfileOp(args, [&](base::DictValue reply) {
      called = true;
      out = std::move(reply);
    }, {});
    assert(called);
    return out;
  };

  {
    base::DictValue req;
    req.Set("op", "info");
    req.Set("profile", "");
    const base::DictValue info = run(req);
    assert(info.size() == 8);
    assert(*info.FindString("name") == "Default");
    assert(*info.FindString("path") == "/data/Default");
    assert(info.FindBool("offTheRecord") == false);
    assert(info.FindBool("destroyed") == false);
    assert(info.FindBool("passwordsOffered") == true);
    assert(info.FindBool("addressesAutofilled") == true);
    assert(info.FindBool("cardsAutofilled") == false);
    assert(info.FindBool("preloadPages") == false);
  }

  for (const auto& [flag, expect_on] : std::vector<std::pair<const char*, bool>>{
           {"passwordsOffered", false},
           {"addressesAutofilled", false},
           {"cardsAutofilled", true},
           {"preloadPages", true}}) {
    base::DictValue set_req;
    set_req.Set("op", "setFlag");
    set_req.Set("profile", "");
    set_req.Set("flag", flag);
    set_req.Set("on", expect_on);
    assert(run(set_req).FindBool("ok") == true);
  }

  {
    base::DictValue req;
    req.Set("op", "info");
    req.Set("profile", "");
    const base::DictValue info = run(req);
    assert(info.FindBool("passwordsOffered") == false);
    assert(info.FindBool("addressesAutofilled") == false);
    assert(info.FindBool("cardsAutofilled") == true);
    assert(info.FindBool("preloadPages") == true);
  }

  {
    base::DictValue bad_flag;
    bad_flag.Set("op", "setFlag");
    bad_flag.Set("profile", "");
    bad_flag.Set("flag", "unknownFlag");
    bad_flag.Set("on", true);
    assert(*run(bad_flag).FindString("error") == "bad arguments");

    base::DictValue missing_on;
    missing_on.Set("op", "setFlag");
    missing_on.Set("profile", "");
    missing_on.Set("flag", "passwordsOffered");
    assert(*run(missing_on).FindString("error") == "bad arguments");

    base::DictValue unloaded;
    unloaded.Set("op", "info");
    unloaded.Set("profile", "Work");
    assert(*run(unloaded).FindString("error") == "profile not loaded");

    base::DictValue bad_profile;
    bad_profile.Set("op", "info");
    bad_profile.Set("profile", "../escape");
    assert(*run(bad_profile).FindString("error") == "bad arguments");
  }

  {
    base::DictValue req;
    req.Set("op", "info");
    req.Set("profile", "private-1@");
    const base::DictValue fresh = run(req);
    assert(fresh.FindBool("offTheRecord") == true);
    assert(fresh.FindBool("destroyed") == false);
    assert(*fresh.FindString("path") == "/data/Default");

    Profile otr;
    otr.path = base::FilePath("/data/Default");
    otr.off_the_record = true;
    otr.prefs.RegisterBool(password_manager::prefs::kCredentialsEnableService, true);
    regular.otr = &otr;
    const base::DictValue live_otr = run(req);
    assert(live_otr.FindBool("offTheRecord") == true);
    assert(live_otr.FindBool("destroyed") == false);
    assert(live_otr.FindBool("passwordsOffered") == true);

    DesktopPrivateSessions::Get()->ending.insert(&otr);
    assert(run(req).FindBool("destroyed") == true);
    DesktopPrivateSessions::Get()->ending.clear();
    DesktopPrivateSessions::Get()->released.insert("private-1@");
    assert(run(req).FindBool("destroyed") == true);
    DesktopPrivateSessions::Get()->released.clear();
    regular.otr = nullptr;
  }

  {
    base::DictValue warm;
    warm.Set("op", "warmSpareRenderer");
    warm.Set("profile", "");
    assert(run(warm).FindBool("ok") == true);
    assert(content::SpareRenderProcessHostManager::Get().warmed.size() == 1);
    assert(content::SpareRenderProcessHostManager::Get().warmed[0] == &regular);

    regular.shutdown_started = true;
    assert(*run(warm).FindString("error") == "profile not loaded");
    regular.shutdown_started = false;
  }

  {
    const std::string blocker = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
    base::DictValue hold;
    hold.Set("op", "holdNavigationsUntilRulesetsOf");
    hold.Set("profile", "");
    hold.Set("extensionId", blocker);
    assert(run(hold).FindBool("ok") == true);
    assert(g_navigation_hold_calls.size() == 1);
    assert(g_navigation_hold_calls.back() == std::make_tuple(std::string("hold"), &regular, blocker));

    base::DictValue bad_id;
    bad_id.Set("op", "holdNavigationsUntilRulesetsOf");
    bad_id.Set("profile", "");
    bad_id.Set("extensionId", "not an extension");
    assert(*run(bad_id).FindString("error") == "bad arguments");
    base::DictValue no_id;
    no_id.Set("op", "holdNavigationsUntilRulesetsOf");
    no_id.Set("profile", "");
    assert(*run(no_id).FindString("error") == "bad arguments");
    base::DictValue escaping;
    escaping.Set("op", "holdNavigationsUntilRulesetsOf");
    escaping.Set("profile", "../x");
    escaping.Set("extensionId", blocker);
    assert(*run(escaping).FindString("error") == "bad arguments");
    base::DictValue unloaded_hold;
    unloaded_hold.Set("op", "holdNavigationsUntilRulesetsOf");
    unloaded_hold.Set("profile", "Work");
    unloaded_hold.Set("extensionId", blocker);
    assert(*run(unloaded_hold).FindString("error") == "profile not loaded");
    regular.shutdown_started = true;
    assert(*run(hold).FindString("error") == "profile not loaded");
    regular.shutdown_started = false;
    assert(g_navigation_hold_calls.size() == 1);

    base::DictValue give_up;
    give_up.Set("op", "releaseNavigationHold");
    give_up.Set("profile", "");
    give_up.Set("reason", "the default profile's settings didn't apply");
    assert(run(give_up).FindBool("ok") == true);
    assert(g_navigation_hold_calls.back() ==
           std::make_tuple(std::string("release"), &regular,
                           std::string("the default profile's settings didn't apply")));

    base::DictValue ready;
    ready.Set("op", "releaseNavigationHoldReady");
    ready.Set("profile", "");
    assert(run(ready).FindBool("ok") == true);
    assert(g_navigation_hold_calls.back() == std::make_tuple(std::string("ready"), &regular, std::string()));

    base::DictValue ready_gone;
    ready_gone.Set("op", "releaseNavigationHoldReady");
    ready_gone.Set("profile", "Work");
    assert(run(ready_gone).FindBool("ok") == true);
    assert(std::get<1>(g_navigation_hold_calls.back()) == nullptr);
    assert(g_navigation_hold_calls.size() == 4);
  }

  {
    g_resolved_profile = &regular;
    base::DictValue load;
    load.Set("op", "load");
    load.Set("profile", "Work");
    assert(run(load).FindBool("ok") == true);
    assert(g_resolve_calls.back() == "Work");

    base::DictValue load_private;
    load_private.Set("op", "load");
    load_private.Set("profile", "@Work");
    assert(*run(load_private).FindString("error") == "bad arguments");
  }

  {
    base::DictValue bad_bytes;
    bad_bytes.Set("op", "fetchIcon");
    bad_bytes.Set("profile", "");
    bad_bytes.Set("url", "https://example.test/icon.png");
    bad_bytes.Set("maxBytes", -1);
    assert(*run(bad_bytes).FindString("error") == "bad arguments");

    base::DictValue non_http;
    non_http.Set("op", "fetchIcon");
    non_http.Set("profile", "");
    non_http.Set("url", "file:///etc/passwd");
    non_http.Set("maxBytes", 1024);
    assert(run(non_http).FindBool("bytes") == false);

    base::DictValue zero_limit;
    zero_limit.Set("op", "fetchIcon");
    zero_limit.Set("profile", "");
    zero_limit.Set("url", "https://example.test/icon.png");
    zero_limit.Set("maxBytes", 0);
    assert(run(zero_limit).FindBool("bytes") == false);

    base::DictValue ok_icon;
    ok_icon.Set("op", "fetchIcon");
    ok_icon.Set("profile", "");
    ok_icon.Set("url", "https://example.test/icon.png");
    ok_icon.Set("maxBytes", 2 * 1024 * 1024);
    const base::DictValue fetched = run(ok_icon);
    assert(fetched.FindBool("bytes") == true);
    assert(*fetched.FindString("data") == "AQID");
    assert(g_icon_fetches.size() == 1);
    assert(g_icon_fetches[0].second == network::SimpleURLLoader::kMaxBoundedStringDownloadSize);

    assert(IsIconBody("<svg/>", "image/svg+xml"));
    assert(IsIconBody("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>", "image/svg+xml"));
    assert(IsIconBody("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>", "image/svg+xml"));
    assert(IsIconBody("\xEF\xBB\xBF <!-- icon --><!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\"><SVG viewBox=\"0 0 16 16\"/>", "image/svg+xml"));
    assert(IsIconBody("<!DOCTYPE svg [<!ENTITY a \">\">]><svg/>", "image/svg+xml"));
    assert(IsIconBody("<!DOCTYPE svg [<!-- artist's logo -->]><svg/>", "image/svg+xml"));
    assert(IsIconBody("<!DOCTYPE svg [<!-- ]> --><!ENTITY a \">\">]><svg/>", "image/svg+xml"));
    assert(IsIconBody("<svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\"></svg:svg>", "image/svg+xml"));
    assert(IsIconBody("<svg1:svg xmlns:svg1=\"http://www.w3.org/2000/svg\"/>", "image/svg+xml"));
    assert(IsIconBody("<ns1:svg/>", "image/svg+xml"));
    assert(IsIconBody("<\xCE\xB1:svg/>", "image/svg+xml"));
    assert(IsIconBody("<svg title=\"1 > 0\"></svg>", "image/svg+xml"));
    assert(!IsIconBody("<!DOCTYPE foo [<!-- ]> <svg> -->]><html></html>", "image/svg+xml"));
    assert(!IsIconBody("<!DOCTYPE svg [<!-- unterminated ]><svg/>", "image/svg+xml"));
    assert(!IsIconBody("<svg title=\"1 > 0", "image/svg+xml"));
    assert(!IsIconBody("<svg title='1 > 0", "image/svg+xml"));
    assert(!IsIconBody("<svg <other/>", "image/svg+xml"));
    assert(!IsIconBody("<:svg/>", "image/svg+xml"));
    assert(!IsIconBody("<1ns:svg/>", "image/svg+xml"));
    assert(!IsIconBody("<\xC2\xB7:svg/>", "image/svg+xml"));
    assert(!IsIconBody("<a:b:svg/>", "image/svg+xml"));
    assert(!IsIconBody("<html>nope</html>", "image/svg+xml"));
    assert(!IsIconBody("<html><svg/></html>", "image/svg+xml"));
    assert(!IsIconBody("plain text", "image/svg+xml"));
    assert(!IsIconBody("<svgfake/>", "image/svg+xml"));
    assert(!IsIconBody("<svg/onload=1>", "image/svg+xml"));
    assert(!IsIconBody("<svg", "image/svg+xml"));
    assert(!IsIconBody("<svg ", "image/svg+xml"));
    assert(!IsIconBody("<!-- unterminated <svg/>", "image/svg+xml"));
    assert(!IsIconBody("<?xml unterminated <svg/>", "image/svg+xml"));
    assert(!IsIconBody("<!DOCTYPE svg [ unterminated <svg/>", "image/svg+xml"));
    assert(!IsIconBody("<svg/>", "text/plain"));
    assert(IsIconBody(std::string_view("\x00\x00\x02\x00rest", 8), "application/octet-stream"));
    assert(IsIconBody(std::string_view("\x89PNG\r\n", 6), "application/octet-stream"));
    assert(IsIconBody(std::string_view("\x00\x00\x00\x10" "ftypavif\x00\x00\x00\x00", 16), "application/octet-stream"));
    assert(!IsIconBody("<html>nope</html>", "text/html"));
    assert(!IsIconBody("", "image/png"));
    assert(!IsIconBody("", "image/svg+xml"));
  }
  return 0;
}
"""
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-profile-ops-') as scratch:
            unit = pathlib.Path(scratch, 'profile_ops_test.cc')
            unit.write_text(program)
            binary = pathlib.Path(scratch, 'profile_ops_test')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', str(unit), '-o', str(binary)],
                                   capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)

    def test_windows_profile_ops_forwards_shared_ops_and_normalizes_profile_paths(self):
        win_ops = (WIN / 'profile_ops.cc').read_text()
        self.assertNotIn('SupportedProfileOp', win_ops)
        self.assertIn('options.service_call =', win_ops)
        self.assertIn('options.release_session =', win_ops)
        self.assertIn('ardia::desktop::DispatchDesktopProfileOp(', win_ops)
        win_api = (WIN / 'api.cc').read_text()
        self.assertIn('as_path.IsAbsolute()', win_api)
        self.assertIn('NameOfProfilePath(as_path)', win_api)
        self.assertIn('CanonicalProfileNameFromPath(', win_api)

    def test_macos_icon_fetch_matches_desktop_svg_sniffing(self):
        desktop = (DESKTOP / 'ac_desktop_profile_ops.cc').read_text()
        macos = (REPO / 'engine/ardiacore/src/ardia/core/ac_icon_fetch.mm').read_text()
        desktop_svg = desktop[desktop.index('bool IsSvgSpace('):desktop.index('class DesktopIconFetch')]
        macos_svg = macos[macos.index('bool IsSvgSpace('):macos.index('class IconFetch')]
        self.assertEqual(desktop_svg, macos_svg)

    @unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
    def test_fetch_icon_avif_transcode_and_lifecycle(self):
        source = (DESKTOP / 'ac_desktop_profile_ops.cc').read_text()
        icon_fetch = source[
            source.index('constexpr base::TimeDelta kIconFetchTimeout'):
            source.index('void DispatchDesktopProfileOp(')
        ]
        program = r"""
#include <algorithm>
#include <cassert>
#include <cmath>
#include <cstdint>
#include <functional>
#include <limits>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <tuple>
#include <type_traits>
#include <utility>
#include <variant>
#include <vector>

#define FROM_HERE 0

template <typename T>
class scoped_refptr {
 public:
  scoped_refptr() = default;
  scoped_refptr(std::nullptr_t) : ptr_(nullptr) {}
  explicit scoped_refptr(T* ptr) : ptr_(ptr) {}
  T* get() const { return ptr_; }
  T* operator->() const { return ptr_; }
  explicit operator bool() const { return ptr_ != nullptr; }
 private:
  T* ptr_ = nullptr;
};

namespace base {
struct TimeDelta {
  int seconds = 0;
};
constexpr TimeDelta Seconds(int s) { return {s}; }

struct Value {
  std::variant<std::monostate, bool, int, double, std::string> data;
  Value() = default;
  explicit Value(bool v) : data(v) {}
  explicit Value(int v) : data(v) {}
  explicit Value(double v) : data(v) {}
  explicit Value(std::string v) : data(std::move(v)) {}
};

class DictValue {
 public:
  void Set(std::string_view key, bool v) { entries_[std::string(key)] = Value(v); }
  void Set(std::string_view key, std::string v) { entries_[std::string(key)] = Value(std::move(v)); }
  void Set(std::string_view key, std::string_view v) { entries_[std::string(key)] = Value(std::string(v)); }
  void Set(std::string_view key, const char* v) { entries_[std::string(key)] = Value(std::string(v)); }
  const std::string* FindString(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    return it != entries_.end() && std::holds_alternative<std::string>(it->second.data)
               ? &std::get<std::string>(it->second.data)
               : nullptr;
  }
  std::optional<bool> FindBool(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    return it != entries_.end() && std::holds_alternative<bool>(it->second.data)
               ? std::optional<bool>(std::get<bool>(it->second.data))
               : std::nullopt;
  }
  std::optional<int> FindInt(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    return it != entries_.end() && std::holds_alternative<int>(it->second.data)
               ? std::optional<int>(std::get<int>(it->second.data))
               : std::nullopt;
  }
  std::optional<double> FindDouble(std::string_view key) const {
    auto it = entries_.find(std::string(key));
    return it != entries_.end() && std::holds_alternative<double>(it->second.data)
               ? std::optional<double>(std::get<double>(it->second.data))
               : std::nullopt;
  }
 private:
  std::map<std::string, Value> entries_;
};

template <typename Signature>
class OnceCallback;
template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  OnceCallback() = default;
  template <typename Fn>
  OnceCallback(Fn fn)
      : fn_([box = std::make_shared<std::decay_t<Fn>>(std::move(fn))](Args... args) {
          return (*box)(std::forward<Args>(args)...);
        }) {}
  explicit operator bool() const { return static_cast<bool>(fn_); }
  R Run(Args... args) && { return fn_(std::forward<Args>(args)...); }
 private:
  std::function<R(Args...)> fn_;
};

template <typename Signature>
class RepeatingCallback;
template <typename R, typename... Args>
class RepeatingCallback<R(Args...)> {
 public:
  RepeatingCallback() = default;
  template <typename Fn>
  RepeatingCallback(Fn fn) : fn_(std::move(fn)) {}
  explicit operator bool() const { return static_cast<bool>(fn_); }
  R Run(Args... args) const { return fn_(std::forward<Args>(args)...); }
 private:
  std::function<R(Args...)> fn_;
};

template <typename T>
class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(T* ptr, std::shared_ptr<bool> alive)
      : ptr_(ptr), alive_(std::move(alive)) {}
  T* get() const { return (alive_ && *alive_) ? ptr_ : nullptr; }
  explicit operator bool() const { return get() != nullptr; }
 private:
  T* ptr_ = nullptr;
  std::shared_ptr<bool> alive_;
};

template <typename T>
class WeakPtrFactory {
 public:
  explicit WeakPtrFactory(T* owner)
      : owner_(owner), alive_(std::make_shared<bool>(true)) {}
  ~WeakPtrFactory() { InvalidateWeakPtrs(); }
  WeakPtr<T> GetWeakPtr() { return WeakPtr<T>(owner_, alive_); }
  void InvalidateWeakPtrs() {
    if (alive_) *alive_ = false;
    alive_ = std::make_shared<bool>(true);
  }
 private:
  T* owner_;
  std::shared_ptr<bool> alive_;
};

template <typename T>
T* Unretained(T* ptr) {
  return ptr;
}

template <typename Fn, typename T, typename... Bound>
auto BindOnce(Fn fn, WeakPtr<T> weak, Bound&&... bound) {
  return [fn, weak = std::move(weak),
          tup = std::make_tuple(std::forward<Bound>(bound)...)](auto&&... call_args) mutable {
    if (T* ptr = weak.get()) {
      std::apply(
          [&](auto&&... b) {
            std::invoke(fn, ptr, std::move(b)..., std::forward<decltype(call_args)>(call_args)...);
          },
          std::move(tup));
    }
  };
}

template <typename Fn, typename... Bound>
auto BindOnce(Fn fn, Bound&&... bound) {
  return [fn, tup = std::make_tuple(std::forward<Bound>(bound)...)](auto&&... call_args) mutable {
    return std::apply(
        [&](auto&&... b) { return std::invoke(fn, std::move(b)..., std::forward<decltype(call_args)>(call_args)...); },
        std::move(tup));
  };
}

enum class TaskPriority { USER_VISIBLE };
struct TaskTraits {
  TaskPriority priority = TaskPriority::USER_VISIBLE;
  TaskTraits(TaskPriority p) : priority(p) {}
};

std::vector<std::function<void()>>& PendingWorkerTasks() {
  static std::vector<std::function<void()>> tasks;
  return tasks;
}

void FlushWorkerTasks() {
  while (!PendingWorkerTasks().empty()) {
    auto tasks = std::move(PendingWorkerTasks());
    PendingWorkerTasks().clear();
    for (auto& fn : tasks) fn();
  }
}

struct ThreadPool {
  template <typename Task, typename Reply>
  static void PostTaskAndReplyWithResult(int, TaskTraits, Task task, Reply reply) {
    auto t = std::make_shared<Task>(std::move(task));
    auto r = std::make_shared<Reply>(std::move(reply));
    PendingWorkerTasks().push_back([t, r]() mutable {
      auto result = (*t)();
      (*r)(std::move(result));
    });
  }
};

std::string EncodeBytesBase64(const uint8_t* data, size_t len) {
  static constexpr char kTable[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  std::string out;
  out.reserve(((len + 2) / 3) * 4);
  for (size_t i = 0; i < len; i += 3) {
    const uint32_t b0 = data[i];
    const uint32_t b1 = i + 1 < len ? data[i + 1] : 0;
    const uint32_t b2 = i + 2 < len ? data[i + 2] : 0;
    const uint32_t triple = (b0 << 16) | (b1 << 8) | b2;
    out.push_back(kTable[(triple >> 18) & 0x3F]);
    out.push_back(kTable[(triple >> 12) & 0x3F]);
    out.push_back(i + 1 < len ? kTable[(triple >> 6) & 0x3F] : '=');
    out.push_back(i + 2 < len ? kTable[triple & 0x3F] : '=');
  }
  return out;
}

std::string Base64Encode(std::string_view input) {
  return EncodeBytesBase64(reinterpret_cast<const uint8_t*>(input.data()), input.size());
}

std::string Base64Encode(const std::vector<uint8_t>& input) {
  return EncodeBytesBase64(input.data(), input.size());
}

std::vector<std::function<void()>>& DeferredDeletes() {
  static std::vector<std::function<void()>> deletes;
  return deletes;
}

void FlushDeferredDeletes() {
  auto deletes = std::move(DeferredDeletes());
  DeferredDeletes().clear();
  for (auto& fn : deletes) fn();
}

struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() {
    static SingleThreadTaskRunner runner;
    return &runner;
  }
  template <typename T>
  bool DeleteSoon(int, const T* object) {
    DeferredDeletes().push_back([object] { delete object; });
    return true;
  }
};

template <typename Source, typename Observer>
class ScopedObservation {
 public:
  explicit ScopedObservation(Observer* observer) : observer_(observer) {}
  ~ScopedObservation() { Reset(); }
  void Observe(Source* source) {
    Reset();
    source_ = source;
    source_->AddObserver(observer_);
  }
  void Reset() {
    if (source_) {
      source_->RemoveObserver(observer_);
      source_ = nullptr;
    }
  }
 private:
  Observer* observer_;
  Source* source_ = nullptr;
};
}

struct GURL {
  std::string spec;
  explicit GURL(std::string s) : spec(std::move(s)) {}
};

namespace net {
constexpr int OK = 0;
constexpr int LOAD_VALIDATE_CACHE = 1;
struct NetworkTrafficAnnotationTag {};
constexpr NetworkTrafficAnnotationTag DefineNetworkTrafficAnnotation(const char*, const char*) {
  return {};
}
struct HttpResponseHeaders {
  int code = 200;
  int response_code() const { return code; }
};
bool SniffMimeTypeFromLocalData(std::string_view body, std::string* out) {
  if (body.starts_with("\x89PNG\r\n")) {
    *out = "image/png";
    return true;
  }
  if (body.size() >= 3 && static_cast<uint8_t>(body[0]) == 0xFF &&
      static_cast<uint8_t>(body[1]) == 0xD8 && static_cast<uint8_t>(body[2]) == 0xFF) {
    *out = "image/jpeg";
    return true;
  }
  if (body.size() >= 12 && body.starts_with("RIFF") && body.substr(8, 4) == "WEBP") {
    *out = "image/webp";
    return true;
  }
  return false;
}
}

namespace blink {
bool g_avif_supported = true;
bool IsSupportedImageMimeType(std::string_view mime) {
  return mime == "image/avif" && g_avif_supported;
}
}

namespace network {
namespace mojom {
enum class CredentialsMode { kOmit };
enum class RequestDestination { kImage };
struct URLResponseHead {
  std::unique_ptr<net::HttpResponseHeaders> headers;
  std::string mime_type;
};
}

struct ResourceRequest {
  int load_flags = 0;
  GURL url{""};
  std::string method;
  mojom::CredentialsMode credentials_mode = mojom::CredentialsMode::kOmit;
  mojom::RequestDestination destination = mojom::RequestDestination::kImage;
};

struct SharedURLLoaderFactory {};

class SimpleURLLoader;
SimpleURLLoader* g_active_loader = nullptr;

class SimpleURLLoader {
 public:
  using BodyCallback = base::OnceCallback<void(std::optional<std::string>)>;
  static std::unique_ptr<SimpleURLLoader> Create(std::unique_ptr<ResourceRequest> req,
                                                 net::NetworkTrafficAnnotationTag) {
    auto loader = std::make_unique<SimpleURLLoader>();
    loader->request = std::move(req);
    return loader;
  }
  ~SimpleURLLoader() {
    if (g_active_loader == this) g_active_loader = nullptr;
  }
  void SetTimeoutDuration(base::TimeDelta) {}
  void DownloadToString(SharedURLLoaderFactory*, BodyCallback cb, size_t max_bytes) {
    callback = std::move(cb);
    downloaded_max_bytes = max_bytes;
    g_active_loader = this;
  }
  const mojom::URLResponseHead* ResponseInfo() const { return &response_head; }
  int NetError() const { return net_error; }
  void Deliver(std::optional<std::string> body, std::string mime, int status = 200, int err = net::OK) {
    net_error = err;
    response_head.mime_type = std::move(mime);
    response_head.headers = std::make_unique<net::HttpResponseHeaders>();
    response_head.headers->code = status;
    auto cb = std::move(callback);
    std::move(cb).Run(std::move(body));
  }

  std::unique_ptr<ResourceRequest> request;
  BodyCallback callback;
  size_t downloaded_max_bytes = 0;
  mojom::URLResponseHead response_head;
  int net_error = net::OK;
};
}

namespace content {
struct StoragePartition {
  network::SharedURLLoaderFactory factory;
  bool provide_factory = true;
  scoped_refptr<network::SharedURLLoaderFactory> GetURLLoaderFactoryForBrowserProcess() {
    return provide_factory ? scoped_refptr<network::SharedURLLoaderFactory>(&factory)
                           : scoped_refptr<network::SharedURLLoaderFactory>(nullptr);
  }
};
}

class Profile;

class ProfileObserver {
 public:
  virtual ~ProfileObserver() = default;
  virtual void OnProfileWillBeDestroyed(Profile*) = 0;
};

int g_live_observers = 0;

class Profile {
 public:
  content::StoragePartition partition;
  bool shutdown_started = false;
  std::set<ProfileObserver*> observers;
  bool ShutdownStarted() const { return shutdown_started; }
  content::StoragePartition* GetDefaultStoragePartition() { return &partition; }
  void AddObserver(ProfileObserver* o) {
    if (observers.insert(o).second) ++g_live_observers;
  }
  void RemoveObserver(ProfileObserver* o) {
    if (observers.erase(o)) --g_live_observers;
  }
  void NotifyWillBeDestroyed() {
    auto copy = observers;
    for (ProfileObserver* o : copy) {
      if (observers.contains(o)) o->OnProfileWillBeDestroyed(this);
    }
  }
};

struct SkBitmap {
  int w = 0;
  int h = 0;
  bool is_null = true;
  bool is_empty = true;
  bool draws_nothing = true;
  bool isNull() const { return is_null; }
  bool empty() const { return is_empty; }
  bool drawsNothing() const { return draws_nothing; }
  int width() const { return w; }
  int height() const { return h; }
  bool immutable = false;
  void setImmutable() { immutable = true; }
  static SkBitmap Valid(int width, int height) {
    return SkBitmap{width, height, false, false, false, false};
  }
};

namespace skia {
int g_resize_calls = 0;
int g_last_resize_w = 0;
int g_last_resize_h = 0;
struct ImageOperations {
  enum ResizeMethod { RESIZE_BEST };
  static SkBitmap Resize(const SkBitmap&, ResizeMethod, int w, int h) {
    ++g_resize_calls;
    g_last_resize_w = w;
    g_last_resize_h = h;
    return SkBitmap::Valid(w, h);
  }
};
}

namespace gfx {
struct Size {};
class Image {
 public:
  Image() = default;
  explicit Image(SkBitmap bmp, bool empty = false) : bitmap_(bmp), empty_(empty) {}
  bool IsEmpty() const { return empty_; }
  SkBitmap AsBitmap() const { return bitmap_; }
 private:
  SkBitmap bitmap_;
  bool empty_ = true;
};

int g_png_encode_calls = 0;
std::optional<std::vector<uint8_t>> g_next_png;

struct PNGCodec {
  static std::optional<std::vector<uint8_t>> EncodeBGRASkBitmap(const SkBitmap&, bool discard_transparency) {
    assert(!discard_transparency);
    ++g_png_encode_calls;
    return g_next_png;
  }
};
}

int g_live_decoders = 0;
int g_decode_calls = 0;
std::string g_last_decoded_input;

class ImageDecoderImpl {
 public:
  struct Request {
    ImageDecoderImpl* decoder = nullptr;
    base::OnceCallback<void(const gfx::Image&)> callback;
    std::shared_ptr<bool> alive;
    ~Request() {
      if (alive) *alive = false;
    }
  };
  struct PendingHandle {
    Request* request = nullptr;
    std::shared_ptr<bool> alive;
    bool IsLive() const { return alive && *alive; }
    void Complete(const gfx::Image& image) {
      if (!IsLive()) return;
      Request* req = request;
      ImageDecoderImpl* owner = req->decoder;
      std::move(req->callback).Run(image);
      owner->RemoveDecodeImageRequest(req);
    }
  };

  ImageDecoderImpl() { ++g_live_decoders; }
  ~ImageDecoderImpl() { --g_live_decoders; }

  void DecodeImage(const std::string& image_data,
                   const gfx::Size&,
                   std::nullptr_t,
                   base::OnceCallback<void(const gfx::Image&)> callback) {
    ++g_decode_calls;
    g_last_decoded_input = image_data;
    auto req = std::make_unique<Request>();
    req->decoder = this;
    req->callback = std::move(callback);
    req->alive = std::make_shared<bool>(true);
    PendingHandle handle{req.get(), req->alive};
    requests_.push_back(std::move(req));
    PendingDecodes().push_back(std::move(handle));
  }

  static std::vector<PendingHandle>& PendingDecodes() {
    static std::vector<PendingHandle> pending;
    return pending;
  }

 private:
  void RemoveDecodeImageRequest(Request* target) {
    auto it = std::find_if(requests_.begin(), requests_.end(),
                           [target](const auto& item) { return item.get() == target; });
    assert(it != requests_.end());
    requests_.erase(it);
  }

  std::vector<std::unique_ptr<Request>> requests_;
};

namespace ardia::desktop {

using DesktopProfileOpReply = base::OnceCallback<void(base::DictValue)>;

namespace {
""" + icon_fetch + r"""
}

int main() {
  using namespace ardia::desktop;
  assert(OptionalMaxBytesArg(base::DictValue()) == std::nullopt);
  const std::string kAvifBody("\x00\x00\x00\x10" "ftypavif\x00\x00\x00\x00payload", 23);
  const std::string kAvisBody("\x00\x00\x00\x10" "ftypavis\x00\x00\x00\x00payload", 23);
  const std::string kPngBody("\x89PNG\r\n\x1a\npng-data", 16);
  const std::string kJpegBody("\xFF\xD8\xFF\xE0jpeg-data", 13);
  const std::string kWebpBody("RIFF\x10\x00\x00\x00WEBPVP8 webp-data", 25);
  const std::string kSvgBody("<svg xmlns=\"http://www.w3.org/2000/svg\"/>");

  auto start = [](Profile& profile, size_t max_bytes, bool* shutting_down,
                  int* reply_count, base::DictValue* reply_out) {
    *reply_count = 0;
    *reply_out = base::DictValue();
    StartDesktopIconFetch(
        GURL("https://i.ytimg.com/vi/abc/hqdefault.jpg"), max_bytes,
        [reply_count, reply_out](base::DictValue reply) {
          ++(*reply_count);
          *reply_out = std::move(reply);
        },
        [shutting_down]() { return shutting_down && *shutting_down; }, &profile);
  };

  {
    Profile profile;
    bool shutting_down = false;
    int replies = 0;
    base::DictValue out;
    g_decode_calls = 0;
    gfx::g_png_encode_calls = 0;
    skia::g_resize_calls = 0;
    const std::vector<uint8_t> fake_png{0x89, 'P', 'N', 'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x01};
    gfx::g_next_png = fake_png;

    start(profile, 64, &shutting_down, &replies, &out);
    assert(network::g_active_loader != nullptr);
    assert(network::g_active_loader->request->load_flags == net::LOAD_VALIDATE_CACHE);
    assert(network::g_active_loader->request->credentials_mode == network::mojom::CredentialsMode::kOmit);
    network::g_active_loader->Deliver(kAvifBody, "image/avif");
    assert(replies == 0);
    assert(g_decode_calls == 1);
    assert(g_last_decoded_input == kAvifBody);
    assert(ImageDecoderImpl::PendingDecodes().size() == 1);

    auto handle = ImageDecoderImpl::PendingDecodes().back();
    ImageDecoderImpl::PendingDecodes().clear();
    handle.Complete(gfx::Image(SkBitmap::Valid(1280, 720), false));
    assert(replies == 0);
    assert(gfx::g_png_encode_calls == 0);
    assert(base::PendingWorkerTasks().size() == 1);
    base::FlushWorkerTasks();
    assert(replies == 1);
    assert(gfx::g_png_encode_calls == 1);
    assert(skia::g_resize_calls == 1);
    assert(skia::g_last_resize_w == 512 && skia::g_last_resize_h == 288);
    assert(out.FindBool("bytes") == true);
    assert(*out.FindString("data") == base::Base64Encode(fake_png));
    assert(*out.FindString("data") != base::Base64Encode(kAvifBody));
    base::FlushDeferredDeletes();
    assert(g_live_decoders == 0 && g_live_observers == 0);
  }

  {
    Profile profile;
    bool shutting_down = false;
    int replies = 0;
    base::DictValue out;
    g_decode_calls = 0;
    gfx::g_png_encode_calls = 0;
    skia::g_resize_calls = 0;
    const std::vector<uint8_t> fake_png{0x89, 'P', 'N', 'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x02};
    gfx::g_next_png = fake_png;

    start(profile, 64, &shutting_down, &replies, &out);
    network::g_active_loader->Deliver(kWebpBody, "image/webp");
    assert(replies == 0);
    assert(g_decode_calls == 1);
    assert(g_last_decoded_input == kWebpBody);
    auto handle = ImageDecoderImpl::PendingDecodes().back();
    ImageDecoderImpl::PendingDecodes().clear();
    handle.Complete(gfx::Image(SkBitmap::Valid(256, 256), false));
    assert(replies == 0);
    base::FlushWorkerTasks();
    assert(replies == 1);
    assert(gfx::g_png_encode_calls == 1);
    assert(skia::g_resize_calls == 0);
    assert(out.FindBool("bytes") == true);
    assert(*out.FindString("data") == base::Base64Encode(fake_png));
    base::FlushDeferredDeletes();
    assert(g_live_decoders == 0 && g_live_observers == 0);
  }

  {
    Profile profile;
    bool shutting_down = false;
    int replies = 0;
    base::DictValue out;
    const std::vector<uint8_t> max_png(16, 0x42);
    gfx::g_next_png = max_png;

    start(profile, 16, &shutting_down, &replies, &out);
    network::g_active_loader->Deliver(kAvisBody, "image/avif");
    auto handle = ImageDecoderImpl::PendingDecodes().back();
    ImageDecoderImpl::PendingDecodes().clear();
    handle.Complete(gfx::Image(SkBitmap::Valid(4096, 4096), false));
    assert(replies == 0);
    base::FlushWorkerTasks();
    assert(replies == 1);
    assert(out.FindBool("bytes") == true);
    assert(*out.FindString("data") == base::Base64Encode(max_png));
    base::FlushDeferredDeletes();
    assert(g_live_decoders == 0 && g_live_observers == 0);
  }

  {
    const std::vector<gfx::Image> bad_images{
        gfx::Image(),
        gfx::Image(SkBitmap{10, 10, true, false, false, false}, false),
        gfx::Image(SkBitmap{10, 10, false, true, false, false}, false),
        gfx::Image(SkBitmap{10, 10, false, false, true, false}, false),
        gfx::Image(SkBitmap::Valid(0, 10), false),
        gfx::Image(SkBitmap::Valid(10, 0), false),
        gfx::Image(SkBitmap::Valid(-1, 10), false),
        gfx::Image(SkBitmap::Valid(4097, 100), false),
        gfx::Image(SkBitmap::Valid(100, 4097), false),
    };
    for (const gfx::Image& bad : bad_images) {
      Profile profile;
      bool shutting_down = false;
      int replies = 0;
      base::DictValue out;
      gfx::g_png_encode_calls = 0;
      gfx::g_next_png = std::vector<uint8_t>{1, 2, 3};

      start(profile, 64, &shutting_down, &replies, &out);
      network::g_active_loader->Deliver(kAvifBody, "image/avif");
      auto handle = ImageDecoderImpl::PendingDecodes().back();
      ImageDecoderImpl::PendingDecodes().clear();
      handle.Complete(bad);
      assert(replies == 1);
      assert(base::PendingWorkerTasks().empty());
      assert(gfx::g_png_encode_calls == 0);
      assert(out.FindBool("bytes") == false);
      assert(out.FindString("data") == nullptr);
      base::FlushDeferredDeletes();
      assert(g_live_decoders == 0 && g_live_observers == 0);
    }
  }

  {
    const std::vector<std::optional<std::vector<uint8_t>>> bad_pngs{
        std::nullopt,
        std::vector<uint8_t>{},
        std::vector<uint8_t>(17, 0x7F),
    };
    for (const auto& encoded : bad_pngs) {
      Profile profile;
      bool shutting_down = false;
      int replies = 0;
      base::DictValue out;
      gfx::g_next_png = encoded;

      start(profile, 16, &shutting_down, &replies, &out);
      network::g_active_loader->Deliver(kAvifBody, "image/avif");
      auto handle = ImageDecoderImpl::PendingDecodes().back();
      ImageDecoderImpl::PendingDecodes().clear();
      handle.Complete(gfx::Image(SkBitmap::Valid(64, 64), false));
      base::FlushWorkerTasks();
      assert(replies == 1);
      assert(out.FindBool("bytes") == false);
      assert(out.FindString("data") == nullptr);
      base::FlushDeferredDeletes();
      assert(g_live_decoders == 0 && g_live_observers == 0);
    }
  }

  {
    Profile profile;
    bool shutting_down = false;
    int replies = 0;
    base::DictValue out;
    gfx::g_next_png = std::vector<uint8_t>{1, 2, 3};

    start(profile, 64, &shutting_down, &replies, &out);
    network::g_active_loader->Deliver(kAvifBody, "image/avif");
    auto handle = ImageDecoderImpl::PendingDecodes().back();
    ImageDecoderImpl::PendingDecodes().clear();
    handle.Complete(gfx::Image(SkBitmap::Valid(64, 64), false));
    assert(replies == 0);
    assert(base::PendingWorkerTasks().size() == 1);

    profile.NotifyWillBeDestroyed();
    assert(replies == 1);
    assert(out.FindBool("bytes") == false);
    assert(g_live_decoders == 0 && g_live_observers == 0);

    base::FlushWorkerTasks();
    assert(replies == 1);
    base::FlushDeferredDeletes();
  }

  {
    Profile profile;
    bool shutting_down = false;
    int replies = 0;
    base::DictValue out;
    gfx::g_next_png = std::vector<uint8_t>{1, 2, 3};

    start(profile, 64, &shutting_down, &replies, &out);
    network::g_active_loader->Deliver(kAvifBody, "image/avif");
    assert(replies == 0);
    assert(ImageDecoderImpl::PendingDecodes().size() == 1);
    auto handle = ImageDecoderImpl::PendingDecodes().back();
    ImageDecoderImpl::PendingDecodes().clear();
    assert(handle.IsLive());

    profile.NotifyWillBeDestroyed();
    assert(replies == 1);
    assert(out.FindBool("bytes") == false);
    assert(out.FindString("data") == nullptr);
    assert(!handle.IsLive());
    assert(g_live_decoders == 0 && g_live_observers == 0);

    handle.Complete(gfx::Image(SkBitmap::Valid(64, 64), false));
    assert(replies == 1);
    base::FlushDeferredDeletes();
  }

  {
    Profile profile;
    bool shutting_down = false;
    int replies = 0;
    base::DictValue out;
    gfx::g_png_encode_calls = 0;
    gfx::g_next_png = std::vector<uint8_t>{1, 2, 3};

    start(profile, 64, &shutting_down, &replies, &out);
    network::g_active_loader->Deliver(kAvifBody, "image/avif");
    auto handle = ImageDecoderImpl::PendingDecodes().back();
    ImageDecoderImpl::PendingDecodes().clear();
    shutting_down = true;
    handle.Complete(gfx::Image(SkBitmap::Valid(64, 64), false));
    assert(replies == 1);
    assert(gfx::g_png_encode_calls == 0);
    assert(out.FindBool("bytes") == false);
    base::FlushDeferredDeletes();
    assert(g_live_decoders == 0 && g_live_observers == 0);

    shutting_down = false;
    g_decode_calls = 0;
    start(profile, 64, &shutting_down, &replies, &out);
    shutting_down = true;
    network::g_active_loader->Deliver(kAvifBody, "image/avif");
    assert(replies == 1);
    assert(g_decode_calls == 0);
    assert(out.FindBool("bytes") == false);
    assert(g_live_decoders == 0 && g_live_observers == 0);
  }

  {
    const std::vector<std::pair<std::string, std::string>> passthrough{
        {kPngBody, "image/png"},
        {kJpegBody, "image/jpeg"},
        {kSvgBody, "image/svg+xml"},
    };
    for (const auto& [body, mime] : passthrough) {
      Profile profile;
      bool shutting_down = false;
      int replies = 0;
      base::DictValue out;
      g_decode_calls = 0;

      start(profile, 1024, &shutting_down, &replies, &out);
      network::g_active_loader->Deliver(body, mime);
      assert(replies == 1);
      assert(g_decode_calls == 0);
      assert(out.FindBool("bytes") == true);
      assert(*out.FindString("data") == base::Base64Encode(body));
      assert(g_live_decoders == 0 && g_live_observers == 0);
    }
  }

  return 0;
}
"""
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-icon-fetch-') as scratch:
            unit = pathlib.Path(scratch, 'icon_fetch_test.cc')
            unit.write_text(program)
            binary = pathlib.Path(scratch, 'icon_fetch_test')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', str(unit), '-o', str(binary)],
                                   capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)
            sanitize = ['-g', '-fsanitize=address,undefined', '-fno-sanitize-recover=all']
            san_binary = pathlib.Path(scratch, 'icon_fetch_test_san')
            san_built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', *sanitize, str(unit),
                                        '-o', str(san_binary)], capture_output=True, text=True, timeout=120)
            self.assertEqual(san_built.returncode, 0, san_built.stderr)
            san_ran = subprocess.run([str(san_binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(san_ran.returncode, 0, san_ran.stderr)


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class ExtensionWindowsTests(unittest.TestCase):
    def build_and_run(self, scratch, name, extra):
        compiler = os.environ.get('CXX', 'c++')
        binary = pathlib.Path(scratch, name)
        built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', *extra, '-I', str(SOURCE),
                                str(ROOT / 'tests' / 'extension_windows_test.cc'), '-o', str(binary)],
                               capture_output=True, text=True, timeout=180)
        self.assertEqual(built.returncode, 0, built.stderr)
        ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60,
                             env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertEqual(ran.stdout, 'ok\n')

    def test_the_extension_windows_program_passes(self):
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-extension-windows-') as scratch:
            self.build_and_run(scratch, 'extension_windows_test', ['-O1'])

    def test_the_extension_windows_program_passes_under_sanitizers(self):
        compiler = os.environ.get('CXX', 'c++')
        sanitize = ['-g', '-fsanitize=address,undefined', '-fno-omit-frame-pointer']
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-extension-windows-san-') as scratch:
            probe = pathlib.Path(scratch, 'probe.cc')
            probe.write_text('int main() { return 0; }\n')
            linked = subprocess.run([compiler, *sanitize, str(probe), '-o', str(pathlib.Path(scratch, 'probe'))],
                                    capture_output=True, text=True, timeout=120)
            if linked.returncode != 0:
                self.skipTest('the compiler has no address and undefined sanitizers')
            self.build_and_run(scratch, 'extension_windows_test_sanitized', sanitize)


def patch_function(text, signature):
    start = text.index(signature)
    end = text.index('\n+}\n', start)
    return text[start:end]


class ExtensionWindowsWiringTests(unittest.TestCase):
    patch = (REPO / 'engine/patches/chromium-extension-app-windows.patch').read_text()
    host = (LINUX / 'ac_linux_extension_windows.cc').read_text()
    app_host = (LINUX / 'ac_linux_app_host.cc').read_text()

    def test_a_move_resolves_the_current_window_before_planning(self):
        move = patch_function(self.patch, 'TabsMoveFunction::MoveArdiaTabs(')
        self.assertIn('ardia_app_windows::SeenWindowId(this, *window_id)', move)
        self.assertIn('policy::PlanMoves(\n+      placed, window_id, current,', move)
        self.assertNotIn('IsAppWindowId(*window_id)', move)

    def test_a_pending_tab_is_placed_after_the_pinned_tabs(self):
        place = patch_function(self.patch, '+void PlaceNextTab(')
        self.assertIn('policy::UnpinnedBefore(', place)
        self.assertIn('TheRegistry().PinnedIn(*window)', place)
        self.assertIn('args.FindInt("pinned")', self.host)
        self.assertIn('found->second.state, active, pinned,', self.host)

    def test_the_first_tab_of_an_empty_window_gets_its_own_page(self):
        create = patch_function(self.patch, 'ExtensionFunction::ResponseAction TabsCreateFunction::Run() {')
        self.assertRegex(create, r'if \(!browser\) \{\n\+    browser = ardia_app_windows::OpenEmptyWindowAnchor\(')
        anchor = patch_function(self.patch, '+BrowserWindowInterface* OpenEmptyWindowAnchor(')
        self.assertIn('!window->tabs.empty()', anchor)
        self.assertIn('host()->OpenEmptyPage(window->app_window', anchor)
        self.assertIn('return delegate_->OpenEmptyPage(app_window, profile);', self.host)
        page = self.app_host[self.app_host.index('BrowserWindowInterface* OpenEmptyPage('):]
        page = page[:page.index('\n  }\n')]
        self.assertIn('browser->GetTabStripModel()->empty()', page)
        self.assertIn('return NewPage(parent, profile);', page)

    def test_focus_on_a_native_window_is_its_own_state(self):
        refresh = patch_function(self.patch, '+  void Refresh() {')
        self.assertIn('FrontUnhostedBrowser(host_)', refresh)
        self.assertIn('after.focused = policy::kFocusElsewhere;', refresh)
        self.assertLess(refresh.index('policy::kFocusElsewhere'), refresh.index('blur_since_'))


MEDIA_ROUTING_PROGRAM = r"""
#include <cassert>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>
#include "ardia/desktop/ac_desktop_media_policy.h"

namespace base {
template <typename Function>
Function* BindRepeating(Function* function) { return function; }
struct DictValue {
  std::string action;
  std::optional<double> seconds;
  void Set(std::string_view, std::string_view value) { action = value; }
  void Set(std::string_view, double value) { seconds = value; }
  std::optional<double> FindDouble(std::string_view) const { return seconds; }
};
using ListValue = DictValue;
struct Value {
  Value() = default;
  explicit Value(const char*) {}
  explicit Value(DictValue) {}
};
std::optional<std::string> WriteJson(const DictValue& args) { return args.action; }
std::u16string UTF8ToUTF16(const std::string& text) { return {text.begin(), text.end()}; }
int NullCallback() { return 0; }
struct TimeDelta {
  double seconds = 0;
  bool is_zero() const { return seconds == 0; }
};
TimeDelta Seconds(double seconds) { return {seconds}; }
}

namespace media_session::mojom {
struct MediaSession {
  enum class SuspendType { kUI };
};
enum class MediaPlaybackState { kPaused, kPlaying };
struct MediaSessionInfo {
  enum class SessionState { kActive, kInactive };
  SessionState state = SessionState::kInactive;
  MediaPlaybackState playback_state = MediaPlaybackState::kPaused;
};
using MediaSessionInfoPtr = std::unique_ptr<MediaSessionInfo>;
}

namespace ardiacore {
struct LinuxPageDocumentVideo;
}

constexpr int ISOLATED_WORLD_ID_CHROME_INTERNAL = 1;
struct GURL {
  bool web = true;
  bool srcdoc = false;
  bool blank = false;
  bool IsAboutBlank() const { return blank; }
  bool IsAboutSrcdoc() const { return srcdoc; }
  bool SchemeIsHTTPOrHTTPS() const { return web; }
  bool SchemeIsFile() const { return false; }
};

namespace content {
struct RenderFrameHost {
  int calls = 0;
  GURL url;
  RenderFrameHost* child = nullptr;
  RenderFrameHost* parent = nullptr;
  const ardiacore::LinuxPageDocumentVideo* video = nullptr;
  RenderFrameHost* GetParent() { return parent; }
  bool active = true;
  bool IsPrimary() const { return true; }
  bool IsRenderFrameLive() const { return true; }
  bool IsActive() const { return active; }
  RenderFrameHost& GetPage() { return *this; }
  const GURL& GetLastCommittedURL() const { return url; }
  void ExecuteJavaScriptInIsolatedWorld(std::u16string, int, int) { ++calls; }
  void ForEachRenderFrameHost(auto run) {
    run(this);
    if (child) run(child);
  }
};
struct WebContents;
struct MediaSession {
  RenderFrameHost* routed = nullptr;
  int operations = 0;
  bool active = false;
  static MediaSession* GetIfExists(WebContents* tab);
  RenderFrameHost* GetRoutedFrame() { return routed; }
  media_session::mojom::MediaSessionInfoPtr GetMediaSessionInfoSync() {
    auto info = std::make_unique<media_session::mojom::MediaSessionInfo>();
    if (active) {
      info->state = media_session::mojom::MediaSessionInfo::SessionState::kActive;
    }
    return info;
  }
  void Resume(media_session::mojom::MediaSession::SuspendType) { ++operations; }
  void Suspend(media_session::mojom::MediaSession::SuspendType) { ++operations; }
  void Stop(media_session::mojom::MediaSession::SuspendType) { ++operations; }
  void NextTrack() { ++operations; }
  void PreviousTrack() { ++operations; }
  void Seek(base::TimeDelta) { ++operations; }
  void SeekTo(base::TimeDelta) { ++operations; }
};
struct WebContents {
  RenderFrameHost main;
  MediaSession* session = nullptr;
  RenderFrameHost* GetPrimaryMainFrame() { return &main; }
};
MediaSession* MediaSession::GetIfExists(WebContents* tab) { return tab->session; }
}

namespace ardia::desktop {
void RunDesktopMediaCommand(content::WebContents* contents, std::string_view action,
                            std::optional<double> seconds, content::RenderFrameHost* video_frame = nullptr);
@SESSION_ACTIVE@
@TRY_HANDLE@
@DESKTOP@
}

namespace ardia_win {
struct Reply { void Run(int) {} };
int Ok() { return 0; }
void ThawHiddenPage(content::WebContents*) {}
std::string Text(const base::DictValue& data, std::string_view) { return data.action; }
void RunMediaCommand(content::WebContents* tab, std::string) { ++tab->main.calls; }
@WINDOWS@
}

namespace ardiacore {
struct LinuxPageDocumentVideo {
  bool has_video = false;
  bool playing = false;
  static const LinuxPageDocumentVideo* GetForCurrentDocument(content::RenderFrameHost* frame) { return frame->video; }
};
enum class LinuxMediaAction { kPlay, kRate };
struct LinuxMediaCommand {
  LinuxMediaAction action;
  double seconds = 0;
};
std::optional<LinuxMediaCommand> ParseLinuxMediaCommand(const base::ListValue& args) {
  return LinuxMediaCommand{args.action == "rate" ? LinuxMediaAction::kRate : LinuxMediaAction::kPlay,
                           args.seconds.value_or(0)};
}
enum class LinuxSessionOperation { kResume, kSuspend, kNextTrack, kPreviousTrack, kSeek, kSeekTo, kStop, kRate };
struct LinuxSessionCall {
  LinuxSessionOperation operation;
  double seconds = 0;
};
LinuxSessionCall ResolveLinuxMediaCommand(const LinuxMediaCommand& command, bool) {
  return {command.action == LinuxMediaAction::kRate ? LinuxSessionOperation::kRate : LinuxSessionOperation::kResume,
          command.seconds};
}
struct Done {
  int* finished;
  void Run(bool, base::Value) && { ++*finished; }
};
class LinuxPageMedia {
 public:
  explicit LinuxPageMedia(content::WebContents* contents) : contents_(contents) {}
  content::WebContents* web_contents() const { return contents_; }
  bool SessionPlaying() const { return false; }
  void MediaCommand(const base::ListValue& args, Done done);

 private:
  content::WebContents* contents_;
};
@LINUX@
}

namespace ardia::desktop {
struct DesktopTabCallReply {
  int* replies;
  void Run(base::Value) && { ++*replies; }
};
using DesktopTabPlatformOpFunction = void(content::WebContents*, const base::DictValue&, DesktopTabCallReply);
struct DesktopTabPlatformOp {
  DesktopTabPlatformOp() = default;
  DesktopTabPlatformOp(DesktopTabPlatformOpFunction* function) : run(function) {}
  DesktopTabPlatformOpFunction* run = nullptr;
  explicit operator bool() const { return run != nullptr; }
  void Run(content::WebContents* contents, const base::DictValue& args, DesktopTabCallReply reply) const {
    run(contents, args, std::move(reply));
  }
};
struct DesktopTabCallHooks {
  DesktopTabPlatformOp media_command;
};
base::DictValue OkDict() { return {}; }
std::string StringArg(const base::DictValue& args, std::string_view) { return args.action; }
void ReplyOk(DesktopTabCallReply& reply) { std::move(reply).Run(base::Value(OkDict())); }
bool DispatchMediaTabCall(content::WebContents* contents, std::string_view method, const base::DictValue& args,
                          DesktopTabCallReply& reply, const DesktopTabCallHooks& hooks) {
@DISPATCH@
  return false;
}
}

namespace ardiacore {
using ardia::desktop::OkDict;
using ardia::desktop::StringArg;
@APP_HOST_MEDIA@
ardia::desktop::DesktopTabCallHooks LinuxAppHostTabCallHooks() {
  ardia::desktop::DesktopTabCallHooks hooks;
@APP_HOST_HOOK@
  return hooks;
}
}

void RouteLinuxAppHostTabCallsThroughVideoReports() {
  content::WebContents tab;
  content::RenderFrameHost iframe;
  tab.main.child = &iframe;
  iframe.parent = &tab.main;
  const ardiacore::LinuxPageDocumentVideo playing{true, true};
  iframe.video = &playing;
  const ardia::desktop::DesktopTabCallHooks hooks = ardiacore::LinuxAppHostTabCallHooks();
  int replies = 0;
  ardia::desktop::DesktopTabCallReply reply{&replies};
  assert(ardia::desktop::DispatchMediaTabCall(&tab, "mediaCommand", {"rate", 2}, reply, hooks));
  assert(replies == 1 && iframe.calls == 1 && tab.main.calls == 0);
  iframe.video = nullptr;
  ardia::desktop::DesktopTabCallReply fallback{&replies};
  assert(ardia::desktop::DispatchMediaTabCall(&tab, "mediaCommand", {"rate", 1.5}, fallback, hooks));
  assert(replies == 2 && iframe.calls == 1 && tab.main.calls == 1);
  content::MediaSession session{&iframe};
  tab.session = &session;
  ardia::desktop::DesktopTabCallReply routed{&replies};
  assert(ardia::desktop::DispatchMediaTabCall(&tab, "mediaCommand", {"seekBy", 15}, routed, hooks));
  assert(replies == 3 && iframe.calls == 2 && tab.main.calls == 1);
}

void RouteThroughLinuxVideoReports() {
  content::WebContents tab;
  content::RenderFrameHost iframe;
  tab.main.child = &iframe;
  iframe.parent = &tab.main;
  const ardiacore::LinuxPageDocumentVideo paused{true, false};
  const ardiacore::LinuxPageDocumentVideo playing{true, true};
  iframe.video = &playing;
  ardiacore::LinuxPageMedia media(&tab);
  int finished = 0;
  media.MediaCommand({"rate", 2}, {&finished});
  assert(finished == 1 && iframe.calls == 1 && tab.main.calls == 0);
  tab.main.video = &paused;
  media.MediaCommand({"rate", 1.5}, {&finished});
  assert(finished == 2 && iframe.calls == 2 && tab.main.calls == 0);
  iframe.video = nullptr;
  media.MediaCommand({"rate", 1.25}, {&finished});
  assert(finished == 3 && iframe.calls == 2 && tab.main.calls == 1);
  tab.main.video = nullptr;
  iframe.video = &paused;
  media.MediaCommand({"rate", 0.5}, {&finished});
  assert(finished == 4 && iframe.calls == 3 && tab.main.calls == 1);
  content::MediaSession session{&tab.main};
  tab.session = &session;
  media.MediaCommand({"rate", 2}, {&finished});
  assert(finished == 5 && iframe.calls == 3 && tab.main.calls == 2);
  media.MediaCommand({"play", 0}, {&finished});
  assert(finished == 6 && session.operations == 1 && iframe.calls == 3 && tab.main.calls == 2);
}

void KeepRoutedInlineFrames() {
  using ardia::desktop::RunDesktopMediaCommand;
  content::WebContents tab;
  content::RenderFrameHost inline_frame;
  tab.main.child = &inline_frame;
  inline_frame.parent = &tab.main;
  content::MediaSession session{&inline_frame};
  tab.session = &session;
  for (GURL url : {GURL{false, true, false}, GURL{false, false, true}}) {
    inline_frame.url = url;
    const int before = inline_frame.calls;
    RunDesktopMediaCommand(&tab, "rate", 2);
    RunDesktopMediaCommand(&tab, "seekBy", 15);
    assert(inline_frame.calls == before + 2 && tab.main.calls == 0);
  }
  tab.main.url.web = false;
  RunDesktopMediaCommand(&tab, "rate", 2);
  assert(inline_frame.calls == 4 && tab.main.calls == 0);
  tab.main.url.blank = true;
  RunDesktopMediaCommand(&tab, "rate", 2);
  assert(inline_frame.calls == 4 && tab.main.calls == 0);
}

int main(int argc, char** argv) {
  assert(argc == 2);
  content::WebContents tab;
  content::RenderFrameHost child;
  tab.main.child = &child;
  content::MediaSession session{&child};
  tab.session = &session;
  const std::string_view platform = argv[1];
  if (platform == "windows") {
    ardia_win::MediaCommand(&tab, {"rate", 1.5}, {});
    assert(child.calls == 1 && tab.main.calls == 0);
    ardia_win::MediaCommand(&tab, {"rate", 17}, {});
    assert(child.calls == 1 && tab.main.calls == 0);
    ardia_win::MediaCommand(&tab, {"play", 0}, {});
    assert(tab.main.calls == 1);
  } else if (platform == "linux-video-reports") {
    RouteThroughLinuxVideoReports();
  } else if (platform == "inline-frames") {
    KeepRoutedInlineFrames();
  } else if (platform == "linux-app-host-tab-call") {
    RouteLinuxAppHostTabCallsThroughVideoReports();
  } else {
    using ardia::desktop::RunDesktopMediaCommand;
    RunDesktopMediaCommand(&tab, "seekBy", 15);
    assert(child.calls == 1 && tab.main.calls == 0);
    child.active = false;
    RunDesktopMediaCommand(&tab, "rate", 2);
    assert(child.calls == 1 && tab.main.calls == 0);
    child.active = true;
    tab.session = nullptr;
    RunDesktopMediaCommand(&tab, "toggle", 0);
    assert(tab.main.calls == 1 && child.calls == 1);
    RunDesktopMediaCommand(&tab, "rate", 2, &child);
    assert(tab.main.calls == 1 && child.calls == 2);
    tab.session = &session;
    session.active = true;
    RunDesktopMediaCommand(&tab, "seekBy", 15);
    assert(session.operations == 1 && tab.main.calls == 1 && child.calls == 2);
    RunDesktopMediaCommand(&tab, "rate", 2);
    assert(session.operations == 1 && tab.main.calls == 1 && child.calls == 3);
    tab.session = nullptr;
    tab.main.url.web = false;
    RunDesktopMediaCommand(&tab, "rate", 2);
    assert(tab.main.calls == 1);
  }
}
"""


MEDIA_POLICY_PROGRAM = r"""
#include <cassert>
#include <limits>
#include <string>

#include "ardia/desktop/ac_desktop_media_policy.h"

namespace media = ardia::desktop_media;

int main() {
  assert(media::IsValidPlaybackRate(0.0625));
  assert(media::IsValidPlaybackRate(1.0));
  assert(media::IsValidPlaybackRate(1.5));
  assert(media::IsValidPlaybackRate(16.0));
  assert(!media::IsValidPlaybackRate(0.0));
  assert(!media::IsValidPlaybackRate(-1.0));
  assert(!media::IsValidPlaybackRate(0.0624));
  assert(!media::IsValidPlaybackRate(16.01));
  assert(!media::IsValidPlaybackRate(std::numeric_limits<double>::quiet_NaN()));
  assert(!media::IsValidPlaybackRate(std::numeric_limits<double>::infinity()));
  const std::string script = media::MediaCommandScript("{\"action\":\"rate\",\"seconds\":1.5}");
  assert(script.find("case 'rate':") != std::string::npos);
  assert(script.find("{\"action\":\"rate\",\"seconds\":1.5})") != std::string::npos);
  return 0;
}
"""


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class MediaPolicyTests(unittest.TestCase):
    def test_media_commands_run_once_in_the_routed_frame(self):
        def function(path, signature):
            source = path.read_text()
            start = source.index(f'{signature}(')
            return source[start:source.index('\n}', start) + 2]

        def media_dispatch(path):
            source = path.read_text()
            start = source.index('  if (method == "mediaCommand") {')
            return source[start:source.index('\n  }\n', start) + 4]

        def app_host_media_hook(path):
            source = path.read_text()
            start = source.index('DesktopTabCallHooks TabCallHooks(')
            hooks = source[start:source.index('\n  }\n', start)]
            return '\n'.join(re.findall(r'^\s*hooks\.media_command = [^;]*;', hooks, re.M))

        linux_media = LINUX / 'ac_linux_page_media.cc'
        app_host = LINUX / 'ac_linux_app_host.cc'
        program = MEDIA_ROUTING_PROGRAM.replace('@DESKTOP@', function(DESKTOP / 'ac_desktop_tab_calls.cc', 'void RunDesktopMediaCommand'))
        program = program.replace('@SESSION_ACTIVE@', function(DESKTOP / 'ac_desktop_tab_calls.cc', 'bool SessionIsActive'))
        program = program.replace('@TRY_HANDLE@', function(DESKTOP / 'ac_desktop_tab_calls.cc', 'bool TryHandleDesktopMediaCommand'))
        program = program.replace('@WINDOWS@', function(WIN / 'tab_calls.cc', 'void MediaCommand'))
        program = program.replace('@LINUX@', function(linux_media, 'content::RenderFrameHost* LinuxReportedVideoFrame')
                                  + '\n' + function(linux_media, 'void LinuxPageMedia::MediaCommand'))
        program = program.replace('@DISPATCH@', media_dispatch(DESKTOP / 'ac_desktop_tab_calls.cc'))
        program = program.replace('@APP_HOST_MEDIA@', function(app_host, 'void RunLinuxTabMediaCommand'))
        program = program.replace('@APP_HOST_HOOK@', app_host_media_hook(app_host))
        with tempfile.TemporaryDirectory(prefix='ardia-media-routing-') as scratch:
            unit = pathlib.Path(scratch, 'routing.cc')
            unit.write_text(program)
            binary = unit.with_suffix('')
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                            '-I', str(SOURCE), str(unit), '-o', str(binary)], check=True, timeout=120)
            for platform in ('linux', 'windows', 'linux-video-reports', 'inline-frames', 'linux-app-host-tab-call'):
                with self.subTest(platform=platform):
                    subprocess.run([str(binary), platform], check=True, timeout=60)

    def test_playback_rate_bounds_and_script_builder(self):
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-media-') as scratch:
            unit = pathlib.Path(scratch, 'media_policy_test.cc')
            unit.write_text(MEDIA_POLICY_PROGRAM)
            binary = pathlib.Path(scratch, 'media_policy_test')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(SOURCE), str(unit),
                                    '-o', str(binary)], capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'no C++ compiler')
class TabCallDispatchTests(unittest.TestCase):
    def test_has_live_frame_and_set_zoom_match_desktop_protocol(self):
        tab_calls = (DESKTOP / 'ac_desktop_tab_calls.cc').read_text()
        frame_helpers = tab_calls[tab_calls.index('std::string FrameIdOf('):tab_calls.index('\nbool WakeDesktopTabIfSleeping(')]
        frame_helpers = frame_helpers.replace('\n}\n\nbool HasLiveDesktopFrame(', '\n\nbool HasLiveDesktopFrame(')
        zoom_branch_start = tab_calls.index('  if (op == "setZoom") {')
        zoom_branch = tab_calls[zoom_branch_start:tab_calls.index('\n  }\n', zoom_branch_start) + 4]
        program = r"""
#include <cassert>
#include <cmath>
#include <functional>
#include <limits>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace base {
std::string NumberToString(int value) { return std::to_string(value); }
std::string StrCat(std::initializer_list<std::string_view> pieces) {
  std::string out;
  for (std::string_view piece : pieces) out.append(piece);
  return out;
}
class DictValue {
 public:
  void SetString(std::string key, std::string value) { strings_[std::move(key)] = std::move(value); }
  void SetDouble(std::string key, double value) { doubles_[std::move(key)] = value; }
  const std::string* FindString(std::string_view key) const {
    auto it = strings_.find(std::string(key));
    return it == strings_.end() ? nullptr : &it->second;
  }
  std::optional<double> FindDouble(std::string_view key) const {
    auto it = doubles_.find(std::string(key));
    return it == doubles_.end() ? std::nullopt : std::optional<double>(it->second);
  }
 private:
  std::map<std::string, std::string> strings_;
  std::map<std::string, double> doubles_;
};
}

namespace content {
struct ChildId {
  int value = 0;
  int GetUnsafeValue() const { return value; }
};
struct GlobalRenderFrameHostId {
  ChildId child_id;
  int frame_routing_id = 0;
};
struct Page {
  bool primary = true;
  bool IsPrimary() const { return primary; }
};
class RenderFrameHost {
 public:
  GlobalRenderFrameHostId id;
  bool live = false;
  Page page;
  std::vector<RenderFrameHost*> tree;
  GlobalRenderFrameHostId GetGlobalId() const { return id; }
  bool IsRenderFrameLive() const { return live; }
  const Page& GetPage() const { return page; }
  void ForEachRenderFrameHost(const std::function<void(RenderFrameHost*)>& fn) {
    for (RenderFrameHost* frame : tree) fn(frame);
  }
};
class WebContents {
 public:
  RenderFrameHost* main = nullptr;
  RenderFrameHost* GetPrimaryMainFrame() const { return main; }
};
}

namespace blink {
double ZoomFactorToZoomLevel(double factor) { return factor * 10.0; }
}

namespace ardia {
std::optional<double> last_zoom_level;
void SetZoomInPage(content::WebContents*, double level) { last_zoom_level = level; }
}

struct DummyReply {
  bool ok = false;
  std::string error;
};
base::DictValue ErrorDict(std::string_view message) {
  base::DictValue d;
  d.SetString("error", std::string(message));
  return d;
}
void ReplyOk(DummyReply& reply) { reply.ok = true; }
void ReplyDict(DummyReply& reply, base::DictValue dict) {
  if (const std::string* err = dict.FindString("error")) {
    reply.error = *err;
  }
}

""" + frame_helpers + r"""

bool RunSetZoom(content::WebContents* contents,
                const base::DictValue& args,
                DummyReply& reply) {
  std::string_view op = "setZoom";
""" + zoom_branch + r"""
  return false;
}

int main() {
  content::RenderFrameHost main{{{1}, 2}, true, {true}, {}};
  content::RenderFrameHost child_live{{{1}, 9}, true, {true}, {}};
  content::RenderFrameHost child_dead{{{1}, 10}, false, {true}, {}};
  content::RenderFrameHost non_primary{{{2}, 5}, true, {false}, {}};
  main.tree = {&main, &child_live, &child_dead, &non_primary};
  content::WebContents tab{&main};

  base::DictValue empty;
  assert(HasLiveDesktopFrame(&tab, empty));
  assert(!HasLiveDesktopFrame(nullptr, empty));

  base::DictValue ask_main;
  ask_main.SetString("frame", "1:2");
  assert(HasLiveDesktopFrame(&tab, ask_main));

  base::DictValue ask_child_live;
  ask_child_live.SetString("frame", "1:9");
  assert(HasLiveDesktopFrame(&tab, ask_child_live));

  base::DictValue ask_child_dead;
  ask_child_dead.SetString("frame", "1:10");
  assert(!HasLiveDesktopFrame(&tab, ask_child_dead));

  base::DictValue ask_non_primary;
  ask_non_primary.SetString("frame", "2:5");
  assert(!HasLiveDesktopFrame(&tab, ask_non_primary));

  base::DictValue ask_missing;
  ask_missing.SetString("frame", "99:99");
  assert(!HasLiveDesktopFrame(&tab, ask_missing));

  base::DictValue ask_frame_id;
  ask_frame_id.SetString("frameId", "1:9");
  assert(HasLiveDesktopFrame(&tab, ask_frame_id));

  main.live = false;
  assert(!HasLiveDesktopFrame(&tab, empty));
  assert(HasLiveDesktopFrame(&tab, ask_child_live));

  base::DictValue factor_and_zoom;
  factor_and_zoom.SetDouble("factor", 1.5);
  factor_and_zoom.SetDouble("zoom", 2.0);
  ardia::last_zoom_level.reset();
  DummyReply ok_reply;
  assert(RunSetZoom(&tab, factor_and_zoom, ok_reply));
  assert(ok_reply.ok && ok_reply.error.empty());
  assert(ardia::last_zoom_level && *ardia::last_zoom_level == 15.0);

  base::DictValue zoom_only;
  zoom_only.SetDouble("zoom", 1.25);
  ardia::last_zoom_level.reset();
  DummyReply zoom_reply;
  assert(RunSetZoom(&tab, zoom_only, zoom_reply));
  assert(zoom_reply.ok && zoom_reply.error.empty());
  assert(ardia::last_zoom_level && *ardia::last_zoom_level == 12.5);

  base::DictValue bad_factor;
  bad_factor.SetDouble("factor", std::numeric_limits<double>::quiet_NaN());
  ardia::last_zoom_level.reset();
  DummyReply bad_reply;
  assert(RunSetZoom(&tab, bad_factor, bad_reply));
  assert(!bad_reply.ok && bad_reply.error == "bad arguments");
  assert(!ardia::last_zoom_level);

  base::DictValue zero_factor;
  zero_factor.SetDouble("factor", 0.0);
  ardia::last_zoom_level.reset();
  DummyReply zero_reply;
  assert(RunSetZoom(&tab, zero_factor, zero_reply));
  assert(!zero_reply.ok && zero_reply.error == "bad arguments");
  assert(!ardia::last_zoom_level);

  base::DictValue missing_factor;
  ardia::last_zoom_level.reset();
  DummyReply missing_reply;
  assert(RunSetZoom(&tab, missing_factor, missing_reply));
  assert(!missing_reply.ok && missing_reply.error == "bad arguments");
  assert(!ardia::last_zoom_level);

  return 0;
}
"""
        compiler = os.environ.get('CXX', 'c++')
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-tab-calls-') as scratch:
            unit = pathlib.Path(scratch, 'tab_calls_test.cc')
            unit.write_text(program)
            binary = pathlib.Path(scratch, 'tab_calls_test')
            built = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', str(unit),
                                    '-o', str(binary)], capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
