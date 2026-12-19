#ifndef ARDIA_DESKTOP_AC_DESKTOP_RULESET_HOLD_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_RULESET_HOLD_POLICY_H_

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace ardia::desktop_ruleset_hold {

inline constexpr int64_t kDeadlineMs = 10000;

inline constexpr std::array<std::string_view, 5> kUnheldSchemes = {
    "chrome-extension", "chrome", "chrome-untrusted", "devtools", "about"};

inline bool HoldsScheme(std::string_view scheme) {
  return std::find(kUnheldSchemes.begin(), kUnheldSchemes.end(), scheme) ==
         kUnheldSchemes.end();
}

enum class Ending { kReady, kGaveUp, kTimedOut, kProfileGone };

inline bool ResumesHeld(Ending ending) {
  return ending != Ending::kProfileGone;
}

template <typename Fn>
class ThrottleSources {
 public:
  bool Add(Fn source) {
    if (!source || std::find(sources_.begin(), sources_.end(), source) !=
                       sources_.end()) {
      return false;
    }
    sources_.push_back(source);
    return true;
  }

  template <typename... Args>
  void RunAll(Args&&... args) const {
    for (Fn source : sources_) {
      source(args...);
    }
  }

  size_t size() const { return sources_.size(); }

 private:
  std::vector<Fn> sources_;
};

template <typename Key, typename Waiter, typename Guard>
class Book {
 public:
  struct Ended {
    std::string extension_id;
    std::vector<Waiter> waiters;
    Guard guard;
    Ending ending;
    int64_t held_ms = 0;
    int64_t first_waited_ms = 0;
  };

  bool Holds(const Key& key) const { return holds_.contains(key); }
  bool empty() const { return holds_.empty(); }
  size_t size() const { return holds_.size(); }

  const std::string* ExtensionOf(const Key& key) const {
    auto found = holds_.find(key);
    return found == holds_.end() ? nullptr : &found->second.extension_id;
  }

  bool Begin(const Key& key,
             std::string extension_id,
             int64_t now_ms,
             Guard guard) {
    if (extension_id.empty() || holds_.contains(key)) {
      return false;
    }
    holds_.emplace(key, Entry{std::move(extension_id), now_ms, std::nullopt,
                              {}, std::move(guard)});
    return true;
  }

  bool Defer(const Key& key, Waiter waiter, int64_t now_ms) {
    auto found = holds_.find(key);
    if (found == holds_.end()) {
      return false;
    }
    if (!found->second.first_waited_ms) {
      found->second.first_waited_ms = now_ms;
    }
    found->second.waiters.push_back(std::move(waiter));
    return true;
  }

  std::optional<Ended> End(const Key& key, Ending ending, int64_t now_ms) {
    auto found = holds_.find(key);
    if (found == holds_.end()) {
      return std::nullopt;
    }
    Entry entry = std::move(found->second);
    holds_.erase(found);
    Ended ended{std::move(entry.extension_id), std::move(entry.waiters),
                std::move(entry.guard), ending,
                std::max<int64_t>(0, now_ms - entry.began_ms), 0};
    if (entry.first_waited_ms) {
      ended.first_waited_ms =
          std::max<int64_t>(0, now_ms - *entry.first_waited_ms);
    }
    if (!ResumesHeld(ending)) {
      ended.waiters.clear();
    }
    return ended;
  }

  std::optional<int64_t> RemainingMs(const Key& key, int64_t now_ms) const {
    auto found = holds_.find(key);
    if (found == holds_.end()) {
      return std::nullopt;
    }
    return std::max<int64_t>(0, kDeadlineMs - (now_ms - found->second.began_ms));
  }

  std::vector<Key> Overdue(int64_t now_ms) const {
    std::vector<Key> overdue;
    for (const auto& [key, entry] : holds_) {
      if (now_ms - entry.began_ms >= kDeadlineMs) {
        overdue.push_back(key);
      }
    }
    return overdue;
  }

 private:
  struct Entry {
    std::string extension_id;
    int64_t began_ms = 0;
    std::optional<int64_t> first_waited_ms;
    std::vector<Waiter> waiters;
    Guard guard;
  };

  std::map<Key, Entry> holds_;
};

}

#endif
