import assert from "node:assert/strict";
import { test } from "node:test";
import { latestWins, passwordsAfterRefresh, passwordsCopy, passwordsLeftAfterStop, passwordsLeftByStopAfter, passwordsLeftCopy, passwordsMirroredBucket, passwordsOffered, passwordsReadyLine, passwordsStillOnPhone, passwordsTelemetry, passwordsView, type PasswordsState, whenSettled } from "./passwords.ts";
import { buildRecord, EVENT_FIELDS, recordProblems } from "./telemetrySchema.ts";

test("the mirrored count is sent only as a coarse bucket", () => {
  assert.deepEqual([0, -3, Number.NaN, 1, 10, 11, 100, 101, 1000, 1001, 50_000].map(passwordsMirroredBucket), ["0", "0", "0", "1-10", "1-10", "11-100", "11-100", "101-1000", "101-1000", "1000+", "1000+"]);
  const rule = EVENT_FIELDS.app_launched.passwords_mirrored_bucket;
  for (const count of [0, 5, 50, 500, 5000]) assert.ok(rule.values.includes(passwordsMirroredBucket(count)));
});

test("Password controls require Sync and confirmed support", () => {
  const ready = { supported: true, providerEnabled: true, count: 3 };
  assert.equal(passwordsOffered(ready, true), true);
  assert.equal(passwordsOffered(ready, false), false);
  assert.equal(passwordsOffered({ ...ready, supported: false }, true), false);
  assert.equal(passwordsOffered(null, true), false);
  assert.equal(passwordsView(ready, true, true), "ready");
  assert.equal(passwordsView(ready, false, true), "syncOff");
  assert.equal(passwordsView(null, false, true), "syncOff");
  assert.equal(passwordsView({ ...ready, supported: false }, false, false), "syncOff");
  assert.equal(passwordsView(null, false, false), "syncOff");
  assert.equal(passwordsView({ ...ready, supported: false }, false, true), "unsupported");
  assert.equal(passwordsView({ ...ready, supported: false }, true, true), "unsupported");
  assert.equal(passwordsView(null, true, true), "unread");
});

test("the switch shows no subtitle on a routine state, and keeps every warning", () => {
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0 }), "");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 0 }), "");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, needsScreenLock: true }), "Set a passcode on this iPhone to fill passwords.");
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, saveFailed: true }), /couldn’t save this setting, so filling is still off/);
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, offNotSaved: true }), /Passwords stay off/);
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, lockUnavailable: true }), /Face ID and your passcode can’t be checked right now/);
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 1 }), "");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 1200 }), "");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, leftOnPhone: true }), "Passwords are still on this iPhone. Remove them in Sync settings.");
});

test("Android's switch has no subtitle on a routine state and asks for a screen lock when there is none", () => {
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0 }, "android"), "");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 0 }, "android"), "");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 0, needsScreenLock: true }, "android"), "Set a screen lock on this phone to fill passwords.");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 2 }, "android"), "");
});

test("Android says when a switch-off could not remove what this phone holds, and offers the retry instead of turning on", () => {
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, leftOnPhone: true }, "android"), "Passwords are still on this phone. Remove them below.");
  assert.equal(passwordsStillOnPhone({ supported: true, providerEnabled: false, count: 0, leftOnPhone: true }), true);
  assert.equal(passwordsStillOnPhone({ supported: false, providerEnabled: false, count: 0, leftOnPhone: true }), true, "after Stop Syncing the Passwords page is gone but the notice still shows on the Sync page");
  assert.equal(passwordsStillOnPhone({ supported: true, providerEnabled: false, count: 0 }), false);
  assert.equal(passwordsStillOnPhone(null), false);
  const left = passwordsLeftCopy("android");
  assert.equal(left.action, "Remove Passwords");
  assert.doesNotMatch(left.footer + left.title, /Mac/);
  assert.match(left.footer, /also turns off filling/, "removing them turns the switch off, so the passwords aren't fetched again at once");
});

test("Android tells a phone whose lock can't be checked right now to try later, not to set one", () => {
  const line = passwordsReadyLine({ supported: true, providerEnabled: true, count: 0, lockUnavailable: true }, "android");
  assert.match(line, /Try again later/);
  assert.doesNotMatch(line, /Set a screen lock/);
});

test("Android says when turning off could not be saved", () => {
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, offNotSaved: true }, "android"), /couldn’t save this setting/);
});

test("a phone without the module sends no password fields, and one with AutoFill off sends an empty bucket", () => {
  assert.deepEqual(passwordsTelemetry(null, true), {});
  assert.deepEqual(passwordsTelemetry({ supported: false, providerEnabled: false, count: 0 }, true), {});
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: false, count: 40 }, true), { passwords_mirrored_bucket: "0", autofill_provider_enabled: false });
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }, true), { passwords_mirrored_bucket: "11-100", autofill_provider_enabled: true });
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }, false), {});
});

test("the launch report waits for sync to load before it reads whether sync is on, but not past its deadline", async () => {
  let state = { loaded: false, enabled: false };
  const listeners = new Set<() => void>();
  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  };
  const waiting = whenSettled(() => state, (s) => s.loaded, subscribe, 5_000);
  state = { loaded: true, enabled: true };
  for (const listener of [...listeners]) listener();
  assert.deepEqual(await waiting, { loaded: true, enabled: true });
  assert.equal(listeners.size, 0);
  assert.deepEqual(await whenSettled(() => state, (s) => s.loaded, subscribe, 5_000), { loaded: true, enabled: true });
  const never = await whenSettled(() => ({ loaded: false }), (s) => s.loaded, subscribe, 1);
  assert.deepEqual(never, { loaded: false });
  assert.equal(listeners.size, 0);
});

test("a passwords read that started before a newer state, or failed, never replaces it", async () => {
  const written: string[] = [];
  const writes = latestWins<string>((value) => written.push(value));
  let finishOld: (value: string | null) => void = () => undefined;
  const old = writes.read(() => new Promise<string | null>((resolve) => (finishOld = resolve)));
  writes.pushed("removed, left on phone");
  finishOld("filling on");
  assert.equal(await old, "filling on", "the caller still gets what it read");
  assert.deepEqual(written, ["removed, left on phone"]);
  assert.equal(await writes.read(async () => null), null);
  assert.deepEqual(written, ["removed, left on phone"], "a failed read keeps the last state");
  await writes.read(async () => "fresh");
  assert.deepEqual(written, ["removed, left on phone", "fresh"]);
});

test("Android says when turning filling on could not be saved", () => {
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, saveFailed: true }, "android"), /couldn’t save this setting, so filling is still off/);
});

test("with sync off a launch says nothing about AutoFill, as What's Sent promises", () => {
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }, false), {});
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: false, count: 0 }, false), {});
});

test("a launch carrying the password fields passes the schema, and one with a site in them does not", () => {
  const base = { legacy_import: "none", legacy_import_failures: 0, look_mode: "full", interface_style: "glass", mac_interface_style: "none", color_scheme: "match_mac", material_colors: "not_material", material_inks_fixed: 0, color_choice: "match_mac", theme_fixed_scheme: false, glass_render: "lens", page_border: false, page_corner_radius: 0, glass_clarity: "0.5", previous_session: "clean" } as const;
  const ids = { uuid: "00000000-0000-4000-8000-000000000001", installId: "00000000-0000-4000-8000-000000000002", sessionId: "00000000-0000-4000-8000-000000000003" };
  const device = { platform: "ios", appVersion: "1.0.1", osVersion: "27.0", environment: "test" } as const;
  const record = buildRecord("app_launched", { ...base, ...passwordsTelemetry({ supported: true, providerEnabled: true, count: 2 }, true) }, ids, device, Date.UTC(2026, 11, 1));
  assert.equal(record.properties.passwords_mirrored_bucket, "1-10");
  assert.equal(record.properties.autofill_provider_enabled, true);
  assert.deepEqual(recordProblems(record), []);
  assert.notDeepEqual(recordProblems({ ...record, properties: { ...record.properties, passwords_mirrored_bucket: "app.example" } }), []);
  assert.deepEqual(recordProblems(buildRecord("app_launched", base, ids, device, Date.UTC(2026, 11, 1))), [], "a phone without the module sends neither field");
});

test("a Stop Syncing that left passwords on the phone keeps saying so, with a way to try again, until they are gone", () => {
  assert.equal(passwordsLeftAfterStop(false), true);
  assert.equal(passwordsLeftAfterStop(true), false);
  assert.equal(passwordsLeftAfterStop(undefined), false, "a native Stop Syncing that reports nothing removed nothing to warn about");
  const left = { supported: true, providerEnabled: false, count: 0, leftOnPhone: true };
  assert.equal(passwordsStillOnPhone(left, false), true);
  assert.equal(passwordsStillOnPhone({ ...left, leftOnPhone: false }, true), true, "the stop's own result counts before the state catches up");
  assert.equal(passwordsStillOnPhone({ ...left, leftOnPhone: false }, false), false);
  assert.equal(passwordsStillOnPhone(null, false), false);
  for (const platform of ["ios", "android"] as const) {
    const copy = passwordsLeftCopy(platform);
    assert.ok(copy.title && copy.footer && copy.action);
    assert.doesNotMatch(`${copy.title} ${copy.footer}`, platform === "ios" ? /Android|phone’s lock/ : /iPhone|Face ID/);
  }
});

test("the row a failed Stop Syncing left clears once a later retry removed the passwords", () => {
  const left = { supported: true, providerEnabled: false, count: 0, leftOnPhone: true };
  assert.equal(passwordsLeftByStopAfter(true, left), true);
  assert.equal(passwordsLeftByStopAfter(true, { ...left, leftOnPhone: false }), false, "an automatic retry succeeded");
  assert.equal(passwordsLeftByStopAfter(true, null), true, "no fresh state yet");
  assert.equal(passwordsLeftByStopAfter(false, left), false);
});

test("a refresh that fails keeps the known leftover state, and one that reads a clean phone clears it", () => {
  const left = { supported: true, providerEnabled: true, count: 0, leftOnPhone: true };
  const before = { state: left, leftByStop: false };
  const failed = passwordsAfterRefresh(before, null);
  assert.equal(passwordsStillOnPhone(failed.state, failed.leftByStop), true, "Remove Passwords stays offered when the read fails");
  const clean = passwordsAfterRefresh(before, { ...left, leftOnPhone: false });
  assert.equal(passwordsStillOnPhone(clean.state, clean.leftByStop), false);
  assert.equal(passwordsAfterRefresh({ state: null, leftByStop: true }, null).leftByStop, true);
});

test("the phones describe in-app filling and their own authentication in brief footers", () => {
  const ios = passwordsCopy("ios");
  const android = passwordsCopy("android");
  assert.equal(ios.autofill, "Fill Passwords from Your Mac");
  assert.equal(android.autofill, "Fill Passwords from Your Desktop");
  assert.match(ios.fillFooter, /Face ID or your passcode/);
  assert.match(android.fillFooter, /biometrics or your screen lock/);
  assert.match(ios.offerToSaveFooter, /sync to your Mac/);
  assert.match(android.offerToSaveFooter, /sync to your desktop/);
  for (const copy of [ios, android]) {
    assert.match(copy.fillFooter, /Only in Ardia, including private tabs/);
    assert.match(copy.offerToSaveFooter, /No prompts in private tabs/);
  }
});

test("a state that leaves leftOnPhone out, as one read from the module after a clean removal is, clears a Stop Syncing's row", () => {
  const clean: PasswordsState = { supported: true, providerEnabled: false, count: 0 };
  assert.equal(passwordsLeftByStopAfter(true, clean), false);
  assert.equal(passwordsStillOnPhone(clean), false);
  assert.equal(passwordsStillOnPhone(clean, true), true, "until a state arrives, the stop's own result counts");
});

test("the store's writes keep a Stop Syncing's row through a failed or stale read, and clear it on the newest clean state", async () => {
  const left: PasswordsState = { supported: true, providerEnabled: false, count: 0, leftOnPhone: true };
  let store: { state: PasswordsState | null; leftByStop: boolean } = { state: null, leftByStop: true };
  const writes = latestWins<PasswordsState>((state) => (store = passwordsAfterRefresh(store, state)));
  await writes.read(async () => null);
  assert.equal(passwordsStillOnPhone(store.state, store.leftByStop), true, "a failed read keeps the row");
  let finishOld: (value: PasswordsState | null) => void = () => undefined;
  const old = writes.read(() => new Promise<PasswordsState | null>((resolve) => (finishOld = resolve)));
  writes.pushed(left);
  finishOld({ supported: true, providerEnabled: false, count: 0 });
  await old;
  assert.equal(passwordsStillOnPhone(store.state, store.leftByStop), true, "a read that began before the newer state never clears it");
  writes.pushed({ supported: true, providerEnabled: false, count: 0 });
  assert.equal(passwordsStillOnPhone(store.state, store.leftByStop), false, "the newest state says the passwords are gone");
});
