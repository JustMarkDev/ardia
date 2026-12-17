#include "ardia/core/ac_browser.h"

#import <AppKit/AppKit.h>

#include "base/apple/foundation_util.h"
#include "base/auto_reset.h"
#include "base/strings/sys_string_conversions.h"
#include "chrome/browser/ui/select_file_policy/chrome_select_file_policy.h"
#include "content/public/browser/file_select_listener.h"
#include "content/public/browser/render_frame_host.h"
#include "third_party/blink/public/mojom/choosers/file_chooser.mojom.h"
#include "url/origin.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/picture_in_picture/picture_in_picture_window_manager.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/unload_controller.h"
#include "components/javascript_dialogs/tab_modal_dialog_manager.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/web_contents.h"
#include "ardia/core/ac_browser_window.h"
#include "ardia/core/ac_contents_background.h"
#include "ardia/core/ac_desktop_capture.h"
#include "ardia/core/ac_fake_media.h"
#include "ardia/core/ac_hooks.h"
#include "ardia/core/ac_app_urls.h"
#include "ardia/core/ac_page_channel.h"
#import "ardia/core/ardiacore_internal.h"
#include "ui/gfx/geometry/rect.h"
#include "url/url_constants.h"

namespace ardiacore {

ACWebContentsDelegate::ACWebContentsDelegate(
    BrowserWindowInterface* browser,
    ExclusiveAccessManager& exclusive_access_manager,
    chrome::BrowserCommandController& command_controller,
    UnloadController& unload_controller,
    web_app::AppBrowserController* app_browser_controller,
    BrowserWindow& window,
    DesktopBrowserWindowCapabilities& capabilities,
    BrowserUiController& browser_ui_controller,
    base::WeakPtr<WindowHost> host)
    : BrowserWebContentsDelegate(browser,
                                 exclusive_access_manager,
                                 command_controller,
                                 unload_controller,
                                 app_browser_controller,
                                 window,
                                 capabilities,
                                 browser_ui_controller),
      host_(std::move(host)),
      ours_(browser) {}

ACWebContentsDelegate::~ACWebContentsDelegate() {
  ACBrowserWindow::Forget(ours_);
}

namespace {
using ChooserMode = blink::mojom::FileChooserParams::Mode;

NSString* ChooserModeName(ChooserMode mode) {
  switch (mode) {
    case ChooserMode::kOpen:
      return @"open";
    case ChooserMode::kOpenMultiple:
      return @"openMultiple";
    case ChooserMode::kUploadFolder:
      return @"folder";
    case ChooserMode::kSave:
      return @"save";
  }
  return @"";
}

bool AnswerFileChooserFromHost(content::RenderFrameHost* frame,
                               const scoped_refptr<content::FileSelectListener>& listener,
                               const blink::mojom::FileChooserParams& params) {
  if (!frame || !listener || !frame->IsActive() || params.mode == ChooserMode::kSave) {
    return false;
  }
  content::WebContents* contents = content::WebContents::FromRenderFrameHost(frame);
  if (!contents || frame->IsNestedWithinFencedFrame() ||
      frame->GetOutermostMainFrame() != contents->GetPrimaryMainFrame()) {
    return false;
  }
  if (!ChromeSelectFilePolicy(contents).CanOpenSelectFileDialog()) {
    return false;
  }
  TabBridge* bridge = TabBridge::FromWebContents(contents);
  ArdiaCoreTab* tab = bridge ? bridge->tab() : nil;
  id<ArdiaCoreTabDelegate> delegate = tab.delegate;
  if (!tab || ![delegate respondsToSelector:@selector(tab:answerFileChooser:)]) {
    return false;
  }
  const url::Origin& origin = frame->GetLastCommittedOrigin();
  NSArray<NSString*>* paths = [delegate tab:tab
                          answerFileChooser:@{
                            @"mode" : ChooserModeName(params.mode),
                            @"mainFrame" : @(frame == contents->GetPrimaryMainFrame()),
                            @"origin" : origin.opaque() ? @"" : base::SysUTF8ToNSString(origin.Serialize()),
                            @"documents" : @(bridge->document_commits()),
                          }];
  if (![paths isKindOfClass:NSArray.class]) {
    return false;
  }
  std::vector<blink::mojom::FileChooserFileInfoPtr> files;
  for (id path in paths) {
    if ([path isKindOfClass:NSString.class] && [path length]) {
      files.push_back(blink::mojom::FileChooserFileInfo::NewNativeFile(blink::mojom::NativeFileInfo::New(
          base::apple::NSStringToFilePath(path), std::u16string(), std::vector<std::u16string>())));
    }
  }
  const bool fits = params.mode == ChooserMode::kOpenMultiple ? !files.empty()
                                                               : files.size() == 1 && params.mode == ChooserMode::kOpen;
  if (fits) {
    listener->FileSelected(std::move(files), base::FilePath(), params.mode);
  } else {
    listener->FileSelectionCanceled();
  }
  return true;
}

bool IsWindowDisposition(WindowOpenDisposition d) {
  return d == WindowOpenDisposition::kNewPopup ||
         d == WindowOpenDisposition::kNewWindow;
}
bool IsNewTabDisposition(WindowOpenDisposition d) {
  return IsWindowDisposition(d) ||
         d == WindowOpenDisposition::kNewForegroundTab ||
         d == WindowOpenDisposition::kNewBackgroundTab ||
         d == WindowOpenDisposition::kNewSplitView;
}
}

content::WebContents* ACWebContentsDelegate::OpenURLFromTab(
    content::WebContents* source,
    const content::OpenURLParams& params,
    base::OnceCallback<void(content::NavigationHandle&)>
        navigation_handle_callback) {
  if (source && params.url.SchemeIs(url::kJavaScriptScheme)) {
    EndAheadBlank(source);
  }
  if (InterceptAppURL(source, params.url, params.user_gesture)) {
    return nullptr;
  }
  WindowHost* host = host_.get();
  if (!host || !IsNewTabDisposition(params.disposition)) {
    return BrowserWebContentsDelegate::OpenURLFromTab(
        source, params, std::move(navigation_handle_callback));
  }
  content::OpenURLParams tab_params(params);
  auto pending = host->ScopedPendingOpen(
      {params.disposition, source ? source->GetWeakPtr() : nullptr});
  if (IsWindowDisposition(params.disposition)) {
    tab_params.disposition = WindowOpenDisposition::kNewForegroundTab;
  } else if (params.disposition == WindowOpenDisposition::kNewSplitView) {
    tab_params.disposition = WindowOpenDisposition::kNewBackgroundTab;
  }
  return BrowserWebContentsDelegate::OpenURLFromTab(
      source, tab_params, std::move(navigation_handle_callback));
}

content::WebContents* ACWebContentsDelegate::AddNewContents(
    content::WebContents* source,
    std::unique_ptr<content::WebContents> new_contents,
    const GURL& target_url,
    WindowOpenDisposition disposition,
    const blink::mojom::WindowFeatures& window_features,
    bool user_gesture,
    bool* was_blocked) {
  if (InterceptAppURL(source, target_url, user_gesture)) {
    return nullptr;
  }
  if (host_ && new_contents) {
    TabBridge* bridge = TabBridge::GetOrCreate(new_contents.get());
    bridge->set_open({disposition, source ? source->GetWeakPtr() : nullptr});
    if (disposition == WindowOpenDisposition::kNewPopup) {
      NSMutableDictionary* features = [NSMutableDictionary dictionary];
      const gfx::Rect& bounds = window_features.bounds;
      if (window_features.has_x) {
        features[@"x"] = @(bounds.x());
      }
      if (window_features.has_y) {
        features[@"y"] = @(bounds.y());
      }
      if (window_features.has_width) {
        features[@"width"] = @(bounds.width());
      }
      if (window_features.has_height) {
        features[@"height"] = @(bounds.height());
      }
      bridge->set_popup_features(features);
    }
    if (IsWindowDisposition(disposition)) {
      disposition = WindowOpenDisposition::kNewForegroundTab;
    }
  }
  return BrowserWebContentsDelegate::AddNewContents(
      source, std::move(new_contents), target_url, disposition,
      window_features, user_gesture, was_blocked);
}

void ACWebContentsDelegate::RunFileChooser(
    content::RenderFrameHost* render_frame_host,
    scoped_refptr<content::FileSelectListener> listener,
    const blink::mojom::FileChooserParams& params) {
  if (g_ardia_agent_file_chooser &&
      g_ardia_agent_file_chooser(render_frame_host, &listener, params)) {
    return;
  }
  if (AnswerFileChooserFromHost(render_frame_host, listener, params)) {
    return;
  }
  BrowserWebContentsDelegate::RunFileChooser(render_frame_host, std::move(listener), params);
}

void ACWebContentsDelegate::UpdateTargetURL(content::WebContents* source,
                                            const GURL& url) {
  BrowserWebContentsDelegate::UpdateTargetURL(source, url);
  ArdiaCoreTab* tab = TabBridge::GetOrCreate(source)->tab();
  id<ArdiaCoreTabDelegate> delegate = tab.delegate;
  if ([delegate respondsToSelector:@selector(tab:didChangeStatusText:)]) {
    [delegate tab:tab didChangeStatusText:base::SysUTF8ToNSString(url.spec())];
  }
}

void ACWebContentsDelegate::RequestMediaAccessPermission(
    content::WebContents* web_contents,
    const content::MediaStreamRequest& request,
    content::MediaResponseCallback callback) {
  content::MediaStreamRequest granted(request);
  ApplyDesktopCaptureGrant(web_contents, granted);
  KeepAudioCaptureFake(granted);
  BrowserWebContentsDelegate::RequestMediaAccessPermission(web_contents, granted,
                                                           std::move(callback));
}

void ACWebContentsDelegate::ActivateContents(content::WebContents* contents) {
  ArdiaCoreTab* tab = TabBridge::GetOrCreate(contents)->tab();
  id<ArdiaCoreTabDelegate> delegate = tab.delegate;
  if (![delegate respondsToSelector:@selector(tab:requestsActivation:)]) {
    BrowserWebContentsDelegate::ActivateContents(contents);
    return;
  }
  const bool pip =
      PictureInPictureWindowManager::GetInstance()->GetWebContents() == contents;
  [delegate tab:tab requestsActivation:pip ? @"pictureInPicture" : @"page"];
}

void ACWebContentsDelegate::RendererUnresponsive(
    content::WebContents* source,
    content::RenderWidgetHost* render_widget_host,
    base::RepeatingClosure hang_monitor_restarter) {
  TabBridge::GetOrCreate(source)->SetUnresponsive(
      render_widget_host, std::move(hang_monitor_restarter));
}

void ACWebContentsDelegate::RendererResponsive(
    content::WebContents* source,
    content::RenderWidgetHost* render_widget_host) {
  TabBridge::GetOrCreate(source)->SetResponsive(render_widget_host);
}

content::JavaScriptDialogManager*
ACWebContentsDelegate::GetJavaScriptDialogManager(content::WebContents* source) {
  TabBridge* bridge = source ? TabBridge::FromWebContents(source) : nullptr;
  if (bridge && bridge->asking_before_leaving()) {
    return javascript_dialogs::TabModalDialogManager::FromWebContents(source);
  }
  return BrowserWebContentsDelegate::GetJavaScriptDialogManager(source);
}

void ACWebContentsDelegate::BeforeUnloadFired(content::WebContents* source,
                                              bool proceed,
                                              bool* proceed_to_fire_unload) {
  TabBridge* bridge = source ? TabBridge::FromWebContents(source) : nullptr;
  if (bridge && bridge->TakeAnsweredLeaveAsk() &&
      !bridge->closing_after_unload()) {
    BrowserWindowInterface* browser =
        GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(source);
    if (!browser ||
        !UnloadController::From(browser)->is_attempting_to_close_browser()) {
      *proceed_to_fire_unload = false;
      return;
    }
  }
  BrowserWebContentsDelegate::BeforeUnloadFired(source, proceed,
                                                proceed_to_fire_unload);
}

void ACWebContentsDelegate::CloseContents(content::WebContents* source) {
  TabBridge* bridge = source ? TabBridge::FromWebContents(source) : nullptr;
  if (bridge && bridge->asking_before_leaving() &&
      !browser_shutdown::HasShutdownStarted()) {
    bridge->CloseAfterLeaveAsk();
    return;
  }
  if (!bridge || !bridge->closing_after_unload()) {
    BrowserWebContentsDelegate::CloseContents(source);
    return;
  }
  BrowserWindowInterface* browser =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(source);
  if (!browser) {
    return;
  }
  if (!UnloadController::From(browser)->CanCloseContents(source)) {
    BrowserWebContentsDelegate::CloseContents(source);
    return;
  }
  DeleteTabClosedByHost(source);
}

void ACWebContentsDelegate::LoadingStateChanged(content::WebContents* source,
                                                bool should_show_loading_ui) {
  BrowserWebContentsDelegate::LoadingStateChanged(source, should_show_loading_ui);
  TabBridge* bridge = source ? TabBridge::FromWebContents(source) : nullptr;
  if (!bridge) {
    return;
  }
  ScopedNotifying notifying(ScopedNotifying::Kind::kNavigation);
  bridge->SyncLoadingUi();
}

}
