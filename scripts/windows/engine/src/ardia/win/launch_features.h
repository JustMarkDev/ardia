#ifndef ARDIA_WIN_LAUNCH_FEATURES_H_
#define ARDIA_WIN_LAUNCH_FEATURES_H_

#include <algorithm>
#include <cstdint>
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
inline constexpr std::string_view kFrozenTabMemoryPoll =
    "MemoryMeasurementInFreezingPolicy";
inline constexpr std::string_view kCanvas2dDeferredFlush =
    "Canvas2dDeferredFlush";

inline std::string_view Trimmed(std::string_view entry) {
  constexpr std::string_view kSpace = " \t\r\n\v\f";
  const size_t first = entry.find_first_not_of(kSpace);
  if (first == std::string_view::npos) {
    return std::string_view();
  }
  const size_t last = entry.find_last_not_of(kSpace);
  return entry.substr(first, last - first + 1);
}

inline bool IsAscii(std::string_view text) {
  for (unsigned char ch : text) {
    if (ch > 0x7F) {
      return false;
    }
  }
  return true;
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

inline std::string_view TrimmedEnd(std::string_view entry) {
  constexpr std::string_view kSpace = " \t\r\n\v\f";
  const size_t last = entry.find_last_not_of(kSpace);
  return last == std::string_view::npos ? std::string_view()
                                        : entry.substr(0, last + 1);
}

inline std::string_view FeatureName(std::string_view switch_name,
                                    std::string_view entry) {
  const std::string_view delimiters =
      switch_name == kEnableFeatures
          ? std::string_view(":<.")
          : (switch_name == kDisableFeatures ? std::string_view("<")
                                             : std::string_view());
  if (delimiters.empty()) {
    return entry;
  }
  entry = Trimmed(entry);
  if (!entry.empty() && entry.front() == '*') {
    entry.remove_prefix(1);
  }
  const size_t cut = entry.find_first_of(delimiters);
  const std::string_view name =
      cut == std::string_view::npos ? entry : entry.substr(0, cut);
  return switch_name == kEnableFeatures ? TrimmedEnd(name) : name;
}

inline std::string ToUtf8(std::string_view value) {
  return std::string(value);
}

inline std::string ToUtf8(std::wstring_view value) {
  std::string out;
  out.reserve(value.size());
  for (size_t i = 0; i < value.size(); ++i) {
    uint32_t cp = static_cast<uint32_t>(value[i]);
    if (cp >= 0xD800 && cp <= 0xDBFF && i + 1 < value.size()) {
      const uint32_t low = static_cast<uint32_t>(value[i + 1]);
      if (low >= 0xDC00 && low <= 0xDFFF) {
        cp = 0x10000 + (((cp - 0xD800) << 10) | (low - 0xDC00));
        ++i;
      } else {
        cp = 0xFFFD;
      }
    } else if (cp >= 0xD800 && cp <= 0xDFFF) {
      cp = 0xFFFD;
    }
    if (cp <= 0x7F) {
      out.push_back(static_cast<char>(cp));
    } else if (cp <= 0x7FF) {
      out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else if (cp <= 0xFFFF) {
      out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else {
      out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    }
  }
  return out;
}

template <typename StringType>
inline std::string AllSwitchValues(const std::vector<StringType>& argv,
                                   std::string_view switch_name,
                                   std::string_view fallback,
                                   size_t* occurrences = nullptr) {
  std::vector<std::string> entries;
  size_t count = 0;
  for (size_t i = 1; i < argv.size(); ++i) {
    const std::string utf8 = ToUtf8(argv[i]);
    std::string_view arg(utf8);
    if (arg == "--") {
      break;
    }
    if (arg.starts_with("--")) {
      arg.remove_prefix(2);
    } else if (arg.starts_with("-") || arg.starts_with("/")) {
      arg.remove_prefix(1);
    } else {
      continue;
    }
    const size_t eq = arg.find('=');
    const std::string_view name =
        eq == std::string_view::npos ? arg : arg.substr(0, eq);
    if (name.size() != switch_name.size()) {
      continue;
    }
    bool match = true;
    for (size_t j = 0; j < name.size(); ++j) {
      unsigned char a = static_cast<unsigned char>(name[j]);
      unsigned char b = static_cast<unsigned char>(switch_name[j]);
      if (a >= 'A' && a <= 'Z') {
        a += 'a' - 'A';
      }
      if (b >= 'A' && b <= 'Z') {
        b += 'a' - 'A';
      }
      if (a != b) {
        match = false;
        break;
      }
    }
    if (!match) {
      continue;
    }
    ++count;
    if (eq == std::string_view::npos) {
      continue;
    }
    const std::string_view raw_value = arg.substr(eq + 1);
    if (!IsAscii(raw_value)) {
      continue;
    }
    for (const std::string_view entry : Entries(raw_value)) {
      entries.emplace_back(entry);
    }
  }
  if (occurrences) {
    *occurrences = count;
  }
  if (count == 0) {
    return std::string(fallback);
  }
  if (count > 1) {
    std::vector<std::string> deduped;
    deduped.reserve(entries.size());
    for (auto it = entries.rbegin(); it != entries.rend(); ++it) {
      const std::string_view name = FeatureName(switch_name, *it);
      const bool seen = std::any_of(
          deduped.begin(), deduped.end(),
          [switch_name, name](const std::string& kept) {
            return FeatureName(switch_name, kept) == name;
          });
      if (!seen) {
        deduped.push_back(std::move(*it));
      }
    }
    std::reverse(deduped.begin(), deduped.end());
    entries = std::move(deduped);
  }
  std::string combined;
  for (const std::string& entry : entries) {
    if (!combined.empty()) {
      combined.push_back(',');
    }
    combined.append(entry);
  }
  return combined;
}

inline std::string Merged(std::string_view switch_name,
                          std::string_view existing,
                          std::string_view features,
                          std::string_view opposite_switch,
                          std::string_view opposite_existing) {
  std::vector<std::string_view> merged = Entries(existing);
  const std::vector<std::string_view> opposite =
      opposite_switch.empty() ? std::vector<std::string_view>()
                              : Entries(opposite_existing);
  for (const std::string_view feature : Entries(features)) {
    const std::string_view name = FeatureName(switch_name, feature);
    const bool present = std::any_of(
        merged.begin(), merged.end(), [switch_name, name](std::string_view kept) {
          return FeatureName(switch_name, kept) == name;
        });
    const bool overridden = std::any_of(
        opposite.begin(), opposite.end(),
        [opposite_switch, name](std::string_view other) {
          return FeatureName(opposite_switch, other) == name;
        });
    if (!present && !overridden) {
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

inline std::string Merged(std::string_view switch_name,
                          std::string_view existing,
                          std::string_view features) {
  return Merged(switch_name, existing, features, std::string_view(),
                std::string_view());
}

}

#endif
