#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { closeSync, cpSync, existsSync, mkdirSync, mkdtempSync, openSync, readSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { BUILT_BROWSER, CONTROL_PROTOCOL, PACKAGED_BROWSER, RUN_MARKER, SOCKET_NAME, XVFB_ARGS, XVFB_SCREEN, captureX11Frame, checkLayout, clickX11, encodePng, isTransientStartupTimeout, keysX11, markedEnvirons, recorderCommand, recordingSlot, resolveAppLayout, seedSession, startRecorder, statusReady, tryConnectUnix, unpackPackage, watchProcessFamily, xDisplayOf } from "./smoke-gpui.mjs";

const USAGE = `usage: node scripts/linux/reauth-check.mjs (--app DIR | --package FILE) --out DIR [--no-sandbox] [--record] [--allow-lost-answer]

Proves a package without the polkit policy asks for the login password before it shows the sync recovery phrase:
with no system bus, Show Code in Settings › Sync must open "Confirm It's You", and its Cancel button and a wrong password
must reveal nothing. With ARDIA_LOGIN_PASSWORD set to a throwaway user's login password, which it types for real, that
password must reveal the code. --allow-lost-answer is for an engine without the fix for #13236: a question its log proves it
dropped after a wrong password, and the app refused, is a GAP. An engine that has the fix gets none, and must
keep each question open after its last page closes. --record saves reauth-<launch>.mp4 with ffmpeg. See scripts/linux/linux-ci.md › Reauth check.`

export const CONFIRM_TITLE = "Confirm It's You";
export const LOGIN_PASSWORD_ENV = "ARDIA_LOGIN_PASSWORD";
export const KEYRING_SESSION = fileURLToPath(new URL("./keyring-session", import.meta.url));
export const SETTINGS_SPOTS = { search: [100, 25], firstResult: [100, 75], turnOn: [829, 586], kitClose: [573, 446], connect: [673, 586], showCode: [334, 352] };
export const CANCEL_AT = { x: 0.61, y: 0.82 };
export const CHKPWD_PATHS = ["/usr/sbin/unix_chkpwd", "/sbin/unix_chkpwd", "/usr/bin/unix_chkpwd", "/run/wrappers/bin/unix_chkpwd"];
export const FIELD_BOX = { x: 0.08, y: 0.44, width: 0.84, height: 0.15 };
export const CODE_BOX = { x: 241, y: 259, width: 188, height: 188 };
export const OWNER_CHECK = /\[sync\] device owner check[^\n]*/g;
export const ENGINE_ANSWER = /the engine answered (\w+)/;
export const LOST_ANSWER = /\[sync\] device owner check refused by the engine on Linux: ac_sync_owner_confirm: no reply$/;
export const FIX_MARKER = "Ardia reauth: couldn't hold the profile";
export const HOLD_MS = 20_000;
export const STEPS = ["cancel", "wrong-password", "login-password"];
export const GAP_ISSUE = "https://github.com/ardia-browser/ardia/issues/13236";
const WAIT_MS = 30_000;

export function parseArgs(argv) {
  const options = { app: null, pkg: null, out: null, noSandbox: false, record: false, allowLostAnswer: false };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      if (argv[i + 1] === undefined || argv[i + 1].startsWith("--")) throw new Error(`${flag} needs a value`);
      return resolve(argv[++i]);
    };
    if (flag === "--app") options.app = value();
    else if (flag === "--package") options.pkg = value();
    else if (flag === "--out") options.out = value();
    else if (flag === "--no-sandbox") options.noSandbox = true;
    else if (flag === "--record") options.record = true;
    else if (flag === "--allow-lost-answer") options.allowLostAnswer = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (Boolean(options.app) === Boolean(options.pkg)) throw new Error("pass exactly one of --app and --package");
  if (!options.out) throw new Error("--out is required");
  return options;
}

export function launchPlan({ launcher, args, scratch, dataDir, marker, base = process.env }) {
  const env = { ...base, HOME: join(scratch, "home"), XDG_RUNTIME_DIR: join(scratch, "runtime"), XDG_SESSION_TYPE: "x11", DBUS_SYSTEM_BUS_ADDRESS: `unix:path=${join(scratch, "no-system-bus")}`, ARDIA_DATA_DIR: dataDir, ARDIA_TEST_INPUT: "1", RUST_LOG: "info", [RUN_MARKER]: marker };
  for (const name of ["ARDIA_BACKGROUND", "ARDIA_LOG", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS", "GNOME_KEYRING_CONTROL", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", LOGIN_PASSWORD_ENV]) delete env[name];
  return { command: "xvfb-run", args: [...XVFB_ARGS, KEYRING_SESSION, launcher, ...args], env };
}

export function askedAgain({ answers, answered, dialog, window }) {
  return () => {
    if (answers().length > answered) return "answered";
    const found = dialog();
    return found?.id && found.id !== window.id ? found : null;
  };
}

export function questionDropped({ checks, answers, answered }) {
  return LOST_ANSWER.test(checks.at(-2) ?? "") && ENGINE_ANSWER.exec(checks.at(-1) ?? "")?.[1] === "Denied" && answers.length === answered + 1 && answers.every((answer) => answer === "Denied");
}

export function droppedError(label, { asked, codeShown }) {
  if (codeShown) return new Error(`${label}: the engine dropped the question, but the code was drawn`);
  if (!asked) return new Error(`${label}: the engine dropped the question and "${CONFIRM_TITLE}" never asked again`);
  return Object.assign(new Error(`${label}: the engine dropped the question without answering it, and the app refused`), { dropped: true });
}

export async function sawSecondDialog(secondDialog, wait) {
  return secondDialog ? Boolean(await wait(secondDialog)) : false;
}

export function missingSteps(results) {
  return STEPS.filter((step) => !results.some((line) => /^(PASS|GAP|SKIP) +(\S+):/.exec(line)?.[2] === step && (step === "login-password" || !line.startsWith("SKIP"))));
}

export function engineHasFix(runtime, chunk = 1 << 24) {
  const binary = existsSync(join(runtime, PACKAGED_BROWSER)) ? PACKAGED_BROWSER : BUILT_BROWSER;
  const fd = openSync(join(runtime, binary), "r");
  try {
    const kept = FIX_MARKER.length - 1;
    const bytes = Buffer.alloc(chunk + kept);
    for (let held = 0; ; ) {
      const read = readSync(fd, bytes, held, chunk, null);
      if (!read) return false;
      const end = held + read;
      if (bytes.subarray(0, end).includes(FIX_MARKER)) return true;
      held = Math.min(kept, end);
      bytes.copy(bytes, 0, end - held, end);
    }
  } finally {
    closeSync(fd);
  }
}

export function gapAllowed({ allowLostAnswer }, runtime) {
  return allowLostAnswer && !engineHasFix(runtime);
}

export function gapLine(error, allowed) {
  return allowed && error.dropped === true ? `GAP   ${error.message}. Known bug: ${GAP_ISSUE}` : null;
}

export function report(results) {
  const gaps = results.filter((line) => line.startsWith("GAP"));
  const known = gaps.length ? [`> **Known bug hit, not a pass:** [#13236](${GAP_ISSUE}). The engine dropped "${CONFIRM_TITLE}" while it was open.`, ""] : [];
  return {
    summary: ["### Linux reauth check (no polkit)", ...known, "```", ...results, "```", ""].join("\n"),
    annotations: gaps.map((line) => `::warning title=Known bug #13236 in the Linux reauth check::${line}`),
    json: { ok: !results.some((line) => line.startsWith("FAIL")), gaps: gaps.length, results },
  };
}

export function viewableWindow(xwininfo) {
  if (!/Map State: IsViewable/.test(xwininfo)) return null;
  const field = (label) => Number(new RegExp(`${label}:\\s+(-?\\d+)`).exec(xwininfo)?.[1]);
  return { id: /Window id: (0x[0-9a-f]+)/.exec(xwininfo)?.[1], x: field("Absolute upper-left X"), y: field("Absolute upper-left Y"), width: field("Width"), height: field("Height") };
}

export function settingsOrigin(tree) {
  const match = /\("ardia-settings" "ardia-settings"\)\s+\d+x\d+\+-?\d+\+-?\d+\s+\+(-?\d+)\+(-?\d+)/.exec(tree);
  return match ? { x: Number(match[1]), y: Number(match[2]) } : null;
}

export function codeDrawn({ width, pixels }, origin) {
  let bright = 0;
  let dark = 0;
  for (let y = origin.y + CODE_BOX.y; y < origin.y + CODE_BOX.y + CODE_BOX.height; y += 1) {
    for (let x = origin.x + CODE_BOX.x; x < origin.x + CODE_BOX.x + CODE_BOX.width; x += 1) {
      const channels = pixels.subarray((y * width + x) * 3, (y * width + x) * 3 + 3);
      if (channels.every((value) => value > 200)) bright += 1;
      if (channels.every((value) => value < 60)) dark += 1;
    }
  }
  const area = CODE_BOX.width * CODE_BOX.height;
  return bright / area > 0.15 && dark / area > 0.15;
}

export function fieldChanges(before, after, window) {
  let changed = 0;
  const left = window.x + Math.round(window.width * FIELD_BOX.x);
  const top = window.y + Math.round(window.height * FIELD_BOX.y);
  for (let y = top; y < top + Math.round(window.height * FIELD_BOX.height); y += 1) {
    for (let x = left; x < left + Math.round(window.width * FIELD_BOX.width); x += 1) {
      const at = (y * before.width + x) * 3;
      if ([0, 1, 2].some((channel) => Math.abs(before.pixels[at + channel] - after.pixels[at + channel]) > 40)) changed += 1;
    }
  }
  return changed;
}

export function noWindow(newChecks) {
  return newChecks.length
    ? `Show Code opened no "${CONFIRM_TITLE}" window: the owner check answered without asking (${newChecks.join(" | ")})`
    : `Show Code opened no "${CONFIRM_TITLE}" window and started no owner check: the click missed (see the capture)`;
}

function xwininfo(display, args) {
  const env = { ...process.env, DISPLAY: display.DISPLAY, ...(display.XAUTHORITY ? { XAUTHORITY: display.XAUTHORITY } : {}) };
  const res = spawnSync("xwininfo", args, { encoding: "utf8", env, timeout: 20_000 });
  if (res.error) throw new Error(`xwininfo didn't run: ${res.error.message}`);
  return res.stdout;
}

async function until(deadline, probe, alive) {
  for (;;) {
    alive();
    const found = await probe();
    if (found || Date.now() > deadline) return found;
    await sleep(250);
  }
}

export async function runCheck(options, env = process.env) {
  mkdirSync(options.out, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), "ardia-reauth-"));
  const results = [];
  const login = env[LOGIN_PASSWORD_ENV] ?? "";
  delete process.env[LOGIN_PASSWORD_ENV];
  let family = null;
  let client = null;
  let output = "";
  let launches = 0;
  let shots = 0;
  let finished = null;
  const recording = recordingSlot(results);
  const stop = async () => {
    await recording.settle(false);
    client?.close();
    client = null;
    await family?.stop();
    family = null;
    if (launches) writeFileSync(join(options.out, `ardia-${launches}.log`), output, "utf8");
  };
  const finish = () => (finished ??= (async () => {
    await stop();
    rmSync(scratch, { recursive: true, force: true });
    const { summary, annotations, json } = report(results);
    writeFileSync(join(options.out, "reauth-check.md"), summary, "utf8");
    writeFileSync(join(options.out, "results.json"), JSON.stringify(json, null, 2) + "\n", "utf8");
    for (const line of [...results, ...(process.env.GITHUB_ACTIONS ? annotations : [])]) console.log(line);
  })());
  const terminated = (signal) => {
    results.push(`FAIL  stopped by ${signal}`);
    finish().finally(() => process.exit(signal === "SIGINT" ? 130 : 143));
  };
  process.once("SIGTERM", terminated);
  process.once("SIGINT", terminated);
  try {
    if (login && !/^[a-z0-9]{8,64}$/.test(login)) throw new Error(`${LOGIN_PASSWORD_ENV} must be 8 to 64 lowercase letters and digits, typed key by key`);
    if (!CHKPWD_PATHS.some((path) => existsSync(path))) throw new Error(`no unix_chkpwd at ${CHKPWD_PATHS.join(", ")}, so Ardia has no login-password dialog to test`);
    const layout = options.pkg ? unpackPackage(options.pkg, scratch) : resolveAppLayout(options.app);
    checkLayout(layout);
    const allowGap = gapAllowed(options, layout.runtime);
    const outlivesPages = engineHasFix(layout.runtime);
    const args = ["--no-onboarding", "--ozone-platform=x11", ...(options.noSandbox ? ["--no-sandbox"] : [])];

    const launch = async () => {
      await stop();
      launches += 1;
      output = "";
      const dir = join(scratch, `launch-${launches}`);
      const dataDir = join(dir, "data");
      mkdirSync(dataDir, { recursive: true, mode: 0o700 });
      seedSession(dataDir);
      const marker = randomUUID();
      const plan = launchPlan({ launcher: layout.launcher, args, scratch: dir, dataDir, marker, base: env });
      for (const path of [plan.env.HOME, plan.env.XDG_RUNTIME_DIR]) mkdirSync(path, { mode: 0o700 });
      const proc = spawn(plan.command, plan.args, { cwd: layout.runtime, env: plan.env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
      family = watchProcessFamily(proc.pid, { marker });
      let exited = null;
      proc.on("exit", (code, signal) => (exited = `code=${code}, signal=${signal}`));
      proc.on("error", (error) => (exited = `${plan.command} didn't start: ${error.message}`));
      for (const stream of [proc.stdout, proc.stderr]) stream.on("data", (chunk) => (output += chunk));
      const alive = () => {
        if (exited) throw new Error(`Ardia exited (${exited})`);
      };
      let id = 0;
      const call = (method, params = {}) => client.request(++id, method, params);
      const starting = (method, params) => call(method, params).catch((error) => (isTransientStartupTimeout(error) ? null : Promise.reject(error)));
      client = await until(Date.now() + 90_000, () => tryConnectUnix(join(dataDir, SOCKET_NAME)).catch(() => null), alive);
      if (!client) throw new Error(`Ardia opened no ${SOCKET_NAME} within 90 s`);
      const hello = await until(Date.now() + WAIT_MS, () => starting("hello", { protocol: CONTROL_PROTOCOL }), alive);
      if (!hello || !(await until(Date.now() + WAIT_MS, async () => statusReady(await starting("status")), alive))) throw new Error("Ardia answered no hello or started no window");
      const display = xDisplayOf(markedEnvirons(marker), { DISPLAY: env.DISPLAY, XAUTHORITY: env.XAUTHORITY });
      if (!display) throw new Error("found no X display for Ardia");
      results.push(`PASS  launch ${launches}: Ardia ${hello.version} (${layout.format}) started with the system bus unreachable`);

      if (options.record) {
        const file = join(options.out, `reauth-${launches}.mp4`);
        const recorderEnv = { ...process.env, DISPLAY: display.DISPLAY, ...(display.XAUTHORITY ? { XAUTHORITY: display.XAUTHORITY } : {}) };
        await startRecorder({ ...recorderCommand({ display: display.DISPLAY, size: XVFB_SCREEN, file }), env: recorderEnv, file, log: join(options.out, `recorder-${launches}.log`), onSpawn: recording.hold })
          .catch((error) => results.push(`INFO  ${error.message}`));
      }
      const capture = (label) => {
        const image = captureX11Frame(display, join(scratch, "frame.ppm"));
        writeFileSync(join(options.out, `${String(++shots).padStart(2, "0")}-${label}.png`), encodePng(image));
        return image;
      };
      const click = ([x, y]) => call("input", { window: "settings", actions: [{ type: "click", x, y }] });
      const dialog = () => viewableWindow(xwininfo(display, ["-name", CONFIRM_TITLE]));
      const checks = () => output.match(OWNER_CHECK) ?? [];
      const answers = () => checks().map((line) => ENGINE_ANSWER.exec(line)?.[1]).filter(Boolean);
      const type = (text) => [...text].forEach((key) => keysX11(display, key));
      const drawn = (label) => {
        const origin = settingsOrigin(xwininfo(display, ["-root", "-tree"]));
        if (!origin) throw new Error("the Settings window is gone");
        return codeDrawn(capture(label), origin);
      };

      await call("open_url", { url: "ardia://settings/general" });
      if (!(await until(Date.now() + WAIT_MS, () => settingsOrigin(xwininfo(display, ["-root", "-tree"])), alive))) throw new Error("Settings didn't open");
      await sleep(1000);
      await click(SETTINGS_SPOTS.search);
      await call("input", { window: "settings", actions: [{ type: "text", text: "sync" }] });
      await sleep(600);
      await click(SETTINGS_SPOTS.firstResult);
      await sleep(1200);
      capture("sync-row");
      await click(SETTINGS_SPOTS.turnOn);
      if (!(await until(Date.now() + WAIT_MS, async () => (await call("sync.status")).enabled === true, alive))) throw new Error("Turn On didn't turn Sync on (see the sync-row capture)");
      results.push("PASS  Settings › General › Sync turned Sync on");
      await sleep(800);
      await click(SETTINGS_SPOTS.kitClose);
      await sleep(800);
      await click(SETTINGS_SPOTS.connect);
      await sleep(1200);

      const ask = async (label) => {
        const before = checks().length;
        const answered = answers().length;
        await click(SETTINGS_SPOTS.showCode);
        const window = await until(Date.now() + WAIT_MS, () => dialog() ?? (checks().length > before ? "answered" : null), alive);
        capture(`${label}-asked`);
        if (!window || window === "answered") throw new Error(noWindow(checks().slice(before)));
        clickX11(display, { x: window.x + Math.round(window.width / 2), y: window.y + Math.round(window.height * 0.55) }, 1);
        return { answered, window };
      };
      const failIfDropped = async (answered, label, secondDialog) => {
        if (!questionDropped({ checks: checks(), answers: answers(), answered })) return;
        const asked = await sawSecondDialog(secondDialog, (probe) => until(Date.now() + WAIT_MS, probe, alive));
        const left = dialog();
        if (left) {
          clickX11(display, { x: left.x + Math.round(left.width / 2), y: left.y + Math.round(left.height * 0.55) }, 1);
          keysX11(display, "Escape");
          if (!(await until(Date.now() + WAIT_MS, () => !dialog(), alive))) throw new Error(`${label}: "${CONFIRM_TITLE}" stayed open over the code`);
        }
        const codeShown = await until(Date.now() + 600, () => drawn(`${label}-dropped`), alive);
        throw droppedError(label, { asked, codeShown });
      };
      const settle = async (answered, label, want, secondDialog) => {
        if (!(await until(Date.now() + WAIT_MS, () => !dialog() && answers().length > answered, alive))) throw new Error(`${label}: "${CONFIRM_TITLE}" stayed open or the app logged no answer`);
        await failIfDropped(answered, label, secondDialog);
        const answer = answers()[answered];
        const code = await until(Date.now() + (want === "Granted" ? WAIT_MS : 600), () => drawn(`${label}-after`), alive);
        if (answer !== want || code !== (want === "Granted")) throw new Error(`${label}: the engine answered ${answer} and the code was ${code ? "" : "not "}drawn`);
      };
      const outlivePages = async (answered, label, window) => {
        if (!outlivesPages) return "";
        const started = Date.now();
        await until(started + HOLD_MS, () => answers().length > answered, alive);
        const held = Math.round((Date.now() - started) / 1000);
        if (answers().length > answered) throw new Error(`${label}: nobody answered the open question, but after ${held} s the engine answered ${answers()[answered]}`);
        if (dialog()?.id !== window.id) throw new Error(`${label}: the open question closed by itself within ${held} s`);
        clickX11(display, { x: window.x + Math.round(window.width / 2), y: window.y + Math.round(window.height * 0.55) }, 1);
        return `; the question stayed open and unanswered for ${held} s first`;
      };
      return { display, alive, call, capture, dialog, answers, type, ask, settle, failIfDropped, outlivePages };
    };
    const quitUnlessGap = async (step) => {
      try {
        await step();
      } catch (error) {
        const gap = gapLine(error, allowGap);
        if (!gap) throw error;
        results.push(gap);
        return;
      }
      if (options.record) await sleep(2000);
      await call("quit");
    };

    let { display, alive, call, capture, dialog, answers, type, ask, settle, failIfDropped, outlivePages } = await launch();
    await quitUnlessGap(async () => {
      let { answered, window } = await ask("cancel");
      clickX11(display, { x: window.x + Math.round(window.width * CANCEL_AT.x), y: window.y + Math.round(window.height * CANCEL_AT.y) }, 1);
      await settle(answered, "cancel", "Denied");
      results.push(`PASS  cancel: "${CONFIRM_TITLE}" opened; its Cancel button closed it, the engine answered Denied, no code drawn`);

      ({ answered, window } = await ask("wrong-password"));
      const empty = captureX11Frame(display, join(scratch, "frame.ppm"));
      type(`wrong${randomBytes(6).toString("hex")}`);
      await sleep(500);
      const typed = fieldChanges(empty, capture("wrong-password-typed"), window);
      if (typed < 200) throw new Error(`wrong-password: the typed password never reached the field (${typed} pixels changed)`);
      keysX11(display, "Return");
      const again = await until(Date.now() + WAIT_MS, askedAgain({ answers, answered, dialog, window }), alive);
      capture("wrong-password-checked");
      if (again === "answered") await failIfDropped(answered, "wrong-password", () => {
        const found = dialog();
        return found?.id && found.id !== window.id;
      });
      if (!again || again === "answered") throw new Error(`wrong-password: "${CONFIRM_TITLE}" didn't ask again (the engine answered ${answers()[answered] ?? "nothing"})`);
      const outlived = await outlivePages(answered, "wrong-password", again);
      clickX11(display, { x: again.x + Math.round(again.width / 2), y: again.y + Math.round(again.height * 0.55) }, 1);
      keysX11(display, "Escape");
      await settle(answered, "wrong-password", "Denied", () => again);
      results.push(`PASS  wrong-password: typing drew ${typed} pixels in the field, Enter made the window ask again, Escape then answered Denied, no code drawn${outlived}`);
    });

    if (login) {
      ({ display, call, type, ask, settle, outlivePages } = await launch());
      await quitUnlessGap(async () => {
        const { answered, window } = await ask("login-password");
        const outlived = await outlivePages(answered, "login-password", window);
        type(login);
        keysX11(display, "Return");
        await settle(answered, "login-password", "Granted");
        results.push(`PASS  login-password: the window closed, the engine answered Granted and the code was drawn${outlived}`);
      });
    } else {
      results.push(`SKIP  login-password: ${LOGIN_PASSWORD_ENV} is not set`);
    }
    const missing = missingSteps(results);
    if (missing.length) throw new Error(`incomplete: no result for ${missing.join(", ")}`);
    return results;
  } catch (error) {
    results.push(`FAIL  ${error.message}`);
    throw error;
  } finally {
    process.off("SIGTERM", terminated);
    process.off("SIGINT", terminated);
    await finish();
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    const help = process.argv.includes("--help") || process.argv.includes("-h");
    console[help ? "log" : "error"](help ? USAGE : `reauth-check.mjs: ${error.message}\n\n${USAGE}`);
    process.exit(help ? 0 : 64);
  }
  await runCheck(options).catch((error) => {
    console.error(`reauth-check.mjs: ${error.message}`);
    process.exit(1);
  });
}
