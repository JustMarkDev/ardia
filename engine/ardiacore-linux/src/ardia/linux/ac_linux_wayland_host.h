#ifndef ARDIA_LINUX_AC_LINUX_WAYLAND_HOST_H_
#define ARDIA_LINUX_AC_LINUX_WAYLAND_HOST_H_

#include <cstdint>
#include <optional>

#include "ardia/linux/ac_linux_wayland_keys.h"
#include "ardia/linux/public/ardia_engine_api.h"
#include "base/functional/callback.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/gfx/native_ui_types.h"

class BrowserWindowInterface;

namespace ardiacore::linux_app {

struct WaylandHostWindow {
  void* surface = nullptr;
  void* shell_surface = nullptr;
  void* toplevel = nullptr;
};

struct WaylandHooks {
  void (*after_dispatch)() = nullptr;
  void (*page_focused)(void* page_surface) = nullptr;
  void (*page_gone)(void* page_surface) = nullptr;
  void (*page_committed)(void* page_surface, uint64_t seq) = nullptr;
};

bool IsRunningOnWayland();
void* EngineWaylandDisplay();
std::optional<WaylandHostWindow> WaylandHostFromSurface(
    const ArdiaEngineWindowSurface* surface);
void RememberWaylandHost(uint64_t handle, const WaylandHostWindow& host);
void WaylandTabDrag(uint64_t handle,
                    uint64_t origin,
                    uint32_t serial,
                    base::OnceCallback<void(uint64_t, float, float)> done);
void ForgetWaylandHost(uint64_t handle);
std::optional<WaylandHostWindow> WaylandHostOf(uint64_t handle);
void* WaylandPageSurfaceOf(BrowserWindowInterface* browser);
bool ShowWaylandPageInParent(BrowserWindowInterface* browser,
                             uint64_t parent,
                             int x,
                             int y,
                             int width,
                             int height,
                             double scale,
                             bool size_from_frame);
bool PlaceWaylandPage(BrowserWindowInterface* browser,
                      uint64_t parent,
                      const gfx::Rect& frame,
                      const gfx::Rect& clip_in_frame,
                      uint64_t seq);
bool WaylandPageAttachedTo(BrowserWindowInterface* browser, uint64_t parent);
void* WaylandSurfaceOfNative(gfx::NativeWindow native);
void SetWaylandDialogParent(gfx::NativeWindow dialog, void* parent_toplevel);
bool PlaceWaylandNative(gfx::NativeWindow native,
                        uint64_t parent,
                        const gfx::Rect& frame,
                        const gfx::Rect& clip_in_frame,
                        uint64_t seq);
void SetWaylandNativeKeyboard(gfx::NativeWindow native, bool wanted);
void DetachWaylandNative(gfx::NativeWindow native);
void HideWaylandPage(BrowserWindowInterface* browser, bool detach);
void SetWaylandPageKeyboard(BrowserWindowInterface* browser, bool wanted);
bool WaylandPageHasKeyboardFocus(BrowserWindowInterface* browser);
void ClaimWaylandKey(uint32_t time, uint32_t key);
void InstallWaylandHooks(const WaylandHooks& hooks);

}

#endif
