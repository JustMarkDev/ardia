#include "ardia/core/ac_browser.h"

#import <AppKit/AppKit.h>

#include "base/functional/bind.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/download/download_core_service.h"
#include "chrome/browser/download/download_core_service_factory.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/profiles/keep_alive/scoped_profile_keep_alive.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface_iterator.h"
#include "chrome/browser/ui/browser_window/public/desktop_browser_window_capabilities.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/unload_controller.h"
#include "ardia/core/ac_browser_internal.h"
#include "ardia/core/ac_browser_window.h"
#include "ardia/core/ac_lifetime.h"
#import "ardia/core/ardiacore_internal.h"
#include "ui/views/widget/widget.h"

namespace ardiacore {

void WindowHost::CloseRequestedByUser() {
  if (close_state_ != CloseState::kOpen) {
    return;
  }
  ArdiaCoreWindow* owner = owner_;
  id<ArdiaCoreWindowDelegate> delegate = owner.delegate;
  if ([delegate respondsToSelector:@selector(windowShouldClose:)] &&
      ![delegate windowShouldClose:owner]) {
    return;
  }
  Close();
}

bool WindowHost::HasTabAskingBeforeLeaving() const {
  for (Browser* browser : browsers()) {
    TabStripModel* tabs = browser->tab_strip_model();
    for (int i = 0; i < tabs->count(); ++i) {
      TabBridge* bridge = TabBridge::FromWebContents(tabs->GetWebContentsAt(i));
      if (bridge && bridge->asking_before_leaving()) {
        return true;
      }
    }
  }
  return false;
}

bool WindowHost::AnyTabAskingBeforeLeaving() {
  for (WindowHost* host : All()) {
    if (host->HasTabAskingBeforeLeaving()) {
      return true;
    }
  }
  return false;
}

void WindowHost::ResumeClosesAfterLeaveAsk() {
  if (browser_shutdown::IsTryingToQuit() || IsQuitting()) {
    return;
  }
  std::vector<base::WeakPtr<WindowHost>> waiting;
  for (WindowHost* host : All()) {
    if (host->waiting_for_leave_ask_) {
      waiting.push_back(host->GetWeakPtr());
    }
  }
  for (const base::WeakPtr<WindowHost>& host : waiting) {
    if (host && std::exchange(host->waiting_for_leave_ask_, false)) {
      host->ContinueClose();
    }
  }
}

void WindowHost::Close() {
  if (close_state_ != CloseState::kOpen) {
    return;
  }
  close_state_ = CloseState::kAsking;
  ++close_attempt_;
  ContinueClose();
}

void WindowHost::ContinueCloseAttempt(int attempt) {
  if (attempt != close_attempt_ || browser_shutdown::IsTryingToQuit()) {
    return;
  }
  ContinueClose();
}

void WindowHost::ContinueClose() {
  if (close_state_ != CloseState::kAsking) {
    return;
  }
  asking_ = nullptr;
  if (HasTabAskingBeforeLeaving()) {
    waiting_for_leave_ask_ = true;
    return;
  }
  for (Browser* browser : browsers()) {
    if (UnloadController::From(browser)->RunBeforeUnloadForShutdown(
            false,
            base::BindRepeating(&WindowHost::OnBeforeUnloadAnswered,
                                GetWeakPtr()))) {
      asking_ = browser;
      return;
    }
  }
  const int downloads = DownloadsCancelledByClose();
  if (downloads > 0) {
    ConfirmCloseWithDownloads(
        downloads, base::BindOnce(
                       [](base::WeakPtr<WindowHost> host, bool close_anyway) {
                         if (!host || host->close_state_ != CloseState::kAsking) {
                           return;
                         }
                         if (close_anyway) {
                           host->CommitClose();
                         } else {
                           host->CancelClose();
                         }
                       },
                       GetWeakPtr()));
    return;
  }
  CommitClose();
}

void WindowHost::OnBeforeUnloadAnswered(bool proceed) {
  if (close_state_ != CloseState::kAsking) {
    return;
  }
  asking_ = nullptr;
  if (proceed) {
    ContinueClose();
  } else {
    CancelClose();
  }
}

void WindowHost::CancelClose() {
  close_state_ = CloseState::kOpen;
  asking_ = nullptr;
  waiting_for_leave_ask_ = false;
  ++close_attempt_;
  for (Browser* browser : browsers()) {
    UnloadController::From(browser)->ResetBeforeUnloadForShutdown();
  }
  NotifyCloseCancelled();
}

void WindowHost::NotifyCloseCancelled() {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(
                     [](base::WeakPtr<WindowHost> host) {
                       if (!host) {
                         return;
                       }
                       ArdiaCoreWindow* owner = host->owner_;
                       id<ArdiaCoreWindowDelegate> delegate = owner.delegate;
                       if ([delegate respondsToSelector:@selector
                                     (windowDidCancelClose:)]) {
                         [delegate windowDidCancelClose:owner];
                       }
                     },
                     GetWeakPtr()));
}

void WindowHost::NotifyCanTakeTabs() {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(
                     [](base::WeakPtr<WindowHost> host) {
                       if (!host || host->close_state_ != CloseState::kOpen ||
                           browser_shutdown::IsTryingToQuit()) {
                         return;
                       }
                       ArdiaCoreWindow* owner = host->owner_;
                       id<ArdiaCoreWindowDelegate> delegate = owner.delegate;
                       if ([delegate respondsToSelector:@selector
                                     (windowCanTakeTabs:)]) {
                         [delegate windowCanTakeTabs:owner];
                       }
                     },
                     GetWeakPtr()));
}

void WindowHost::CommitClose() {
  close_state_ = CloseState::kClosing;
  if (browsers_.empty()) {
    CloseWidget();
    return;
  }
  for (Browser* browser : browsers()) {
    browser->GetWindow()->Close();
  }
}

void WindowHost::CloseWidget() {
  FinishWidgetClose(false);
}

void WindowHost::FinishWidgetClose(bool immediate) {
  if (widget_close_allowed_) {
    return;
  }
  widget_close_allowed_ = true;
  active_profile_keep_alive_.reset();
  __attribute__((objc_precise_lifetime)) ArdiaCoreWindow* owner = owner_ref_;
  owner_ref_ = nil;
  if (widget_) {
    if (immediate) {
      widget_->CloseNow();
    } else {
      widget_->Close();
    }
  }
  std::erase(Hosts(), this);
  if (!immediate) {
    dispatch_async(dispatch_get_main_queue(), ^{
      (void)owner;
    });
  }
}

void WindowHost::CloseBrowserlessWindows() {
  std::vector<base::WeakPtr<WindowHost>> windows;
  for (WindowHost* host : All()) {
    if (host->browsers_.empty()) {
      windows.push_back(host->GetWeakPtr());
    }
  }
  for (const auto& host : windows) {
    if (host && host->browsers_.empty()) {
      host->close_state_ = CloseState::kClosing;
      host->FinishWidgetClose(true);
    }
  }
}

int WindowHost::DownloadsCancelledByClose() const {
  int count = 0;
  for (const auto& [profile, browser] : browsers_) {
    if (!profile->IsOffTheRecord()) {
      continue;
    }
    bool other_window = false;
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* other) {
          if (other->GetProfile() == profile && WindowHost::ForBrowser(other) != this &&
              !other->capabilities()->IsAttemptingToCloseBrowser()) {
            other_window = true;
          }
          return !other_window;
        });
    DownloadCoreService* downloads =
        DownloadCoreServiceFactory::GetForBrowserContext(profile);
    if (!other_window && downloads) {
      count += downloads->BlockingShutdownCount();
    }
  }
  return count;
}

void WindowHost::ConfirmCloseWithDownloads(int count,
                                           base::OnceCallback<void(bool)> callback) {
  auto answer = std::make_shared<base::OnceCallback<void(bool)>>(std::move(callback));
  auto reply = ^(BOOL close_anyway) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(
                       [](std::shared_ptr<base::OnceCallback<void(bool)>> answer,
                          bool close_anyway) {
                         if (*answer) {
                           std::move(*answer).Run(close_anyway);
                         }
                       },
                       answer, close_anyway));
  };
  ArdiaCoreWindow* owner = owner_;
  id<ArdiaCoreWindowDelegate> delegate = owner.delegate;
  if (![delegate respondsToSelector:@selector
                 (window:confirmCloseWithDownloads:completion:)]) {
    reply(YES);
    return;
  }
  [delegate window:owner confirmCloseWithDownloads:count completion:reply];
}

void WindowHost::BrowserWindowDestroyed(ACBrowserWindow* window) {
  const bool was_asking = asking_ && window->browser() == asking_;
  if (was_asking) {
    asking_ = nullptr;
  }
  for (auto it = browsers_.begin(); it != browsers_.end(); ++it) {
    if (it->second == window->browser()) {
      close_cancelled_.erase(it->second.get());
      it->second->GetTabStripModel()->RemoveObserver(this);
      browsers_.erase(it);
      break;
    }
  }
  if (browsers_.empty() && closing()) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&WindowHost::CloseWidget, GetWeakPtr()));
  } else if (was_asking && close_state_ == CloseState::kAsking &&
             !browser_shutdown::IsTryingToQuit()) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&WindowHost::ContinueCloseAttempt, GetWeakPtr(),
                                  close_attempt_));
  } else if (close_state_ == CloseState::kOpen) {
    NotifyCanTakeTabs();
  }
}

void ConfirmQuitWithDownloads(int count, base::OnceCallback<void(bool)> callback) {
  WindowHost* host =
      WindowHost::ForBrowser(GetLastActiveBrowserWindowInterfaceWithAnyProfile());
  if (host && host->internal()) {
    host = nullptr;
  }
  if (!host) {
    for (auto it = WindowHost::All().rbegin(); it != WindowHost::All().rend();
         ++it) {
      if (!(*it)->internal()) {
        host = *it;
        break;
      }
    }
  }
  if (host) {
    host->ConfirmCloseWithDownloads(count, std::move(callback));
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(std::move(callback), true));
}

void NotifyWindowsQuitCancelled() {
  for (WindowHost* host : WindowHost::All()) {
    host->QuitCancelled();
  }
}

void WindowHost::QuitCancelled() {
  if (close_state_ == CloseState::kAsking) {
    close_state_ = CloseState::kOpen;
    asking_ = nullptr;
    waiting_for_leave_ask_ = false;
    ++close_attempt_;
    for (Browser* browser : browsers()) {
      UnloadController::From(browser)->ResetBeforeUnloadForShutdown();
    }
  }
  NotifyCloseCancelled();
}

}
