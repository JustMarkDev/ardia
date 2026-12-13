from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
CORE = REPO / 'engine/ardiacore/src/ardia/core'
DESKTOP = REPO / 'engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_profile_ops.cc'
WINDOWS = REPO / 'scripts/windows/engine/src/ardia/win/private_sessions.cc'
PATCH = REPO / 'engine/patches/chromium-private-profile-browser-lifetime.patch'


def section(source, start, end):
    offset = source.index(start)
    return source[offset:source.index(end, offset + len(start))]


def after_patch():
    return '\n'.join(
        line[1:] for line in PATCH.read_text().splitlines()
        if line.startswith((' ', '+')) and not line.startswith('+++')
    ) + '\n'


FIXTURE = r"""
#include <algorithm>
#include <cassert>
#include <map>
#include <memory>
#include <optional>
#include <vector>

#define BUILDFLAG(x) 0
#define FROM_HERE 0
namespace base {
template <class T> struct WeakPtr {
  T* value = nullptr;
  bool* alive = nullptr;
  T* get() const { return !alive || *alive ? value : nullptr; }
  explicit operator bool() const { return get() != nullptr; }
  T* operator->() const { return get(); }
};
struct SupportsUserData { struct Data {}; };
struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() {
    static SingleThreadTaskRunner runner;
    return &runner;
  }
  int posted = 0;
  void PostTask(int, int) { ++posted; }
};
template <class... Args> int BindOnce(Args...) { return 0; }
}

struct Profile {
  bool otr = true;
  bool alive = true;
  bool dying = false;
  std::unique_ptr<base::SupportsUserData::Data> marker;
  bool IsOffTheRecord() const { return otr; }
  bool IsPrimaryOTRProfileWithRegularParent() const { return otr; }
  bool IsSystemProfile() const { return false; }
  bool ShutdownStarted() const { return dying; }
  base::WeakPtr<Profile> GetWeakPtr() { return {this, &alive}; }
  const auto* GetUserData(const void*) const { return marker.get(); }
  void SetUserData(const void*, std::unique_ptr<base::SupportsUserData::Data> data) {
    marker = std::move(data);
  }
};

bool inside_browser_destruction = false;
int released_profiles = 0;
struct ProfileDestroyer {
  static void DestroyOTRProfileWhenAppropriate(Profile* profile) {
    assert(!inside_browser_destruction && profile->alive);
    profile->dying = true;
    ++released_profiles;
  }
};

struct BrowserProcess {
  bool IsShuttingDown() const { return false; }
} process;
BrowserProcess* g_browser_process = &process;

namespace browser_shutdown {
bool quitting = false;
bool IsTryingToQuit() { return quitting; }
}
namespace ardiacore {
bool IsProfileDying(const Profile* profile) { return profile->dying; }
}
using ardiacore::IsProfileDying;
bool IsProfileDeleting(const Profile*) { return false; }

struct WindowHost;
struct TabStrip {
  bool empty() const { return true; }
  void RemoveObserver(WindowHost*) {}
};
struct BrowserWindowInterface {
  enum class CreationStatus { kOk };
};
auto GetBrowserWindowCreationStatusForProfile(const Profile&) {
  return BrowserWindowInterface::CreationStatus::kOk;
}
struct Browser {
  TabStrip tabs;
  bool closing = false;
  bool pending_delete = false;
  bool IsDeleteScheduled() const { return pending_delete; }
  TabStrip* GetTabStripModel() { return &tabs; }
};
struct ACBrowserWindow {
  Browser* value;
  Browser* browser() const { return value; }
};
bool IsClosing(Browser* browser) { return browser->closing || browser->IsDeleteScheduled(); }

struct ProfileRef {
  Profile* value;
  Profile& get() const { return *value; }
  Profile* operator->() const { return value; }
};

template <class T> struct RawPtr {
  T* value;
  T* operator->() const { return value; }
  T* get() const { return value; }
  bool operator==(T* other) const { return value == other; }
};

struct WindowHost {
  enum class CloseState { kOpen, kAsking, kClosing };
  enum class TabAdmission { kReady, kBusy, kRefused };
  CloseState close_state_ = CloseState::kOpen;
  base::WeakPtr<Profile> active_profile_;
  std::map<Profile*, RawPtr<Browser>> browsers_;
  std::map<Browser*, int> close_cancelled_;
  Browser* asking_ = nullptr;
  bool widget_ = true;
  bool widget_close_allowed_ = false;
  int close_attempt_ = 0;
  int notifications = 0;
  bool closed_immediately = false;
  static inline std::vector<WindowHost*> all;
  static const auto& All() { return all; }
  static void CloseBrowserlessWindows();
  Profile* active_profile() const { return active_profile_.get(); }
  base::WeakPtr<WindowHost> GetWeakPtr() { return {this}; }
  bool closing() const { return close_state_ == CloseState::kClosing; }
  Browser* ExistingBrowserFor(Profile* profile) const {
    const auto found = browsers_.find(profile);
    return found == browsers_.end() ? nullptr : found->second.get();
  }
  Browser* BrowserFor(Profile* profile) {
    if (auto* existing = ExistingBrowserFor(profile)) {
      return existing;
    }
    browsers_.emplace(profile, RawPtr<Browser>{&browser});
    return &browser;
  }
  void VideoUpscalingInputsChanged() {}
  void NoteHostActivated(Browser*) {}
  void NotifyCanTakeTabs() { ++notifications; }
  void ContinueCloseAttempt(int) {}
  void CloseWidget() { assert(false); }
  void FinishWidgetClose(bool immediate) { closed_immediately = immediate; }
  void SetActiveProfile(Profile* profile);
  void BrowserWindowDestroyed(ACBrowserWindow* window);
  TabAdmission AdmitTabsFor(Profile* profile) const;
  Browser browser;
};

struct BrowserActiveStateManager {
  static BrowserActiveStateManager* From(Browser*) {
    static BrowserActiveStateManager manager;
    return &manager;
  }
  void DidBecomeInactive() {}
};
struct Host {
  static Host* Get() { static Host host; return &host; }
  int close_calls = 0;
  void CloseBrowsersOf(Profile*) { ++close_calls; }
};
struct DesktopPrivateSessions {
  struct Hooks {
    struct Close {
      explicit operator bool() const { return true; }
      void Run(Profile* p) const { Host::Get()->CloseBrowsersOf(p); }
    } close_browsers;
  } hooks_;
};
"""


class BrowserLifetime(unittest.TestCase):
    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_browser_and_private_profile_lifetimes(self):
        host = (CORE / 'ac_window_host.mm').read_text()
        closing = (CORE / 'ac_window_host_close.mm').read_text()
        mac = (CORE / 'ardiacore_engine.mm').read_text()
        desktop = DESKTOP.read_text()
        windows = WINDOWS.read_text()
        patch = after_patch()
        self.assertIn('Host::Get()->CloseBrowsersOf(profile)', windows)
        self.assertIn('return admission == TabAdmission::kBusy ||',
                      (CORE / 'ardiacore_window.mm').read_text())
        self.assertIn('widget_->CloseNow()', section(
            closing, 'void WindowHost::FinishWidgetClose', 'void WindowHost::CloseBrowserlessWindows'))
        self.assertIn('PostNonNestableTask', section(
            mac, '- (void)releaseProfile:', '+ (void)allowDesktopCapture:'))
        windows_end = section(desktop, 'void DesktopPrivateSessions::End(', 'void DesktopPrivateSessions::Resume(')
        self.assertIn('PostNonNestableTask', windows_end)
        source = FIXTURE + '\n' + '\n'.join([
            section(patch, 'namespace {', 'BrowserManagerService::BrowserManagerService'),
            section(host, 'WindowHost::TabAdmission WindowHost::AdmitTabsFor', 'bool WindowHost::LetsTabsGo'),
            section(host, 'void WindowHost::SetActiveProfile', 'bool WindowHost::IsActiveBrowser'),
            section(closing, 'void WindowHost::BrowserWindowDestroyed', 'void ConfirmQuitWithDownloads'),
            section(closing, 'void WindowHost::CloseBrowserlessWindows', 'int WindowHost::DownloadsCancelledByClose'),
            section(mac, 'void ReleaseOffTheRecordProfile', 'void ApplyAutoPictureInPicture'),
            'auto release_windows_impl = ' + section(windows_end, '[](base::WeakPtr<DesktopPrivateSessions>', ',\n          weak_factory_.GetWeakPtr(), weak));') + ';',
            'DesktopPrivateSessions desktop_sessions;',
            'auto release_windows = [](base::WeakPtr<Profile> p) { release_windows_impl(base::WeakPtr<DesktopPrivateSessions>{&desktop_sessions}, p); };',
            'void record_browser(Profile* profile) {\n'
            '  ProfileRef profile_{profile};\n'
            + section(patch, '  if (profile_->IsPrimaryOTRProfileWithRegularParent()', '  BrowserWindowInterface* const browser_ptr')
            + '}',
            r"""
struct ClosingBrowser {
  Profile* profile;
  bool invalidate_profile;
  ~ClosingBrowser() {
    inside_browser_destruction = true;
    if (invalidate_profile) {
      profile->alive = false;
    }
    inside_browser_destruction = false;
  }
};

void destroy_browser(Profile* owner, bool remaining, bool invalidate) {
  auto profile_ = owner;
  std::vector<int> browsers_and_subscriptions_(remaining ? 1 : 0);
  std::optional<ClosingBrowser> target_browser_and_subscriptions;
  target_browser_and_subscriptions.emplace(owner, invalidate);
"""
            + section(patch, '  const bool last_browser', '  // If we\'re exiting')
            + '}',
            r"""
int main() {
  Profile regular{.otr = false};
  Profile private_profile;
  WindowHost webkit_only, other_private, destination;
  webkit_only.SetActiveProfile(&private_profile);
  other_private.SetActiveProfile(&private_profile);
  assert(webkit_only.ExistingBrowserFor(&private_profile));
  assert(other_private.ExistingBrowserFor(&private_profile));
  record_browser(&private_profile);
  destroy_browser(&private_profile, true, false);
  assert(!private_profile.dying);

  ReleaseOffTheRecordProfile(private_profile.GetWeakPtr());
  release_windows(private_profile.GetWeakPtr());
  assert(released_profiles == 0 && Host::Get()->close_calls == 1);
  destroy_browser(&private_profile, false, false);
  assert(private_profile.dying && released_profiles == 1);

  Profile linux_private, linux_reentrant;
  record_browser(&linux_private);
  destroy_browser(&linux_private, false, false);
  assert(linux_private.dying && released_profiles == 2);
  record_browser(&linux_reentrant);
  destroy_browser(&linux_reentrant, false, true);
  assert(!linux_reentrant.alive && released_profiles == 2);

  Profile never_had_browser, windows_no_browser;
  ReleaseOffTheRecordProfile(never_had_browser.GetWeakPtr());
  release_windows(windows_no_browser.GetWeakPtr());
  assert(never_had_browser.dying && windows_no_browser.dying);

  destination.SetActiveProfile(&regular);
  assert(!destination.ExistingBrowserFor(&regular));
  Browser* retiring = destination.BrowserFor(&regular);
  retiring->closing = true;
  assert(destination.AdmitTabsFor(&regular) == WindowHost::TabAdmission::kBusy);
  retiring->pending_delete = true;
  assert(destination.AdmitTabsFor(&regular) == WindowHost::TabAdmission::kBusy);
  ACBrowserWindow old_window{retiring};
  browser_shutdown::quitting = true;
  destination.BrowserWindowDestroyed(&old_window);
  browser_shutdown::quitting = false;
  assert(!destination.closing());
  assert(base::SingleThreadTaskRunner::GetCurrentDefault()->posted == 0);
  assert(destination.notifications == 1);
  assert(destination.AdmitTabsFor(&regular) == WindowHost::TabAdmission::kReady);

  WindowHost::all = {&destination, &webkit_only};
  WindowHost::CloseBrowserlessWindows();
  assert(destination.closed_immediately && !webkit_only.closed_immediately);
}
""",
        ])
        with tempfile.TemporaryDirectory(prefix='ardia-browser-lifetime-') as scratch:
            cpp = Path(scratch) / 'lifetime.cc'
            binary = Path(scratch) / 'lifetime'
            cpp.write_text(source)
            subprocess.run(['clang++', '-std=c++20', str(cpp), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True)


if __name__ == '__main__':
    unittest.main()
