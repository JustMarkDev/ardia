import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const read = (path) => readFileSync(join(root, path), "utf8");

const supportedIOS = "26.0";
const swiftPackages = ["ArdiaKit", "ArdiaTalk", "PhoneMotion", "PhoneSync"].map((name) => `packages/phone/ios/${name}/Package.swift`);

test("the iPhone app supports iOS 26", () => {
  assert.equal(JSON.parse(read("apps/phone/ios/Podfile.properties.json"))["ios.deploymentTarget"], supportedIOS);
});

test("the Xcode project targets the same iOS as the Podfile", () => {
  const targets = [...read("apps/phone/ios/Ardia.xcodeproj/project.pbxproj").matchAll(/IPHONEOS_DEPLOYMENT_TARGET = ([\d.]+);/g)].map((match) => match[1]);
  assert.ok(targets.length > 0);
  assert.deepEqual([...new Set(targets)], [supportedIOS]);
});

test("the native module pod targets the same iOS as the Podfile", () => {
  assert.match(read("packages/phone/ios/ArdiaPhoneNative.podspec"), new RegExp(`s\\.platforms\\s*=\\s*\\{ :ios => '${supportedIOS.replace(".", "\\.")}' \\}`));
});

test("every local Swift package targets the same iOS as the Podfile", () => {
  for (const path of swiftPackages) {
    const platforms = read(path).match(/\.iOS\("([\d.]+)"\)/);
    assert.ok(platforms, `${path} names no iOS platform`);
    assert.equal(platforms[1], supportedIOS, path);
  }
});

test("the voice models compile for the supported iOS", () => {
  const compiled = read("apps/phone/ios/TalkToMe/build-voice").match(/--platform iOS --deployment-target ([\d.]+)/);
  assert.ok(compiled);
  assert.equal(compiled[1], supportedIOS);
});

test("the TestFlight notes name the supported iOS", () => {
  assert.match(read("apps/iphone/Config/TestFlight-WhatToTest.txt"), new RegExp(`iOS ${supportedIOS.split(".")[0]} or later`));
});
