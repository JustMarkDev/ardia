#include "ardia/linux/ac_linux_app_host.h"

#include <dlfcn.h>

#include <algorithm>
#include <array>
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
#include "ardia/linux/ac_linux_app_core.h"
#include "ardia/linux/ac_linux_app_call.h"
#include "ardia/linux/ac_linux_app_extension_view.h"
#include "ardia/linux/ac_linux_app_launch_policy.h"
#include "ardia/linux/ac_linux_component_extension_policy.h"
#include "ardia/linux/ac_linux_extension_service.h"
#include "ardia/linux/ac_linux_extensions.h"
#include "ardia/linux/ac_linux_fd_watch.h"
#include "ardia/linux/ac_linux_hosted_frame_view.h"
#include "ardia/linux/ac_linux_launch_config.h"
#include "ardia/linux/ac_linux_launch_urls.h"
#include "ardia/linux/ac_linux_main_world_evaluation.h"
#include "ardia/linux/ac_linux_page_holes.h"
#include "ardia/linux/ac_linux_page_shortcuts.h"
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
#include "third_party/blink/public/common/input/web_keyboard_event.h"
#include "third_party/blink/public/common/page/page_zoom.h"
#include "third_party/skia/include/core/SkColor.h"
#include "ui/aura/env.h"
#include "ui/aura/window.h"
#include "ui/base/base_window.h"
#include "ui/base/clipboard/clipboard.h"
#include "ui/base/clipboard/scoped_clipboard_writer.h"
#include "ui/base/data_transfer_policy/data_transfer_endpoint.h"
#include "ui/base/mojom/window_show_state.mojom.h"
#include "ui/base/page_transition_types.h"
#include "ui/base/window_open_disposition.h"
#include "ui/events/event.h"
#include "ui/events/event_handler.h"
#include "ui/events/keycodes/keyboard_codes.h"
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

namespace ardiacore {

namespace {

using linux_app::AppExtensionView;
using linux_app::AppExtensionViewKind;
using linux_app::AppLifecycle;
using linux_app::AppPhase;
using linux_app::AsksAppForPageShortcut;
using linux_app::AttachedWindows;
using linux_app::CheckedInt;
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

constexpr char kOfferedPrefix[] = "ardiacore:";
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
constexpr net::CertStatus kCertErrorMask =
    net::CERT_STATUS_ALL_ERRORS &
    ~(net::CERT_STATUS_NO_REVOCATION_MECHANISM |
      net::CERT_STATUS_UNABLE_TO_CHECK_REVOCATION);

std::string SerializeJson(const base::ValueView value) {
  return base::WriteJson(value).value_or("{}");
}

base::DictValue OkDict() {
  base::DictValue result;
  result.Set("ok", true);
  return result;
}

base::DictValue ErrorDict(std::string_view message) {
  base::DictValue result;
  result.Set("error", message);
  return result;
}

std::string StringArg(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

std::optional<int> OptionalIntArg(const base::DictValue& args,
                                  std::string_view key) {
  if (std::optional<int> value = args.FindInt(key)) {
    return *value;
  }
  if (std::optional<double> value = args.FindDouble(key)) {
    return CheckedInt(*value);
  }
  return std::nullopt;
}

std::string KeyboardText(
    const std::array<char16_t, blink::WebKeyboardEvent::kTextLengthCap>& text) {
  size_t length = 0;
  while (length < text.size() && text[length] != 0) {
    ++length;
  }
  return base::UTF16ToUTF8(std::u16string_view(text.data(), length));
}

uint32_t KeyModifiersOf(int blink_modifiers) {
  uint32_t result = 0;
  if (blink_modifiers & blink::WebInputEvent::kCapsLockOn) {
    result |= 1u << 16;
  }
  if (blink_modifiers & blink::WebInputEvent::kShiftKey) {
    result |= 1u << 17;
  }
  if (blink_modifiers & blink::WebInputEvent::kControlKey) {
    result |= 1u << 18;
  }
  if (blink_modifiers & blink::WebInputEvent::kAltKey) {
    result |= 1u << 19;
  }
  if (blink_modifiers & blink::WebInputEvent::kMetaKey) {
    result |= 1u << 20;
  }
  if (blink_modifiers & blink::WebInputEvent::kIsKeyPad) {
    result |= 1u << 21;
  }
  return result;
}

base::DictValue KeyEventDict(const input::NativeWebKeyboardEvent& event,
                             const char* kind) {
  std::string characters = KeyboardText(event.text);
  std::string unmodified = KeyboardText(event.unmodified_text);
  if (unmodified.empty()) {
    if (event.windows_key_code == ui::VKEY_ESCAPE) {
      unmodified = "\x1b";
    } else {
      unmodified = characters;
    }
  }
  if (characters.empty() && event.windows_key_code == ui::VKEY_ESCAPE) {
    characters = "\x1b";
  }
  base::DictValue key_event;
  key_event.Set("kind", kind);
  key_event.Set("keyCode", event.windows_key_code);
  key_event.Set("characters", std::move(characters));
  key_event.Set("charactersIgnoringModifiers", std::move(unmodified));
  key_event.Set("modifiers", static_cast<int>(KeyModifiersOf(event.GetModifiers())));
  key_event.Set(
      "isRepeat",
      (event.GetModifiers() & blink::WebInputEvent::kIsAutoRepeat) != 0);
  return key_event;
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

std::string HexFingerprint(base::span<const uint8_t> bytes) {
  std::string text;
  for (uint8_t byte : bytes) {
    if (!text.empty()) {
      text.push_back(':');
    }
    text += base::StringPrintf("%02X", byte);
  }
  return text;
}

std::string OriginOf(const GURL& url) {
  if (!url.SchemeIsHTTPOrHTTPS() || url.host().empty()) {
    return std::string();
  }
  std::string origin = std::string(url.scheme()) + "://" + std::string(url.host());
  if (url.has_port()) {
    origin += ":" + std::string(url.port());
  }
  return origin;
}

const char* TlsVersionName(int connection_status) {
  switch (net::SSLConnectionStatusToVersion(connection_status)) {
    case net::SSL_CONNECTION_VERSION_TLS1:
      return "TLS 1.0";
    case net::SSL_CONNECTION_VERSION_TLS1_1:
      return "TLS 1.1";
    case net::SSL_CONNECTION_VERSION_TLS1_2:
      return "TLS 1.2";
    case net::SSL_CONNECTION_VERSION_TLS1_3:
      return "TLS 1.3";
    case net::SSL_CONNECTION_VERSION_QUIC:
      return "QUIC";
    default:
      return nullptr;
  }
}

base::DictValue CertPrincipalDict(const net::CertPrincipal& principal) {
  base::ListValue organizations;
  for (const std::string& org : principal.organization_names) {
    organizations.Append(org);
  }
  base::DictValue result;
  result.Set("commonName", principal.common_name);
  result.Set("displayName", principal.GetDisplayName());
  result.Set("organizations", std::move(organizations));
  result.Set("country", principal.country_name);
  return result;
}

base::ListValue CertErrorList(net::CertStatus status) {
  static constexpr std::pair<net::CertStatus, const char*> kErrors[] = {
      {net::CERT_STATUS_COMMON_NAME_INVALID, "nameMismatch"},
      {net::CERT_STATUS_DATE_INVALID, "dateInvalid"},
      {net::CERT_STATUS_AUTHORITY_INVALID, "authorityInvalid"},
      {net::CERT_STATUS_REVOKED, "revoked"},
      {net::CERT_STATUS_INVALID, "invalid"},
      {net::CERT_STATUS_WEAK_SIGNATURE_ALGORITHM, "weakSignature"},
      {net::CERT_STATUS_NON_UNIQUE_NAME, "nonUniqueName"},
      {net::CERT_STATUS_WEAK_KEY, "weakKey"},
      {net::CERT_STATUS_PINNED_KEY_MISSING, "pinnedKeyMissing"},
      {net::CERT_STATUS_NAME_CONSTRAINT_VIOLATION, "nameConstraint"},
      {net::CERT_STATUS_VALIDITY_TOO_LONG, "validityTooLong"},
      {net::CERT_STATUS_CERTIFICATE_TRANSPARENCY_REQUIRED,
       "certificateTransparency"},
  };
  base::ListValue names;
  for (const auto& [bit, name] : kErrors) {
    if (status & bit) {
      names.Append(name);
    }
  }
  return names;
}

base::DictValue SecurityInfoFor(content::WebContents* contents) {
  base::DictValue info;
  if (!contents) {
    info.Set("level", "none");
    return info;
  }
  content::NavigationEntry* entry = contents->GetController().GetVisibleEntry();
  const GURL url = entry ? entry->GetURL() : contents->GetVisibleURL();
  const std::string origin = OriginOf(url);
  info.Set("url", url.spec());
  info.Set("origin", origin.empty() ? base::Value() : base::Value(origin));
  if (url.SchemeIs("http") || url.SchemeIs("ws")) {
    info.Set("level", "insecure");
    return info;
  }
  if (!url.SchemeIs("https") && !url.SchemeIs("wss")) {
    info.Set("level", !url.is_empty() && url != GURL("about:blank") ? "local" : "none");
    return info;
  }
  if (!entry) {
    info.Set("level", "none");
    return info;
  }
  const content::SSLStatus& ssl = entry->GetSSL();
  const net::CertStatus errors = ssl.cert_status & kCertErrorMask;
  const int content_status = ssl.content_status;
  const char* level = "secure";
  if (errors || !ssl.certificate) {
    level = "certificateError";
  } else if (content_status &
             (content::SSLStatus::RAN_INSECURE_CONTENT |
              content::SSLStatus::DISPLAYED_INSECURE_CONTENT |
              content::SSLStatus::RAN_CONTENT_WITH_CERT_ERRORS |
              content::SSLStatus::DISPLAYED_CONTENT_WITH_CERT_ERRORS)) {
    level = "mixed";
  }
  info.Set("level", level);
  info.Set("certificateErrors", CertErrorList(errors));
  if (content_status & (content::SSLStatus::RAN_INSECURE_CONTENT |
                        content::SSLStatus::RAN_CONTENT_WITH_CERT_ERRORS)) {
    info.Set("mixedContent", "ran");
  } else if (content_status &
             (content::SSLStatus::DISPLAYED_INSECURE_CONTENT |
              content::SSLStatus::DISPLAYED_CONTENT_WITH_CERT_ERRORS)) {
    info.Set("mixedContent", "displayed");
  } else {
    info.Set("mixedContent", base::Value());
  }
  info.Set("isEV", (ssl.cert_status & net::CERT_STATUS_IS_EV) != 0);
  if (const char* tls = TlsVersionName(ssl.connection_status)) {
    info.Set("protocol", tls);
  }
  if (const net::X509Certificate* cert = ssl.certificate.get()) {
    const net::SHA256HashValue sha256 =
        net::X509Certificate::CalculateFingerprint256(cert->cert_buffer());
    base::DictValue cert_info;
    cert_info.Set("subject", CertPrincipalDict(cert->subject()));
    cert_info.Set("issuer", CertPrincipalDict(cert->issuer()));
    cert_info.Set("validFrom", cert->valid_start().InMillisecondsFSinceUnixEpoch());
    cert_info.Set("validUntil", cert->valid_expiry().InMillisecondsFSinceUnixEpoch());
    cert_info.Set("chainLength",
                  static_cast<int>(cert->intermediate_buffers().size() + 1));
    cert_info.Set("serialNumber", HexFingerprint(cert->serial_number()));
    cert_info.Set("sha256", HexFingerprint(sha256));
    info.Set("certificate", std::move(cert_info));
  }
  return info;
}

base::DictValue MediaStateFor(content::WebContents* contents) {
  base::DictValue data;
  if (!contents) {
    data.Set("playing", false);
    data.Set("audible", false);
    data.Set("muted", false);
    return data;
  }
  bool playing = contents->IsCurrentlyAudible();
  if (auto* helper = RecentlyAudibleHelper::FromWebContents(contents)) {
    playing = helper->WasRecentlyAudible();
  }
  data.Set("playing", playing);
  data.Set("audible", contents->IsCurrentlyAudible());
  data.Set("muted", contents->IsAudioMuted());
  return data;
}

struct ParsedDesktopProfile {
  std::string directory;
  bool off_the_record = false;
};

bool SafeProfileDirectoryComponent(std::string_view name) {
  return !name.empty() && name != "." && name != ".." &&
         name.find('/') == std::string_view::npos &&
         name.find('\\') == std::string_view::npos &&
         name.find('\0') == std::string_view::npos;
}

std::optional<ParsedDesktopProfile> ParseDesktopProfile(std::string_view name) {
  ParsedDesktopProfile parsed;
  std::string_view original = name;
  if (const size_t at = name.find('@'); at != std::string_view::npos) {
    parsed.off_the_record = true;
    original = name.substr(at + 1);
  }
  if (original.empty() || original == "Default") {
    parsed.directory = "Default";
    return parsed;
  }
  if (original.starts_with("Profile ")) {
    if (!SafeProfileDirectoryComponent(original)) {
      return std::nullopt;
    }
    parsed.directory = std::string(original);
    return parsed;
  }
  if (!SafeProfileDirectoryComponent(original)) {
    return std::nullopt;
  }
  parsed.directory = "Profile " + std::string(original);
  return parsed;
}

std::string DesktopNameOfProfilePath(const base::FilePath& path) {
  const std::string base_name = path.BaseName().value();
  if (base_name.empty() || base_name == "Default") {
    return std::string();
  }
  constexpr std::string_view kProfilePrefix = "Profile ";
  if (base_name.starts_with(kProfilePrefix)) {
    return base_name.substr(kProfilePrefix.size());
  }
  return base_name;
}

std::string DesktopNameOfProfile(Profile* profile) {
  if (!profile) {
    return std::string();
  }
  const std::string original =
      DesktopNameOfProfilePath(profile->GetOriginalProfile()->GetPath());
  return profile->IsOffTheRecord() ? "@" + original : original;
}

base::FilePath DesktopProfilePath(ProfileManager* manager,
                                  const ParsedDesktopProfile& parsed) {
  return parsed.directory == "Default"
             ? manager->user_data_dir().Append(
                   ProfileManager::GetInitialProfileDir())
             : manager->user_data_dir().AppendASCII(parsed.directory);
}

void ResolveDesktopProfile(std::string_view name,
                           bool create_otr_if_needed,
                           base::OnceCallback<void(Profile*)> done) {
  ProfileManager* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  if (!manager) {
    std::move(done).Run(nullptr);
    return;
  }
  const std::optional<ParsedDesktopProfile> parsed = ParseDesktopProfile(name);
  if (!parsed) {
    std::move(done).Run(nullptr);
    return;
  }
  const base::FilePath path = DesktopProfilePath(manager, *parsed);
  if (parsed->off_the_record && !create_otr_if_needed) {
    Profile* loaded = manager->GetProfileByPath(path);
    std::move(done).Run(loaded ? loaded->GetPrimaryOTRProfile(false) : nullptr);
    return;
  }
  auto finish = base::BindOnce(
      [](bool off_the_record, bool create_otr,
         base::OnceCallback<void(Profile*)> callback, Profile* profile) {
        if (profile && off_the_record) {
          profile = profile->GetPrimaryOTRProfile(create_otr);
        }
        std::move(callback).Run(profile);
      },
      parsed->off_the_record, create_otr_if_needed, std::move(done));
  if (Profile* loaded = manager->GetProfileByPath(path)) {
    std::move(finish).Run(loaded);
    return;
  }
  manager->CreateProfileAsync(path, std::move(finish));
}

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

std::optional<base::DictValue> ManifestWithUsableKey(
    const base::FilePath& manifest) {
  std::string text;
  if (!base::ReadFileToStringWithMaxSize(
          manifest, &text, linux_app::component_extension::kManifestLimit)) {
    return std::nullopt;
  }
  std::optional<base::DictValue> parsed =
      base::JSONReader::ReadDict(text, base::JSON_PARSE_CHROMIUM_EXTENSIONS);
  if (!parsed) {
    return std::nullopt;
  }
  const std::string* key = parsed->FindString("key");
  std::string raw_key;
  if (!key || key->empty() ||
      !extensions::Extension::ParsePEMKeyBytes(*key, &raw_key) ||
      raw_key.empty() ||
      !crx_file::id_util::IdIsValid(crx_file::id_util::GenerateId(raw_key))) {
    return std::nullopt;
  }
  return parsed;
}

struct CheckedComponentExtension {
  base::FilePath root;
  base::DictValue manifest;
};

std::optional<CheckedComponentExtension> BundledComponentExtension(
    std::string requested) {
  namespace policy = linux_app::component_extension;
  const base::FilePath path(requested);
  if (!path.IsAbsolute() || path.ReferencesParent()) {
    return std::nullopt;
  }
  const std::optional<base::FilePath> folder = BundledExtensionsFolder();
  std::optional<base::FilePath> root = CanonicalPath(path);
  if (!folder || !root ||
      !policy::InsideFolder(folder->value(), root->value()) ||
      !base::DirectoryExists(*root)) {
    return std::nullopt;
  }
  const std::optional<base::FilePath> manifest_path =
      CanonicalPath(root->Append(policy::kManifestName));
  if (!manifest_path ||
      !policy::IsManifestOf(root->value(), manifest_path->value()) ||
      base::DirectoryExists(*manifest_path)) {
    return std::nullopt;
  }
  std::optional<base::DictValue> manifest =
      ManifestWithUsableKey(*manifest_path);
  if (!manifest) {
    return std::nullopt;
  }
  return CheckedComponentExtension{std::move(*root), std::move(*manifest)};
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

class AppTabObserver
    : public content::WebContentsObserver,
      public content::WebContentsUserData<AppTabObserver>,
      public favicon::FaviconDriverObserver,
      public find_in_page::FindResultObserver,
      public zoom::ZoomObserver,
      public blocked_content::UrlListManager::Observer {
 public:
  explicit AppTabObserver(content::WebContents* contents);
  ~AppTabObserver() override;

  static AppTabObserver* Bind(content::WebContents* contents, std::string key);
  static int TabIdOf(content::WebContents* contents);

  const std::string& key() const { return key_; }
  void ReleaseKey() { key_.clear(); }
  bool closed_by_host() const { return closed_by_host_; }
  void set_closed_by_host() { closed_by_host_ = true; }
  void WatchOpeningBlank(int64_t navigation_id);
  bool OnlyShowedOpeningBlank() const;
  void NoteNavigation();
  void NoteLoadingChange();
  void NoteHistoryChange();
  void NotifyDiscardedIfNeeded();
  void Send(std::string_view name, base::DictValue data);
  void SendZoom(bool user);

 private:
  friend class content::WebContentsUserData<AppTabObserver>;

  void ObserveHelpers();
  blocked_content::PopupBlockerTabHelper* LivePopups();
  void SendNavigation();
  void SendPendingNavigation();
  void SendProgress(double progress);
  void CheckSecurity();
  void OnRecentlyAudibleChanged(bool was_recently_audible);
  void SendBlockedPopup(int32_t popup_id, base::DictValue popup);

  void OnVisibilityChanged(content::Visibility visibility) override;
  void DidStartNavigation(content::NavigationHandle* handle) override;
  void DidFinishNavigation(content::NavigationHandle* handle) override;
  void DidStartLoading() override;
  void DidStopLoading() override;
  void LoadProgressChanged(double progress) override;
  void TitleWasSet(content::NavigationEntry* entry) override;
  void DidChangeThemeColor() override;
  void DidChangeVisibleSecurityState() override;
  void NavigationListPruned(const content::PrunedDetails& details) override;
  void NavigationEntriesDeleted() override;
  void DidUpdateAudioMutingState(bool muted) override;
  void MediaPictureInPictureChanged(bool active) override;
  void OnWebContentsFocused(content::RenderWidgetHost* host) override;
  void PrimaryMainFrameRenderProcessGone(base::TerminationStatus status) override;
  void WasDiscarded() override;
  void OnPageScaleFactorChanged(float page_scale_factor) override;
  void DidToggleFullscreenModeForTab(bool entered_fullscreen,
                                     bool will_cause_resize) override;
  void WebContentsDestroyed() override;

  void OnFaviconUpdated(favicon::FaviconDriver* favicon_driver,
                        NotificationIconType notification_icon_type,
                        const GURL& icon_url,
                        bool icon_url_changed,
                        const gfx::Image& image) override;
  void OnFindResultAvailable(content::WebContents* contents) override;
  void OnFindTabHelperDestroyed(find_in_page::FindTabHelper* helper) override;
  void OnZoomChanged(const zoom::ZoomController::ZoomChangedEventData& data) override;
  void OnZoomControllerDestroyed(zoom::ZoomController* controller) override;
  void BlockedUrlAdded(int32_t popup_id, const GURL& url) override;

  std::string key_;
  bool closed_by_host_ = false;
  bool navigation_pending_ = false;
  bool left_by_download_ = false;
  bool discarded_ = false;
  bool fullscreen_ = false;
  int http_status_ = 0;
  ardia::LoadSignals load_signals_;
  int64_t opening_navigation_id_ = 0;
  int opening_entry_id_ = 0;
  double pinch_scale_ = 1.0;
  std::string last_security_json_;
  raw_ptr<find_in_page::FindTabHelper> find_helper_ = nullptr;
  raw_ptr<zoom::ZoomController> zoom_ = nullptr;
  raw_ptr<blocked_content::PopupBlockerTabHelper, DisableDanglingPtrDetection> popups_ =
      nullptr;
  base::CallbackListSubscription audible_subscription_;
  base::ScopedObservation<favicon::FaviconDriver, favicon::FaviconDriverObserver>
      favicon_observation_{this};
  base::WeakPtrFactory<AppTabObserver> weak_factory_{this};

  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(AppTabObserver);

class PageShortcutHandler : public ui::EventHandler {
 public:
  void OnKeyEvent(ui::KeyEvent* event) override;
};

class LinuxAppHost : public BrowserCollectionObserver,
                     public TabStripModelObserver {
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
    g_ardia_linux_hosts_normal_windows = true;
    g_ardia_linux_window_class = &HostedPageWindowClass;
    g_ardia_linux_frame_view = &CreateLinuxHostedFrameView;
    g_ardia_linux_before_shutdown = &StopLinuxAppHost;
    g_ardia_linux_defer_quit = []() { return TheHost().DeferQuitIfAsked(); };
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
    g_ardia_keeps_window_without_tabs = [](const BrowserWindowInterface* browser) {
      return TheHost().KeepsBrowser(browser);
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
    ac_engine_set_event_sink(&LinuxAppHost::OnEngineServiceEvent, nullptr);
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
    TabStripModelObserver::StopObservingAll(this);
    hosted_.clear();
    foreign_.clear();
    popup_browsers_.clear();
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
    keyboard_wanted_.erase(window_handle);
    extension_view_browsers_.erase(window_handle);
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
    const bool window_requested = ardia::TakeLinuxWindowRequest();
    base::ListValue urls;
    for (std::string& url : ardia::TakeLinuxOpenUrls()) {
      urls.Append(std::move(url));
    }
    if (!urls.empty()) {
      base::DictValue payload;
      payload.Set("event", "openUrls");
      payload.Set("urls", std::move(urls));
      Emit("bridge", std::move(payload));
    }
    if (window_requested) {
      Emit("bridge", base::DictValue().Set("event", "openWindow"));
    }
  }

  void TabDestroyed(AppTabObserver* observer) {
    if (!observer || observer->key().empty()) {
      return;
    }
    auto found = tabs_.find(observer->key());
    if (found != tabs_.end() && found->second == observer->web_contents()) {
      tabs_.erase(found);
    }
  }

 private:
  struct HostedBrowser {
    uint64_t parent = 0;
    raw_ptr<Profile> profile = nullptr;
    std::string owner_key;
    std::string shown;
    FrameRect place;
    bool app_owned_placement = false;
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

  struct Offer {
    base::WeakPtr<content::WebContents> contents;
    uint64_t parent = 0;
    bool heard = false;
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
    pending_terminate_attempt_.reset();
    quit_committed_ = true;
    TheLifecycle().FinishStop();
    DetachAllWindows();
    StopWatchingBrowsers();
    weak_factory_.InvalidateWeakPtrs();
    keep_alive_.reset();
    g_ardia_linux_defer_quit = nullptr;
    g_ardia_linux_before_shutdown = nullptr;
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
  }

  void ReleaseKeepAliveForQuit() { keep_alive_.reset(); }

  void RunEngineServiceCall(std::string name,
                            bool off_the_record,
                            ardia::Secret args,
                            std::unique_ptr<AppReply> reply,
                            Profile* profile) {
    if (!profile) {
      reply->SendError("profile not loaded");
      return;
    }
    const std::string directory =
        profile->GetOriginalProfile()->GetPath().value();
    if (!off_the_record) {
      ac_engine_call(name.c_str(), directory.c_str(), args.value().c_str(),
                     &LinuxAppHost::ServiceReplyTrampoline, reply.release());
      return;
    }
    std::optional<base::Value> parsed =
        base::JSONReader::Read(args.value(), base::JSON_PARSE_RFC);
    if (!parsed || !parsed->is_dict()) {
      if (parsed) {
        ardia::Cleanse(*parsed);
      }
      reply->SendError("bad arguments");
      return;
    }
    parsed->GetDict().Set("offTheRecord", true);
    std::string marked = SerializeJson(parsed->GetDict());
    ardia::Cleanse(*parsed);
    ac_engine_call(name.c_str(), directory.c_str(), marked.c_str(),
                   &LinuxAppHost::ServiceReplyTrampoline, reply.release());
    ardia::Cleanse(marked);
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
  }

  content::WebContents* FindTab(const std::string& key) const {
    auto found = tabs_.find(key);
    return found == tabs_.end() ? nullptr : found->second.get();
  }

  Browser* BrowserOf(content::WebContents* contents) const {
    return contents ? static_cast<Browser*>(
                          GlobalBrowserCollection::GetInstance()
                              ->FindBrowserWithTab(contents))
                    : nullptr;
  }

  Browser* OwnerOf(const TabStripModel* model) const {
    for (const auto& [browser, hosted] : hosted_) {
      if (browser->GetTabStripModel() == model) {
        return browser;
      }
    }
    for (Browser* browser : foreign_) {
      if (browser->GetTabStripModel() == model) {
        return browser;
      }
    }
    return nullptr;
  }

  std::optional<int> ParseOfferId(const std::string& adopt) const {
    const std::string_view prefix = kOfferedPrefix;
    if (!adopt.starts_with(prefix)) {
      return std::nullopt;
    }
    int id = 0;
    if (!base::StringToInt(adopt.substr(prefix.size()), &id)) {
      return std::nullopt;
    }
    return id;
  }

  content::WebContents* FindOffered(const std::string& adopt) const {
    const std::optional<int> id = ParseOfferId(adopt);
    if (!id) {
      return nullptr;
    }
    auto found = offers_.find(*id);
    if (found == offers_.end()) {
      return nullptr;
    }
    content::WebContents* contents = found->second.contents.get();
    if (!contents) {
      return nullptr;
    }
    const AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (observer && (observer->closed_by_host() || !observer->key().empty())) {
      return nullptr;
    }
    return contents;
  }

  Browser* NewPage(uint64_t parent, Profile* profile) {
    if (PrefService* prefs = profile->GetPrefs()) {
      if (prefs->FindPreference("helium.browser.rounded_frame")) {
        prefs->SetBoolean("helium.browser.rounded_frame", false);
      }
    }
    Browser* browser = nullptr;
    {
      base::AutoReset<bool> creating(&creating_browser_, true);
      BrowserWindowCreateParams params(BrowserWindowInterface::TYPE_NORMAL,
                                       *profile, true);
      params.omit_from_session_restore = true;
      params.should_trigger_session_restore = false;
      params.initial_bounds = gfx::Rect(0, 0, 1280, 800);
      params.initial_show_state = ui::mojom::WindowShowState::kNormal;
      browser = static_cast<Browser*>(CreateBrowserWindow(std::move(params)));
    }
    if (!browser) {
      return nullptr;
    }
    HostedBrowser hosted;
    hosted.parent = parent;
    hosted.profile = profile;
    hosted_[browser] = hosted;
    browser->GetTabStripModel()->AddObserver(this);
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
    TabStripModel* source = from->GetTabStripModel();
    const int index = source->GetIndexOfWebContents(contents);
    if (index == TabStripModel::kNoTab) {
      return false;
    }
    auto found = hosted_.find(from);
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (found != hosted_.end() && observer &&
        found->second.shown == observer->key()) {
      HidePage(from, found->second, false);
    }
    base::AutoReset<bool> moving(&moving_tab_, true);
    std::unique_ptr<tabs::TabModel> moved = source->DetachTabAtForInsertion(index);
    if (!moved) {
      return false;
    }
    TabStripModel* dest = target->GetTabStripModel();
    dest->InsertDetachedTabAt(dest->count(), std::move(moved),
                              AddTabTypes::ADD_NONE);
    return true;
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
      return true;
    }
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

  void NoteShownTabLeft(Browser* browser, content::WebContents* shown) {
    NoteTabShownByHost(shown, false);
    shown->UpdateWebContentsVisibility(content::Visibility::HIDDEN);
    performance_manager::PageLiveStateDecorator::SetIsActiveTab(shown, false);
    if (ExclusiveAccessManager* manager = ExclusiveAccessManager::From(browser)) {
      manager->OnTabDeactivated(shown);
    }
  }

  void HidePage(Browser* browser, HostedBrowser& hosted, bool reparent_to_root) {
    if (hosted.parent != 0) {
      auto wanted = keyboard_wanted_.find(hosted.parent);
      if (wanted != keyboard_wanted_.end() && wanted->second == hosted.shown) {
        keyboard_wanted_.erase(wanted);
      }
    }
    if (content::WebContents* shown = FindTab(hosted.shown)) {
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
      if (!StaysWhereOpened(offered, parent) &&
          !PlaceTabInParent(offered, parent, key)) {
        reply.SendError("the offered tab could not move");
        return;
      }
      offers_.erase(*adopt_id);
      tabs_[key] = offered;
      AppTabObserver* observer = AppTabObserver::Bind(offered, key);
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
                       key, url, container, names_partition, parent,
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
    content::WebContents* contents = nullptr;
    int64_t opening_navigation_id = 0;
    {
      base::AutoReset<bool> creating(&creating_tab_, true);
      const GURL target(url.empty() ? "about:blank" : url);
      std::unique_ptr<content::WebContents> isolated;
      if (!container.empty()) {
        isolated = ardia::NewContainerContents(profile, container, target);
        if (!isolated) {
          CloseNewPage(browser);
          reply.SendError("the container partition is unavailable");
          return;
        }
      }
      NavigateParams params =
          isolated ? NavigateParams(browser, std::move(isolated))
                   : NavigateParams(browser, target, ui::PAGE_TRANSITION_TYPED);
      params.disposition = WindowOpenDisposition::kNewBackgroundTab;
      params.window_action = NavigateParams::WindowAction::kNoAction;
      base::WeakPtr<content::NavigationHandle> opening = Navigate(&params);
      if (opening) {
        opening_navigation_id = opening->GetNavigationId();
      }
      contents = params.navigated_or_inserted_contents;
    }
    if (!contents) {
      CloseNewPage(browser);
      reply.SendError("the tab did not open");
      return;
    }
    hosted_[browser].owner_key = key;
    tabs_[key] = contents;
    AppTabObserver* observer = AppTabObserver::Bind(contents, key);
    if (url.empty()) {
      observer->WatchOpeningBlank(opening_navigation_id);
    }
    observer->NoteNavigation();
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
      }
    }
    hosted.shown = key;
    performance_manager::PageLiveStateDecorator::SetIsActiveTab(contents, true);
    NoteTabInShownSlot(contents);
    NoteTabShownByHost(contents, true);
    contents->UpdateWebContentsVisibility(content::Visibility::VISIBLE);
    return OkDict();
  }

  base::DictValue CloseTab(const base::DictValue& args) {
    const std::string key = StringArg(args, "key");
    if (extension_views_.erase(key) > 0) {
      return OkDict();
    }
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      return OkDict();
    }
    Browser* browser = BrowserOf(contents);
    TabStripModel* model = browser ? browser->GetTabStripModel() : nullptr;
    const int index =
        model ? model->GetIndexOfWebContents(contents) : TabStripModel::kNoTab;
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (!browser || index == TabStripModel::kNoTab) {
      auto found = browser ? hosted_.find(browser) : hosted_.end();
      if (found != hosted_.end() && found->second.shown == key) {
        HidePage(browser, found->second, false);
      }
      tabs_.erase(key);
      if (observer) {
        observer->set_closed_by_host();
        observer->ReleaseKey();
      }
      return OkDict();
    }
    const bool kept_for_reopen =
        !(observer && observer->OnlyShowedOpeningBlank());
    base::AutoReset<raw_ptr<content::WebContents>> closing(
        &closing_tab_by_host_, contents);
    model->CloseWebContentsAt(
        index, TabCloseTypes::CLOSE_USER_GESTURE |
                   (kept_for_reopen ? TabCloseTypes::CLOSE_CREATE_HISTORICAL_TAB
                                    : TabCloseTypes::CLOSE_NONE));
    return OkDict();
  }

  base::DictValue DiscardOffer(const base::DictValue& args) {
    content::WebContents* contents = FindOffered(StringArg(args, "adopt"));
    if (!contents) {
      return OkDict();
    }
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (observer && !observer->key().empty()) {
      return ErrorDict("the tab is in use");
    }
    CloseOffered(contents);
    return OkDict();
  }

  void CloseOffered(content::WebContents* contents) {
    offers_.erase(AppTabObserver::TabIdOf(contents));
    AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
    if (observer && !observer->key().empty()) {
      return;
    }
    Browser* browser = BrowserOf(contents);
    if (!browser) {
      return;
    }
    TabStripModel* model = browser->GetTabStripModel();
    const int index = model->GetIndexOfWebContents(contents);
    if (index != TabStripModel::kNoTab) {
      model->CloseWebContentsAt(index, TabCloseTypes::CLOSE_NONE);
    }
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
    base::DictValue result;
    const std::string version(version_info::GetVersionNumber());
    result.Set("chromium", version);
    result.Set("chromiumVersion", version);
    if (g_browser_process && g_browser_process->profile_manager()) {
      result.Set("userDataDir",
                 g_browser_process->profile_manager()->user_data_dir().value());
    } else {
      result.Set("userDataDir", "");
    }
    result.Set("launchArgs", LaunchArgsList());
    int private_sessions = 0;
    if (g_browser_process && g_browser_process->profile_manager()) {
      for (Profile* profile :
           g_browser_process->profile_manager()->GetLoadedProfiles()) {
        if (profile && profile->HasPrimaryOTRProfile()) {
          ++private_sessions;
        }
      }
    }
    result.Set("privateSessions", private_sessions);
    result.Set("tabContainers", true);
    result.Set("pageWindows", static_cast<int>(hosted_.size()));
    result.Set("popupBrowsers", static_cast<int>(popup_browsers_.size()));
    result.Set("offers", static_cast<int>(offers_.size()));
    result.Set("testInstance", TestInstance());
    result.Set("keyboardPage", KeyboardPage());
    result.Set("keyboardMayMove", !BackgroundInstance());
    base::ListValue wanted;
    for (const auto& [parent, key] : keyboard_wanted_) {
      wanted.Append(key);
    }
    result.Set("keyboardWanted", std::move(wanted));
    result.Set("keepAlive", keep_alive_ != nullptr);
    result.Set("askBeforeTerminating", ask_before_terminating_);
    return result;
  }

  base::DictValue ListTabs() const {
    base::ListValue tabs;
    for (const auto& [key, contents] : tabs_) {
      if (!contents) {
        continue;
      }
      base::DictValue tab;
      tab.Set("key", key);
      tab.Set("tab", AppTabObserver::TabIdOf(contents));
      tab.Set("url", contents->GetVisibleURL().spec());
      tab.Set("title", base::UTF16ToUTF8(contents->GetTitle()));
      tab.Set("loading", contents->IsLoading());
      tab.Set("discarded", contents->WasDiscarded());
      tab.Set("visible", contents->GetVisibility() == content::Visibility::VISIBLE);
      tab.Set("session", 0);
      Browser* browser = BrowserOf(contents);
      auto found = browser ? hosted_.find(browser) : hosted_.end();
      tab.Set("shown", found != hosted_.end() && found->second.shown == key);
      const uint32_t xid = X11WindowOf(browser);
      const std::optional<WindowGeometry> geom =
          xid ? X11WindowGeometry(xid) : std::nullopt;
      tab.Set("windowVisible", geom && geom->mapped);
      tab.Set("left", geom ? geom->x : 0);
      tab.Set("top", geom ? geom->y : 0);
      tab.Set("width", geom ? geom->width : 0);
      tab.Set("height", geom ? geom->height : 0);
      tabs.Append(std::move(tab));
    }
    base::DictValue result;
    result.Set("tabs", std::move(tabs));
    return result;
  }

  void DispatchTabCall(const base::DictValue& args, AppReply reply) {
    const std::string key = StringArg(args, "key");
    content::WebContents* contents = FindTab(key);
    if (!contents) {
      reply.SendError("no such tab");
      return;
    }
    const std::string method = StringArg(args, "method");
    content::NavigationController& controller = contents->GetController();
    if (method == "loadUrl") {
      const bool user_initiated = args.FindBool("userInitiated").value_or(false);
      content::NavigationController::LoadURLParams params(
          GURL(StringArg(args, "url")));
      params.transition_type =
          user_initiated
              ? ui::PageTransitionFromInt(ui::PAGE_TRANSITION_TYPED |
                                          ui::PAGE_TRANSITION_FROM_ADDRESS_BAR)
              : ui::PAGE_TRANSITION_AUTO_TOPLEVEL;
      params.has_user_gesture = user_initiated;
      AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
      if (observer && observer->OnlyShowedOpeningBlank()) {
        params.should_replace_current_entry = true;
      }
      controller.LoadURLWithParams(params);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "goBack") {
      if (controller.CanGoBack()) {
        controller.GoBack();
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "goForward") {
      if (controller.CanGoForward()) {
        controller.GoForward();
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "goToOffset") {
      if (const std::optional<int> offset = OptionalIntArg(args, "offset")) {
        if (controller.CanGoToOffset(*offset)) {
          controller.GoToOffset(*offset);
        }
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "reload") {
      controller.Reload(content::ReloadType::NORMAL, true);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "forceReload") {
      controller.Reload(content::ReloadType::BYPASSING_CACHE, true);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "stopLoading") {
      contents->Stop();
      reply.SendDict(OkDict());
      return;
    }
    if (method == "setMuted") {
      contents->SetAudioMuted(args.FindBool("muted").value_or(false));
      reply.SendDict(OkDict());
      return;
    }
    if (method == "focus") {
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
      contents->Focus();
      reply.SendDict(OkDict());
      return;
    }
    if (method == "find") {
      if (auto* helper = find_in_page::FindTabHelper::FromWebContents(contents)) {
        helper->StartFinding(base::UTF8ToUTF16(StringArg(args, "text")),
                             args.FindBool("forward").value_or(true), false,
                             true);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "stopFinding") {
      if (auto* helper = find_in_page::FindTabHelper::FromWebContents(contents)) {
        helper->StopFinding(find_in_page::SelectionAction::kClear);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "zoomStep") {
      const std::string direction = StringArg(args, "direction");
      content::PageZoom action = content::PAGE_ZOOM_RESET;
      if (direction == "in") {
        action = content::PAGE_ZOOM_IN;
      } else if (direction == "out") {
        action = content::PAGE_ZOOM_OUT;
      }
      zoom::PageZoom::Zoom(contents, action);
      if (AppTabObserver* observer = AppTabObserver::FromWebContents(contents)) {
        observer->SendZoom(true);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "navigationEntries") {
      base::ListValue entries;
      const int current = controller.GetCurrentEntryIndex();
      for (int i = 0; i < controller.GetEntryCount(); ++i) {
        content::NavigationEntry* entry = controller.GetEntryAtIndex(i);
        base::DictValue item;
        item.Set("index", i);
        item.Set("url", entry->GetVirtualURL().spec());
        item.Set("title", base::UTF16ToUTF8(entry->GetTitleForDisplay()));
        item.Set("current", i == current);
        entries.Append(std::move(item));
      }
      base::DictValue result;
      result.Set("entries", std::move(entries));
      reply.SendDict(std::move(result));
      return;
    }
    if (method == "getSecurityInfo") {
      reply.SendDict(SecurityInfoFor(contents));
      return;
    }
    if (method == "showDevTools") {
      DevToolsWindow::OpenDevToolsWindow(
          contents, DevToolsToggleAction::Show(),
          DevToolsOpenedByAction::kMainMenuOrMainShortcut);
      reply.SendDict(OkDict());
      return;
    }
    if (method == "openBlockedPopup") {
      int32_t popup_id = 0;
      if (base::StringToInt(StringArg(args, "id"), &popup_id)) {
        if (auto* helper =
                blocked_content::PopupBlockerTabHelper::FromWebContents(contents)) {
          helper->ShowBlockedPopup(popup_id,
                                   WindowOpenDisposition::kNewForegroundTab);
        }
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "discard") {
      auto* unit = resource_coordinator::TabLifecycleUnitExternal::FromWebContents(
          contents);
      const bool discarded =
          unit && unit->DiscardTab(::mojom::LifecycleUnitDiscardReason::EXTERNAL);
      base::DictValue result;
      result.Set("outcome", discarded ? "discarded" : "kept");
      reply.SendDict(std::move(result));
      return;
    }
    if (method == "sleepIfHidden") {
      const double seconds = args.FindDouble("seconds").value_or(0.0);
      base::ListValue kept = SleepLinuxTabIfHidden(contents, seconds);
      base::DictValue result;
      result.Set("keptBy", std::move(kept));
      reply.SendDict(std::move(result));
      return;
    }
    if (method == "setFrozen") {
      contents->SetPageFrozen(args.FindBool("frozen").value_or(false));
      reply.SendDict(OkDict());
      return;
    }
    if (method == "executeJavaScript") {
      if (content::RenderFrameHost* frame = contents->GetPrimaryMainFrame()) {
        frame->ExecuteJavaScriptInIsolatedWorld(
            base::UTF8ToUTF16(StringArg(args, "code")), base::NullCallback(),
            1);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (method == "evaluate") {
      EvaluateTabScript(contents, StringArg(args, "code"), false,
                        std::move(reply));
      return;
    }
    reply.SendError("unsupported");
  }

  void EvaluateTabScript(content::WebContents* contents,
                         const std::string& code,
                         bool v2_shape,
                         AppReply reply) {
    content::RenderFrameHost* frame =
        contents ? contents->GetPrimaryMainFrame() : nullptr;
    if (!frame || !frame->IsRenderFrameLive()) {
      base::DictValue result;
      result.Set(v2_shape ? "json" : "result", base::Value());
      reply.SendDict(std::move(result));
      return;
    }
    EvaluateInMainWorld(
        contents, code,
        base::BindOnce(
            [](bool use_v2, AppReply done, std::optional<std::string> json) {
              base::DictValue out;
              if (json) {
                out.Set(use_v2 ? "json" : "result", std::move(*json));
              } else {
                out.Set(use_v2 ? "json" : "result", base::Value());
              }
              done.SendDict(std::move(out));
            },
            v2_shape, std::move(reply)));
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
    const std::string op = StringArg(args, "op");
    if (op == "executeExtensionAction") {
      base::ListValue values;
      values.Append(StringArg(args, "extensionId"));
      const std::string shown = ardia::LinuxExecuteExtensionAction(contents, values);
      if (shown.empty()) {
        reply.SendError("executeExtensionAction requires an extension id");
        return;
      }
      NoteExtensionViewBrowser(BrowserOf(contents));
      reply.SendValue(base::Value(shown));
      return;
    }
    if (op == "actionStates") {
      const base::ListValue* ids = args.FindList("ids");
      std::optional<base::DictValue> states =
          ids ? ardia::LinuxExtensionActionStates(contents, *ids) : std::nullopt;
      if (!states) {
        reply.SendError("actionStates requires at most 64 extension ids");
        return;
      }
      reply.SendDict(std::move(*states));
      return;
    }
    if (op == "sidePanelUrl") {
      std::optional<base::Value> url =
          ardia::LinuxExtensionSidePanelUrl(contents, StringArg(args, "extensionId"));
      if (!url) {
        reply.SendError("sidePanelUrl requires an extension id");
        return;
      }
      if (url->is_string()) {
        NoteExtensionViewBrowser(BrowserOf(contents));
      }
      reply.SendValue(*url);
      return;
    }
    if (op == "nativeView") {
      const std::optional<int> which =
          args.contains("which") ? OptionalIntArg(args, "which") : std::optional<int>(0);
      base::DictValue result;
      if (which && *which == 0) {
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
          result.Set("handle", FormatDecimalUint64(handle));
        } else {
          result.Set("handle", base::Value());
        }
      } else {
        result.Set("handle", base::Value());
      }
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "setZoom") {
      if (std::optional<double> factor = args.FindDouble("zoom")) {
        if (*factor > 0.0) {
          zoom::ZoomController::FromWebContents(contents)->SetZoomLevel(
              blink::ZoomFactorToZoomLevel(*factor));
        }
      }
      reply.SendDict(OkDict());
      return;
    }
    if (op == "loadIfNeeded") {
      contents->GetController().LoadIfNecessary();
      reply.SendDict(OkDict());
      return;
    }
    if (op == "closeDevTools") {
      if (Browser* browser = BrowserOf(contents);
          browser && DevToolsWindow::GetInstanceForInspectedWebContents(contents)) {
        DevToolsWindow::ToggleDevToolsWindow(browser,
                                             DevToolsToggleAction::Toggle());
      }
      reply.SendDict(OkDict());
      return;
    }
    if (op == "exitFullscreen") {
      if (contents->IsFullscreen()) {
        contents->ExitFullscreen(false);
      }
      reply.SendDict(OkDict());
      return;
    }
    if (op == "hasLiveFrame") {
      content::RenderFrameHost* frame = contents->GetPrimaryMainFrame();
      reply.SendValue(base::Value(frame && frame->IsRenderFrameLive()));
      return;
    }
    if (op == "discard" || op == "unloadKeepingHistory") {
      auto* unit = resource_coordinator::TabLifecycleUnitExternal::FromWebContents(
          contents);
      const bool discarded =
          unit && unit->DiscardTab(::mojom::LifecycleUnitDiscardReason::EXTERNAL);
      reply.SendValue(base::Value(discarded));
      return;
    }
    if (op == "evaluate") {
      EvaluateTabScript(contents, StringArg(args, "code"), true,
                        std::move(reply));
      return;
    }
    if (op == "sleepIfUnused") {
      const double seconds = args.FindDouble("seconds").value_or(0.0);
      base::ListValue kept = SleepLinuxTabIfUnused(contents, seconds, {});
      base::DictValue result;
      result.Set("keptBy", std::move(kept));
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "wakeIfSleeping") {
      const bool was_discarded = contents->WasDiscarded();
      if (was_discarded) {
        contents->GetController().LoadIfNecessary();
      }
      reply.SendValue(base::Value(was_discarded));
      return;
    }
    reply.SendError("unsupported");
  }

  static void ReadClipboardText(AppReply reply) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&LinuxAppHost::ReadClipboardTextOutsideTheCaller,
                                  std::move(reply)));
  }

  static void ReadClipboardTextOutsideTheCaller(AppReply reply) {
    ui::Clipboard* clipboard = ui::Clipboard::GetForCurrentThread();
    if (!clipboard) {
      reply.SendError("no clipboard");
      return;
    }
    ui::DataTransferEndpoint reader(ui::EndpointType::kDefault,
                                    {.notify_if_restricted = false});
    clipboard->ReadText(
        ui::ClipboardBuffer::kCopyPaste, reader,
        base::BindOnce(
            [](AppReply done, std::u16string text) {
              base::DictValue result;
              result.Set("text", base::UTF16ToUTF8(text));
              done.SendDict(std::move(result));
            },
            std::move(reply)));
  }

  static void WriteClipboardText(const base::DictValue& args, AppReply reply) {
    const std::string* text = args.FindString("text");
    if (!text) {
      reply.SendError("no text");
      return;
    }
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(&LinuxAppHost::WriteClipboardTextOutsideTheCaller,
                       base::UTF8ToUTF16(*text), std::move(reply)));
  }

  static void WriteClipboardTextOutsideTheCaller(std::u16string text,
                                                 AppReply reply) {
    if (!ui::Clipboard::GetForCurrentThread()) {
      reply.SendError("no clipboard");
      return;
    }
    {
      ui::ScopedClipboardWriter writer(ui::ClipboardBuffer::kCopyPaste);
      writer.WriteText(std::move(text));
    }
    reply.SendDict(OkDict());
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
      ReadClipboardText(std::move(reply));
      return;
    }
    if (op == "writeClipboardText") {
      WriteClipboardText(args, std::move(reply));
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
    reply.SendError("unsupported");
  }

  void CloseBrowsersOfProfile(Profile* profile) {
    if (!profile) {
      return;
    }
    std::vector<base::WeakPtr<BrowserWindowInterface>> matching;
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* browser) {
          if (browser && browser->GetProfile() == profile) {
            matching.push_back(browser->GetWeakPtr());
          }
          return true;
        });
    for (const base::WeakPtr<BrowserWindowInterface>& weak : matching) {
      if (weak) {
        ForceCloseBrowser(static_cast<Browser*>(weak.get()));
      }
    }
  }

  void ForceCloseBrowser(Browser* browser) {
    if (auto hosted = hosted_.find(browser); hosted != hosted_.end()) {
      if (!hosted->second.shown.empty()) {
        HidePage(browser, hosted->second, true);
      } else if (const uint32_t xid = X11WindowOf(browser); xid != 0) {
        ReparentX11WindowToRoot(xid);
      }
      hosted_.erase(hosted);
    }
    foreign_.erase(browser);
    popup_browsers_.erase(browser);
    TabStripModel* model = browser->GetTabStripModel();
    for (int index = 0; model && index < model->count(); ++index) {
      content::WebContents* contents = model->GetWebContentsAt(index);
      offers_.erase(AppTabObserver::TabIdOf(contents));
      AppTabObserver* observer = AppTabObserver::FromWebContents(contents);
      if (!observer) {
        continue;
      }
      observer->set_closed_by_host();
      if (!observer->key().empty()) {
        auto tab = tabs_.find(observer->key());
        if (tab != tabs_.end() && tab->second == contents) {
          tabs_.erase(tab);
        }
        observer->ReleaseKey();
      }
    }
    UnloadController::From(browser)->set_force_skip_warning_user_on_close(
        true);
    browser->GetWindow()->Close();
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

  void ReleaseProfile(std::string_view profile_name) {
    ProfileManager* manager =
        g_browser_process ? g_browser_process->profile_manager() : nullptr;
    if (!manager) {
      return;
    }
    const std::optional<ParsedDesktopProfile> parsed =
        ParseDesktopProfile(profile_name);
    if (!parsed || !parsed->off_the_record) {
      return;
    }
    Profile* original =
        manager->GetProfileByPath(DesktopProfilePath(manager, *parsed));
    if (!original) {
      return;
    }
    Profile* otr = original->GetPrimaryOTRProfile(false);
    if (!otr || otr->ShutdownStarted()) {
      return;
    }
    base::WeakPtr<Profile> weak_otr = otr->GetWeakPtr();
    const bool browser_owned = ardia::UsesBrowserOwnedPrivateProfileLifetime(otr);
    CloseBrowsersOfProfile(otr);
    if (weak_otr && !weak_otr->ShutdownStarted() && !browser_owned) {
      ProfileDestroyer::DestroyOTRProfileWhenAppropriate(weak_otr.get());
    }
  }

  void DispatchProfileOp(const base::DictValue& args, AppReply reply) {
    const std::string op = StringArg(args, "op");
    const std::string profile = StringArg(args, "profile");
    if (op == "clearBrowsingData" || op == "container_clear" ||
        op == "container_delete") {
      const std::optional<ParsedDesktopProfile> parsed =
          ParseDesktopProfile(profile);
      if (!parsed) {
        reply.SendError("bad arguments");
        return;
      }
      const std::string service =
          op == "clearBrowsingData"
              ? "ac_browsing_data_clear"
              : op == "container_clear" ? "ac_container_clear"
                                         : "ac_container_delete";
      ResolveDesktopProfile(
          profile, false,
          base::BindOnce(&LinuxAppHost::RunEngineServiceCall,
                         weak_factory_.GetWeakPtr(), service,
                         parsed->off_the_record,
                         ardia::Secret(SerializeJson(args)),
                         std::make_unique<AppReply>(std::move(reply))));
      return;
    }
    if (op == "release") {
      ReleaseProfile(profile);
      reply.SendDict(OkDict());
      return;
    }
    if (op == "offTheRecord") {
      base::DictValue result;
      result.Set("profile", "@" + profile);
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "loadComponentExtension") {
      base::ThreadPool::PostTaskAndReplyWithResult(
          FROM_HERE,
          {base::MayBlock(), base::TaskPriority::USER_VISIBLE,
           base::TaskShutdownBehavior::SKIP_ON_SHUTDOWN},
          base::BindOnce(&BundledComponentExtension, StringArg(args, "path")),
          base::BindOnce(&LinuxAppHost::LoadIntoProfile,
                         weak_factory_.GetWeakPtr(), profile,
                         std::move(reply)));
      return;
    }
    reply.SendError("unsupported");
  }

  void LoadIntoProfile(std::string profile,
                       AppReply reply,
                       std::optional<CheckedComponentExtension> checked) {
    if (!checked) {
      reply.SendError("not a bundled extension");
      return;
    }
    ResolveDesktopProfile(
        profile, false,
        base::BindOnce(&LinuxAppHost::LoadComponentExtension,
                       weak_factory_.GetWeakPtr(), std::move(*checked),
                       std::move(reply)));
  }

  void LoadComponentExtension(CheckedComponentExtension checked,
                              AppReply reply,
                              Profile* profile) {
    if (library_stopped_ || quit_committed_) {
      reply.SendError("Ardia is quitting");
      return;
    }
    if (!profile || profile->IsOffTheRecord() || profile->ShutdownStarted()) {
      reply.SendError("the profile did not load");
      return;
    }
    extensions::ExtensionSystem* extension_system =
        extensions::ExtensionSystem::Get(profile);
    if (!extension_system) {
      reply.SendError("the profile has no extensions");
      return;
    }
    const base::OneShotEvent& extensions_ready = extension_system->ready();
    extensions_ready.Post(
        FROM_HERE,
        base::BindOnce(&LinuxAppHost::AddCheckedComponent,
                       weak_factory_.GetWeakPtr(), std::move(checked),
                       std::move(reply), profile->GetWeakPtr()));
  }

  void AddCheckedComponent(CheckedComponentExtension checked,
                           AppReply reply,
                           base::WeakPtr<Profile> weak_profile) {
    Profile* profile = weak_profile.get();
    if (library_stopped_ || quit_committed_) {
      reply.SendError("Ardia is quitting");
      return;
    }
    if (!profile || profile->ShutdownStarted()) {
      reply.SendError("the profile did not load");
      return;
    }
    extensions::ExtensionRegistry* registry =
        extensions::ExtensionRegistry::Get(profile);
    extensions::ComponentLoader* loader =
        extensions::ComponentLoader::Get(profile);
    if (!registry || !loader) {
      reply.SendError("the profile has no extensions");
      return;
    }
    for (const auto& extension : registry->enabled_extensions()) {
      if (extension->location() ==
              extensions::mojom::ManifestLocation::kComponent &&
          extension->path() == checked.root) {
        base::DictValue result;
        result.Set("id", extension->id());
        reply.SendDict(std::move(result));
        return;
      }
    }
    std::u16string invalid;
    scoped_refptr<const extensions::Extension> candidate =
        extensions::Extension::Create(
            checked.root, extensions::mojom::ManifestLocation::kComponent,
            checked.manifest, extensions::Extension::REQUIRE_KEY, &invalid);
    if (!candidate) {
      reply.SendError("the extension's manifest is not valid");
      return;
    }
    const std::string id =
        loader->AddOrReplace(std::move(checked.manifest), checked.root);
    const extensions::Extension* enabled =
        id.empty() ? nullptr : registry->enabled_extensions().GetByID(id);
    if (id != candidate->id() || !enabled || enabled->path() != checked.root) {
      if (!id.empty()) {
        loader->Remove(id);
      }
      reply.SendError("the extension did not load");
      return;
    }
    base::DictValue result;
    result.Set("id", id);
    reply.SendDict(std::move(result));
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
    if (op == "openExtensionView") {
      OpenExtensionView(args, window_handle, std::move(reply));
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
                       weak_factory_.GetWeakPtr(), key, url,
                       kind == "popup" ? AppExtensionViewKind::kPopup
                                       : AppExtensionViewKind::kSidePanel,
                       window_handle, std::move(reply)));
  }

  void FinishOpenExtensionView(std::string key,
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
    Browser* browser = ShownBrowserIn(window_handle, profile);
    if (!browser) {
      reply.SendDict(base::DictValue().Set("tab", base::Value()));
      return;
    }
    std::unique_ptr<AppExtensionView> view = AppExtensionView::Open(
        browser, url, kind,
        IsRunningOnWayland() ? kHostedPageWindowClass : nullptr,
        base::BindRepeating(&LinuxAppHost::ExtensionViewResized,
                            weak_factory_.GetWeakPtr(), key),
        base::BindOnce(&LinuxAppHost::ExtensionViewClosed,
                       weak_factory_.GetWeakPtr(), key));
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

  Browser* ShownBrowserIn(uint64_t window_handle, Profile* profile) const {
    if (auto acted = extension_view_browsers_.find(window_handle);
        acted != extension_view_browsers_.end()) {
      auto found = hosted_.find(acted->second);
      if (found != hosted_.end() && found->second.parent == window_handle &&
          !found->second.shown.empty() &&
          acted->second->GetProfile() == profile) {
        return acted->second;
      }
    }
    for (const auto& [browser, hosted] : hosted_) {
      if (hosted.parent == window_handle && !hosted.shown.empty() &&
          browser->GetProfile() == profile) {
        return browser;
      }
    }
    return nullptr;
  }

  void ExtensionViewResized(const std::string& key, const gfx::Size& size) {
    if (!extension_views_.contains(key)) {
      return;
    }
    Emit("bridge", base::DictValue()
                       .Set("event", "preferredSize")
                       .Set("key", key)
                       .Set("width", size.width())
                       .Set("height", size.height()));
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
      const std::optional<int> which =
          args.contains("which") ? OptionalIntArg(args, "which")
                                 : std::optional<int>(0);
      const gfx::NativeWindow native = hosted.view->native_window();
      const uint64_t handle =
          which && *which == 0 && native
              ? (IsRunningOnWayland()
                     ? static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
                           WaylandSurfaceOfNative(native)))
                     : X11WindowOfNative(native))
              : 0;
      base::DictValue result;
      if (handle != 0) {
        result.Set("handle", FormatDecimalUint64(handle));
      } else {
        result.Set("handle", base::Value());
      }
      reply.SendDict(std::move(result));
      return;
    }
    if (op == "hasLiveFrame") {
      content::RenderFrameHost* frame =
          hosted.view->contents()
              ? hosted.view->contents()->GetPrimaryMainFrame()
              : nullptr;
      reply.SendValue(base::Value(frame && frame->IsRenderFrameLive()));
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
      if (content::WebContents* contents = FindOffered(StringArg(args, "adopt"))) {
        if (auto found = offers_.find(AppTabObserver::TabIdOf(contents));
            found != offers_.end()) {
          found->second.heard = true;
        }
      }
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
      ReleaseProfile(StringArg(args, "profile"));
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

  void ExpireOffer(int tab_id) {
    auto found = offers_.find(tab_id);
    if (found == offers_.end() || found->second.heard) {
      return;
    }
    base::WeakPtr<content::WebContents> contents = found->second.contents;
    offers_.erase(found);
    if (contents) {
      CloseOffered(contents.get());
    }
  }

  void NoteOpenedTab(Browser* browser,
                     TabStripModel* model,
                     content::WebContents* contents,
                     int index,
                     bool foreground) {
    const int tab_id = AppTabObserver::TabIdOf(contents);
    uint64_t parent = 0;
    if (auto found = hosted_.find(browser); found != hosted_.end()) {
      parent = found->second.parent;
    }
    offers_[tab_id] = {contents->GetWeakPtr(), parent, false};
    if (ui_task_runner_) {
      ui_task_runner_->PostDelayedTask(
          FROM_HERE,
          base::BindOnce(&LinuxAppHost::ExpireOffer, weak_factory_.GetWeakPtr(),
                         tab_id),
          kOfferDeadline);
    }
    base::DictValue payload;
    payload.Set("adopt", kOfferedPrefix + base::NumberToString(tab_id));
    payload.Set("url", contents->GetVisibleURL().spec());
    payload.Set("foreground", foreground);
    payload.Set("window", foreign_.contains(browser));
    payload.Set("profile", DesktopNameOfProfile(browser->GetProfile()));
    std::string opener_key;
    content::WebContents* opener = nullptr;
    if (tabs::TabInterface* opener_tab = model->GetOpenerOfTabAt(index)) {
      opener = opener_tab->GetContents();
    }
    if (!opener) {
      opener = contents->GetFirstWebContentsInLiveOriginalOpenerChain();
    }
    if (opener) {
      if (AppTabObserver* observer = AppTabObserver::FromWebContents(opener)) {
        opener_key = observer->key();
      }
    }
    payload.Set("opener", opener_key);
    payload.Set("parent", FormatDecimalUint64(parent));
    payload.Set("fromClick", false);
    Emit("tab.opened", std::move(payload));
  }

  void ReplaceTabContents(Browser* browser,
                          content::WebContents* old_contents,
                          content::WebContents* new_contents) {
    if (!old_contents || !new_contents || old_contents == new_contents) {
      return;
    }
    const int old_id = AppTabObserver::TabIdOf(old_contents);
    const int new_id = AppTabObserver::TabIdOf(new_contents);
    if (auto offer = offers_.find(old_id); offer != offers_.end()) {
      Offer updated = offer->second;
      updated.contents = new_contents->GetWeakPtr();
      offers_.erase(offer);
      offers_[new_id] = std::move(updated);
    }
    AppTabObserver* old_observer = AppTabObserver::FromWebContents(old_contents);
    if (!old_observer || old_observer->key().empty()) {
      return;
    }
    const std::string key = old_observer->key();
    const bool was_closed_by_host = old_observer->closed_by_host();
    old_observer->ReleaseKey();
    tabs_[key] = new_contents;
    AppTabObserver* new_observer = AppTabObserver::Bind(new_contents, key);
    if (was_closed_by_host) {
      new_observer->set_closed_by_host();
    }
    if (auto found = hosted_.find(browser);
        found != hosted_.end() && found->second.shown == key) {
      performance_manager::PageLiveStateDecorator::SetIsActiveTab(new_contents,
                                                                  true);
      NoteTabInShownSlot(new_contents);
      NoteTabShownByHost(new_contents, true);
    } else if (ShownByHost(old_contents) == false) {
      NoteTabShownByHost(new_contents, false);
    }
    if (new_contents->WasDiscarded()) {
      new_observer->NotifyDiscardedIfNeeded();
    }
    new_observer->NoteNavigation();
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
      if (creating_tab_ || moving_tab_) {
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
      for (const auto& removed : change.GetRemove()->contents) {
        if (removed.remove_reason != TabRemovedReason::kDeleted) {
          continue;
        }
        offers_.erase(AppTabObserver::TabIdOf(removed.contents));
        AppTabObserver* observer =
            AppTabObserver::FromWebContents(removed.contents);
        if (!observer || observer->key().empty()) {
          continue;
        }
        const std::string key = observer->key();
        const bool closed_by_host =
            observer->closed_by_host() ||
            closing_tab_by_host_ == removed.contents;
        if (auto found = hosted_.find(browser);
            found != hosted_.end() && found->second.shown == key) {
          HidePage(browser, found->second, false);
        }
        if (!closed_by_host) {
          observer->Send("windowClose", base::DictValue());
        }
        observer->set_closed_by_host();
        observer->ReleaseKey();
        auto tab = tabs_.find(key);
        if (tab != tabs_.end() && tab->second == removed.contents) {
          tabs_.erase(tab);
        }
      }
    }
  }

  void OnBrowserCreated(BrowserWindowInterface* browser) override {
    if (browser->GetType() == BrowserWindowInterface::TYPE_POPUP) {
      popup_browsers_.insert(static_cast<Browser*>(browser));
      return;
    }
    if (creating_browser_ ||
        browser->GetType() != BrowserWindowInterface::TYPE_NORMAL) {
      return;
    }
    Browser* foreign = static_cast<Browser*>(browser);
    foreign_.insert(foreign);
    foreign->GetTabStripModel()->AddObserver(this);
    ParkBrowser(foreign);
  }

  void OnBrowserClosed(BrowserWindowInterface* browser) override {
    Browser* closed = static_cast<Browser*>(browser);
    std::erase_if(extension_view_browsers_, [closed](const auto& entry) {
      return entry.second == closed;
    });
    hosted_.erase(closed);
    foreign_.erase(closed);
    popup_browsers_.erase(closed);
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
  bool creating_browser_ = false;
  bool creating_tab_ = false;
  bool moving_tab_ = false;
  raw_ptr<content::WebContents> closing_tab_by_host_ = nullptr;
  uint64_t terminate_attempt_ = 0;
  std::optional<uint64_t> pending_terminate_attempt_;
  base::RepeatingTimer terminate_check_timer_;
  base::CallbackListSubscription closing_all_browsers_subscription_;

  std::unique_ptr<ScopedKeepAlive> keep_alive_;
  scoped_refptr<base::SingleThreadTaskRunner> ui_task_runner_;
  LinuxDisplayInfo display_info_;
  LinuxFdWatchRegistry fd_watches_;
  AttachedWindows attached_windows_;
  linux_app::HiddenParents hidden_parents_;
  std::map<Browser*, HostedBrowser> hosted_;
  std::map<std::string, HostedExtensionView> extension_views_;
  std::map<uint64_t, Browser*> extension_view_browsers_;
  std::set<Browser*> foreign_;
  std::set<Browser*> popup_browsers_;
  std::map<std::string, raw_ptr<content::WebContents>> tabs_;
  std::map<int, Offer> offers_;
  std::map<uint64_t, std::string> keyboard_wanted_;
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
  base::ScopedObservation<GlobalBrowserCollection, BrowserCollectionObserver>
      browser_observation_{this};
  base::WeakPtrFactory<LinuxAppHost> weak_factory_{this};
};

LinuxAppHost& TheHost() {
  static base::NoDestructor<LinuxAppHost> host;
  return *host;
}

void PageShortcutHandler::OnKeyEvent(ui::KeyEvent* event) {
  TheHost().OfferPageShortcut(event);
}

AppTabObserver::AppTabObserver(content::WebContents* contents)
    : content::WebContentsObserver(contents),
      content::WebContentsUserData<AppTabObserver>(*contents),
      discarded_(contents->WasDiscarded()) {}

AppTabObserver::~AppTabObserver() = default;

AppTabObserver* AppTabObserver::Bind(content::WebContents* contents,
                                     std::string key) {
  CreateForWebContents(contents);
  AppTabObserver* observer = FromWebContents(contents);
  observer->key_ = std::move(key);
  observer->ObserveHelpers();
  return observer;
}

int AppTabObserver::TabIdOf(content::WebContents* contents) {
  return sessions::SessionTabHelper::IdForTab(contents).id();
}

void AppTabObserver::WatchOpeningBlank(int64_t navigation_id) {
  opening_navigation_id_ = navigation_id;
  content::NavigationController& controller = web_contents()->GetController();
  content::NavigationEntry* committed = controller.GetLastCommittedEntry();
  if (!navigation_id && controller.GetEntryCount() == 1 && committed &&
      !committed->IsInitialEntry() && committed->GetURL().IsAboutBlank()) {
    opening_entry_id_ = committed->GetUniqueID();
  }
}

bool AppTabObserver::OnlyShowedOpeningBlank() const {
  content::NavigationController& controller = web_contents()->GetController();
  content::NavigationEntry* committed = controller.GetLastCommittedEntry();
  return controller.GetEntryCount() == 1 && committed && opening_entry_id_ &&
         committed->GetUniqueID() == opening_entry_id_;
}

void AppTabObserver::Send(std::string_view name, base::DictValue data) {
  if (key_.empty()) {
    return;
  }
  base::DictValue payload;
  payload.Set("key", key_);
  payload.Set("name", name);
  payload.Set("data", std::move(data));
  TheHost().Emit("tab", std::move(payload));
}

void AppTabObserver::NoteNavigation() {
  if (navigation_pending_) {
    return;
  }
  navigation_pending_ = true;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&AppTabObserver::SendPendingNavigation,
                                weak_factory_.GetWeakPtr()));
}

void AppTabObserver::SendPendingNavigation() {
  if (navigation_pending_) {
    SendNavigation();
  }
}

void AppTabObserver::NoteLoadingChange() {
  if (load_signals_.shows_loading_ui() !=
      web_contents()->ShouldShowLoadingUI()) {
    SendNavigation();
  } else {
    NoteNavigation();
  }
}

void AppTabObserver::NotifyDiscardedIfNeeded() {
  if (!web_contents() || !web_contents()->WasDiscarded()) {
    return;
  }
  discarded_ = true;
  base::DictValue data;
  data.Set("url", web_contents()->GetVisibleURL().spec());
  Send("discarded", std::move(data));
}

void AppTabObserver::SendNavigation() {
  navigation_pending_ = false;
  content::WebContents* contents = web_contents();
  if (!contents) {
    return;
  }
  content::NavigationController& controller = contents->GetController();
  const bool no_page = left_by_download_ && !contents->IsLoading();
  base::DictValue data;
  data.Set("url", no_page ? std::string() : contents->GetVisibleURL().spec());
  data.Set("title",
           no_page ? std::string() : base::UTF16ToUTF8(contents->GetTitle()));
  const bool shows_loading_ui = contents->ShouldShowLoadingUI();
  load_signals_.NoteLoadingUi(shows_loading_ui);
  load_signals_.NoteHistory(controller.CanGoBack(), controller.CanGoForward());
  data.Set("canGoBack", controller.CanGoBack());
  data.Set("canGoForward", controller.CanGoForward());
  data.Set("isLoading", shows_loading_ui);
  data.Set("committedUrl", contents->GetLastCommittedURL().spec());
  if (http_status_) {
    data.Set("httpStatus", http_status_);
  }
  if (std::optional<SkColor> color = contents->GetThemeColor()) {
    data.Set("themeColor",
             base::StringPrintf("#%02x%02x%02x", SkColorGetR(*color),
                                SkColorGetG(*color), SkColorGetB(*color)));
    data.Set("themeColorSource", "meta");
  } else {
    data.Set("themeColor", base::Value());
    data.Set("themeColorSource", base::Value());
  }
  Send("navigation", std::move(data));
}

void AppTabObserver::SendZoom(bool user) {
  if (!web_contents()) {
    return;
  }
  const double zoom_factor = blink::ZoomLevelToZoomFactor(
      zoom::ZoomController::GetZoomLevelForWebContents(web_contents()));
  base::DictValue data;
  data.Set("zoom", std::round(zoom_factor * 100.0) / 100.0);
  data.Set("host", std::string(web_contents()->GetVisibleURL().host()));
  data.Set("isDefault", std::fabs(zoom_factor - 1.0) < 0.001);
  data.Set("pinchScale",
           pinch_scale_ > 0.0 ? std::min<double>(pinch_scale_, 100.0) : 1.0);
  data.Set("user", user);
  Send("zoom", std::move(data));
}

void AppTabObserver::ObserveHelpers() {
  content::WebContents* contents = web_contents();
  if (!contents) {
    return;
  }
  if (!favicon_observation_.IsObserving()) {
    if (auto* driver = favicon::ContentFaviconDriver::FromWebContents(contents)) {
      favicon_observation_.Observe(driver);
    }
  }
  if (!find_helper_) {
    find_helper_ = find_in_page::FindTabHelper::FromWebContents(contents);
    if (find_helper_) {
      find_helper_->AddObserver(this);
    }
  }
  if (!zoom_) {
    zoom_ = zoom::ZoomController::FromWebContents(contents);
    if (zoom_) {
      zoom_->AddObserver(this);
    }
  }
  if (!LivePopups()) {
    if (auto* popups =
            blocked_content::PopupBlockerTabHelper::FromWebContents(contents)) {
      popups->manager()->AddObserver(this);
      popups_ = popups;
    }
  }
  if (!audible_subscription_) {
    if (auto* helper = RecentlyAudibleHelper::FromWebContents(contents)) {
      audible_subscription_ = helper->RegisterRecentlyAudibleChangedCallback(
          base::BindRepeating(&AppTabObserver::OnRecentlyAudibleChanged,
                              base::Unretained(this)));
    }
  }
}

blocked_content::PopupBlockerTabHelper* AppTabObserver::LivePopups() {
  if (popups_ && (!web_contents() ||
                  popups_ != blocked_content::PopupBlockerTabHelper::FromWebContents(
                                 web_contents()))) {
    popups_ = nullptr;
  }
  return popups_;
}

void AppTabObserver::CheckSecurity() {
  if (key_.empty() || !web_contents()) {
    return;
  }
  base::DictValue info = SecurityInfoFor(web_contents());
  std::string json = SerializeJson(info);
  if (json == last_security_json_) {
    return;
  }
  last_security_json_ = std::move(json);
  Send("security", std::move(info));
}

void AppTabObserver::OnVisibilityChanged(content::Visibility visibility) {
  if (visibility == content::Visibility::HIDDEN ||
      ShownByHost(web_contents()) != false) {
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE,
      base::BindOnce(
          [](base::WeakPtr<content::WebContents> contents) {
            if (contents && ShownByHost(contents.get()) == false &&
                contents->GetVisibility() != content::Visibility::HIDDEN) {
              contents->UpdateWebContentsVisibility(
                  content::Visibility::HIDDEN);
            }
          },
          web_contents()->GetWeakPtr()));
}

void AppTabObserver::OnRecentlyAudibleChanged(bool) {
  Send("media", MediaStateFor(web_contents()));
}

void AppTabObserver::SendBlockedPopup(int32_t popup_id, base::DictValue popup) {
  auto* popups = LivePopups();
  if (!popups || !popups->GetBlockedPopupRequests().contains(popup_id)) {
    return;
  }
  Send("popupBlocked", std::move(popup));
}

void AppTabObserver::DidStartNavigation(content::NavigationHandle* handle) {
  if (!handle->IsInPrimaryMainFrame()) {
    return;
  }
  if (discarded_ && !web_contents()->WasDiscarded()) {
    discarded_ = false;
    Send("ready", base::DictValue());
  }
  left_by_download_ = false;
  NoteLoadingChange();
}

void AppTabObserver::DidFinishNavigation(content::NavigationHandle* handle) {
  ObserveHelpers();
  if (!handle->IsInPrimaryMainFrame()) {
    if (handle->HasCommitted()) {
      NoteHistoryChange();
    }
    return;
  }
  if (handle->IsDownload()) {
    base::DictValue data;
    data.Set("url", handle->GetURL().spec());
    data.Set("committedUrl", web_contents()->GetLastCommittedURL().spec());
    data.Set("skipped", false);
    Send("downloadNavigation", std::move(data));
  }
  if (handle->HasCommitted() && !handle->IsSameDocument()) {
    const net::HttpResponseHeaders* headers = handle->GetResponseHeaders();
    http_status_ = headers ? headers->response_code() : 0;
  }
  if (opening_navigation_id_ &&
      handle->GetNavigationId() == opening_navigation_id_) {
    content::NavigationEntry* entry = handle->GetNavigationEntry();
    if (handle->HasCommitted() && entry && entry->GetURL().IsAboutBlank()) {
      opening_entry_id_ = entry->GetUniqueID();
    }
    opening_navigation_id_ = 0;
  }
  if (handle->HasCommitted() && handle->IsErrorPage()) {
    base::DictValue data;
    data.Set("url", handle->GetURL().spec());
    data.Set("code", static_cast<int>(handle->GetNetErrorCode()));
    data.Set("text", net::ErrorToShortString(handle->GetNetErrorCode()));
    Send("loadError", std::move(data));
  }
  left_by_download_ =
      handle->IsDownload() && web_contents()->GetLastCommittedURL().is_empty();
  if (handle->HasCommitted()) {
    CheckSecurity();
  }
  NoteNavigation();
}

void AppTabObserver::DidStartLoading() {
  ObserveHelpers();
  NoteLoadingChange();
}

void AppTabObserver::DidStopLoading() {
  CheckSecurity();
  NoteLoadingChange();
}

void AppTabObserver::LoadProgressChanged(double progress) {
  const ardia::LoadSignals::ProgressStep step = load_signals_.NoteProgressTick(
      progress, web_contents()->ShouldShowLoadingUI());
  if (step.progress && step.progress_before_loading) {
    SendProgress(*step.progress);
  }
  if (step.loading_changed) {
    SendNavigation();
  }
  if (step.progress && !step.progress_before_loading) {
    SendProgress(*step.progress);
  }
}

void AppTabObserver::SendProgress(double progress) {
  base::DictValue data;
  data.Set("progress", progress);
  Send("progress", std::move(data));
}

void AppTabObserver::NoteHistoryChange() {
  content::NavigationController& controller = web_contents()->GetController();
  if (load_signals_.NoteHistory(controller.CanGoBack(),
                                controller.CanGoForward())) {
    NoteNavigation();
  }
}

void AppTabObserver::TitleWasSet(content::NavigationEntry*) {
  NoteNavigation();
}

void AppTabObserver::DidChangeThemeColor() {
  NoteNavigation();
}

void AppTabObserver::DidChangeVisibleSecurityState() {
  CheckSecurity();
}

void AppTabObserver::NavigationListPruned(const content::PrunedDetails&) {
  NoteNavigation();
}

void AppTabObserver::NavigationEntriesDeleted() {
  NoteNavigation();
}

void AppTabObserver::DidUpdateAudioMutingState(bool) {
  Send("media", MediaStateFor(web_contents()));
}

void AppTabObserver::MediaPictureInPictureChanged(bool active) {
  if (key_.empty()) {
    return;
  }
  base::DictValue state;
  state.Set("active", active);
  if (active) {
    const bool document = web_contents()->HasPictureInPictureDocument();
    state.Set("kind", document ? "document" : "video");
  }
  base::DictValue event;
  event.Set("event", "pip");
  event.Set("key", key_);
  event.Set("state", std::move(state));
  TheHost().Emit("bridge", std::move(event));
}

void AppTabObserver::OnWebContentsFocused(content::RenderWidgetHost*) {
  Send("focus", base::DictValue());
}

void AppTabObserver::PrimaryMainFrameRenderProcessGone(
    base::TerminationStatus status) {
  if (status == base::TERMINATION_STATUS_NORMAL_TERMINATION ||
      status == base::TERMINATION_STATUS_STILL_RUNNING) {
    return;
  }
  base::DictValue data;
  data.Set("status", static_cast<int>(status));
  Send("crashed", std::move(data));
}

void AppTabObserver::WasDiscarded() {
  discarded_ = true;
  base::DictValue data;
  data.Set("url", web_contents()->GetVisibleURL().spec());
  Send("discarded", std::move(data));
}

void AppTabObserver::OnPageScaleFactorChanged(float page_scale_factor) {
  pinch_scale_ = page_scale_factor;
  SendZoom(false);
}

void AppTabObserver::DidToggleFullscreenModeForTab(bool entered_fullscreen,
                                                   bool) {
  if (entered_fullscreen == fullscreen_) {
    return;
  }
  fullscreen_ = entered_fullscreen;
  base::DictValue data;
  data.Set("fullscreen", entered_fullscreen);
  Send("fullscreen", std::move(data));
}

void AppTabObserver::WebContentsDestroyed() {
  audible_subscription_ = {};
  favicon_observation_.Reset();
  if (auto* popups = LivePopups()) {
    popups->manager()->RemoveObserver(this);
  }
  popups_ = nullptr;
  if (zoom_) {
    zoom_->RemoveObserver(this);
    zoom_ = nullptr;
  }
  if (find_helper_) {
    find_helper_->RemoveObserver(this);
    find_helper_ = nullptr;
  }
  TheHost().TabDestroyed(this);
}

void AppTabObserver::OnFaviconUpdated(favicon::FaviconDriver*,
                                      NotificationIconType,
                                      const GURL& icon_url,
                                      bool,
                                      const gfx::Image&) {
  if (!icon_url.is_valid()) {
    return;
  }
  base::DictValue data;
  data.Set("url", icon_url.spec());
  base::ListValue urls;
  urls.Append(icon_url.spec());
  data.Set("urls", std::move(urls));
  Send("favicon", std::move(data));
}

void AppTabObserver::OnFindResultAvailable(content::WebContents*) {
  if (!find_helper_) {
    return;
  }
  const find_in_page::FindNotificationDetails& result =
      find_helper_->find_result();
  base::DictValue data;
  data.Set("count", result.number_of_matches());
  data.Set("active", result.active_match_ordinal());
  data.Set("final", result.final_update());
  Send("find", std::move(data));
}

void AppTabObserver::OnFindTabHelperDestroyed(find_in_page::FindTabHelper* helper) {
  helper->RemoveObserver(this);
  find_helper_ = nullptr;
}

void AppTabObserver::OnZoomChanged(
    const zoom::ZoomController::ZoomChangedEventData& data) {
  if (data.web_contents == web_contents()) {
    SendZoom(false);
  }
}

void AppTabObserver::OnZoomControllerDestroyed(zoom::ZoomController* controller) {
  controller->RemoveObserver(this);
  zoom_ = nullptr;
}

void AppTabObserver::BlockedUrlAdded(int32_t popup_id, const GURL& url) {
  base::DictValue popup;
  popup.Set("id", base::NumberToString(popup_id));
  popup.Set("url", url.spec());
  popup.Set("origin", OriginOf(web_contents()->GetLastCommittedURL()));
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&AppTabObserver::SendBlockedPopup,
                                weak_factory_.GetWeakPtr(), popup_id,
                                std::move(popup)));
}

}

bool LinuxAppHostActive() {
  return LinuxAppLibraryMode();
}

void PrepareLinuxAppHost() {
  CHECK(content::BrowserThread::CurrentlyOn(content::BrowserThread::UI));
  if (!LinuxAppLibraryMode()) {
    return;
  }
  TheHost().Prepare();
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

std::optional<std::string> AskLinuxAppQuestion(const base::DictValue& question) {
  if (!LinuxAppLibraryMode()) {
    return std::nullopt;
  }
  return TheHost().AskQuestion(question);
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
