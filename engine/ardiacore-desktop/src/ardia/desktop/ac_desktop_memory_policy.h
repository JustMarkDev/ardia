#ifndef ARDIA_DESKTOP_AC_DESKTOP_MEMORY_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_MEMORY_POLICY_H_

#include <algorithm>
#include <string>
#include <string_view>
#include <vector>

namespace ardia::desktop_memory {

inline constexpr std::string_view kDisabledFeatures =
    "PartitionAllocLargeEmptySlotSpanRing,PartitionAllocLargeThreadCacheSize,"
    "PartitionAllocAdjustSizeWhenInForeground";
inline constexpr std::string_view kReducerFlags =
    "--no-memory-reducer-limit-based --gc-memory-reducer-start-delay-ms=4000 "
    "--memory-reducer-delay-ms=4000";

inline bool SpecifiesProcessReuse(std::string_view features) {
  while (!features.empty()) {
    const size_t comma = features.find(',');
    auto name = features.substr(0, comma);
    const size_t start = name.find_first_not_of("* \t\r\n\v\f");
    if (start != std::string_view::npos) {
      name.remove_prefix(start);
      name = name.substr(0, name.find_first_of(":<. \t\r\n\v\f"));
      if (name == "DisableProcessReuse" ||
          name == "ProcessPerSiteUpToMainFrameThreshold") {
        return true;
      }
    }
    if (comma == std::string_view::npos) break;
    features.remove_prefix(comma + 1);
  }
  return false;
}

inline bool SpecifiesReducer(std::string_view flags) {
  while (!flags.empty()) {
    const size_t end = flags.find_first_of(", \t\r\n\v\f");
    auto flag = flags.substr(0, end);
    while (flag.starts_with('-')) flag.remove_prefix(1);
    std::string name(flag.substr(0, flag.find('=')));
    std::replace(name.begin(), name.end(), '_', '-');
    if (name == "memory-reducer-limit-based" ||
        name == "no-memory-reducer-limit-based" ||
        name == "nomemory-reducer-limit-based" ||
        name == "memory-reducer-delay-ms" ||
        name == "gc-memory-reducer-start-delay-ms" ||
        name == "no-memory-reducer" || name == "nomemory-reducer") {
      return true;
    }
    if (end == std::string_view::npos) break;
    flags.remove_prefix(end + 1);
  }
  return false;
}

template <typename String>
String JsFlags(const std::vector<String>& argv, size_t positional_count) {
  constexpr std::string_view kSwitch = "js-flags=";
  const String key(kSwitch.begin(), kSwitch.end());
  const String stop(2, '-');
  String flags;
  for (size_t i = 1; i + positional_count < argv.size(); ++i) {
    const auto& arg = argv[i];
    if (arg == stop) break;
    if (!arg.starts_with('-') && !arg.starts_with('/')) continue;
    const size_t prefix = arg.starts_with(stop) ? 2 : 1;
    if (arg.compare(prefix, key.size(), key) != 0) continue;
    if (arg.size() == prefix + key.size()) continue;
    if (!flags.empty()) flags.push_back(' ');
    flags.append(arg, prefix + key.size());
  }
  std::string ascii;
  ascii.reserve(flags.size());
  for (auto ch : flags) {
    ascii.push_back(static_cast<unsigned int>(ch) <= 127
                        ? static_cast<char>(ch)
                        : '?');
  }
  if (SpecifiesReducer(ascii)) return flags;
  String defaults(kReducerFlags.begin(), kReducerFlags.end());
  if (!flags.empty()) defaults.append(1, ' ').append(flags);
  return defaults;
}

template <typename CommandLine, typename DisableDefaults>
void Apply(CommandLine* command, DisableDefaults disable_defaults) {
  disable_defaults(command, kDisabledFeatures);
  if (!command->HasSwitch("process-per-site") &&
      !command->HasSwitch("process-per-tab") &&
      !command->HasSwitch("renderer-process-limit") &&
      !command->HasSwitch("single-process") &&
      !SpecifiesProcessReuse(command->GetSwitchValueASCII("enable-features")) &&
      !SpecifiesProcessReuse(command->GetSwitchValueASCII("disable-features"))) {
    command->AppendSwitch("process-per-site");
  }
  if (!command->HasSwitch("js-flags")) {
    command->AppendSwitchASCII("js-flags", std::string(kReducerFlags));
    return;
  }
  const auto flags = JsFlags(command->argv(), command->GetArgs().size());
  command->RemoveSwitch("js-flags");
  command->AppendSwitchNative("js-flags", flags);
}

}

#endif
