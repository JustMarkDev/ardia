import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import * as check from "./reauth-check.mjs";
import { CODE_BOX, ENGINE_ANSWER, KEYRING_SESSION, LOGIN_PASSWORD_ENV, OWNER_CHECK, askedAgain, codeDrawn, droppedError, fieldChanges, gapLine, launchPlan, noWindow, parseArgs, questionDropped, report, runCheck, settingsOrigin, viewableWindow } from "./reauth-check.mjs";
import { RUN_MARKER, XVFB_ARGS } from "./smoke-gpui.mjs";

test("parseArgs takes one of --app and --package and an --out", () => {
  assert.match(parseArgs(["--package", "a.AppImage", "--out", "o", "--no-sandbox"]).pkg, /a\.AppImage$/);
  for (const argv of [["--out", "o"], ["--app", "d", "--package", "p", "--out", "o"], ["--app", "d"], ["--app", "--out", "o"], ["--app", "d", "--out", "o", "--wayland"]]) {
    assert.throws(() => parseArgs(argv), Error, argv.join(" "));
  }
});

test("launchPlan runs a foreground Ardia in its own D-Bus session and keyring, with no system bus", () => {
  const base = { PATH: "/bin", ARDIA_BACKGROUND: "1", DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/user/1/bus", XDG_DATA_HOME: "/home/me/.local/share", GNOME_KEYRING_CONTROL: "/run/user/1/keyring", ARDIA_LOG: "warn", [LOGIN_PASSWORD_ENV]: "secret12" };
  const { command, args, env } = launchPlan({ launcher: "/pkg/AppRun", args: ["--no-onboarding"], scratch: "/s", dataDir: "/s/data", marker: "m1", base });
  assert.equal(command, "xvfb-run");
  assert.deepEqual(args, [...XVFB_ARGS, KEYRING_SESSION, "/pkg/AppRun", "--no-onboarding"]);
  assert.equal(KEYRING_SESSION, fileURLToPath(new URL("./keyring-session", import.meta.url)));
  assert.deepEqual([env.DBUS_SYSTEM_BUS_ADDRESS, env.ARDIA_DATA_DIR, env.ARDIA_TEST_INPUT, env.HOME, env[RUN_MARKER]], ["unix:path=/s/no-system-bus", "/s/data", "1", "/s/home", "m1"]);
  for (const name of ["ARDIA_BACKGROUND", "DBUS_SESSION_BUS_ADDRESS", "XDG_DATA_HOME", "GNOME_KEYRING_CONTROL", "ARDIA_LOG", LOGIN_PASSWORD_ENV]) assert.equal(name in env, false, name);
});

test("launchPlan execs a native launcher and a launcher script alike inside the keyring session", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "reauth-launch-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const tool = (name, body) => {
    writeFileSync(join(dir, name), `#!/bin/sh\n${body}\n`);
    chmodSync(join(dir, name), 0o755);
  };
  tool("dbus-run-session", '[ "$1" = -- ] || exit 90\nshift\nexec "$@"');
  tool("gnome-keyring-daemon", "cat >/dev/null");
  tool("AppRun", 'printf "script:%s" "$*"');
  const run = (launcher) => {
    const { args } = launchPlan({ launcher, args: ["--no-onboarding"], scratch: dir, dataDir: join(dir, "data"), marker: "m1", base: {} });
    const [session, ...rest] = args.slice(XVFB_ARGS.length);
    return spawnSync(session, rest, { encoding: "utf8", env: { PATH: `${dir}:${process.env.PATH}` } });
  };
  const native = run("/bin/echo");
  assert.equal(native.status, 0, native.stderr);
  assert.equal(native.stdout, "--no-onboarding\n");
  const script = run(join(dir, "AppRun"));
  assert.equal(script.status, 0, script.stderr);
  assert.equal(script.stdout, "script:--no-onboarding");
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

test("only a refused question the log proves the engine dropped is a gap (#13236)", () => {
  const reauth = readFileSync(new URL("../../crates/ardia-app/src/sync_engine/actions/platform/linux_reauth.rs", import.meta.url), "utf8");
  assert.ok(reauth.includes('"[sync] device owner check refused by the engine on Linux: {problem}"'));
  const answer = (name) => `[sync] device owner check on Linux: the engine answered ${name}`;
  const lost = "[sync] device owner check refused by the engine on Linux: ac_sync_owner_confirm: no reply";
  const read = (...lines) => {
    const checks = lines.join("\n").match(OWNER_CHECK) ?? [];
    return { checks, answers: checks.map((line) => ENGINE_ANSWER.exec(line)?.[1]).filter(Boolean) };
  };
  const cancelled = answer("Denied");
  assert.equal(questionDropped({ ...read(lost, answer("Denied")), answered: 0 }), true);
  assert.equal(questionDropped({ ...read(cancelled, lost, answer("Denied")), answered: 1 }), true);
  for (const [why, lines, answered] of [
    ["denied with no lost reply", [cancelled, answer("Denied")], 1],
    ["a wrong password accepted", [cancelled, answer("Granted")], 1],
    ["granted after a lost reply", [cancelled, lost, answer("Granted")], 1],
    ["not answered", [cancelled, lost, answer("Unanswered")], 1],
    ["another engine error", [cancelled, lost.replace("no reply", "profile not loaded"), answer("Denied")], 1],
    ["an earlier question's lost reply", [lost, cancelled, answer("Denied")], 1],
    ["an earlier question granted", [answer("Granted"), lost, answer("Denied")], 1],
    ["no answer yet", [cancelled, lost], 1],
    ["more answers than questions", [cancelled, lost, answer("Denied")], 0],
    ["no owner check at all", [], 0],
  ]) {
    assert.equal(questionDropped({ ...read(...lines), answered }), false, why);
  }
});

test("a drawn code, a missing dialog and every other error stay failures even where the gap is allowed", () => {
  const dropped = droppedError("wrong-password", { asked: true, codeShown: false });
  assert.match(gapLine(dropped, true), /^GAP {3}wrong-password: .*issues\/13236$/);
  assert.equal(gapLine(dropped, false), null);
  for (const error of [
    droppedError("wrong-password", { asked: true, codeShown: true }),
    droppedError("cancel", { asked: true, codeShown: true }),
    droppedError("wrong-password", { asked: false, codeShown: false }),
    droppedError("wrong-password", { asked: false, codeShown: true }),
    new Error(noWindow([])),
    new Error("wrong-password: the engine answered Granted and the code was drawn"),
    new Error("Ardia exited (code=139, signal=null)"),
  ]) {
    assert.equal(gapLine(error, true), null, error.message);
  }
  assert.equal(parseArgs(["--app", "d", "--out", "o"]).allowLostAnswer, false);
  assert.equal(parseArgs(["--app", "d", "--out", "o", "--allow-lost-answer"]).allowLostAnswer, true);
  assert.deepEqual([parseArgs(["--app", "d", "--out", "o"]).record, parseArgs(["--app", "d", "--out", "o", "--record"]).record], [false, true]);
});

test("a gap shows in the job summary and as a warning, and never hides a failure", () => {
  const gap = gapLine(droppedError("wrong-password", { asked: true, codeShown: false }), true);
  const hit = report(["PASS  cancel", gap]);
  assert.match(hit.summary, /Known bug hit, not a pass:\*\* \[#13236\]\(https:\/\/github\.com\/ardia-browser\/ardia\/issues\/13236\)/);
  assert.match(hit.annotations[0], /^::warning title=.*GAP/);
  assert.deepEqual([hit.json.ok, hit.json.gaps, hit.annotations.length], [true, 1, 1]);
  assert.equal(report([gap, "FAIL  login-password"]).json.ok, false);
  const clean = report(["PASS  cancel"]);
  assert.equal(clean.summary, "### Linux reauth check (no polkit)\n```\nPASS  cancel\n```\n");
  assert.deepEqual([clean.json.gaps, clean.annotations.length], [0, 0]);
});

test("a gap needs a second dialog the check saw, so a dropped Cancel or right password fails (#13326)", async () => {
  const waited = [];
  const wait = async (probe) => (waited.push(probe), probe());
  assert.equal(await check.sawSecondDialog(undefined, wait), false);
  assert.deepEqual(waited, [], "no second dialog is due, so there is nothing to wait for");
  assert.equal(await check.sawSecondDialog(() => null, wait), false);
  assert.equal(await check.sawSecondDialog(() => ({ id: "0x20000c" }), wait), true);
  for (const label of ["cancel", "login-password"]) {
    const asked = await check.sawSecondDialog(undefined, wait);
    assert.equal(gapLine(droppedError(label, { asked, codeShown: false }), true), null, label);
  }
});

test("a run that skipped a step is incomplete, whatever the other steps said (#13326)", () => {
  const cancel = "PASS  cancel: closed";
  const wrong = "PASS  wrong-password: asked again";
  const login = "PASS  login-password: granted";
  assert.deepEqual(check.missingSteps([cancel, wrong, login]), []);
  assert.deepEqual(check.missingSteps([cancel, "GAP   wrong-password: dropped", "SKIP  login-password: not set"]), []);
  assert.deepEqual(check.missingSteps(["GAP   cancel: dropped", login]), ["wrong-password"]);
  assert.deepEqual(check.missingSteps([cancel, "SKIP  wrong-password: not run", login]), ["wrong-password"]);
  assert.deepEqual(check.missingSteps([cancel, "INFO  wrong-password: mentioned", login]), ["wrong-password"]);
  assert.deepEqual(check.missingSteps([]), ["cancel", "wrong-password", "login-password"]);
});

test("a packaged engine that has the fix gets no gap, even as a fallback (#13326)", (t) => {
  const runtime = mkdtempSync(join(tmpdir(), "reauth-engine-"));
  t.after(() => rmSync(runtime, { recursive: true, force: true }));
  const engine = (name, text) => writeFileSync(join(runtime, name), Buffer.concat([Buffer.alloc(5000, 0x9f), Buffer.from(`\0${text}\0`), Buffer.alloc(300, 0x9f)]));
  engine("chrome", "a relaunch shim");
  engine("ardia", "an older engine");
  assert.equal(check.engineHasFix(runtime), false);
  assert.equal(check.gapAllowed({ allowLostAnswer: true }, runtime), true);
  assert.equal(check.gapAllowed({ allowLostAnswer: false }, runtime), false);
  engine("ardia", `${check.FIX_MARKER}, so nobody was asked`);
  assert.equal(check.engineHasFix(runtime), true);
  assert.equal(check.gapAllowed({ allowLostAnswer: true }, runtime), false);
  for (const chunk of [1, 7, 64, 4096, 5010]) assert.equal(check.engineHasFix(runtime, chunk), true, `read ${chunk} bytes at a time`);
  assert.throws(() => check.gapAllowed({ allowLostAnswer: true }, join(runtime, "missing")), /ENOENT/);
});

test("askedAgain reads the dialog once per probe, so a window that unmaps between reads is a miss, not a crash (#12876)", () => {
  const first = { id: "0x200009", x: 600, y: 393, width: 400, height: 214 };
  const replies = (...windows) => {
    const dialog = () => (dialog.calls += 1, windows.shift() ?? null);
    dialog.calls = 0;
    return dialog;
  };
  const probe = (dialog, answers = []) => askedAgain({ answers: () => answers, answered: 0, dialog, window: first });
  const reopened = { ...first, id: "0x20000c" };
  const unmapping = replies(reopened, null, null);
  assert.equal(probe(unmapping)(), reopened);
  assert.equal(unmapping.calls, 1);
  const closing = replies({ ...first }, null, null);
  assert.equal(probe(closing)(), null);
  assert.equal(closing.calls, 1);
  const gone = replies(null, reopened);
  assert.equal(probe(gone)(), null);
  assert.equal(gone.calls, 1);
  const answered = replies(reopened);
  assert.equal(probe(answered, ["Denied"])(), "answered");
  assert.equal(answered.calls, 0);
});

test("no script guards one call's result and then reads a fresh call's, which can return null in between", () => {
  const root = fileURLToPath(new URL("../..", import.meta.url));
  const listed = spawnSync("git", ["ls-files", "-z", "scripts/*.mjs", "scripts/*.js", "scripts/*.cjs"], { cwd: root, encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  const files = listed.stdout.split("\0").filter(Boolean);
  assert.ok(files.includes("scripts/linux/reauth-check.mjs"));
  const recall = /\b([A-Za-z_$][\w$]*)\(\)\?\.[\w$]+\s*&&\s*\1\(\)[.[]/;
  assert.match(["dialog()?.id", "dialog().id !== window.id", "dialog()"].join(" && "), recall);
  assert.match(["windows()?.length", "windows()[0]"].join(" && "), recall);
  assert.doesNotMatch('const found = dialog(); found?.id && found.id !== window.id', recall);
  const offenders = files.filter((file) => existsSync(join(root, file)) && recall.test(readFileSync(join(root, file), "utf8")));
  assert.deepEqual(offenders, []);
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
