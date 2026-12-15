import assert from "node:assert/strict";
import { test } from "node:test";
import { APP_ICON_IDS, APP_ICONS, appIconAccessibilityLabel, appIconPickerOffered, appIconRows, appIconSettingProps, appIconsInStyle, appIconStylesOffered, appIconSummary, nameOf, offeredAppIcons, styleOf } from "./appIcons.ts";

const MAC_ORDER = ["default", "midnight", "daylight", "plum", "ocean", "mono", "noir", "default-flat", "midnight-flat", "daylight-flat", "plum-flat", "ocean-flat", "mono-flat", "noir-flat"];

test("the phone offers the Mac's fourteen icons under the Mac's ids, in the Mac's order", () => {
  assert.deepEqual(APP_ICON_IDS, MAC_ORDER);
  for (const id of APP_ICON_IDS) assert.match(id, /^[a-z]{1,16}(-flat)?$/);
});

test("the icons split seven and seven into Glass and Paint, a painted icon keeping its glass twin's name", () => {
  assert.equal(appIconsInStyle(APP_ICON_IDS, "glass").length, 7);
  assert.equal(appIconsInStyle(APP_ICON_IDS, "paint").length, 7);
  assert.equal(styleOf("plum"), "glass");
  assert.equal(styleOf("plum-flat"), "paint");
  for (const icon of APP_ICONS.filter((icon) => icon.style === "paint")) assert.equal(icon.name, nameOf(icon.id.replace("-flat", "")));
});

test("the native choices come back in the Mac's order, with ids the phone doesn't know dropped", () => {
  assert.deepEqual(offeredAppIcons(["noir-flat", "plum", "sparkle", "default", "", "PLUM"]), ["default", "plum", "noir-flat"]);
  assert.deepEqual(offeredAppIcons([]), []);
});

test("the App Icon row shows only where there is something besides the default to choose", () => {
  assert.equal(appIconPickerOffered([]), false);
  assert.equal(appIconPickerOffered(["default"]), false);
  assert.equal(appIconPickerOffered(["default", "plum"]), true);
});

test("the switch offers only a style the phone has icons for", () => {
  assert.deepEqual(appIconStylesOffered(MAC_ORDER), ["glass", "paint"]);
  assert.deepEqual(appIconStylesOffered(["default", "plum"]), ["glass"]);
});

test("the row's summary and each icon's spoken name say Paint for a painted icon", () => {
  assert.equal(appIconSummary("plum"), "Plum");
  assert.equal(appIconSummary("plum-flat"), "Plum, Paint");
  assert.equal(appIconSummary("default"), "Default");
  assert.equal(appIconAccessibilityLabel("ocean"), "Ocean");
  assert.equal(appIconAccessibilityLabel("ocean-flat"), "Ocean, paint");
});

test("seven icons lay out four and three, and two to a row at large text", () => {
  assert.deepEqual(appIconRows(appIconsInStyle(MAC_ORDER, "glass"), 4).map((row) => row.length), [4, 3]);
  assert.deepEqual(appIconRows(appIconsInStyle(MAC_ORDER, "paint"), 2).map((row) => row.length), [2, 2, 2, 1]);
});

test("launch telemetry names the icon in use only where the phone lets you choose one, with the Mac's value", () => {
  assert.deepEqual(appIconSettingProps(MAC_ORDER, "plum-flat"), { setting_app_icon: "plum-flat" });
  assert.deepEqual(appIconSettingProps(["default"], "default"), {});
  assert.deepEqual(appIconSettingProps(MAC_ORDER, "sparkle"), {});
});
