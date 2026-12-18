#ifndef ARDIA_LINUX_AC_LINUX_PAGE_MESSAGES_H_
#define ARDIA_LINUX_AC_LINUX_PAGE_MESSAGES_H_

#include <stddef.h>
#include <stdint.h>

#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "base/values.h"

namespace ardiacore {

inline constexpr size_t kLinuxPageMessageKindMax = 32;
inline constexpr size_t kLinuxPageMessageBytesMax = 64 * 1024;
inline constexpr size_t kLinuxNowPlayingBytesMax = 1280 * 1024;
inline constexpr size_t kLinuxPageMessageDepthMax = 4;
inline constexpr size_t kLinuxPageUrlMax = 8192;
inline constexpr size_t kLinuxSelectionTextMax = 4000;
inline constexpr std::string_view kLinuxOtherSiteKey = "site";
inline constexpr const char* kLinuxPageMessageRoutes[] = {
    "webView.setPeekModifier", "webView.setSplitLinkModifier", "webView.setSelectionPopover",
    "webView.setCommandScrollZoom", "webView.setBlockAutoplayEverywhere"};

enum class LinuxPageMessageKind {
  kHello,
  kPeekHello,
  kPeekGone,
  kPeek,
  kSelection,
  kScroll,
  kTheme,
  kFaviconLinks,
  kLinkDrop,
  kNowPlaying,
  kNewTabLink,
  kTrustedInput,
};

struct LinuxPageMessage {
  LinuxPageMessageKind kind;
  base::Value data;
};

struct LinuxPageSender {
  bool main = false;
  bool primary = false;
  bool active = false;
};

std::optional<LinuxPageMessageKind> LinuxPageMessageKindOf(std::string_view kind);
bool LinuxPageMessageFromMainOnly(LinuxPageMessageKind kind);
bool LinuxPageMessageEnvelopeFits(std::string_view kind, std::string_view json);
bool LinuxPageSenderAccepted(LinuxPageMessageKind kind, const LinuxPageSender& sender);
std::optional<LinuxPageMessage> NormalizeLinuxPageMessage(LinuxPageMessageKind kind, const base::Value& value);
bool IsLinuxPageHttpUrl(std::string_view url);
bool LinuxAutoplayDecision(bool site_blocks, bool site_is_default, bool block_everywhere);
bool LinuxAutoplayCoversScheme(std::string_view scheme);
std::string LinuxNowPlayingReport(bool present, bool has_video, std::string_view playback_state);

class LinuxPageMessageBudget {
 public:
  static constexpr double kMessages = 64;
  static constexpr double kMessagesPerSecond = 32;
  static constexpr double kBytes = 512 * 1024;
  static constexpr double kBytesPerSecond = 256 * 1024;
  static constexpr int kRefusalsBeforeMute = 256;
  bool Admit(double now_seconds, size_t bytes);
  bool muted() const { return muted_; }
  void Reset();

 private:
  double messages_ = kMessages;
  double bytes_ = kBytes;
  double at_ = -1;
  int refusals_ = 0;
  bool muted_ = false;
};

struct LinuxPageOptions {
  std::string peek = "shift";
  std::string split = "altShift";
  bool selection_popover = true;
  bool SetPeek(std::string_view modifier);
  bool SetSplit(std::string_view modifier);
  std::string EffectiveSplit() const;
  std::optional<std::string> ActionFor(std::string_view key) const;
  base::DictValue PeekConfig(bool other_sites = false) const;
  base::DictValue PageConfig(bool main, bool block_autoplay = false, bool other_sites = false,
                             std::optional<int> embed_input_age_ms = std::nullopt) const;
};

class LinuxTrustedInputs {
 public:
  static constexpr double kLifespanSeconds = 5;
  static constexpr size_t kOriginsKept = 16;
  void Note(std::string_view origin, double now_seconds);
  std::optional<int> AgeMs(std::string_view origin, double now_seconds) const;
  void Reset() { inputs_.clear(); }
  size_t size() const { return inputs_.size(); }

 private:
  std::vector<std::pair<std::string, double>> inputs_;
};

bool LinuxTrustedInputOrigin(std::string_view origin);

}

#endif
