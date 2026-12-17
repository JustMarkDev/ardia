#include "ardia/core/ac_feature_switches.h"

#include <algorithm>
#include <string>
#include <string_view>

#include "base/allocator/partition_alloc_features.h"
#include "base/base_switches.h"
#include "base/command_line.h"
#include "base/feature_list.h"

namespace ardiacore {

void MergeFeatures(base::CommandLine* command_line, const char* list, std::string_view features) {
  const std::string current = command_line->GetSwitchValueASCII(list);
  command_line->RemoveSwitch(list);
  command_line->AppendSwitchASCII(list, current.empty() ? std::string(features)
                                                        : current + "," + std::string(features));
}

namespace {

bool SameFeature(std::string_view named, std::string_view feature) {
  if (named.starts_with('*')) {
    named.remove_prefix(1);
  }
  return named == feature;
}

bool EnableListDecidesFeature(std::string_view value, std::string_view feature,
                              size_t* bare_offset = nullptr) {
  for (std::string_view entry : base::FeatureList::SplitFeatureListString(value)) {
    if (bare_offset && entry == feature) {
      if (*bare_offset == std::string::npos) {
        *bare_offset = entry.data() - value.data();
      }
      continue;
    }
    std::string name;
    std::string study;
    std::string group;
    std::string params;
    if (!base::FeatureList::ParseEnableFeatureString(entry, &name, &study, &group, &params)) {
      return true;
    }
    if (SameFeature(name, feature)) {
      return true;
    }
  }
  return false;
}

bool DisableListNamesFeature(std::string_view value, std::string_view feature) {
  for (std::string_view entry : base::FeatureList::SplitFeatureListString(value)) {
    if (SameFeature(entry.substr(0, entry.find('<')), feature)) {
      return true;
    }
  }
  return false;
}

}

bool CommandLineDecidesFeature(const base::CommandLine& command_line, std::string_view feature) {
  return EnableListDecidesFeature(command_line.GetSwitchValueASCII(switches::kEnableFeatures), feature) ||
         DisableListNamesFeature(command_line.GetSwitchValueASCII(switches::kDisableFeatures), feature);
}

void ConfigureLazyKeyedServices(base::CommandLine* command_line) {
  constexpr std::string_view feature = "LazyKeyedServiceInstantiation";
  constexpr std::string_view defaults =
      "LazyKeyedServiceInstantiation:"
      "LazyKeyedServiceInstantiationExtensions/false/"
      "LazyKeyedServiceInstantiationExtensionsApi/false/"
      "LazyKeyedServiceInstantiationExtensionsSocketsAndUsb/false";
  if (DisableListNamesFeature(
          command_line->GetSwitchValueASCII(switches::kDisableFeatures), feature)) {
    return;
  }
  std::string enabled = command_line->GetSwitchValueASCII(switches::kEnableFeatures);
  size_t bare_offset = std::string::npos;
  if (EnableListDecidesFeature(enabled, feature, &bare_offset)) {
    return;
  }
  if (bare_offset == std::string::npos) {
    MergeFeatures(command_line, switches::kEnableFeatures, defaults);
    return;
  }
  enabled.replace(bare_offset, feature.size(), defaults);
  command_line->RemoveSwitch(switches::kEnableFeatures);
  command_line->AppendSwitchASCII(switches::kEnableFeatures, enabled);
}

void SetExtensionMemoryDefaults(std::vector<std::string>& flags) {
  bool names_gc_count = false;
  bool names_small_heaps = false;
  bool names_size = false;
  std::erase_if(flags, [&](std::string_view flag) {
    if (!flag.starts_with('-')) {
      return false;
    }
    flag.remove_prefix(flag.starts_with("--") ? 2 : 1);
    std::string name(flag.substr(0, flag.find('=')));
    std::ranges::replace(name, '_', '-');
    if (name == "no-memory-reducer" || name == "nomemory-reducer" ||
        name == "memory-reducer-limit-based") {
      return true;
    }
    names_gc_count |= name == "memory-reducer-gc-count";
    names_small_heaps |= name == "memory-reducer-for-small-heaps" ||
                         name == "no-memory-reducer-for-small-heaps" ||
                         name == "nomemory-reducer-for-small-heaps";
    names_size |= name == "optimize-for-size" || name == "no-optimize-for-size" ||
                  name == "nooptimize-for-size";
    return false;
  });
  if (!names_gc_count) {
    flags.emplace_back("--memory-reducer-gc-count=2");
  }
  if (!names_small_heaps) {
    flags.emplace_back("--no-memory-reducer-for-small-heaps");
  }
  if (!names_size) {
    flags.emplace_back("--optimize-for-size");
  }
}

void ReportDanglingUnretainedWithoutCrashing(base::CommandLine* command_line) {
  const std::string_view feature = base::features::kPartitionAllocUnretainedDanglingPtr.name;
  if (CommandLineDecidesFeature(*command_line, feature)) {
    return;
  }
  MergeFeatures(command_line, switches::kEnableFeatures,
                std::string(feature) + ":" + base::features::kUnretainedDanglingPtrModeParam.name +
                    "/dump_without_crashing");
}

}
