#include "ardia/linux/ac_linux_app_host.h"

#include <dlfcn.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <vector>

#include "ardia/core/ac_hooks.h"
#include "ardia/core/ac_host_visibility.h"
#include "chrome/browser/ardia/ac_load_signals.h"
#include "ardia/core/ac_launch_switches.h"
#include "ardia/desktop/ac_desktop_clipboard.h"
#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_engine_ops.h"
#include "ardia/desktop/ac_desktop_extension_view.h"
#include "ardia/desktop/ac_desktop_extension_view_policy.h"
#include "ardia/desktop/ac_desktop_host_core.h"
#include "ardia/desktop/ac_desktop_link_to_copy.h"
#include "ardia/desktop/ac_desktop_ruleset_hold.h"
#include "ardia/desktop/ac_desktop_profile_ops.h"
#include "ardia/desktop/ac_desktop_tab_calls.h"
#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "ardia/desktop/ac_desktop_window_ops.h"
#include "ardia/linux/ac_linux_app_core.h"
#include "ardia/linux/ac_linux_app_call.h"
#include "ardia/linux/ac_linux_app_launch_policy.h"
#include "ardia/linux/ac_linux_auto_pip_service.h"
#include "ardia/linux/ac_linux_close_hooks.h"
#include "ardia/linux/ac_linux_component_extension_policy.h"
#include "ardia/linux/ac_linux_extension_service.h"
#include "ardia/linux/ac_linux_extension_windows.h"
#include "ardia/linux/ac_linux_extensions.h"
#include "ardia/linux/ac_linux_fd_watch.h"
#include "ardia/linux/ac_linux_hosted_frame_view.h"
#include "ardia/linux/ac_linux_launch_config.h"
#include "ardia/linux/ac_linux_launch_urls.h"
#include "ardia/linux/ac_linux_main_world_evaluation.h"
#include "ardia/linux/ac_linux_page_holes.h"
#include "ardia/linux/ac_linux_page_media.h"
#include "ardia/linux/ac_linux_page_shortcuts.h"
#include "ardia/linux/ac_linux_password_prompt.h"
#include "ardia/linux/ac_linux_tab_sleep.h"
#include "ardia/linux/ac_linux_wayland_host.h"
#include "ardia/linux/ac_linux_x11_host.h"
#include "ardia/linux/public/ardia_engine_api.h"
#include "base/auto_reset.h"
#include "base/base_paths.h"
#include "base/callback_list.h"
#include "base/command_line.h"
#include "base/environment.h"
#include "base/containers/span.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/location.h"
#include "base/logging.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/one_shot_event.h"
#include "base/path_service.h"
#include "base/process/kill.h"
#include "base/scoped_observation.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/string_util.h"
#include "base/strings/stringprintf.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/ardia/ac_container_partitions.h"
#include "chrome/browser/ardia/ac_sensitive_args.h"
#include "chrome/browser/ardia/public/ac_engine.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/devtools/chrome_devtools_manager_delegate.h"
#include "chrome/browser/devtools/devtools_toggle_action.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/extensions/component_loader.h"
#include "chrome/browser/lifetime/application_lifetime.h"
#include "chrome/browser/lifetime/application_lifetime_desktop.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/picture_in_picture/auto_picture_in_picture_tab_helper.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_window_manager.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_destroyer.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/resource_coordinator/lifecycle_unit_state.mojom.h"
#include "chrome/browser/resource_coordinator/tab_lifecycle_unit_external.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_window/public/browser_collection_observer.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/create_browser_window.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/exclusive_access/exclusive_access_manager.h"
#include "chrome/browser/ui/navigator/browser_navigator.h"
#include "chrome/browser/ui/navigator/browser_navigator_params.h"
#include "chrome/browser/ui/recently_audible_helper.h"
#include "chrome/browser/ardia/ac_page_commands.h"
#include "chrome/browser/ardia/ac_profile_deletion.h"
#include "chrome/browser/ardia/ac_tab_info_shared.h"
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "chrome/browser/ui/tabs/tab_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model_delegate.h"
#include "chrome/browser/ui/tabs/tab_strip_model_observer.h"
#include "chrome/browser/ui/unload_controller.h"
#include "chrome/common/pref_names.h"
#include "components/blocked_content/popup_blocker_tab_helper.h"
#include "components/blocked_content/url_list_manager.h"
#include "components/crx_file/id_util.h"
#include "components/favicon/content/content_favicon_driver.h"
#include "components/favicon/core/favicon_driver_observer.h"
#include "components/find_in_page/find_notification_details.h"
#include "components/find_in_page/find_result_observer.h"
#include "components/find_in_page/find_tab_helper.h"
#include "components/find_in_page/find_types.h"
#include "components/input/native_web_keyboard_event.h"
#include "components/keep_alive_registry/keep_alive_types.h"
#include "components/keep_alive_registry/scoped_keep_alive.h"
#include "components/prefs/pref_service.h"
#include "components/performance_manager/public/decorators/page_live_state_decorator.h"
#include "components/sessions/content/session_tab_helper.h"
#include "components/tabs/public/tab_interface.h"
#include "components/version_info/version_info.h"
#include "components/zoom/page_zoom.h"
#include "components/zoom/zoom_controller.h"
#include "components/zoom/zoom_observer.h"
#include "content/public/browser/browser_thread.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/ssl_status.h"
#include "content/public/browser/visibility.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "content/public/common/page_zoom.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_system.h"
#include "extensions/common/extension.h"
#include "extensions/common/mojom/manifest.mojom-shared.h"
#include "net/base/net_errors.h"
#include "net/cert/cert_status_flags.h"
#include "net/cert/x509_certificate.h"
#include "net/http/http_response_headers.h"
#include "net/ssl/ssl_connection_status_flags.h"
#include "third_party/blink/public/common/input/web_input_event.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "third_party/skia/include/core/SkColor.h"
#include "ui/aura/client/capture_client.h"
#include "ui/aura/env.h"
#include "ui/aura/window.h"
#include "ui/base/base_window.h"
#include "ui/base/mojom/window_show_state.mojom.h"
#include "ui/base/page_transition_types.h"
#include "ui/base/window_open_disposition.h"
#include "ui/compositor/compositor.h"
#include "ui/events/event.h"
#include "ui/events/event_handler.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/views/widget/widget.h"
#include "url/gurl.h"

class BrowserFrameView;
class BrowserView;
class BrowserWidget;

extern bool g_ardia_linux_hosts_normal_windows;
extern std::unique_ptr<BrowserFrameView> (*g_ardia_linux_frame_view)(
    BrowserWidget* widget,
    BrowserView* browser_view);
extern void (*g_ardia_linux_before_shutdown)();
extern bool (*g_ardia_linux_defer_quit)();
extern const char* (*g_ardia_linux_window_class)(const BrowserWindowInterface*);
extern bool (*g_ardia_linux_automation_window)(const BrowserWindowInterface*);
extern int (*g_ardia_linux_tab_shown)(content::WebContents*);
extern bool (*g_ardia_show_tab_for_extension)(content::WebContents*,
                                              base::OnceClosure);
extern bool (*g_ardia_linux_present_companion)(BrowserWindowInterface*,
                                               bool activate);

namespace ardiacore {

using ardia::desktop::DesktopTabObserver;
using ardia::desktop::DesktopTabObserverDelegate;
using AppTabObserver = ardia::desktop::DesktopTabObserver;

namespace {

int AppTabShownForAutoPictureInPicture(content::WebContents* contents) {
  const std::optional<bool> shown = ShownByHost(contents);
  return shown ? (*shown ? 1 : 0) : -1;
}

void AppTabLeftForAutoPictureInPicture(base::WeakPtr<content::WebContents> contents) {
  if (!contents || ShownByHost(contents.get()) != false) {
    return;
  }
  if (auto* helper = AutoPictureInPictureTabHelper::FromWebContents(contents.get())) {
    helper->OnTabActivatedChanged(false);
  }
}

void NoteAppTabLeftForAutoPictureInPicture(content::WebContents* contents) {
  DepartWhenLinuxPageHidden(
      contents, base::BindOnce(&AppTabLeftForAutoPictureInPicture, contents->GetWeakPtr()));
}

void NoteAppTabReturnedForAutoPictureInPicture(content::WebContents* contents, bool was_left) {
  ReturnBeforeLinuxPageHidden(contents);
  if (!was_left) {
    return;
  }
  if (auto* helper = AutoPictureInPictureTabHelper::FromWebContents(contents)) {
    helper->OnTabActivatedChanged(true);
  }
}

using AppExtensionView = ardia::desktop::DesktopExtensionView;
using AppExtensionViewKind = ardia::desktop::DesktopExtensionViewKind;
using linux_app::AppLifecycle;
using linux_app::AppPhase;
using linux_app::AsksAppForPageShortcut;
using linux_app::AttachedWindows;
using linux_app::ClearX11WindowShape;
using linux_app::CreateLinuxHostedFrameView;
using linux_app::DeviceScaleForBrowser;
using linux_app::FocusedX11Window;
using linux_app::FocusX11PageWindow;
using linux_app::ClaimWaylandKey;
using linux_app::ForgetWaylandHost;
using linux_app::FormatDecimalUint64;
using linux_app::FrameRect;
using linux_app::HideWaylandPage;
using linux_app::HideX11PageWindow;
using linux_app::InstallWaylandHooks;
using linux_app::IsRunningOnWayland;
using linux_app::IsRunningOnX11;
using linux_app::KeyboardPageState;
using linux_app::KeyboardRequest;
using linux_app::LinuxDisplayInfo;
using linux_app::LinuxFdWatchRegistry;
using linux_app::ParkX11PageWindow;
using linux_app::PlaceWaylandNative;
using linux_app::PlanKeyboardRequest;
using linux_app::PageNoticeJson;
using linux_app::PagePlacement;
using linux_app::PageFramePx;
using linux_app::PageHoleCut;
using linux_app::PageShapeFor;
using linux_app::PageShapeRect;
using linux_app::PageShortcutPress;
using linux_app::ReportsModifierRelease;
using linux_app::ParseDecimalUint64;
using linux_app::PlaceWaylandPage;
using linux_app::PopupAnchorOffset;
using linux_app::QuestionExchange;
using linux_app::RememberWaylandHost;
using linux_app::ReparentX11WindowToRoot;
using linux_app::ScaleFrameRect;
using linux_app::SelectEngineApiTable;
using linux_app::SetWaylandPageKeyboard;
using linux_app::ShowWaylandPageInParent;
using linux_app::ShowX11PageInParent;
using linux_app::TableSelection;
using linux_app::ValidateWindowSurface;
using linux_app::WaylandHooks;
using linux_app::ValidPagePlacement;
using linux_app::WaylandHostFromSurface;
using linux_app::WaylandPageAttachedTo;
using linux_app::WaylandPageHasKeyboardFocus;
using linux_app::WaylandPageSurfaceOf;
using linux_app::WaylandSurfaceOfNative;
using linux_app::SetWaylandNativeKeyboard;
using linux_app::WindowGeometry;
using linux_app::X11WindowExists;
using linux_app::X11WindowGeometry;
using linux_app::X11WindowIsChildOf;
using linux_app::X11WindowIsDescendantOf;
using linux_app::X11WindowOf;
using linux_app::X11WindowOfNative;

constexpr char kHostedPageWindowClass[] = "ardia-hosted-page";
constexpr char kSharedWaylandDisplaySwitch[] = "ardia-shared-wayland-display";
constexpr char kWaylandFellBackSwitch[] = "ardia-wayland-fell-back";

const char* HostedPageWindowClass(const BrowserWindowInterface* browser) {
  return browser && browser->GetType() == BrowserWindowInterface::TYPE_NORMAL &&
                 IsRunningOnWayland()
             ? kHostedPageWindowClass
             : nullptr;
}
constexpr base::TimeDelta kOfferDeadline = base::Seconds(30);
constexpr base::TimeDelta kTerminateCheckInterval = base::Seconds(30);
using ardia::desktop::ErrorDict;
using ardia::desktop::KeyEventDict;
using ardia::desktop::OkDict;
using ardia::desktop::OptionalIntArg;
using ardia::desktop::RunEngineServiceCall;
using ardia::desktop::SerializeJson;
using ardia::desktop::StringArg;

void RunLinuxTabMediaCommand(content::WebContents* contents,
                             const base::DictValue& args,
                             ardia::desktop::DesktopTabCallReply reply) {
  ardia::desktop::RunDesktopMediaCommand(contents, StringArg(args, "action"),
                                         args.FindDouble("seconds"),
                                         LinuxReportedVideoFrame(contents));
  std::move(reply).Run(base::Value(OkDict()));
}

std::vector<PageHoleCut> PageHoleCutsOf(const base::ListValue* holes) {
  std::vector<PageHoleCut> cuts;
  if (!holes) {
    return cuts;
  }
  for (const base::Value& entry : *holes) {
    const base::ListValue* hole = entry.GetIfList();
    if (!hole || hole->size() < 4) {
      continue;
    }
    auto at = [hole](size_t index) {
      return index < hole->size() ? (*hole)[index].GetIfDouble().value_or(0.0)
                                  : 0.0;
    };
    cuts.push_back({at(0), at(1), at(2), at(3), at(4)});
  }
  return cuts;
}

using ardia::desktop::DesktopNameOfProfile;
using ardia::desktop::DesktopNameOfProfilePath;
using ardia::desktop::ParseDesktopProfile;
using ardia::desktop::ParsedDesktopProfile;
using ardia::desktop::ResolveDesktopProfile;
using CheckedComponentExtension =
    ardia::desktop::CheckedDesktopComponentExtension;

std::optional<base::FilePath> CanonicalPath(const base::FilePath& path) {
  const base::FilePath canonical = base::MakeAbsoluteFilePath(path);
  if (canonical.empty() ||
      !linux_app::component_extension::IsCanonical(canonical.value())) {
    return std::nullopt;
  }
  return canonical;
}

std::optional<base::FilePath> BundledExtensionsFolder() {
  base::FilePath launcher_folder;
  if (!base::PathService::Get(base::DIR_EXE, &launcher_folder)) {
    return std::nullopt;
  }
  return CanonicalPath(
      launcher_folder
          .Append(linux_app::component_extension::kResourcesFolder)
          .Append(linux_app::component_extension::kExtensionsFolder));
}

class LinuxAppHost;
LinuxAppHost& TheHost();

AppLifecycle& TheLifecycle() {
  static AppLifecycle lifecycle;
  return lifecycle;
}

struct TaskRunnerHolder {
  std::mutex mutex;
  scoped_refptr<base::SingleThreadTaskRunner> ui_runner;
};

TaskRunnerHolder& UiTaskRunnerHolder() {
  static base::NoDestructor<TaskRunnerHolder> holder;
  return *holder;
}

class AppReply {
 public:
  AppReply(ArdiaEngineReply callback,
           void* context,
           std::shared_ptr<bool> inline_flag)
      : callback_(callback),
        context_(context),
        inline_flag_(std::move(inline_flag)) {}

  AppReply(AppReply&& other) noexcept
      : callback_(std::exchange(other.callback_, nullptr)),
        context_(std::exchange(other.context_, nullptr)),
        inline_flag_(std::move(other.inline_flag_)) {}

  AppReply& operator=(AppReply&& other) noexcept {
    if (this != &other) {
      DeliverErrorIfPending();
      callback_ = std::exchange(other.callback_, nullptr);
      context_ = std::exchange(other.context_, nullptr);
      inline_flag_ = std::move(other.inline_flag_);
    }
    return *this;
  }

  ~AppReply() { DeliverErrorIfPending(); }

  void SendJson(std::string json) {
    if (!callback_) {
      return;
    }
    ArdiaEngineReply callback = std::exchange(callback_, nullptr);
    void* context = std::exchange(context_, nullptr);
    if (!TheLifecycle().OnUiThread()) {
      inline_flag_.reset();
      scoped_refptr<base::SingleThreadTaskRunner> runner;
      {
        std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
        runner = UiTaskRunnerHolder().ui_runner;
      }
      if (runner) {
        runner->PostTask(
            FROM_HERE,
            base::BindOnce(
                [](ArdiaEngineReply cb, uintptr_t ctx, std::string payload) {
                  if (TheLifecycle().CanDeliverReply(false)) {
                    CallIntoApp(cb, reinterpret_cast<void*>(ctx), payload.c_str());
                  }
                },
                callback, reinterpret_cast<uintptr_t>(context),
                std::move(json)));
      }
      return;
    }
    const bool is_inline = inline_flag_ && *inline_flag_;
    inline_flag_.reset();
    if (!TheLifecycle().CanDeliverReply(is_inline)) {
      return;
    }
    CallIntoApp(callback, context, json.c_str());
  }

  void SendSecretJson(ardia::Secret payload) {
    if (!callback_) {
      return;
    }
    ArdiaEngineReply callback = std::exchange(callback_, nullptr);
    void* context = std::exchange(context_, nullptr);
    if (!TheLifecycle().OnUiThread()) {
      inline_flag_.reset();
      scoped_refptr<base::SingleThreadTaskRunner> runner;
      {
        std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
        runner = UiTaskRunnerHolder().ui_runner;
      }
      if (runner) {
        runner->PostTask(
            FROM_HERE,
            base::BindOnce(
                [](ArdiaEngineReply cb, uintptr_t ctx, ardia::Secret secret) {
                  if (TheLifecycle().CanDeliverReply(false)) {
                    CallIntoApp(cb, reinterpret_cast<void*>(ctx), secret.value().c_str());
                  }
                },
                callback, reinterpret_cast<uintptr_t>(context),
                std::move(payload)));
      }
      return;
    }
    const bool is_inline = inline_flag_ && *inline_flag_;
    inline_flag_.reset();
    if (!TheLifecycle().CanDeliverReply(is_inline)) {
      return;
    }
    CallIntoApp(callback, context, payload.value().c_str());
  }

  void SendValue(const base::ValueView value) {
    SendJson(SerializeJson(value));
  }

  void SendDict(base::DictValue dict) {
    SendJson(SerializeJson(dict));
  }

  void SendError(std::string_view message) {
    SendDict(ErrorDict(message));
  }

 private:
  void DeliverErrorIfPending() {
    if (callback_) {
      SendError("no reply");
    }
  }

  ArdiaEngineReply callback_ = nullptr;
  void* context_ = nullptr;
  std::shared_ptr<bool> inline_flag_;
};

class PageShortcutHandler : public ui::EventHandler {
 public:
  void OnKeyEvent(ui::KeyEvent* event) override;
};

class LinuxAppHost : public BrowserCollectionObserver,
                     public TabStripModelObserver,
                     public linux_app::ExtensionWindowsDelegate {
 public:
  LinuxAppHost() = default;
  LinuxAppHost(const LinuxAppHost&) = delete;
  LinuxAppHost& operator=(const LinuxAppHost&) = delete;
  ~LinuxAppHost() override = default;

  void Prepare() {
    if (!keep_alive_) {
      keep_alive_ = std::make_unique<ScopedKeepAlive>(
          KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
    }
    ardia::desktop::DesktopPrivateSessionHooks session_hooks;
    session_hooks.forget_profile = base::BindRepeating(
        [](base::WeakPtr<LinuxAppHost> host, Profile* profile) {
          if (host) {
            host->ForgetProfile(profile);
          }
        },
        weak_factory_.GetWeakPtr());
    session_hooks.close_browsers = base::BindRepeating(
        [](base::WeakPtr<LinuxAppHost> host, Profile* profile) {
          if (host) {
            host->CloseBrowsersOfProfile(profile);
          }
        },
        weak_factory_.GetWeakPtr());
    ardia::desktop::DesktopPrivateSessions::Get()->SetHooks(
        std::move(session_hooks));
    g_ardia_linux_hosts_normal_windows = true;
    g_ardia_linux_window_class = &HostedPageWindowClass;
    g_ardia_linux_frame_view = &CreateLinuxHostedFrameView;
    g_ardia_linux_before_shutdown = &StopLinuxAppHost;
    g_ardia_linux_defer_quit = []() { return TheHost().DeferQuitIfAsked(); };
    g_ardia_linux_automation_window = [](const BrowserWindowInterface* browser) {
      return TheHost().IsAutomationBrowser(browser);
    };
    g_ardia_linux_tab_shown = &AppTabShownForAutoPictureInPicture;
    extension_windows_.Enable();
  }

  bool HostsBrowser(const BrowserWindowInterface* browser) const override {
    if (!browser) {
      return false;
    }
    if (core_.creating_browser() &&
        browser->GetType() == BrowserWindowInterface::TYPE_NORMAL) {
      return true;
    }
    return hosted_.contains(
        const_cast<Browser*>(static_cast<const Browser*>(browser)));
  }

  uint64_t ParentOfBrowser(const BrowserWindowInterface* browser) const override {
    auto found = browser ? hosted_.find(const_cast<Browser*>(
                               static_cast<const Browser*>(browser)))
                         : hosted_.end();
    return found == hosted_.end() ? 0 : found->second.parent;
  }

  content::WebContents* TabWithKey(const std::string& key) const override {
    return FindTab(key);
  }

  std::string KeyOfTab(int tab_id) const override {
    for (const auto& [key, contents] : core_.tabs()) {
      if (contents && AppTabObserver::TabIdOf(contents) == tab_id) {
        return key;
      }
    }
    return std::string();
  }

  std::optional<std::string> DesktopNameOf(Profile* profile) const override {
    return ardia::desktop::DesktopPrivateSessions::Get()->NameForOffer(
        profile, DesktopNameOfProfile(profile));
  }

  void EmitToApp(std::string_view topic, base::DictValue payload) override {
    Emit(topic, std::move(payload));
  }

  BrowserWindowInterface* OpenEmptyPage(uint64_t parent,
                                        Profile* profile) override {
    if (library_stopped_ || quit_committed_ || !profile || parent == 0 ||
        !attached_windows_.Contains(parent)) {
      return nullptr;
    }
    for (const auto& [browser, hosted] : hosted_) {
      if (hosted.parent == parent && hosted.profile == profile &&
          !browser->IsDeleteScheduled() &&
          browser->GetTabStripModel()->empty()) {
        return browser;
      }
    }
    return NewPage(parent, profile);
  }

  bool StartLibrary(const base::FilePath& library_path) {
    ui_task_runner_ = base::SingleThreadTaskRunner::GetCurrentDefault();
    {
      std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
      UiTaskRunnerHolder().ui_runner = ui_task_runner_;
    }

    g_ardia_linux_hosts_normal_windows = true;
    g_ardia_linux_window_class = &HostedPageWindowClass;
    g_ardia_linux_frame_view = &CreateLinuxHostedFrameView;
    g_ardia_linux_before_shutdown = &StopLinuxAppHost;
    g_ardia_linux_defer_quit = []() { return TheHost().DeferQuitIfAsked(); };
    g_ardia_linux_automation_window = [](const BrowserWindowInterface* browser) {
      return TheHost().IsAutomationBrowser(browser);
    };
    g_ardia_linux_tab_shown = &AppTabShownForAutoPictureInPicture;
    g_ardia_show_tab_for_extension = [](content::WebContents* contents,
                                        base::OnceClosure shown) {
      return TheHost().ShowTabForExtension(contents, std::move(shown));
    };
    g_ardia_keeps_window_without_tabs = [](const BrowserWindowInterface* browser) {
      return TheHost().KeepsBrowser(browser);
    };
    g_ardia_linux_present_companion = [](BrowserWindowInterface* browser,
                                         bool activate) {
      return TheHost().PresentsHostedPage(browser, activate);
    };

    if (!browser_observation_.IsObserving()) {
      browser_observation_.Observe(GlobalBrowserCollection::GetInstance());
      GlobalBrowserCollection::GetInstance()->ForEach(
          [this](BrowserWindowInterface* browser) {
            OnBrowserCreated(browser);
            return true;
          });
    }
    closing_all_browsers_subscription_ = chrome::AddClosingAllBrowsersCallback(
        base::BindRepeating(&LinuxAppHost::OnClosingAllBrowsers,
                            weak_factory_.GetWeakPtr()));

    dlerror();
    library_handle_ = dlopen(library_path.value().c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!library_handle_) {
      const char* err = dlerror();
      FailStart(std::string("Ardia's app library could not be loaded: ") +
                (err ? err : "unknown dlopen error"));
      return true;
    }

    auto start_fn = reinterpret_cast<ArdiaAppStartFunction>(
        dlsym(library_handle_, ARDIA_APP_START_SYMBOL));
    auto abi_version_fn = reinterpret_cast<ArdiaAppAbiVersionFunction>(
        dlsym(library_handle_, ARDIA_APP_ABI_VERSION_SYMBOL));
    stop_fn_ = reinterpret_cast<ArdiaAppStopFunction>(
        dlsym(library_handle_, ARDIA_APP_STOP_SYMBOL));
    failure_text_fn_ = reinterpret_cast<ArdiaAppStartFailureTextFunction>(
        dlsym(library_handle_, ARDIA_APP_START_FAILURE_TEXT_SYMBOL));

    if (!start_fn) {
      FailStart("Ardia's app library does not export " ARDIA_APP_START_SYMBOL);
      return true;
    }

    const uint32_t app_abi = abi_version_fn ? CallIntoApp(abi_version_fn) : 1u;
    const TableSelection selection =
        SelectEngineApiTable(app_abi, &V1Table(), &V2Table());
    if (!selection.table) {
      FailStart(selection.refusal);
      return true;
    }

    TheLifecycle().BeginStart(std::this_thread::get_id());
    ardia::desktop::InstallDesktopNavigationHold();
    ardia::desktop::InstallDesktopLinkToCopy(
        base::BindRepeating([](const base::DictValue& question) {
          return TheHost().AskQuestion(question);
        }));
    ac_engine_set_event_sink(&LinuxAppHost::OnEngineServiceEvent, nullptr);
    ardia::desktop::InstallDesktopExtensionInstallPrompt(base::BindRepeating(
        [](base::WeakPtr<LinuxAppHost> host, base::DictValue event) {
          if (host) {
            host->Emit("bridge", std::move(event));
          }
        },
        weak_factory_.GetWeakPtr()));
    if (IsRunningOnWayland()) {
      WaylandHooks hooks;
      hooks.after_dispatch = &LinuxAppHost::OnWaylandDispatched;
      hooks.page_focused = &LinuxAppHost::OnWaylandPageFocused;
      hooks.page_gone = &LinuxAppHost::OnWaylandPageGone;
      hooks.page_committed = &LinuxAppHost::OnWaylandPageCommitted;
      InstallWaylandHooks(hooks);
    }

    const int32_t status = CallIntoApp(start_fn, selection.table);
    if (status != ARDIA_APP_START_OK) {
      InstallWaylandHooks(WaylandHooks());
      TheLifecycle().FinishStart(false);
      fd_watches_.StopAll();
      ardia::desktop::UninstallDesktopExtensionInstallPrompt();
      ac_engine_set_event_sink(nullptr, nullptr);
      event_sink_ = nullptr;
      event_sink_context_ = nullptr;
      question_handler_ = nullptr;
      question_handler_context_ = nullptr;
      display_dispatch_ = nullptr;
      display_dispatch_context_ = nullptr;
      const char* failure_text = failure_text_fn_ ? CallIntoApp(failure_text_fn_) : nullptr;
      std::string reason =
          failure_text && *failure_text
              ? std::string(failure_text)
              : std::string("The app refused to start");
      reason += " (code " + std::to_string(status) + ").";
      FailStart(reason);
      return true;
    }

    TheLifecycle().FinishStart(true);
    WatchPageShortcuts(true);
    if (event_sink_ && ardia::LinuxOpenUrlsPending() && ui_task_runner_) {
      ui_task_runner_->PostTask(
          FROM_HERE, base::BindOnce(&LinuxAppHost::DeliverOpenUrls,
                                    weak_factory_.GetWeakPtr()));
    }
    return true;
  }

  void StopLibrary() {
    if (std::exchange(library_stopped_, true)) {
      return;
    }
    closing_all_browsers_subscription_ = {};
    WatchPageShortcuts(false);
    terminate_check_timer_.Stop();
    StopWatchingCommittedQuit();
    pending_terminate_attempt_.reset();
    quit_committed_ = true;
    const bool call_stop = TheLifecycle().BeginStop();
    fd_watches_.StopAll();
    if (call_stop && stop_fn_) {
      CallIntoApp(stop_fn_);
    }
    TheLifecycle().FinishStop();
    InstallWaylandHooks(WaylandHooks());
    page_watch_.reset();
    page_notices_.Clear();
    app_attached_pages_.clear();
    wanted_keyboard_pages_.Clear();
    ardia::desktop::UninstallDesktopExtensionInstallPrompt();
    ac_engine_set_event_sink(nullptr, nullptr);
    event_sink_ = nullptr;
    event_sink_context_ = nullptr;
    question_handler_ = nullptr;
    question_handler_context_ = nullptr;
    display_dispatch_ = nullptr;
    display_dispatch_context_ = nullptr;
    DetachAllWindows();
    StopWatchingBrowsers();
    weak_factory_.InvalidateWeakPtrs();
    keep_alive_.reset();
    g_ardia_linux_defer_quit = nullptr;
    g_ardia_linux_before_shutdown = nullptr;
    g_ardia_linux_automation_window = nullptr;
    g_ardia_linux_tab_shown = nullptr;
    g_ardia_show_tab_for_extension = nullptr;
    g_ardia_linux_present_companion = nullptr;
    ChromeDevToolsManagerDelegate::AllowBrowserToClose();
  }

  void WatchPageShortcuts(bool watch) {
    if (watch == page_shortcuts_watched_) {
      return;
    }
    aura::Env* env = aura::Env::GetInstance();
    if (!env) {
      return;
    }
    if (watch) {
      env->AddPreTargetHandler(&page_shortcuts_,
                               ui::EventTarget::Priority::kSystem);
    } else {
      env->RemovePreTargetHandler(&page_shortcuts_);
    }
    page_shortcuts_watched_ = watch;
  }

  void StopWatchingBrowsers() {
    extension_tab_wanted_.clear();
    for (auto& [id, waiting] : std::exchange(extension_tab_shows_, {})) {
      if (waiting.second) {
        std::move(waiting.second).Run();
      }
    }
    TabStripModelObserver::StopObservingAll(this);
    hosted_.clear();
    core_.ClearBrowsers();
    browser_observation_.Reset();
  }

  void SetEventSink(ArdiaEngineEventSink sink, void* context) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    event_sink_ = sink;
    event_sink_context_ = context;
    if (event_sink_ && ardia::LinuxOpenUrlsPending() && ui_task_runner_) {
      ui_task_runner_->PostTask(
          FROM_HERE, base::BindOnce(&LinuxAppHost::DeliverOpenUrls,
                                    weak_factory_.GetWeakPtr()));
    }
  }

  void SetQuestionHandler(ArdiaEngineAsk ask, void* context) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    question_handler_ = ask;
    question_handler_context_ = context;
  }

  static void OnWaylandDispatched() { TheHost().RunDisplayDispatch(); }

  static void OnWaylandPageFocused(void* page_surface) {
    TheHost().NotePage(page_surface, false);
  }

  static void OnWaylandPageGone(void* page_surface) {
    TheHost().NotePage(page_surface, true);
  }

  static void OnWaylandPageCommitted(void* page_surface, uint64_t seq) {
    TheHost().NotePageCommitted(page_surface, seq);
  }

  void NotePageCommitted(void* page_surface, uint64_t seq) {
    if (!TheLifecycle().OnUiThread() || library_stopped_) {
      return;
    }
    page_notices_.PushCommitted(
        static_cast<uint64_t>(reinterpret_cast<uintptr_t>(page_surface)), seq);
    DeliverPageNotice();
  }

  void NotePage(void* page_surface, bool gone) {
    if (!TheLifecycle().OnUiThread() || library_stopped_) {
      return;
    }
    if (gone) {
      const uint64_t page =
          static_cast<uint64_t>(reinterpret_cast<uintptr_t>(page_surface));
      app_attached_pages_.erase(page);
      wanted_keyboard_pages_.ForgetPage(page);
    }
    page_notices_.Push(
        static_cast<uint64_t>(reinterpret_cast<uintptr_t>(page_surface)), gone);
    DeliverPageNotice();
  }

  void NoteRequestedPageFocus(std::string key, uint64_t focus_generation) {
    content::WebContents* contents = FindTab(key);
    Browser* browser = contents ? BrowserOf(contents) : nullptr;
    auto hosted = browser ? hosted_.find(browser) : hosted_.end();
    if (hosted == hosted_.end() || hosted->second.shown != key ||
        hosted->second.focus_generation != focus_generation) {
      return;
    }
    NotePage(WaylandPageSurfaceOf(browser), false);
  }

  void DeliverPageNotice() {
    if (!page_watch_) {
      return;
    }
    std::optional<linux_app::PageNotice> notice = page_notices_.Pop();
    if (!notice) {
      return;
    }
    AppReply reply = std::move(*page_watch_);
    page_watch_.reset();
    reply.SendJson(PageNoticeJson(*notice));
  }

  void WatchPages(AppReply reply) {
    if (!IsRunningOnWayland()) {
      reply.SendError("pages are only watched on Wayland");
      return;
    }
    page_watch_.emplace(std::move(reply));
    DeliverPageNotice();
  }

  void RunDisplayDispatch() {
    if (!TheLifecycle().OnUiThread()) {
      LOG(ERROR) << "Ardia Linux app host: a Wayland dispatch ran off the UI "
                    "thread, so the app was not told";
      return;
    }
    if (!display_dispatch_ || !TheLifecycle().CanDeliverCallback()) {
      return;
    }
    CallIntoApp(display_dispatch_, display_dispatch_context_);
  }

  void SetDisplayDispatch(ArdiaEngineTask dispatch, void* context) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    display_dispatch_ = dispatch;
    display_dispatch_context_ = context;
  }

  const ArdiaEngineDisplay* Display() {
    if (!TheLifecycle().OnUiThread()) {
      return nullptr;
    }
    return display_info_.Get();
  }

  int32_t PostTask(uint64_t delay_microseconds,
                   ArdiaEngineTask task,
                   void* context) {
    if (!task) {
      return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
    }
    constexpr uint64_t kMaxDelayMicros =
        static_cast<uint64_t>(std::numeric_limits<int64_t>::max() / 2);
    const base::TimeDelta delay = base::Microseconds(
        static_cast<int64_t>(std::min(delay_microseconds, kMaxDelayMicros)));
    const uintptr_t raw_ctx = reinterpret_cast<uintptr_t>(context);
    return TheLifecycle().TryAdmitTask([delay, task, raw_ctx]() {
      scoped_refptr<base::SingleThreadTaskRunner> runner;
      {
        std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
        runner = UiTaskRunnerHolder().ui_runner;
      }
      if (!runner) {
        return false;
      }
      base::OnceClosure closure = base::BindOnce(
          [](ArdiaEngineTask fn, uintptr_t ctx) {
            if (TheLifecycle().CanDeliverCallback()) {
              CallIntoApp(fn, reinterpret_cast<void*>(ctx));
            }
          },
          task, raw_ctx);
      if (delay.is_zero()) {
        return runner->PostTask(FROM_HERE, std::move(closure));
      }
      return runner->PostDelayedTask(FROM_HERE, std::move(closure), delay);
    });
  }

  uint64_t WatchFd(int32_t fd,
                   uint32_t interest,
                   ArdiaEngineFdReady on_ready,
                   void* context) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback()) {
      return 0;
    }
    return fd_watches_.Watch(fd, interest, on_ready, context);
  }

  void UnwatchFd(uint64_t watch) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    fd_watches_.Unwatch(watch);
  }

  int32_t AttachWindow(const ArdiaEngineWindowSurface* surface) {
    if (!TheLifecycle().OnUiThread()) {
      return ARDIA_ENGINE_ERROR_WRONG_THREAD;
    }
    if (!TheLifecycle().CanDeliverCallback()) {
      return ARDIA_ENGINE_ERROR_STOPPING;
    }
    const ArdiaEngineDisplay* active_display = display_info_.Get();
    const int32_t status = ValidateWindowSurface(
        surface, active_display ? active_display->kind : ARDIA_ENGINE_SURFACE_NONE,
        active_display ? active_display->nativeDisplay : nullptr);
    if (status != ARDIA_ENGINE_OK) {
      return status;
    }
    if (surface->kind == ARDIA_ENGINE_SURFACE_X11 &&
        !X11WindowExists(surface->windowHandle)) {
      return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
    }
    if (surface->kind == ARDIA_ENGINE_SURFACE_WAYLAND) {
      const std::optional<linux_app::WaylandHostWindow> host =
          WaylandHostFromSurface(surface);
      if (!host) {
        return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
      }
      RememberWaylandHost(surface->windowHandle, *host);
    }
    attached_windows_.Attach(surface->windowHandle);
    return ARDIA_ENGINE_OK;
  }

  void DetachWindow(uint64_t window_handle) {
    if (!TheLifecycle().OnUiThread()) {
      return;
    }
    ardia::linux_password::HostWindowGone(window_handle);
    keyboard_wanted_.erase(window_handle);
    extension_view_browsers_.erase(window_handle);
    automation_parents_.erase(window_handle);
    CloseExtensionViewsOf(window_handle);
    for (auto& [browser, hosted] : hosted_) {
      const uint32_t page_xid = X11WindowOf(browser);
      const bool owned_by_window = hosted.parent == window_handle;
      const bool inside_window =
          page_xid != 0 && window_handle > 0 && window_handle <= 0xFFFFFFFFu &&
          X11WindowIsDescendantOf(page_xid, static_cast<uint32_t>(window_handle));
      if (!owned_by_window && !inside_window) {
        continue;
      }
      if (!hosted.shown.empty()) {
        HidePage(browser, hosted, true);
      } else if (page_xid != 0) {
        ReparentX11WindowToRoot(page_xid);
      }
      hosted.parent = 0;
      hosted.app_owned_placement = false;
      ++hosted.focus_generation;
      hosted.placement.reset();
      hosted.placement_window = 0;
    }
    wanted_keyboard_pages_.ForgetWindow(window_handle);
    ForgetWaylandHost(window_handle);
    attached_windows_.Detach(window_handle);
    extension_windows_.WindowDetached(window_handle);
  }

  void Emit(std::string_view topic, base::DictValue payload) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !event_sink_) {
      return;
    }
    std::string topic_str(topic);
    std::string json = SerializeJson(payload);
    CallIntoApp(event_sink_, event_sink_context_, topic_str.c_str(), json.c_str());
  }

  std::optional<std::string> AskQuestion(const base::DictValue& question) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !question_handler_) {
      return std::nullopt;
    }
    QuestionExchange exchange;
    return exchange.Ask(question_handler_, question_handler_context_,
                        SerializeJson(question));
  }

  const char* TestGateRefusal() {
    if (!TheLifecycle().OnUiThread()) {
      return nullptr;
    }
    static constexpr char kNoRefusal[] = "";
    static constexpr char kLinuxTestRefusal[] =
        "secure test mode is unavailable on Linux";
    const auto* cmd = base::CommandLine::ForCurrentProcess();
    if (cmd && (cmd->HasSwitch(kTestSwitch) || cmd->HasSwitch(kTraceSwitch))) {
      return kLinuxTestRefusal;
    }
    return kNoRefusal;
  }

  void HostCall(const char* verb_raw,
                const char* args_raw,
                uint64_t window_handle,
                ArdiaEngineReply reply_cb,
                void* context) {
    if (!TheLifecycle().OnUiThread()) {
      if (reply_cb) {
        scoped_refptr<base::SingleThreadTaskRunner> runner;
        {
          std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
          runner = UiTaskRunnerHolder().ui_runner;
        }
        if (runner) {
          runner->PostTask(
              FROM_HERE,
              base::BindOnce(
                  [](ArdiaEngineReply cb, uintptr_t ctx) {
                    if (TheLifecycle().CanDeliverReply(false)) {
                      CallIntoApp(cb, reinterpret_cast<void*>(ctx),
                         "{\"error\":\"wrong thread\"}");
                    }
                  },
                  reply_cb, reinterpret_cast<uintptr_t>(context)));
        }
      }
      return;
    }

    auto inline_flag = std::make_shared<bool>(true);
    AppLifecycle::ScopedInlineCall inline_scope(TheLifecycle());
    AppReply reply(reply_cb, context, inline_flag);

    std::optional<base::DictValue> args = base::JSONReader::ReadDict(
        args_raw && *args_raw ? args_raw : "{}", base::JSON_PARSE_RFC);
    if (!args) {
      reply.SendError("bad arguments");
      *inline_flag = false;
      return;
    }
    DispatchHostCall(verb_raw ? verb_raw : "", std::move(*args), window_handle,
                     std::move(reply));
    *inline_flag = false;
  }

  void EngineCall(const char* name_raw,
                  const char* profile_raw,
                  const char* args_raw,
                  ArdiaEngineReply reply_cb,
                  void* context) {
    if (!TheLifecycle().OnUiThread()) {
      if (reply_cb) {
        scoped_refptr<base::SingleThreadTaskRunner> runner;
        {
          std::lock_guard<std::mutex> lock(UiTaskRunnerHolder().mutex);
          runner = UiTaskRunnerHolder().ui_runner;
        }
        if (runner) {
          runner->PostTask(
              FROM_HERE,
              base::BindOnce(
                  [](ArdiaEngineReply cb, uintptr_t ctx) {
                    if (TheLifecycle().CanDeliverReply(false)) {
                      CallIntoApp(cb, reinterpret_cast<void*>(ctx),
                         "{\"error\":\"wrong thread\"}");
                    }
                  },
                  reply_cb, reinterpret_cast<uintptr_t>(context)));
        }
      }
      return;
    }

    auto inline_flag = std::make_shared<bool>(true);
    AppLifecycle::ScopedInlineCall inline_scope(TheLifecycle());
    auto reply = std::make_unique<AppReply>(reply_cb, context, inline_flag);
    std::string name = name_raw ? name_raw : "";
    if (name.empty()) {
      reply->SendError("unknown call");
      *inline_flag = false;
      return;
    }
    std::string profile_name = profile_raw ? profile_raw : "";
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile_name);
    if (!parsed) {
      reply->SendError("bad arguments");
      *inline_flag = false;
      return;
    }
    ardia::Secret secret_args(
        std::string(args_raw && *args_raw ? args_raw : "{}"));
    ResolveDesktopProfile(
        profile_name, false,
        base::BindOnce(&LinuxAppHost::RunEngineServiceCall,
                       weak_factory_.GetWeakPtr(), std::move(name),
                       parsed->off_the_record, std::move(secret_args),
                       std::move(reply)));
    *inline_flag = false;
  }

  bool KeepsBrowser(const BrowserWindowInterface* browser) const {
    return false;
  }

  bool PresentsHostedPage(BrowserWindowInterface* window, bool activate) {
    if (!activate || !window) {
      return false;
    }
    for (const auto& [browser, hosted] : hosted_) {
      if (browser != window) {
        continue;
      }
      content::WebContents* active =
          browser->GetTabStripModel()->GetActiveWebContents();
      const AppTabObserver* observer =
          active ? AppTabObserver::FromWebContents(active) : nullptr;
      if (observer && !observer->key().empty()) {
        const bool pip =
            PictureInPictureWindowManager::GetInstance()->GetWebContents() ==
            active;
        Emit("bridge", base::DictValue()
                           .Set("event", "activation")
                           .Set("key", observer->key())
                           .Set("reason", pip ? "pictureInPicture" : "page"));
      }
      return true;
    }
    return false;
  }

  bool IsAutomationBrowser(const BrowserWindowInterface* browser) const {
    if (!browser) {
      return false;
    }
    for (const auto& [hosted_browser, hosted] : hosted_) {
      if (hosted_browser == browser) {
        return automation_parents_.contains(hosted.parent);
      }
    }
    return false;
  }

  bool DeferQuitIfAsked() {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        quit_committed_ || !ask_before_terminating_) {
      return false;
    }
    const bool restart = RestartRequested();
    browser_shutdown::SetTryingToQuit(false);
    const uint64_t attempt = ++terminate_attempt_;
    pending_terminate_attempt_ = attempt;
    restart_attempt_ =
        restart ? std::optional<uint64_t>(attempt) : std::nullopt;
    base::DictValue request;
    request.Set("event", "menuCommand");
    request.Set("command", "terminateRequested");
    request.Set("arg", FormatDecimalUint64(attempt));
    Emit("bridge", std::move(request));
    terminate_check_timer_.Start(
        FROM_HERE, kTerminateCheckInterval,
        base::BindRepeating(&LinuxAppHost::CheckTerminateHeld,
                            weak_factory_.GetWeakPtr(), attempt));
    return true;
  }

  static bool RestartRequested() {
    PrefService* local_state =
        g_browser_process ? g_browser_process->local_state() : nullptr;
    return local_state &&
           local_state->GetBoolean(prefs::kRestartLastSessionOnShutdown);
  }

  bool HandleUnhandledKey(content::WebContents* contents,
                          const input::NativeWebKeyboardEvent& event) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !contents) {
      return false;
    }
    const char* kind = nullptr;
    switch (event.GetType()) {
      case blink::WebInputEvent::Type::kRawKeyDown:
      case blink::WebInputEvent::Type::kKeyDown:
        kind = "down";
        break;
      case blink::WebInputEvent::Type::kKeyUp:
        kind = "up";
        break;
      default:
        return false;
    }
    if (event.GetModifiers() & blink::WebInputEvent::kAltGrKey) {
      return false;
    }
    Browser* browser = BrowserOf(contents);
    auto hosted = browser ? hosted_.find(browser) : hosted_.end();
    if (hosted == hosted_.end()) {
      return false;
    }
    return AskKeyQuestion("handleKey", hosted->second.parent, contents,
                          KeyEventDict(event, kind));
  }

  LinuxDialogParent DialogParent(uint64_t asked_from) {
    base::DictValue question;
    question.Set("question", "dialogParent");
    if (asked_from != 0) {
      question.Set("window", FormatDecimalUint64(asked_from));
    }
    const std::optional<std::string> answer_json = AskQuestion(question);
    if (!answer_json) {
      return {};
    }
    const std::optional<base::DictValue> answer =
        base::JSONReader::ReadDict(*answer_json, base::JSON_PARSE_RFC);
    if (!answer) {
      return {};
    }
    const std::string* window = answer->FindString("window");
    const std::string* toplevel = answer->FindString("toplevel");
    return {
        window ? ParseDecimalUint64(*window).value_or(0) : 0,
        toplevel ? reinterpret_cast<void*>(static_cast<uintptr_t>(
                       ParseDecimalUint64(*toplevel).value_or(0)))
                 : nullptr};
  }

  bool AskKeyQuestion(const char* name,
                      uint64_t parent,
                      content::WebContents* contents,
                      base::DictValue key_event) {
    base::DictValue question;
    question.Set("question", name);
    if (parent != 0) {
      question.Set("window", FormatDecimalUint64(parent));
    }
    if (AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
        observer && !observer->key().empty()) {
      question.Set("tab", observer->key());
    }
    question.Set("event", std::move(key_event));
    const std::optional<std::string> answer_json = AskQuestion(question);
    if (!answer_json) {
      return false;
    }
    const std::optional<base::Value> answer =
        base::JSONReader::Read(*answer_json, base::JSON_PARSE_RFC);
    return answer && answer->is_bool() && answer->GetBool();
  }

  void OfferPageShortcut(ui::KeyEvent* event) {
    const bool released = event->type() == ui::EventType::kKeyReleased;
    if ((event->type() != ui::EventType::kKeyPressed && !released) ||
        hosted_.empty() || !TheLifecycle().OnUiThread() ||
        !TheLifecycle().CanDeliverCallback()) {
      return;
    }
    auto* target = static_cast<aura::Window*>(event->target());
    if (!target) {
      return;
    }
    for (auto& [browser, hosted] : hosted_) {
      if (hosted.parent == 0 || hosted.shown.empty()) {
        continue;
      }
      ui::BaseWindow* window = browser->GetWindow();
      gfx::NativeWindow native = window ? window->GetNativeWindow() : nullptr;
      if (!native || !native->Contains(target)) {
        continue;
      }
      content::WebContents* contents = FindTab(hosted.shown);
      if (!contents) {
        return;
      }
      content::WebContents* devtools =
          DevToolsWindow::GetInTabWebContents(contents, nullptr);
      const PageShortcutPress press{
          .key_code = static_cast<int>(event->key_code()),
          .control = event->IsControlDown(),
          .alt = event->IsAltDown(),
          .meta = event->IsCommandDown(),
          .shift = event->IsShiftDown(),
          .altgr = event->IsAltGrDown(),
          .released = released,
          .in_devtools = devtools && devtools->GetNativeView() &&
                         devtools->GetNativeView()->Contains(target),
      };
      if (ReportsModifierRelease(press)) {
        AskKeyQuestion("preHandleKey", hosted.parent, contents,
                       KeyEventDict(input::NativeWebKeyboardEvent(*event),
                                    "up"));
        return;
      }
      if (!AsksAppForPageShortcut(press)) {
        return;
      }
      if (AskKeyQuestion("preHandleKey", hosted.parent, contents,
                         KeyEventDict(input::NativeWebKeyboardEvent(*event),
                                      "down"))) {
        event->StopPropagation();
      }
      return;
    }
  }

  bool TakesOpenUrls() const {
    return TheLifecycle().OnUiThread() && TheLifecycle().CanDeliverCallback() &&
           (event_sink_ != nullptr || attached_windows_.Count() > 0 ||
            TheLifecycle().phase() == AppPhase::kStarting);
  }

  void DeliverOpenUrls() {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback() ||
        !event_sink_ || !ardia::LinuxOpenUrlsPending()) {
      return;
    }
    std::vector<ardia::linux_open_urls::WindowAsk> windows =
        ardia::TakeLinuxWindowRequests();
    for (auto& batch : ardia::TakeLinuxOpenUrls()) {
      base::ListValue urls;
      for (auto& url : batch.urls) urls.Append(std::move(url));
      base::DictValue payload;
      payload.Set("event", "openUrls");
      if (batch.activation.background) payload.Set("focus", false);
      if (!batch.activation.token.empty()) payload.Set("activationToken", std::move(batch.activation.token));
      payload.Set("urls", std::move(urls));
      Emit("bridge", std::move(payload));
    }
    for (ardia::linux_open_urls::WindowAsk& window : windows) {
      base::ListValue window_urls;
      for (std::string& url : window.urls) {
        window_urls.Append(std::move(url));
      }
      base::DictValue payload;
      payload.Set("event", "openWindow");
      payload.Set("private", window.private_window);
      if (window.activation.background) payload.Set("focus", false);
      if (!window.activation.token.empty()) {
        payload.Set("activationToken", std::move(window.activation.token));
      }
      payload.Set("urls", std::move(window_urls));
      Emit("bridge", std::move(payload));
    }
  }

  DesktopTabObserverDelegate ObserverDelegate() {
    DesktopTabObserverDelegate delegate;
    delegate.send = base::BindRepeating(&LinuxAppHost::Emit,
                                        base::Unretained(this));
    delegate.tab_destroyed = base::BindRepeating(&LinuxAppHost::TabDestroyed,
                                                 base::Unretained(this));
    delegate.delete_closed_tab = base::BindRepeating(
        &LinuxAppHost::DeleteClosedTab, base::Unretained(this));
    return delegate;
  }

  void TabDestroyed(DesktopTabObserver* observer) {
    core_.TabDestroyed(observer);
  }

  void DeleteClosedTab(content::WebContents* contents) {
    core_.DeleteClosedTab(contents);
  }

  void ForgetProfile(Profile* profile) {
    profile_names_.erase(profile);
  }

 private:
  struct HostedBrowser {
    uint64_t parent = 0;
    raw_ptr<Profile> profile = nullptr;
    std::string profile_name;
    std::string owner_key;
    std::string shown;
    FrameRect place;
    bool app_owned_placement = false;
    bool page_compositor_paused = false;
    bool shaped = false;
    uint64_t placement_window = 0;
    std::optional<PagePlacement> placement;
    uint64_t placement_seq = 0;
    uint64_t focus_generation = 0;
  };

  struct HostedExtensionView {
    std::unique_ptr<AppExtensionView> view;
    uint64_t parent = 0;
    bool attached = false;
  };

  static void ServiceReplyTrampoline(void* context, const char* json) {
    std::unique_ptr<AppReply> reply(static_cast<AppReply*>(context));
    if (reply) {
      std::string payload(json ? json : "{}");
      reply->SendSecretJson(ardia::Secret(std::move(payload)));
    }
  }

  static void OnEngineServiceEvent(void*, const char* topic, const char* json) {
    if (!TheLifecycle().OnUiThread() || !TheLifecycle().CanDeliverCallback()) {
      return;
    }
    std::optional<base::DictValue> payload =
        base::JSONReader::ReadDict(json ? json : "{}", base::JSON_PARSE_RFC);
    if (!payload) {
      return;
    }
    if (const std::string* directory = payload->FindString("profile")) {
      payload->Set("profile",
                   DesktopNameOfProfilePath(base::FilePath(*directory)));
    }
    base::DictValue event;
    event.Set("topic", topic ? topic : "");
    event.Set("payload", std::move(*payload));
    TheHost().Emit("engine", std::move(event));
  }

  static const ArdiaEngineApi& V1Table() {
    static const ArdiaEngineApi kV1 = {
        1u,
        ARDIA_ENGINE_API_V1_SIZE,
        &ApiSetEventSink,
        &ApiHostCall,
        &ApiEngineCall,
        &ApiTestGateRefusal,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
    };
    return kV1;
  }

  static const ArdiaEngineApi& V2Table() {
    static const ArdiaEngineApi kV2 = {
        ARDIA_ENGINE_API_VERSION,
        static_cast<uint32_t>(sizeof(ArdiaEngineApi)),
        &ApiSetEventSink,
        &ApiHostCall,
        &ApiEngineCall,
        &ApiTestGateRefusal,
        &ApiPostTask,
        &ApiWatchFd,
        &ApiUnwatchFd,
        &ApiDisplay,
        &ApiAttachWindow,
        &ApiDetachWindow,
        &ApiSetQuestionHandler,
        &ApiSetDisplayDispatch,
    };
    return kV2;
  }

  static void ARDIA_CALL ApiSetEventSink(ArdiaEngineEventSink sink, void* ctx) {
    TheHost().SetEventSink(sink, ctx);
  }
  static void ARDIA_CALL ApiHostCall(const char* verb,
                                     const char* args,
                                     uint64_t window,
                                     ArdiaEngineReply reply,
                                     void* ctx) {
    TheHost().HostCall(verb, args, window, reply, ctx);
  }
  static void ARDIA_CALL ApiEngineCall(const char* name,
                                       const char* profile,
                                       const char* args,
                                       ArdiaEngineReply reply,
                                       void* ctx) {
    TheHost().EngineCall(name, profile, args, reply, ctx);
  }
  static const char* ARDIA_CALL ApiTestGateRefusal() {
    return TheHost().TestGateRefusal();
  }
  static int32_t ARDIA_CALL ApiPostTask(uint64_t delay_micros,
                                        ArdiaEngineTask task,
                                        void* ctx) {
    return TheHost().PostTask(delay_micros, task, ctx);
  }
  static uint64_t ARDIA_CALL ApiWatchFd(int32_t fd,
                                        uint32_t interest,
                                        ArdiaEngineFdReady on_ready,
                                        void* ctx) {
    return TheHost().WatchFd(fd, interest, on_ready, ctx);
  }
  static void ARDIA_CALL ApiUnwatchFd(uint64_t watch) {
    TheHost().UnwatchFd(watch);
  }
  static const ArdiaEngineDisplay* ARDIA_CALL ApiDisplay() {
    return TheHost().Display();
  }
  static int32_t ARDIA_CALL ApiAttachWindow(
      const ArdiaEngineWindowSurface* surface) {
    return TheHost().AttachWindow(surface);
  }
  static void ARDIA_CALL ApiDetachWindow(uint64_t window) {
    TheHost().DetachWindow(window);
  }
  static void ARDIA_CALL ApiSetQuestionHandler(ArdiaEngineAsk ask, void* ctx) {
    TheHost().SetQuestionHandler(ask, ctx);
  }
  static void ARDIA_CALL ApiSetDisplayDispatch(ArdiaEngineTask dispatch,
                                               void* ctx) {
    TheHost().SetDisplayDispatch(dispatch, ctx);
  }

  void FailStart(const std::string& reason) {
    LOG(ERROR) << "Ardia Linux app host: " << reason;
    terminate_check_timer_.Stop();
    StopWatchingCommittedQuit();
    pending_terminate_attempt_.reset();
    quit_committed_ = true;
    TheLifecycle().FinishStop();
    ardia::desktop::UninstallDesktopExtensionInstallPrompt();
    DetachAllWindows();
    StopWatchingBrowsers();
    weak_factory_.InvalidateWeakPtrs();
    keep_alive_.reset();
    g_ardia_linux_defer_quit = nullptr;
    g_ardia_linux_before_shutdown = nullptr;
    g_ardia_linux_automation_window = nullptr;
    g_ardia_linux_tab_shown = nullptr;
    g_ardia_show_tab_for_extension = nullptr;
    g_ardia_linux_present_companion = nullptr;
    ChromeDevToolsManagerDelegate::AllowBrowserToClose();
    if (!ui_task_runner_) {
      return;
    }
    if (PrepareX11Relaunch()) {
      ui_task_runner_->PostTask(FROM_HERE,
                                base::BindOnce(&chrome::AttemptRestart));
      return;
    }
    ui_task_runner_->PostTask(
        FROM_HERE, base::BindOnce(&chrome::CloseAllBrowsersAndQuit));
  }

  static bool PrepareX11Relaunch() {
    base::CommandLine* command_line = base::CommandLine::ForCurrentProcess();
    const std::string display =
        base::Environment::Create()->GetVar("DISPLAY").value_or("");
    if (!IsRunningOnWayland() || display.empty() ||
        command_line->HasSwitch(kWaylandFellBackSwitch)) {
      return false;
    }
    LOG(ERROR) << "Ardia Linux app host: starting again on X11 (XWayland)";
    command_line->RemoveSwitch("ozone-platform");
    command_line->RemoveSwitch(kSharedWaylandDisplaySwitch);
    command_line->AppendSwitchASCII("ozone-platform", "x11");
    command_line->AppendSwitch(kWaylandFellBackSwitch);
    return true;
  }

  void OnClosingAllBrowsers(bool closing) {
    if (closing) {
      return;
    }
    const bool cancelled_committed_quit = std::exchange(quit_committed_, false);
    StopWatchingCommittedQuit();
    if (!keep_alive_ &&
        (TheLifecycle().phase() == AppPhase::kRunning ||
         TheLifecycle().phase() == AppPhase::kStarting)) {
      keep_alive_ = std::make_unique<ScopedKeepAlive>(
          KeepAliveOrigin::APP_CONTROLLER, KeepAliveRestartOption::DISABLED);
    }
    if (cancelled_committed_quit) {
      EmitQuitCancelled();
    }
  }

  void EmitQuitCancelled() {
    base::DictValue cancelled;
    cancelled.Set("event", "quitCancelled");
    Emit("bridge", std::move(cancelled));
  }

  void CheckTerminateHeld(uint64_t attempt) {
    if (!pending_terminate_attempt_ || *pending_terminate_attempt_ != attempt) {
      terminate_check_timer_.Stop();
      return;
    }
    base::DictValue question;
    question.Set("question", "holdsTerminate");
    const std::optional<std::string> answer_json = AskQuestion(question);
    if (!pending_terminate_attempt_ || *pending_terminate_attempt_ != attempt) {
      terminate_check_timer_.Stop();
      return;
    }
    bool held = false;
    if (answer_json) {
      std::optional<base::Value> parsed =
          base::JSONReader::Read(*answer_json, base::JSON_PARSE_RFC);
      held = parsed && parsed->is_bool() && parsed->GetBool();
    }
    if (held) {
      return;
    }
    terminate_check_timer_.Stop();
    pending_terminate_attempt_.reset();
    base::DictValue unanswered;
    unanswered.Set("event", "menuCommand");
    unanswered.Set("command", "terminateUnanswered");
    unanswered.Set("arg", FormatDecimalUint64(attempt));
    Emit("bridge", std::move(unanswered));
    chrome::OnClosingAllBrowsers(false);
  }

  void CommitQuit(bool restart) {
    restart_attempt_.reset();
    terminate_check_timer_.Stop();
    pending_terminate_attempt_.reset();
    quit_committed_ = true;
    base::DictValue will_shut_down;
    will_shut_down.Set("event", "willShutDown");
    Emit("bridge", std::move(will_shut_down));
    ChromeDevToolsManagerDelegate::AllowBrowserToClose();
    if (!ui_task_runner_) {
      keep_alive_.reset();
      return;
    }
    ui_task_runner_->PostTask(
        FROM_HERE, base::BindOnce(&LinuxAppHost::ReleaseKeepAliveForQuit,
                                  weak_factory_.GetWeakPtr()));
    ui_task_runner_->PostTask(
        FROM_HERE, base::BindOnce(restart ? &chrome::AttemptRestart
                                          : &chrome::CloseAllBrowsersAndQuit));
    WatchCommittedQuit(restart);
  }

  void ReleaseKeepAliveForQuit() { keep_alive_.reset(); }

  void WatchCommittedQuit(bool restart) {
    committed_quit_restarts_ = restart;
    committed_quit_checked_ = base::TimeTicks::Now();
    committed_quit_watch_ = std::make_unique<ardia::desktop::CommittedQuitWatch>();
    committed_quit_stall_.Commit(
        committed_quit_watch_->Read(ardia::LinuxQuitAsksAboutDownloads()));
    committed_quit_timer_.Start(
        FROM_HERE,
        base::Milliseconds(ardia::desktop::kCommittedQuitStallCheckMs),
        base::BindRepeating(&LinuxAppHost::CheckCommittedQuit,
                            weak_factory_.GetWeakPtr()));
  }

  void CheckCommittedQuit() {
    const base::TimeTicks now = base::TimeTicks::Now();
    const int64_t elapsed_ms =
        (now - std::exchange(committed_quit_checked_, now)).InMilliseconds();
    if (!committed_quit_watch_ ||
        !committed_quit_stall_.Advance(
            elapsed_ms,
            committed_quit_watch_->Read(ardia::LinuxQuitAsksAboutDownloads()))) {
      return;
    }
    committed_quit_timer_.Stop();
    committed_quit_watch_.reset();
    LOG(ERROR) << "Ardia Linux app host: the committed quit made no progress "
                  "for "
               << ardia::desktop::kCommittedQuitStallLimitMs
               << " ms with no dialog waiting; closing without unload handlers";
    if (committed_quit_restarts_) {
      chrome::RelaunchIgnoreUnloadHandlers();
    } else {
      chrome::ExitIgnoreUnloadHandlers();
    }
  }

  void StopWatchingCommittedQuit() {
    committed_quit_timer_.Stop();
    committed_quit_stall_.Stop();
    committed_quit_watch_.reset();
  }

  void RunEngineServiceCall(std::string name,
                            bool off_the_record,
                            ardia::Secret args,
                            std::unique_ptr<AppReply> reply,
                            Profile* profile) {
    auto pending =
        std::make_shared<std::unique_ptr<AppReply>>(std::move(reply));
    ardia::desktop::RunEngineServiceCall(
        name, off_the_record, std::move(args), profile,
        base::BindOnce(
            [](std::shared_ptr<std::unique_ptr<AppReply>> pending,
               std::string_view service, const std::string& directory,
               const std::string& arguments) {
              const std::string name(service);
              std::unique_ptr<AppReply> reply = std::move(*pending);
              ac_engine_call(name.c_str(), directory.c_str(),
                             arguments.c_str(),
                             &LinuxAppHost::ServiceReplyTrampoline,
                             reply.release());
            },
            pending),
        base::BindOnce(
            [](std::shared_ptr<std::unique_ptr<AppReply>> pending,
               std::string_view message) {
              if (*pending) {
                (*pending)->SendError(message);
                pending->reset();
              }
            },
            pending));
  }

  void DetachAllWindows() {
    const std::set<uint64_t> windows = attached_windows_.Snapshot();
    for (uint64_t handle : windows) {
      DetachWindow(handle);
    }
    for (auto& [browser, hosted] : hosted_) {
      const uint32_t page_xid = X11WindowOf(browser);
      if (page_xid != 0) {
        ReparentX11WindowToRoot(page_xid);
      }
    }
    attached_windows_.Clear();
    automation_parents_.clear();
  }

  content::WebContents* FindTab(const std::string& key) const {
    return core_.FindTab(key);
  }

  Browser* BrowserOf(content::WebContents* contents) const {
    return ardia::desktop::DesktopHostCore::BrowserOf(contents);
  }

  const std::string& ExtensionTabWanted(const HostedBrowser& hosted) const {
    auto latest = extension_tab_wanted_.find(hosted.parent);
    auto pending = latest == extension_tab_wanted_.end()
                       ? extension_tab_shows_.end()
                       : extension_tab_shows_.find(latest->second);
    return pending == extension_tab_shows_.end() ? hosted.shown
                                                 : pending->second.first;
  }

  bool ShowTabForExtension(content::WebContents* contents,
                           base::OnceClosure shown) {
    AppTabObserver* observer =
        contents ? AppTabObserver::FromWebContents(contents) : nullptr;
    Browser* browser = contents ? BrowserOf(contents) : nullptr;
    auto found = browser ? hosted_.find(browser) : hosted_.end();
    if (!observer || observer->key().empty() || found == hosted_.end() ||
        !ui_task_runner_) {
      return false;
    }
    const std::string key = observer->key();
    const bool pending = ExtensionTabWanted(found->second) == key;
    if (pending && found->second.shown == key) {
      return false;
    }
    const uint64_t id = ++last_extension_tab_show_;
    extension_tab_shows_.emplace(id, std::make_pair(key, std::move(shown)));
    extension_tab_wanted_[found->second.parent] = id;
    if (!pending) {
      Emit("bridge", base::DictValue()
                         .Set("event", "activation")
                         .Set("key", key)
                         .Set("reason", "extension"));
    }
    ui_task_runner_->PostDelayedTask(
        FROM_HERE,
        base::BindOnce(&LinuxAppHost::ExpireExtensionTabShow,
                       weak_factory_.GetWeakPtr(), id),
        base::Seconds(1));
    return true;
  }

  void ExpireExtensionTabShow(uint64_t id) {
    auto found = extension_tab_shows_.find(id);
    if (found == extension_tab_shows_.end()) {
      return;
    }
    base::OnceClosure shown = std::move(found->second.second);
    extension_tab_shows_.erase(found);
    if (shown) {
      std::move(shown).Run();
    }
  }

  void FinishExtensionTabShows(const std::string& key) {
    std::vector<base::OnceClosure> waiting;
    for (auto it = extension_tab_shows_.begin();
         it != extension_tab_shows_.end();) {
      if (it->second.first == key) {
        waiting.push_back(std::move(it->second.second));
        it = extension_tab_shows_.erase(it);
      } else {
        ++it;
      }
    }
    for (base::OnceClosure& shown : waiting) {
      if (shown) {
        std::move(shown).Run();
      }
    }
  }

  Browser* OwnerOf(const TabStripModel* model) const {
    for (const auto& [browser, hosted] : hosted_) {
      if (browser->GetTabStripModel() == model) {
        return browser;
      }
    }
    return core_.ForeignOwnerOf(model);
  }

  std::optional<int> ParseOfferId(const std::string& adopt) const {
    return ardia::desktop::DesktopHostCore::ParseOfferId(adopt);
  }

  content::WebContents* FindOffered(const std::string& adopt) const {
    return core_.FindOfferedInOffers(adopt);
  }

  Browser* NewPage(uint64_t parent, Profile* profile) {
    if (PrefService* prefs = profile->GetPrefs()) {
      if (prefs->FindPreference("helium.browser.rounded_frame")) {
        prefs->SetBoolean("helium.browser.rounded_frame", false);
      }
    }
    Browser* browser = core_.CreateHostedBrowser(profile, this);
    if (!browser) {
      return nullptr;
    }
    HostedBrowser hosted;
    hosted.parent = parent;
    hosted.profile = profile;
    hosted_[browser] = hosted;
    extension_windows_.Hosted(browser);
    ParkBrowser(browser);
    return browser;
  }

  void ParkBrowser(Browser* browser) {
    const uint32_t xid = X11WindowOf(browser);
    if (xid != 0) {
      ParkX11PageWindow(xid);
    }
  }

  bool MoveTab(content::WebContents* contents, Browser* from, Browser* target) {
    return core_.MoveTab(
        contents, from, target,
        base::BindOnce(
            [](LinuxAppHost* host, Browser* source, content::WebContents* tab) {
              auto found = host->hosted_.find(source);
              AppTabObserver* observer = AppTabObserver::FromWebContents(tab);
              if (found != host->hosted_.end() && observer &&
                  found->second.shown == observer->key()) {
                host->HidePage(source, found->second, false);
              }
            },
            base::Unretained(this), base::Unretained(from),
            base::Unretained(contents)));
  }

  bool StaysWhereOpened(content::WebContents* contents, uint64_t parent) {
    Browser* browser = BrowserOf(contents);
    auto found = browser ? hosted_.find(browser) : hosted_.end();
    if (found == hosted_.end() || found->second.parent != parent ||
        found->second.profile !=
            Profile::FromBrowserContext(contents->GetBrowserContext())) {
      return false;
    }
    TabStripModel* model = browser->GetTabStripModel();
    const int index = model->GetIndexOfWebContents(contents);
    return index != TabStripModel::kNoTab && !model->GetOpenerOfTabAt(index) &&
           !contents->GetFirstWebContentsInLiveOriginalOpenerChain();
  }

  bool PlaceTabInParent(content::WebContents* contents,
                        uint64_t parent,
                        const std::string& key) {
    Profile* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
    Browser* from = BrowserOf(contents);
    if (!from) {
      return false;
    }
    auto current = hosted_.find(from);
    const AppTabObserver* bound = AppTabObserver::FromWebContents(contents);
    if (current != hosted_.end() && current->second.profile == profile &&
        current->second.parent == parent &&
        (current->second.owner_key == key || (bound && bound->key() == key))) {
      return true;
    }
    const bool owns_browser = current != hosted_.end() &&
                              current->second.profile == profile &&
                              current->second.owner_key == key;
    if (owns_browser && from->GetTabStripModel()->count() == 1) {
      if (!current->second.shown.empty() &&
          !current->second.app_owned_placement) {
        HidePage(from, current->second, true);
      } else if (current->second.parent != 0) {
        auto wanted = keyboard_wanted_.find(current->second.parent);
        if (wanted != keyboard_wanted_.end() && wanted->second == key) {
          keyboard_wanted_.erase(wanted);
        }
      }
      current->second.parent = parent;
      extension_windows_.MembershipChanged();
      return true;
    }
    const std::string source_profile_name =
        bound && !bound->profile_name().empty()
            ? bound->profile_name()
            : (current != hosted_.end() ? current->second.profile_name
                                        : std::string());
    Browser* target = NewPage(parent, profile);
    if (!target) {
      return false;
    }
    if (!MoveTab(contents, from, target)) {
      hosted_.erase(target);
      target->GetWindow()->Close();
      return false;
    }
    if (owns_browser) {
      auto left = hosted_.find(from);
      if (left != hosted_.end() && left->second.owner_key == key) {
        left->second.owner_key.clear();
      }
    }
    if (!source_profile_name.empty()) {
      hosted_[target].profile_name = source_profile_name;
    }
    hosted_[target].owner_key = key;
    return true;
  }

  void ApplyPageHoles(Browser* browser,
                      HostedBrowser& hosted,
                      const base::DictValue& args) {
    std::optional<std::vector<PageShapeRect>> shape;
    const std::optional<double> width = args.FindDouble("width");
    const std::optional<double> height = args.FindDouble("height");
    if (StringArg(args, "unit") == "px" && width && height) {
      shape = PageShapeFor(
          PageFramePx{args.FindDouble("x").value_or(0.0),
                      args.FindDouble("y").value_or(0.0), *width, *height},
          PageHoleCutsOf(args.FindList("holes")),
          DeviceScaleForBrowser(browser));
    }
    if (!shape && !hosted.shaped) {
      return;
    }
    ui::BaseWindow* window = browser->GetWindow();
    views::Widget* widget =
        window ? views::Widget::GetWidgetForNativeWindow(window->GetNativeWindow())
               : nullptr;
    if (!widget) {
      return;
    }
    if (!shape) {
      widget->SetShape(nullptr);
      ClearX11WindowShape(X11WindowOf(browser));
      hosted.shaped = false;
      return;
    }
    auto rects = std::make_unique<views::Widget::ShapeRects>();
    rects->reserve(shape->size());
    for (const PageShapeRect& rect : *shape) {
      rects->emplace_back(rect.x, rect.y, rect.width, rect.height);
    }
    widget->SetShape(std::move(rects));
    hosted.shaped = true;
  }

  static ui::Compositor* PageCompositor(Browser* browser) {
    ui::BaseWindow* window = browser->GetWindow();
    views::Widget* widget =
        window ? views::Widget::GetWidgetForNativeWindow(window->GetNativeWindow())
               : nullptr;
    return widget ? widget->GetCompositor() : nullptr;
  }

  void NoteShownTabLeft(Browser* browser, content::WebContents* shown) {
    extension_windows_.TabHidden(shown);
    NoteTabShownByHost(shown, false);
    shown->UpdateWebContentsVisibility(content::Visibility::HIDDEN);
    performance_manager::PageLiveStateDecorator::SetIsActiveTab(shown, false);
    if (ExclusiveAccessManager* manager = ExclusiveAccessManager::From(browser)) {
      manager->OnTabDeactivated(shown);
    }
  }

  static void ReleaseBrowserCapture(Browser* browser) {
    ui::BaseWindow* window = browser ? browser->GetWindow() : nullptr;
    aura::Window* native = window ? window->GetNativeWindow() : nullptr;
    aura::Window* root = native ? native->GetRootWindow() : nullptr;
    aura::client::CaptureClient* capture_client =
        root ? aura::client::GetCaptureClient(root) : nullptr;
    if (!capture_client) {
      return;
    }
    aura::Window* capture = capture_client->GetCaptureWindow();
    if (capture && root->Contains(capture)) {
      capture_client->ReleaseCapture(capture);
    }
  }

  void HidePage(Browser* browser, HostedBrowser& hosted, bool reparent_to_root) {
    ReleaseBrowserCapture(browser);
    if (hosted.parent != 0) {
      auto wanted = keyboard_wanted_.find(hosted.parent);
      if (wanted != keyboard_wanted_.end() && wanted->second == hosted.shown) {
        keyboard_wanted_.erase(wanted);
      }
    }
    if (content::WebContents* shown = FindTab(hosted.shown)) {
      if (IsRunningOnWayland() && hosted.app_owned_placement && !reparent_to_root) {
        if (auto* compositor = PageCompositor(browser);
            compositor && compositor->IsVisible()) {
          hosted.page_compositor_paused = true;
          compositor->SetVisible(false);
        }
      }
      NoteShownTabLeft(browser, shown);
    }
    hosted.shown.clear();
    ++hosted.focus_generation;
    if (IsRunningOnWayland()) {
      HideWaylandPage(browser, !hosted.app_owned_placement || reparent_to_root);
      return;
    }
    const uint32_t xid = X11WindowOf(browser);
    if (xid != 0 && (!hosted.app_owned_placement || reparent_to_root)) {
      HideX11PageWindow(xid, reparent_to_root);
    }
  }

  bool PlacePage(uint32_t page_xid,
                 uint64_t parent,
                 const FrameRect& rect,
                 Browser* browser,
                 bool size_from_frame = true) {
    if (parent == 0) {
      return false;
    }
    if (IsRunningOnWayland()) {
      return ShowWaylandPageInParent(browser, parent, rect.x, rect.y,
                                     rect.width, rect.height,
                                     DeviceScaleForBrowser(browser),
                                     size_from_frame);
    }
    return parent <= 0xFFFFFFFFu &&
           ShowX11PageInParent(page_xid, static_cast<uint32_t>(parent), rect.x,
                               rect.y, rect.width, rect.height, browser);
  }

  void CreateTab(base::DictValue args, uint64_t parent, AppReply reply) {
    const std::string key = StringArg(args, "key");
    const std::string container = StringArg(args, "container");
    const bool names_partition = args.Find("container") != nullptr;
    const std::string profile_name = StringArg(args, "profile");
    if (key.empty()) {
      reply.SendError("missing key");
      return;
    }
    if (parent != 0 && !attached_windows_.Contains(parent)) {
      reply.SendError("the window closed");
      return;
    }
    const std::string adopt = StringArg(args, "adopt");
    const auto belongs_to_request = [&](content::WebContents* contents) {
      return !names_partition ||
             InPartition(contents, container);
    };
    if (!adopt.empty()) {
      const std::optional<int> adopt_id = ParseOfferId(adopt);
      if (!adopt_id) {
        reply.SendError("no such offered tab");
        return;
      }
      if (content::WebContents* existing = FindTab(key)) {
        if (AppTabObserver::TabIdOf(existing) != *adopt_id) {
          reply.SendError("tab key already in use");
          return;
        }
        if (!belongs_to_request(existing)) {
          reply.SendError("the tab belongs to another container");
          return;
        }
        if (!PlaceTabInParent(existing, parent, key)) {
          reply.SendError("the tab could not move");
          return;
        }
        base::DictValue result;
        result.Set("tab", AppTabObserver::TabIdOf(existing));
        reply.SendDict(std::move(result));
        return;
      }
      content::WebContents* offered = FindOffered(adopt);
      if (!offered) {
        reply.SendError("no such offered tab");
        return;
      }
      if (!belongs_to_request(offered)) {
        reply.SendError("the offered tab belongs to another container");
        return;
      }
      const std::string offered_profile = core_.OfferProfileName(*adopt_id);
      if (!StaysWhereOpened(offered, parent) &&
          !PlaceTabInParent(offered, parent, key)) {
        reply.SendError("the offered tab could not move");
        return;
      }
      if (!offered_profile.empty()) {
        if (Browser* browser = BrowserOf(offered)) {
          if (auto found = hosted_.find(browser);
              found != hosted_.end() && found->second.profile_name.empty()) {
            found->second.profile_name = offered_profile;
          }
        }
      }
      core_.EraseOffer(*adopt_id);
      core_.SetTab(key, offered);
      extension_windows_.KeyBound(key);
      AppTabObserver* observer = AppTabObserver::Attach(offered, key, ObserverDelegate());
      if (!offered_profile.empty()) {
        observer->set_profile_name(offered_profile);
      }
      observer->NoteNavigation();
      base::DictValue result;
      result.Set("tab", AppTabObserver::TabIdOf(offered));
      reply.SendDict(std::move(result));
      return;
    }
    if (content::WebContents* existing = FindTab(key)) {
      if (!belongs_to_request(existing)) {
        reply.SendError("the tab belongs to another container");
        return;
      }
      if (!PlaceTabInParent(existing, parent, key)) {
        reply.SendError("the tab could not move");
        return;
      }
      base::DictValue result;
      result.Set("tab", AppTabObserver::TabIdOf(existing));
      reply.SendDict(std::move(result));
      return;
    }
    const std::string url = StringArg(args, "url");
    ResolveDesktopProfile(
        profile_name, true,
        base::BindOnce(&LinuxAppHost::FinishCreateTab, weak_factory_.GetWeakPtr(),
                       key, url, profile_name, container, names_partition, parent,
                       std::move(reply)));
  }

  static bool InPartition(content::WebContents* contents,
                          const std::string& container) {
    return contents &&
           ardia::IsInRequestedPartition(
               Profile::FromBrowserContext(contents->GetBrowserContext()),
               container, contents);
  }

  void CloseNewPage(Browser* browser) {
    hosted_.erase(browser);
    browser->GetWindow()->Close();
  }

  void FinishCreateTab(std::string key,
                       std::string url,
                       std::string profile_name,
                       std::string container,
                       bool names_partition,
                       uint64_t parent,
                       AppReply reply,
                       Profile* profile) {
    if (library_stopped_ || quit_committed_) {
      reply.SendError("Ardia is quitting");
      return;
    }
    if (!profile) {
      reply.SendError("profile not loaded");
      return;
    }
    if (parent != 0 && !attached_windows_.Contains(parent)) {
      reply.SendError("the window closed");
      return;
    }
    profile_names_[profile] = profile_name;
    if (content::WebContents* existing = FindTab(key)) {
      if (names_partition && !InPartition(existing, container)) {
        reply.SendError("the tab belongs to another container");
        return;
      }
      if (!PlaceTabInParent(existing, parent, key)) {
        reply.SendError("the tab could not move");
        return;
      }
      base::DictValue result;
      result.Set("tab", AppTabObserver::TabIdOf(existing));
      reply.SendDict(std::move(result));
      return;
    }
    Browser* browser = NewPage(parent, profile);
    if (!browser) {
      reply.SendError("no browser for this profile");
      return;
    }
    std::string error;
    content::WebContents* contents = core_.OpenNewTab(
        browser, key, url, container,
        base::BindOnce(
            [](LinuxAppHost* host, content::WebContents* tab,
               std::string tab_key) {
              return AppTabObserver::Attach(tab, std::move(tab_key),
                                            host->ObserverDelegate());
            },
            base::Unretained(this)),
        &error);
    if (!contents) {
      CloseNewPage(browser);
      reply.SendError(error.empty() ? "the tab did not open" : error);
      return;
    }
    if (AppTabObserver* observer = AppTabObserver::FromWebContents(contents)) {
      observer->set_profile_name(profile_name);
    }
    hosted_[browser].profile_name = profile_name;
    hosted_[browser].owner_key = key;
    extension_windows_.KeyBound(key);
    base::DictValue result;
    result.Set("tab", AppTabObserver::TabIdOf(contents));
    reply.SendDict(std::move(result));
  }

  base::DictValue ShowTab(const base::DictValue& args, uint64_t parent) {
    const std::string key = StringArg(args, "key");
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      return ErrorDict("no such tab");
    }
    Browser* browser = BrowserOf(contents);
    auto found = browser ? hosted_.find(browser) : hosted_.end();
    if (found == hosted_.end()) {
      return ErrorDict("the tab is not in a hosted window");
    }
    if (!args.FindBool("visible").value_or(true)) {
      if (found->second.shown == key) {
        HidePage(browser, found->second, false);
        NoteAppTabLeftForAutoPictureInPicture(contents);
      }
      return OkDict();
    }
    if (parent == 0 || (!IsRunningOnWayland() && parent > 0xFFFFFFFFu)) {
      return ErrorDict("no window");
    }
    HostedBrowser& hosted = found->second;
    const uint32_t page_xid = X11WindowOf(browser);
    if (page_xid == 0) {
      return ErrorDict("the browser has no window");
    }
    TabStripModel* model = browser->GetTabStripModel();
    const int index = model->GetIndexOfWebContents(contents);
    if (index != TabStripModel::kNoTab && index != model->active_index()) {
      model->ActivateTabAt(index);
    }
    const bool has_frame = args.FindDouble("width").has_value() &&
                           args.FindDouble("height").has_value();
    if (IsRunningOnWayland() && !AppAttachedPage(browser, parent)) {
      return ErrorDict("the page is waiting for the app to attach it");
    }
    if (!has_frame && IsRunningOnWayland() &&
        !WaylandPageAttachedTo(browser, parent)) {
      const bool reattached =
          hosted.place.width > 0 && hosted.place.height > 0 &&
          PlacePage(page_xid, parent, hosted.place, browser,
                    !hosted.app_owned_placement);
      if (!reattached) {
        return ErrorDict("the page has no frame to show in this window");
      }
    }
    std::optional<FrameRect> placed_rect;
    if (has_frame && (!hosted.app_owned_placement || IsRunningOnWayland())) {
      const bool unit_is_px = StringArg(args, "unit") == "px";
      const double scale = DeviceScaleForBrowser(browser);
      const std::optional<FrameRect> rect = ScaleFrameRect(
          args.FindDouble("x").value_or(0.0),
          args.FindDouble("y").value_or(0.0),
          args.FindDouble("width").value_or(0.0),
          args.FindDouble("height").value_or(0.0), unit_is_px, scale);
      if (!rect) {
        return ErrorDict("bad arguments");
      }
      if (!PlacePage(page_xid, parent, *rect, browser,
                     !hosted.app_owned_placement)) {
        if (!hosted.shown.empty()) {
          const bool restored =
              hosted.place.width > 0 && hosted.place.height > 0 &&
              PlacePage(page_xid, hosted.parent, hosted.place, browser,
                        !hosted.app_owned_placement);
          if (!restored) {
            HidePage(browser, hosted, false);
          }
        }
        return ErrorDict("could not place the page window");
      }
      placed_rect = *rect;
    }
    hosted.parent = parent;
    if (placed_rect) {
      hosted.place = *placed_rect;
    }
    if (ui::BaseWindow* window = browser->GetWindow();
        window && !window->IsVisible()) {
      window->ShowInactive();
    }
    ApplyPageHoles(browser, hosted, args);
    if (IsRunningOnWayland()) {
      ApplyPlacement(browser, hosted, parent);
      if (wanted_keyboard_pages_.Wants(
              parent, static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
                          WaylandPageSurfaceOf(browser))))) {
        SetWaylandPageKeyboard(browser, true);
      }
    }
    if (!hosted.shown.empty() && hosted.shown != key) {
      content::WebContents* previous = FindTab(hosted.shown);
      if (previous && previous != contents && BrowserOf(previous) == browser) {
        NoteShownTabLeft(browser, previous);
        NoteAppTabLeftForAutoPictureInPicture(previous);
      }
    }
    hosted.shown = key;
    performance_manager::PageLiveStateDecorator::SetIsActiveTab(contents, true);
    NoteTabInShownSlot(contents);
    const bool was_left = ShownByHost(contents) == false;
    NoteTabShownByHost(contents, true);
    contents->UpdateWebContentsVisibility(content::Visibility::VISIBLE);
    if (std::exchange(hosted.page_compositor_paused, false)) {
      if (auto* compositor = PageCompositor(browser)) {
        compositor->SetVisible(true);
        compositor->ScheduleFullRedraw();
      }
    }
    NoteAppTabReturnedForAutoPictureInPicture(contents, was_left);
    extension_windows_.TabShown(parent, contents);
    FinishExtensionTabShows(key);
    return OkDict();
  }

  base::DictValue CloseTab(const base::DictValue& args) {
    const std::string key = StringArg(args, "key");
    if (extension_views_.erase(key) > 0) {
      return OkDict();
    }
    return core_.CloseTab(
        key, true,
        base::BindOnce(
            [](LinuxAppHost* host, const std::string& tab_key,
               Browser* browser) {
              if (auto found = host->hosted_.find(browser);
                  found != host->hosted_.end() &&
                  found->second.shown == tab_key) {
                host->HidePage(browser, found->second, false);
              }
            },
            base::Unretained(this), key));
  }

  base::DictValue DiscardOffer(const base::DictValue& args) {
    return core_.DiscardOffered(FindOffered(StringArg(args, "adopt")));
  }

  bool SetNativeKeyboard(const base::DictValue& args, uint64_t window_handle) {
    if (!IsRunningOnWayland() || window_handle == 0) {
      return false;
    }
    const uint64_t page =
        ParseDecimalUint64(StringArg(args, "view")).value_or(0);
    Browser* target = page != 0 ? HostedBrowserWithSurface(page) : nullptr;
    if (HostedExtensionView* extension_view =
            !target && page != 0 ? ExtensionViewWithSurface(page) : nullptr) {
      return GiveExtensionViewKeyboard(*extension_view, window_handle);
    }
    ReleaseExtensionViewKeyboards(window_handle, nullptr);
    wanted_keyboard_pages_.Want(window_handle, target ? page : 0);
    KeyboardPageState state;
    if (target) {
      const HostedBrowser& hosted = hosted_.at(target);
      state.known = true;
      state.parented_here = hosted.parent == window_handle;
      state.shown = !hosted.shown.empty();
      state.attached_here = WaylandPageAttachedTo(target, window_handle);
    }
    const KeyboardRequest request = PlanKeyboardRequest(state);
    if (request == KeyboardRequest::kGivePageTheKeyboard) {
      SetWaylandPageKeyboard(target, true);
      return true;
    }
    if (request == KeyboardRequest::kReleaseOtherPagesUntilShown) {
      ReleasePageKeyboards(window_handle, target);
      return true;
    }
    ReleasePageKeyboards(window_handle, nullptr);
    return page == 0;
  }

  bool GiveExtensionViewKeyboard(HostedExtensionView& extension_view,
                                  uint64_t window_handle) {
    wanted_keyboard_pages_.Want(window_handle, 0);
    ReleasePageKeyboards(window_handle, nullptr);
    ReleaseExtensionViewKeyboards(window_handle, &extension_view);
    if (extension_view.parent != window_handle || !extension_view.attached) {
      return false;
    }
    SetWaylandNativeKeyboard(extension_view.view->native_window(), true);
    return true;
  }

  void ReleaseExtensionViewKeyboards(uint64_t window_handle,
                                     const HostedExtensionView* keep) {
    for (auto& [key, extension_view] : extension_views_) {
      if (&extension_view != keep && extension_view.parent == window_handle) {
        SetWaylandNativeKeyboard(extension_view.view->native_window(), false);
      }
    }
  }

  void ReleasePageKeyboards(uint64_t window_handle, Browser* keep) {
    for (auto& [browser, hosted] : hosted_) {
      if (browser != keep && hosted.parent == window_handle) {
        ++hosted.focus_generation;
        SetWaylandPageKeyboard(browser, false);
      }
    }
  }

  bool AppAttachedPage(Browser* browser, uint64_t parent) const {
    const uint64_t surface = static_cast<uint64_t>(
        reinterpret_cast<uintptr_t>(WaylandPageSurfaceOf(browser)));
    auto found = app_attached_pages_.find(surface);
    return surface != 0 && found != app_attached_pages_.end() &&
           found->second.window == parent;
  }

  void NoteAppAttachedPage(const base::DictValue& args, uint64_t window_handle) {
    const std::optional<uint64_t> view =
        ParseDecimalUint64(StringArg(args, "view"));
    if (!view || *view == 0 || window_handle == 0) {
      return;
    }
    const std::optional<uint64_t> generation =
        ParseDecimalUint64(StringArg(args, "generation"));
    const AppAttachment attachment{window_handle, generation.value_or(0)};
    if (args.FindBool("attached").value_or(false)) {
      app_attached_pages_[*view] = attachment;
      return;
    }
    auto found = app_attached_pages_.find(*view);
    if (found != app_attached_pages_.end() &&
        found->second.window == attachment.window &&
        found->second.generation == attachment.generation) {
      app_attached_pages_.erase(found);
    }
  }

  Browser* HostedBrowserWithSurface(uint64_t surface) const {
    if (surface == 0) {
      return nullptr;
    }
    for (const auto& [browser, hosted] : hosted_) {
      if (static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
              WaylandPageSurfaceOf(browser))) == surface) {
        return browser;
      }
    }
    return nullptr;
  }

  base::DictValue PlaceNativePage(const base::DictValue& args,
                                  uint64_t window_handle) {
    if (!IsRunningOnWayland()) {
      return ErrorDict("pages are only placed by the app on Wayland");
    }
    const std::optional<uint64_t> view =
        ParseDecimalUint64(StringArg(args, "view"));
    auto whole = [&args](const char* name) {
      const std::optional<double> value = args.FindDouble(name);
      return value && std::isfinite(*value)
                 ? static_cast<int>(std::clamp(*value, -1e9, 1e9))
                 : 0;
    };
    const std::optional<PagePlacement> placement = ValidPagePlacement(
        {whole("x"), whole("y"), whole("width"), whole("height"),
         whole("clipX"), whole("clipY"), whole("clipWidth"),
         whole("clipHeight")});
    const uint64_t seq =
        ParseDecimalUint64(StringArg(args, "seq")).value_or(0);
    if (HostedExtensionView* extension_view =
            view ? ExtensionViewWithSurface(*view) : nullptr) {
      return placement ? PlaceExtensionView(*extension_view, *placement, seq,
                                            window_handle)
                       : ErrorDict("bad arguments");
    }
    Browser* browser = view ? HostedBrowserWithSurface(*view) : nullptr;
    auto found = browser ? hosted_.find(browser) : hosted_.end();
    if (found == hosted_.end() || window_handle == 0) {
      return ErrorDict("no such page");
    }
    if (!placement) {
      return ErrorDict("bad arguments");
    }
    HostedBrowser& hosted = found->second;
    hosted.placement_window = window_handle;
    hosted.placement = placement;
    hosted.placement_seq = seq;
    if (!WaylandPageAttachedTo(browser, window_handle)) {
      return ErrorDict("the page is not attached to this window yet");
    }
    return ApplyPlacement(browser, hosted, window_handle)
               ? OkDict()
               : ErrorDict("the page could not be placed");
  }

  bool ApplyPlacement(Browser* browser,
                      HostedBrowser& hosted,
                      uint64_t window_handle) {
    if (!hosted.placement || hosted.placement_window != window_handle) {
      return false;
    }
    const PagePlacement placement = *hosted.placement;
    const auto [anchor_x, anchor_y] = PopupAnchorOffset(placement);
    return PlaceWaylandPage(
        browser, window_handle,
        gfx::Rect(anchor_x, anchor_y, placement.width, placement.height),
        gfx::Rect(placement.clip_x, placement.clip_y, placement.clip_width,
                  placement.clip_height),
        hosted.placement_seq);
  }

  std::string KeyboardPage(uint64_t window_handle = 0) const {
    if (IsRunningOnWayland()) {
      for (const auto& [browser, hosted] : hosted_) {
        if (!hosted.shown.empty() &&
            (window_handle == 0 || hosted.parent == window_handle) &&
            WaylandPageHasKeyboardFocus(browser)) {
          return hosted.shown;
        }
      }
      return std::string();
    }
    const uint32_t focused = FocusedX11Window();
    if (focused == 0) {
      return std::string();
    }
    for (const auto& [browser, hosted] : hosted_) {
      if (hosted.shown.empty()) {
        continue;
      }
      const uint32_t page_xid = X11WindowOf(browser);
      if (page_xid != 0 &&
          (focused == page_xid || X11WindowIsChildOf(focused, page_xid))) {
        return hosted.shown;
      }
    }
    return std::string();
  }

  static base::ListValue LaunchArgsList() {
    base::ListValue launch_args;
    for (const std::string& argument : LinuxLaunchArgs()) {
      launch_args.Append(base::IsStringUTF8AllowingNoncharacters(argument)
                             ? argument
                             : base::UTF16ToUTF8(base::UTF8ToUTF16(argument)));
    }
    return launch_args;
  }

  base::DictValue HostInfo() const {
    ardia::desktop::DesktopHostInfoParams params;
    if (g_browser_process && g_browser_process->profile_manager()) {
      for (Profile* profile :
           g_browser_process->profile_manager()->GetLoadedProfiles()) {
        if (profile && profile->HasPrimaryOTRProfile()) {
          ++params.private_sessions;
        }
      }
    }
    params.page_windows = static_cast<int>(hosted_.size());
    params.test_instance = TestInstance();
    params.keyboard_page = KeyboardPage();
    params.keyboard_may_move = !BackgroundInstance();
    for (const auto& [parent, key] : keyboard_wanted_) {
      params.keyboard_wanted.push_back(key);
    }
    base::DictValue result = core_.BuildHostInfo(params);
    result.Set("chromiumVersion", std::string(version_info::GetVersionNumber()));
    result.Set("launchArgs", LaunchArgsList());
    result.Set("keepAlive", keep_alive_ != nullptr);
    result.Set("capabilities",
               base::ListValue().Append(linux_app::kExtensionWindowsCapability));
    result.Set("askBeforeTerminating", ask_before_terminating_);
    return result;
  }

  base::DictValue ListTabs() const {
    return core_.BuildListTabs(
        {},
        base::BindRepeating(
            [](const LinuxAppHost* host, Browser* browser,
               const std::string& key) {
              auto found = browser ? host->hosted_.find(browser)
                                   : host->hosted_.end();
              return found != host->hosted_.end() && found->second.shown == key;
            },
            base::Unretained(this)),
        base::BindRepeating([](Browser* browser) {
          ardia::desktop::DesktopTabGeometry geom;
          const uint32_t xid = X11WindowOf(browser);
          if (const std::optional<WindowGeometry> found =
                  xid ? X11WindowGeometry(xid) : std::nullopt) {
            geom.window_visible = found->mapped;
            geom.left = found->x;
            geom.top = found->y;
            geom.width = found->width;
            geom.height = found->height;
          }
          return geom;
        }));
  }

  void FocusTab(content::WebContents* contents) {
    Browser* browser = BrowserOf(contents);
    const uint32_t page_xid = X11WindowOf(browser);
    if (IsRunningOnWayland()) {
      auto hosted = browser ? hosted_.find(browser) : hosted_.end();
      if (hosted != hosted_.end() && !hosted->second.shown.empty()) {
        ui_task_runner_->PostTask(
            FROM_HERE,
            base::BindOnce(&LinuxAppHost::NoteRequestedPageFocus,
                           weak_factory_.GetWeakPtr(), hosted->second.shown,
                           hosted->second.focus_generation));
      }
    } else if (page_xid != 0 && !BackgroundInstance()) {
      FocusX11PageWindow(page_xid);
    }
  }

  void NativeViewOp(content::WebContents* contents,
                    const base::DictValue& args,
                    ardia::desktop::DesktopTabCallReply reply) {
    if (!ardia::desktop::WantsDesktopPageView(args)) {
      std::move(reply).Run(base::Value());
      return;
    }
    Browser* browser = BrowserOf(contents);
    const uint64_t handle =
        IsRunningOnWayland()
            ? static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
                  WaylandPageSurfaceOf(browser)))
            : X11WindowOf(browser);
    if (handle != 0) {
      if (auto found = hosted_.find(browser); found != hosted_.end()) {
        found->second.app_owned_placement = true;
      }
    }
    std::move(reply).Run(ardia::desktop::DesktopNativeViewReply(handle));
  }

  ardia::desktop::DesktopTabCallHooks TabCallHooks() {
    using ardia::desktop::DesktopTabCallReply;
    ardia::desktop::DesktopTabCallHooks hooks;
    hooks.focus = base::BindRepeating(&LinuxAppHost::FocusTab,
                                      weak_factory_.GetWeakPtr());
    hooks.evaluate = base::BindRepeating(
        [](content::WebContents* contents, std::string code,
           bool,
           base::OnceCallback<void(std::optional<std::string>)> done) {
          EvaluateInMainWorld(contents, code, std::move(done));
        });
    hooks.native_view = base::BindRepeating(&LinuxAppHost::NativeViewOp,
                                            weak_factory_.GetWeakPtr());
    hooks.media_command = base::BindRepeating(&RunLinuxTabMediaCommand);
    hooks.execute_extension_action = base::BindRepeating(
        [](LinuxAppHost* host, content::WebContents* contents,
           const base::DictValue& args, DesktopTabCallReply reply) {
          base::ListValue values;
          values.Append(StringArg(args, "extensionId"));
          const std::string shown =
              ardia::LinuxExecuteExtensionAction(contents, values);
          if (shown.empty()) {
            std::move(reply).Run(base::Value(ardia::desktop::ErrorDict(
                "executeExtensionAction requires an extension id")));
            return;
          }
          host->NoteExtensionViewBrowser(host->BrowserOf(contents));
          std::move(reply).Run(base::Value(shown));
        },
        base::Unretained(this));
    hooks.action_states = base::BindRepeating(
        [](content::WebContents* contents, const base::DictValue& args,
           DesktopTabCallReply reply) {
          const base::ListValue* ids = args.FindList("ids");
          std::optional<base::DictValue> states =
              ids ? ardia::LinuxExtensionActionStates(contents, *ids)
                  : std::nullopt;
          if (!states) {
            std::move(reply).Run(base::Value(ardia::desktop::ErrorDict(
                "actionStates requires at most 64 extension ids")));
            return;
          }
          std::move(reply).Run(base::Value(std::move(*states)));
        });
    hooks.side_panel_url = base::BindRepeating(
        [](LinuxAppHost* host, content::WebContents* contents,
           const base::DictValue& args, DesktopTabCallReply reply) {
          std::optional<base::Value> url = ardia::LinuxExtensionSidePanelUrl(
              contents, StringArg(args, "extensionId"));
          if (!url) {
            std::move(reply).Run(base::Value(ardia::desktop::ErrorDict(
                "sidePanelUrl requires an extension id")));
            return;
          }
          if (url->is_string()) {
            host->NoteExtensionViewBrowser(host->BrowserOf(contents));
          }
          std::move(reply).Run(std::move(*url));
        },
        base::Unretained(this));
    hooks.notify_zoom_without_change = true;
    return hooks;
  }

  static base::OnceCallback<void(base::Value)> AppValueReply(AppReply reply) {
    return base::BindOnce(
        [](AppReply app_reply, base::Value result) {
          app_reply.SendValue(std::move(result));
        },
        std::move(reply));
  }

  void DispatchTabCall(const base::DictValue& args, AppReply reply) {
    content::WebContents* contents = FindTab(StringArg(args, "key"));
    if (!contents) {
      reply.SendError("no such tab");
      return;
    }
    ardia::desktop::DesktopTabCallReply done = AppValueReply(std::move(reply));
    if (!ardia::desktop::DispatchDesktopTabCall(
            contents, StringArg(args, "method"), args, done, TabCallHooks())) {
      std::move(done).Run(
          base::Value(ardia::desktop::ErrorDict("unsupported")));
    }
  }

  void DispatchTabOp(const base::DictValue& args, AppReply reply) {
    const std::string key = StringArg(args, "key");
    if (auto view = extension_views_.find(key); view != extension_views_.end()) {
      DispatchExtensionViewOp(view->second, args, std::move(reply));
      return;
    }
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      reply.SendError("no such tab");
      return;
    }
    ardia::desktop::DesktopTabCallReply done = AppValueReply(std::move(reply));
    if (!ardia::desktop::DispatchDesktopTabOp(
            contents, StringArg(args, "op"), args, done, TabCallHooks())) {
      std::move(done).Run(
          base::Value(ardia::desktop::ErrorDict("unsupported")));
    }
  }

  void DispatchEngineOp(const base::DictValue& args, AppReply reply) {
    const std::string op = StringArg(args, "op");
    if (op == "chromiumVersion") {
      reply.SendValue(base::Value(std::string(version_info::GetVersionNumber())));
      return;
    }
    if (op == "keepAliveState") {
      base::DictValue state;
      state.Set("active", keep_alive_ != nullptr);
      reply.SendDict(std::move(state));
      return;
    }
    if (op == "readClipboardText") {
      ardia::desktop::ReadDesktopClipboardText(AppValueReply(std::move(reply)));
      return;
    }
    if (op == "writeClipboardText") {
      ardia::desktop::WriteDesktopClipboardText(
          args, AppValueReply(std::move(reply)));
      return;
    }
    if (op == "askBeforeTerminating") {
      ask_before_terminating_ = args.FindBool("enabled").value_or(false);
      reply.SendDict(OkDict());
      return;
    }
    if (op == "answerTerminate") {
      const std::optional<uint64_t> attempt =
          ParseDecimalUint64(StringArg(args, "attempt"));
      const bool current = pending_terminate_attempt_.has_value() &&
                           attempt.has_value() &&
                           *pending_terminate_attempt_ == *attempt;
      base::DictValue result = OkDict();
      result.Set("current", current);
      if (!current) {
        reply.SendDict(std::move(result));
        return;
      }
      terminate_check_timer_.Stop();
      pending_terminate_attempt_.reset();
      reply.SendDict(std::move(result));
      if (args.FindBool("quit").value_or(false)) {
        CommitQuit(restart_attempt_ == attempt);
      } else {
        EmitQuitCancelled();
        chrome::OnClosingAllBrowsers(false);
      }
      return;
    }
    if (std::optional<base::Value> result =
            ardia::desktop::DispatchDesktopEngineOp(op, args, EngineOpHooks())) {
      reply.SendValue(std::move(*result));
      return;
    }
    reply.SendError("unsupported");
  }

  void CloseBrowsersOfProfile(Profile* profile) {
    core_.CloseBrowsersOfProfile(
        profile, base::BindRepeating(&LinuxAppHost::ForceCloseBrowser,
                                     base::Unretained(this)));
  }

  void ForceCloseBrowser(Browser* browser) {
    if (auto hosted = hosted_.find(browser); hosted != hosted_.end()) {
      if (!hosted->second.shown.empty()) {
        HidePage(browser, hosted->second, true);
      } else if (const uint32_t xid = X11WindowOf(browser); xid != 0) {
        ReparentX11WindowToRoot(xid);
      }
      hosted_.erase(hosted);
      extension_windows_.MembershipChanged();
    }
    core_.ForceCloseBrowser(browser);
  }

  void CloseHiddenParentPages(uint64_t parent) {
    std::vector<base::WeakPtr<BrowserWindowInterface>> owned;
    for (Browser* browser : linux_app::PagesOfHiddenParent(hosted_, parent)) {
      owned.push_back(browser->GetWeakPtr());
    }
    for (const base::WeakPtr<BrowserWindowInterface>& weak : owned) {
      if (weak) {
        ForceCloseBrowser(static_cast<Browser*>(weak.get()));
      }
    }
  }

  void DispatchProfileOp(const base::DictValue& args, AppReply reply) {
    auto shared_reply = std::make_shared<AppReply>(std::move(reply));
    ardia::desktop::DesktopProfileOpOptions options;
    options.bundled_folder = base::BindOnce(&BundledExtensionsFolder);
    options.canonical_path = base::BindRepeating(&CanonicalPath);
    options.inside_folder = base::BindRepeating(
        [](const base::FilePath& folder, const base::FilePath& root) {
          return linux_app::component_extension::InsideFolder(folder.value(),
                                                              root.value());
        });
    options.is_manifest_of = base::BindRepeating(
        [](const base::FilePath& root, const base::FilePath& manifest) {
          return linux_app::component_extension::IsManifestOf(root.value(),
                                                              manifest.value());
        });
    options.release_session = base::BindRepeating(
        [](std::string_view profile) {
          ardia::desktop::DesktopPrivateSessions::Get()->Release(
              std::string(profile), true);
        });
    options.is_shutting_down = base::BindRepeating(
        [](base::WeakPtr<LinuxAppHost> host) {
          return !host || host->library_stopped_ || host->quit_committed_;
        },
        weak_factory_.GetWeakPtr());
    options.service_call = base::BindRepeating(
        [](base::WeakPtr<LinuxAppHost> host,
           std::shared_ptr<AppReply> shared_reply, std::string_view service,
           const std::string& directory, const std::string& arguments) {
          if (!host) {
            shared_reply->SendError("Ardia is quitting");
            return;
          }
          const std::string name(service);
          ac_engine_call(name.c_str(), directory.c_str(), arguments.c_str(),
                         &LinuxAppHost::ServiceReplyTrampoline,
                         new AppReply(std::move(*shared_reply)));
        },
        weak_factory_.GetWeakPtr(), shared_reply);
    ardia::desktop::DispatchDesktopProfileOp(
        args,
        base::BindOnce(
            [](std::shared_ptr<AppReply> shared_reply, base::DictValue result) {
              shared_reply->SendDict(std::move(result));
            },
            shared_reply),
        std::move(options));
  }

  void CreateHiddenParent(AppReply reply) {
    const std::optional<uint64_t> parent = hidden_parents_.Mint();
    if (!parent || !attached_windows_.Attach(*parent)) {
      reply.SendError("no hidden parent left");
      return;
    }
    base::DictValue result;
    result.Set("window", FormatDecimalUint64(*parent));
    reply.SendDict(std::move(result));
  }

  void DispatchWindowOp(const base::DictValue& args,
                        uint64_t window_handle,
                        AppReply reply) {
    const std::string op = StringArg(args, "op");
    if (std::optional<base::DictValue> handled =
            extension_windows_.HandleWindowOp(op, args, window_handle)) {
      reply.SendDict(std::move(*handled));
      return;
    }
    if (op == "close") {
      CloseHiddenParentPages(window_handle);
      DetachWindow(window_handle);
      reply.SendDict(OkDict());
      return;
    }
    if (op == "setInternal" && linux_app::IsHiddenParent(window_handle) &&
        attached_windows_.Contains(window_handle)) {
      reply.SendDict(OkDict());
      return;
    }
    if (op == "setAutomation" && linux_app::IsHiddenParent(window_handle) &&
        attached_windows_.Contains(window_handle)) {
      if (args.FindBool("on").value_or(false)) {
        automation_parents_.insert(window_handle);
      } else {
        automation_parents_.erase(window_handle);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (op == "openExtensionView") {
      OpenExtensionView(args, window_handle, std::move(reply));
      return;
    }
    if (std::optional<base::Value> result =
            ardia::desktop::DispatchDesktopWindowOp(op, args, window_handle,
                                                    WindowOpHooks())) {
      reply.SendValue(std::move(*result));
      return;
    }
    reply.SendError("unsupported");
  }

  void OpenExtensionView(const base::DictValue& args,
                         uint64_t window_handle,
                         AppReply reply) {
    const std::string key = StringArg(args, "key");
    const std::string kind = StringArg(args, "kind");
    const GURL url(StringArg(args, "url"));
    if (key.empty() || FindTab(key) || extension_views_.contains(key) ||
        (kind != "popup" && kind != "sidePanel") || !url.is_valid() ||
        !ardia::linux_extensions::ExtensionUrlHost(url.spec())) {
      reply.SendError("openExtensionView needs a new key, a kind and an extension URL");
      return;
    }
    if (window_handle == 0 || !attached_windows_.Contains(window_handle)) {
      reply.SendError("the window closed");
      return;
    }
    ResolveDesktopProfile(
        StringArg(args, "profile"), false,
        base::BindOnce(&LinuxAppHost::FinishOpenExtensionView,
                       weak_factory_.GetWeakPtr(), key,
                       StringArg(args, "source"), url,
                       kind == "popup" ? AppExtensionViewKind::kPopup
                                       : AppExtensionViewKind::kSidePanel,
                       window_handle, std::move(reply)));
  }

  void FinishOpenExtensionView(std::string key,
                               std::string source,
                               GURL url,
                               AppExtensionViewKind kind,
                               uint64_t window_handle,
                               AppReply reply,
                               Profile* profile) {
    if (library_stopped_ || quit_committed_) {
      reply.SendError("Ardia is quitting");
      return;
    }
    if (!profile || !attached_windows_.Contains(window_handle)) {
      reply.SendError("the window or its profile is gone");
      return;
    }
    if (FindTab(key) || extension_views_.contains(key)) {
      reply.SendError("tab key already in use");
      return;
    }
    Browser* browser = ardia::desktop::ExtensionViewBrowser(
        hosted_, extension_view_browsers_, window_handle, profile, source,
        BrowserOf(FindTab(source)), kind == AppExtensionViewKind::kPopup);
    if (!browser) {
      reply.SendDict(base::DictValue().Set("tab", base::Value()));
      return;
    }
    ardia::desktop::DesktopExtensionViewOptions options;
    if (IsRunningOnWayland()) {
      options.configure_params =
          base::BindOnce([](views::Widget::InitParams* params) {
            params->wayland_app_id = kHostedPageWindowClass;
          });
      options.before_widget_close =
          base::BindOnce([](gfx::NativeWindow window) {
            linux_app::DetachWaylandNative(window);
          });
    }
    std::unique_ptr<AppExtensionView> view = AppExtensionView::Open(
        browser, url, kind,
        base::BindRepeating(&LinuxAppHost::ExtensionViewResized,
                            weak_factory_.GetWeakPtr(), key),
        base::BindOnce(&LinuxAppHost::ExtensionViewClosed,
                       weak_factory_.GetWeakPtr(), key),
        std::move(options));
    if (!view) {
      reply.SendDict(base::DictValue().Set("tab", base::Value()));
      return;
    }
    if (!IsRunningOnWayland()) {
      ParkX11PageWindow(X11WindowOfNative(view->native_window()));
      view->ShowInactive();
    }
    const int tab = AppTabObserver::TabIdOf(view->contents());
    HostedExtensionView& hosted = extension_views_[key];
    hosted.view = std::move(view);
    hosted.parent = window_handle;
    reply.SendDict(base::DictValue().Set("tab", tab));
  }

  void NoteExtensionViewBrowser(Browser* browser) {
    auto found = browser ? hosted_.find(browser) : hosted_.end();
    if (found != hosted_.end() && found->second.parent != 0) {
      extension_view_browsers_[found->second.parent] = browser;
    }
  }

  Browser* ExistingBrowserIn(uint64_t window_handle, Profile* profile) const {
    if (Browser* shown = ardia::desktop::ShownBrowserIn(
            hosted_, extension_view_browsers_, window_handle, profile)) {
      return shown;
    }
    for (const auto& [browser, hosted] : hosted_) {
      if (hosted.parent == window_handle && browser->GetProfile() == profile) {
        return browser;
      }
    }
    return nullptr;
  }

  ardia::desktop::DesktopWindowOpHooks WindowOpHooks() {
    ardia::desktop::DesktopWindowOpHooks hooks;
    hooks.core = &core_;
    hooks.is_window_open = base::BindRepeating(
        [](const LinuxAppHost* host, uint64_t window_handle) {
          return host->attached_windows_.Contains(window_handle);
        },
        base::Unretained(this));
    hooks.existing_browser = base::BindRepeating(
        &LinuxAppHost::ExistingBrowserIn, base::Unretained(this));
    hooks.create_browser = base::BindRepeating(
        &LinuxAppHost::NewPage, base::Unretained(this));
    hooks.close_browser = base::BindRepeating(
        &LinuxAppHost::CloseNewPage, base::Unretained(this));
    hooks.attach_tab = base::BindRepeating(
        [](LinuxAppHost* host, content::WebContents* tab, std::string key) {
          return AppTabObserver::Attach(tab, std::move(key),
                                        host->ObserverDelegate());
        },
        base::Unretained(this));
    hooks.tab_attached = base::BindRepeating(
        [](LinuxAppHost* host, Browser* browser,
           const std::string& profile_name, const std::string& key) {
          if (auto found = host->hosted_.find(browser);
              found != host->hosted_.end()) {
            found->second.profile_name = profile_name;
            found->second.owner_key = key;
          }
        },
        base::Unretained(this));
    hooks.note_profile_name = base::BindRepeating(
        [](LinuxAppHost* host, Profile* profile,
           const std::string& profile_name) {
          host->profile_names_[profile] = profile_name;
        },
        base::Unretained(this));
    hooks.tab_key_in_use = base::BindRepeating(
        [](const LinuxAppHost* host, const std::string& key) {
          return host->extension_views_.contains(key);
        },
        base::Unretained(this));
    hooks.is_shutting_down = base::BindRepeating(
        [](const LinuxAppHost* host) {
          return host->library_stopped_ || host->quit_committed_;
        },
        base::Unretained(this));
    return hooks;
  }

  ardia::desktop::DesktopEngineOpHooks EngineOpHooks() {
    ardia::desktop::DesktopEngineOpHooks hooks;
    hooks.set_pip_close_pauses_video = base::BindRepeating([](bool pauses) {
      g_ardia_pip_close_pauses_video = pauses;
    });
    return hooks;
  }

  void ExtensionViewResized(const std::string& key, const gfx::Size& size) {
    auto found = extension_views_.find(key);
    if (found == extension_views_.end() || !found->second.view) {
      return;
    }
    Emit("bridge", ardia::desktop::PreferredSizeEvent(
                       key, size, found->second.view->ContentScale()));
  }

  void ExtensionViewClosed(const std::string& key) {
    auto found = extension_views_.find(key);
    if (found == extension_views_.end()) {
      return;
    }
    Emit("tab", base::DictValue()
                    .Set("key", key)
                    .Set("name", "windowClose")
                    .Set("data", base::DictValue()));
    extension_views_.erase(found);
  }

  void CloseExtensionViewsOf(uint64_t window_handle) {
    std::erase_if(extension_views_, [window_handle](const auto& entry) {
      return entry.second.parent == window_handle;
    });
  }

  void DispatchExtensionViewOp(HostedExtensionView& hosted,
                               const base::DictValue& args,
                               AppReply reply) {
    const std::string op = StringArg(args, "op");
    if (op == "nativeView") {
      const gfx::NativeWindow native = hosted.view->native_window();
      const uint64_t handle =
          ardia::desktop::WantsDesktopPageView(args) && native
              ? (IsRunningOnWayland()
                     ? static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
                           WaylandSurfaceOfNative(native)))
                     : X11WindowOfNative(native))
              : 0;
      reply.SendValue(ardia::desktop::DesktopNativeViewReply(handle));
      return;
    }
    if (op == "hasLiveFrame") {
      reply.SendValue(base::Value(
          ardia::desktop::HasLiveDesktopFrame(hosted.view->contents(), args)));
      return;
    }
    reply.SendError("unsupported");
  }

  HostedExtensionView* ExtensionViewWithSurface(uint64_t surface) {
    if (surface == 0 || !IsRunningOnWayland()) {
      return nullptr;
    }
    for (auto& [key, hosted] : extension_views_) {
      if (static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
              WaylandSurfaceOfNative(hosted.view->native_window()))) ==
          surface) {
        return &hosted;
      }
    }
    return nullptr;
  }

  base::DictValue PlaceExtensionView(HostedExtensionView& hosted,
                                     const PagePlacement& placement,
                                     uint64_t seq,
                                     uint64_t window_handle) {
    if (window_handle == 0 || hosted.parent != window_handle) {
      return ErrorDict("the extension view belongs to another window");
    }
    const gfx::NativeWindow native = hosted.view->native_window();
    const auto [anchor_x, anchor_y] = PopupAnchorOffset(placement);
    if (!PlaceWaylandNative(
            native, window_handle,
            gfx::Rect(anchor_x, anchor_y, placement.width, placement.height),
            gfx::Rect(placement.clip_x, placement.clip_y, placement.clip_width,
                      placement.clip_height),
            seq)) {
      return ErrorDict("the extension view could not be placed");
    }
    hosted.attached = true;
    hosted.view->ShowInactive();
    return OkDict();
  }

  void DispatchHostCall(std::string_view verb,
                        base::DictValue args,
                        uint64_t window_handle,
                        AppReply reply) {
    if (verb == "tab.create") {
      CreateTab(std::move(args), window_handle, std::move(reply));
      return;
    }
    if (verb == "tab.show") {
      reply.SendDict(ShowTab(args, window_handle));
      return;
    }
    if (verb == "tab.close") {
      reply.SendDict(CloseTab(args));
      return;
    }
    if (verb == "tab.discard") {
      reply.SendDict(DiscardOffer(args));
      return;
    }
    if (verb == "tab.offerHeard") {
      core_.MarkOfferHeard(FindOffered(StringArg(args, "adopt")));
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "tab.call") {
      DispatchTabCall(args, std::move(reply));
      return;
    }
    if (verb == "tabs.list") {
      reply.SendDict(ListTabs());
      return;
    }
    if (verb == "keyboard.page") {
      base::DictValue result = OkDict();
      result.Set("key", KeyboardPage(window_handle));
      reply.SendDict(std::move(result));
      return;
    }
    if (verb == "keyboard.forget") {
      keyboard_wanted_.erase(window_handle);
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "keyboard.native") {
      reply.SendDict(SetNativeKeyboard(args, window_handle)
                         ? OkDict()
                         : ErrorDict("no such page in this window"));
      return;
    }
    if (verb == "keyboard.claim") {
      const std::optional<double> time = args.FindDouble("time");
      const std::optional<double> key = args.FindDouble("key");
      if (!IsRunningOnWayland() || !time || !key || *time < 0 ||
          *time > 4294967295.0 || *key < 0 || *key > 4294967295.0) {
        reply.SendError("bad arguments");
        return;
      }
      ClaimWaylandKey(static_cast<uint32_t>(*time), static_cast<uint32_t>(*key));
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "wayland.dragTab") {
      const auto origin = ParseDecimalUint64(StringArg(args, "origin"));
      uint32_t serial = 0;
      if (!origin || !base::StringToUint(StringArg(args, "serial"), &serial)) {
        reply.SendError("invalid tab drag origin or serial");
        return;
      }
      linux_app::WaylandTabDrag(
          window_handle, *origin, serial,
          base::BindOnce(
              [](AppReply reply, uint64_t surface, float x, float y) {
                base::DictValue result = OkDict();
                result.Set("surface", FormatDecimalUint64(surface));
                result.Set("x", x);
                result.Set("y", y);
                reply.SendDict(std::move(result));
              },
              std::move(reply)));
      return;
    }
    if (verb == "wayland.cancelTabDrag") {
      linux_app::WaylandTabDrag(window_handle, 0, 0, {});
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "wayland.watchPages") {
      WatchPages(std::move(reply));
      return;
    }
    if (verb == "page.attached") {
      NoteAppAttachedPage(args, window_handle);
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "page.place") {
      reply.SendDict(PlaceNativePage(args, window_handle));
      return;
    }
    if (verb == "host.info") {
      reply.SendDict(HostInfo());
      return;
    }
    if (verb == "profile.release") {
      ardia::desktop::DesktopPrivateSessions::Get()->Release(
          StringArg(args, "profile"), true);
      reply.SendDict(OkDict());
      return;
    }
    if (verb == "app.quit") {
      reply.SendDict(OkDict());
      CommitQuit(false);
      return;
    }
    if (verb == "tab.op") {
      DispatchTabOp(args, std::move(reply));
      return;
    }
    if (verb == "engine.op") {
      DispatchEngineOp(args, std::move(reply));
      return;
    }
    if (verb == "profile.op") {
      DispatchProfileOp(args, std::move(reply));
      return;
    }
    if (verb == "window.op") {
      DispatchWindowOp(args, window_handle, std::move(reply));
      return;
    }
    if (verb == "window.hidden") {
      CreateHiddenParent(std::move(reply));
      return;
    }
    reply.SendError("unsupported");
  }

  std::string NameOfProfile(Browser* browser,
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
        if (AppTabObserver* observer = AppTabObserver::FromWebContents(opener);
            observer && !observer->profile_name().empty()) {
          return observer->profile_name();
        }
        if (std::string offered =
                core_.OfferProfileName(AppTabObserver::TabIdOf(opener));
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
    if (auto found = profile_names_.find(profile);
        found != profile_names_.end()) {
      return found->second;
    }
    return DesktopNameOfProfile(profile);
  }

  void NoteOpenedTab(Browser* browser,
                     TabStripModel* model,
                     content::WebContents* contents,
                     int index,
                     bool foreground) {
    uint64_t parent = 0;
    if (auto found = hosted_.find(browser); found != hosted_.end()) {
      parent = found->second.parent;
    }
    const auto offered_profile =
        ardia::desktop::DesktopPrivateSessions::Get()->NameForOffer(
            Profile::FromBrowserContext(contents->GetBrowserContext()),
            NameOfProfile(browser, model, index));
    if (!offered_profile) {
      return;
    }
    core_.NoteOffer(contents, parent, kOfferDeadline, ui_task_runner_,
                    *offered_profile);
    ardia::desktop::DesktopOpenedTab opened = core_.BuildOpenedTab(
        browser, model, contents, index, foreground, parent, *offered_profile);
    extension_windows_.DescribeOffer(opened.payload, contents);
    Emit("tab.opened", std::move(opened.payload));
  }

  void ReplaceTabContents(Browser* browser,
                          content::WebContents* old_contents,
                          content::WebContents* new_contents) {
    AppTabObserver* old_observer =
        old_contents ? AppTabObserver::FromWebContents(old_contents) : nullptr;
    const std::string key = old_observer ? old_observer->key() : std::string();
    auto found = hosted_.find(browser);
    const bool shown_in_browser = !key.empty() &&
                                  found != hosted_.end() &&
                                  found->second.shown == key;
    const bool was_hidden =
        !shown_in_browser && old_contents && ShownByHost(old_contents) == false;
    core_.ReplaceTabContents(
        old_contents, new_contents, shown_in_browser, ObserverDelegate(),
        base::BindOnce(
            [](bool hidden, content::WebContents* contents, bool shown) {
              if (shown) {
                NoteTabInShownSlot(contents);
                NoteTabShownByHost(contents, true);
              } else if (hidden) {
                NoteTabShownByHost(contents, false);
              }
            },
            was_hidden));
    if (!key.empty()) {
      extension_windows_.KeyBound(key);
    }
  }

  void OnTabStripModelChanged(TabStripModel* tab_strip_model,
                              const TabStripModelChange& change,
                              const TabStripSelectionChange& selection) override {
    Browser* browser = OwnerOf(tab_strip_model);
    if (!browser) {
      return;
    }
    if (change.type() == TabStripModelChange::kReplaced) {
      const auto* replace = change.GetReplace();
      ReplaceTabContents(browser, replace->old_contents, replace->new_contents);
      return;
    }
    if (change.type() == TabStripModelChange::kInserted) {
      if (core_.creating_tab() || core_.moving_tab()) {
        return;
      }
      for (const auto& inserted : change.GetInsert()->contents) {
        content::WebContents* contents = inserted.contents;
        AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
        if (observer && (!observer->key().empty() || observer->closed_by_host())) {
          continue;
        }
        NoteOpenedTab(browser, tab_strip_model, contents, inserted.index,
                      selection.new_contents == contents);
      }
      return;
    }
    if (change.type() == TabStripModelChange::kRemoved) {
      core_.HandleTabRemoved(
          browser, *change.GetRemove(),
          base::BindRepeating(
              [](LinuxAppHost* host, Browser* target, const std::string& key) {
                if (auto found = host->hosted_.find(target);
                    found != host->hosted_.end() && found->second.shown == key) {
                  host->HidePage(target, found->second, false);
                }
              },
              base::Unretained(this)));
    }
  }

  void OnBrowserCreated(BrowserWindowInterface* browser) override {
    if (core_.HandleBrowserCreated(browser, this)) {
      ParkBrowser(static_cast<Browser*>(browser));
    }
  }

  void OnBrowserClosed(BrowserWindowInterface* browser) override {
    Browser* closed = static_cast<Browser*>(browser);
    std::erase_if(extension_view_browsers_, [closed](const auto& entry) {
      return entry.second == closed;
    });
    hosted_.erase(closed);
    core_.HandleBrowserClosed(browser);
  }

  void* library_handle_ = nullptr;
  ArdiaAppStopFunction stop_fn_ = nullptr;
  ArdiaAppStartFailureTextFunction failure_text_fn_ = nullptr;
  ArdiaEngineEventSink event_sink_ = nullptr;
  void* event_sink_context_ = nullptr;
  ArdiaEngineAsk question_handler_ = nullptr;
  void* question_handler_context_ = nullptr;
  ArdiaEngineTask display_dispatch_ = nullptr;
  void* display_dispatch_context_ = nullptr;
  bool ask_before_terminating_ = false;
  bool quit_committed_ = false;
  std::optional<uint64_t> restart_attempt_;
  bool library_stopped_ = false;
  uint64_t terminate_attempt_ = 0;
  std::optional<uint64_t> pending_terminate_attempt_;
  base::RepeatingTimer terminate_check_timer_;
  ardia::desktop::CommittedQuitStall committed_quit_stall_;
  std::unique_ptr<ardia::desktop::CommittedQuitWatch> committed_quit_watch_;
  base::RepeatingTimer committed_quit_timer_;
  base::TimeTicks committed_quit_checked_;
  bool committed_quit_restarts_ = false;
  base::CallbackListSubscription closing_all_browsers_subscription_;

  std::unique_ptr<ScopedKeepAlive> keep_alive_;
  scoped_refptr<base::SingleThreadTaskRunner> ui_task_runner_;
  LinuxDisplayInfo display_info_;
  LinuxFdWatchRegistry fd_watches_;
  AttachedWindows attached_windows_;
  linux_app::HiddenParents hidden_parents_;
  std::set<uint64_t> automation_parents_;
  std::map<Browser*, HostedBrowser> hosted_;
  std::map<std::string, HostedExtensionView> extension_views_;
  std::map<uint64_t, Browser*> extension_view_browsers_;
  ardia::desktop::DesktopHostCore core_;
  std::map<Profile*, std::string> profile_names_;
  std::map<uint64_t, std::string> keyboard_wanted_;
  linux_app::ExtensionWindows extension_windows_{*this};
  PageShortcutHandler page_shortcuts_;
  bool page_shortcuts_watched_ = false;
  std::optional<AppReply> page_watch_;
  linux_app::PageNotices page_notices_;
  struct AppAttachment {
    uint64_t window = 0;
    uint64_t generation = 0;
  };
  std::map<uint64_t, AppAttachment> app_attached_pages_;
  linux_app::WantedKeyboardPages wanted_keyboard_pages_;
  std::map<uint64_t, std::pair<std::string, base::OnceClosure>>
      extension_tab_shows_;
  uint64_t last_extension_tab_show_ = 0;
  std::map<uint64_t, uint64_t> extension_tab_wanted_;
  base::ScopedObservation<GlobalBrowserCollection, BrowserCollectionObserver>
      browser_observation_{this};
  base::WeakPtrFactory<LinuxAppHost> weak_factory_{this};
};

LinuxAppHost& TheHost() {
  static base::NoDestructor<LinuxAppHost> host;
  return *host;
}

class LinuxDeletionHost : public ardia::ProfileDeletionHost {
 public:
  std::optional<std::string> FolderOnDisk(
      std::string_view app_folder) override {
    return std::string(app_folder);
  }
  void ReleaseProfile(Profile* profile) override {
    TheHost().ForgetProfile(profile);
  }
};

void PageShortcutHandler::OnKeyEvent(ui::KeyEvent* event) {
  TheHost().OfferPageShortcut(event);
}


}

bool LinuxAppHostActive() {
  return LinuxAppLibraryMode();
}

LinuxDialogParent LinuxAppDialogParent(uint64_t asked_from) {
  return LinuxAppLibraryMode() ? TheHost().DialogParent(asked_from)
                               : LinuxDialogParent();
}

void PrepareLinuxAppHost() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  if (!LinuxAppLibraryMode()) {
    return;
  }
  TheHost().Prepare();
}

std::unique_ptr<ardia::ProfileDeletionHost> LinuxProfileDeletionHost() {
  return std::make_unique<LinuxDeletionHost>();
}

bool StartLinuxAppHost() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  if (!LinuxAppLibraryMode()) {
    return false;
  }
  const base::FilePath library = LinuxAppLibraryPath();
  if (library.empty()) {
    return false;
  }
  return TheHost().StartLibrary(library);
}

void StopLinuxAppHost() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  if (!LinuxAppLibraryMode()) {
    return;
  }
  TheHost().StopLibrary();
}

bool HandleLinuxAppUnhandledKey(content::WebContents* contents,
                                const input::NativeWebKeyboardEvent& event) {
  return LinuxAppLibraryMode() && TheHost().HandleUnhandledKey(contents, event);
}

bool LinuxAppHostTakesOpenUrls() {
  if (!LinuxAppLibraryMode()) {
    return false;
  }
  return TheHost().TakesOpenUrls();
}

void DeliverLinuxAppOpenUrls() {
  if (!LinuxAppLibraryMode()) {
    return;
  }
  TheHost().DeliverOpenUrls();
}

}
