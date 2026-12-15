import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
const script = read("../../scripts/release-ios");
const workflow = read("../../../../.github/workflows/ios-release.yml");
const exportOptions = read("../../ios/Config/ExportOptions-TestFlight.plist");

test("a dry run stops at the signed archive, before the export that opens an App Store Connect upload record", () => {
  const exports = [...script.matchAll(/xcodebuild -exportArchive/g)];
  assert.equal(exports.length, 2, "release-ios exports in two places: the development build and the upload");
  const stop = script.indexOf('if [ "$upload" = 0 ]; then');
  assert.ok(stop > 0, "release-ios stops when it isn't uploading");
  const stopBlock = script.slice(stop, script.indexOf("\nfi\n", stop));
  assert.match(stopBlock, /exit 0/);
  assert.ok(exports[1]!.index! > stop, "the App Store Connect export runs only after the dry run has stopped");
});

test("the development build exports for the team's registered iPhones and never for App Store Connect", () => {
  const developmentBlocks = [...script.matchAll(/if \[ "\$development" = 1 \]; then/g)].map(({ index }) =>
    script.slice(index, script.indexOf("\nfi\n", index)),
  );
  const block = developmentBlocks.find((candidate) => candidate.includes("xcodebuild -exportArchive")) ?? "";
  assert.ok(block.length > 0, "release-ios has a development export");
  const exported = block.indexOf("xcodebuild -exportArchive");
  const method = block.indexOf('-c "Set :method debugging" -c "Set :destination export" -c "Delete :uploadSymbols"');
  assert.ok(method > 0 && exported > method, "the export options become a development export before it runs");
  assert.match(block, /exit 0/, "it stops there, before the upload");
  assert.equal([...script.matchAll(/Set :destination export/g)].length, 1, "nothing else exports without uploading: an app-store export opens an upload record");
  assert.match(script, /--development\) development=1; upload=0/, "it never uploads");
  assert.match(script, /"\$development" = 0 \] \|\| \[ "\$unsigned" = 0 \] \|\| die/, "it is always signed");
});

test("the upload is the only step that sends anything, and the dry run reads the number without reserving it", () => {
  assert.match(exportOptions, /<key>destination<\/key>\s*<string>upload<\/string>/);
  assert.match(script, /--no-upload\) upload=0/);
  assert.match(workflow, /if \[ "\$MODE" = device \]; then args\+=\(--development\); elif \[ "\$MODE" != upload \]; then args\+=\(--no-upload\); fi/, "device builds for a cable, and every other mode but upload passes --no-upload");
  assert.match(workflow, /steps:\n\s+- if: inputs\.mode == 'device'\n\s+name: Mask the UDID/, "the UDID is masked by the job's first step, before any step's environment is printed");
  assert.doesNotMatch(workflow, /apps\/ios\//, "the workflow runs the Expo app's scripts");
  const nextBuild = read("../../../iphone/scripts/asc.mjs").match(/async function nextBuild\(\) \{[\s\S]*?\n\}/)?.[0] ?? "";
  assert.ok(nextBuild.length > 0);
  assert.doesNotMatch(nextBuild, /\bpost\(|\bpatch\(|method: "(POST|PATCH|DELETE)"/, "next-build only reads");
});

test("TestFlight dry runs and uploads build one pinned version, and the desktop release passes none of its own", () => {
  const pin = read("../../../iphone/Config/release-version");
  assert.match(pin, /^\d+\.\d+\.\d+\n$/, "one committed pin");
  assert.doesNotMatch(workflow, /TESTFLIGHT_VERSION/, "the workflow keeps no copy of the pin");
  const pinStep = workflow.match(/- name: Use the pinned iPhone version\n[\s\S]*?(?=\n      - )/)?.[0] ?? "";
  assert.ok(pinStep.length > 0, "the workflow resolves the pinned iPhone version");
  const releaseJob = workflow.indexOf("\n  release:\n");
  assert.ok(workflow.indexOf(pinStep) > workflow.indexOf("actions/setup-node", releaseJob), "the pin is read once Node is set up");
  assert.match(pinStep, /pinned="\$\(node apps\/iphone\/scripts\/asc\.mjs version\)"/, "it reads the pin with asc.mjs's one parser");
  assert.match(pinStep, /if \[ "\$MODE" = device \]; then\n\s+\[ -n "\$RELEASE_VERSION" \] \|\| echo "RELEASE_VERSION=\$pinned" >> "\$GITHUB_ENV"/, "device builds default to the pin while allowing an override");
  assert.match(pinStep, /if \[ -n "\$RELEASE_VERSION" \] && \[ "\$RELEASE_VERSION" != "\$pinned" \]; then[\s\S]*?exit 1\n\s+fi\n\s+echo "RELEASE_VERSION=\$pinned" >> "\$GITHUB_ENV"/, "any other non-device version is refused and the archive gets the pin");
  assert.match(script, /if \[ "\$upload" = 1 \]; then\n  pinned="\$\(node "\$asc" version\)"[\s\S]*?\[ "\$release_version" = "\$pinned" \] \|\| die[\s\S]*?\[ "\$build" -ge "\$firstBuild" \] \|\| die/, "release-ios uploads only the pin, from the first iPhone-only build on");
  assert.match(workflow, /if: inputs\.mode == 'upload' && inputs\.public_testers\n\s+run: \|\n\s+echo "::error::/, "an upload with public testers is still refused");
  const release = read("../../../../.github/workflows/release.yml");
  const iphone = release.match(/^  iphone:\n(?:    .*\n)*/m)?.[0] ?? "";
  assert.match(iphone, /if: \$\{\{ inputs\.iphone \}\}/, "the iPhone stays opt-in");
  assert.doesNotMatch(iphone, /version:|public_testers:/, "the release takes the pin and uploads to Internal only");
});

test("the lab turns on only in a development build for a cable, never in one that can reach App Store Connect", () => {
  assert.match(script, /\[ "\$lab" = NO \] \|\| \[ "\$development" = 1 \] \|\| die/, "release-ios refuses --lab without --development");
  assert.match(script, /ARDIA_TEST_BUILD=\$lab /, "the native test-build flag follows --lab");
  assert.match(script, /EXPO_PUBLIC_ARDIA_LAB=\$labJs /, "the JS lab follows --lab");
  assert.match(script, /lab=NO/, "the lab is off unless asked");
  assert.match(workflow, /\[ "\$MODE" = device \] \|\| \{ echo "::error::lab goes only with device mode"; exit 1; \}\n\s+args\+=\(--lab\)/, "the workflow passes --lab only in device mode");
});
