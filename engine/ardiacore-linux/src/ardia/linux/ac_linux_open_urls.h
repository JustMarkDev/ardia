#ifndef ARDIA_LINUX_AC_LINUX_OPEN_URLS_H_
#define ARDIA_LINUX_AC_LINUX_OPEN_URLS_H_

#include <cstddef>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace ardia::linux_open_urls {

inline constexpr char kEventCapability[] = "ArdiaShell.onOpenURLs";
inline constexpr char kListenCall[] = "ArdiaShell.listenForOpenURLs";
inline constexpr const char* kOpenUrlCapabilities[] = {"ArdiaShell.onOpenURLs", "ArdiaShell.listenForOpenURLs"};

inline constexpr char kAddedNoStartupWindow[] = "ardia-added-no-startup-window";

inline constexpr size_t kUrlBytes = 32 * 1024;
inline constexpr size_t kLaunchUrls = 64;
inline constexpr size_t kPendingUrls = 256;
inline constexpr size_t kPendingWindows = 16;

struct Launch {
  std::vector<std::string> switches;
  std::vector<std::string> urls;
  bool background = false;
  bool process_startup = false;
  bool has_window = false;
};

bool SwitchKeepsChromiumOpening(std::string_view name);
bool SchemeGoesToShell(std::string_view url);
bool ShellTakesUrl(std::string_view url);
bool ShellTakesLaunch(const Launch& launch);
struct Activation {
  std::string token;
  bool background = false;
};

Activation LinkActivation(std::string_view xdg, std::string_view desktop, bool background);

struct WindowAsk {
  bool private_window = false;
  std::vector<std::string> urls;
  Activation activation;
};

std::optional<WindowAsk> ShellWindowFor(const Launch& launch);
bool ChromiumOpensWebApp(bool background, std::string_view app_id, bool has_app_url);

struct LinkBatch {
  std::vector<std::string> urls;
  Activation activation;
};

class Inbox {
 public:
  Inbox();
  ~Inbox();
  Inbox(const Inbox&) = delete;
  Inbox& operator=(const Inbox&) = delete;

  size_t Add(const std::vector<std::string>& urls, Activation activation = {});
  std::vector<LinkBatch> Take();
  bool empty() const { return batches_.empty(); }
  size_t pending() const { return pending_; }

 private:
  size_t pending_ = 0;
  std::vector<LinkBatch> batches_;
};

}

#endif
