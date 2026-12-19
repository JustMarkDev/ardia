import assert from "node:assert/strict";
import { test } from "node:test";
import { APP_ICON_IDS, APP_ICONS, appIconAccessibilityLabel, appIconPickerOffered, appIconRows, appIconSettingProps, appIconsInStyle, appIconStylesOffered, appIconSummary, nameOf, offeredAppIcons, offeredTints, pickedAppIcon, styleOf, TINTED_APP_ICON_IDS, tintColorOf, tintFollowUp, wantedDefaultIcon } from "./appIcons.ts";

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

const SWATCHES = [
  { key: "plum", swatch: "#C07A98" },
  { key: "blue", swatch: "#4691C3" },
  { key: "purple", swatch: "#7873AF" },
  { key: "pink", swatch: "#D37B8B" },
  { key: "red", swatch: "#C1575C" },
  { key: "orange", swatch: "#D87249" },
  { key: "yellow", swatch: "#E3AC38" },
  { key: "green", swatch: "#3EB489" },
  { key: "neutral", swatch: "#8E8E93" },
];

test("each colored preset has a light and a dark tinted Default icon, and neutral has none", () => {
  assert.equal(TINTED_APP_ICON_IDS.length, 16);
  assert.deepEqual(TINTED_APP_ICON_IDS.slice(0, 2), ["tinted-plum", "tinted-plum-dark"]);
  assert.ok(!TINTED_APP_ICON_IDS.some((id) => id.includes("neutral")));
  assert.deepEqual(offeredTints(["tinted-green", "default", "tinted-plum-dark", "tinted-sparkle"]), ["tinted-plum-dark", "tinted-green"]);
  assert.ok(!offeredAppIcons(TINTED_APP_ICON_IDS).length, "Settings never lists a tinted icon on its own");
});

test("a tinted icon reads as Default everywhere Settings and telemetry name the icon", () => {
  assert.equal(pickedAppIcon("tinted-green-dark"), "default");
  assert.equal(pickedAppIcon("midnight"), "midnight");
  assert.equal(appIconSummary("tinted-green-dark"), "Default");
  assert.equal(styleOf("tinted-plum"), "glass");
  assert.deepEqual(appIconSettingProps(["default", "plum"], "tinted-plum"), { setting_app_icon: "default" });
});

test("the icon takes the preset color, a custom theme's nearest preset hue, and no tint for neutral or gray", () => {
  assert.equal(tintColorOf({ preset: "green", swatch: "#3EB489", isNeutral: false }, SWATCHES), "green");
  assert.equal(tintColorOf({ preset: "neutral", swatch: "#8E8E93", isNeutral: true }, SWATCHES), null);
  assert.equal(tintColorOf({ preset: null, swatch: "#2F6FD0", isNeutral: false }, SWATCHES), "blue");
  assert.equal(tintColorOf({ preset: null, swatch: "#E9C23A", isNeutral: false }, SWATCHES), "yellow");
  assert.equal(tintColorOf({ preset: null, swatch: "#808182", isNeutral: false }, SWATCHES), null);
});

test("the wanted Default icon follows the switch, the color and light or dark, when the build has it", () => {
  const tints = ["tinted-plum", "tinted-plum-dark"];
  assert.equal(wantedDefaultIcon({ on: true, color: "plum", dark: true }, tints), "tinted-plum-dark");
  assert.equal(wantedDefaultIcon({ on: false, color: "plum", dark: true }, tints), "default");
  assert.equal(wantedDefaultIcon({ on: true, color: null, dark: false }, tints), "default");
  assert.equal(wantedDefaultIcon({ on: true, color: "green", dark: false }, tints), "default");
});

test("only a tinted icon, or a plain Default after the person changes the theme, moves to the wanted icon", () => {
  assert.equal(tintFollowUp("tinted-plum", "tinted-plum-dark", false), "tinted-plum-dark");
  assert.equal(tintFollowUp("tinted-plum", "default", false), "default");
  assert.equal(tintFollowUp("default", "tinted-plum", false), null);
  assert.equal(tintFollowUp("default", "tinted-plum", true), "tinted-plum");
  assert.equal(tintFollowUp("midnight", "tinted-plum", true), null);
  assert.equal(tintFollowUp("tinted-plum", "tinted-plum", true), null);
});
