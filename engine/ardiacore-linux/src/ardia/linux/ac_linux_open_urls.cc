#include "ardia/linux/ac_linux_open_urls.h"

#include <algorithm>
#include <utility>

namespace ardia::linux_open_urls {

namespace {

constexpr std::string_view kChromiumSwitches[] = {
    "app",          "app-id",       "incognito",         "guest",        "kiosk",
    "new-window",   "headless",     "no-startup-window", "silent-launch", "profile-directory",
    "profile-email", "load-and-launch-app", "install-chrome-app",
};

constexpr std::string_view kShellSchemes[] = {"http", "https", "file"};

char Lower(char c) {
  return c >= 'A' && c <= 'Z' ? static_cast<char>(c - 'A' + 'a') : c;
}

bool Printable(std::string_view text) {
  return std::ranges::none_of(text, [](char c) {
    const unsigned char byte = static_cast<unsigned char>(c);
    return byte <= 0x20 || byte == 0x7f;
  });
}

}

bool SwitchKeepsChromiumOpening(std::string_view name) {
  return std::ranges::find(kChromiumSwitches, name) != std::end(kChromiumSwitches);
}

bool SchemeGoesToShell(std::string_view url) {
  const size_t colon = url.find(':');
  if (colon == std::string_view::npos || colon == 0) return false;
  std::string scheme(url.substr(0, colon));
  std::ranges::transform(scheme, scheme.begin(), Lower);
  if (std::ranges::find(kShellSchemes, std::string_view(scheme)) == std::end(kShellSchemes)) return false;
  return url.substr(colon + 1).starts_with("//");
}

bool ShellTakesUrl(std::string_view url) {
  return !url.empty() && url.size() <= kUrlBytes && Printable(url) && SchemeGoesToShell(url);
}

bool ShellTakesLaunch(const Launch& launch) {
  if (launch.background || launch.urls.empty() || launch.urls.size() > kLaunchUrls) return false;
  if (!launch.process_startup && !launch.has_window) return false;
  if (std::ranges::any_of(launch.switches, SwitchKeepsChromiumOpening)) return false;
  return std::ranges::all_of(launch.urls, [](const std::string& url) { return ShellTakesUrl(url); });
}

std::optional<WindowAsk> ShellWindowFor(const Launch& launch) {
  if (launch.background || launch.process_startup || !launch.has_window) return std::nullopt;
  WindowAsk ask;
  bool switched = false;
  for (const std::string& name : launch.switches) {
    if (!SwitchKeepsChromiumOpening(name)) continue;
    if (name != "incognito" && name != "new-window") return std::nullopt;
    switched = true;
    ask.private_window |= name == "incognito";
  }
  if (!switched && !launch.urls.empty()) return std::nullopt;
  if (launch.urls.size() > kLaunchUrls) return std::nullopt;
  if (!std::ranges::all_of(launch.urls, [](const std::string& url) { return ShellTakesUrl(url); })) return std::nullopt;
  ask.urls = launch.urls;
  return ask;
}

bool ChromiumOpensWebApp(bool background, std::string_view app_id, bool has_app_url) {
  return !background && (!app_id.empty() || has_app_url);
}

Inbox::Inbox() = default;
Inbox::~Inbox() = default;

Activation LinkActivation(std::string_view xdg, std::string_view desktop, bool background) {
  if (background) return {{}, true};
  for (std::string_view token : {xdg, desktop}) {
    if (!token.empty() && token.size() <= 1024 &&
        std::ranges::all_of(token, [](unsigned char c) { return c >= 0x21 && c <= 0x7e; })) {
      return {std::string(token), false};
    }
  }
  return {};
}

size_t Inbox::Add(const std::vector<std::string>& urls, Activation activation) {
  const size_t added = std::min(urls.size(), kPendingUrls - pending_);
  if (added != 0) {
    batches_.push_back({{urls.begin(), urls.begin() + added}, std::move(activation)});
    pending_ += added;
  }
  return added;
}

std::vector<LinkBatch> Inbox::Take() {
  pending_ = 0;
  return std::exchange(batches_, {});
}

}
