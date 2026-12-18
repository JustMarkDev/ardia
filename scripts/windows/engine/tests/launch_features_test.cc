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

void TestFrozenTabMemoryPollRespectsExplicitEnableOverrides() {
  assert(kFrozenTabMemoryPoll == "MemoryMeasurementInFreezingPolicy");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures, "") ==
         "CalculateNativeWinOcclusion,MemoryMeasurementInFreezingPolicy");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "MemoryMeasurementInFreezingPolicy") ==
         "CalculateNativeWinOcclusion");
  assert(Merged(kDisableFeatures, "", kFrozenTabMemoryPoll, kEnableFeatures,
                "Example, MemoryMeasurementInFreezingPolicy:p/1")
             .empty());
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "MemoryMeasurementInFreezingPolicy<Trial") ==
         "CalculateNativeWinOcclusion");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "MemoryMeasurementInFreezingPolicy <Trial") ==
         "CalculateNativeWinOcclusion");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "MemoryMeasurementInFreezingPolicy.Group:p/1") ==
         "CalculateNativeWinOcclusion");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "*MemoryMeasurementInFreezingPolicy") ==
         "CalculateNativeWinOcclusion");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "* MemoryMeasurementInFreezingPolicy") ==
         "CalculateNativeWinOcclusion,MemoryMeasurementInFreezingPolicy");
  assert(Merged(kDisableFeatures, "* DevToolsAcceptDebuggingConnections",
                "DevToolsAcceptDebuggingConnections") ==
         "* DevToolsAcceptDebuggingConnections,"
         "DevToolsAcceptDebuggingConnections");
  assert(Merged(kDisableFeatures, "MemoryMeasurementInFreezingPolicy <Trial",
                kFrozenTabMemoryPoll, kEnableFeatures, "") ==
         "MemoryMeasurementInFreezingPolicy <Trial,"
         "MemoryMeasurementInFreezingPolicy");
  assert(Merged(kDisableFeatures, "CalculateNativeWinOcclusion",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "MemoryMeasurementInFreezingPolicyExtra") ==
         "CalculateNativeWinOcclusion,MemoryMeasurementInFreezingPolicy");
  const std::vector<std::wstring> wide_argv = {
      L"ardia.exe",
      L"--enable-features=MemoryMeasurementInFreezingPolicy",
      L"/ENABLE-FEATURES=Example",
      L"--",
      L"--enable-features=Ignored",
  };
  size_t count = 0;
  assert(AllSwitchValues(wide_argv, kEnableFeatures, "", &count) ==
         "MemoryMeasurementInFreezingPolicy,Example");
  assert(count == 2);
  const std::vector<std::wstring> non_ascii_argv = {
      L"ardia.exe",
      L"--disable-features=\u00C9xample",
  };
  assert(AllSwitchValues(non_ascii_argv, kDisableFeatures, "Fallback", &count)
             .empty());
  assert(count == 1);
  assert(Merged(kDisableFeatures, "MemoryMeasurementInFreezingPolicy<Trial",
                kFrozenTabMemoryPoll, kEnableFeatures, "") ==
         "MemoryMeasurementInFreezingPolicy<Trial");
  assert(Merged(kDisableFeatures, "MemoryMeasurementInFreezingPolicy:x",
                kFrozenTabMemoryPoll, kEnableFeatures, "") ==
         "MemoryMeasurementInFreezingPolicy:x,MemoryMeasurementInFreezingPolicy");
  assert(Merged(kDisableFeatures, "MemoryMeasurementInFreezingPolicy",
                kFrozenTabMemoryPoll, kEnableFeatures,
                "MemoryMeasurementInFreezingPolicy") ==
         "MemoryMeasurementInFreezingPolicy");
}

void TestCanvas2dDeferredFlushRespectsExplicitDisableOverrides() {
  assert(kCanvas2dDeferredFlush == "Canvas2dDeferredFlush");
  assert(Merged(kEnableFeatures, "WebContentsDiscard", kCanvas2dDeferredFlush,
                kDisableFeatures, "") ==
         "WebContentsDiscard,Canvas2dDeferredFlush");
  assert(Merged(kEnableFeatures, "WebContentsDiscard", kCanvas2dDeferredFlush,
                kDisableFeatures, "Canvas2dDeferredFlush") ==
         "WebContentsDiscard");
  assert(Merged(kEnableFeatures, "", kCanvas2dDeferredFlush, kDisableFeatures,
                "Example,Canvas2dDeferredFlush<Trial")
             .empty());
  assert(Merged(kEnableFeatures, "WebContentsDiscard", kCanvas2dDeferredFlush,
                kDisableFeatures, "Canvas2dDeferredFlushExtra") ==
         "WebContentsDiscard,Canvas2dDeferredFlush");
}

}

int main() {
  TestAllFourV8HighPriorityThreadFeaturesAreEnabled();
  TestLaunchSwitchesKeepUserFeaturesFirstAndAddEachOnce();
  TestUserSuppliedEntriesAreNeitherClobberedNorRepeated();
  TestDisableFeaturesKeepParametersDistinctAndTrialsAlike();
  TestOtherListsCompareWholeEntries();
  TestFrozenTabMemoryPollRespectsExplicitEnableOverrides();
  TestCanvas2dDeferredFlushRespectsExplicitDisableOverrides();
  std::cout << "launch_features_test passed\n";
  return 0;
}
