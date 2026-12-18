import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from support import SOURCE, method as body

LAYER_SOURCE = SOURCE.parents[1] / 'chromium' / 'src'
HOST = SOURCE / 'ardia/linux/ac_linux_host.cc'
APP_HOST = SOURCE / 'ardia/linux/ac_linux_app_host.cc'
DESKTOP_OBSERVER = SOURCE.parents[1] / 'ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.cc'


PRELUDE = r'''
#include <cmath>
#include <cstdio>
#include <functional>
#include <limits>
#include <map>
#include <memory>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

#include "chrome/browser/ardia/ac_load_signals.h"

#define FROM_HERE 0

namespace base {
struct DictValue {
  std::map<std::string, std::variant<bool, double, std::string>> values;
  void Put(std::string_view key, bool value) { values[std::string(key)] = value; }
  void Put(std::string_view key, double value) { values[std::string(key)] = value; }
  void Put(std::string_view key, const std::string& value) { values[std::string(key)] = value; }
  template <class T> DictValue& Set(std::string_view key, T value) & { Put(key, value); return *this; }
  template <class T> DictValue&& Set(std::string_view key, T value) && { Put(key, value); return std::move(*this); }
  bool Flag(const std::string& key) const { auto found = values.find(key); return found != values.end() && std::get<bool>(found->second); }
  double Number(const std::string& key) const { return std::get<double>(values.at(key)); }
};
template <class T> class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(T* value, std::weak_ptr<bool> alive) : value_(value), alive_(std::move(alive)) {}
  T* get() const { return alive_.expired() ? nullptr : value_; }
  explicit operator bool() const { return get() != nullptr; }
 private:
  T* value_ = nullptr;
  std::weak_ptr<bool> alive_;
};
template <class T> class WeakPtrFactory {
 public:
  explicit WeakPtrFactory(T* value) : value_(value) {}
  WeakPtr<T> GetWeakPtr() { return WeakPtr<T>(value_, alive_); }
 private:
  T* value_;
  std::shared_ptr<bool> alive_ = std::make_shared<bool>(true);
};
template <class C> std::function<void()> BindOnce(void (C::*method)(), WeakPtr<C> target) {
  return [=]() { if (C* object = target.get()) (object->*method)(); };
}
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() { static SequencedTaskRunner runner; return &runner; }
  std::vector<std::function<void()>> tasks;
  void PostTask(int, std::function<void()> task) { tasks.push_back(std::move(task)); }
};
using SingleThreadTaskRunner = SequencedTaskRunner;
struct Time {
  static Time Now() { return Time(); }
  long long InMillisecondsSinceUnixEpoch() const { return 1763112345678; }
};
}

namespace net {
struct HttpResponseHeaders {
  int response_code() const { return 200; }
};
}

struct GURL {
  std::string value;
  const std::string& spec() const { return value; }
  bool is_valid() const { return !value.empty(); }
};

namespace content {
struct NavigationController {
  bool back = false;
  bool forward = false;
  bool CanGoBack() const { return back; }
  bool CanGoForward() const { return forward; }
};
struct WebContents {
  NavigationController controller;
  bool shows_loading_ui = false;
  GURL visible{"https://speedometer.test/"};
  GURL committed{"https://speedometer.test/"};
  std::string title = "Speedometer";
  NavigationController& GetController() { return controller; }
  bool ShouldShowLoadingUI() const { return shows_loading_ui; }
  bool IsLoading() const { return shows_loading_ui; }
  const GURL& GetVisibleURL() const { return visible; }
  const GURL& GetLastCommittedURL() const { return committed; }
  std::string GetTitle() const { return title; }
};
struct NavigationHandle {
  bool primary = true;
  bool committed = true;
  bool same_document = false;
  bool IsInPrimaryMainFrame() const { return primary; }
  bool HasCommitted() const { return committed; }
  bool IsSameDocument() const { return same_document; }
  const net::HttpResponseHeaders* GetResponseHeaders() const { return nullptr; }
};
}

using Log = std::vector<std::string>;

std::string Number(double value) {
  char text[32];
  std::snprintf(text, sizeof(text), "%g", value);
  return text;
}

struct Owner {
  bool ReportsCommits() const { return false; }
};

struct Commits {
  int notes = 0;
  void Note(double, int) { ++notes; }
  void Report(base::DictValue&) const {}
};

class TabBinding;

struct Page {
  TabBinding* binding = nullptr;
  Log* log = nullptr;
  bool EmitNavigation();
};

class TabBinding {
 public:
  TabBinding(content::WebContents* contents, Log* log) : contents_(contents), log_(log) {
    page_ = std::make_unique<Page>();
    page_->binding = this;
    page_->log = log;
  }
  base::DictValue Navigation() const;
  void ReportNavigation();
  void ReportLoadingChange();
  void DidFinishNavigation(content::NavigationHandle* handle);
  void DidStartLoading();
  void DidStopLoading();
  void LoadProgressChanged(double progress);
  void ReportPresentation(std::string name, base::DictValue data) { log_->push_back(name + ":" + Number(data.Number("progress"))); }
  void ReportWoke() {}
  base::WeakPtr<TabBinding> GetWeakPtr() { return weak_factory_.GetWeakPtr(); }
  content::WebContents* contents_;
  Log* log_;
  Owner* owner_ = nullptr;
  bool wake_ready_pending = false;
  Commits commits_;
  mutable ardia::LoadSignals reported_;
  std::unique_ptr<Page> page_;
  base::WeakPtrFactory<TabBinding> weak_factory_{this};
};

bool Page::EmitNavigation() {
  const base::DictValue state = binding->Navigation();
  log->push_back(std::string("nav:L") + (state.Flag("isLoading") ? "1" : "0") +
                 "B" + (state.Flag("canGoBack") ? "1" : "0") +
                 "F" + (state.Flag("canGoForward") ? "1" : "0"));
  return true;
}

size_t DrainPostedTasks() {
  auto& queue = base::SingleThreadTaskRunner::GetCurrentDefault()->tasks;
  size_t ran = 0;
  while (!queue.empty()) {
    auto tasks = std::move(queue);
    queue.clear();
    for (auto& task : tasks) {
      task();
      ++ran;
    }
  }
  return ran;
}

class DesktopTabObserver {
 public:
  DesktopTabObserver(content::WebContents* contents, Log* log) : contents_(contents), log_(log) {}
  content::WebContents* web_contents() const { return contents_; }
  void SendNavigation() {
    navigation_pending_ = false;
    const bool no_page = left_by_download_ && !contents_->IsLoading();
    last_visible_url_ = no_page ? std::string() : contents_->GetVisibleURL().spec();
    const bool shows_loading_ui = contents_->ShouldShowLoadingUI();
    auto& controller = contents_->GetController();
    load_signals_.NoteLoadingUi(shows_loading_ui);
    load_signals_.NoteHistory(controller.CanGoBack(), controller.CanGoForward());
    log_->push_back(std::string("nav:L") + (shows_loading_ui ? "1" : "0") + "B" + (controller.CanGoBack() ? "1" : "0"));
  }
  void Send(std::string_view name, base::DictValue data) { log_->push_back(std::string(name) + ":" + Number(data.Number("progress"))); }
  void ObserveHelpers() {}
  void CheckSecurity() {}
  void NoteNavigation();
  void SendPendingNavigation();
  void NoteLoadingChange();
  void DidStartLoading();
  void DidStopLoading();
  void LoadProgressChanged(double progress);
  void SendProgress(double progress);
  void NoteHistoryChange();
  content::WebContents* contents_;
  Log* log_;
  bool navigation_pending_ = false;
  bool left_by_download_ = false;
  std::string last_visible_url_;
  ardia::LoadSignals load_signals_;
  base::WeakPtrFactory<DesktopTabObserver> weak_factory_{this};
};
'''

TESTS = r'''
int failures = 0;

void Expect(bool ok, const char* what) {
  if (!ok) {
    std::printf("FAIL %s\n", what);
    ++failures;
  }
}

std::string Joined(const Log& log) {
  std::string text;
  for (const std::string& entry : log) text += entry + " ";
  return text;
}

void ExpectLog(const Log& log, const Log& expected, const char* what) {
  if (log != expected) std::printf("  got: %s\n  want: %s\n", Joined(log).c_str(), Joined(expected).c_str());
  Expect(log == expected, what);
}

struct World {
  content::WebContents contents;
  Log log;
  TabBinding binding{&contents, &log};
  World() {
    binding.Navigation();
  }
};

void SubframeStormStaysQuiet() {
  World w;
  content::NavigationHandle subframe;
  subframe.primary = false;
  for (int run = 0; run < 200; ++run) {
    w.binding.DidStartLoading();
    w.binding.LoadProgressChanged(0.4);
    w.binding.DidFinishNavigation(&subframe);
    w.binding.DidStopLoading();
  }
  ExpectLog(w.log, {}, "two hundred iframe loads report nothing");
}

void TopFrameFinishesWhileAnIframeKeepsLoading() {
  World w;
  w.contents.shows_loading_ui = true;
  w.binding.DidStartLoading();
  w.binding.LoadProgressChanged(0.1);
  w.binding.LoadProgressChanged(0.1);
  w.binding.LoadProgressChanged(0.5);
  w.contents.controller.back = true;
  content::NavigationHandle main_frame;
  w.binding.DidFinishNavigation(&main_frame);
  w.contents.shows_loading_ui = false;
  w.binding.LoadProgressChanged(1.0);
  w.binding.DidStopLoading();
  ExpectLog(w.log, {"nav:L1B0F0", "progress:0.1", "progress:0.5", "nav:L1B1F0", "progress:1", "nav:L0B1F0"},
            "the final progress lands before the loading UI turns off while an iframe still loads");
}

void TopFrameNavigationPromotesAnIframeLoad() {
  World w;
  w.binding.DidStartLoading();
  w.contents.shows_loading_ui = true;
  w.binding.LoadProgressChanged(0.1);
  ExpectLog(w.log, {"nav:L1B0F0", "progress:0.1"}, "a top-frame navigation during an iframe load shows the loading UI");
}

void InvalidProgressIsDropped() {
  World w;
  w.contents.shows_loading_ui = true;
  w.binding.DidStartLoading();
  w.binding.LoadProgressChanged(std::numeric_limits<double>::quiet_NaN());
  w.binding.LoadProgressChanged(std::numeric_limits<double>::quiet_NaN());
  w.binding.LoadProgressChanged(std::numeric_limits<double>::infinity());
  w.binding.LoadProgressChanged(1.7);
  w.binding.LoadProgressChanged(4.0);
  w.binding.LoadProgressChanged(-3.0);
  ExpectLog(w.log, {"nav:L1B0F0", "progress:1", "progress:0"}, "NaN and infinity are dropped, out-of-range progress is clamped once");
}

void IframeHistoryReachesTheHost() {
  World w;
  content::NavigationHandle subframe;
  subframe.primary = false;
  w.contents.controller.back = true;
  w.binding.DidFinishNavigation(&subframe);
  w.binding.DidFinishNavigation(&subframe);
  content::NavigationHandle unfinished = subframe;
  unfinished.committed = false;
  w.contents.controller.forward = true;
  w.binding.DidFinishNavigation(&unfinished);
  ExpectLog(w.log, {"nav:L0B1F0"}, "an iframe commit that adds history reports it once, an uncommitted one never");
  w.binding.DidStopLoading();
  ExpectLog(w.log, {"nav:L0B1F0", "nav:L0B1F1"}, "the next load edge still reports history the iframe changed");
}

struct AppWorld {
  content::WebContents contents;
  Log log;
  DesktopTabObserver observer{&contents, &log};
  AppWorld() {
    DrainPostedTasks();
    observer.SendNavigation();
    log.clear();
  }
};

void AppHostStartsLoadingBeforeProgress() {
  AppWorld w;
  w.contents.shows_loading_ui = true;
  w.observer.DidStartLoading();
  w.observer.LoadProgressChanged(0.1);
  ExpectLog(w.log, {"nav:L1B0", "progress:0.1"}, "the app host sends isLoading before the first progress, without waiting for a task");
  w.observer.LoadProgressChanged(0.1);
  w.observer.LoadProgressChanged(std::numeric_limits<double>::quiet_NaN());
  w.observer.LoadProgressChanged(0.6);
  w.contents.shows_loading_ui = false;
  w.observer.LoadProgressChanged(1.0);
  ExpectLog(w.log, {"nav:L1B0", "progress:0.1", "progress:0.6", "progress:1", "nav:L0B0"},
            "the app host lands the final progress before isLoading turns off");
  w.observer.DidStopLoading();
  Expect(DrainPostedTasks() == 0, "a stop the progress already reported queues no navigation");
  ExpectLog(w.log, {"nav:L1B0", "progress:0.1", "progress:0.6", "progress:1", "nav:L0B0"},
            "the stop sends no second navigation once isLoading is already off");
}

void AppHostFastLoadKeepsBothEdges() {
  AppWorld w;
  w.contents.shows_loading_ui = true;
  w.observer.DidStartLoading();
  w.contents.shows_loading_ui = false;
  w.observer.DidStopLoading();
  Expect(DrainPostedTasks() == 0, "a fast load leaves no queued navigation behind");
  ExpectLog(w.log, {"nav:L1B0", "nav:L0B0"}, "a load that starts and stops before any task runs still reports isLoading true then false");
}

void AppHostPromotesAnIframeLoad() {
  AppWorld w;
  w.observer.DidStartLoading();
  w.observer.LoadProgressChanged(0.3);
  Expect(DrainPostedTasks() == 0, "an iframe load that never shows loading queues no navigation");
  w.contents.shows_loading_ui = true;
  w.observer.LoadProgressChanged(0.2);
  w.observer.LoadProgressChanged(0.4);
  ExpectLog(w.log, {"nav:L1B0", "progress:0.2", "progress:0.4"},
            "a top-frame navigation during an iframe load shows isLoading before its progress");
}

void AppHostQueuedUpdatesCollapse() {
  AppWorld w;
  w.observer.NoteNavigation();
  w.observer.NoteNavigation();
  w.contents.shows_loading_ui = true;
  w.observer.LoadProgressChanged(0.2);
  Expect(DrainPostedTasks() == 1, "queued navigation updates share one task");
  ExpectLog(w.log, {"nav:L1B0", "progress:0.2"}, "a navigation sent in order leaves the queued one with nothing to send");
}

void AppHostReportsIframeHistory() {
  AppWorld w;
  w.contents.controller.back = true;
  w.observer.NoteHistoryChange();
  w.observer.NoteHistoryChange();
  ExpectLog(w.log, {}, "history changes go through the queued navigation");
  DrainPostedTasks();
  ExpectLog(w.log, {"nav:L0B1"}, "the app host reports an iframe's history change once");
}

void AppHostReportsVisibleUrlChangeWhileLoading() {
  AppWorld w;
  w.contents.shows_loading_ui = true;
  w.contents.visible = GURL{"https://first.test/"};
  w.observer.NoteLoadingChange();
  ExpectLog(w.log, {"nav:L1B0"}, "initial navigation sends immediately when loading flips on");
  w.contents.visible = GURL{"https://second.test/"};
  w.observer.NoteLoadingChange();
  Expect(DrainPostedTasks() == 1, "a visible URL change while still loading queues a navigation");
  ExpectLog(w.log, {"nav:L1B0", "nav:L1B0"}, "the queued navigation reports the updated visible URL");
}

int main() {
  SubframeStormStaysQuiet();
  TopFrameFinishesWhileAnIframeKeepsLoading();
  TopFrameNavigationPromotesAnIframeLoad();
  InvalidProgressIsDropped();
  IframeHistoryReachesTheHost();
  AppHostStartsLoadingBeforeProgress();
  AppHostFastLoadKeepsBothEdges();
  AppHostPromotesAnIframeLoad();
  AppHostQueuedUpdatesCollapse();
  AppHostReportsIframeHistory();
  AppHostReportsVisibleUrlChangeWhileLoading();
  if (failures) return 1;
  std::printf("tab loading scenarios passed\n");
  return 0;
}
'''


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'a C++ compiler is required')
class TabLoadingTests(unittest.TestCase):
    def test_loading_progress_and_history_follow_the_top_frame(self):
        host = HOST.read_text()
        desktop_observer = DESKTOP_OBSERVER.read_text()
        methods = [body(host, 'base::DictValue TabBinding::Navigation() const')]
        methods += [body(host, 'void TabBinding::' + name + '(') for name in [
            'ReportNavigation', 'ReportLoadingChange', 'DidFinishNavigation', 'DidStartLoading', 'DidStopLoading',
            'LoadProgressChanged']]
        methods += [body(desktop_observer, 'void DesktopTabObserver::' + name + '(') for name in [
            'NoteNavigation', 'SendPendingNavigation', 'NoteLoadingChange', 'DidStartLoading', 'DidStopLoading',
            'LoadProgressChanged', 'SendProgress', 'NoteHistoryChange']]
        with tempfile.TemporaryDirectory(prefix='ardia-tab-loading-') as directory:
            test = Path(directory) / 'loading.cc'
            test.write_text(PRELUDE + '\n'.join(methods) + TESTS)
            binary = Path(directory) / 'loading'
            build = subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                                    '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                                    '-I', str(LAYER_SOURCE), str(test), '-o', str(binary)],
                                   capture_output=True, text=True, timeout=120)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30,
                                    env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('tab loading scenarios passed', result.stdout)

    def test_the_app_host_wires_subframe_history_and_sends_what_it_caches(self):
        self.assertIn('using AppTabObserver = ardia::desktop::DesktopTabObserver;', APP_HOST.read_text())
        desktop_observer = DESKTOP_OBSERVER.read_text()
        finished = body(desktop_observer, 'void DesktopTabObserver::DidFinishNavigation(')
        self.assertRegex(finished, r'if \(!handle->IsInPrimaryMainFrame\(\)\) \{\s*if \(handle->HasCommitted\(\)\) \{\s*NoteHistoryChange\(\);')
        started = body(desktop_observer, 'void DesktopTabObserver::DidStartNavigation(')
        self.assertIn('NoteLoadingChange();', started)
        self.assertNotIn('NoteNavigation();', started)
        sent = body(desktop_observer, 'void DesktopTabObserver::SendNavigation(')
        self.assertIn('navigation_pending_ = false;', sent)
        self.assertIn('load_signals_.NoteLoadingUi(shows_loading_ui);', sent)
        self.assertIn('load_signals_.NoteHistory(controller.CanGoBack(), controller.CanGoForward());', sent)
        self.assertIn('data.Set("isLoading", shows_loading_ui);', sent)


ISOLATED_WORLD_PATCH = SOURCE.parents[1] / 'patches/chromium-isolated-world-trusted-events.patch'


def extract_added_block(patch_text, file_path, start_line, end_line):
    in_file = False
    added = []
    for line in patch_text.splitlines():
        if line.startswith('diff --git '):
            in_file = line.endswith(' b/' + file_path)
            continue
        if in_file and line.startswith('+') and not line.startswith('+++'):
            added.append(line[1:])
    start = next(i for i, line in enumerate(added) if start_line in line)
    end = next(i for i in range(start, len(added)) if added[i] == end_line)
    return '\n'.join(added[start:end + 1])


def patched_hunks(patch_text, file_path):
    hunks = []
    in_file = False
    for line in patch_text.splitlines():
        if line.startswith('diff --git '):
            in_file = line.endswith(' b/' + file_path)
            continue
        if not in_file or line.startswith(('---', '+++', 'index ')):
            continue
        if line.startswith('@@'):
            hunks.append({'header': line, 'lines': []})
        elif hunks and not line.startswith('-'):
            hunks[-1]['lines'].append(line[1:])
    return hunks


class IsolatedWorldDispatchExitTests(unittest.TestCase):
    def assert_cleanup_at_dispatch_exit(self, file_path, function, before, cleanup, after):
        hunks = [hunk for hunk in patched_hunks(ISOLATED_WORLD_PATCH.read_text(), file_path) if cleanup[0] in '\n'.join(hunk['lines'])]
        self.assertEqual(len(hunks), 1, f'{file_path} clears the allowed click once')
        self.assertIn(function, hunks[0]['header'])
        lines = [line.strip() for line in hunks[0]['lines']]
        start = lines.index(cleanup[0])
        self.assertEqual(lines[start - 1], before)
        self.assertEqual(lines[start:start + len(cleanup)], cleanup)
        self.assertEqual(next(line for line in lines[start + len(cleanup):] if line), after)

    def test_node_dispatch_clears_the_allowed_click_after_listeners_run(self):
        self.assert_cleanup_at_dispatch_exit(
            'third_party/blink/renderer/core/dom/events/event_dispatcher.cc',
            'EventDispatcher::DispatchEventPostProcess(',
            'event_->SetEventPhase(Event::PhaseType::kNone);',
            ['if (!event_->isTrusted() && event_->type() == event_type_names::kClick) {',
             'DOMWrapperWorld::ClearAllowedUntrustedClick(event_);',
             '}'],
            '// 8. Set event\'s currentTarget attribute to null.',
        )

    def test_target_dispatch_clears_the_allowed_click_before_returning(self):
        self.assert_cleanup_at_dispatch_exit(
            'third_party/blink/renderer/core/dom/events/event_target.cc',
            'EventTarget::DispatchEventInternal(Event& event)',
            'event.SetEventPhase(Event::PhaseType::kNone);',
            ['if (!event.isTrusted() && event.type() == event_type_names::kClick) {',
             'DOMWrapperWorld::ClearAllowedUntrustedClick(&event);',
             '}'],
            'return dispatch_result;',
        )


@unittest.skipUnless(shutil.which(os.environ.get('CXX', 'c++')), 'a C++ compiler is required')
class IsolatedWorldTrustedEventsTests(unittest.TestCase):
    def test_blink_isolated_world_filter_and_per_event_site_cancel_handoff(self):
        patch_text = ISOLATED_WORLD_PATCH.read_text()
        world_methods = extract_added_block(
            patch_text,
            'third_party/blink/renderer/platform/bindings/dom_wrapper_world.h',
            'static void ClearAllowedUntrustedClick(const void* event)',
            '    return true;',
        )
        invoke_guard = extract_added_block(
            patch_text,
            'third_party/blink/renderer/bindings/core/v8/js_based_event_listener.cc',
            'DOMWrapperWorld& world = GetWorld();',
            '  if (!event->CanBeDispatchedInWorld(world))',
        )
        dispatcher_cleanup = extract_added_block(
            patch_text,
            'third_party/blink/renderer/core/dom/events/event_dispatcher.cc',
            'if (!event_->isTrusted() && event_->type() == event_type_names::kClick)',
            '  }',
        )
        target_cleanup = extract_added_block(
            patch_text,
            'third_party/blink/renderer/core/dom/events/event_target.cc',
            'if (!event.isTrusted() && event.type() == event_type_names::kClick)',
            '  }',
        )
        harness = f'''
#include <cstdint>
#include <cstdio>
#include <string_view>

static bool g_main_thread = true;
static bool IsMainThread() {{ return g_main_thread; }}

namespace event_type_names {{
constexpr std::string_view kClick = "click";
constexpr std::string_view kMousedown = "mousedown";
constexpr std::string_view kMouseup = "mouseup";
constexpr std::string_view kKeydown = "keydown";
constexpr std::string_view kPointerdown = "pointerdown";
}}

struct LocalDOMWindow {{}};

struct EventTarget {{
  LocalDOMWindow* window = nullptr;
  LocalDOMWindow* ToLocalDOMWindow() {{ return window; }}
}};

struct DOMWrapperWorld {{
  static inline uintptr_t allowed_untrusted_click_event_ = 0;
  static inline uintptr_t allowed_untrusted_click_target_ = 0;
  static inline int32_t allowed_untrusted_click_world_id_ = 0;
  int32_t world_id_ = 1;
  bool ignore_untrusted_ui_events_ = false;
  uintptr_t pending_mouse_click_target_ = 0;
{world_methods}
  }}
}};

struct Event {{
  std::string_view kind;
  bool trusted = false;
  bool ui_event = false;
  EventTarget* target = nullptr;
  bool isTrusted() const {{ return trusted; }}
  bool IsUIEvent() const {{ return ui_event; }}
  std::string_view type() const {{ return kind; }}
  EventTarget* currentTarget() const {{ return target; }}
  bool CanBeDispatchedInWorld(const DOMWrapperWorld&) const {{ return true; }}
}};

static void FinishNodeDispatch(Event* event_) {{
{dispatcher_cleanup}
}}

static void FinishTargetDispatch(Event& event) {{
{target_cleanup}
}}

struct Listener {{
  DOMWrapperWorld* world_ptr;
  int invoked = 0;
  DOMWrapperWorld& GetWorld() const {{ return *world_ptr; }}
  void Invoke(Event* event) {{
{invoke_guard}
      return;
    invoked++;
  }}
}};

static int failures = 0;
static void Check(bool ok, const char* label) {{
  if (!ok) {{
    std::fprintf(stderr, "FAIL: %s\\n", label);
    failures++;
  }}
}}

int main() {{
  LocalDOMWindow win_a;
  LocalDOMWindow win_b;
  EventTarget target_a{{&win_a}};
  EventTarget target_b{{&win_b}};
  EventTarget doc{{nullptr}};

  DOMWrapperWorld main_world{{0, false}};
  Listener main_listener{{&main_world}};
  Event syn_click{{"click", false, true, &target_a}};
  main_listener.Invoke(&syn_click);
  FinishNodeDispatch(&syn_click);
  Check(main_listener.invoked == 1, "main world still receives untrusted window clicks");

  DOMWrapperWorld iso{{10, true}};
  DOMWrapperWorld other_iso{{11, true}};
  Listener win_l1{{&iso}};
  Listener win_l2{{&iso}};
  Listener win_bubble{{&iso}};
  Listener other_world_l{{&other_iso}};
  Listener doc_l{{&iso}};

  Event syn_key{{"keydown", false, true, &target_a}};
  Event syn_plain_click{{"click", false, false, &target_a}};
  Event syn_wheel{{"wheel", false, true, &target_a}};
  win_l1.Invoke(&syn_click);
  win_l1.Invoke(&syn_key);
  win_l1.Invoke(&syn_plain_click);
  win_l1.Invoke(&syn_wheel);
  Check(win_l1.invoked == 0, "isolated world skips untrusted window UI and click events");

  Event doc_click{{"click", false, true, &doc}};
  Event doc_input{{"input", false, true, &doc}};
  Event win_submit{{"submit", false, false, &target_a}};
  doc_l.Invoke(&doc_click);
  doc_l.Invoke(&doc_input);
  win_l1.Invoke(&win_submit);
  Check(doc_l.invoked == 2, "document click and input still reach isolated world");
  Check(win_l1.invoked == 1, "non-UI window events still reach isolated world");

  Event trusted_up{{"mouseup", true, true, &target_a}};
  win_l1.Invoke(&trusted_up);
  Event other_win_click{{"click", false, true, &target_b}};
  win_l1.Invoke(&other_win_click);
  FinishNodeDispatch(&other_win_click);
  Check(win_l1.invoked == 2, "other window untrusted click is still skipped");

  Event cancel_click_1{{"click", false, true, &target_a}};
  win_l1.Invoke(&cancel_click_1);
  other_world_l.Invoke(&cancel_click_1);
  Check(other_world_l.invoked == 0, "allowed click stays scoped to the world that consumed mouseup");
  Event nested_click{{"click", false, true, &target_a}};
  win_l1.Invoke(&nested_click);
  FinishTargetDispatch(nested_click);
  win_l2.Invoke(&cancel_click_1);
  win_bubble.Invoke(&cancel_click_1);
  FinishNodeDispatch(&cancel_click_1);
  Check(win_l1.invoked == 3 && win_l2.invoked == 1 && win_bubble.invoked == 1,
        "nested distinct click is skipped without stripping later listeners of the allowed click");

  cancel_click_1.target = &target_b;
  win_l1.Invoke(&cancel_click_1);
  FinishTargetDispatch(cancel_click_1);
  Check(win_l1.invoked == 3, "redispatching allowed click in window B is skipped");

  cancel_click_1.target = &target_a;
  win_l1.Invoke(&cancel_click_1);
  FinishTargetDispatch(cancel_click_1);
  Check(win_l1.invoked == 3, "redispatching allowed click in window A is skipped");

  Event cancel_click_2{{"click", false, true, &target_a}};
  win_l1.Invoke(&cancel_click_2);
  FinishNodeDispatch(&cancel_click_2);
  Check(win_l1.invoked == 3, "second untrusted click after handoff is skipped");

  win_l1.Invoke(&trusted_up);
  Event non_bubbling_click{{"click", false, true, &target_a}};
  win_l1.Invoke(&non_bubbling_click);
  FinishNodeDispatch(&non_bubbling_click);
  win_l1.Invoke(&non_bubbling_click);
  FinishTargetDispatch(non_bubbling_click);
  Check(win_l1.invoked == 5,
        "redispatching a non-bubbling click directly on window A after dispatch ends is skipped");

  win_l1.Invoke(&trusted_up);
  Event direct_win_click{{"click", false, true, &target_a}};
  win_l1.Invoke(&direct_win_click);
  g_main_thread = false;
  FinishTargetDispatch(direct_win_click);
  g_main_thread = true;
  win_l2.Invoke(&direct_win_click);
  FinishTargetDispatch(direct_win_click);
  win_l1.Invoke(&direct_win_click);
  FinishTargetDispatch(direct_win_click);
  Check(win_l1.invoked == 7 && win_l2.invoked == 2,
        "worker dispatch cleanup does not touch main-thread state and target dispatch clears on exit");

  win_l1.Invoke(&trusted_up);
  Event trusted_click{{"click", true, true, &target_a}};
  win_l1.Invoke(&trusted_click);
  Event post_trusted_syn{{"click", false, true, &target_a}};
  win_l1.Invoke(&post_trusted_syn);
  Check(win_l1.invoked == 9, "trusted click clears pending mouseup handoff");

  win_l1.Invoke(&trusted_up);
  Event trusted_down{{"mousedown", true, true, &target_a}};
  win_l1.Invoke(&trusted_down);
  win_l1.Invoke(&post_trusted_syn);
  Check(win_l1.invoked == 11, "trusted mousedown clears pending mouseup handoff");

  if (failures) return 1;
  std::printf("isolated world trusted events passed\\n");
  return 0;
}}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-iso-events-') as directory:
            source = Path(directory) / 'iso.cc'
            binary = Path(directory) / 'iso'
            source.write_text(harness)
            build = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                 '-fsanitize=address,undefined', '-fno-omit-frame-pointer', str(source), '-o', str(binary)],
                capture_output=True, text=True, timeout=60)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=15,
                                    env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('isolated world trusted events passed', result.stdout)

    def test_selector_token_collector_fast_path_and_staleness(self):
        patch_path = SOURCE.parents[1] / 'patches/chromium-selector-token-collector-fast-path.patch'
        patch = patch_path.read_text()
        for snippet in (
            '+  DEFINE_STATIC_LOCAL(WeakPersistent<const Document>, doc, ());',
            '+  DEFINE_STATIC_LOCAL(WeakPersistent<HeliumSelectorTokenCollector>, collector, ());',
            '+  if (LastCachedCollector().Get() == this) {',
            '+    LastCachedDocument().Clear();',
            '+  if (impl == recent_class_values_[0] || impl == recent_class_values_[1] ||',
            '+  recent_class_values_[0] = nullptr;',
        ):
            self.assertIn(snippet, patch)

        harness = r'''
#include <cstdint>
#include <cstdio>
#include <set>
#include <string>
#include <vector>

template <typename T>
struct WeakSlot {
  T* ptr = nullptr;
  T* Get() const { return ptr; }
  void Clear() { ptr = nullptr; }
  WeakSlot& operator=(T* p) {
    ptr = p;
    return *this;
  }
};

struct Document {};
struct Collector;
bool g_active = false;
WeakSlot<const Document> g_last_doc;
WeakSlot<Collector> g_last_collector;

struct Collector {
  Document* doc = nullptr;
  bool active = false;
  std::set<std::string> seen_classes;
  std::set<std::string> seen_ids;
  const std::string* recent_class_values[4] = {};
  const std::string* recent_ids[2] = {};
  uint8_t recent_class_next = 0;
  uint8_t recent_id_next = 0;
  std::vector<std::string> queued;

  void Start() {
    Stop();
    g_active = true;
    active = true;
    g_last_doc = doc;
    g_last_collector = this;
  }

  void Stop() {
    if (g_last_collector.Get() == this) {
      g_last_doc.Clear();
      g_last_collector.Clear();
    }
    active = false;
    ForgetHistory();
  }

  void ForgetHistory() {
    seen_classes.clear();
    seen_ids.clear();
    for (auto& slot : recent_class_values) slot = nullptr;
    for (auto& slot : recent_ids) slot = nullptr;
  }

  void AddClass(const std::string* token) {
    if (!token || token->empty()) return;
    for (const auto* slot : recent_class_values) {
      if (slot == token) return;
    }
    const bool is_new = seen_classes.insert(*token).second;
    recent_class_values[recent_class_next & 3] = token;
    ++recent_class_next;
    if (is_new) queued.push_back(*token);
  }

  void AddId(const std::string* token) {
    if (!token || token->empty()) return;
    if (token == recent_ids[0] || token == recent_ids[1]) return;
    const bool is_new = seen_ids.insert(*token).second;
    recent_ids[recent_id_next & 1] = token;
    ++recent_id_next;
    if (is_new) queued.push_back(*token);
  }
};

Collector* ActiveFor(Document* doc, Collector* supplement) {
  if (!g_active) return nullptr;
  if (g_last_doc.Get() == doc) {
    Collector* cached = g_last_collector.Get();
    if (cached && cached->active) return cached;
    g_last_doc.Clear();
    g_last_collector.Clear();
  }
  if (supplement && supplement->active) {
    g_last_doc = doc;
    g_last_collector = supplement;
    return supplement;
  }
  return nullptr;
}

int main() {
  Document d1, d2;
  Collector c1, c2;
  c1.doc = &d1;
  c2.doc = &d2;
  c1.Start();
  if (ActiveFor(&d1, &c1) != &c1) return 1;

  std::string a = "ad-a", b = "ad-b", c = "ad-c", d = "ad-d", e = "ad-e";
  std::string i1 = "id-1", i2 = "id-2", i3 = "id-3";
  c1.AddClass(&a);
  c1.AddClass(&b);
  c1.AddClass(&c);
  c1.AddClass(&d);
  c1.AddClass(&a);
  c1.AddClass(&e);
  c1.AddClass(&a);
  if (c1.queued.size() != 5) return 2;

  c1.AddId(&i1);
  c1.AddId(&i2);
  c1.AddId(&i1);
  c1.AddId(&i3);
  c1.AddId(&i1);
  if (c1.queued.size() != 8) return 3;

  c1.ForgetHistory();
  c1.AddClass(&a);
  c1.AddId(&i1);
  if (c1.queued.size() != 10) return 4;

  g_last_doc.Clear();
  g_last_collector.Clear();
  if (ActiveFor(&d1, nullptr) != nullptr) return 5;

  c2.Start();
  if (ActiveFor(&d2, &c2) != &c2) return 6;
  c2.Stop();
  if (g_last_doc.Get() != nullptr || g_last_collector.Get() != nullptr) return 7;

  std::printf("selector token collector fast path passed\n");
  return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-selector-fast-') as directory:
            source = Path(directory) / 'sel.cc'
            binary = Path(directory) / 'sel'
            source.write_text(harness)
            build = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                 '-fsanitize=address,undefined', str(source), '-o', str(binary)],
                capture_output=True, text=True, timeout=60)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('selector token collector fast path passed', result.stdout)

    def test_lazy_subframe_input_hook_and_config_buffering(self):
        patch_path = SOURCE.parents[1] / 'patches/chromium-lazy-subframe-input-hook.patch'
        patch = patch_path.read_text()
        for snippet in (
            '+BLINK_EXPORT void SetArdiaSubframeInputHook(void (*hook)(WebLocalFrame*)) {',
            '+  if (g_ardia_subframe_input_hook && event_->isTrusted() && frame &&',
            '+      !frame->IsOutermostMainFrame() &&',
            '+      (event_->type() == event_type_names::kMousedown ||',
            '+       event_->type() == event_type_names::kClick ||',
            '+       event_->type() == event_type_names::kKeydown ||',
            '+       event_->type() == event_type_names::kPlay)) {',
        ):
            self.assertIn(snippet, patch)
        agent_source = (SOURCE.parent / 'src/ardia/linux/renderer/ac_linux_page_agent.cc').read_text()
        for snippet in (
            'NeedsImmediateConfigInstall(const std::string& kind,',
            'HasNonNullKey(json, "embedInputAgeMs")',
            'DisableBoolKey(json, "peekOtherSites")',
            'DisableBoolKey(json, "otherSites")',
            'if (top_agent && top_agent->main_blocks_autoplay_)',
        ):
            self.assertIn(snippet, agent_source)

        harness = r'''
#include <cstdio>
#include <map>
#include <string>
#include <vector>

struct WebLocalFrame {
  bool main_frame = false;
  WebLocalFrame* top = nullptr;
  int installs = 0;
  bool deferred = false;
  bool main_blocks_autoplay = false;
  std::string subframe_config;
  std::string subframe_peek_config;
  std::map<std::string, std::string> pending;
  std::vector<std::pair<std::string, std::string>> delivered;
};

void (*g_hook)(WebLocalFrame*) = nullptr;
void SetArdiaSubframeInputHook(void (*hook)(WebLocalFrame*)) { g_hook = hook; }

size_t FindJsonValuePos(const std::string& json, const char* key) {
  const std::string needle = std::string("\"") + key + "\"";
  const size_t pos = json.find(needle);
  if (pos == std::string::npos) return std::string::npos;
  const size_t colon = json.find(':', pos + needle.size());
  if (colon == std::string::npos) return std::string::npos;
  return json.find_first_not_of(" \t\r\n", colon + 1);
}

bool HasTrueBoolKey(const std::string& json, const char* key) {
  const size_t value = FindJsonValuePos(json, key);
  return value != std::string::npos && json.compare(value, 4, "true") == 0;
}

bool HasNonNullKey(const std::string& json, const char* key) {
  const size_t value = FindJsonValuePos(json, key);
  return value != std::string::npos && json.compare(value, 4, "null") != 0;
}

std::string DisableBoolKey(std::string json, const char* key) {
  const size_t value = FindJsonValuePos(json, key);
  if (value != std::string::npos && json.compare(value, 4, "true") == 0) {
    json.replace(value, 4, "false");
  }
  return json;
}

bool NeedsImmediateConfigInstall(const std::string& kind, const std::string& json) {
  if (kind != "config") return false;
  return HasTrueBoolKey(json, "blockAutoplay") || HasNonNullKey(json, "embedInputAgeMs");
}

void RunAtDocumentStart(WebLocalFrame* f) {
  if (!f->main_frame) {
    if (f->top && f->top->main_blocks_autoplay) {
      ++f->installs;
      if (!f->top->subframe_config.empty()) {
        f->delivered.emplace_back("config", f->top->subframe_config);
      }
      if (!f->top->subframe_peek_config.empty()) {
        f->delivered.emplace_back("peekConfig", f->top->subframe_peek_config);
      }
      return;
    }
    f->deferred = true;
    f->pending.clear();
    return;
  }
  ++f->installs;
}

void EnsureDeferred(WebLocalFrame* f) {
  if (!f->deferred) return;
  auto pending = std::move(f->pending);
  f->pending.clear();
  f->deferred = false;
  std::string top_config;
  std::string top_peek;
  if (!pending.count("config") && f->top) {
    top_config = f->top->subframe_config;
    if (!pending.count("peekConfig")) top_peek = f->top->subframe_peek_config;
  }
  ++f->installs;
  if (!top_config.empty()) f->delivered.emplace_back("config", top_config);
  if (!top_peek.empty()) f->delivered.emplace_back("peekConfig", top_peek);
  for (const auto& entry : pending) {
    f->delivered.push_back(entry);
  }
}

void Call(WebLocalFrame* f, const std::string& kind, const std::string& json) {
  if (f->main_frame) {
    if (kind == "config") {
      f->main_blocks_autoplay = HasTrueBoolKey(json, "blockAutoplay");
      f->subframe_config = DisableBoolKey(json, "peekOtherSites");
      f->subframe_peek_config.clear();
    } else if (kind == "peekConfig") {
      f->subframe_peek_config = DisableBoolKey(json, "otherSites");
    }
  }
  if (f->deferred) {
    if ((kind == "config" || kind == "peekConfig") &&
        !NeedsImmediateConfigInstall(kind, json)) {
      f->pending[kind] = json;
      return;
    }
    EnsureDeferred(f);
  }
  f->delivered.emplace_back(kind, json);
}

void Dispatch(WebLocalFrame* f, const std::string& type, bool trusted) {
  if (g_hook && trusted && f && !f->main_frame &&
      (type == "mousedown" || type == "click" || type == "keydown" || type == "play")) {
    g_hook(f);
  }
}

int main() {
  SetArdiaSubframeInputHook(&EnsureDeferred);
  WebLocalFrame main_f, sub_f, kbd_f, media_f, autoplay_f, age_f, cmd_f, late_peek_f, late_autoplay_f;
  main_f.main_frame = true;
  RunAtDocumentStart(&main_f);
  Call(&main_f, "config", "{\"peek\":\"shift\",\"peekOtherSites\":true}");
  Call(&main_f, "peekConfig", "{\"modifier\":\"alt\",\"otherSites\":true}");
  sub_f.top = &main_f;
  late_peek_f.top = &main_f;
  RunAtDocumentStart(&sub_f);
  RunAtDocumentStart(&kbd_f);
  RunAtDocumentStart(&media_f);
  RunAtDocumentStart(&autoplay_f);
  RunAtDocumentStart(&age_f);
  RunAtDocumentStart(&cmd_f);
  RunAtDocumentStart(&late_peek_f);
  if (main_f.installs != 1 || sub_f.installs != 0 || late_peek_f.installs != 0) return 1;

  Call(&sub_f, "config", "{\"blockAutoplay\":false,\"embedInputAgeMs\":null}");
  Call(&sub_f, "peekConfig", "{\"modifier\":\"shift\"}");
  Dispatch(&sub_f, "click", false);
  Dispatch(&sub_f, "focusin", true);
  if (sub_f.installs != 0 || !sub_f.delivered.empty()) return 2;

  Dispatch(&sub_f, "mousedown", true);
  if (sub_f.installs != 1 || sub_f.delivered.size() != 2) return 3;

  Dispatch(&late_peek_f, "mousedown", true);
  if (late_peek_f.installs != 1 || late_peek_f.delivered.size() != 2) return 4;
  if (late_peek_f.delivered[0].second.find("\"peekOtherSites\":false") == std::string::npos) return 5;
  if (late_peek_f.delivered[1].second.find("\"otherSites\":false") == std::string::npos) return 6;

  Dispatch(&kbd_f, "keydown", true);
  if (kbd_f.installs != 1) return 7;

  Dispatch(&media_f, "play", true);
  if (media_f.installs != 1) return 8;

  Call(&autoplay_f, "config", "{\"blockAutoplay\":true}");
  if (autoplay_f.installs != 1 || autoplay_f.delivered.size() != 1) return 9;

  Call(&age_f, "config", "{\"embedInputAgeMs\":250}");
  if (age_f.installs != 1 || age_f.delivered.size() != 1) return 10;

  Call(&cmd_f, "find", "{\"q\":\"x\"}");
  if (cmd_f.installs != 1 || cmd_f.delivered.size() != 1) return 11;

  Call(&main_f, "config", "{\"blockAutoplay\":true,\"peek\":\"shift\",\"peekOtherSites\":true}");
  late_autoplay_f.top = &main_f;
  RunAtDocumentStart(&late_autoplay_f);
  if (late_autoplay_f.installs != 1 || late_autoplay_f.delivered.size() != 1) return 12;
  if (late_autoplay_f.delivered[0].second.find("\"blockAutoplay\":true") == std::string::npos) return 13;

  std::printf("lazy subframe hook passed\n");
  return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-lazy-subframe-') as directory:
            source = Path(directory) / 'lazy.cc'
            binary = Path(directory) / 'lazy'
            source.write_text(harness)
            build = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                 '-fsanitize=address,undefined', str(source), '-o', str(binary)],
                capture_output=True, text=True, timeout=60)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('lazy subframe hook passed', result.stdout)


if __name__ == '__main__':
    unittest.main()
