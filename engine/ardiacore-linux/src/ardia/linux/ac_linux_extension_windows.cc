#include "ardia/linux/ac_linux_extension_windows.h"

#include <algorithm>
#include <utility>

#include "ardia/desktop/ac_desktop_extension_windows_policy.h"
#include "ardia/linux/ac_linux_x11_host.h"
#include "base/strings/string_number_conversions.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/extensions/browser_extension_window_controller.h"
#include "chrome/browser/extensions/extension_tab_util.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore::linux_app {

namespace {

namespace app_windows = extensions::ardia_app_windows;

constexpr const char* kWindowStates[] = {"normal", "maximized", "minimized",
                                         "fullscreen"};

std::string HandleText(uint64_t app_window) {
  return base::NumberToString(app_window);
}

std::string KnownState(const std::string* state) {
  if (state && std::find(std::begin(kWindowStates), std::end(kWindowStates),
                         *state) != std::end(kWindowStates)) {
    return *state;
  }
  return kWindowStates[0];
}

base::DictValue Ok() {
  base::DictValue result;
  result.Set("ok", true);
  return result;
}

}

ExtensionWindows::ExtensionWindows(ExtensionWindowsDelegate& delegate)
    : delegate_(delegate) {}

ExtensionWindows::~ExtensionWindows() = default;

void ExtensionWindows::Enable() {
  app_windows::Enable(this);
}

std::optional<base::DictValue> ExtensionWindows::HandleWindowOp(
    const std::string& op,
    const base::DictValue& args,
    uint64_t app_window) {
  if (op == "extensionRequestFailed") {
    const std::string* request = args.FindString("request");
    const std::string* error = args.FindString("error");
    if (!request) {
      base::DictValue failure;
      failure.Set("error", "bad arguments");
      return failure;
    }
    app_windows::RequestFailed(*request, error ? *error : std::string());
    return Ok();
  }
  if (op == "extensionWindowClosing") {
    if (app_window == 0) {
      base::DictValue error;
      error.Set("error", "no window");
      return error;
    }
    app_windows::SetAppWindowClosing(app_window);
    return Ok();
  }
  if (op == "extensionWindow") {
    return Describe(args, app_window);
  }
  return std::nullopt;
}

base::DictValue ExtensionWindows::Describe(const base::DictValue& args,
                                           uint64_t app_window) {
  const base::ListValue* tabs = args.FindList("tabs");
  if (app_window == 0 || !tabs) {
    base::DictValue error;
    error.Set("error", "bad arguments");
    return error;
  }
  Report report;
  for (const base::Value& key : *tabs) {
    if (key.is_string()) {
      report.keys.push_back(key.GetString());
    }
  }
  report.focused = args.FindBool("focused").value_or(false);
  report.state = KnownState(args.FindString("state"));
  if (const std::string* active = args.FindString("active")) {
    report.active = *active;
  }
  report.pinned = static_cast<size_t>(
      std::max(0, args.FindInt("pinned").value_or(0)));
  if (report.focused) {
    for (auto& [other, earlier] : reports_) {
      if (other != app_window) {
        earlier.focused = false;
      }
    }
  }
  reports_[app_window] = std::move(report);
  std::vector<std::string> done;
  if (const base::ListValue* requests = args.FindList("done")) {
    for (const base::Value& request : *requests) {
      if (request.is_string()) {
        done.push_back(request.GetString());
      }
    }
  }
  Push(app_window, std::move(done));
  return Ok();
}

void ExtensionWindows::Hosted(BrowserWindowInterface* browser) {
  app_windows::QuietWindow(
      extensions::BrowserExtensionWindowController::From(browser), false);
}

void ExtensionWindows::TabShown(uint64_t app_window,
                                content::WebContents* contents) {
  if (contents) {
    app_windows::TabShown(app_window,
                          extensions::ExtensionTabUtil::GetTabId(contents));
  }
}

void ExtensionWindows::TabHidden(content::WebContents* contents) {
  if (contents) {
    app_windows::TabHidden(extensions::ExtensionTabUtil::GetTabId(contents));
  }
}

void ExtensionWindows::KeyBound(const std::string& key) {
  for (const auto& [app_window, report] : reports_) {
    if (report.active == key ||
        std::find(report.keys.begin(), report.keys.end(), key) !=
            report.keys.end()) {
      Push(app_window);
    }
  }
  app_windows::MembershipChanged();
}

void ExtensionWindows::WindowDetached(uint64_t app_window) {
  reports_.erase(app_window);
  app_windows::ForgetAppWindow(app_window);
}

void ExtensionWindows::MembershipChanged() {
  app_windows::MembershipChanged();
}

bool ExtensionWindows::Hosts(const BrowserWindowInterface* browser) const {
  return delegate_->HostsBrowser(browser);
}

uint64_t ExtensionWindows::ParentOf(
    const BrowserWindowInterface* browser) const {
  return delegate_->ParentOfBrowser(browser);
}

gfx::Rect ExtensionWindows::BoundsOf(uint64_t app_window) const {
  if (app_window == 0 || app_window > 0xFFFFFFFFu) {
    return gfx::Rect();
  }
  const std::optional<WindowGeometry> geometry =
      X11WindowGeometry(static_cast<uint32_t>(app_window));
  return geometry ? gfx::Rect(geometry->x, geometry->y, geometry->width,
                              geometry->height)
                  : gfx::Rect();
}

void ExtensionWindows::DescribeOffer(base::DictValue& offer,
                                     content::WebContents* contents) {
  std::optional<app_windows::Placement> placement =
      app_windows::TakePlacement(contents);
  if (!placement) {
    return;
  }
  offer.Set("targetWindow", HandleText(placement->app_window));
  const std::string before = placement->before_tab >= 0
                                 ? delegate_->KeyOfTab(placement->before_tab)
                                 : std::string();
  offer.Set("before", before.empty() ? base::Value() : base::Value(before));
}

std::optional<base::ListValue> ExtensionWindows::KeysOf(
    const std::vector<int>& tabs) const {
  base::ListValue keys;
  for (int tab : tabs) {
    std::string key = delegate_->KeyOfTab(tab);
    if (key.empty()) {
      return std::nullopt;
    }
    keys.Append(std::move(key));
  }
  return keys;
}

bool ExtensionWindows::SendMoveTabs(const std::string& request,
                                    const std::vector<int>& tabs,
                                    uint64_t app_window,
                                    int before_tab) {
  std::optional<base::ListValue> keys = KeysOf(tabs);
  std::string before;
  if (before_tab >= 0) {
    before = delegate_->KeyOfTab(before_tab);
  }
  if (!keys || keys->empty() || (before_tab >= 0 && before.empty())) {
    return false;
  }
  base::DictValue payload;
  payload.Set("request", request);
  payload.Set("tabs", std::move(*keys));
  payload.Set("window", HandleText(app_window));
  payload.Set("before", before.empty() ? base::Value() : base::Value(before));
  delegate_->EmitToApp("extensionMoveTabs", std::move(payload));
  return true;
}

bool ExtensionWindows::SendCreateWindow(const std::string& request,
                                        const std::vector<int>& tabs,
                                        const std::vector<std::string>& urls,
                                        bool focused,
                                        const std::string& state,
                                        Profile* profile) {
  std::optional<base::ListValue> keys = KeysOf(tabs);
  const std::optional<std::string> profile_name =
      profile ? delegate_->DesktopNameOf(profile) : std::nullopt;
  if (!keys || !profile_name) {
    return false;
  }
  base::ListValue url_list;
  for (const std::string& url : urls) {
    url_list.Append(url);
  }
  base::DictValue payload;
  payload.Set("request", request);
  payload.Set("tabs", std::move(*keys));
  payload.Set("urls", std::move(url_list));
  payload.Set("focused", focused);
  payload.Set("state", state);
  payload.Set("type", "normal");
  payload.Set("profile", *profile_name);
  payload.Set("incognito", profile->IsOffTheRecord());
  delegate_->EmitToApp("extensionCreateWindow", std::move(payload));
  return true;
}

bool ExtensionWindows::SendUpdateWindow(const std::string& request,
                                        uint64_t app_window,
                                        std::optional<bool> focused,
                                        std::optional<std::string> state) {
  base::DictValue payload;
  payload.Set("request", request);
  payload.Set("window", HandleText(app_window));
  if (focused) {
    payload.Set("focused", *focused);
  }
  if (state) {
    payload.Set("state", *state);
  }
  delegate_->EmitToApp("extensionUpdateWindow", std::move(payload));
  return true;
}

bool ExtensionWindows::SendRemoveWindow(const std::string& request,
                                        uint64_t app_window,
                                        Profile* profile) {
  const std::optional<std::string> profile_name =
      profile ? delegate_->DesktopNameOf(profile) : std::nullopt;
  if (!profile_name) {
    return false;
  }
  base::DictValue payload;
  payload.Set("request", request);
  payload.Set("window", HandleText(app_window));
  payload.Set("profile", *profile_name);
  delegate_->EmitToApp("extensionRemoveWindow", std::move(payload));
  return true;
}

BrowserWindowInterface* ExtensionWindows::OpenEmptyPage(uint64_t app_window,
                                                        Profile* profile) {
  return delegate_->OpenEmptyPage(app_window, profile);
}

void ExtensionWindows::Push(uint64_t app_window,
                            std::vector<std::string> done) {
  auto found = reports_.find(app_window);
  if (found == reports_.end()) {
    return;
  }
  std::vector<int> ids;
  size_t pinned = 0;
  for (size_t index = 0; index < found->second.keys.size(); ++index) {
    if (content::WebContents* contents =
            delegate_->TabWithKey(found->second.keys[index])) {
      ids.push_back(extensions::ExtensionTabUtil::GetTabId(contents));
      pinned += index < found->second.pinned ? 1 : 0;
    }
  }
  int active = ardia::desktop_extension_windows::kNoTab;
  if (!found->second.active.empty()) {
    if (content::WebContents* contents =
            delegate_->TabWithKey(found->second.active)) {
      active = extensions::ExtensionTabUtil::GetTabId(contents);
    }
  }
  app_windows::SetAppWindow(app_window, std::move(ids), found->second.focused,
                            found->second.state, active, pinned,
                            std::move(done));
}

}
