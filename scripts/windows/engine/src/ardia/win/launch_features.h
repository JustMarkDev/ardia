#ifndef ARDIA_WIN_LAUNCH_FEATURES_H_
#define ARDIA_WIN_LAUNCH_FEATURES_H_

#include <algorithm>
#include <string>
#include <string_view>
#include <vector>

namespace ardia_win::launch_features {

inline constexpr std::string_view kEnableFeatures = "enable-features";
inline constexpr std::string_view kDisableFeatures = "disable-features";
inline constexpr std::string_view kV8HighPriorityThreads =
    "V8ConcurrentSparkplug,V8ConcurrentSparkplugHighPriorityThreads,"
    "V8ConcurrentMaglevHighPriorityThreads,"
    "V8ConcurrentMarkingHighPriorityThreads";

inline std::string_view Trimmed(std::string_view entry) {
  constexpr std::string_view kSpace = " \t\r\n";
  const size_t first = entry.find_first_not_of(kSpace);
  if (first == std::string_view::npos) {
    return std::string_view();
  }
  const size_t last = entry.find_last_not_of(kSpace);
  return entry.substr(first, last - first + 1);
}

inline std::vector<std::string_view> Entries(std::string_view list) {
  std::vector<std::string_view> entries;
  while (!list.empty()) {
    const size_t comma = list.find(',');
    const std::string_view entry = Trimmed(list.substr(0, comma));
    if (!entry.empty()) {
      entries.push_back(entry);
    }
    if (comma == std::string_view::npos) {
      break;
    }
    list.remove_prefix(comma + 1);
  }
  return entries;
}

inline std::string_view FeatureName(std::string_view switch_name,
                                    std::string_view entry) {
  const std::string_view delimiters =
      switch_name == kEnableFeatures
          ? std::string_view(":<")
          : (switch_name == kDisableFeatures ? std::string_view("<")
                                             : std::string_view());
  if (delimiters.empty()) {
    return entry;
  }
  return entry.substr(0, entry.find_first_of(delimiters));
}

inline std::string Merged(std::string_view switch_name,
                          std::string_view existing,
                          std::string_view features) {
  std::vector<std::string_view> merged = Entries(existing);
  for (const std::string_view feature : Entries(features)) {
    const std::string_view name = FeatureName(switch_name, feature);
    const bool present = std::any_of(
        merged.begin(), merged.end(), [switch_name, name](std::string_view kept) {
          return FeatureName(switch_name, kept) == name;
        });
    if (!present) {
      merged.push_back(feature);
    }
  }
  std::string joined;
  for (const std::string_view entry : merged) {
    if (!joined.empty()) {
      joined.push_back(',');
    }
    joined.append(entry);
  }
  return joined;
}

}

#endif
