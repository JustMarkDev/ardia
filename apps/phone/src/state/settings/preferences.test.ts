import assert from "node:assert/strict";
import { test } from "node:test";
import { importPreferences } from "../legacy/importRules.ts";
import { acceptsPreference, clampGlassClarity, clampPageCornerRadius, defaultPreferences, GLASS_CLARITY_STANDARD, PAGE_CORNER_RADIUS, parsePreferences, PREFERENCE_KEYS, serializePreference } from "./preferences.ts";

test("both phones default to folding the bottom bar into the pill on scroll, including missing or invalid saved values", () => {
  for (const platform of [undefined, "ios", "android"]) {
    const expected = platform !== undefined;
    assert.equal(defaultPreferences(platform).collapsesBottomBar, expected);
    assert.equal(parsePreferences({}, platform).collapsesBottomBar, expected);
    assert.equal(parsePreferences({ "settings.collapseBottomBar": "invalid" }, platform).collapsesBottomBar, expected);
  }
});

test("explicit saved on and off values override every platform's default", () => {
  for (const platform of [undefined, "ios", "android"]) {
    for (const enabled of [false, true]) {
      assert.equal(parsePreferences({ "settings.collapseBottomBar": String(enabled) }, platform).collapsesBottomBar, enabled);
    }
  }
});

test("legacy imports retain boolean and string choices, including an explicit off on Android", () => {
  for (const saved of [false, true, "false", "true"]) {
    const imported = importPreferences({ "settings.collapseBottomBar": saved });
    assert.deepEqual(imported.excluded, {});
    assert.equal(parsePreferences(imported.values, "android").collapsesBottomBar, String(saved) === "true");
  }
});

test("the custom theme is stored as JSON on the phone, sanitized when read, and Custom is a colour choice", () => {
  const theme = { stops: [{ color: { r: 0.4, g: 0.2, b: 0.9, a: 1 }, x: 0.3, y: 0.7 }], intensity: 0.7, grain: 0.5, texture: "denim" as const, translucency: 0.4, mode: "dark" as const, angle: 90 };
  const stored = serializePreference<"customTheme">(theme);
  assert.equal(typeof stored, "string");
  const read = parsePreferences({ "settings.color": "custom", "settings.customTheme": stored! });
  assert.equal(read.colorChoice, "custom");
  assert.deepEqual(read.customTheme, theme);
  assert.equal(serializePreference<"customTheme">(null), null);
  assert.equal(parsePreferences({ "settings.customTheme": "{not json" }).customTheme, null);
  assert.equal(parsePreferences({ "settings.customTheme": JSON.stringify({ stops: [] }) }).customTheme, null);
  const wild = parsePreferences({ "settings.customTheme": JSON.stringify({ ...theme, intensity: 7, texture: "silk", mode: "sepia", stops: [...theme.stops, ...theme.stops, ...theme.stops, ...theme.stops] }) }).customTheme!;
  assert.equal(wild.intensity, 1);
  assert.equal(wild.texture, "grain");
  assert.equal(wild.mode, "auto");
  assert.equal(wild.stops.length, 3);
});

test("the iPad page has its border and a 16-point corner by default, and both are saved under their own keys", () => {
  for (const platform of [undefined, "ios", "android"]) {
    const read = parsePreferences({}, platform);
    assert.equal(read.pageBorder, true);
    assert.equal(read.pageCornerRadius, 16);
  }
  assert.deepEqual(PAGE_CORNER_RADIUS, { min: 0, max: 24, standard: 16 });
  assert.equal(PREFERENCE_KEYS.pageBorder, "browsing.pageBorder");
  assert.equal(PREFERENCE_KEYS.pageCornerRadius, "browsing.pageCornerRadius");
  assert.equal(serializePreference<"pageBorder">(false), "false");
  assert.equal(serializePreference<"pageCornerRadius">(9), "9");
});

test("a saved page border and corner read back, the corner held to 0 to 24 whole points, and anything else falls back to the defaults", () => {
  const read = (border: string, radius: string) => parsePreferences({ "browsing.pageBorder": border, "browsing.pageCornerRadius": radius });
  assert.deepEqual([read("false", "0").pageBorder, read("false", "0").pageCornerRadius], [false, 0]);
  assert.deepEqual([read("true", "24").pageBorder, read("true", "24").pageCornerRadius], [true, 24]);
  assert.equal(read("true", "30").pageCornerRadius, 24);
  assert.equal(read("true", "-4").pageCornerRadius, 0);
  assert.equal(read("true", "11.6").pageCornerRadius, 12);
  for (const junk of ["", "big", "NaN", "Infinity", "1e3", "12pt", "99999"]) assert.equal(read("true", junk).pageCornerRadius, 16, junk);
  for (const junk of ["", "yes", "1", "TRUE"]) assert.equal(read(junk, "16").pageBorder, true, junk);
  assert.equal(acceptsPreference("pageCornerRadius", "12"), true);
  assert.equal(acceptsPreference("pageCornerRadius", "wide"), false);
});

test("setting the corner holds it to 0 to 24 whole points, as loading does", () => {
  assert.equal(clampPageCornerRadius(16), 16);
  assert.equal(clampPageCornerRadius(25), 24);
  assert.equal(clampPageCornerRadius(-1), 0);
  assert.equal(clampPageCornerRadius(3.4), 3);
  assert.equal(clampPageCornerRadius(Number.POSITIVE_INFINITY), 16);
});

test("Glass Clarity starts at the standard 0.5 that draws today's glass, and is kept on this device under its own key", () => {
  assert.equal(GLASS_CLARITY_STANDARD, 0.5);
  for (const platform of [undefined, "ios", "android"]) assert.equal(parsePreferences({}, platform).glassClarity, 0.5);
  assert.equal(defaultPreferences("ios").glassClarity, 0.5);
  assert.equal(PREFERENCE_KEYS.glassClarity, "settings.glassClarity");
  assert.equal(serializePreference<"glassClarity">(0.35), "0.35");
});

test("a saved Glass Clarity reads back held to 0 to 1 in hundredths, and anything unreadable falls back to the standard", () => {
  const read = (raw: string) => parsePreferences({ "settings.glassClarity": raw }).glassClarity;
  assert.equal(read("0"), 0);
  assert.equal(read("1"), 1);
  assert.equal(read("0.35"), 0.35);
  assert.equal(read("0.123456"), 0.12);
  assert.equal(read("2"), 1);
  assert.equal(read("-0.4"), 0);
  for (const junk of ["", "clear", "NaN", "Infinity", "1e3", "0.5x", "99999"]) assert.equal(read(junk), 0.5, junk);
  assert.equal(acceptsPreference("glassClarity", "0.7"), true);
  assert.equal(acceptsPreference("glassClarity", "frosted"), false);
});

test("setting Glass Clarity clamps as loading does, and a missing or broken value is the standard", () => {
  assert.equal(clampGlassClarity(0.5), 0.5);
  assert.equal(clampGlassClarity(1.2), 1);
  assert.equal(clampGlassClarity(-3), 0);
  assert.equal(clampGlassClarity(0.333), 0.33);
  assert.equal(clampGlassClarity(Number.NaN), 0.5);
  assert.equal(clampGlassClarity(Number.POSITIVE_INFINITY), 0.5);
  assert.equal(clampGlassClarity(null), 0.5);
  assert.equal(clampGlassClarity(undefined), 0.5);
});

test("iPhone's interface style is Glass by default, Android's is Material You, a saved Glass on Android reads as Material You, and Classic stays a choice on both", () => {
  assert.equal(defaultPreferences().interfaceStyle, "glass");
  assert.equal(parsePreferences({ "settings.interfaceStyle": "matchMac" }).interfaceStyle, "glass");
  assert.equal(parsePreferences({ "settings.interfaceStyle": "classic" }).interfaceStyle, "classic");
  assert.equal(acceptsPreference("interfaceStyle", "matchMac"), false);
  assert.equal(defaultPreferences("android").materialYou, true);
  assert.equal(defaultPreferences("ios").materialYou, false);
  assert.equal(parsePreferences({}, "android").materialYou, true);
  assert.equal(parsePreferences({ "settings.materialYou": "false", "settings.interfaceStyle": "glass" }, "android").materialYou, true);
  assert.equal(parsePreferences({ "settings.materialYou": "false", "settings.interfaceStyle": "classic" }, "android").materialYou, false);
  assert.equal(parsePreferences({ "settings.interfaceStyle": "classic" }, "android").materialYou, false);
  assert.equal(parsePreferences({ "settings.materialYou": "true", "settings.interfaceStyle": "classic" }, "android").materialYou, true);
  assert.equal(parsePreferences({ "settings.materialYou": "false", "settings.interfaceStyle": "glass" }, "ios").materialYou, false);
});


test("Clear data on exit is off by default on every phone and saved under its own key", () => {
  for (const platform of [undefined, "ios", "android"]) {
    assert.equal(defaultPreferences(platform).clearsDataOnExit, false);
    assert.equal(parsePreferences({}, platform).clearsDataOnExit, false);
    assert.equal(parsePreferences({ "privacy.clearDataOnExit": "maybe" }, platform).clearsDataOnExit, false);
    assert.equal(parsePreferences({ "privacy.clearDataOnExit": "true" }, platform).clearsDataOnExit, true);
  }
  assert.equal(PREFERENCE_KEYS.clearsDataOnExit, "privacy.clearDataOnExit");
  assert.equal(serializePreference<"clearsDataOnExit">(true), "true");
  assert.equal(acceptsPreference("clearsDataOnExit", "false"), true);
});

test("page swipes default to the screen edges on both phones, so a horizontal carousel in the page scrolls freely", () => {
  for (const platform of [undefined, "ios", "android"]) {
    assert.equal(defaultPreferences(platform).swipeNavigation, "screenEdges");
    assert.equal(parsePreferences({}, platform).swipeNavigation, "screenEdges");
    assert.equal(parsePreferences({ "browsing.swipeNavigation": "sideways" }, platform).swipeNavigation, "screenEdges");
  }
});

test("an install that never picked a swipe moves to edges, and one that picked Anywhere or Off keeps it", () => {
  assert.equal(parsePreferences({ "settings.finishedOnboarding": "true" }, "ios").swipeNavigation, "screenEdges");
  assert.equal(parsePreferences({ "browsing.swipeNavigation": "anywhere" }, "ios").swipeNavigation, "anywhere");
  assert.equal(parsePreferences({ "browsing.swipeNavigation": "disabled" }, "ios").swipeNavigation, "disabled");
  assert.equal(parsePreferences({ "browsing.swipeNavigation": "screenEdges" }, "ios").swipeNavigation, "screenEdges");
});

test("the old Android app's swipe choices survive the import, including Off", () => {
  for (const [saved, kept] of [["anywhere", "anywhere"], ["edges", "screenEdges"], ["off", "disabled"], ["screenEdges", "screenEdges"], ["disabled", "disabled"]] as const) {
    assert.equal(acceptsPreference("swipeNavigation", saved), true);
    const imported = importPreferences({ [PREFERENCE_KEYS.swipeNavigation]: saved });
    assert.deepEqual(imported.excluded, {});
    assert.equal(parsePreferences(imported.values, "android").swipeNavigation, kept);
  }
});

test("swipe navigation rejects inherited object keys in saved preferences and legacy imports", () => {
  for (const saved of ["constructor", "toString", "__proto__"]) {
    const stored = { [PREFERENCE_KEYS.swipeNavigation]: saved };
    assert.equal(acceptsPreference("swipeNavigation", saved), false, saved);
    assert.equal(parsePreferences(stored, "android").swipeNavigation, "screenEdges", saved);
    assert.deepEqual(importPreferences(stored).values, {}, saved);
  }
});

test("Bar Tint tints nothing by default, on existing installs too, and is saved under its own key", () => {
  for (const platform of [undefined, "ios", "android"]) assert.equal(parsePreferences({}, platform).barTint, "none");
  assert.equal(defaultPreferences().barTint, "none");
  assert.equal(PREFERENCE_KEYS.barTint, "settings.barTint");
  assert.equal(serializePreference<"barTint">("bar"), "bar");
  for (const choice of ["bar", "plus", "none"] as const) assert.equal(parsePreferences({ "settings.barTint": choice }).barTint, choice);
  for (const junk of ["", "whole", "true", "Bar"]) assert.equal(parsePreferences({ "settings.barTint": junk }).barTint, "none", junk);
  assert.equal(acceptsPreference("barTint", "none"), true);
  assert.equal(acceptsPreference("barTint", "false"), false);
});

test("the old Tint New Tab Button switch was on by default, so a stored value of either kind leaves Bar Tint at None", () => {
  for (const legacy of ["true", "false", "", "junk"]) assert.equal(parsePreferences({ "settings.tintNewTabButton": legacy }).barTint, "none", legacy);
  assert.equal(parsePreferences({ "settings.tintNewTabButton": "true", "settings.barTint": "plus" }).barTint, "plus");
  assert.equal(parsePreferences({ "settings.tintNewTabButton": "false", "settings.barTint": "bar" }).barTint, "bar");
});

test("Tint New Tab Menu is off by default and is saved under its own key", () => {
  for (const platform of [undefined, "ios", "android"]) assert.equal(parsePreferences({}, platform).tintsNewTabMenu, false);
  assert.equal(PREFERENCE_KEYS.tintsNewTabMenu, "settings.tintNewTabMenu");
  assert.equal(parsePreferences({ "settings.tintNewTabMenu": "true" }).tintsNewTabMenu, true);
  for (const junk of ["", "on", "1", "TRUE"]) assert.equal(parsePreferences({ "settings.tintNewTabMenu": junk }).tintsNewTabMenu, false, junk);
});
