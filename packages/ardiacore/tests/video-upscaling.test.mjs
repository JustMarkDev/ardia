import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const core = (name) => readFileSync(new URL(`../../../engine/ardiacore/src/ardia/core/${name}`, import.meta.url), "utf8");
const source = core("ac_video_upscaling.mm");
const bridge = core("ardiacore_engine.mm");

test("unplugging pauses upscaling on the next update and plugging back in resumes it", { skip: process.platform !== "darwin" && "macOS only" }, () => {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-video-power-"));
  try {
    const binary = join(scratch, "gate");
    const gate = source.match(/const bool global = ([^;]+);/)[1];
    const conditions = source.match(/struct Conditions \{[^}]+\};/)[0];
    const power = source.match(/return \*state;\s*}([^]+?)bool Capturing\(/)[1];
    const setter = source.match(/void SetVideoUpscalingTestConditions[^]+?\n}/)[0];
    const method = bridge.match(/\+ \(void\)setVideoUpscalingTestConditions[^]+?\n}/)[0];
    const program = `
      #import <AppKit/AppKit.h>
      #include <IOKit/ps/IOPSKeys.h>
      #include <IOKit/ps/IOPowerSources.h>
      #include <optional>
      #include <set>
      namespace content { class WebContents; }
      namespace ardiacore {
      ${conditions}
      Conditions state;
      Conditions& State() { return state; }
      bool BackgroundInstance() { return true; }
      bool TestInstance() { return true; }
      ${power}
      bool allowed = false;
      struct { bool isActive = true; } NSApp;
      void VideoUpscalingInputsChanged() {
        allowed = ${gate};
      }
      ${setter}
      }
      @interface Engine : NSObject
      @end
      @implementation Engine
      ${method}
      @end
      int main() {
        for (NSNumber* battery in @[@NO, @YES, @NO]) {
          [Engine setVideoUpscalingTestConditions:@{@"onBattery": battery, @"lowPower": @NO, @"thermalPressure": @NO}];
          if (ardiacore::allowed == battery.boolValue) {
            fprintf(stderr, "onBattery=%d allowed=%d", battery.boolValue, ardiacore::allowed);
            return 1;
          }
        }
        [Engine setVideoUpscalingTestConditions:@{@"onBattery": @NO, @"lowPower": @YES, @"thermalPressure": @NO}];
        if (ardiacore::allowed) return 2;
        [Engine setVideoUpscalingTestConditions:@{@"onBattery": @NO, @"lowPower": @NO, @"thermalPressure": @YES}];
        if (ardiacore::allowed) return 3;
        ardiacore::state.on_battery = true;
        [Engine setVideoUpscalingTestConditions:@{@"onBattery": @NO, @"lowPower": @NO, @"thermalPressure": @NO}];
        if (!ardiacore::allowed) return 4;
        [Engine setVideoUpscalingTestConditions:@{@"lowPower": @NO, @"thermalPressure": @NO}];
        if (ardiacore::allowed) return 5;
      }
    `;
    execFileSync("clang++", [
      "-std=c++20", "-fobjc-arc", "-x", "objective-c++", "-",
      "-framework", "AppKit", "-framework", "IOKit", "-o", binary,
    ], { input: program, timeout: 60_000 });
    execFileSync(binary);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});

test("power source changes recompute the gate and the diagnostic reports the same source", () => {
  assert.match(source, /state\.enabled && !OnBattery\(\) && !LowPower\(\)/);
  assert.match(source, /notify_register_dispatch\(\s*kIOPSNotifyAnyPowerSource,[^;]+dispatch_get_main_queue\(\),\s*\^\(int\)\s*\{[^]*?State\(\)\.on_battery = ReadBatteryPower\(\);\s*VideoUpscalingInputsChanged\(\);/);
  assert.match(source, /@"onBattery"\s*:\s*@\(OnBattery\(\)\)/);
});

test("engine shutdown and session end stop the power source and window callbacks", () => {
  const stop = source.match(/void StopVideoUpscaling\(\) \{[^]+?\n}/)?.[0] ?? "";
  assert.match(source, /State\(\)\.power_source_token = token;/);
  assert.match(source, /\[State\(\)\.observers addObject:\[center addObserverForName:/);
  assert.match(stop, /state\.stopped = true;/);
  assert.match(stop, /notify_cancel\(\*state\.power_source_token\);/);
  assert.match(stop, /removeObserver:observer\]/);
  assert.match(source, /void Update\(\) \{[^}]+if \(state\.stopped\) \{\s*return;/);
  assert.match(source, /if \(State\(\)\.stopped \|\| State\(\)\.update_posted\) \{\s*return;/);
  assert.match(source, /\^\(int\) \{\s*if \(State\(\)\.stopped\) \{\s*return;/);
  assert.match(source, /void StartVideoUpscaling\(\) \{\s*if \(State\(\)\.stopped\) \{\s*return;/);
  assert.match(bridge, /void OnEngineShuttingDown\(\) \{\s*StopVideoUpscaling\(\);/);
  assert.match(bridge, /void OnSessionEnding\(\) \{\s*StopVideoUpscaling\(\);/);
});
