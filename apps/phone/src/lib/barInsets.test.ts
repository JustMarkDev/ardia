import assert from "node:assert/strict";
import test from "node:test";
import { BAR_CONTROL_GAP, barInsetsFor, displayCornerRadius, ROUNDED_PHONE_BAR, SQUARE_BAR_INSET } from "./barInsets.ts";
import { collapsedPillBottom } from "./barCollapse.ts";
import { collapsedBarDrop, collapsedPillCenter, deckGeometry, FLOATING_BAR_PLACE, floatingBarCenter, redesignedBarCenterFromBottom, settlePhoneBarEdge } from "./deckGeometry.ts";
import { floatingPillClearance } from "../state/toasts/placement.ts";

test("an iPhone 17 Pro's bar sits 15 pt above the bottom edge and 20 pt from each side, inside the home indicator's inset", () => {
  const insets = barInsetsFor(402, 874, 48);
  assert.deepEqual(insets, { edge: ROUNDED_PHONE_BAR.side, bottom: ROUNDED_PHONE_BAR.bottom, gap: BAR_CONTROL_GAP, displayCorner: 62 });
  assert.equal(insets.edge, 20);
  assert.equal(insets.bottom, 15);
});

test("a collapsed pill drops to Safari's compact line, its centre 30 pt above an iPhone 17 Pro's bottom edge", () => {
  const { edge, bottom } = barInsetsFor(402, 874, 48);
  try {
    settlePhoneBarEdge(edge, true, bottom);
    assert.equal(floatingBarCenter(34, "ios"), 39);
    assert.equal(collapsedBarDrop(34, "ios"), 9);
    assert.equal(collapsedPillCenter(34, "ios", 30), 30);
  } finally {
    settlePhoneBarEdge(FLOATING_BAR_PLACE.bottomGap);
  }
});

test("every iPhone 17 model reads its display corner from the CoreSimulator profiles", () => {
  assert.equal(displayCornerRadius(402, 874), 62, "iPhone 17 and 17 Pro");
  assert.equal(displayCornerRadius(440, 956), 62, "iPhone 17 Pro Max");
  assert.equal(displayCornerRadius(420, 912), 62, "iPhone Air");
  assert.equal(displayCornerRadius(390, 844), 47.33, "iPhone 17e");
  assert.deepEqual(barInsetsFor(420, 912, 48), { edge: ROUNDED_PHONE_BAR.side, bottom: ROUNDED_PHONE_BAR.bottom, gap: BAR_CONTROL_GAP, displayCorner: 62 });
});

test("the radius is found in either orientation", () => {
  assert.equal(displayCornerRadius(874, 402), 62);
  assert.equal(displayCornerRadius(393.0001, 852), 55);
});

test("square corners and unknown screens fall back to one even 16 pt for sides, bottom and gaps", () => {
  assert.deepEqual(barInsetsFor(375, 667, 48), { edge: SQUARE_BAR_INSET, bottom: SQUARE_BAR_INSET, gap: SQUARE_BAR_INSET, displayCorner: 0 });
  assert.deepEqual(barInsetsFor(1024, 1366, 48), { edge: SQUARE_BAR_INSET, bottom: SQUARE_BAR_INSET, gap: SQUARE_BAR_INSET, displayCorner: null });
});

test("a corner too tight for a 16 pt concentric inset falls back to the even inset", () => {
  assert.deepEqual(barInsetsFor(375, 812, 48), { edge: SQUARE_BAR_INSET, bottom: SQUARE_BAR_INSET, gap: SQUARE_BAR_INSET, displayCorner: 39 });
  assert.equal(barInsetsFor(390, 844, 48).edge, ROUNDED_PHONE_BAR.side);
});

test("browsing, start page, and deck bars share the exact same vertical center on every iPhone and iPad with zero vertical jump", () => {
  const devices = [
    { name: "iPhone 17 Pro", width: 402, height: 874, safeTop: 62, safeBottom: 34, expectedEdge: 20 },
    { name: "iPhone 17 Pro Max", width: 440, height: 956, safeTop: 62, safeBottom: 34, expectedEdge: 20 },
    { name: "iPhone Air", width: 420, height: 912, safeTop: 62, safeBottom: 34, expectedEdge: 20 },
    { name: "iPhone 17e", width: 390, height: 844, safeTop: 47, safeBottom: 34, expectedEdge: 20 },
    { name: "iPhone SE", width: 375, height: 667, safeTop: 20, safeBottom: 0, expectedEdge: 16 },
    { name: "iPad", width: 1024, height: 1366, safeTop: 24, safeBottom: 20, expectedEdge: 16 },
  ];
  try {
    for (const device of devices) {
      const insets = barInsetsFor(device.width, device.height, FLOATING_BAR_PLACE.control);
      assert.equal(insets.edge, device.expectedEdge, device.name);
      const phone = device.name !== "iPad";
      settlePhoneBarEdge(insets.edge, phone, insets.bottom);
      const browsingCenter = floatingBarCenter(device.safeBottom, "ios");
      const startCenter = redesignedBarCenterFromBottom(device.safeBottom, "ios");
      const deck = deckGeometry(device.width, device.height, device.safeTop, device.safeBottom, 0, "ios", "redesigned", 48);
      const deckCenter = device.height - deck.barCenterY;
      assert.equal(startCenter, browsingCenter, `${device.name}: start page matches browsing bar`);
      assert.ok(Math.abs(deckCenter - browsingCenter) < 1e-9, `${device.name}: deck bar matches browsing bar (${deckCenter} vs ${browsingCenter})`);
      const pillCenter = collapsedPillCenter(device.safeBottom, "ios", 30);
      assert.equal(pillCenter, phone ? FLOATING_BAR_PLACE.compactPillCenter : browsingCenter, `${device.name}: collapsed pill centre`);
      assert.equal(collapsedPillBottom(device.safeBottom, "redesigned", "ios"), pillCenter + 15, `${device.name}: collapsed pill top matches the collapsed pill`);
      const toastClear = floatingPillClearance(pillCenter, FLOATING_BAR_PLACE.control, 30, 8, device.safeBottom, true);
      assert.equal(device.safeBottom + toastClear, pillCenter + 15 + 8, `${device.name}: toast clears the collapsed iOS pill`);
    }
  } finally {
    settlePhoneBarEdge(FLOATING_BAR_PLACE.bottomGap);
  }
});
