import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { CODE_BOX, ENGINE_ANSWER, KEYRING_ENV, LOGIN_PASSWORD_ENV, OWNER_CHECK, codeDrawn, fieldChanges, launchPlan, noWindow, parseArgs, runCheck, settingsOrigin, viewableWindow } from "./reauth-check.mjs";
import { RUN_MARKER, XVFB_ARGS } from "./smoke-gpui.mjs";

test("parseArgs takes one of --app and --package and an --out", () => {
  assert.match(parseArgs(["--package", "a.AppImage", "--out", "o", "--no-sandbox"]).pkg, /a\.AppImage$/);
  for (const argv of [["--out", "o"], ["--app", "d", "--package", "p", "--out", "o"], ["--app", "d"], ["--app", "--out", "o"], ["--app", "d", "--out", "o", "--wayland"]]) {
    assert.throws(() => parseArgs(argv), Error, argv.join(" "));
  }
});

test("launchPlan runs a foreground Ardia in its own D-Bus session and keyring, with no system bus", () => {
  const base = { PATH: "/bin", ARDIA_BACKGROUND: "1", DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/user/1/bus", XDG_DATA_HOME: "/home/me/.local/share", GNOME_KEYRING_CONTROL: "/run/user/1/keyring", ARDIA_LOG: "warn", [LOGIN_PASSWORD_ENV]: "secret12" };
  const { command, args, env } = launchPlan({ launcher: "/pkg/AppRun", args: ["--no-onboarding"], scratch: "/s", dataDir: "/s/data", marker: "m1", keyring: "k1", base });
  assert.equal(command, "xvfb-run");
  assert.deepEqual(args.slice(0, XVFB_ARGS.length + 4), [...XVFB_ARGS, "dbus-run-session", "--", "bash", "-c"]);
  assert.match(args[XVFB_ARGS.length + 4], new RegExp(`gnome-keyring-daemon --unlock --components=secrets >/dev/null \\|\\| exit 70; unset ${KEYRING_ENV}; exec "\\$@"`));
  assert.deepEqual(args.slice(XVFB_ARGS.length + 5), ["bash", "/pkg/AppRun", "--no-onboarding"]);
  assert.deepEqual([env.DBUS_SYSTEM_BUS_ADDRESS, env.ARDIA_DATA_DIR, env.ARDIA_TEST_INPUT, env.HOME, env[RUN_MARKER], env[KEYRING_ENV]], ["unix:path=/s/no-system-bus", "/s/data", "1", "/s/home", "m1", "k1"]);
  for (const name of ["ARDIA_BACKGROUND", "DBUS_SESSION_BUS_ADDRESS", "XDG_DATA_HOME", "GNOME_KEYRING_CONTROL", "ARDIA_LOG", LOGIN_PASSWORD_ENV]) assert.equal(name in env, false, name);
});

test("viewableWindow and settingsOrigin read xwininfo", () => {
  const info = `xwininfo: Window id: 0x200009 "Confirm It's You"\n  Absolute upper-left X:  600\n  Absolute upper-left Y:  393\n  Width: 400\n  Height: 214\n  Map State: IsViewable\n`;
  assert.deepEqual(viewableWindow(info), { id: "0x200009", x: 600, y: 393, width: 400, height: 214 });
  assert.equal(viewableWindow(info.replace("IsViewable", "IsUnMapped")), null);
  assert.equal(viewableWindow('xwininfo: error: No window with name "Confirm It\'s You" exists!'), null);
  const tree = '     0x200009 "Confirm It\'s You": ()  400x214+600+393  +600+393\n     0x1000004 "Settings": ("ardia-settings" "ardia-settings")  900x660+0+0  +190+182\n';
  assert.deepEqual(settingsOrigin(tree), { x: 190, y: 182 });
  assert.equal(settingsOrigin('     0x1000001 "New Tab": ("ardia" "ardia")  1280x820+160+90  +160+90\n'), null);
});

test("codeDrawn tells a drawn code from the Show Code placeholder in dark and light themes", () => {
  const origin = { x: 5, y: 7 };
  const width = origin.x + CODE_BOX.x + CODE_BOX.width + 5;
  const frame = (background, ink, paint) => {
    const pixels = Buffer.alloc(width * (origin.y + CODE_BOX.y + CODE_BOX.height + 5) * 3, background);
    for (let y = 0; y < CODE_BOX.height; y += 1) {
      for (let x = 0; x < CODE_BOX.width; x += 1) {
        const at = ((origin.y + CODE_BOX.y + y) * width + origin.x + CODE_BOX.x + x) * 3;
        if (paint(x, y)) pixels.fill(ink, at, at + 3);
      }
    }
    return { width, pixels };
  };
  const modules = (x, y) => (Math.floor(x / 6) + Math.floor(y / 6)) % 2 === 0;
  const label = (x, y) => y > 90 && y < 100 && x > 60 && x < 130;
  assert.equal(codeDrawn(frame(0, 255, modules), origin), true);
  assert.equal(codeDrawn(frame(40, 235, label), origin), false);
  assert.equal(codeDrawn(frame(230, 20, label), origin), false);
  assert.equal(codeDrawn(frame(230, 230, () => true), origin), false);
});

test("fieldChanges counts what typing drew in the dialog's field, not elsewhere", () => {
  const window = { x: 10, y: 20, width: 400, height: 214 };
  const blank = () => ({ width: 500, pixels: Buffer.alloc(500 * 300 * 3, 30) });
  const before = blank();
  const bullets = blank();
  for (let n = 0; n < 17; n += 1) {
    for (let y = 120; y < 128; y += 1) for (let x = 60 + n * 12; x < 68 + n * 12; x += 1) bullets.pixels.fill(230, (y * 500 + x) * 3, (y * 500 + x) * 3 + 3);
  }
  const elsewhere = blank();
  for (let y = 200; y < 230; y += 1) for (let x = 60; x < 300; x += 1) elsewhere.pixels.fill(230, (y * 500 + x) * 3, (y * 500 + x) * 3 + 3);
  assert.equal(fieldChanges(before, bullets, window), 17 * 64);
  assert.equal(fieldChanges(before, elsewhere, window), 0);
  assert.equal(fieldChanges(before, blank(), window), 0);
});

test("the owner check lines the check reads are the ones linux_reauth.rs writes", () => {
  const reauth = readFileSync(new URL("../../crates/ardia-app/src/sync_engine/actions/platform/linux_reauth.rs", import.meta.url), "utf8");
  assert.ok(reauth.includes('"[sync] device owner check on Linux: the engine answered {answer:?}"'));
  assert.match(reauth, /enum EngineAnswer \{\s+Granted,\s+Denied,\s+Unanswered,\s+\}/);
  const log = "x [sync] device owner check unavailable on Linux: no bus\ny [sync] device owner check on Linux: the engine answered Denied\nz other\n";
  const lines = log.match(OWNER_CHECK);
  assert.equal(lines.length, 2);
  assert.deepEqual(lines.map((line) => ENGINE_ANSWER.exec(line)?.[1]), [undefined, "Denied"]);
});

test("noWindow tells an owner check that answered without asking from a click that missed", () => {
  assert.match(noWindow(["[sync] device owner check unavailable on Linux: no bus"]), /answered without asking \(\[sync\] device owner check unavailable on Linux: no bus\)/);
  assert.match(noWindow([]), /started no owner check: the click missed/);
});

test("runCheck refuses a login password it can't type before it launches anything", async (t) => {
  const out = mkdtempSync(join(tmpdir(), "reauth-check-test-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  await assert.rejects(runCheck({ app: "/nowhere", out }, { [LOGIN_PASSWORD_ENV]: "Has Space" }), new RegExp(`${LOGIN_PASSWORD_ENV} must be`));
  assert.match(readFileSync(join(out, "reauth-check.md"), "utf8"), /FAIL {2}ARDIA_LOGIN_PASSWORD must be/);
  assert.equal(JSON.parse(readFileSync(join(out, "results.json"), "utf8")).ok, false);
  assert.equal(existsSync(join(out, "01-sync-row.png")), false);
});
