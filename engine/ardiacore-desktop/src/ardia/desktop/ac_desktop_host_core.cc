#include "ardia/desktop/ac_desktop_host_core.h"

#include <memory>
#include <utility>

#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/desktop/ac_desktop_paths.h"
#include "base/auto_reset.h"
#include "base/functional/bind.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/ardia/ac_container_partitions.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/download/download_core_service.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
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
#include "chrome/browser/ui/tabs/tab_strip_model_delegate.h"
#include "chrome/browser/ui/unload_controller.h"
#include "chrome/common/pref_names.h"
#include "components/javascript_dialogs/app_modal_dialog_queue.h"
#include "components/javascript_dialogs/tab_modal_dialog_manager.h"
#include "components/performance_manager/public/decorators/page_live_state_decorator.h"
#include "components/prefs/pref_service.h"
#include "components/tabs/public/tab_interface.h"
#include "components/version_info/version_info.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "third_party/blink/public/mojom/window_features/window_features.mojom.h"
#include "ui/base/base_window.h"
#include "ui/base/mojom/window_show_state.mojom.h"
#include "ui/base/page_transition_types.h"
#include "ui/gfx/geometry/rect.h"
#include "url/gurl.h"

namespace ardia::desktop {

class CommittedQuitWatch::AnswerCounter : public content::WebContentsObserver {
 public:
  AnswerCounter(content::WebContents* contents, uint64_t* answered)
      : content::WebContentsObserver(contents), answered_(answered) {}

  void BeforeUnloadFired(bool proceed) override { ++*answered_; }

 private:
  raw_ptr<uint64_t> answered_;
};

CommittedQuitWatch::CommittedQuitWatch() {
  GlobalBrowserCollection::GetInstance()->ForEach(
      [this](BrowserWindowInterface* browser) {
        TabStripModel* tabs = browser ? browser->GetTabStripModel() : nullptr;
        for (int index = 0; tabs && index < tabs->count(); ++index) {
          counters_.push_back(std::make_unique<AnswerCounter>(
              tabs->GetWebContentsAt(index), &answered_));
        }
        return true;
      });
}

CommittedQuitWatch::~CommittedQuitWatch() = default;

CommittedQuitState CommittedQuitWatch::Read(
    bool host_asks_about_downloads) const {
  CommittedQuitState state;
  state.answered = answered_;
  state.dialog_waiting =
      javascript_dialogs::AppModalDialogQueue::GetInstance()
          ->HasActiveDialog() ||
      NativeDownloadsPromptMayWait(
          host_asks_about_downloads,
          DownloadCoreService::BlockingShutdownCountAllProfiles());
  GlobalBrowserCollection::GetInstance()->ForEach(
      [&state](BrowserWindowInterface* browser) {
        ++state.open;
        TabStripModel* tabs = browser ? browser->GetTabStripModel() : nullptr;
        for (int index = 0; tabs && index < tabs->count(); ++index) {
          ++state.open;
          javascript_dialogs::TabModalDialogManager* dialogs =
              javascript_dialogs::TabModalDialogManager::FromWebContents(
                  tabs->GetWebContentsAt(index));
          state.dialog_waiting = state.dialog_waiting ||
                                 (dialogs && dialogs->HasDialogOrPendingDialog());
        }
        return true;
      });
  return state;
}

DesktopHostCore::DesktopHostCore() = default;
DesktopHostCore::~DesktopHostCore() = default;

base::AutoReset<bool> DesktopHostCore::ScopedCreatingTab() {
  return base::AutoReset<bool>(&creating_tab_, true);
}

Browser* DesktopHostCore::BrowserOf(content::WebContents* contents) {
  return contents
             ? static_cast<Browser*>(
                   GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(
                       contents))
             : nullptr;
}

std::optional<int> DesktopHostCore::ParseOfferId(std::string_view adopt) {
  const std::string_view prefix = kDesktopOfferedPrefix;
  if (!adopt.starts_with(prefix)) {
    return std::nullopt;
  }
  int id = 0;
  if (!base::StringToInt(adopt.substr(prefix.size()), &id)) {
    return std::nullopt;
  }
  return id;
}

content::WebContents* DesktopHostCore::FindTab(const std::string& key) const {
  auto found = tabs_.find(key);
  return found == tabs_.end() ? nullptr : found->second.get();
}

void DesktopHostCore::SetTab(const std::string& key,
                             content::WebContents* contents) {
  tabs_[key] = contents;
}

void DesktopHostCore::TabDestroyed(DesktopTabObserver* observer) {
  if (!observer || observer->key().empty()) {
    return;
  }
  auto found = tabs_.find(observer->key());
  if (found != tabs_.end() && found->second == observer->web_contents()) {
    tabs_.erase(found);
  }
}

Browser* DesktopHostCore::CreateHostedBrowser(Profile* profile,
                                              TabStripModelObserver* observer) {
  profile->GetPrefs()->SetBoolean(prefs::kDownloadBubblePartialViewEnabled,
                                  false);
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
  if (browser && observer) {
    browser->GetTabStripModel()->AddObserver(observer);
  }
  return browser;
}

void DesktopHostCore::ClearBrowsers() {
  foreign_.clear();
  popup_browsers_.clear();
}

bool DesktopHostCore::IsForeignBrowser(Browser* browser) const {
  return foreign_.contains(browser);
}

Browser* DesktopHostCore::ForeignOwnerOf(const TabStripModel* model) const {
  for (Browser* browser : foreign_) {
    if (browser->GetTabStripModel() == model) {
      return browser;
    }
  }
  return nullptr;
}

bool DesktopHostCore::OpensLivePage(
    const content::WebContents* contents) const {
  for (const auto& [key, other] : tabs_) {
    if (!other || other == contents) {
      continue;
    }
    content::RenderFrameHost* opener = other->GetOpener();
    if (opener &&
        content::WebContents::FromRenderFrameHost(opener) == contents) {
      return true;
    }
  }
  for (const auto& [id, offer] : offers_) {
    content::WebContents* offered = offer.contents.get();
    content::RenderFrameHost* opener = offered ? offered->GetOpener() : nullptr;
    if (opener &&
        content::WebContents::FromRenderFrameHost(opener) == contents) {
      return true;
    }
  }
  return false;
}

content::WebContents* DesktopHostCore::FindOfferedInOffers(
    std::string_view adopt) const {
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
  const DesktopTabObserver* observer =
      DesktopTabObserver::FromWebContents(contents);
  if (observer && (observer->closed_by_host() || !observer->key().empty())) {
    return nullptr;
  }
  return contents;
}

content::WebContents* DesktopHostCore::FindOfferedInBrowsers(
    std::string_view adopt,
    const std::vector<Browser*>& hosted_browsers) const {
  const std::optional<int> id = ParseOfferId(adopt);
  if (!id) {
    return nullptr;
  }
  std::vector<Browser*> browsers = hosted_browsers;
  browsers.insert(browsers.end(), foreign_.begin(), foreign_.end());
  for (Browser* browser : browsers) {
    TabStripModel* model = browser->GetTabStripModel();
    for (int index = 0; index < model->count(); ++index) {
      content::WebContents* contents = model->GetWebContentsAt(index);
      const DesktopTabObserver* observer =
          DesktopTabObserver::FromWebContents(contents);
      if (DesktopTabObserver::TabIdOf(contents) == *id &&
          !(observer && observer->closed_by_host())) {
        return contents;
      }
    }
  }
  return nullptr;
}

void DesktopHostCore::NoteOffer(
    content::WebContents* contents,
    uint64_t parent,
    base::TimeDelta deadline,
    scoped_refptr<base::SingleThreadTaskRunner> runner,
    std::string profile_name) {
  const int id = DesktopTabObserver::TabIdOf(contents);
  offers_[id] = {contents->GetWeakPtr(), parent, false,
                 std::move(profile_name)};
  if (runner) {
    runner->PostDelayedTask(
        FROM_HERE,
        base::BindOnce(&DesktopHostCore::ExpireOffer,
                       weak_factory_.GetWeakPtr(), id),
        deadline);
  }
}

std::string DesktopHostCore::OfferProfileName(int tab_id) const {
  auto found = offers_.find(tab_id);
  return found == offers_.end() ? std::string() : found->second.profile_name;
}

void DesktopHostCore::ExpireOffer(int tab_id) {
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

void DesktopHostCore::MarkOfferHeard(content::WebContents* contents) {
  if (!contents) {
    return;
  }
  if (auto found = offers_.find(DesktopTabObserver::TabIdOf(contents));
      found != offers_.end()) {
    found->second.heard = true;
  }
}

void DesktopHostCore::EraseOffer(int tab_id) {
  offers_.erase(tab_id);
}

void DesktopHostCore::CloseOffered(content::WebContents* contents) {
  offers_.erase(DesktopTabObserver::TabIdOf(contents));
  DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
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

base::DictValue DesktopHostCore::DiscardOffered(content::WebContents* contents) {
  if (!contents) {
    return OkDict();
  }
  DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
  if (observer && !observer->key().empty()) {
    return ErrorDict("the tab is in use");
  }
  CloseOffered(contents);
  return OkDict();
}

std::vector<base::WeakPtr<content::WebContents>>
DesktopHostCore::OffersForParent(uint64_t parent) const {
  std::vector<base::WeakPtr<content::WebContents>> orphaned;
  for (const auto& [id, offer] : offers_) {
    if (offer.parent == parent) {
      orphaned.push_back(offer.contents);
    }
  }
  return orphaned;
}

bool DesktopHostCore::OpenAsOffer(BrowserWindowInterface* browser,
                                  WindowOpenDisposition disposition,
                                  const blink::mojom::WindowFeatures& features,
                                  bool is_hosted) {
  Browser* opener = static_cast<Browser*>(browser);
  if (creating_tab_ || moving_tab_ || !opener ||
      (!is_hosted && !foreign_.contains(opener))) {
    return false;
  }
  opening_ = DesktopOpening();
  opening_.browser = opener;
  opening_.popup = disposition == WindowOpenDisposition::kNewPopup;
  if (opening_.popup && features.has_x) {
    opening_.bounds.Set("x", features.bounds.x());
  }
  if (opening_.popup && features.has_y) {
    opening_.bounds.Set("y", features.bounds.y());
  }
  if (opening_.popup && features.has_width) {
    opening_.bounds.Set("width", features.bounds.width());
  }
  if (opening_.popup && features.has_height) {
    opening_.bounds.Set("height", features.bounds.height());
  }
  return true;
}

void DesktopHostCore::OfferInserted() {
  opening_ = DesktopOpening();
}

bool DesktopHostCore::MoveTab(content::WebContents* contents,
                              Browser* from,
                              Browser* target,
                              base::OnceClosure hide_if_shown) {
  TabStripModel* source = from->GetTabStripModel();
  const int index = source->GetIndexOfWebContents(contents);
  if (index == TabStripModel::kNoTab) {
    return false;
  }
  if (hide_if_shown) {
    std::move(hide_if_shown).Run();
  }
  base::AutoReset<bool> moving(&moving_tab_, true);
  std::unique_ptr<tabs::TabModel> moved =
      source->DetachTabAtForInsertion(index);
  if (!moved) {
    return false;
  }
  TabStripModel* dest = target->GetTabStripModel();
  dest->InsertDetachedTabAt(dest->count(), std::move(moved),
                            AddTabTypes::ADD_NONE);
  return true;
}

content::WebContents* DesktopHostCore::OpenNewTab(
    Browser* browser,
    const std::string& key,
    const std::string& url,
    const std::string& container,
    base::OnceCallback<DesktopTabObserver*(content::WebContents*, std::string)>
        attach_tab,
    std::string* error_out) {
  content::WebContents* contents = nullptr;
  int64_t opening_navigation_id = 0;
  {
    base::AutoReset<bool> creating(&creating_tab_, true);
    const GURL target(url.empty() ? "about:blank" : url);
    std::unique_ptr<content::WebContents> isolated;
    if (!container.empty()) {
      isolated = ardia::NewContainerContents(browser->GetProfile(), container,
                                             target);
      if (!isolated) {
        if (error_out) {
          *error_out = "the container partition is unavailable";
        }
        return nullptr;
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
    if (error_out) {
      *error_out = "the tab did not open";
    }
    return nullptr;
  }
  tabs_[key] = contents;
  DesktopTabObserver* observer = std::move(attach_tab).Run(contents, key);
  if (observer) {
    if (url.empty()) {
      observer->WatchOpeningBlank(opening_navigation_id);
    }
    observer->NoteNavigation();
  }
  return contents;
}

base::DictValue DesktopHostCore::CloseTab(
    const std::string& key,
    bool allow_before_unload,
    base::OnceCallback<void(Browser*)> hide_if_shown) {
  content::WebContents* contents = FindTab(key);
  if (!contents) {
    return OkDict();
  }
  Browser* browser = BrowserOf(contents);
  TabStripModel* model = browser ? browser->GetTabStripModel() : nullptr;
  const int index =
      model ? model->GetIndexOfWebContents(contents) : TabStripModel::kNoTab;
  DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
  if (allow_before_unload) {
    if (observer) {
      observer->set_closed_by_host();
    }
    if (browser && hide_if_shown) {
      std::move(hide_if_shown).Run(browser);
    }
    tabs_.erase(key);
    if (observer) {
      observer->ReleaseKey();
    }
    if (!browser || index == TabStripModel::kNoTab) {
      return OkDict();
    }
    if (observer && observer->closing_after_unload()) {
      return OkDict();
    }
    if (observer && !browser_shutdown::HasShutdownStarted() &&
        contents->NeedToFireBeforeUnloadOrUnloadEvents()) {
      observer->CloseAfterUnloadHandlers(
          browser_shutdown::IsTryingToQuit() ||
          UnloadController::From(browser)->is_attempting_to_close_browser());
      return OkDict();
    }
  } else if (!browser || index == TabStripModel::kNoTab) {
    if (browser && hide_if_shown) {
      std::move(hide_if_shown).Run(browser);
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
      &closing_tab_by_host_, allow_before_unload ? nullptr : contents);
  model->CloseWebContentsAt(
      index, TabCloseTypes::CLOSE_USER_GESTURE |
                 (kept_for_reopen ? TabCloseTypes::CLOSE_CREATE_HISTORICAL_TAB
                                  : TabCloseTypes::CLOSE_NONE));
  return OkDict();
}

void DesktopHostCore::DeleteClosedTab(content::WebContents* contents) {
  Browser* browser = contents ? BrowserOf(contents) : nullptr;
  if (!browser) {
    return;
  }
  TabStripModel* model = browser->GetTabStripModel();
  const int index = model->GetIndexOfWebContents(contents);
  if (index == TabStripModel::kNoTab) {
    return;
  }
  content::NavigationEntry* committed =
      contents->GetController().GetLastCommittedEntry();
  DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
  if (!contents->GetBrowserContext()->IsOffTheRecord() && committed &&
      !committed->IsInitialEntry() &&
      !(observer && observer->OnlyShowedOpeningBlank())) {
    model->delegate()->CreateHistoricalTab(contents);
  }
  model->DetachAndDeleteWebContentsAt(index);
}

void DesktopHostCore::CloseBrowsersOfProfile(
    Profile* profile,
    base::RepeatingCallback<void(Browser*)> close_browser) {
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
      close_browser.Run(static_cast<Browser*>(weak.get()));
    }
  }
}

void DesktopHostCore::ForceCloseBrowser(Browser* browser) {
  foreign_.erase(browser);
  popup_browsers_.erase(browser);
  TabStripModel* model = browser->GetTabStripModel();
  for (int index = 0; model && index < model->count(); ++index) {
    content::WebContents* contents = model->GetWebContentsAt(index);
    offers_.erase(DesktopTabObserver::TabIdOf(contents));
    DesktopTabObserver* observer =
        DesktopTabObserver::FromWebContents(contents);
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
  UnloadController::From(browser)->set_force_skip_warning_user_on_close(true);
  browser->GetWindow()->Close();
}

DesktopOpenedTab DesktopHostCore::BuildOpenedTab(
    Browser* browser,
    TabStripModel* model,
    content::WebContents* contents,
    int index,
    bool foreground,
    uint64_t parent,
    const std::string& profile_name) {
  DesktopOpenedTab opened;
  opened.foreign = foreign_.contains(browser);
  const bool offered = opening_.browser == browser;
  opened.popup = offered && opening_.popup;
  opened.foreground = offered ? true : foreground;
  opened.payload.Set(
      "adopt",
      kDesktopOfferedPrefix +
          base::NumberToString(DesktopTabObserver::TabIdOf(contents)));
  opened.payload.Set("url", contents->GetVisibleURL().spec());
  opened.payload.Set("foreground", opened.foreground);
  if (opened.popup) {
    opened.payload.Set("popup", opening_.bounds.Clone());
  }
  if (offered) {
    opening_ = DesktopOpening();
  }
  opened.payload.Set("window", opened.foreign || opened.popup);
  opened.payload.Set("profile", profile_name);
  content::WebContents* opener = nullptr;
  if (tabs::TabInterface* opener_tab = model->GetOpenerOfTabAt(index)) {
    opener = opener_tab->GetContents();
  }
  if (!opener) {
    opener = contents->GetFirstWebContentsInLiveOriginalOpenerChain();
  }
  if (opener) {
    if (DesktopTabObserver* observer =
            DesktopTabObserver::FromWebContents(opener);
        observer && observer->profile_name() == profile_name) {
      opened.opener_key = observer->key();
    }
  }
  opened.payload.Set("opener", opened.opener_key);
  opened.payload.Set("parent", base::NumberToString(parent));
  opened.payload.Set("fromClick", false);
  return opened;
}

base::DictValue DesktopHostCore::BuildHostInfo(
    const DesktopHostInfoParams& params) const {
  base::DictValue result;
  result.Set("chromium", version_info::GetVersionNumber());
  if (g_browser_process && g_browser_process->profile_manager()) {
    result.Set("userDataDir",
               ardia::desktop_paths::Text(
                   g_browser_process->profile_manager()->user_data_dir()));
  } else {
    result.Set("userDataDir", "");
  }
  result.Set("privateSessions", params.private_sessions);
  result.Set("pageWindows", params.page_windows);
  result.Set("popupBrowsers", static_cast<int>(popup_browsers_.size()));
  result.Set("offers", static_cast<int>(offers_.size()));
  result.Set("testInstance", params.test_instance);
  result.Set("keyboardPage", params.keyboard_page);
  result.Set("keyboardMayMove", params.keyboard_may_move);
  base::ListValue wanted;
  for (const std::string& key : params.keyboard_wanted) {
    wanted.Append(key);
  }
  result.Set("keyboardWanted", std::move(wanted));
  result.Set("tabContainers", true);
  return result;
}

base::DictValue DesktopHostCore::BuildListTabs(
    base::RepeatingCallback<int(Profile*)> session_number,
    base::RepeatingCallback<bool(Browser*, const std::string&)> is_shown,
    base::RepeatingCallback<DesktopTabGeometry(Browser*)> geometry) const {
  base::ListValue tabs;
  for (const auto& [key, contents] : tabs_) {
    if (!contents) {
      continue;
    }
    base::DictValue tab;
    tab.Set("key", key);
    tab.Set("tab", DesktopTabObserver::TabIdOf(contents));
    tab.Set("url", contents->GetVisibleURL().spec());
    tab.Set("title", base::UTF16ToUTF8(contents->GetTitle()));
    tab.Set("loading", contents->IsLoading());
    tab.Set("discarded", contents->WasDiscarded());
    tab.Set("visible",
            contents->GetVisibility() == content::Visibility::VISIBLE);
    tab.Set("session",
            session_number
                ? session_number.Run(Profile::FromBrowserContext(
                      contents->GetBrowserContext()))
                : 0);
    Browser* browser = BrowserOf(contents);
    tab.Set("shown", is_shown ? is_shown.Run(browser, key) : false);
    const DesktopTabGeometry geom =
        geometry ? geometry.Run(browser) : DesktopTabGeometry();
    tab.Set("windowVisible", geom.window_visible);
    tab.Set("left", geom.left);
    tab.Set("top", geom.top);
    tab.Set("width", geom.width);
    tab.Set("height", geom.height);
    tabs.Append(std::move(tab));
  }
  base::DictValue result;
  result.Set("tabs", std::move(tabs));
  return result;
}

void DesktopHostCore::ReplaceTabContents(
    content::WebContents* old_contents,
    content::WebContents* new_contents,
    bool shown_in_browser,
    DesktopTabObserverDelegate delegate,
    base::OnceCallback<void(content::WebContents*, bool)> sync_visibility) {
  if (!old_contents || !new_contents || old_contents == new_contents) {
    return;
  }
  const int old_id = DesktopTabObserver::TabIdOf(old_contents);
  const int new_id = DesktopTabObserver::TabIdOf(new_contents);
  if (auto offer = offers_.find(old_id); offer != offers_.end()) {
    DesktopOffer updated = offer->second;
    updated.contents = new_contents->GetWeakPtr();
    offers_.erase(offer);
    offers_[new_id] = std::move(updated);
  }
  DesktopTabObserver* old_observer =
      DesktopTabObserver::FromWebContents(old_contents);
  if (!old_observer || old_observer->key().empty()) {
    return;
  }
  const std::string key = old_observer->key();
  const std::string profile_name = old_observer->profile_name();
  const bool was_closed_by_host = old_observer->closed_by_host();
  old_observer->ReleaseKey();
  tabs_[key] = new_contents;
  DesktopTabObserver* new_observer =
      DesktopTabObserver::Attach(new_contents, key, std::move(delegate));
  if (!profile_name.empty()) {
    new_observer->set_profile_name(profile_name);
  }
  if (was_closed_by_host) {
    new_observer->set_closed_by_host();
  }
  if (shown_in_browser) {
    performance_manager::PageLiveStateDecorator::SetIsActiveTab(new_contents,
                                                                true);
  }
  if (sync_visibility) {
    std::move(sync_visibility).Run(new_contents, shown_in_browser);
  }
  if (new_contents->WasDiscarded()) {
    new_observer->NotifyDiscardedIfNeeded();
  }
  new_observer->NoteNavigation();
}

bool DesktopHostCore::HandleBrowserCreated(BrowserWindowInterface* browser,
                                           TabStripModelObserver* observer) {
  if (browser->GetType() == BrowserWindowInterface::TYPE_POPUP) {
    popup_browsers_.insert(static_cast<Browser*>(browser));
    return false;
  }
  if (creating_browser_ ||
      browser->GetType() != BrowserWindowInterface::TYPE_NORMAL) {
    return false;
  }
  Browser* foreign = static_cast<Browser*>(browser);
  foreign_.insert(foreign);
  if (observer) {
    foreign->GetTabStripModel()->AddObserver(observer);
  }
  return true;
}

void DesktopHostCore::HandleBrowserClosed(BrowserWindowInterface* browser) {
  Browser* closed = static_cast<Browser*>(browser);
  foreign_.erase(closed);
  popup_browsers_.erase(closed);
}

void DesktopHostCore::HandleTabRemoved(
    Browser* browser,
    const TabStripModelChange::Remove& remove,
    base::RepeatingCallback<void(Browser*, const std::string&)> hide_if_shown) {
  for (const auto& removed : remove.contents) {
    if (removed.remove_reason != TabRemovedReason::kDeleted) {
      continue;
    }
    offers_.erase(DesktopTabObserver::TabIdOf(removed.contents));
    DesktopTabObserver* observer =
        DesktopTabObserver::FromWebContents(removed.contents);
    if (!observer || observer->key().empty()) {
      continue;
    }
    const std::string key = observer->key();
    const bool closed_by_host =
        observer->closed_by_host() ||
        closing_tab_by_host_ == removed.contents;
    if (hide_if_shown) {
      hide_if_shown.Run(browser, key);
    }
    observer->set_closed_by_host();
    observer->ReleaseKey(!closed_by_host);
    auto tab = tabs_.find(key);
    if (tab != tabs_.end() && tab->second == removed.contents) {
      tabs_.erase(tab);
    }
  }
}

}
