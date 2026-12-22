#include "ardia/linux/ac_linux_x11_host.h"

#include <algorithm>
#include <limits>
#include <set>
#include <string_view>

#include "ardia/linux/ac_linux_wayland_host.h"
#include "base/environment.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/base/base_window.h"
#include "ui/base/ozone_buildflags.h"
#include "ui/display/display.h"
#include "ui/display/screen.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/gfx/native_ui_types.h"
#include "ui/ozone/platform_selection.h"

#if BUILDFLAG(SUPPORTS_OZONE_X11)
#include "ui/gfx/x/connection.h"
#include "ui/gfx/x/shape.h"
#include "ui/gfx/x/xproto.h"
#endif

namespace ardiacore::linux_app {

namespace {

constexpr int16_t kParkedX11Coord = -32000;

int16_t ClampInt16(int value) {
  return static_cast<int16_t>(
      std::clamp<int>(value, std::numeric_limits<int16_t>::min(),
                      std::numeric_limits<int16_t>::max()));
}

#if BUILDFLAG(SUPPORTS_OZONE_X11)
x11::Connection* ActiveX11Connection() {
  if (!IsRunningOnX11()) {
    return nullptr;
  }
  x11::Connection* connection = x11::Connection::Get();
  return connection && connection->Ready() ? connection : nullptr;
}
#endif

}

LinuxDisplayInfo::LinuxDisplayInfo() = default;
LinuxDisplayInfo::~LinuxDisplayInfo() = default;

void LinuxDisplayInfo::EnsureInitialized() {
  if (initialized_) {
    return;
  }
  initialized_ = true;
  display_.size = sizeof(ArdiaEngineDisplay);
  display_.kind = ARDIA_ENGINE_SURFACE_NONE;
  display_.name = "";
  display_.nativeDisplay = nullptr;

  const char* platform_raw = ui::GetOzonePlatformName();
  const std::string_view platform(platform_raw ? platform_raw : "");
  const auto env = base::Environment::Create();

  if (platform == "x11") {
    display_.kind = ARDIA_ENGINE_SURFACE_X11;
#if BUILDFLAG(SUPPORTS_OZONE_X11)
    if (x11::Connection* connection = ActiveX11Connection()) {
      name_ = connection->DisplayString();
    }
#endif
    if (name_.empty()) {
      name_ = env->GetVar("DISPLAY").value_or("");
    }
    display_.name = name_.c_str();
    return;
  }

  if (platform == "wayland") {
    display_.kind = ARDIA_ENGINE_SURFACE_WAYLAND;
    name_ = env->GetVar("WAYLAND_DISPLAY").value_or("");
    display_.name = name_.c_str();
    display_.nativeDisplay = EngineWaylandDisplay();
    return;
  }
}

const ArdiaEngineDisplay* LinuxDisplayInfo::Get() {
  EnsureInitialized();
  return &display_;
}

uint32_t LinuxDisplayInfo::Kind() {
  EnsureInitialized();
  return display_.kind;
}

bool IsRunningOnX11() {
  const char* platform = ui::GetOzonePlatformName();
  return platform && std::string_view(platform) == "x11";
}

uint32_t X11WindowOfNative(gfx::NativeWindow native) {
  if (!native || !native->GetHost()) {
    return 0;
  }
  return static_cast<uint32_t>(native->GetHost()->GetAcceleratedWidget());
}

uint32_t X11WindowOf(BrowserWindowInterface* browser) {
  if (!browser) {
    return 0;
  }
  ui::BaseWindow* window = browser->GetWindow();
  return window ? X11WindowOfNative(window->GetNativeWindow()) : 0;
}

double DeviceScaleForNative(gfx::NativeWindow native) {
  display::Screen* screen = display::Screen::Get();
  if (!native || !screen) {
    return 1.0;
  }
  const float scale = screen->GetDisplayNearestWindow(native).device_scale_factor();
  return scale > 0.0f ? static_cast<double>(scale) : 1.0;
}

double DeviceScaleForBrowser(BrowserWindowInterface* browser) {
  if (!browser) {
    return 1.0;
  }
  ui::BaseWindow* window = browser->GetWindow();
  return DeviceScaleForNative(window ? window->GetNativeWindow() : nullptr);
}

bool X11WindowExists(uint64_t xid) {
  if (xid == 0 || xid > 0xFFFFFFFFu) {
    return false;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return false;
  }
  auto reply = connection
                   ->GetWindowAttributes(
                       {static_cast<x11::Window>(static_cast<uint32_t>(xid))})
                   .Sync();
  return static_cast<bool>(reply);
#else
  return false;
#endif
}

void SetX11DialogParent(gfx::NativeWindow dialog, uint64_t parent) {
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  const uint32_t window = IsRunningOnX11() ? X11WindowOfNative(dialog) : 0;
  if (window == 0 || !X11WindowExists(parent)) {
    return;
  }
  ActiveX11Connection()->SetProperty(
      static_cast<x11::Window>(window), x11::Atom::WM_TRANSIENT_FOR,
      x11::Atom::WINDOW,
      static_cast<x11::Window>(static_cast<uint32_t>(parent)));
#endif
}

void ParkX11PageWindow(uint32_t page_xid) {
  if (page_xid == 0) {
    return;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return;
  }
  const auto window = static_cast<x11::Window>(page_xid);
  connection->UnmapWindow({window});
  connection->ChangeWindowAttributes({
      .window = window,
      .override_redirect = x11::Bool32(true),
  });
  connection->ReparentWindow(
      {window, connection->default_root(), kParkedX11Coord, kParkedX11Coord})
      .Sync();
  connection->ConfigureWindow({
      .window = window,
      .x = static_cast<int32_t>(kParkedX11Coord),
      .y = static_cast<int32_t>(kParkedX11Coord),
      .border_width = 0u,
  });
  connection->Flush();
#endif
}

bool ShowX11PageInParent(uint32_t page_xid,
                         uint32_t parent_xid,
                         int x,
                         int y,
                         int width,
                         int height,
                         BrowserWindowInterface* browser) {
  if (page_xid == 0 || parent_xid == 0) {
    return false;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return false;
  }
  const auto page = static_cast<x11::Window>(page_xid);
  const auto parent = static_cast<x11::Window>(parent_xid);
  const int safe_w = std::max(1, width);
  const int safe_h = std::max(1, height);

  auto tree = connection->QueryTree({page}).Sync();
  if (!tree) {
    return false;
  }
  const bool already_child = tree->parent == parent;
  if (!already_child) {
    auto unmap = connection->UnmapWindow({page}).Sync();
    if (unmap.error) {
      return false;
    }
    auto reparent =
        connection
            ->ReparentWindow({page, parent, ClampInt16(x), ClampInt16(y)})
            .Sync();
    if (reparent.error) {
      return false;
    }
  }
  auto configure = connection
                       ->ConfigureWindow({
                           .window = page,
                           .x = x,
                           .y = y,
                           .width = static_cast<uint32_t>(safe_w),
                           .height = static_cast<uint32_t>(safe_h),
                           .border_width = 0u,
                       })
                       .Sync();
  if (configure.error) {
    return false;
  }
  auto map = connection->MapWindow({page}).Sync();
  if (map.error) {
    return false;
  }
  connection->Flush();

  if (browser && browser->GetWindow()) {
    gfx::NativeWindow native = browser->GetWindow()->GetNativeWindow();
    if (native && native->GetHost()) {
      native->GetHost()->SetBoundsInPixels(gfx::Rect(x, y, safe_w, safe_h));
    }
  }
  return true;
#else
  return false;
#endif
}

void HideX11PageWindow(uint32_t page_xid, bool reparent_to_root) {
  if (page_xid == 0) {
    return;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return;
  }
  const auto page = static_cast<x11::Window>(page_xid);
  connection->UnmapWindow({page});
  if (reparent_to_root) {
    connection
        ->ReparentWindow(
            {page, connection->default_root(), kParkedX11Coord, kParkedX11Coord})
        .Sync();
    connection->Sync();
    return;
  }
  connection->Flush();
#endif
}

void ClearX11WindowShape(uint32_t window_xid) {
  if (window_xid == 0) {
    return;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return;
  }
  connection->shape().Mask(x11::Shape::MaskRequest{
      .operation = x11::Shape::So::Set,
      .destination_kind = x11::Shape::Sk::Bounding,
      .destination_window = static_cast<x11::Window>(window_xid),
      .source_bitmap = x11::Pixmap::None,
  });
  connection->Flush();
#endif
}

void ReparentX11WindowToRoot(uint32_t page_xid) {
  HideX11PageWindow(page_xid, true);
}

bool X11WindowIsChildOf(uint32_t child_xid, uint32_t parent_xid) {
  if (child_xid == 0 || parent_xid == 0) {
    return false;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return false;
  }
  auto tree = connection->QueryTree({static_cast<x11::Window>(child_xid)}).Sync();
  return tree && tree->parent == static_cast<x11::Window>(parent_xid);
#else
  return false;
#endif
}

bool X11WindowIsDescendantOf(uint32_t child_xid, uint32_t ancestor_xid) {
  if (child_xid == 0 || ancestor_xid == 0) {
    return false;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return false;
  }
  const auto target = static_cast<x11::Window>(ancestor_xid);
  auto current = static_cast<x11::Window>(child_xid);
  std::set<x11::Window> visited;
  while (visited.insert(current).second) {
    auto tree = connection->QueryTree({current}).Sync();
    if (!tree || tree->parent == x11::Window::None) {
      return false;
    }
    if (tree->parent == target) {
      return true;
    }
    if (tree->parent == tree->root || tree->parent == current) {
      return false;
    }
    current = tree->parent;
  }
  return false;
#else
  return false;
#endif
}

void FocusX11PageWindow(uint32_t page_xid) {
  if (page_xid == 0) {
    return;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return;
  }
  connection->SetInputFocus({
      .revert_to = x11::InputFocus::Parent,
      .focus = static_cast<x11::Window>(page_xid),
      .time = x11::Time::CurrentTime,
  });
  connection->Flush();
#endif
}

uint32_t FocusedX11Window() {
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return 0;
  }
  auto reply = connection->GetInputFocus().Sync();
  return reply ? static_cast<uint32_t>(reply->focus) : 0;
#else
  return 0;
#endif
}

std::optional<WindowGeometry> X11WindowGeometry(uint32_t window_xid) {
  if (window_xid == 0) {
    return std::nullopt;
  }
#if BUILDFLAG(SUPPORTS_OZONE_X11)
  x11::Connection* connection = ActiveX11Connection();
  if (!connection) {
    return std::nullopt;
  }
  const auto window = static_cast<x11::Window>(window_xid);
  auto geom = connection->GetGeometry(window).Sync();
  if (!geom) {
    return std::nullopt;
  }
  auto attrs = connection->GetWindowAttributes({window}).Sync();
  WindowGeometry result;
  result.x = geom->x;
  result.y = geom->y;
  result.width = geom->width;
  result.height = geom->height;
  result.mapped = attrs && attrs->map_state != x11::MapState::Unmapped;
  return result;
#else
  return std::nullopt;
#endif
}

}
