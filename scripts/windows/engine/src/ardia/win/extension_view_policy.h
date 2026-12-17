#ifndef ARDIA_WIN_EXTENSION_VIEW_POLICY_H_
#define ARDIA_WIN_EXTENSION_VIEW_POLICY_H_

#include <algorithm>
#include <cmath>

namespace ardia_win::extension_view_policy {

inline constexpr unsigned kSetFocus = 0x0007;
inline constexpr unsigned kKillFocus = 0x0008;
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

inline bool TakesFocusOnPress(bool hosted_as_child, bool has_focus) {
  return hosted_as_child && !has_focus;
}

inline int PopupMaxWidth(int client_width_pixels, double scale) {
  if (client_width_pixels <= 0 || !std::isfinite(scale) || scale <= 0) {
    return kPopupMaxWidth;
  }
  const int client_width =
      static_cast<int>(std::floor(client_width_pixels / scale));
  return std::clamp(client_width - 2 * kWindowEdge, kPopupMinWidth,
                    kPopupMaxWidth);
}

}

#endif
