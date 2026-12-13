import assert from "node:assert/strict";
import { test } from "node:test";
import { inkContrastOnPlate, READABLE_GLYPH, READABLE_TEXT } from "../../lib/readableInk.ts";
import { presetLook } from "../../lib/profileLook.ts";
import { SEEDED_SCHEMES } from "@ardia/phone-native/src/materialSchemes.ts";
import { spaceAccentFor } from "../ui/accentRoles.ts";
import { PROFILE_COLORS, type ProfileColor } from "../ui/paletteTokens.ts";
import { colorContrast, downloadAccent, downloadBars, downloadOutcomeInk } from "./downloadIndicatorTokens.ts";

const SHADES = ["light", "dark"] as const;

const lookFor = (key: ProfileColor) => presetLook({ key, swatch: PROFILE_COLORS[key].swatch, tint: PROFILE_COLORS[key].tint });

const spaceAccents = () =>
  (Object.keys(PROFILE_COLORS) as ProfileColor[]).flatMap((key) =>
    SHADES.map((shade) => {
      const space = spaceAccentFor(lookFor(key), shade === "dark");
      return { name: `${key} ${shade}`, accent: downloadAccent({ fill: space.spaceAccent, ink: space.spaceAccentInk, on: space.onSpaceAccent }, downloadBars[shade]), bars: downloadBars[shade], fill: space.spaceAccent, ink: space.spaceAccentInk };
    }),
  );

const materialAccents = () =>
  Object.entries(SEEDED_SCHEMES).flatMap(([name, pair]) =>
    SHADES.map((shade) => {
      const scheme = pair[shade];
      const bars = [scheme.surfaceContainer, scheme.surfaceContainerHigh];
      return { name: `material ${name} ${shade}`, accent: downloadAccent({ fill: scheme.primary, ink: scheme.primary, on: scheme.onPrimary }, bars), bars, fill: scheme.primary, ink: scheme.primary };
    }),
  );

test("the ring's arc and the check take the space's accent, and the neutral space gets the neutral accent", () => {
  const blue = spaceAccentFor(lookFor("blue"), false);
  const accent = downloadAccent({ fill: blue.spaceAccent, ink: blue.spaceAccentInk, on: blue.onSpaceAccent }, downloadBars.light);
  assert.equal(accent.arc, blue.spaceAccentInk);
  assert.equal(accent.checkFill, blue.spaceAccent);
  const neutral = spaceAccentFor(lookFor("neutral"), true);
  assert.equal(downloadAccent({ fill: neutral.spaceAccent, ink: neutral.spaceAccentInk, on: neutral.onSpaceAccent }, downloadBars.dark).arc, neutral.spaceAccentInk);
});

test("in every space and Material scheme, light and dark, the arc and the check stand off the bar at 3:1 and the tick reads at 4.5:1", () => {
  for (const { name, accent, bars } of [...spaceAccents(), ...materialAccents()]) {
    for (const bar of bars) {
      assert.ok(colorContrast(accent.arc, bar) >= READABLE_GLYPH, `${name} arc on ${bar}`);
      assert.ok(colorContrast(accent.checkFill, bar) >= READABLE_GLYPH, `${name} check on ${bar}`);
    }
    assert.ok(colorContrast(accent.checkMark, accent.checkFill) >= READABLE_TEXT, `${name} tick`);
  }
});

test("a space fill too faint for the bar gives way to its darker ink, and the tick picks the side that reads", () => {
  const accent = downloadAccent({ fill: "#F5E6A0", ink: "#6B5600", on: "#FFFFFF" }, downloadBars.light);
  assert.equal(accent.checkFill, "#6B5600");
  assert.equal(accent.checkMark, "#FFFFFF");
  assert.equal(downloadAccent({ fill: "#F5E6A0", ink: "#F5E6A0", on: "#FFFFFF" }, downloadBars.dark).checkMark, "#0E0F10");
});

test("the warning stays amber, so a failure never reads as the accent's success, with its mark at 4.5:1 and its square at 3:1", () => {
  for (const shade of SHADES) assert.ok(colorContrast(downloadOutcomeInk.warning[shade].glyph, downloadOutcomeInk.warning[shade].fill) >= READABLE_TEXT, shade);
  assert.ok(inkContrastOnPlate(downloadOutcomeInk.warning.dark.fill, true) >= READABLE_GLYPH);
  for (const bar of downloadBars.light) assert.ok(colorContrast(downloadOutcomeInk.warning.light.edge, bar) >= READABLE_GLYPH, bar);
});
