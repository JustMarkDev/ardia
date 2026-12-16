#include "ardia/core/ac_browser.h"

#import <AppKit/AppKit.h>

#include "base/functional/bind.h"
#include "base/no_destructor.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/profiles/keep_alive/profile_keep_alive_types.h"
#include "chrome/browser/profiles/keep_alive/scoped_profile_keep_alive.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_active_state_manager/browser_active_state_manager.h"
#include "chrome/browser/ui/browser_window/public/create_browser_window.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/unload_controller.h"
#include "chrome/browser/ui/views/interaction/browser_elements_views_impl.h"
#import "components/remote_cocoa/app_shim/bridged_content_view.h"
#include "content/public/browser/web_contents.h"
#include "ardia/core/ac_browser_internal.h"
#include "ardia/core/ac_browser_window.h"
#include "ardia/core/ac_extension_shortcuts.h"
#include "ardia/core/ac_modal_dialog_host.h"
#include "ardia/core/ac_picture_in_picture.h"
#include "ardia/core/ac_video_upscaling.h"
#import "ardia/core/ardiacore_internal.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_delegate.h"
#include "ui/views/window/client_view.h"

namespace ardiacore {

std::vector<WindowHost*>& Hosts() {
  static base::NoDestructor<std::vector<WindowHost*>> hosts;
  return *hosts;
}

namespace {

class HostClientView : public views::ClientView {
 public:
  HostClientView(views::Widget* widget,
                 views::View* contents,
                 base::WeakPtr<WindowHost> host)
      : views::ClientView(widget, contents), host_(std::move(host)) {}

  views::CloseRequestResult OnWindowCloseRequested() override {
    if (!host_ || host_->CanCloseWidget()) {
      return views::CloseRequestResult::kCanClose;
    }
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&WindowHost::CloseRequestedByUser, host_));
    return views::CloseRequestResult::kCannotClose;
  }

 private:
  base::WeakPtr<WindowHost> host_;
};

}

const std::vector<WindowHost*>& WindowHost::All() {
  return Hosts();
}

WindowHost* WindowHost::ForNSWindow(NSWindow* window) {
  for (WindowHost* host : Hosts()) {
    if (window && host->ns_window() == window) {
      return host;
    }
  }
  return nullptr;
}

WindowHost* WindowHost::ForBrowser(const BrowserWindowInterface* browser) {
  return ACBrowserWindow::HostOf(browser);
}

WindowHost* WindowHost::ForContents(content::WebContents* contents) {
  return contents ? ForBrowser(GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(
                        contents))
                  : nullptr;
}

WindowHost::WindowHost(ArdiaCoreWindow* owner, const gfx::Rect& bounds)
    : owner_(owner), owner_ref_(owner) {
  Hosts().push_back(this);
  widget_delegate_ = std::make_unique<views::WidgetDelegate>();
  widget_delegate_->SetCanResize(true);
  widget_delegate_->SetCanMaximize(true);
  widget_delegate_->SetCanMinimize(true);
  widget_delegate_->SetTitle(u"Ardia");
  widget_delegate_->SetClientViewFactory(base::BindOnce(
      [](base::WeakPtr<WindowHost> host, views::Widget* widget,
         views::View* contents) -> std::unique_ptr<views::ClientView> {
        return std::make_unique<HostClientView>(widget, contents, host);
      },
      GetWeakPtr()));

  widget_ = std::make_unique<views::Widget>();
  views::Widget::InitParams params(
      views::Widget::InitParams::CLIENT_OWNS_WIDGET,
      views::Widget::InitParams::TYPE_WINDOW);
  params.delegate = widget_delegate_.get();
  params.bounds = bounds;
  params.name = "ArdiaCoreWindow";
  widget_->Init(std::move(params));
  widget_->AddObserver(this);

  NSWindow* window = ns_window();
  NSView* content = window.contentView;
  host_view_ = [[NSView alloc] initWithFrame:content.bounds];
  host_view_.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
  [content addSubview:host_view_];
  if ([content isKindOfClass:[BridgedContentView class]]) {
    static_cast<BridgedContentView*>(content).ardiaEmbeddedView =
        host_view_;
  }
  InstallExtensionShortcutDispatcher(window);
}

WindowHost::~WindowHost() {
  std::erase(Hosts(), this);
  for (auto& observer : modal_observers_) {
    observer.OnHostDestroying();
  }
  for ([[maybe_unused]] auto& observer : modal_observers_) {
    DialogHostObserverRemoved();
  }
  for (auto& [profile, browser] : browsers_) {
    browser->GetTabStripModel()->RemoveObserver(this);
    if (auto* elements = BrowserElementsViews::From(browser)) {
      elements->TearDown();
    }
  }
  browsers_.clear();
  widget_close_allowed_ = true;
  if (widget_) {
    widget_->RemoveObserver(this);
  }
  widget_.reset();
}

namespace {

void ActivateExclusively(WindowHost* target, Browser* browser) {
  if (browser->IsDeleteScheduled()) {
    return;
  }
  NoteWindowActivation("activate exclusively", target->ns_window().windowNumber);
  for (WindowHost* host : WindowHost::All()) {
    for (Browser* other : host->browsers()) {
      if (other != browser) {
        BrowserActiveStateManager::From(other)->DidBecomeInactive();
      }
    }
  }
  BrowserActiveStateManager* state = BrowserActiveStateManager::From(browser);
  if (GlobalBrowserCollection::GetInstance()->GetLastActiveBrowser() != browser ||
      ProfileManager::GetLastUsedProfileIfLoaded() != browser->GetProfile()) {
    state->DidBecomeInactive();
  }
  state->DidBecomeActive();
}

base::WeakPtr<WindowHost>& LastUsersWindow() {
  static base::NoDestructor<base::WeakPtr<WindowHost>> host;
  return *host;
}

}

bool WindowHost::IsUsersWindow() {
  if (internal_ || !widget_) {
    return false;
  }
  if (widget_->IsActive()) {
    return true;
  }
  for (WindowHost* host : Hosts()) {
    if (host->widget() && host->widget()->IsActive()) {
      return false;
    }
  }
  if (!LastUsersWindow()) {
    LastUsersWindow() = GetWeakPtr();
  }
  return LastUsersWindow().get() == this;
}

void WindowHost::NoteHostActivated(Browser* browser) {
  if (!IsActiveBrowser(browser) ||
      !browser->GetTabStripModel()->GetActiveWebContents() || !IsUsersWindow()) {
    return;
  }
  if (GlobalBrowserCollection::GetInstance()->GetLastActiveBrowser() == browser &&
      ProfileManager::GetLastUsedProfileIfLoaded() == browser->GetProfile()) {
    return;
  }
  ActivateExclusively(this, browser);
}

void WindowHost::RequestActivation(Browser* browser) {
  if (internal_ || !widget_ || !widget_->IsVisible() ||
      ExistingBrowserFor(browser->GetProfile()) != browser) {
    return;
  }
  if (!NSApp.isActive) {
    return;
  }
  if (IsActiveBrowser(browser)) {
    [ns_window() makeKeyAndOrderFront:nil];
    return;
  }
  content::WebContents* contents = browser->GetTabStripModel()->GetActiveWebContents();
  ArdiaCoreTab* tab = contents ? TabBridge::GetOrCreate(contents)->tab() : nil;
  id<ArdiaCoreTabDelegate> delegate = tab.delegate;
  if ([delegate respondsToSelector:@selector(tab:requestsActivation:)]) {
    [delegate tab:tab requestsActivation:@"window"];
  }
}

void WindowHost::OnWidgetActivationChanged(views::Widget* widget, bool active) {
  if (!internal_) {
    NoteWindowActivation(active ? "widget active" : "widget inactive",
                         ns_window().windowNumber);
  }
  if (active && !internal_) {
    LastUsersWindow() = GetWeakPtr();
  }
  Browser* browser =
      !internal_ && active_profile_ ? ExistingBrowserFor(active_profile()) : nullptr;
  if (!browser || browser->GetTabStripModel()->empty()) {
    return;
  }
  if (active) {
    ActivateExclusively(this, browser);
  } else {
    BrowserActiveStateManager::From(browser)->DidBecomeInactive();
  }
}

NSWindow* WindowHost::ns_window() const {
  return widget_ ? widget_->GetNativeWindow().GetNativeNSWindow() : nil;
}

Browser* WindowHost::ExistingBrowserFor(Profile* profile) const {
  auto it = browsers_.find(profile);
  return it == browsers_.end() ? nullptr : it->second.get();
}

std::vector<Browser*> WindowHost::browsers() const {
  std::vector<Browser*> list;
  for (const auto& [profile, browser] : browsers_) {
    list.push_back(browser.get());
  }
  return list;
}

namespace {

bool IsClosing(BrowserWindowInterface* browser) {
  return browser->IsDeleteScheduled() ||
         UnloadController::From(browser)->is_attempting_to_close_browser();
}

}

WindowHost::TabAdmission WindowHost::AdmitTabsFor(Profile* profile) const {
  if (!profile || IsProfileDying(profile) || close_state_ != CloseState::kOpen ||
      !widget_ || widget_close_allowed_ || browser_shutdown::IsTryingToQuit()) {
    return TabAdmission::kRefused;
  }
  if (Browser* browser = ExistingBrowserFor(profile)) {
    if (!IsClosing(browser)) {
      return TabAdmission::kReady;
    }
    return !profile->IsOffTheRecord() && browser->GetTabStripModel()->empty()
               ? TabAdmission::kBusy
               : TabAdmission::kRefused;
  }
  return !IsProfileDeleting(profile) &&
                 GetBrowserWindowCreationStatusForProfile(*profile) ==
                     BrowserWindowInterface::CreationStatus::kOk
             ? TabAdmission::kReady
             : TabAdmission::kRefused;
}

bool WindowHost::LetsTabsGo(BrowserWindowInterface* browser,
                            content::WebContents* contents) {
  if (IsClosing(browser)) {
    return false;
  }
  TabBridge* bridge = TabBridge::FromWebContents(contents);
  return !bridge || !bridge->closing_after_unload();
}

Browser* WindowHost::BrowserFor(Profile* profile) {
  if (AdmitTabsFor(profile) != TabAdmission::kReady) {
    return nullptr;
  }
  if (Browser* browser = ExistingBrowserFor(profile)) {
    return browser;
  }
  auto* window = new ACBrowserWindow(GetWeakPtr());
  BrowserWindowCreateParams params(BrowserWindowInterface::TYPE_NORMAL,
                                   *profile, true);
  params.window = window;
  params.omit_from_session_restore = true;
  params.should_trigger_session_restore = false;
  Browser* browser = static_cast<Browser*>(CreateBrowserWindow(std::move(params)));
  window->AttachBrowser(browser);
  AddBrowser(browser);
  if (!profile->IsOffTheRecord()) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostNonNestableTask(
        FROM_HERE, base::BindOnce(
                       [](base::WeakPtr<BrowserWindowInterface> browser) {
                         if (browser && !IsClosing(browser.get()) &&
                             browser->GetTabStripModel()->empty()) {
                           browser->GetWindow()->Close();
                         }
                       },
                       browser->GetWeakPtr()));
  }
  return browser;
}

BrowserWindow* WindowHost::HostChromeBrowser(Browser* browser) {
  Profile* profile = browser->GetProfile();
  if (ACBrowserWindow::IsOurs(browser) || close_state_ != CloseState::kOpen ||
      widget_close_allowed_ || ExistingBrowserFor(profile)) {
    return nullptr;
  }
  auto* window = new ACBrowserWindow(GetWeakPtr());
  window->AttachBrowser(browser);
  AddBrowser(browser);
  return window;
}

void WindowHost::AddBrowser(Browser* browser) {
  Profile* profile = browser->GetProfile();
  browsers_[profile] = browser;
  if (auto* elements = BrowserElements::From(browser)) {
    if (auto* views_elements = elements->AsA<BrowserElementsViewsImpl>()) {
      views_elements->Init(widget_->GetRootView());
    }
  }
  browser->GetTabStripModel()->AddObserver(this);
  close_cancelled_[browser] = browser->RegisterBrowserCloseCancelled(
      base::BindRepeating(
          [](base::WeakPtr<WindowHost> host, BrowserWindowInterface*,
             BrowserWindowInterface::ClosingStatus) {
            if (host) {
              host->NotifyCanTakeTabs();
            }
          },
          GetWeakPtr()));
  if (!active_profile_) {
    SetActiveProfile(profile);
  }
}

void WindowHost::SetActiveProfile(Profile* profile) {
  if (active_profile() == profile) {
    return;
  }
  Browser* old_browser =
      active_profile_ ? ExistingBrowserFor(active_profile()) : nullptr;
  active_profile_ = profile ? profile->GetWeakPtr() : base::WeakPtr<Profile>();
  HoldActiveProfile();
  VideoUpscalingInputsChanged();
  if (old_browser) {
    BrowserActiveStateManager::From(old_browser)->DidBecomeInactive();
  }
  Browser* browser = profile && profile->IsOffTheRecord()
                         ? BrowserFor(profile)
                         : ExistingBrowserFor(profile);
  if (browser) {
    NoteHostActivated(browser);
  }
}

void WindowHost::set_internal(bool internal) {
  internal_ = internal;
  HoldActiveProfile();
}

void WindowHost::HoldActiveProfile() {
  Profile* profile = active_profile();
  if (internal_ || widget_close_allowed_ || !profile ||
      profile->IsOffTheRecord() || IsProfileDying(profile) ||
      IsProfileDeleting(profile) || !g_browser_process ||
      g_browser_process->IsShuttingDown()) {
    active_profile_keep_alive_.reset();
    return;
  }
  if (HoldsProfileKeepAlive(profile)) {
    return;
  }
  active_profile_keep_alive_ = ScopedProfileKeepAlive::TryAcquire(
      profile, ProfileKeepAliveOrigin::kBrowserWindow);
}

bool WindowHost::HoldsProfileKeepAlive(const Profile* profile) const {
  return profile && active_profile_keep_alive_ &&
         active_profile_keep_alive_->profile() == profile;
}

void WindowHost::ReleaseProfileKeepAlives(const Profile* profile) {
  for (WindowHost* host : All()) {
    if (host->HoldsProfileKeepAlive(profile)) {
      host->active_profile_keep_alive_.reset();
    }
  }
}

void WindowHost::ReleaseAllProfileKeepAlives() {
  for (WindowHost* host : All()) {
    host->active_profile_keep_alive_.reset();
  }
}

bool WindowHost::IsActiveBrowser(const Browser* browser) const {
  return browser && active_profile_ &&
         ExistingBrowserFor(active_profile()) == browser;
}

void WindowHost::ShowInactive() {
  if (widget_ && !widget_close_allowed_ && !widget_->IsVisible()) {
    widget_->ShowInactive();
  }
}

}
