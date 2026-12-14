#import "ardia/core/public/ArdiaCore.h"

#include <algorithm>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/auto_reset.h"
#include "base/base64.h"
#include "base/pickle.h"
#include "base/strings/sys_string_conversions.h"
#include "base/time/time.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_commands.h"
#include "chrome/browser/ui/browser_tabrestore.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/navigator/browser_navigator.h"
#include "chrome/browser/ui/navigator/browser_navigator_params.h"
#include "chrome/browser/ardia/ac_container_partitions.h"
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "chrome/browser/ui/tabs/tab_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#import "components/remote_cocoa/app_shim/bridged_content_view.h"
#import "components/remote_cocoa/app_shim/native_widget_mac_frameless_nswindow.h"
#include "components/sessions/core/serialized_navigation_entry.h"
#include "components/sessions/core/serialized_user_agent_override.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/navigation_entry.h"
#include "components/sessions/content/content_serialized_navigation_builder.h"
#include "ui/base/window_open_disposition.h"
#include "ui/gfx/mac/coordinate_conversion.h"
#include "url/gurl.h"
#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_contents_background.h"
#include "ardia/core/ac_extension_view.h"
#import "ardia/core/ardiacore_internal.h"

@interface BridgedContentView (ArdiaEmbedded)
- (NSView*)ardiaEmbeddedSubview;
@end

@implementation ArdiaCoreWindow {
  std::unique_ptr<ardiacore::WindowHost> _host;
}

+ (NSView*)embeddedRootOfWindow:(NSWindow*)window {
  NSView* content = window.contentView;
  return [content isKindOfClass:[BridgedContentView class]]
             ? [static_cast<BridgedContentView*>(content) ardiaEmbeddedSubview]
             : nil;
}

+ (Class)contentViewClass {
  return [BridgedContentView class];
}

+ (BOOL)isChromeFramelessWindow:(NSWindow*)window {
  return [window isKindOfClass:[NativeWidgetMacFramelessNSWindow class]];
}

@synthesize delegate = _delegate;

- (instancetype)initWithContentRect:(NSRect)rect {
  if ((self = [super init])) {
    _host = std::make_unique<ardiacore::WindowHost>(self,
                                                 gfx::ScreenRectFromNSRect(rect));
    _host->ns_window().restorable = NO;
  }
  return self;
}

- (ardiacore::WindowHost*)host {
  return _host.get();
}

- (NSWindow*)window {
  return _host->ns_window();
}

- (NSView*)hostView {
  return _host->host_view();
}

- (ArdiaCoreTab*)openTab:(NSString*)url
              profile:(ArdiaCoreProfile*)profile
           foreground:(BOOL)foreground {
  return [self openTab:url profile:profile foreground:foreground container:@""];
}

- (ArdiaCoreTab*)openTab:(NSString*)url
              profile:(ArdiaCoreProfile*)profile
           foreground:(BOOL)foreground
           container:(NSString*)container {
  Browser* browser = _host->BrowserFor(profile.chromeProfile);
  if (!browser) {
    return nil;
  }
  const bool ahead = !url.length;
  const GURL target(ahead ? "about:blank" : base::SysNSStringToUTF8(url));
  std::unique_ptr<content::WebContents> isolated;
  if (container.length) {
    isolated = ardia::NewContainerContents(
        profile.chromeProfile, base::SysNSStringToUTF8(container), target);
    if (!isolated) {
      return nil;
    }
  }
  NavigateParams params =
      isolated ? NavigateParams(browser, std::move(isolated))
               : NavigateParams(browser, target, ui::PAGE_TRANSITION_TYPED);
  params.disposition = foreground ? WindowOpenDisposition::kNewForegroundTab
                                  : WindowOpenDisposition::kNewBackgroundTab;
  params.window_action = NavigateParams::WindowAction::kNoAction;
  auto pending = _host->ScopedPendingOpen({params.disposition, nullptr});
  auto allow_internal = _host->ScopedAllowInternalNavigate();
  Navigate(&params);
  content::WebContents* contents = params.navigated_or_inserted_contents;
  if (!contents) {
    return nil;
  }
  ardiacore::TabBridge* bridge = ardiacore::TabBridge::GetOrCreate(contents);
  if (ahead) {
    bridge->set_made_ahead();
    ardiacore::MarkAheadBlank(contents);
  }
  return bridge->tab();
}

- (ArdiaCoreTab*)openExtensionView:(NSString*)url
                        profile:(ArdiaCoreProfile*)profile
                           kind:(NSString*)kind {
  content::WebContents* contents = ardiacore::OpenExtensionView(
      _host->ExistingBrowserFor(profile.chromeProfile), GURL(base::SysNSStringToUTF8(url)),
      [kind isEqualToString:@"sidePanel"] ? ardiacore::ExtensionViewKind::kSidePanel
                                          : ardiacore::ExtensionViewKind::kPopup);
  return contents ? ardiacore::TabBridge::GetOrCreate(contents)->tab() : nil;
}

- (ArdiaCoreProfile*)activeProfile {
  Profile* profile = _host->active_profile();
  return profile ? [ArdiaCoreProfile wrapperFor:profile] : nil;
}

- (void)setActiveProfile:(ArdiaCoreProfile*)profile {
  if (profile.chromeProfile) {
    _host->SetActiveProfile(profile.chromeProfile);
  }
}

- (void)activateTab:(ArdiaCoreTab*)tab {
  if (ardiacore::DeferWhileTabStripNotifies(^{
        [self activateTab:tab];
      })) {
    return;
  }
  content::WebContents* contents = tab.contents;
  if (!contents) {
    return;
  }
  BrowserWindowInterface* browser =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
  if (!browser) {
    return;
  }
  auto focusing = ardiacore::TabBridge::GetOrCreate(contents)->HostFocuses();
  _host->NoteHostActivated(static_cast<Browser*>(browser));
  TabStripModel* model = browser->GetTabStripModel();
  int index = model->GetIndexOfWebContents(contents);
  if (index != TabStripModel::kNoTab && index != model->active_index()) {
    model->ActivateTabAt(index);
  }
}

- (NSArray<ArdiaCoreTab*>*)tabsForProfile:(ArdiaCoreProfile*)profile {
  NSMutableArray* tabs = [NSMutableArray array];
  Browser* browser = _host->ExistingBrowserFor(profile.chromeProfile);
  if (!browser) {
    return tabs;
  }
  TabStripModel* model = browser->GetTabStripModel();
  for (int i = 0; i < model->count(); ++i) {
    [tabs addObject:ardiacore::TabBridge::GetOrCreate(model->GetWebContentsAt(i))
                        ->tab()];
  }
  return tabs;
}

- (int)chromeWindowIdForProfile:(ArdiaCoreProfile*)profile {
  Browser* browser = _host->ExistingBrowserFor(profile.chromeProfile);
  return browser ? browser->GetSessionID().id() : -1;
}

- (BOOL)executeChromeCommand:(int)commandId profile:(ArdiaCoreProfile*)profile {
  Browser* browser = _host->ExistingBrowserFor(profile.chromeProfile);
  return browser && chrome::ExecuteCommand(browser, commandId);
}

- (BOOL)internal {
  return _host->internal();
}

- (void)setInternal:(BOOL)internal {
  _host->set_internal(internal);
}

- (BOOL)automation {
  return _host->automation();
}

- (void)setAutomation:(BOOL)automation {
  _host->set_automation(automation);
}

- (void)showInactive {
  _host->ShowInactive();
}

- (BOOL)actedFullScreen {
  return _host->acted_fullscreen();
}

- (void)setActedFullScreen:(BOOL)acted {
  _host->set_acted_fullscreen(acted);
}

- (ArdiaCoreAdoption)canAdoptTab:(ArdiaCoreTab*)tab {
  content::WebContents* contents = tab.contents;
  if (!contents) {
    return ArdiaCoreAdoptionRefused;
  }
  BrowserWindowInterface* from =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
  if (!from) {
    return ArdiaCoreAdoptionAdopted;
  }
  Profile* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
  if (_host->ExistingBrowserFor(profile) == from) {
    return ArdiaCoreAdoptionAdopted;
  }
  ardiacore::WindowHost* holder = ardiacore::WindowHost::ForBrowser(from);
  if (holder && holder->automation()) {
    return ArdiaCoreAdoptionRefused;
  }
  using TabAdmission = ardiacore::WindowHost::TabAdmission;
  const auto admission = _host->AdmitTabsFor(profile);
  if (admission == TabAdmission::kRefused ||
      !ardiacore::WindowHost::LetsTabsGo(from, contents)) {
    return ArdiaCoreAdoptionRefused;
  }
  return admission == TabAdmission::kBusy || ardiacore::IsNotifyingTabStrip()
             ? ArdiaCoreAdoptionBusy
             : ArdiaCoreAdoptionAdopted;
}

- (ArdiaCoreAdoption)adoptTab:(ArdiaCoreTab*)tab {
  const ArdiaCoreAdoption adoption = [self canAdoptTab:tab];
  if (adoption != ArdiaCoreAdoptionAdopted) {
    return adoption;
  }
  content::WebContents* contents = tab.contents;
  BrowserWindowInterface* from =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
  if (!from) {
    return ArdiaCoreAdoptionAdopted;
  }
  Browser* to = _host->BrowserFor(
      Profile::FromBrowserContext(contents->GetBrowserContext()));
  if (from == to) {
    return ArdiaCoreAdoptionAdopted;
  }
  if (!to) {
    return ArdiaCoreAdoptionRefused;
  }
  TabStripModel* source = from->GetTabStripModel();
  const int index = source->GetIndexOfWebContents(contents);
  if (index == TabStripModel::kNoTab) {
    return ArdiaCoreAdoptionRefused;
  }
  std::unique_ptr<tabs::TabModel> moved = source->DetachTabAtForInsertion(index);
  if (!moved) {
    return ArdiaCoreAdoptionRefused;
  }
  TabStripModel* target = to->GetTabStripModel();
  target->InsertDetachedTabAt(target->count(), std::move(moved),
                              AddTabTypes::ADD_NONE);
  return ArdiaCoreAdoptionAdopted;
}

- (void)placeTab:(ArdiaCoreTab*)tab index:(int)index pinned:(BOOL)pinned {
  if (ardiacore::DeferWhileTabStripNotifies(^{
        [self placeTab:tab index:index pinned:pinned];
      })) {
    return;
  }
  content::WebContents* contents = tab.contents;
  if (!contents) {
    return;
  }
  BrowserWindowInterface* browser =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
  if (!browser || ardiacore::WindowHost::ForBrowser(browser) != _host.get()) {
    return;
  }
  TabStripModel* model = browser->GetTabStripModel();
  int at = model->GetIndexOfWebContents(contents);
  if (at == TabStripModel::kNoTab) {
    return;
  }
  if (model->IsTabPinned(at) != static_cast<bool>(pinned)) {
    at = model->SetTabPinned(at, pinned);
  }
  const int pinned_count = model->IndexOfFirstNonPinnedTab();
  int to = std::clamp(index, 0, model->count() - 1);
  to = pinned ? std::min(to, pinned_count - 1) : std::max(to, pinned_count);
  if (to != at) {
    model->MoveWebContentsAt(at, to, false);
  }
}

- (ArdiaCoreTab*)restoreTab:(NSString*)state
                 profile:(ArdiaCoreProfile*)profile
              foreground:(BOOL)foreground {
  return [self restoreTab:state profile:profile foreground:foreground container:@""];
}

- (ArdiaCoreTab*)restoreTab:(NSString*)state
                 profile:(ArdiaCoreProfile*)profile
              foreground:(BOOL)foreground
              container:(NSString*)container {
  if (ardiacore::IsNotifyingTabStrip()) {
    return nil;
  }
  std::optional<std::vector<uint8_t>> bytes =
      state ? base::Base64Decode(base::SysNSStringToUTF8(state)) : std::nullopt;
  if (!bytes || bytes->empty()) {
    return nil;
  }
  base::Pickle pickle = base::Pickle::WithUnownedBuffer(*bytes);
  base::PickleIterator it(pickle);
  int version = 0, selected = 0, count = 0;
  if (!it.ReadInt(&version) || version != 1 || !it.ReadInt(&selected) ||
      !it.ReadInt(&count) || count <= 0 || count > 1000) {
    return nil;
  }
  std::vector<sessions::SerializedNavigationEntry> navigations;
  for (int i = 0; i < count; ++i) {
    sessions::SerializedNavigationEntry entry;
    if (!entry.ReadFromPickle(&it)) {
      return nil;
    }
    navigations.push_back(std::move(entry));
  }
  selected = std::clamp(selected, 0, count - 1);
  Browser* browser = _host->BrowserFor(profile.chromeProfile);
  if (!browser) {
    return nil;
  }
  auto pending = _host->ScopedPendingOpen(
      {foreground ? WindowOpenDisposition::kNewForegroundTab
                  : WindowOpenDisposition::kNewBackgroundTab,
       nullptr});
  if (container.length) {
    const GURL target(navigations[selected].virtual_url());
    scoped_refptr<content::SiteInstance> site_instance =
        ardia::ContainerSiteInstance(profile.chromeProfile,
                                     base::SysNSStringToUTF8(container), target);
    if (!site_instance) {
      return nil;
    }
    content::WebContents::CreateParams create_params(profile.chromeProfile,
                                                     site_instance.get());
    create_params.initially_hidden = !foreground;
    std::unique_ptr<content::WebContents> isolated =
        content::WebContents::Create(create_params);
    std::vector<std::unique_ptr<content::NavigationEntry>> entries =
        sessions::ContentSerializedNavigationBuilder::ToNavigationEntries(
            navigations, profile.chromeProfile);
    isolated->GetController().Restore(
        selected, content::RestoreType::kRestored, &entries);
    content::WebContents* raw = isolated.get();
    browser->GetTabStripModel()->InsertWebContentsAt(
        browser->GetTabStripModel()->count(), std::move(isolated),
        foreground ? AddTabTypes::ADD_ACTIVE : AddTabTypes::ADD_NONE);
    if (raw->GetVisibility() == content::Visibility::VISIBLE) {
      raw->GetController().LoadIfNecessary();
    }
    return ardiacore::TabBridge::GetOrCreate(raw)->tab();
  }
  content::WebContents* contents = chrome::AddRestoredTab(
      browser, navigations, browser->GetTabStripModel()->count(), selected,
      std::string(), std::nullopt, foreground,
      false, base::TimeTicks::Now(), base::Time::Now(),
      nullptr, sessions::SerializedUserAgentOverride(),
      {}, false,
      std::nullopt);
  return contents ? ardiacore::TabBridge::GetOrCreate(contents)->tab() : nil;
}

- (ArdiaCoreTab*)duplicateTab:(ArdiaCoreTab*)source
                   profile:(ArdiaCoreProfile*)profile
                foreground:(BOOL)foreground {
  return [self duplicateTab:source profile:profile foreground:foreground container:@""];
}

- (ArdiaCoreTab*)duplicateTab:(ArdiaCoreTab*)source
                   profile:(ArdiaCoreProfile*)profile
                foreground:(BOOL)foreground
                container:(NSString*)container {
  if (ardiacore::IsNotifyingTabStrip()) {
    return nil;
  }
  content::WebContents* contents = source.contents;
  Profile* chrome_profile = profile.chromeProfile;
  if (!contents || !chrome_profile ||
      Profile::FromBrowserContext(contents->GetBrowserContext()) != chrome_profile) {
    return nil;
  }
  if (!ardia::IsInRequestedPartition(chrome_profile,
                                    base::SysNSStringToUTF8(container),
                                    contents)) {
    return nil;
  }
  Browser* browser = _host->BrowserFor(chrome_profile);
  if (!browser) {
    return nil;
  }
  std::unique_ptr<content::WebContents> copy = contents->Clone();
  content::WebContents* raw = copy.get();
  auto pending = _host->ScopedPendingOpen(
      {foreground ? WindowOpenDisposition::kNewForegroundTab
                  : WindowOpenDisposition::kNewBackgroundTab,
       contents->GetWeakPtr()});
  TabStripModel* model = browser->GetTabStripModel();
  model->InsertWebContentsAt(model->count(), std::move(copy),
                             foreground ? AddTabTypes::ADD_ACTIVE : AddTabTypes::ADD_NONE);
  return ardiacore::TabBridge::GetOrCreate(raw)->tab();
}

- (void)prepareProfile:(ArdiaCoreProfile*)profile {
  if (!_host->active_profile()) {
    [self setActiveProfile:profile];
  }
}

- (void)close {
  _host->Close();
}

@end
