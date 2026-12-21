#ifndef ARDIA_DESKTOP_AC_DESKTOP_EXTENSION_WINDOWS_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_EXTENSION_WINDOWS_POLICY_H_

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <map>
#include <optional>
#include <set>
#include <utility>
#include <vector>

namespace ardia::desktop_extension_windows {

inline constexpr int kNoTab = -1;
inline constexpr int kNoWindow = -1;
inline constexpr int kCurrentWindow = -2;
inline constexpr int kFocusElsewhere = -3;

struct WindowKey {
  uint64_t app_window = 0;
  uint64_t profile = 0;

  friend bool operator==(const WindowKey&, const WindowKey&) = default;
  friend auto operator<=>(const WindowKey&, const WindowKey&) = default;
};

struct HostedTab {
  int tab = kNoTab;
  uint64_t parent = 0;
  uint64_t profile = 0;
  int before = kNoTab;
};

class Membership {
 public:
  void SetList(uint64_t app_window, const std::vector<int>& tabs) {
    if (auto old = lists_.find(app_window); old != lists_.end()) {
      for (int tab : old->second) {
        auto named = listed_in_.find(tab);
        if (named != listed_in_.end() && named->second == app_window) {
          listed_in_.erase(named);
        }
      }
    }
    std::vector<int> unique;
    std::set<int> seen;
    for (int tab : tabs) {
      if (tab != kNoTab && seen.insert(tab).second) {
        unique.push_back(tab);
        listed_in_[tab] = app_window;
      }
    }
    lists_[app_window] = std::move(unique);
  }

  void Forget(uint64_t app_window) {
    SetList(app_window, {});
    lists_.erase(app_window);
    std::erase_if(reserved_, [app_window](const WindowKey& key) {
      return key.app_window == app_window;
    });
  }

  void Reserve(uint64_t app_window, uint64_t profile) {
    if (lists_.contains(app_window)) {
      reserved_.insert({app_window, profile});
    }
  }

  void ForgetTab(int tab) { listed_in_.erase(tab); }

  bool Listed(uint64_t app_window) const { return lists_.contains(app_window); }

  std::map<WindowKey, std::vector<int>> Place(std::vector<HostedTab> tabs) {
    std::sort(tabs.begin(), tabs.end(),
              [](const HostedTab& a, const HostedTab& b) { return a.tab < b.tab; });
    std::map<int, const HostedTab*> by_id;
    for (const HostedTab& tab : tabs) {
      by_id[tab.tab] = &tab;
    }
    std::map<WindowKey, std::vector<int>> placed;
    std::set<int> done;
    for (const auto& [app_window, list] : lists_) {
      for (int tab : list) {
        auto hosted = by_id.find(tab);
        auto named = listed_in_.find(tab);
        if (hosted == by_id.end() || named == listed_in_.end() ||
            named->second != app_window) {
          continue;
        }
        placed[{app_window, hosted->second->profile}].push_back(tab);
        done.insert(tab);
      }
    }
    for (const HostedTab& tab : tabs) {
      if (tab.parent == 0 || done.contains(tab.tab)) {
        continue;
      }
      std::vector<int>& window = placed[{tab.parent, tab.profile}];
      window.insert(std::find(window.begin(), window.end(), tab.before),
                    tab.tab);
    }
    for (const WindowKey& key : reserved_) {
      placed[key];
    }
    return placed;
  }

 private:
  std::map<uint64_t, std::vector<int>> lists_;
  std::map<int, uint64_t> listed_in_;
  std::set<WindowKey> reserved_;
};

inline bool OpenerHostsTheNewTab(int opener_window, int wanted_window) {
  return opener_window != kNoWindow && opener_window == wanted_window;
}

inline int BeforeTab(const std::vector<int>& window_tabs,
                     const std::vector<int>& moving,
                     int index) {
  std::vector<int> remaining;
  for (int tab : window_tabs) {
    if (std::find(moving.begin(), moving.end(), tab) == moving.end()) {
      remaining.push_back(tab);
    }
  }
  return index >= 0 && index < static_cast<int>(remaining.size())
             ? remaining[index]
             : kNoTab;
}

inline int UnpinnedBefore(const std::vector<int>& window_tabs,
                          size_t pinned,
                          int index) {
  if (index < 0) {
    return kNoTab;
  }
  const size_t at = std::max(static_cast<size_t>(index),
                             std::min(pinned, window_tabs.size()));
  return at < window_tabs.size() ? window_tabs[at] : kNoTab;
}

struct TabIn {
  int tab = kNoTab;
  int window = kNoWindow;
};

struct MovePlan {
  bool ours = false;
  bool refused = false;
  std::vector<std::pair<int, std::vector<int>>> groups;
};

template <typename IsAppWindow>
MovePlan PlanMoves(const std::vector<TabIn>& tabs,
                   std::optional<int> requested,
                   int current,
                   IsAppWindow is_app_window) {
  if (requested == kCurrentWindow && current != kNoWindow) {
    requested = current;
  }
  const bool to_app_window = requested && is_app_window(*requested);
  MovePlan plan;
  bool any_app_tab = false;
  bool all_app_tabs = true;
  for (const TabIn& tab : tabs) {
    if (tab.window == kNoWindow) {
      all_app_tabs = false;
      continue;
    }
    any_app_tab = true;
    const int target = requested ? *requested : tab.window;
    auto group = std::find_if(plan.groups.begin(), plan.groups.end(),
                              [target](const auto& entry) {
                                return entry.first == target;
                              });
    if (group == plan.groups.end()) {
      plan.groups.emplace_back(target, std::vector<int>(1, tab.tab));
    } else {
      group->second.push_back(tab.tab);
    }
  }
  plan.ours = to_app_window || any_app_tab;
  plan.refused = plan.ours && (!all_app_tabs || (requested && !to_app_window));
  if (!plan.ours || plan.refused) {
    plan.groups.clear();
  }
  return plan;
}

inline std::vector<int> PreferredTabs(const std::vector<int>& shown_oldest_first,
                                      int selected = kNoTab) {
  std::vector<int> preferred;
  if (selected != kNoTab) {
    preferred.push_back(selected);
  }
  preferred.insert(preferred.end(), shown_oldest_first.rbegin(),
                   shown_oldest_first.rend());
  return preferred;
}

inline int ChooseActive(const std::vector<int>& ordered,
                        const std::vector<int>& shown_oldest_first,
                        int selected = kNoTab) {
  for (int tab : PreferredTabs(shown_oldest_first, selected)) {
    if (std::find(ordered.begin(), ordered.end(), tab) != ordered.end()) {
      return tab;
    }
  }
  return ordered.empty() ? kNoTab : ordered.front();
}

struct WindowState {
  int id = kNoWindow;
  std::vector<int> tabs;
  int active = kNoTab;
};

struct Snapshot {
  std::vector<WindowState> windows;
  int focused = kNoWindow;

  const WindowState* Find(int id) const {
    for (const WindowState& window : windows) {
      if (window.id == id) {
        return &window;
      }
    }
    return nullptr;
  }

  std::pair<int, int> Locate(int tab) const {
    for (const WindowState& window : windows) {
      for (size_t index = 0; index < window.tabs.size(); ++index) {
        if (window.tabs[index] == tab) {
          return {window.id, static_cast<int>(index)};
        }
      }
    }
    return {kNoWindow, -1};
  }
};

enum class Change {
  kWindowCreated,
  kDetached,
  kAttached,
  kMoved,
  kActivated,
  kHighlighted,
  kWindowRemoved,
  kFocusChanged,
};

struct Event {
  Change change = Change::kFocusChanged;
  int window = kNoWindow;
  int tab = kNoTab;
  int index = -1;
  int to_index = -1;
  int previous_tab = kNoTab;

  friend bool operator==(const Event&, const Event&) = default;
};

inline std::vector<size_t> LongestIncreasingRun(const std::vector<int>& values) {
  std::vector<size_t> tails;
  std::vector<size_t> previous(values.size(), values.size());
  for (size_t i = 0; i < values.size(); ++i) {
    auto slot = std::lower_bound(
        tails.begin(), tails.end(), values[i],
        [&values](size_t tail, int value) { return values[tail] < value; });
    if (slot != tails.begin()) {
      previous[i] = *(slot - 1);
    }
    if (slot == tails.end()) {
      tails.push_back(i);
    } else {
      *slot = i;
    }
  }
  std::vector<size_t> run;
  for (size_t at = tails.empty() ? values.size() : tails.back(); at < values.size();
       at = previous[at]) {
    run.push_back(at);
  }
  std::reverse(run.begin(), run.end());
  return run;
}

inline std::vector<Event> Diff(const Snapshot& before,
                               const Snapshot& after,
                               const std::set<int>& arrived = {}) {
  std::vector<Event> events;
  for (const WindowState& window : after.windows) {
    if (!before.Find(window.id)) {
      events.push_back({.change = Change::kWindowCreated, .window = window.id});
    }
  }
  std::map<int, std::vector<int>> working;
  for (const WindowState& window : before.windows) {
    std::vector<int>& tabs = working[window.id];
    for (int tab : window.tabs) {
      if (after.Locate(tab).first != kNoWindow) {
        tabs.push_back(tab);
      }
    }
  }
  for (const WindowState& window : after.windows) {
    std::vector<int>& tabs = working[window.id];
    for (size_t index = 0; index < window.tabs.size(); ++index) {
      const int tab = window.tabs[index];
      if (before.Locate(tab).first == kNoWindow && !arrived.contains(tab)) {
        tabs.insert(tabs.begin() + static_cast<std::ptrdiff_t>(
                                       std::min(index, tabs.size())),
                    tab);
      }
    }
  }
  for (const WindowState& window : after.windows) {
    for (size_t index = 0; index < window.tabs.size(); ++index) {
      const int tab = window.tabs[index];
      const int old_window = before.Locate(tab).first;
      const bool crossed = old_window != kNoWindow && old_window != window.id;
      if (crossed) {
        std::vector<int>& source = working[old_window];
        const auto left = std::find(source.begin(), source.end(), tab);
        events.push_back({.change = Change::kDetached,
                          .window = old_window,
                          .tab = tab,
                          .index = static_cast<int>(left - source.begin())});
        if (left != source.end()) {
          source.erase(left);
        }
      }
      if (crossed || (old_window == kNoWindow && arrived.contains(tab))) {
        std::vector<int>& target = working[window.id];
        const size_t at = std::min(index, target.size());
        target.insert(target.begin() + static_cast<std::ptrdiff_t>(at), tab);
        events.push_back({.change = Change::kAttached,
                          .window = window.id,
                          .tab = tab,
                          .index = static_cast<int>(at)});
      }
    }
  }
  for (const WindowState& window : after.windows) {
    std::vector<int>& order = working[window.id];
    std::map<int, int> final_index;
    for (size_t index = 0; index < window.tabs.size(); ++index) {
      final_index[window.tabs[index]] = static_cast<int>(index);
    }
    std::vector<int> positions;
    for (int tab : order) {
      positions.push_back(final_index[tab]);
    }
    std::set<int> in_place;
    for (size_t kept : LongestIncreasingRun(positions)) {
      in_place.insert(order[kept]);
    }
    for (size_t index = 0; index < window.tabs.size(); ++index) {
      const int tab = window.tabs[index];
      if (in_place.contains(tab)) {
        continue;
      }
      const auto from = std::find(order.begin(), order.end(), tab);
      if (from == order.end()) {
        continue;
      }
      const int from_index = static_cast<int>(from - order.begin());
      order.erase(from);
      int to_index = 0;
      if (index > 0) {
        const auto after_tab = std::find(order.begin(), order.end(),
                                         window.tabs[index - 1]);
        to_index = static_cast<int>(after_tab - order.begin()) + 1;
      }
      order.insert(order.begin() + to_index, tab);
      if (before.Find(window.id)) {
        events.push_back({.change = Change::kMoved,
                          .window = window.id,
                          .tab = tab,
                          .index = from_index,
                          .to_index = to_index});
      }
    }
  }
  for (const WindowState& window : after.windows) {
    const WindowState* old = before.Find(window.id);
    const int was_active = old ? old->active : kNoTab;
    if (window.active == kNoTab || window.active == was_active) {
      continue;
    }
    const bool previous_open =
        was_active != kNoTab && after.Locate(was_active).first != kNoWindow;
    events.push_back({.change = Change::kActivated,
                      .window = window.id,
                      .tab = window.active,
                      .previous_tab = previous_open ? was_active : kNoTab});
    events.push_back({.change = Change::kHighlighted,
                      .window = window.id,
                      .tab = window.active});
  }
  for (const WindowState& window : before.windows) {
    if (!after.Find(window.id)) {
      events.push_back({.change = Change::kWindowRemoved, .window = window.id});
    }
  }
  const bool focus_left_a_native_window =
      before.focused == kFocusElsewhere && after.focused == kNoWindow;
  if (before.focused != after.focused && after.focused != kFocusElsewhere &&
      !focus_left_a_native_window) {
    events.push_back({.change = Change::kFocusChanged, .window = after.focused});
  }
  return events;
}

}

#endif
