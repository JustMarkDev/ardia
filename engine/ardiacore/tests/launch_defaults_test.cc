#include <cassert>
#include <string>
#include <vector>

#include "ardia/core/ac_feature_switches.h"
#include "base/base_switches.h"
#include "base/command_line.h"

namespace {

using Flags = std::vector<std::string>;

Flags ExtensionFlags(Flags flags) {
  ardiacore::SetExtensionMemoryDefaults(flags);
  return flags;
}

std::string Enabled(const std::string& enabled, const std::string& disabled = {}) {
  base::CommandLine line;
  line.AppendSwitchASCII(switches::kEnableFeatures, enabled);
  line.AppendSwitchASCII(switches::kDisableFeatures, disabled);
  ardiacore::ConfigureLazyKeyedServices(&line);
  assert(line.GetSwitchValueASCII(switches::kDisableFeatures) == disabled);
  return line.GetSwitchValueASCII(switches::kEnableFeatures);
}

}

int main() {
  const Flags defaults{"--memory-reducer-gc-count=2",
                       "--no-memory-reducer-for-small-heaps",
                       "--optimize-for-size"};
  assert(ExtensionFlags({}) == defaults);
  assert(ExtensionFlags(defaults) == defaults);
  assert(ExtensionFlags({"--memory-reducer-limit-based",
                         "--memory_reducer_limit_based", "--no-memory-reducer",
                         "--no_memory_reducer", "--nomemory-reducer"}) == defaults);
  const Flags overrides{"--trace-gc", "--no_memory_reducer_limit_based",
                        "--memory_reducer_gc_count=1",
                        "--memory-reducer-for-small-heaps", "--no_optimize_for_size"};
  assert(ExtensionFlags(overrides) == overrides);
  assert(ExtensionFlags({"--memory-reducer-limit-based", "--nooptimize-for-size"}) ==
         Flags({"--nooptimize-for-size", defaults[0], defaults[1]}));

  const std::string feature = "LazyKeyedServiceInstantiation";
  const std::string configured =
      feature + ":LazyKeyedServiceInstantiationExtensions/false/"
                "LazyKeyedServiceInstantiationExtensionsApi/false/"
                "LazyKeyedServiceInstantiationExtensionsSocketsAndUsb/false";
  assert(Enabled("") == configured);
  assert(Enabled("A," + feature + ",B") == "A," + configured + ",B");
  assert(Enabled(configured) == configured);
  assert(Enabled("A", feature) == "A");
  assert(Enabled(feature + "<Study") == feature + "<Study");
  assert(Enabled(feature + ":p/1") == feature + ":p/1");

  const std::string next = ",HoldCompositorForRecentTabs:tabs/2/hold_for/30s";
  for (const auto& explicit_entry : {feature + ":p/1", feature + "<Study.Group"}) {
    const auto bare_first = feature + "," + explicit_entry + next;
    const auto bare_last = explicit_entry + "," + feature + next;
    assert(Enabled(bare_first) == bare_first);
    assert(Enabled(bare_last) == bare_last);
  }
}
