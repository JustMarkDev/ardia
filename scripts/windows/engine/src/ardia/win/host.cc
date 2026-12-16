#include "ardia/win/host.h"

#include <commctrl.h>
#include <dwmapi.h>

#include <algorithm>
#include <cmath>
#include <memory>
#include <optional>
#include <utility>
#include <vector>

#include "ardia/core/ac_host_visibility.h"
#include "ardia/core/ac_launch_switches.h"
#include "ardia/desktop/ac_desktop_clipboard.h"
#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_engine_ops.h"
#include "ardia/desktop/ac_desktop_extension_view_policy.h"
#include "ardia/desktop/ac_desktop_ruleset_hold.h"
#include "ardia/desktop/ac_desktop_tab_calls.h"
#include "ardia/linux/ac_linux_extensions.h"
#include "ardia/win/autoplay.h"
#include "ardia/win/context_menu.h"
#include "ardia/win/extension_view_policy.h"
#include "ardia/win/frame_view.h"
#include "ardia/win/hooks.h"
#include "ardia/win/main.h"
#include "ardia/win/page_links.h"
#include "ardia/win/private_sessions.h"
#include "ardia/win/profile_ops.h"
#include "ardia/win/profiles.h"
#include "ardia/win/region_shape.h"
#include "ardia/win/renderer_efficiency.h"
#include "ardia/win/tab_calls.h"
#include "ardia/win/tab_events.h"
#include "ardia/win/tab_state.h"
#include "base/auto_reset.h"
#include "base/command_line.h"
#include "base/functional/bind.h"
#include "base/functional/function_ref.h"
#include "base/no_destructor.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "base/win/windows_version.h"
#include "chrome/browser/ardia/ac_container_partitions.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/create_browser_window.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/navigator/browser_navigator.h"
#include "chrome/browser/ui/navigator/browser_navigator_params.h"
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "chrome/browser/ui/tabs/tab_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/exclusive_access/exclusive_access_manager.h"
#include "chrome/browser/ui/unload_controller.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/ui/tabs/tab_strip_model_delegate.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/navigation_entry.h"
#include "components/input/native_web_keyboard_event.h"
#include "components/performance_manager/public/decorators/page_live_state_decorator.h"
#include "components/tabs/public/tab_interface.h"
#include "components/version_info/version_info.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "ui/aura/client/focus_client.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/base/base_window.h"
#include "ui/base/page_transition_types.h"
#include "ui/base/window_open_disposition.h"
#include "ui/events/event.h"
#include "ui/events/event_target.h"
#include "ui/events/keycodes/keyboard_codes.h"
#include "ui/events/types/event_type.h"
#include "ui/gfx/geometry/point_f.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/views/widget/desktop_aura/desktop_native_widget_aura.h"
#include "ui/views/widget/widget.h"
#include "third_party/blink/public/common/input/web_input_event.h"
#include "third_party/blink/public/mojom/window_features/window_features.mojom.h"
#include "url/gurl.h"

extern bool (*g_ardia_linux_unhandled_key)(
    content::WebContents*,
    const input::NativeWebKeyboardEvent&);

namespace ardia_win {

namespace {

constexpr int kParkedAt = -32000;
constexpr int kOpenRequestTries = 20;
constexpr base::TimeDelta kOpenRequestWait = base::Milliseconds(25);
constexpr base::TimeDelta kOfferDeadline = base::Seconds(30);
constexpr base::TimeDelta kTestOfferDeadline = base::Seconds(4);
constexpr UINT_PTR kParentSubclass = 0xA2D1A;
constexpr UINT_PTR kPageSubclass = 0xA2D1B;
constexpr UINT_PTR kExtensionViewSubclass = 0xA2D1C;
constexpr int kRoundedWindowCorner = 8;

uint64_t ParentId(HWND parent) {
  return static_cast<uint64_t>(reinterpret_cast<uintptr_t>(parent));
}

HWND ParentOfId(uint64_t window_handle) {
  return reinterpret_cast<HWND>(static_cast<uintptr_t>(window_handle));
}

bool InPartition(content::WebContents* contents, const std::string& container) {
  return contents &&
         ardia::IsInRequestedPartition(
             Profile::FromBrowserContext(contents->GetBrowserContext()),
             container, contents);
}

base::DictValue Ok() {
  base::DictValue result;
  result.Set("ok", true);
  return result;
}

HWND WindowOfNative(gfx::NativeWindow native) {
  if (!native || !native->GetHost()) {
    return nullptr;
  }
  return native->GetHost()->GetAcceleratedWidget();
}

HWND WindowOf(BrowserWindowInterface* browser) {
  ui::BaseWindow* window = browser->GetWindow();
  if (!window) {
    return nullptr;
  }
  return WindowOfNative(window->GetNativeWindow());
}

Reply DictReply(ValueReply reply) {
  return base::BindOnce(
      [](ValueReply done, base::DictValue result) {
        std::move(done).Run(base::Value(std::move(result)));
      },
      std::move(reply));
}

void MakeBare(HWND window) {
  LONG_PTR style = ::GetWindowLongPtrW(window, GWL_STYLE);
  style &= ~static_cast<LONG_PTR>(WS_CHILD | WS_CAPTION | WS_THICKFRAME |
                                  WS_SYSMENU | WS_MINIMIZEBOX |
                                  WS_MAXIMIZEBOX | WS_VISIBLE);
  style |= WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
  ::SetWindowLongPtrW(window, GWL_STYLE, style);
  LONG_PTR extended = ::GetWindowLongPtrW(window, GWL_EXSTYLE);
  extended &= ~static_cast<LONG_PTR>(WS_EX_APPWINDOW | WS_EX_WINDOWEDGE |
                                     WS_EX_DLGMODALFRAME | WS_EX_CLIENTEDGE |
                                     WS_EX_STATICEDGE);
  ::SetWindowLongPtrW(window, GWL_EXSTYLE, extended);
  const DWORD square = DWMWCP_DONOTROUND;
  ::DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &square,
                          sizeof(square));
  const BOOL no_transitions = TRUE;
  ::DwmSetWindowAttribute(window, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &no_transitions, sizeof(no_transitions));
  const DWM_SYSTEMBACKDROP_TYPE no_backdrop = DWMSBT_NONE;
  ::DwmSetWindowAttribute(window, DWMWA_SYSTEMBACKDROP_TYPE, &no_backdrop,
                          sizeof(no_backdrop));
  ::SetWindowPos(window, nullptr, kParkedAt, kParkedAt, 0, 0,
                 SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE |
                     SWP_FRAMECHANGED);
}

void MakeBareExtensionView(HWND window) {
  MakeBare(window);
  LONG_PTR extended = ::GetWindowLongPtrW(window, GWL_EXSTYLE);
  extended |= WS_EX_TOOLWINDOW;
  ::SetWindowLongPtrW(window, GWL_EXSTYLE, extended);
  ::SetWindowPos(window, nullptr, kParkedAt, kParkedAt, 0, 0,
                 SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE |
                     SWP_FRAMECHANGED);
}

static_assert(extension_view_policy::kSetFocus == WM_SETFOCUS);
static_assert(extension_view_policy::kKillFocus == WM_KILLFOCUS);
static_assert(extension_view_policy::kWindowPosChanged == WM_WINDOWPOSCHANGED);

bool HostedAsChild(HWND window) {
  return (::GetWindowLongPtrW(window, GWL_STYLE) & WS_CHILD) != 0;
}

LRESULT CALLBACK ExtensionViewProcedure(HWND window,
                                        UINT message,
                                        WPARAM w_param,
                                        LPARAM l_param,
                                        UINT_PTR id,
                                        DWORD_PTR data) {
  if (message == WM_NCDESTROY) {
    ::RemoveWindowSubclass(window, &ExtensionViewProcedure, id);
    return ::DefSubclassProc(window, message, w_param, l_param);
  }
  const extension_view_policy::Step step =
      extension_view_policy::StepFor(message, HostedAsChild(window));
  const LRESULT result = ::DefSubclassProc(window, message, w_param, l_param);
  if (extension_view_policy::RefreshesScaleOn(message)) {
    Host::Get()->ExtensionViewPlaced(window);
  }
  if (step == extension_view_policy::Step::kActivate ||
      step == extension_view_policy::Step::kDeactivate) {
    Host::Get()->ExtensionViewFocusChanged(
        window, step == extension_view_policy::Step::kActivate);
  }
  return result;
}

class ExtensionViewPressFocus : public ui::EventHandler {
 public:
  void OnMouseEvent(ui::MouseEvent* event) override {
    if (event->type() == ui::EventType::kMousePressed) {
      TakeFocusFor(event);
    }
  }

  void OnTouchEvent(ui::TouchEvent* event) override {
    if (event->type() == ui::EventType::kTouchPressed) {
      TakeFocusFor(event);
    }
  }

 private:
  static void TakeFocusFor(ui::Event* event) {
    aura::Window* target = static_cast<aura::Window*>(event->target());
    if (!target || !target->GetHost()) {
      return;
    }
    HWND window = target->GetHost()->GetAcceleratedWidget();
    if (window && extension_view_policy::TakesFocusOnPress(
                      HostedAsChild(window), ::GetFocus() == window)) {
      ::SetFocus(window);
    }
  }
};

ExtensionViewPressFocus* PressFocus() {
  static base::NoDestructor<ExtensionViewPressFocus> handler;
  return handler.get();
}

int PopupMaxWidthIn(HWND parent,
                    const ardia::desktop::DesktopExtensionView& view) {
  RECT client = {};
  if (!parent || !::GetClientRect(parent, &client)) {
    return extension_view_policy::kPopupMaxWidth;
  }
  return extension_view_policy::PopupMaxWidth(
      client.right - client.left, ::GetDpiForWindow(parent) / 96.0,
      view.ContentScale());
}

void SetOwner(HWND window, HWND owner) {
  ::SetWindowLongPtrW(window, GWLP_HWNDPARENT,
                      reinterpret_cast<LONG_PTR>(owner));
}

bool IsKeptOnTop(HWND window) {
  return (::GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
}

void StackAboveOwner(HWND page,
                     HWND owner,
                     base::FunctionRef<bool(HWND)> is_page_of_owner) {
  constexpr UINT kOrderOnly =
      SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
  const bool kept_on_top = IsKeptOnTop(owner);
  if (IsKeptOnTop(page) != kept_on_top) {
    ::SetWindowPos(page, kept_on_top ? HWND_TOPMOST : HWND_NOTOPMOST, 0, 0, 0,
                   0, kOrderOnly);
  }
  HWND above = ::GetWindow(owner, GW_HWNDPREV);
  for (HWND next = above; next; next = ::GetWindow(next, GW_HWNDPREV)) {
    if (next == page) {
      return;
    }
    if (::IsWindowVisible(next) && !is_page_of_owner(next)) {
      break;
    }
  }
  const bool same_band = above && IsKeptOnTop(above) == kept_on_top;
  ::SetWindowPos(page, same_band ? above : HWND_TOP, 0, 0, 0, 0, kOrderOnly);
}

LRESULT CALLBACK ParentProcedure(HWND window,
                                 UINT message,
                                 WPARAM w_param,
                                 LPARAM l_param,
                                 UINT_PTR id,
                                 DWORD_PTR data) {
  if (message == WM_DESTROY) {
    Host::Get()->ParentDestroying(window);
  }
  if (message == WM_WINDOWPOSCHANGED) {
    Host::Get()->ParentMoved(window);
  }
  if (message == WM_ACTIVATE && LOWORD(w_param) != WA_INACTIVE) {
    Host::Get()->ParentActivated(window);
  }
  if (message == WM_NCDESTROY) {
    ::RemoveWindowSubclass(window, &ParentProcedure, id);
  }
  return ::DefSubclassProc(window, message, w_param, l_param);
}

bool NeitherMovesNorSizes(const WINDOWPOS& change) {
  return (change.flags & SWP_NOMOVE) && (change.flags & SWP_NOSIZE);
}

LRESULT CALLBACK PageProcedure(HWND window,
                               UINT message,
                               WPARAM w_param,
                               LPARAM l_param,
                               UINT_PTR id,
                               DWORD_PTR data) {
  static const UINT devtools_focus =
      ::RegisterWindowMessageW(L"Ardia.DockedDevToolsFocused");
  if (devtools_focus && message == devtools_focus) {
    return Host::Get()->DockedDevToolsFocused(window);
  }
  if (message == WM_SYSCOMMAND &&
      Host::Get()->HandOverWindowCommand(window, w_param, l_param)) {
    return 0;
  }
  if (message == WM_WINDOWPOSCHANGING && l_param) {
    Host::Get()->HoldPagePlace(window,
                               *reinterpret_cast<WINDOWPOS*>(l_param));
  }
  if (message == WM_WINDOWPOSCHANGED && l_param) {
    Host::Get()->PageMoved(window,
                           *reinterpret_cast<const WINDOWPOS*>(l_param));
  }
  if (message == WM_NCDESTROY) {
    Host::Get()->PageDestroyed(window);
    ::RemoveWindowSubclass(window, &PageProcedure, id);
  }
  return ::DefSubclassProc(window, message, w_param, l_param);
}

base::ListValue RectList(const RECT& rect) {
  base::ListValue list;
  list.Append(static_cast<int>(rect.left));
  list.Append(static_cast<int>(rect.top));
  list.Append(static_cast<int>(rect.right));
  list.Append(static_cast<int>(rect.bottom));
  return list;
}

std::string_view HitName(LRESULT hit) {
  switch (hit) {
    case HTCLIENT:
      return "client";
    case HTTRANSPARENT:
      return "transparent";
    case HTTOP:
      return "top";
    case HTTOPLEFT:
      return "topLeft";
    case HTTOPRIGHT:
      return "topRight";
    default:
      return "other";
  }
}

int Integer(const base::DictValue& args, std::string_view key) {
  return static_cast<int>(args.FindDouble(key).value_or(0));
}

int Scaled(double value, double scale) {
  return static_cast<int>(std::lround(value * scale));
}

HRGN RegionOf(const std::vector<region_shape::Row>& rows,
              int left,
              int top,
              int right,
              int bottom) {
  if (rows.empty()) {
    return ::CreateRectRgn(0, 0, 0, 0);
  }
  std::vector<char> data(sizeof(RGNDATAHEADER) + rows.size() * sizeof(RECT));
  RGNDATA* region = reinterpret_cast<RGNDATA*>(data.data());
  region->rdh.dwSize = sizeof(RGNDATAHEADER);
  region->rdh.iType = RDH_RECTANGLES;
  region->rdh.nCount = static_cast<DWORD>(rows.size());
  region->rdh.nRgnSize = static_cast<DWORD>(rows.size() * sizeof(RECT));
  region->rdh.rcBound = {left, top, right, bottom};
  RECT* rects = reinterpret_cast<RECT*>(region->Buffer);
  for (size_t index = 0; index < rows.size(); ++index) {
    const region_shape::Row& row = rows[index];
    rects[index] = {row.left, row.top, row.right, row.bottom};
  }
  HRGN made =
      ::ExtCreateRegion(nullptr, static_cast<DWORD>(data.size()), region);
  return made ? made : ::CreateRectRgn(left, top, right, bottom);
}

HRGN RoundedRegion(int left, int top, int right, int bottom, int radius) {
  return RegionOf(region_shape::RoundedRows(left, top, right, bottom, radius),
                  left, top, right, bottom);
}

bool IsArranged(HWND window) {
  using IsWindowArrangedFunction = BOOL(WINAPI*)(HWND);
  static const IsWindowArrangedFunction arranged =
      reinterpret_cast<IsWindowArrangedFunction>(::GetProcAddress(
          ::GetModuleHandleW(L"user32.dll"), "IsWindowArranged"));
  return arranged && arranged(window);
}

bool FillsItsMonitor(HWND window) {
  RECT bounds;
  MONITORINFO monitor = {};
  monitor.cbSize = sizeof(monitor);
  return ::GetWindowRect(window, &bounds) &&
         ::GetMonitorInfoW(
             ::MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &monitor) &&
         ::EqualRect(&bounds, &monitor.rcMonitor);
}

int WindowCornerRadius(HWND parent) {
  if (base::win::GetVersion() < base::win::Version::WIN11 ||
      ::IsZoomed(parent) || ::IsIconic(parent) || IsArranged(parent) ||
      FillsItsMonitor(parent)) {
    return 0;
  }
  DWM_WINDOW_CORNER_PREFERENCE preference = DWMWCP_DEFAULT;
  if (SUCCEEDED(::DwmGetWindowAttribute(parent, DWMWA_WINDOW_CORNER_PREFERENCE,
                                        &preference, sizeof(preference))) &&
      preference == DWMWCP_DONOTROUND) {
    return 0;
  }
  return ::MulDiv(kRoundedWindowCorner, ::GetDpiForWindow(parent),
                  USER_DEFAULT_SCREEN_DPI);
}

region_shape::Corners PageCorners(HWND parent,
                                  int x,
                                  int y,
                                  int width,
                                  int height,
                                  int top_radius,
                                  int bottom_radius) {
  RECT client = {};
  ::GetClientRect(parent, &client);
  return region_shape::AtLeast(
      region_shape::WindowCorners(x, y, width, height, client.right,
                                  client.bottom, WindowCornerRadius(parent)),
      top_radius, bottom_radius);
}

void Shape(HWND window,
           int x,
           int y,
           int width,
           int height,
           const region_shape::Corners& corners,
           const base::ListValue* holes,
           double scale) {
  if (corners.IsSquare() && (!holes || holes->empty())) {
    ::SetWindowRgn(window, nullptr, TRUE);
    return;
  }
  HRGN region =
      RegionOf(region_shape::CorneredRows(0, 0, width, height, corners), 0, 0,
               width, height);
  if (holes) {
    for (const base::Value& entry : *holes) {
      const base::ListValue* hole = entry.GetIfList();
      if (!hole || hole->size() < 4) {
        continue;
      }
      double left = (*hole)[0].GetIfDouble().value_or(0);
      double top = (*hole)[1].GetIfDouble().value_or(0);
      double wide = (*hole)[2].GetIfDouble().value_or(0);
      double high = (*hole)[3].GetIfDouble().value_or(0);
      const int round =
          hole->size() > 4
              ? Scaled((*hole)[4].GetIfDouble().value_or(0), scale)
              : 0;
      const int cut_left = Scaled(left, scale) - x;
      const int cut_top = Scaled(top, scale) - y;
      const int cut_right = Scaled(left + wide, scale) - x;
      const int cut_bottom = Scaled(top + high, scale) - y;
      HRGN cut =
          RoundedRegion(cut_left, cut_top, cut_right, cut_bottom, round);
      ::CombineRgn(region, region, cut, RGN_DIFF);
      ::DeleteObject(cut);
    }
  }
  ::SetWindowRgn(window, region, TRUE);
}

std::string Text(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

}

Host::Host() = default;

Host::~Host() = default;

Host* Host::Get() {
  static base::NoDestructor<Host> host;
  return host.get();
}

namespace {

bool SimulatesBackground(const base::DictValue& args) {
  return args.FindBool("background").value_or(false) &&
         base::CommandLine::ForCurrentProcess()->HasSwitch("self-check");
}

bool KeyboardIn(HWND parent) {
  HWND focus = ::GetFocus();
  if (!focus) {
    return true;
  }
  HWND root = ::GetAncestor(focus, GA_ROOT);
  return root == parent || ::GetWindow(root, GW_OWNER) == parent;
}

bool KeyboardMayMove() {
  if (ardiacore::BackgroundInstance()) {
    return false;
  }
  HWND front = ::GetForegroundWindow();
  DWORD process = 0;
  return front && ::GetWindowThreadProcessId(front, &process) &&
         process == ::GetCurrentProcessId();
}

HWND PromptWindow() {
  HWND front = ::GetForegroundWindow();
  DWORD process = 0;
  if (front && ::GetWindowThreadProcessId(front, &process) &&
      process == ::GetCurrentProcessId()) {
    HWND root = ::GetAncestor(front, GA_ROOTOWNER);
    return root ? root : front;
  }
  return Host::Get()->VisibleParent();
}

bool HostOpensAsOffer(BrowserWindowInterface* browser,
                      WindowOpenDisposition disposition,
                      const blink::mojom::WindowFeatures& features) {
  return Host::Get()->OpenAsOffer(browser, disposition, features);
}

void HostNotesOfferInserted() {
  Host::Get()->OfferInserted();
}

}

void Host::Start() {
  if (started_) {
    return;
  }
  started_ = true;
  PrivateSessions::Get();
  ardia::desktop::InstallDesktopExtensionInstallPrompt(
      base::BindRepeating([](base::DictValue event) {
        Emit("bridge", std::move(event));
      }),
      ProfileDisplayNames());
  g_ardia_win_prompt_window = &PromptWindow;
  g_ardia_win_open_as_offer = &HostOpensAsOffer;
  g_ardia_win_offer_inserted = &HostNotesOfferInserted;
  g_ardia_linux_unhandled_key = [](
      content::WebContents* contents,
      const input::NativeWebKeyboardEvent& event) {
    using Input = blink::WebInputEvent;
    const int modifiers = event.GetModifiers();
    const int key = event.windows_key_code;
    if (!contents || event.GetType() != Input::Type::kRawKeyDown ||
        (modifiers & Input::kAltGrKey) || key == ui::VKEY_PROCESSKEY ||
        (!(modifiers & (Input::kControlKey | Input::kAltKey | Input::kMetaKey)) &&
         (key < ui::VKEY_F1 || key > ui::VKEY_F24))) {
      return false;
    }
    Host* host = Host::Get();
    Browser* browser = host->BrowserOf(contents);
    auto found = host->hosted_.find(browser);
    if (found == host->hosted_.end()) {
      return false;
    }
    const Hosted& hosted = found->second;
    TabState* state = TabState::FromWebContents(contents);
    if (!state || hosted.shown.empty() || hosted.shown != state->key() ||
        !hosted.parent || !::IsWindowEnabled(hosted.parent) ||
        ::GetAncestor(::GetFocus(), GA_ROOT) != WindowOf(browser)) {
      return false;
    }
    base::DictValue question;
    question.Set("question", "handleKey");
    question.Set("window", base::NumberToString(ParentId(hosted.parent)));
    question.Set("tab", hosted.shown);
    question.Set("event", ardia::desktop::KeyEventDict(event, "down"));
    return AskQuestion(question) == "true";
  };
  InstallHostedPageMenus();
  InstallAutoplayPolicy();
  ardia::desktop::InstallDesktopNavigationHold();
  StartRendererEfficiency();
  browsers_observation_.Observe(GlobalBrowserCollection::GetInstance());
}

void Host::Stop() {
  g_ardia_linux_unhandled_key = nullptr;
  ardia::desktop::UninstallDesktopExtensionInstallPrompt();
  while (!parents_.empty()) {
    UnwatchParent(*parents_.begin());
  }
  extension_views_.clear();
  extension_view_browsers_.clear();
  attached_windows_.clear();
  attach_generation_.clear();
  automation_parents_.clear();
}

void Host::AttachWindow(HWND window) {
  if (!window || !::IsWindow(window)) {
    return;
  }
  if (attached_windows_.insert(window).second) {
    attach_generation_[window] = ++next_attach_generation_;
  }
  WatchParent(window);
}

void Host::DetachWindow(HWND window) {
  if (!window) {
    return;
  }
  UnwatchParent(window);
  attached_windows_.erase(window);
  attach_generation_.erase(window);
  extension_view_browsers_.erase(window);
  automation_parents_.erase(window);
  CloseExtensionViewsOf(window);
  for (auto& entry : hosted_) {
    Hosted& hosted = entry.second;
    if (hosted.parent != window) {
      continue;
    }
    Hide(entry.first, hosted);
    if (HWND page = WindowOf(entry.first)) {
      SetOwner(page, nullptr);
    }
    hosted.parent = nullptr;
  }
  keyboard_wanted_.erase(window);
  for (const base::WeakPtr<content::WebContents>& contents :
       core_.OffersForParent(ParentId(window))) {
    if (contents) {
      core_.CloseOffered(contents.get());
    }
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE,
      base::BindOnce(&Host::CloseSparePages, weak_factory_.GetWeakPtr()));
}

void Host::Call(const std::string& verb,
                base::DictValue args,
                HWND window,
                ValueReply reply) {
  if (ardiacore::TestInstance()) {
    NoteForTest("host call " + verb + " " + Text(args, "key"));
    reply = base::BindOnce(
        [](std::string verb, ValueReply reply, base::Value answer) {
          NoteForTest("host answered " + verb);
          std::move(reply).Run(std::move(answer));
        },
        verb, std::move(reply));
  }
  if (verb == "tab.create") {
    CreateTab(std::move(args), window, DictReply(std::move(reply)));
    return;
  }
  if (verb == "profile.op") {
    RunProfileOp(std::move(args), DictReply(std::move(reply)));
    return;
  }
  if (verb == "tab.op") {
    DispatchTabOp(args, std::move(reply));
    return;
  }
  if (verb == "window.op") {
    DispatchWindowOp(args, window, std::move(reply));
    return;
  }
  if (verb == "engine.op") {
    DispatchEngineOp(args, std::move(reply));
    return;
  }
  if (verb == "tab.call") {
    content::WebContents* contents = Find(Text(args, "key"));
    if (!contents) {
      std::move(reply).Run(base::Value(Error("no such tab")));
      return;
    }
    if (std::optional<base::DictValue> done = CallTab(contents, args)) {
      std::move(reply).Run(base::Value(std::move(*done)));
      return;
    }
    Reply dict_reply = DictReply(std::move(reply));
    if (!CallTabMethod(
            contents, Text(args, "method"), args, dict_reply,
            base::BindRepeating(&Host::NoteExtensionViewForTab,
                                base::Unretained(this)))) {
      std::move(dict_reply).Run(Error("unknown method"));
    }
    return;
  }
  base::DictValue result;
  if (verb == "tab.show") {
    result = ShowTab(args, window);
  } else if (verb == "tab.close") {
    result = CloseTab(args);
  } else if (verb == "tab.discard") {
    result = DiscardOffered(args);
  } else if (verb == "tab.offerHeard") {
    core_.MarkOfferHeard(FindOffered(Text(args, "adopt")));
    result = Ok();
  } else if (verb == "tab.hitTest") {
    result = HitTest(args);
  } else if (verb == "keyboard.page") {
    result = Ok();
    result.Set("key", KeyboardPage());
  } else if (verb == "tabs.list") {
    result = ListTabs();
  } else if (verb == "host.info") {
    result = Info();
  } else if (verb == "renderer.efficiencyCounts") {
    result = Ok();
    result.Set("counts", TakeRendererEfficiencyCounts());
  } else if (verb == "renderer.efficiency") {
    content::WebContents* contents = Find(Text(args, "key"));
    if (!contents) {
      result = Error("no such tab");
    } else {
      result = Ok();
      result.Set("renderer", RendererEfficiencyOf(contents));
    }
  } else if (verb == "keyboard.forget") {
    keyboard_wanted_.erase(window);
    result = Ok();
  } else if (verb == "autoplay.everywhere") {
    result = SetBlockAutoplayEverywhere(args);
  } else if (verb == "peek.config") {
    PageLinks::Configure(args);
    result = PageLinks::Config();
  } else if (verb == "tab.links") {
    content::WebContents* contents = Find(Text(args, "key"));
    PageLinks* links = contents ? PageLinks::FromWebContents(contents) : nullptr;
    result = Ok();
    result.Set("scriptFrames", links ? links->ScriptFrames() : 0);
    if (ardiacore::TestInstance()) {
      result.Set("reports", links ? links->ReportsForTest() : base::ListValue());
    }
  } else if (verb == "profile.release") {
    PrivateSessions::Get()->Release(Text(args, "profile"), true,
                                    ProfileDirectoryMapping());
    result = Ok();
  } else if (verb == "app.quit") {
    std::move(reply).Run(base::Value(Ok()));
    QuitApp();
    return;
  } else {
    result = Error("unknown verb");
  }
  std::move(reply).Run(base::Value(std::move(result)));
}

bool Host::Keeps(const BrowserWindowInterface* browser) const {
  for (const auto& entry : hosted_) {
    if (entry.first == browser) {
      return true;
    }
  }
  return false;
}

bool Host::IsAutomationBrowser(const BrowserWindowInterface* browser) const {
  if (!browser) {
    return false;
  }
  for (const auto& entry : hosted_) {
    if (entry.first == browser) {
      return entry.second.parent &&
             automation_parents_.contains(entry.second.parent);
    }
  }
  return false;
}

bool Host::InAutomationWindow(content::WebContents* contents) const {
  if (!contents) {
    return false;
  }
  if (Browser* browser = BrowserOf(contents)) {
    return IsAutomationBrowser(browser);
  }
  for (const auto& entry : extension_views_) {
    if (entry.second.view && entry.second.view->contents() == contents) {
      return entry.second.parent &&
             automation_parents_.contains(entry.second.parent);
    }
  }
  return false;
}

void Host::CloseBrowser(Browser* browser) {
  if (auto hosted = hosted_.find(browser); hosted != hosted_.end()) {
    Hide(browser, hosted->second);
    hosted_.erase(hosted);
  }
  core_.ForceCloseBrowser(browser);
}

void Host::CloseBrowsersOf(Profile* profile) {
  core_.CloseBrowsersOfProfile(
      profile,
      base::BindRepeating(&Host::CloseBrowser, base::Unretained(this)));
}

void Host::ForgetProfile(Profile* profile) {
  profile_names_.erase(profile);
}

void Host::TabDestroyed(TabState* state) {
  core_.TabDestroyed(state);
}

void Host::ParentDestroying(HWND parent) {
  DetachWindow(parent);
}

void Host::CloseSparePages() {
  std::vector<base::WeakPtr<BrowserWindowInterface>> spare;
  for (const auto& entry : hosted_) {
    const HWND parent = entry.second.parent;
    if ((!parent || !::IsWindow(parent)) &&
        entry.first->GetTabStripModel()->empty()) {
      spare.push_back(entry.first->GetWeakPtr());
    }
  }
  for (const base::WeakPtr<BrowserWindowInterface>& weak : spare) {
    if (!weak) {
      continue;
    }
    Browser* browser = static_cast<Browser*>(weak.get());
    hosted_.erase(browser);
    browser->GetWindow()->Close();
  }
}

void Host::CreateTab(base::DictValue args, HWND parent, Reply reply) {
  std::string key = Text(args, "key");
  if (key.empty() || !::IsWindow(parent)) {
    std::move(reply).Run(Error("a tab needs a key and a window"));
    return;
  }
  std::string adopt = Text(args, "adopt");
  std::string container = Text(args, "container");
  const bool names_partition = args.Find("container") != nullptr;
  content::WebContents* existing = Find(key);
  if (existing && names_partition && !InPartition(existing, container)) {
    std::move(reply).Run(Error("the tab belongs to another container"));
    return;
  }
  if (!existing && !adopt.empty()) {
    existing = FindOffered(adopt);
    if (!existing) {
      std::move(reply).Run(Error("the offered tab is gone"));
      return;
    }
    if (names_partition && !InPartition(existing, container)) {
      std::move(reply).Run(Error("the offered tab belongs to another container"));
      return;
    }
    const int tab_id = TabState::TabIdOf(existing);
    const std::string offered_profile = core_.OfferProfileName(tab_id);
    core_.SetTab(key, existing);
    core_.EraseOffer(tab_id);
    TabState* state = BindTab(existing, key);
    if (!offered_profile.empty()) {
      state->set_profile_name(offered_profile);
    }
    state->NoteNavigation();
    TabEvents::Attach(existing);
  }
  if (existing) {
    if (!PlaceTab(existing, parent)) {
      std::move(reply).Run(Error("the tab could not move to this window"));
      return;
    }
    if (TabState* state = TabState::FromWebContents(existing);
        state && !state->profile_name().empty()) {
      if (Browser* browser = BrowserOf(existing)) {
        if (auto found = hosted_.find(browser);
            found != hosted_.end() && found->second.profile_name.empty()) {
          found->second.profile_name = state->profile_name();
        }
      }
    }
    base::DictValue result;
    result.Set("tab", TabState::TabIdOf(existing));
    std::move(reply).Run(std::move(result));
    return;
  }
  std::string profile_name = Text(args, "profile");
  std::optional<uint64_t> attach_generation;
  if (auto found = attach_generation_.find(parent);
      found != attach_generation_.end()) {
    attach_generation = found->second;
  }
  WithProfile(profile_name,
              base::BindOnce(&Host::CreateTabInProfile,
                             weak_factory_.GetWeakPtr(), std::move(key),
                             Text(args, "url"), profile_name,
                             std::move(container), names_partition, parent,
                             attach_generation, std::move(reply)));
}

void Host::CreateTabInProfile(std::string key,
                              std::string url,
                              std::string profile_name,
                              std::string container,
                              bool names_partition,
                              HWND parent,
                              std::optional<uint64_t> attach_generation,
                              Reply reply,
                              Profile* profile) {
  if (!profile) {
    std::move(reply).Run(Error("the profile did not load"));
    return;
  }
  if (!::IsWindow(parent)) {
    std::move(reply).Run(Error("the window closed"));
    return;
  }
  if (attach_generation) {
    auto found = attach_generation_.find(parent);
    if (found == attach_generation_.end() ||
        found->second != *attach_generation) {
      std::move(reply).Run(Error("the window closed"));
      return;
    }
  }
  profile_names_[profile] = profile_name;
  if (content::WebContents* existing = Find(key)) {
    if (names_partition && !InPartition(existing, container)) {
      std::move(reply).Run(Error("the tab belongs to another container"));
      return;
    }
    PlaceTab(existing, parent);
    base::DictValue result;
    result.Set("tab", TabState::TabIdOf(existing));
    std::move(reply).Run(std::move(result));
    return;
  }
  Browser* browser = BrowserFor(parent, profile);
  if (!browser) {
    std::move(reply).Run(Error("no browser for this profile"));
    return;
  }
  if (hosted_[browser].profile_name.empty()) {
    hosted_[browser].profile_name = profile_name;
  }
  std::string error;
  content::WebContents* contents = core_.OpenNewTab(
      browser, key, url, container, base::BindOnce(&BindTab), &error);
  if (!contents) {
    std::move(reply).Run(Error(error.empty() ? "the tab did not open" : error));
    return;
  }
  if (TabState* state = TabState::FromWebContents(contents)) {
    state->set_profile_name(profile_name);
  }
  TabEvents::Attach(contents);
  base::DictValue result;
  result.Set("tab", TabState::TabIdOf(contents));
  std::move(reply).Run(std::move(result));
}

base::DictValue Host::ShowTab(const base::DictValue& args, HWND parent) {
  std::string key = Text(args, "key");
  content::WebContents* contents = Find(key);
  if (!contents) {
    return Error("no such tab");
  }
  Browser* browser = BrowserOf(contents);
  auto found = hosted_.find(browser);
  if (found == hosted_.end()) {
    return Error("the tab is not in a hosted window");
  }
  if (!args.FindBool("visible").value_or(true)) {
    if (found->second.shown == key) {
      Hide(browser, found->second);
    }
    return Ok();
  }
  if (!::IsWindow(parent)) {
    return Error("no window");
  }
  if (!Fits(found->second, parent, key)) {
    Browser* page = FreePageFor(
        parent, Profile::FromBrowserContext(contents->GetBrowserContext()),
        browser);
    if (!page || !MoveTab(contents, browser, page)) {
      return Error("no page window for the tab");
    }
    browser = page;
    found = hosted_.find(browser);
    if (found == hosted_.end()) {
      return Error("the page window went away");
    }
  }
  Hosted& hosted = found->second;
  HWND window = WindowOf(browser);
  if (!window) {
    return Error("the browser has no window");
  }
  TabStripModel* model = browser->GetTabStripModel();
  int index = model->GetIndexOfWebContents(contents);
  if (index != TabStripModel::kNoTab && index != model->active_index()) {
    model->ActivateTabAt(index);
  }
  hosted.parent = parent;
  WatchParent(parent);
  SetOwner(window, parent);
  double scale = Text(args, "unit") == "px"
                     ? 1.0
                     : ::GetDpiForWindow(parent) / 96.0;
  int x = Scaled(args.FindDouble("x").value_or(0), scale);
  int y = Scaled(args.FindDouble("y").value_or(0), scale);
  int width = Scaled(args.FindDouble("x").value_or(0) +
                         args.FindDouble("width").value_or(0),
                     scale) -
              x;
  int height = Scaled(args.FindDouble("y").value_or(0) +
                          args.FindDouble("height").value_or(0),
                      scale) -
               y;
  hosted.place = gfx::Rect(x, y, width, height);
  Place(window, hosted);
  const double radius = args.FindDouble("radius").value_or(0);
  const double top_radius = args.FindDouble("topRadius").value_or(radius);
  Shape(window, x, y, width, height,
        PageCorners(parent, x, y, width, height,
                    Scaled(top_radius, scale), Scaled(radius, scale)),
        args.FindList("holes"), scale);
  if (!::IsWindowVisible(window)) {
    browser->GetWindow()->ShowInactive();
    Place(window, hosted);
  }
  hosted.shown = key;
  performance_manager::PageLiveStateDecorator::SetIsActiveTab(contents, true);
  ardiacore::NoteTabInShownSlot(contents);
  ardiacore::NoteTabShownByHost(contents, true);
  return Ok();
}

base::DictValue Host::CloseTab(const base::DictValue& args) {
  const std::string key = Text(args, "key");
  if (extension_views_.erase(key) > 0) {
    return Ok();
  }
  return core_.CloseTab(
      key, true,
      base::BindOnce(
          [](Host* host, const std::string& tab_key, Browser* browser) {
            if (auto found = host->hosted_.find(browser);
                found != host->hosted_.end() &&
                found->second.shown == tab_key) {
              host->Hide(browser, found->second);
            }
          },
          base::Unretained(this), key));
}

void Host::DeleteClosedTab(content::WebContents* contents) {
  core_.DeleteClosedTab(contents);
}

base::DictValue Host::HitTest(const base::DictValue& args) {
  content::WebContents* contents = Find(Text(args, "key"));
  Browser* browser = contents ? BrowserOf(contents) : nullptr;
  HWND window = browser ? WindowOf(browser) : nullptr;
  RECT bounds;
  if (!window || !::GetWindowRect(window, &bounds)) {
    return Error("the tab has no page window");
  }
  const LRESULT hit = ::SendMessageW(
      window, WM_NCHITTEST, 0,
      MAKELPARAM(bounds.left + Integer(args, "x"),
                 bounds.top + Integer(args, "y")));
  base::DictValue result = Ok();
  result.Set("hit", HitName(hit));
  result.Set("appHit",
             HitName(AppWindowHitAt(
                 window, {bounds.left + Integer(args, "x"),
                          bounds.top + Integer(args, "y")})));
  return result;
}

base::DictValue Host::MoveWindowForTest(content::WebContents* contents,
                                        const base::DictValue& args) {
  if (!ardiacore::TestInstance()) {
    return Error("moveWindowForTest is for test instances");
  }
  Browser* browser = BrowserOf(contents);
  HWND window = browser ? WindowOf(browser) : nullptr;
  RECT before;
  if (!window || !::GetWindowRect(window, &before)) {
    return Error("the tab has no page window");
  }
  const int dx = args.FindInt("dx").value_or(0);
  const int dy = args.FindInt("dy").value_or(0);
  const int dw = args.FindInt("dw").value_or(0);
  const int dh = args.FindInt("dh").value_or(0);
  if (dx || dy || dw || dh) {
    const UINT notice =
        args.FindBool("noNotice").value_or(false) ? SWP_NOSENDCHANGING : 0;
    ::SetWindowPos(window, nullptr, before.left + dx, before.top + dy,
                   before.right - before.left + dw,
                   before.bottom - before.top + dh,
                   SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | notice);
  }
  RECT after = before;
  ::GetWindowRect(window, &after);
  DWORD_PTR subclass_data = 0;
  base::DictValue result = Ok();
  result.Set("subclassed", ::GetWindowSubclass(window, &PageProcedure,
                                               kPageSubclass,
                                               &subclass_data) != FALSE);
  result.Set("holds", ShownParentOf(window) != nullptr);
  result.Set("before", RectList(before));
  result.Set("after", RectList(after));
  return result;
}

base::DictValue Host::DiscardOffered(const base::DictValue& args) {
  return core_.DiscardOffered(FindOffered(Text(args, "adopt")));
}

std::optional<base::DictValue> Host::CallTab(content::WebContents* contents,
                                             const base::DictValue& args) {
  std::string method = Text(args, "method");
  if (method == "moveWindowForTest") {
    return MoveWindowForTest(contents, args);
  }
  if (method == "focus") {
    Browser* browser = BrowserOf(contents);
    HWND window = browser ? WindowOf(browser) : nullptr;
    if (browser && window && ::IsWindowVisible(window)) {
      GiveKeyboard(browser, contents, args.FindBool("follow").value_or(false),
                   SimulatesBackground(args));
    }
    return Ok();
  }
  return std::nullopt;
}

base::DictValue Host::Info() {
  ardia::desktop::DesktopHostInfoParams params;
  params.private_sessions = PrivateSessions::Get()->LiveSessions();
  params.page_windows = static_cast<int>(hosted_.size());
  params.test_instance = ardiacore::TestInstance();
  params.keyboard_page = KeyboardPage();
  params.keyboard_may_move = KeyboardMayMove();
  for (const auto& entry : keyboard_wanted_) {
    params.keyboard_wanted.push_back(entry.second);
  }
  base::DictValue result = core_.BuildHostInfo(params);
  result.Set("chromiumVersion", std::string(version_info::GetVersionNumber()));
  result.Set("keepAlive", KeepAliveActive());
  result.Set("crashesStayInProfile", true);
  return result;
}

void Host::DispatchTabOp(const base::DictValue& args, ValueReply reply) {
  const std::string key = Text(args, "key");
  if (auto view = extension_views_.find(key); view != extension_views_.end()) {
    DispatchExtensionViewOp(view->second, args, std::move(reply));
    return;
  }
  content::WebContents* contents = Find(key);
  if (!contents) {
    std::move(reply).Run(base::Value(Error("no such tab")));
    return;
  }
  if (!CallTabOp(contents, Text(args, "op"), args, reply,
                 base::BindRepeating(&Host::NoteExtensionViewForTab,
                                     base::Unretained(this)))) {
    std::move(reply).Run(base::Value(Error("unsupported")));
  }
}

void Host::DispatchExtensionViewOp(HostedExtensionView& hosted,
                                   const base::DictValue& args,
                                   ValueReply reply) {
  const std::string op = Text(args, "op");
  if (op == "nativeView") {
    HWND hwnd = ardia::desktop::WantsDesktopPageView(args)
                    ? WindowOfNative(hosted.view->native_window())
                    : nullptr;
    std::move(reply).Run(ardia::desktop::DesktopNativeViewReply(
        hwnd && ::IsWindow(hwnd) ? ParentId(hwnd) : 0));
    return;
  }
  if (op == "hasLiveFrame") {
    std::move(reply).Run(base::Value(
        ardia::desktop::HasLiveDesktopFrame(hosted.view->contents(), args)));
    return;
  }
  std::move(reply).Run(base::Value(Error("unsupported")));
}

void Host::DispatchWindowOp(const base::DictValue& args,
                            HWND window,
                            ValueReply reply) {
  const std::string op = Text(args, "op");
  if (op == "close") {
    DetachWindow(window);
    std::move(reply).Run(base::Value(Ok()));
    return;
  }
  if (op == "setInternal") {
    if (!window || !::IsWindow(window)) {
      std::move(reply).Run(base::Value(Error("no window")));
      return;
    }
    std::move(reply).Run(base::Value(Ok()));
    return;
  }
  if (op == "setAutomation") {
    if (!window || !::IsWindow(window)) {
      std::move(reply).Run(base::Value(Error("no window")));
      return;
    }
    if (args.FindBool("on").value_or(false)) {
      automation_parents_.insert(window);
    } else {
      automation_parents_.erase(window);
    }
    std::move(reply).Run(base::Value(Ok()));
    return;
  }
  if (op == "openExtensionView") {
    OpenExtensionView(args, window, std::move(reply));
    return;
  }
  if (std::optional<base::Value> result =
          ardia::desktop::DispatchDesktopWindowOp(op, args, ParentId(window),
                                                  WindowOpHooks())) {
    std::move(reply).Run(std::move(*result));
    return;
  }
  std::move(reply).Run(base::Value(Error("unsupported")));
}

Browser* Host::ExistingBrowserIn(HWND parent, Profile* profile) const {
  if (Browser* shown = ardia::desktop::ShownBrowserIn(
          hosted_, extension_view_browsers_, parent, profile)) {
    return shown;
  }
  for (const auto& [browser, hosted] : hosted_) {
    if (hosted.parent == parent && browser->GetProfile() == profile) {
      return browser;
    }
  }
  return nullptr;
}

ardia::desktop::DesktopWindowOpHooks Host::WindowOpHooks() {
  ardia::desktop::DesktopWindowOpHooks hooks;
  hooks.core = &core_;
  hooks.is_window_open = base::BindRepeating([](uint64_t window_handle) {
    const HWND parent = ParentOfId(window_handle);
    return parent && ::IsWindow(parent) != FALSE;
  });
  hooks.existing_browser = base::BindRepeating(
      [](const Host* host, uint64_t window_handle, Profile* profile) {
        return host->ExistingBrowserIn(ParentOfId(window_handle), profile);
      },
      base::Unretained(this));
  hooks.create_browser = base::BindRepeating(
      [](Host* host, uint64_t window_handle, Profile* profile) -> Browser* {
        const HWND parent = ParentOfId(window_handle);
        if (!parent || !::IsWindow(parent)) {
          return nullptr;
        }
        return host->NewPage(parent, profile);
      },
      base::Unretained(this));
  hooks.close_browser =
      base::BindRepeating(&Host::CloseBrowser, base::Unretained(this));
  hooks.attach_tab = base::BindRepeating(
      [](content::WebContents* tab, std::string key) -> TabState* {
        TabState* state = BindTab(tab, std::move(key));
        TabEvents::Attach(tab);
        return state;
      });
  hooks.tab_attached = base::BindRepeating(
      [](Host* host, Browser* browser, const std::string& profile_name,
         const std::string&) {
        if (auto found = host->hosted_.find(browser);
            found != host->hosted_.end() &&
            found->second.profile_name.empty()) {
          found->second.profile_name = profile_name;
        }
      },
      base::Unretained(this));
  hooks.note_profile_name = base::BindRepeating(
      [](Host* host, Profile* profile, const std::string& profile_name) {
        host->profile_names_[profile] = profile_name;
      },
      base::Unretained(this));
  hooks.tab_key_in_use = base::BindRepeating(
      [](const Host* host, const std::string& key) {
        return host->extension_views_.contains(key);
      },
      base::Unretained(this));
  hooks.is_shutting_down = base::BindRepeating(
      [] { return browser_shutdown::HasShutdownStarted(); });
  hooks.profile_directory = ProfileDirectoryMapping();
  return hooks;
}

void Host::OpenExtensionView(const base::DictValue& args,
                             HWND parent,
                             ValueReply reply) {
  const std::string key = Text(args, "key");
  const std::string kind = Text(args, "kind");
  const GURL url(Text(args, "url"));
  if (key.empty() || Find(key) || extension_views_.contains(key) ||
      (kind != "popup" && kind != "sidePanel") || !url.is_valid() ||
      !ardia::linux_extensions::ExtensionUrlHost(url.spec())) {
    std::move(reply).Run(base::Value(Error(
        "openExtensionView needs a new key, a kind and an extension URL")));
    return;
  }
  if (!parent || !::IsWindow(parent)) {
    std::move(reply).Run(base::Value(Error("the window closed")));
    return;
  }
  Profile* profile = FindLoadedProfile(Text(args, "profile"));
  if (!profile) {
    std::move(reply).Run(
        base::Value(base::DictValue().Set("tab", base::Value())));
    return;
  }
  FinishOpenExtensionView(
      key, Text(args, "source"), url,
      kind == "popup" ? ardia::desktop::DesktopExtensionViewKind::kPopup
                      : ardia::desktop::DesktopExtensionViewKind::kSidePanel,
      parent, std::move(reply), profile);
}

void Host::FinishOpenExtensionView(
    std::string key,
    std::string source,
    GURL url,
    ardia::desktop::DesktopExtensionViewKind kind,
    HWND parent,
    ValueReply reply,
    Profile* profile) {
  if (browser_shutdown::HasShutdownStarted()) {
    std::move(reply).Run(base::Value(Error("Ardia is quitting")));
    return;
  }
  if (!profile || !::IsWindow(parent)) {
    std::move(reply).Run(
        base::Value(Error("the window or its profile is gone")));
    return;
  }
  if (Find(key) || extension_views_.contains(key)) {
    std::move(reply).Run(base::Value(Error("tab key already in use")));
    return;
  }
  Browser* browser = ardia::desktop::ExtensionViewBrowser(
      hosted_, extension_view_browsers_, parent, profile, source,
      BrowserOf(Find(source)),
      kind == ardia::desktop::DesktopExtensionViewKind::kPopup);
  if (!browser) {
    std::move(reply).Run(base::Value(base::DictValue().Set("tab", base::Value())));
    return;
  }
  std::unique_ptr<ardia::desktop::DesktopExtensionView> view =
      ardia::desktop::DesktopExtensionView::Open(
          browser, url, kind,
          base::BindRepeating(&Host::ExtensionViewResized,
                              weak_factory_.GetWeakPtr(), key),
          base::BindOnce(&Host::ExtensionViewClosed, weak_factory_.GetWeakPtr(),
                         key));
  if (!view) {
    std::move(reply).Run(base::Value(base::DictValue().Set("tab", base::Value())));
    return;
  }
  if (HWND hwnd = WindowOfNative(view->native_window())) {
    MakeBareExtensionView(hwnd);
    ::SetWindowSubclass(hwnd, &ExtensionViewProcedure, kExtensionViewSubclass,
                        0);
    view->ShowInactive();
  }
  if (aura::Window* root = view->native_window()
                               ? view->native_window()->GetRootWindow()
                               : nullptr) {
    root->AddPreTargetHandler(PressFocus(),
                              ui::EventTarget::Priority::kSystem);
  }
  view->SetMaximumWidth(PopupMaxWidthIn(parent, *view));
  const int tab = TabState::TabIdOf(view->contents());
  HostedExtensionView& hosted = extension_views_[key];
  hosted.view = std::move(view);
  hosted.parent = parent;
  WatchParent(parent);
  std::move(reply).Run(base::Value(base::DictValue().Set("tab", tab)));
}

void Host::NoteExtensionViewForTab(content::WebContents* contents) {
  NoteExtensionViewBrowser(BrowserOf(contents));
}

void Host::NoteExtensionViewBrowser(Browser* browser) {
  auto found = browser ? hosted_.find(browser) : hosted_.end();
  if (found != hosted_.end() && found->second.parent) {
    extension_view_browsers_[found->second.parent] = browser;
  }
}

void Host::ExtensionViewResized(const std::string& key, const gfx::Size& size) {
  auto found = extension_views_.find(key);
  if (found == extension_views_.end() || !found->second.view) {
    return;
  }
  ardia::desktop::DesktopExtensionView& view = *found->second.view;
  view.SetMaximumWidth(PopupMaxWidthIn(found->second.parent, view));
  Emit("bridge",
       ardia::desktop::PreferredSizeEvent(key, size, view.ContentScale()));
}

void Host::ExtensionViewClosed(const std::string& key) {
  auto found = extension_views_.find(key);
  if (found == extension_views_.end()) {
    return;
  }
  const std::string closed_key = key;
  std::unique_ptr<ardia::desktop::DesktopExtensionView> view =
      std::move(found->second.view);
  extension_views_.erase(found);
  Emit("tab", base::DictValue()
                  .Set("key", closed_key)
                  .Set("name", "windowClose")
                  .Set("data", base::DictValue()));
}

void Host::ExtensionViewFocusChanged(HWND window, bool focused) {
  for (auto& entry : extension_views_) {
    ardia::desktop::DesktopExtensionView* view = entry.second.view.get();
    if (!view || WindowOfNative(view->native_window()) != window) {
      continue;
    }
    const std::string key = entry.first;
    if (views::DesktopNativeWidgetAura* desktop =
            views::DesktopNativeWidgetAura::ForWindow(view->native_window())) {
      desktop->HandleActivationChanged(focused);
    }
    if (!focused) {
      return;
    }
    auto still = extension_views_.find(key);
    if (still != extension_views_.end() && still->second.view &&
        ::GetFocus() == window) {
      still->second.view->contents()->Focus();
    }
    return;
  }
}

void Host::ExtensionViewPlaced(HWND window) {
  for (const auto& entry : extension_views_) {
    if (entry.second.view &&
        WindowOfNative(entry.second.view->native_window()) == window) {
      base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce(&Host::RefreshExtensionViewScales,
                                    weak_factory_.GetWeakPtr(),
                                    entry.second.parent));
      return;
    }
  }
}

void Host::FitExtensionViewsTo(HWND parent) {
  RefreshExtensionViewScales(parent);
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&Host::RefreshExtensionViewScales,
                                weak_factory_.GetWeakPtr(), parent));
}

void Host::RefreshExtensionViewScales(HWND parent) {
  for (auto& entry : extension_views_) {
    if (entry.second.parent == parent && entry.second.view) {
      entry.second.view->SetMaximumWidth(
          PopupMaxWidthIn(parent, *entry.second.view));
      entry.second.view->RefreshContentScale();
    }
  }
}

void Host::CloseExtensionViewsOf(HWND parent) {
  std::erase_if(extension_views_, [parent](const auto& entry) {
    return entry.second.parent == parent;
  });
}

void Host::DispatchEngineOp(const base::DictValue& args, ValueReply reply) {
  const std::string op = Text(args, "op");
  if (op == "chromiumVersion") {
    std::move(reply).Run(
        base::Value(std::string(version_info::GetVersionNumber())));
    return;
  }
  if (op == "keepAliveState") {
    base::DictValue state;
    state.Set("active", KeepAliveActive());
    std::move(reply).Run(base::Value(std::move(state)));
    return;
  }
  if (op == "readClipboardText") {
    ardia::desktop::ReadDesktopClipboardText(std::move(reply));
    return;
  }
  if (op == "writeClipboardText") {
    ardia::desktop::WriteDesktopClipboardText(args, std::move(reply));
    return;
  }
  if (std::optional<base::Value> result =
          ardia::desktop::DispatchDesktopEngineOp(
              op, args, ardia::desktop::DesktopEngineOpHooks())) {
    std::move(reply).Run(std::move(*result));
    return;
  }
  std::move(reply).Run(base::Value(Error("unsupported")));
}

base::DictValue Host::ListTabs() {
  return core_.BuildListTabs(
      base::BindRepeating([](Profile* profile) {
        return PrivateSessions::Get()->SessionNumber(profile);
      }),
      base::BindRepeating(
          [](const Host* host, Browser* browser, const std::string& key) {
            auto found = host->hosted_.find(browser);
            return found != host->hosted_.end() && found->second.shown == key;
          },
          base::Unretained(this)),
      base::BindRepeating([](Browser* browser) {
        ardia::desktop::DesktopTabGeometry geom;
        HWND window = browser ? WindowOf(browser) : nullptr;
        RECT bounds = {};
        if (window) {
          ::GetWindowRect(window, &bounds);
          geom.window_visible = ::IsWindowVisible(window) != FALSE;
          geom.left = static_cast<int>(bounds.left);
          geom.top = static_cast<int>(bounds.top);
          geom.width = static_cast<int>(bounds.right - bounds.left);
          geom.height = static_cast<int>(bounds.bottom - bounds.top);
        }
        return geom;
      }));
}

content::WebContents* Host::Find(const std::string& key) const {
  return core_.FindTab(key);
}

content::WebContents* Host::FindOffered(const std::string& adopt) const {
  std::vector<Browser*> browsers;
  browsers.reserve(hosted_.size());
  for (const auto& entry : hosted_) {
    browsers.push_back(entry.first);
  }
  return core_.FindOfferedInBrowsers(adopt, browsers);
}

Browser* Host::BrowserFor(HWND parent, Profile* profile) {
  if (Browser* free = FreePageFor(parent, profile, nullptr)) {
    return free;
  }
  for (auto& entry : hosted_) {
    if (entry.second.parent == parent && entry.second.profile == profile) {
      return entry.first;
    }
  }
  return NewPage(parent, profile);
}

Browser* Host::FreePageFor(HWND parent,
                           Profile* profile,
                           const Browser* except) {
  for (auto& entry : hosted_) {
    if (entry.first != except && entry.second.parent == parent &&
        entry.second.profile == profile && entry.second.shown.empty()) {
      return entry.first;
    }
  }
  return except ? NewPage(parent, profile) : nullptr;
}

bool Host::Fits(const Hosted& hosted, HWND parent,
                const std::string& key) const {
  const bool free = hosted.shown.empty() || hosted.shown == key;
  const bool here = hosted.parent == parent || !hosted.parent ||
                    !::IsWindow(hosted.parent);
  return free && here;
}

Browser* Host::NewPage(HWND parent, Profile* profile) {
  Browser* browser = core_.CreateHostedBrowser(profile, nullptr);
  if (!browser) {
    return nullptr;
  }
  Hosted hosted;
  hosted.parent = parent;
  hosted.profile = profile;
  hosted_[browser] = hosted;
  WatchParent(parent);
  Adopt(browser);
  return browser;
}

Browser* Host::BrowserOf(content::WebContents* contents) const {
  return ardia::desktop::DesktopHostCore::BrowserOf(contents);
}

Browser* Host::OwnerOf(const TabStripModel* model) const {
  for (const auto& entry : hosted_) {
    if (entry.first->GetTabStripModel() == model) {
      return entry.first;
    }
  }
  return core_.ForeignOwnerOf(model);
}

bool Host::PlaceTab(content::WebContents* contents, HWND parent) {
  Profile* profile =
      Profile::FromBrowserContext(contents->GetBrowserContext());
  Browser* from = BrowserOf(contents);
  if (!from) {
    return false;
  }
  auto current = hosted_.find(from);
  if (current != hosted_.end() && current->second.parent == parent &&
      current->second.profile == profile) {
    return true;
  }
  TabState* state = TabState::FromWebContents(contents);
  const std::string source_profile_name =
      state && !state->profile_name().empty()
          ? state->profile_name()
          : (current != hosted_.end() ? current->second.profile_name
                                      : std::string());
  Browser* target = BrowserFor(parent, profile);
  if (!target) {
    return false;
  }
  if (from == target) {
    return true;
  }
  if (!MoveTab(contents, from, target)) {
    return false;
  }
  if (!source_profile_name.empty() && hosted_[target].profile_name.empty()) {
    hosted_[target].profile_name = source_profile_name;
  }
  return true;
}

bool Host::MoveTab(content::WebContents* contents,
                   Browser* from,
                   Browser* target) {
  return core_.MoveTab(
      contents, from, target,
      base::BindOnce(
          [](Host* host, Browser* source, content::WebContents* tab) {
            auto found = host->hosted_.find(source);
            TabState* state = TabState::FromWebContents(tab);
            if (found != host->hosted_.end() && state &&
                found->second.shown == state->key()) {
              host->Hide(source, found->second);
            }
          },
          base::Unretained(this), base::Unretained(from),
          base::Unretained(contents)));
}

void Host::Adopt(Browser* browser) {
  browser->GetTabStripModel()->AddObserver(this);
  Park(browser);
}

void Host::Park(Browser* browser) {
  HWND window = WindowOf(browser);
  if (!window) {
    return;
  }
  MakeBare(window);
  ::SetWindowSubclass(window, &PageProcedure, kPageSubclass, 0);
  if (ui::BaseWindow* base_window = browser->GetWindow()) {
    if (gfx::NativeWindow native = base_window->GetNativeWindow()) {
      native->AddPreTargetHandler(this);
    }
  }
}

void Host::ParkForeign(base::WeakPtr<BrowserWindowInterface> browser) {
  if (!browser) {
    return;
  }
  Browser* foreign = static_cast<Browser*>(browser.get());
  if (core_.IsForeignBrowser(foreign)) {
    Park(foreign);
  }
}

void Host::Hide(Browser* browser, Hosted& hosted) {
  if (hosted.parent) {
    auto wanted = keyboard_wanted_.find(hosted.parent);
    if (wanted != keyboard_wanted_.end() && wanted->second == hosted.shown) {
      keyboard_wanted_.erase(wanted);
    }
  }
  if (content::WebContents* shown = Find(hosted.shown)) {
    ardiacore::NoteTabShownByHost(shown, false);
    performance_manager::PageLiveStateDecorator::SetIsActiveTab(shown, false);
    NoteTabHiddenForEfficiency(shown);
    if (ExclusiveAccessManager* manager =
            ExclusiveAccessManager::From(browser)) {
      manager->OnTabDeactivated(shown);
    }
  }
  hosted.shown.clear();
  HWND window = WindowOf(browser);
  if (window && ::IsWindowVisible(window)) {
    const bool active = ::GetActiveWindow() == window;
    browser->GetWindow()->Hide();
    if (active && hosted.parent && KeyboardMayMove()) {
      ::SetActiveWindow(hosted.parent);
    }
  }
}

void Host::GiveKeyboard(Browser* browser,
                        content::WebContents* contents,
                        bool follow,
                        bool background) {
  HWND window = WindowOf(browser);
  auto found = hosted_.find(browser);
  HWND parent = found != hosted_.end() ? found->second.parent : nullptr;
  TabState* state = TabState::FromWebContents(contents);
  if (parent) {
    keyboard_wanted_.erase(parent);
  }
  if (!window || !parent || !state) {
    return;
  }
  if (background || !KeyboardMayMove()) {
    if (background || !ardiacore::BackgroundInstance()) {
      keyboard_wanted_[parent] = state->key();
    }
    return;
  }
  if (follow && !KeyboardIn(parent)) {
    return;
  }
  ::SetFocus(window);
  contents->Focus();
}

void Host::ParentActivated(HWND parent) {
  if (!keyboard_wanted_.contains(parent)) {
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&Host::ApplyWantedKeyboard,
                                weak_factory_.GetWeakPtr(), parent));
}

void Host::ApplyWantedKeyboard(HWND parent) {
  auto wanted = keyboard_wanted_.find(parent);
  if (wanted == keyboard_wanted_.end() || !KeyboardMayMove() ||
      ::GetActiveWindow() != parent || !KeyboardIn(parent)) {
    return;
  }
  const std::string key = wanted->second;
  keyboard_wanted_.erase(wanted);
  content::WebContents* contents = Find(key);
  Browser* browser = contents ? BrowserOf(contents) : nullptr;
  auto found = browser ? hosted_.find(browser) : hosted_.end();
  if (found == hosted_.end() || found->second.parent != parent ||
      found->second.shown != key) {
    return;
  }
  GiveKeyboard(browser, contents, true, false);
}

bool Host::DockedDevToolsFocused(HWND window) const {
  for (const auto& [browser, hosted] : hosted_) {
    if (hosted.shown.empty() || WindowOf(browser) != window) {
      continue;
    }
    content::WebContents* contents = Find(hosted.shown);
    content::WebContents* tools =
        contents ? DevToolsWindow::GetInTabWebContents(contents, nullptr) : nullptr;
    aura::Window* view = tools ? tools->GetNativeView() : nullptr;
    aura::Window* root = view ? view->GetRootWindow() : nullptr;
    auto* focus = root ? aura::client::GetFocusClient(root) : nullptr;
    aura::Window* focused = focus ? focus->GetFocusedWindow() : nullptr;
    return focused && view->Contains(focused);
  }
  return false;
}

std::string Host::KeyboardPage() const {
  HWND focus = ::GetFocus();
  for (const auto& entry : hosted_) {
    HWND window = WindowOf(entry.first);
    if (window && focus && (focus == window || ::IsChild(window, focus))) {
      return entry.second.shown;
    }
  }
  return std::string();
}

void Host::Place(HWND window, const Hosted& hosted) {
  if (!hosted.parent || !::IsWindow(hosted.parent)) {
    return;
  }
  POINT origin = {hosted.place.x(), hosted.place.y()};
  ::ClientToScreen(hosted.parent, &origin);
  base::AutoReset<bool> placing(&placing_, true);
  ::SetWindowPos(window, nullptr, origin.x, origin.y, hosted.place.width(),
                 hosted.place.height(),
                 SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER);
  StackAboveOwner(window, hosted.parent, [&](HWND other) {
    return std::ranges::any_of(hosted_, [&](const auto& entry) {
      return entry.second.parent == hosted.parent &&
             WindowOf(entry.first) == other;
    });
  });
}

void Host::ParentMoved(HWND parent) {
  FitExtensionViewsTo(parent);
  for (auto& entry : hosted_) {
    const Hosted& hosted = entry.second;
    if (hosted.parent != parent || hosted.shown.empty()) {
      continue;
    }
    if (HWND window = WindowOf(entry.first)) {
      Place(window, hosted);
    }
  }
}

HWND Host::ShownParentOf(HWND window) {
  for (const auto& [browser, hosted] : hosted_) {
    if (WindowOf(browser) != window) {
      continue;
    }
    ui::BaseWindow* base_window = browser->GetWindow();
    if (base_window && base_window->IsFullscreen()) {
      fullscreen_pages_.insert(window);
      return nullptr;
    }
    if (hosted.shown.empty() || !hosted.parent ||
        !::IsWindow(hosted.parent)) {
      fullscreen_pages_.erase(window);
      return nullptr;
    }
    return hosted.parent;
  }
  return nullptr;
}

bool Host::HandOverWindowCommand(HWND window, WPARAM command, LPARAM point) {
  const WPARAM kind = command & 0xFFF0;
  if (kind != SC_MOVE && kind != SC_SIZE) {
    return false;
  }
  HWND parent = ShownParentOf(window);
  if (!parent) {
    return false;
  }
  ::ReleaseCapture();
  ::SendMessageW(parent, WM_SYSCOMMAND, command, point);
  return true;
}

void Host::HoldPagePlace(HWND window, WINDOWPOS& change) {
  if (placing_ || NeitherMovesNorSizes(change)) {
    return;
  }
  if (!ShownParentOf(window) || leaving_fullscreen_.contains(window)) {
    return;
  }
  if (fullscreen_pages_.erase(window)) {
    leaving_fullscreen_.insert(window);
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&Host::FullscreenLeft,
                                  weak_factory_.GetWeakPtr(), window));
    return;
  }
  RECT now;
  if (!::GetWindowRect(window, &now)) {
    return;
  }
  RECT wanted = now;
  if (!(change.flags & SWP_NOMOVE)) {
    ::OffsetRect(&wanted, change.x - now.left, change.y - now.top);
  }
  if (!(change.flags & SWP_NOSIZE)) {
    wanted.right = wanted.left + change.cx;
    wanted.bottom = wanted.top + change.cy;
  }
  if (!::EqualRect(&wanted, &now)) {
    change.flags |= SWP_NOMOVE | SWP_NOSIZE;
  }
}

void Host::PageMoved(HWND window, const WINDOWPOS& change) {
  if (placing_ || NeitherMovesNorSizes(change) ||
      !put_back_pending_.insert(window).second) {
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE,
      base::BindOnce(&Host::PutBack, weak_factory_.GetWeakPtr(), window));
}

void Host::PageDestroyed(HWND window) {
  fullscreen_pages_.erase(window);
  leaving_fullscreen_.erase(window);
  put_back_pending_.erase(window);
}

void Host::FullscreenLeft(HWND window) {
  if (!leaving_fullscreen_.erase(window) ||
      !put_back_pending_.insert(window).second) {
    return;
  }
  PutBack(window);
}

void Host::PutBack(HWND window) {
  if (!put_back_pending_.erase(window) || !ShownParentOf(window)) {
    return;
  }
  for (const auto& [browser, hosted] : hosted_) {
    if (hosted.shown.empty() || WindowOf(browser) != window) {
      continue;
    }
    POINT origin = {hosted.place.x(), hosted.place.y()};
    RECT now;
    if (!::ClientToScreen(hosted.parent, &origin) ||
        !::GetWindowRect(window, &now)) {
      return;
    }
    if (now.left != origin.x || now.top != origin.y ||
        now.right - now.left != hosted.place.width() ||
        now.bottom - now.top != hosted.place.height()) {
      Place(window, hosted);
    }
    return;
  }
}

void Host::WatchParent(HWND parent) {
  if (!parent || parents_.contains(parent)) {
    return;
  }
  if (::SetWindowSubclass(parent, &ParentProcedure, kParentSubclass, 0)) {
    parents_.insert(parent);
  }
}

void Host::UnwatchParent(HWND parent) {
  if (!parent || !parents_.erase(parent)) {
    return;
  }
  if (::IsWindow(parent)) {
    ::RemoveWindowSubclass(parent, &ParentProcedure, kParentSubclass);
  }
}

std::string Host::PageKeyFor(ui::Event* event) const {
  aura::Window* target = static_cast<aura::Window*>(event->target());
  if (!target || !target->GetHost()) {
    return std::string();
  }
  HWND window = target->GetHost()->GetAcceleratedWidget();
  if (!window) {
    return std::string();
  }
  for (const auto& entry : hosted_) {
    if (!entry.second.shown.empty() && WindowOf(entry.first) == window) {
      return entry.second.shown;
    }
  }
  return std::string();
}

HWND Host::VisibleParent() const {
  for (HWND parent : parents_) {
    if (::IsWindowVisible(parent)) {
      return parent;
    }
  }
  return nullptr;
}

bool Host::OpensLivePage(const content::WebContents* contents) const {
  return core_.OpensLivePage(contents);
}

bool Host::Shows(const std::string& key) const {
  for (const auto& entry : hosted_) {
    if (entry.second.shown == key) {
      return true;
    }
  }
  return false;
}

void Host::FocusFor(ui::Event* event) {
  const std::string key = PageKeyFor(event);
  if (key.empty()) {
    return;
  }
  if (content::WebContents* contents = Find(key)) {
    if (Browser* browser = BrowserOf(contents)) {
      auto found = hosted_.find(browser);
      if (found != hosted_.end() && found->second.parent) {
        keyboard_wanted_.erase(found->second.parent);
      }
    }
    if (TabState* state = TabState::FromWebContents(contents)) {
      state->Send("pagePress", base::DictValue());
    }
  }
}

bool Host::OpenAsOffer(BrowserWindowInterface* browser,
                       WindowOpenDisposition disposition,
                       const blink::mojom::WindowFeatures& features) {
  Browser* opener = static_cast<Browser*>(browser);
  return core_.OpenAsOffer(browser, disposition, features,
                           opener && hosted_.contains(opener));
}

void Host::OfferInserted() {
  core_.OfferInserted();
}

void Host::NoteOpened(Browser* browser,
                      TabStripModel* model,
                      content::WebContents* contents,
                      int index,
                      bool foreground) {
  HWND parent = nullptr;
  if (auto found = hosted_.find(browser); found != hosted_.end()) {
    parent = found->second.parent;
  }
  const auto offered_profile = PrivateSessions::Get()->NameForOffer(
      Profile::FromBrowserContext(contents->GetBrowserContext()),
      NameOf(browser, model, index));
  if (!offered_profile) {
    return;
  }
  ardia::desktop::DesktopOpenedTab opened = core_.BuildOpenedTab(
      browser, model, contents, index, foreground, ParentId(parent),
      *offered_profile);
  core_.NoteOffer(
      contents, ParentId(parent),
      ardiacore::TestInstance() ? kTestOfferDeadline : kOfferDeadline,
      base::SingleThreadTaskRunner::GetCurrentDefault(), *offered_profile);
  if (opened.popup || !opened.foreground || opened.foreign ||
      opened.opener_key.empty() || !OpenRequest::FromWebContents(contents)) {
    Emit("tab.opened", std::move(opened.payload));
    return;
  }
  EmitOpened(std::move(opened.payload), contents->GetWeakPtr(),
             std::move(opened.opener_key), 0);
}

void Host::EmitOpened(base::DictValue payload,
                      base::WeakPtr<content::WebContents> contents,
                      std::string opener_key,
                      int tries) {
  if (!contents) {
    return;
  }
  if (tries > 0) {
    if (core_.FindOfferedInOffers(Text(payload, "adopt")) != contents.get()) {
      return;
    }
    const std::string name = Text(payload, "profile");
    Profile* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
    if (PrivateSessions::Get()->NameForOffer(profile, name) != name) {
      core_.ExpireOffer(TabState::TabIdOf(contents.get()));
      return;
    }
  }
  OpenRequest* request = OpenRequest::FromWebContents(contents.get());
  content::WebContents* opener = Find(opener_key);
  PageLinks* links = opener ? PageLinks::FromWebContents(opener) : nullptr;
  const bool linked = request && request->clicked() && links &&
                      links->TakeNewTabLink(
                          {request->url(), contents->GetVisibleURL()},
                          request->initiator_frame());
  if (request && !linked && tries < kOpenRequestTries &&
      (!request->started() || request->clicked())) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE,
        base::BindOnce(&Host::EmitOpened, weak_factory_.GetWeakPtr(),
                       std::move(payload), contents, std::move(opener_key),
                       tries + 1),
        kOpenRequestWait);
    return;
  }
  if (linked) {
    payload.Set("fromClick", true);
    payload.Set("url", request->url().spec());
    if (std::optional<gfx::PointF> point =
            PageLinks::RecentClickPoint(opener_key)) {
      base::DictValue at;
      at.Set("x", point->x());
      at.Set("y", point->y());
      payload.Set("point", std::move(at));
    }
  }
  Emit("tab.opened", std::move(payload));
}

std::string Host::NameOf(Browser* browser,
                         TabStripModel* model,
                         int index) const {
  Profile* profile = browser ? browser->GetProfile() : nullptr;
  if (model && index >= 0 && index < model->count()) {
    content::WebContents* opener = nullptr;
    if (tabs::TabInterface* opener_tab = model->GetOpenerOfTabAt(index)) {
      opener = opener_tab->GetContents();
    }
    if (!opener) {
      if (content::WebContents* tab = model->GetWebContentsAt(index)) {
        opener = tab->GetFirstWebContentsInLiveOriginalOpenerChain();
      }
    }
    if (opener &&
        Profile::FromBrowserContext(opener->GetBrowserContext()) == profile) {
      if (TabState* state = TabState::FromWebContents(opener);
          state && !state->profile_name().empty()) {
        return state->profile_name();
      }
      if (std::string offered =
              core_.OfferProfileName(TabState::TabIdOf(opener));
          !offered.empty()) {
        return offered;
      }
      Browser* opener_browser = BrowserOf(opener);
      auto found =
          opener_browser ? hosted_.find(opener_browser) : hosted_.end();
      if (found != hosted_.end() && found->second.profile == profile &&
          !found->second.profile_name.empty()) {
        return found->second.profile_name;
      }
    }
  }
  if (auto found = hosted_.find(browser);
      found != hosted_.end() && !found->second.profile_name.empty()) {
    return found->second.profile_name;
  }
  auto found = profile_names_.find(profile);
  return found == profile_names_.end() ? NameOfProfile(profile)
                                       : found->second;
}

void Host::OnTabStripModelChanged(TabStripModel* tab_strip_model,
                                  const TabStripModelChange& change,
                                  const TabStripSelectionChange& selection) {
  Browser* browser = OwnerOf(tab_strip_model);
  if (!browser) {
    return;
  }
  if (change.type() == TabStripModelChange::kInserted) {
    for (const auto& inserted : change.GetInsert()->contents) {
      WatchAutoplay(inserted.contents);
    }
    if (core_.creating_tab() || core_.moving_tab()) {
      return;
    }
    for (const auto& inserted : change.GetInsert()->contents) {
      content::WebContents* contents = inserted.contents;
      TabState* state = TabState::FromWebContents(contents);
      if (state && (!state->key().empty() || state->closed_by_host())) {
        continue;
      }
      NoteOpened(browser, tab_strip_model, contents, inserted.index,
                 selection.new_contents == contents);
    }
    return;
  }
  if (change.type() == TabStripModelChange::kRemoved) {
    auto orphan = hosted_.find(browser);
    if (orphan != hosted_.end() &&
        (!orphan->second.parent || !::IsWindow(orphan->second.parent)) &&
        tab_strip_model->empty()) {
      base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE,
          base::BindOnce(&Host::CloseSparePages, weak_factory_.GetWeakPtr()));
    }
    core_.HandleTabRemoved(
        browser, *change.GetRemove(),
        base::BindRepeating(
            [](Host* host, Browser* target, const std::string& key) {
              auto found = host->hosted_.find(target);
              if (found != host->hosted_.end() && found->second.shown == key) {
                host->Hide(target, found->second);
              }
            },
            base::Unretained(this)));
  }
}

void Host::OnBrowserCreated(BrowserWindowInterface* browser) {
  if (!core_.HandleBrowserCreated(browser, this)) {
    return;
  }
  Browser* foreign = static_cast<Browser*>(browser);
  if (WindowOf(browser)) {
    Park(foreign);
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&Host::ParkForeign, weak_factory_.GetWeakPtr(),
                                browser->GetWeakPtr()));
}

void Host::OnBrowserClosed(BrowserWindowInterface* browser) {
  Browser* closed = static_cast<Browser*>(browser);
  std::erase_if(extension_view_browsers_,
                [closed](const auto& entry) { return entry.second == closed; });
  hosted_.erase(closed);
  core_.HandleBrowserClosed(browser);
}

void Host::OnMouseEvent(ui::MouseEvent* event) {
  if (event->type() == ui::EventType::kMousePressed) {
    FocusFor(event);
  }
  if (event->type() == ui::EventType::kMousePressed ||
      event->type() == ui::EventType::kMouseReleased) {
    PageLinks::NoteMouse(*event, PageKeyFor(event));
  }
}

void Host::OnTouchEvent(ui::TouchEvent* event) {
  if (event->type() == ui::EventType::kTouchPressed) {
    FocusFor(event);
  }
}

}
