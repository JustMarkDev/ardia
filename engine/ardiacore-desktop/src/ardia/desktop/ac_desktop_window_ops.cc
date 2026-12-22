#include "ardia/desktop/ac_desktop_window_ops.h"

#include <algorithm>
#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_host_core.h"
#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/auto_reset.h"
#include "base/base64.h"
#include "base/pickle.h"
#include "base/time/time.h"
#include "chrome/browser/ardia/ac_container_partitions.h"
#include "chrome/browser/ardia/ac_page_commands.h"
#include "chrome/browser/ardia/ac_profile_deletion.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_tabrestore.h"
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "components/sessions/content/content_serialized_navigation_builder.h"
#include "components/sessions/core/serialized_navigation_entry.h"
#include "components/sessions/core/serialized_user_agent_override.h"
#include "components/sessions/core/session_id.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/site_instance.h"
#include "content/public/browser/visibility.h"
#include "content/public/browser/web_contents.h"
#include "url/gurl.h"

namespace ardia::desktop {

namespace {

constexpr int kRestoredTabStateVersion = 1;
constexpr int kMaxRestoredTabEntries = 1000;

struct DecodedRestoredTab {
  int selected = 0;
  std::vector<sessions::SerializedNavigationEntry> navigations;
};

base::Value NoTabReply() {
  base::DictValue result;
  result.Set("tab", base::Value());
  return base::Value(std::move(result));
}

base::Value TabReply(content::WebContents* contents) {
  base::DictValue result;
  result.Set("tab", DesktopTabObserver::TabIdOf(contents));
  return base::Value(std::move(result));
}

std::optional<DecodedRestoredTab> DecodeRestoredTabState(
    std::string_view state) {
  if (state.empty()) {
    return std::nullopt;
  }
  std::optional<std::vector<uint8_t>> bytes = base::Base64Decode(state);
  if (!bytes || bytes->empty()) {
    return std::nullopt;
  }
  base::Pickle pickle = base::Pickle::WithUnownedBuffer(*bytes);
  base::PickleIterator it(pickle);
  int version = 0;
  int selected = 0;
  int count = 0;
  if (!it.ReadInt(&version) || version != kRestoredTabStateVersion ||
      !it.ReadInt(&selected) || !it.ReadInt(&count) || count <= 0 ||
      count > kMaxRestoredTabEntries) {
    return std::nullopt;
  }
  DecodedRestoredTab decoded;
  decoded.navigations.reserve(static_cast<size_t>(count));
  for (int i = 0; i < count; ++i) {
    sessions::SerializedNavigationEntry entry;
    if (!entry.ReadFromPickle(&it)) {
      return std::nullopt;
    }
    decoded.navigations.push_back(std::move(entry));
  }
  decoded.selected = std::clamp(selected, 0, count - 1);
  return decoded;
}

std::optional<base::Value> CheckOpenTabRequest(
    const std::string& key,
    uint64_t window_handle,
    const DesktopWindowOpHooks& hooks) {
  if (hooks.is_shutting_down && hooks.is_shutting_down.Run()) {
    return base::Value(ErrorDict("Ardia is quitting"));
  }
  if (!hooks.core) {
    return base::Value(ErrorDict("the host is unavailable"));
  }
  if (key.empty()) {
    return base::Value(ErrorDict("missing key"));
  }
  if (hooks.core->FindTab(key) ||
      (hooks.tab_key_in_use && hooks.tab_key_in_use.Run(key))) {
    return base::Value(ErrorDict("tab key already in use"));
  }
  if (window_handle != 0 && hooks.is_window_open &&
      !hooks.is_window_open.Run(window_handle)) {
    return base::Value(ErrorDict("the window closed"));
  }
  return std::nullopt;
}

void AttachOpenedTab(Browser* browser,
                     content::WebContents* contents,
                     const std::string& key,
                     const std::string& profile_name,
                     const DesktopWindowOpHooks& hooks) {
  hooks.core->SetTab(key, contents);
  DesktopTabObserver* observer =
      hooks.attach_tab ? hooks.attach_tab.Run(contents, key) : nullptr;
  if (observer) {
    observer->set_profile_name(profile_name);
    observer->NoteNavigation();
  }
  if (hooks.tab_attached) {
    hooks.tab_attached.Run(browser, profile_name, key);
  }
}

base::Value HandleRestoreTab(const base::DictValue& args,
                             uint64_t window_handle,
                             const DesktopWindowOpHooks& hooks) {
  const std::string key = StringArg(args, "key");
  if (std::optional<base::Value> error =
          CheckOpenTabRequest(key, window_handle, hooks)) {
    return std::move(*error);
  }
  std::optional<DecodedRestoredTab> decoded =
      DecodeRestoredTabState(StringArg(args, "state"));
  if (!decoded) {
    return NoTabReply();
  }
  const std::string profile_name = StringArg(args, "profile");
  Profile* profile =
      FindLoadedDesktopProfile(profile_name, hooks.profile_directory);
  if (!profile) {
    return NoTabReply();
  }
  if (hooks.note_profile_name) {
    hooks.note_profile_name.Run(profile, profile_name);
  }
  Browser* browser = hooks.create_browser
                         ? hooks.create_browser.Run(window_handle, profile)
                         : nullptr;
  if (!browser) {
    return NoTabReply();
  }
  const bool foreground = args.FindBool("foreground").value_or(false);
  const std::string container = StringArg(args, "container");
  content::WebContents* contents = nullptr;
  {
    base::AutoReset<bool> creating = hooks.core->ScopedCreatingTab();
    if (!container.empty()) {
      const GURL target(decoded->navigations[decoded->selected].virtual_url());
      scoped_refptr<content::SiteInstance> site_instance =
          ardia::ContainerSiteInstance(profile, container, target);
      if (site_instance) {
        content::WebContents::CreateParams create_params(profile,
                                                         site_instance.get());
        create_params.initially_hidden = !foreground;
        std::unique_ptr<content::WebContents> isolated =
            content::WebContents::Create(create_params);
        std::vector<std::unique_ptr<content::NavigationEntry>> entries =
            sessions::ContentSerializedNavigationBuilder::ToNavigationEntries(
                decoded->navigations, profile);
        isolated->GetController().Restore(
            decoded->selected, content::RestoreType::kRestored, &entries);
        content::WebContents* raw = isolated.get();
        browser->GetTabStripModel()->InsertWebContentsAt(
            browser->GetTabStripModel()->count(), std::move(isolated),
            foreground ? AddTabTypes::ADD_ACTIVE : AddTabTypes::ADD_NONE);
        if (raw->GetVisibility() == content::Visibility::VISIBLE) {
          raw->GetController().LoadIfNecessary();
        }
        contents = raw;
      }
    } else {
      contents = chrome::AddRestoredTab(
          browser, decoded->navigations, browser->GetTabStripModel()->count(),
          decoded->selected, std::string(), std::nullopt, foreground, false,
          base::TimeTicks::Now(), base::Time::Now(), nullptr,
          sessions::SerializedUserAgentOverride(), {}, false, std::nullopt);
    }
  }
  if (!contents) {
    if (hooks.close_browser) {
      hooks.close_browser.Run(browser);
    }
    return NoTabReply();
  }
  AttachOpenedTab(browser, contents, key, profile_name, hooks);
  return TabReply(contents);
}

base::Value HandleDuplicateTab(const base::DictValue& args,
                               uint64_t window_handle,
                               const DesktopWindowOpHooks& hooks) {
  const std::string key = StringArg(args, "key");
  if (std::optional<base::Value> error =
          CheckOpenTabRequest(key, window_handle, hooks)) {
    return std::move(*error);
  }
  content::WebContents* source = hooks.core->FindTab(StringArg(args, "source"));
  const std::string profile_name = StringArg(args, "profile");
  Profile* profile =
      FindLoadedDesktopProfile(profile_name, hooks.profile_directory);
  if (!source || !profile ||
      Profile::FromBrowserContext(source->GetBrowserContext()) != profile) {
    return NoTabReply();
  }
  if (!ardia::IsInRequestedPartition(profile, StringArg(args, "container"),
                                     source)) {
    return NoTabReply();
  }
  if (hooks.note_profile_name) {
    hooks.note_profile_name.Run(profile, profile_name);
  }
  Browser* browser = hooks.create_browser
                         ? hooks.create_browser.Run(window_handle, profile)
                         : nullptr;
  if (!browser) {
    return NoTabReply();
  }
  const bool foreground = args.FindBool("foreground").value_or(false);
  content::WebContents* raw = nullptr;
  {
    base::AutoReset<bool> creating = hooks.core->ScopedCreatingTab();
    std::unique_ptr<content::WebContents> copy = source->Clone();
    if (copy) {
      raw = copy.get();
      TabStripModel* model = browser->GetTabStripModel();
      model->InsertWebContentsAt(
          model->count(), std::move(copy),
          foreground ? AddTabTypes::ADD_ACTIVE : AddTabTypes::ADD_NONE);
    }
  }
  if (!raw) {
    if (hooks.close_browser) {
      hooks.close_browser.Run(browser);
    }
    return NoTabReply();
  }
  AttachOpenedTab(browser, raw, key, profile_name, hooks);
  return TabReply(raw);
}

}

DesktopWindowOpHooks::DesktopWindowOpHooks() = default;
DesktopWindowOpHooks::DesktopWindowOpHooks(DesktopWindowOpHooks&&) = default;
DesktopWindowOpHooks& DesktopWindowOpHooks::operator=(DesktopWindowOpHooks&&) =
    default;
DesktopWindowOpHooks::~DesktopWindowOpHooks() = default;

Profile* FindLoadedDesktopProfile(std::string_view name,
                                  ProfileDirectoryFn directory) {
  ProfileManager* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  if (!manager) {
    return nullptr;
  }
  std::optional<ParsedDesktopProfile> parsed =
      ParseDesktopProfile(name, std::move(directory));
  if (!parsed) {
    return nullptr;
  }
  const base::FilePath path = DesktopProfilePath(manager, *parsed);
  Profile* loaded = manager->GetProfileByPath(path);
  if (!loaded || loaded->ShutdownStarted() ||
      ardia::IsProfileDeletionPending(path)) {
    return nullptr;
  }
  if (!parsed->off_the_record) {
    return loaded;
  }
  if (DesktopPrivateSessions::Get()->IsReleased(name)) {
    return nullptr;
  }
  Profile* otr = loaded->GetPrimaryOTRProfile(false);
  if (!otr || otr->ShutdownStarted() ||
      DesktopPrivateSessions::Get()->IsEnding(otr)) {
    return nullptr;
  }
  return otr;
}

std::optional<base::Value> DispatchDesktopWindowOp(
    std::string_view op,
    const base::DictValue& args,
    uint64_t window_handle,
    const DesktopWindowOpHooks& hooks) {
  if (op == "restoreTab") {
    return HandleRestoreTab(args, window_handle, hooks);
  }
  if (op == "duplicateTab") {
    return HandleDuplicateTab(args, window_handle, hooks);
  }
  if (op == "chromeWindowId") {
    Profile* profile = FindLoadedDesktopProfile(StringArg(args, "profile"),
                                                hooks.profile_directory);
    Browser* browser = (profile && hooks.existing_browser)
                           ? hooks.existing_browser.Run(window_handle, profile)
                           : nullptr;
    base::DictValue result;
    result.Set("id", browser ? browser->GetSessionID().id() : -1);
    return base::Value(std::move(result));
  }
  if (op == "executeChromeCommand") {
    if (hooks.is_shutting_down && hooks.is_shutting_down.Run()) {
      return base::Value(false);
    }
    const std::optional<int> command = OptionalIntArg(args, "command");
    Profile* profile = FindLoadedDesktopProfile(StringArg(args, "profile"),
                                                hooks.profile_directory);
    Browser* browser = (command && profile && hooks.existing_browser)
                           ? hooks.existing_browser.Run(window_handle, profile)
                           : nullptr;
    const bool ran =
        browser && ardia::ExecuteChromeCommand(browser, *command);
    return base::Value(ran);
  }
  return std::nullopt;
}

}
