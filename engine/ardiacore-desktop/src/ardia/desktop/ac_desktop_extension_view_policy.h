#ifndef ARDIA_DESKTOP_AC_DESKTOP_EXTENSION_VIEW_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_EXTENSION_VIEW_POLICY_H_

#include <cmath>
#include <map>
#include <string>

namespace ardia::desktop {

inline bool UsableContentScale(float scale) {
  return std::isfinite(scale) && scale > 0;
}

class PopupSizeReport {
 public:
  bool Take(int width, int height, float scale) {
    const bool rescaled = UsableContentScale(scale) &&
                          std::fabs(scale - scale_) > kScaleTolerance;
    if (sized_ && width == width_ && height == height_ && !rescaled) {
      return false;
    }
    sized_ = true;
    width_ = width;
    height_ = height;
    if (rescaled) {
      scale_ = scale;
    }
    return true;
  }

  bool Rescale(float scale) { return sized_ && Take(width_, height_, scale); }

  bool sized() const { return sized_; }
  int width() const { return width_; }
  int height() const { return height_; }
  float scale() const { return scale_; }

 private:
  static constexpr float kScaleTolerance = 1e-3f;
  bool sized_ = false;
  int width_ = 0;
  int height_ = 0;
  float scale_ = 0;
};

template <typename Browser, typename Hosted, typename Window, typename Profile>
Browser* ShownBrowserIn(const std::map<Browser*, Hosted>& hosted,
                        const std::map<Window, Browser*>& actions,
                        Window window,
                        Profile* profile) {
  if (auto action = actions.find(window); action != actions.end()) {
    auto found = hosted.find(action->second);
    if (found != hosted.end() && found->second.parent == window &&
        !found->second.shown.empty() && action->second->GetProfile() == profile) {
      return action->second;
    }
  }
  for (const auto& [browser, slot] : hosted) {
    if (slot.parent == window && !slot.shown.empty() &&
        browser->GetProfile() == profile) {
      return browser;
    }
  }
  return nullptr;
}

template <typename Browser, typename Hosted, typename Window, typename Profile>
Browser* ExtensionViewBrowser(const std::map<Browser*, Hosted>& hosted,
                              const std::map<Window, Browser*>& actions,
                              Window window,
                              Profile* profile,
                              const std::string& source,
                              Browser* owner,
                              bool popup) {
  if (source.empty()) {
    return ShownBrowserIn(hosted, actions, window, profile);
  }
  auto found = hosted.find(owner);
  if (!owner || found == hosted.end() || found->second.parent != window ||
      owner->GetProfile() != profile) {
    return nullptr;
  }
  if (found->second.shown == source) {
    return owner;
  }
  auto action = actions.find(window);
  if (!popup || action == actions.end() || action->second != owner) {
    return nullptr;
  }
  for (const auto& entry : hosted) {
    if (entry.second.parent == window && !entry.second.shown.empty()) {
      return nullptr;
    }
  }
  return owner;
}

}

#endif
