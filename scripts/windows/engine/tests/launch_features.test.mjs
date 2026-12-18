import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const V8_HIGH_PRIORITY_THREADS = [
  "V8ConcurrentSparkplug",
  "V8ConcurrentSparkplugHighPriorityThreads",
  "V8ConcurrentMaglevHighPriorityThreads",
  "V8ConcurrentMarkingHighPriorityThreads",
];
const OPTIMIZED_PAGE_SCRIPTS = ["crates/ardia-engine/src/page_script.js", "packages/ardiacore/ios/page_script.js"];

function cppString(source, name) {
  const start = source.indexOf(name);
  assert.ok(start >= 0, `${name} is declared`);
  const end = source.indexOf(";", start);
  return [...source.slice(start, end).matchAll(/"([^"]*)"/g)].map((match) => match[1]).join("");
}

function body(source, signature) {
  const start = source.indexOf(signature);
  assert.ok(start >= 0, `${signature} exists`);
  return source.slice(start, source.indexOf("\n}\n", start));
}

function features(list) {
  return list.split(",").map((entry) => entry.trim()).filter(Boolean);
}

test("macOS, Linux and Windows each enable all four V8 high-priority concurrent thread features", () => {
  const mac = read("../../../../crates/ardia-engine/src/launch.rs");
  const macList = mac.match(/const ENABLED_FEATURES: &str = "([^"]*)"/s)[1].replace(/\\\n/g, "");
  const linux = read("../../../../engine/ardiacore-linux/src/ardia/core/ac_launch_switches_linux.cc");
  const windows = read("../src/ardia/win/launch_features.h");
  const lists = {
    macOS: features(macList),
    Linux: features(cppString(linux, "kV8HighPriorityFeatures[]")),
    Windows: features(cppString(windows, "kV8HighPriorityThreads")),
  };
  for (const [platform, list] of Object.entries(lists)) {
    for (const feature of V8_HIGH_PRIORITY_THREADS) {
      assert.ok(list.includes(feature), `${platform} enables ${feature}`);
    }
  }
  assert.match(linux, /MergeLinuxFeatures\(command, kEnableFeaturesSwitch, kV8HighPriorityFeatures\)/);
});

test("every Windows browser launch path merges the V8 high-priority thread features into --enable-features", () => {
  const main = read("../src/ardia/win/main.cc");
  const merge = /AddFeatures\(command_line, switches::kEnableFeatures,\s*ardia_win::launch_features::kV8HighPriorityThreads\)/;
  assert.match(body(main, "void AddLaunchSwitches("), merge, "the GPUI host launch enables them");
  assert.match(body(main, "void BeforeWebUIChromeMain("), merge, "the WebUI shell launch enables them");
  assert.match(body(main, "void AddFeatures("), /launch_features::Merged\(/, "feature switches merge instead of appending repeats");
});

test("macOS, Linux and Windows each disable MemoryMeasurementInFreezingPolicy by default while honoring explicit enables", () => {
  const feature = "MemoryMeasurementInFreezingPolicy";
  const mac = read("../../../../crates/ardia-engine/src/launch.rs");
  const macList = mac.match(/const DISABLED_FEATURES: &str = "([^"]*)"/s)[1].replace(/\\\n/g, "");
  const linux = read("../../../../engine/ardiacore-linux/src/ardia/core/ac_launch_switches_linux.cc");
  const windows = read("../src/ardia/win/launch_features.h");
  const main = read("../src/ardia/win/main.cc");
  assert.ok(features(macList).includes(feature), `macOS disables ${feature}`);
  assert.equal(cppString(linux, "kFrozenTabMemoryPollFeature[]"), feature, `Linux declares ${feature}`);
  assert.match(
    linux,
    /MergeLinuxFeaturesUnlessListed\(command, kDisableFeaturesSwitch,\s*kFrozenTabMemoryPollFeature,\s*kEnableFeaturesSwitch\)/,
    "Linux skips disabling it when explicitly enabled",
  );
  assert.equal(cppString(windows, "kFrozenTabMemoryPoll"), feature, `Windows declares ${feature}`);
  const disable = /AddDefaultDisabledFeatures\(command_line,\s*ardia_win::launch_features::kFrozenTabMemoryPoll\)/;
  assert.match(body(main, "void AddLaunchSwitches("), disable, "the GPUI host launch disables it");
  assert.match(body(main, "void BeforeWebUIChromeMain("), disable, "the WebUI shell launch disables it");
  assert.match(
    body(main, "void AddDefaultDisabledFeatures("),
    /launch_features::Merged\([^;]*switches::kEnableFeatures/s,
    "Windows skips disabling it when explicitly enabled",
  );
});

test("a page script Windows compiles is one of the optimized shared copies, never a stale fork", () => {
  const root = new URL("../src/ardia/win/", import.meta.url);
  const files = readdirSync(root, { recursive: true }).filter((name) => name.endsWith("BUILD.gn"));
  const named = files.flatMap((name) => [...read(`../src/ardia/win/${name}`).matchAll(/"([^"]*page_script\.js)"/g)].map((match) => match[1]));
  for (const script of named) {
    assert.ok(OPTIMIZED_PAGE_SCRIPTS.some((path) => script.endsWith(path)), `${script} is a shared optimized page script`);
  }
  const copies = read("../../../../engine/ardiacore-linux/copies.tsv");
  assert.match(copies, /^packages\/ardiacore\/ios\/page_script\.js\tardia\/core\/page_script\.js$/m);
});

test("Linux and Windows isolated page worlds skip untrusted UI events in Blink while preserving input", () => {
  const series = read("../../../../engine/patches/series");
  assert.match(series, /^chromium chromium-isolated-world-trusted-events\.patch linux,win$/m);
  const patch = read("../../../../engine/patches/chromium-isolated-world-trusted-events.patch");
  const linksWorld = cppString(read("../src/ardia/win/page_links_internal.h"), "kWorld[]");
  assert.match(patch, /\+  bool ignore_untrusted_ui_events = false;/);
  assert.ok(patch.includes(`+    if (name == "${linksWorld}")`), `Blink patch matches kWorld (${linksWorld})`);
  assert.match(patch, /\+  if \(world\.IgnoresUntrustedUIEvents\(\)\) \{/);
  assert.match(patch, /\+            event->currentTarget\(\)->ToLocalDOMWindow\(\)\)/);
  assert.match(patch, /\+          world\.SetPendingMouseClickTarget\(target_key\);/);
  assert.match(patch, /\+          world\.ClearPendingMouseClickTarget\(\);/);
  assert.match(patch, /\+          allow_site_cancel = world\.AllowUntrustedClick\(target_key, event\);/);
  assert.match(patch, /\+    DOMWrapperWorld::ClearAllowedUntrustedClick\(event_\);/);
  assert.match(patch, /\+    DOMWrapperWorld::ClearAllowedUntrustedClick\(&event\);/);
  const agent = read("../../../../engine/ardiacore-linux/src/ardia/linux/renderer/ac_linux_page_agent.cc");
  assert.match(agent, /info\.ignore_untrusted_ui_events = true;/);
  assert.match(agent, /const blink::WebString& PageScriptSource\(\)/);
  const winAgent = read("../src/ardia/win/renderer/win_page_agent.cc");
  assert.match(winAgent, /info\.ignore_untrusted_ui_events = true;/);
});

test("Linux and Windows defer subframe page-script worlds until trusted input", () => {
  const series = read("../../../../engine/patches/series");
  assert.match(series, /^chromium chromium-lazy-subframe-input-hook\.patch linux,win$/m);
  const accepted = read("../accepted-patches.txt");
  assert.match(accepted, /^chromium-lazy-subframe-input-hook\.patch$/m);
  const patch = read("../../../../engine/patches/chromium-lazy-subframe-input-hook.patch");
  assert.match(patch, /\+BLINK_EXPORT void SetArdiaSubframeInputHook\(void \(\*hook\)\(WebLocalFrame\*\)\)/);
  assert.match(patch, /\+      !frame->IsOutermostMainFrame\(\) &&/);
  assert.match(patch, /\+      \(event_->type\(\) == event_type_names::kMousedown \|\|/);
  assert.match(patch, /\+       event_->type\(\) == event_type_names::kClick \|\|/);
  assert.match(patch, /\+       event_->type\(\) == event_type_names::kKeydown \|\|/);
  assert.match(patch, /\+       event_->type\(\) == event_type_names::kPlay\)\)/);
  const linuxAgent = read("../../../../engine/ardiacore-linux/src/ardia/linux/renderer/ac_linux_page_agent.cc");
  assert.match(linuxAgent, /blink::SetArdiaSubframeInputHook\(&LinuxPageAgent::OnSubframeInput\)/);
  assert.match(linuxAgent, /deferred_subframe_ = true;/);
  assert.match(linuxAgent, /NeedsImmediateConfigInstall/);
  assert.match(linuxAgent, /HasNonNullKey\(json, "embedInputAgeMs"\)/);
  assert.match(linuxAgent, /top_agent->main_blocks_autoplay_/);
  const linuxChannel = read("../../../../engine/ardiacore-linux/src/ardia/linux/ac_linux_page_channel.cc");
  assert.match(linuxChannel, /void LinuxPageChannel::DidFinishNavigation\(content::NavigationHandle\* handle\)/);
  assert.match(linuxChannel, /if \(LinuxAutoplayBlocked\(frame->GetOutermostMainFrame\(\)->GetLastCommittedURL\(\),/);
  const winAgent = read("../src/ardia/win/renderer/win_page_agent.cc");
  assert.match(winAgent, /blink::SetArdiaSubframeInputHook\(&WinPageAgent::PrepareSubframe\)/);
  assert.match(winAgent, /if \(!top \|\| !top->IsWebLocalFrame\(\)\) return;/);
  assert.match(winAgent, /if \(cfg\.empty\(\) && \(!top_agent \|\| top_agent->context_\.IsEmpty\(\)\)\) return;/);
  assert.match(winAgent, /ClearSubframePendingConfig\(\);/);
});

test("Windows enables Canvas2dDeferredFlush by default while honoring explicit disables", () => {
  const feature = "Canvas2dDeferredFlush";
  const windows = read("../src/ardia/win/launch_features.h");
  const main = read("../src/ardia/win/main.cc");
  assert.equal(cppString(windows, "kCanvas2dDeferredFlush"), feature, `Windows declares ${feature}`);
  const enable = /AddDefaultEnabledFeatures\(command_line,\s*ardia_win::launch_features::kCanvas2dDeferredFlush\)/;
  assert.match(body(main, "void AddLaunchSwitches("), enable, "the GPUI host launch enables it");
  assert.match(body(main, "void BeforeWebUIChromeMain("), enable, "the WebUI shell launch enables it");
  assert.match(
    body(main, "void AddDefaultEnabledFeatures("),
    /launch_features::Merged\([^;]*switches::kDisableFeatures/s,
    "Windows skips enabling it when explicitly disabled",
  );
});

test("Windows official ThinLTO chrome_dll splits cold code into a dedicated section", () => {
  const seriesWin = read("../series-win");
  assert.match(seriesWin, /^chromium chromium-win-hot-cold-split\.patch$/m);
  const accepted = read("../accepted-patches.txt");
  assert.match(accepted, /^chromium-win-hot-cold-split\.patch$/m);
  const patch = read("../patches/chromium-win-hot-cold-split.patch");
  assert.match(patch, /\+    if \(!is_debug && is_clang && use_thin_lto && is_official_build &&\n\+        !is_component_build && chrome_pgo_phase != 1\) \{/);
  assert.match(patch, /\+        "-mllvm:-hot-cold-split",/);
  assert.match(patch, /\+        "-mllvm:-enable-cold-section",/);
});

test("HeliumSelectorTokenCollector fast-path patch registers for all desktop platforms", () => {
  const series = read("../../../../engine/patches/series");
  assert.match(series, /^chromium chromium-selector-token-collector-fast-path\.patch$/m);
  const accepted = read("../accepted-patches.txt");
  assert.match(accepted, /^chromium-selector-token-collector-fast-path\.patch$/m);
  const patch = read("../../../../engine/patches/chromium-selector-token-collector-fast-path.patch");
  assert.match(patch, /\+  DEFINE_STATIC_LOCAL\(WeakPersistent<const Document>, doc, \(\)\);/);
  assert.match(patch, /\+  DEFINE_STATIC_LOCAL\(WeakPersistent<HeliumSelectorTokenCollector>, collector, \(\)\);/);
  assert.match(patch, /\+  if \(LastCachedCollector\(\)\.Get\(\) == this\) \{/);
  assert.match(patch, /\+  const StringImpl\* recent_class_values_\[4\] = \{\};/);
  assert.match(patch, /\+  const StringImpl\* recent_ids_\[2\] = \{\};/);
  assert.doesNotMatch(patch, /!element\.IsSVGElement\(\)/);
});
