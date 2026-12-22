#ifndef ARDIA_LINUX_AC_LINUX_X11_HOST_H_
#define ARDIA_LINUX_AC_LINUX_X11_HOST_H_

#include <cstdint>
#include <optional>
#include <string>

#include "ardia/linux/public/ardia_engine_api.h"
#include "ui/gfx/native_ui_types.h"

class BrowserWindowInterface;

namespace ardiacore::linux_app {

struct WindowGeometry {
  int x = 0;
  int y = 0;
  int width = 0;
  int height = 0;
  bool mapped = false;
};

class LinuxDisplayInfo {
 public:
  LinuxDisplayInfo();
  LinuxDisplayInfo(const LinuxDisplayInfo&) = delete;
  LinuxDisplayInfo& operator=(const LinuxDisplayInfo&) = delete;
  ~LinuxDisplayInfo();

  const ArdiaEngineDisplay* Get();
  uint32_t Kind();

 private:
  void EnsureInitialized();

  bool initialized_ = false;
  std::string name_;
  ArdiaEngineDisplay display_ = {};
};

bool IsRunningOnX11();
uint32_t X11WindowOf(BrowserWindowInterface* browser);
uint32_t X11WindowOfNative(gfx::NativeWindow native);
double DeviceScaleForBrowser(BrowserWindowInterface* browser);
double DeviceScaleForNative(gfx::NativeWindow native);
bool X11WindowExists(uint64_t xid);
void SetX11DialogParent(gfx::NativeWindow dialog, uint64_t parent);
void ParkX11PageWindow(uint32_t page_xid);
bool ShowX11PageInParent(uint32_t page_xid,
                         uint32_t parent_xid,
                         int x,
                         int y,
                         int width,
                         int height,
                         BrowserWindowInterface* browser);
void HideX11PageWindow(uint32_t page_xid, bool reparent_to_root);
void ReparentX11WindowToRoot(uint32_t page_xid);
void ClearX11WindowShape(uint32_t window_xid);
bool X11WindowIsChildOf(uint32_t child_xid, uint32_t parent_xid);
bool X11WindowIsDescendantOf(uint32_t child_xid, uint32_t ancestor_xid);
void FocusX11PageWindow(uint32_t page_xid);
uint32_t FocusedX11Window();
std::optional<WindowGeometry> X11WindowGeometry(uint32_t window_xid);

}

#endif
