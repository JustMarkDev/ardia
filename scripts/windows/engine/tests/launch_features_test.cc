#include "ardia/win/launch_features.h"

#include <cassert>
#include <iostream>
#include <string>

namespace {

using namespace ardia_win::launch_features;

constexpr std::string_view kExpectedV8 =
    "V8ConcurrentSparkplug,V8ConcurrentSparkplugHighPriorityThreads,"
    "V8ConcurrentMaglevHighPriorityThreads,"
    "V8ConcurrentMarkingHighPriorityThreads";

void TestAllFourV8HighPriorityThreadFeaturesAreEnabled() {
  const auto entries = Entries(kV8HighPriorityThreads);
  assert(entries.size() == 4);
  assert(entries[0] == "V8ConcurrentSparkplug");
  assert(entries[1] == "V8ConcurrentSparkplugHighPriorityThreads");
  assert(entries[2] == "V8ConcurrentMaglevHighPriorityThreads");
  assert(entries[3] == "V8ConcurrentMarkingHighPriorityThreads");
  assert(Merged(kEnableFeatures, "", kV8HighPriorityThreads) == kExpectedV8);
}

void TestLaunchSwitchesKeepUserFeaturesFirstAndAddEachOnce() {
  std::string value = Merged(kEnableFeatures, "", "WebContentsDiscard");
  value = Merged(kEnableFeatures, value, kV8HighPriorityThreads);
  assert(value == "WebContentsDiscard," + std::string(kExpectedV8));
  assert(Merged(kEnableFeatures, value, kV8HighPriorityThreads) == value);
  assert(Merged(kEnableFeatures, value, "WebContentsDiscard") == value);
}

void TestUserSuppliedEntriesAreNeitherClobberedNorRepeated() {
  const std::string value = Merged(
      kEnableFeatures, "Example, V8ConcurrentSparkplug<Trial,,V8ConcurrentMarkingHighPriorityThreads:x/1",
      kV8HighPriorityThreads);
  assert(value ==
         "Example,V8ConcurrentSparkplug<Trial,"
         "V8ConcurrentMarkingHighPriorityThreads:x/1,"
         "V8ConcurrentSparkplugHighPriorityThreads,"
         "V8ConcurrentMaglevHighPriorityThreads");
}

void TestDisableFeaturesKeepParametersDistinctAndTrialsAlike() {
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion:x",
                "CalculateNativeWinOcclusion") ==
         "CalculateNativeWinOcclusion:x,CalculateNativeWinOcclusion");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion<Trial",
                "CalculateNativeWinOcclusion,SettingsGlowupJourneys") ==
         "CalculateNativeWinOcclusion<Trial,SettingsGlowupJourneys");
}

void TestOtherListsCompareWholeEntries() {
  assert(Merged("force-fieldtrials", "A<B", "A") == "A<B,A");
}

}

int main() {
  TestAllFourV8HighPriorityThreadFeaturesAreEnabled();
  TestLaunchSwitchesKeepUserFeaturesFirstAndAddEachOnce();
  TestUserSuppliedEntriesAreNeitherClobberedNorRepeated();
  TestDisableFeaturesKeepParametersDistinctAndTrialsAlike();
  TestOtherListsCompareWholeEntries();
  std::cout << "launch_features_test passed\n";
  return 0;
}
