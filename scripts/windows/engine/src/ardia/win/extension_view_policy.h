#ifndef ARDIA_WIN_EXTENSION_VIEW_POLICY_H_
#define ARDIA_WIN_EXTENSION_VIEW_POLICY_H_

#include <algorithm>
#include <cmath>

namespace ardia_win::extension_view_policy {

inline constexpr unsigned kSetFocus = 0x0007;
inline constexpr unsigned kKillFocus = 0x0008;
inline constexpr unsigned kWindowPosChanged = 0x0047;
inline constexpr int kPopupMinWidth = 25;
inline constexpr int kPopupMaxWidth = 800;
inline constexpr int kWindowEdge = 8;

enum class Step { kNone, kActivate, kDeactivate };

inline Step StepFor(unsigned message, bool hosted_as_child) {
  if (!hosted_as_child) {
    return Step::kNone;
  }
  if (message == kSetFocus) {
    return Step::kActivate;
  }
  if (message == kKillFocus) {
    return Step::kDeactivate;
  }
  return Step::kNone;
}

inline bool RefreshesScaleOn(unsigned message) {
  return message == kWindowPosChanged;
}

inline bool TakesFocusOnPress(bool hosted_as_child, bool has_focus) {
  return hosted_as_child && !has_focus;
}

inline bool UsableScale(double scale) {
  return std::isfinite(scale) && scale > 0;
}

inline int PopupMaxWidth(int client_width_pixels,
                         double window_scale,
                         double content_scale) {
  if (client_width_pixels <= 0 || !UsableScale(window_scale)) {
    return kPopupMaxWidth;
  }
  const double content =
      UsableScale(content_scale) ? content_scale : window_scale;
  const double room = client_width_pixels - 2 * kWindowEdge * window_scale;
  const int width = static_cast<int>(std::floor(room / content + 1e-6));
  return std::clamp(width, kPopupMinWidth, kPopupMaxWidth);
}

}

#endif
