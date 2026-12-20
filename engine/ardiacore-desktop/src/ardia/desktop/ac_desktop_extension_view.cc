#include "ardia/desktop/ac_desktop_extension_view.h"

#include <algorithm>
#include <cmath>
#include <memory>
#include <utility>

#include "base/functional/bind.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/extensions/extension_view_host.h"
#include "chrome/browser/extensions/extension_view_host_factory.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/web_contents.h"
#include "extensions/browser/extension_util.h"
#include "extensions/common/constants.h"
#include "extensions/common/extension.h"
#include "ui/display/display.h"
#include "ui/display/screen.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/views/controls/webview/webview.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_delegate.h"
#include "ui/views/window/native_frame_view.h"
#include "url/gurl.h"

namespace ardia::desktop {

namespace {

constexpr int kParkedCoordinate = -32000;
constexpr int kPopupMinWidth = 25;
constexpr int kPopupMinHeight = 25;
constexpr int kPopupMaxWidth = 800;
constexpr int kPopupMaxHeight = 600;
constexpr gfx::Size kPopupMinimum(kPopupMinWidth, kPopupMinHeight);
constexpr gfx::Size kPopupMaximum(kPopupMaxWidth, kPopupMaxHeight);
constexpr gfx::Size kStartingSize(kPopupMinWidth, kPopupMinHeight);

}

base::DictValue PreferredSizeEvent(const std::string& key,
                                   const gfx::Size& size,
                                   float content_scale) {
  base::DictValue event;
  event.Set("event", "preferredSize");
  event.Set("key", key);
  event.Set("width", size.width());
  event.Set("height", size.height());
  if (std::isfinite(content_scale) && content_scale > 0) {
    event.Set("scale", static_cast<double>(content_scale));
  }
  return event;
}

DesktopExtensionViewOptions::DesktopExtensionViewOptions() = default;
DesktopExtensionViewOptions::DesktopExtensionViewOptions(
    DesktopExtensionViewOptions&&) = default;
DesktopExtensionViewOptions& DesktopExtensionViewOptions::operator=(
    DesktopExtensionViewOptions&&) = default;
DesktopExtensionViewOptions::~DesktopExtensionViewOptions() = default;

std::unique_ptr<DesktopExtensionView> DesktopExtensionView::Open(
    Browser* browser,
    const GURL& url,
    DesktopExtensionViewKind kind,
    Resized resized,
    base::OnceClosure closed,
    DesktopExtensionViewOptions options) {
  if (!browser || browser->IsDeleteScheduled() ||
      !url.SchemeIs(extensions::kExtensionScheme)) {
    return nullptr;
  }
  Profile* profile = browser->GetProfile();
  const extensions::Extension* extension =
      extensions::ExtensionRegistry::Get(profile)->enabled_extensions().GetByID(
          std::string(url.host()));
  if (!extension ||
      (profile->IsOffTheRecord() &&
       !extensions::util::IsIncognitoEnabled(extension->id(), profile))) {
    return nullptr;
  }
  std::unique_ptr<extensions::ExtensionViewHost> host =
      kind == DesktopExtensionViewKind::kPopup
          ? extensions::ExtensionViewHostFactory::CreatePopupHost(*extension,
                                                                  url, browser)
          : extensions::ExtensionViewHostFactory::CreateSidePanelHost(
                *extension, url, browser, nullptr);
  if (!host) {
    return nullptr;
  }
  std::unique_ptr<DesktopExtensionView> view(new DesktopExtensionView(
      std::move(host), browser, kind, std::move(resized), std::move(closed),
      std::move(options.before_widget_close)));
  view->BuildWidget(std::move(options.configure_params));
  view->host_->CreateRendererSoon();
  return view;
}

DesktopExtensionView::DesktopExtensionView(
    std::unique_ptr<extensions::ExtensionViewHost> host,
    Browser* browser,
    DesktopExtensionViewKind kind,
    Resized resized,
    base::OnceClosure closed,
    base::OnceCallback<void(gfx::NativeWindow)> before_widget_close)
    : host_(std::move(host)),
      browser_(browser),
      kind_(kind),
      resized_(std::move(resized)),
      closed_(std::move(closed)),
      before_widget_close_(std::move(before_widget_close)),
      maximum_size_(kPopupMaximum) {
  host_->set_view(this);
  Observe(host_->host_contents());
  host_->SetCloseHandler(base::BindOnce(&DesktopExtensionView::ClosedByChrome,
                                        weak_factory_.GetWeakPtr()));
  browser_observation_.Observe(GlobalBrowserCollection::GetInstance());
  content::BrowserContext* context = host_->browser_context();
  registry_observation_.Observe(extensions::ExtensionRegistry::Get(context));
  hosts_observation_.Observe(extensions::ExtensionHostRegistry::Get(context));
  profile_observation_.Observe(Profile::FromBrowserContext(context));
}

DesktopExtensionView::~DesktopExtensionView() {
  weak_factory_.InvalidateWeakPtrs();
  closed_.Reset();
  Observe(nullptr);
  if (web_view_) {
    web_view_->SetWebContents(nullptr);
    web_view_ = nullptr;
  }
  if (widget_) {
    if (before_widget_close_) {
      std::move(before_widget_close_).Run(widget_->GetNativeWindow());
    }
    widget_->CloseNow();
    widget_.reset();
  }
  delegate_.reset();
  host_->set_view(nullptr);
}

void DesktopExtensionView::BuildWidget(
    base::OnceCallback<void(views::Widget::InitParams*)> configure_params) {
  delegate_ = std::make_unique<views::WidgetDelegate>();
  delegate_->SetFrameViewFactory(base::BindRepeating(
      [](views::Widget* widget) -> std::unique_ptr<views::FrameView> {
        return std::make_unique<views::NativeFrameView>(widget);
      }));
  web_view_ = delegate_->SetContentsView(
      std::make_unique<views::WebView>(host_->browser_context()));
  widget_ = std::make_unique<views::Widget>();
  views::Widget::InitParams params(
      views::Widget::InitParams::CLIENT_OWNS_WIDGET,
      views::Widget::InitParams::TYPE_WINDOW);
  params.delegate = delegate_.get();
  params.bounds = gfx::Rect(gfx::Point(kParkedCoordinate, kParkedCoordinate),
                            kStartingSize);
  params.remove_standard_frame = true;
  params.shadow_type = views::Widget::InitParams::ShadowType::kNone;
  params.opacity = views::Widget::InitParams::WindowOpacity::kOpaque;
  params.name = "ArdiaExtensionView";
  if (configure_params) {
    std::move(configure_params).Run(&params);
  }
  widget_->Init(std::move(params));
  web_view_->SetWebContents(contents());
}

content::WebContents* DesktopExtensionView::contents() const {
  return host_->host_contents();
}

gfx::NativeWindow DesktopExtensionView::native_window() const {
  return widget_ ? widget_->GetNativeWindow() : gfx::NativeWindow();
}

views::Widget* DesktopExtensionView::widget() const {
  return widget_.get();
}

void DesktopExtensionView::ShowInactive() {
  if (widget_ && !widget_->IsVisible()) {
    widget_->ShowInactive();
  }
}

void DesktopExtensionView::SetMaximumWidth(int width) {
  const gfx::Size maximum(std::clamp(width, kPopupMinWidth, kPopupMaxWidth),
                          kPopupMaxHeight);
  if (maximum == maximum_size_) {
    return;
  }
  maximum_size_ = maximum;
  content::RenderFrameHost* frame = contents()->GetPrimaryMainFrame();
  if (frame && frame->IsRenderFrameLive()) {
    EnableAutoResize(frame);
  }
}

float DesktopExtensionView::ContentScale() const {
  if (content::RenderWidgetHostView* view =
          contents()->GetRenderWidgetHostView()) {
    return view->GetDeviceScaleFactor();
  }
  display::Screen* screen = display::Screen::Get();
  gfx::NativeView native = contents()->GetNativeView();
  if (!screen || !native) {
    return 0;
  }
  return screen->GetDisplayNearestView(native).device_scale_factor();
}

gfx::NativeView DesktopExtensionView::GetNativeView() {
  return contents()->GetNativeView();
}

void DesktopExtensionView::ResizeDueToAutoResize(
    content::WebContents* web_contents,
    const gfx::Size& new_size) {
  if (kind_ != DesktopExtensionViewKind::kPopup ||
      !report_.Take(new_size.width(), new_size.height(), ContentScale())) {
    return;
  }
  if (resized_) {
    resized_.Run(new_size);
  }
}

void DesktopExtensionView::RefreshContentScale() {
  if (kind_ != DesktopExtensionViewKind::kPopup ||
      !report_.Rescale(ContentScale())) {
    return;
  }
  if (resized_) {
    resized_.Run(gfx::Size(report_.width(), report_.height()));
  }
}

void DesktopExtensionView::OnDisplayMetricsChanged(
    const display::Display& display,
    uint32_t changed_metrics) {
  if (!(changed_metrics &
        display::DisplayObserver::DISPLAY_METRIC_DEVICE_SCALE_FACTOR)) {
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&DesktopExtensionView::RefreshContentScale,
                                weak_factory_.GetWeakPtr()));
}

void DesktopExtensionView::RenderFrameCreated(
    content::RenderFrameHost* render_frame_host) {
  if (render_frame_host == contents()->GetPrimaryMainFrame()) {
    EnableAutoResize(render_frame_host);
  }
}

bool DesktopExtensionView::HandleKeyboardEvent(
    content::WebContents* source,
    const input::NativeWebKeyboardEvent& event) {
  return false;
}

void DesktopExtensionView::OnLoaded() {}

void DesktopExtensionView::RenderFrameHostChanged(
    content::RenderFrameHost* old_host,
    content::RenderFrameHost* new_host) {
  if (old_host && new_host == contents()->GetPrimaryMainFrame() &&
      new_host->IsRenderFrameLive()) {
    EnableAutoResize(new_host);
  }
}

void DesktopExtensionView::OnBrowserClosed(BrowserWindowInterface* browser) {
  if (browser != browser_) {
    return;
  }
  browser_ = nullptr;
  CloseNow();
}

void DesktopExtensionView::OnExtensionUnloaded(
    content::BrowserContext* browser_context,
    const extensions::Extension* extension,
    extensions::UnloadedExtensionReason reason) {
  if (extension->id() == host_->extension_id()) {
    CloseNow();
  }
}

void DesktopExtensionView::OnShutdown(extensions::ExtensionRegistry* registry) {
  registry_observation_.Reset();
  CloseNow();
}

void DesktopExtensionView::OnExtensionHostRenderProcessGone(
    content::BrowserContext* browser_context,
    extensions::ExtensionHost* extension_host) {
  if (extension_host == host_.get()) {
    CloseSoon();
  }
}

void DesktopExtensionView::OnExtensionHostRegistryShutdown(
    extensions::ExtensionHostRegistry* registry) {
  hosts_observation_.Reset();
  CloseNow();
}

void DesktopExtensionView::OnProfileWillBeDestroyed(Profile* profile) {
  profile_observation_.Reset();
  CloseNow();
}

void DesktopExtensionView::EnableAutoResize(content::RenderFrameHost* frame) {
  if (kind_ != DesktopExtensionViewKind::kPopup || !frame->GetView()) {
    return;
  }
  frame->GetView()->EnableAutoResize(kPopupMinimum, maximum_size_);
}

void DesktopExtensionView::ClosedByChrome(extensions::ExtensionHost* host) {
  CloseSoon();
}

void DesktopExtensionView::CloseSoon() {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&DesktopExtensionView::CloseNow,
                                weak_factory_.GetWeakPtr()));
}

void DesktopExtensionView::CloseNow() {
  if (closed_) {
    std::move(closed_).Run();
  }
}

}
