#!/usr/bin/env node
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { GpuiControl, gpuiSeedSession, writeGpuiAccess } from "./benchmarks/desktop/gpui-driver.mjs";
import { devtools, freePort, launch } from "./lib/instance.mjs";
import { openPage } from "./verify-packaged-features.mjs";

const USAGE = `usage: node scripts/password-edit-check.mjs <Ardia.app | Linux package folder> [--steps edit,offer] [--out DIR] [--record]

Edits a saved password in Settings the way a person does and proves the edit took, on a scratch copy with made-up
logins and a local page (#10696):
  edit    the entry shows the old password and a fresh login form gets it; after Edit, a new password and Save, the
          reopened entry shows the new one and a fresh login form gets that
  offer   signing in with a changed password over the filled-in one makes Ardia offer to update the saved login.
          Linux and Windows never show Ardia's password prompts (#13139), so it runs by default only on a Mac
Controls are found by their accessibility names and used through the control socket's input. On a Mac it runs only in a
GitHub-hosted job, never on someone's computer, on a hidden copy with the mock keychain, whose engine grants the unlock.
Sign that copy ad hoc: a release build ignores the test unlock. Without the Accessibility permission it changes nothing,
checks what it can without Settings and reports the edit as NOT TESTED. On Linux an unlock is refused in a hidden copy, so
it runs under Xvfb and types ARDIA_LOGIN_PASSWORD, the login password of a throwaway user, into "Confirm It's You"; it
needs xvfb, x11-utils, gnome-keyring, at-spi2-core, python3-gi and gir1.2-atspi-2.0. Never set
it for a real account. No password or username is printed. --out keeps a picture of the screen where a step failed on
Linux, unless a password is showing. --record adds edit.mp4 there on Linux: the edit and the sign-in after it, with the
password fields hidden; it needs ffmpeg.
Exits 0 when everything passed, 1 when something failed, 2 when something wasn't tested.`;

const WAIT_MS = 30_000;
const MAC = process.platform === "darwin";
const SELECT_ALL = MAC ? "cmd-a" : "ctrl-a";
const FORM = `<!doctype html><title>Sign in</title><form action="/login" method="post">
  <input name="username" autocomplete="username" required>
  <input name="password" type="password" autocomplete="current-password" required>
  <button>Sign in</button></form>`;

export function parseArgs(argv, platform = process.platform) {
  const options = { app: null, steps: platform === "darwin" ? ["edit", "offer"] : ["edit"], out: null, record: false };
  for (let i = 0; i < argv.length; i += 1) {
    const value = () => {
      if (!argv[i + 1] || argv[i + 1].startsWith("--")) throw new Error(`${argv[i]} needs a value`);
      return argv[(i += 1)];
    };
    if (argv[i] === "--steps") options.steps = value().split(",");
    else if (argv[i] === "--out") options.out = resolve(value());
    else if (argv[i] === "--record") options.record = true;
    else if (argv[i].startsWith("--") || options.app) throw new Error(`unknown argument ${argv[i]}`);
    else options.app = resolve(argv[i]);
  }
  if (!options.app) throw new Error("pass the app to check");
  if (!options.steps.length || options.steps.some((step) => !["edit", "offer"].includes(step))) throw new Error("--steps takes edit, offer or both");
  if (options.record && !options.out) throw new Error("--record needs --out");
  return options;
}

export function macRefusal(env, signature) {
  if (env.GITHUB_ACTIONS !== "true" || env.RUNNER_ENVIRONMENT !== "github-hosted") return "on a Mac this runs only in a GitHub-hosted job, never on someone's computer";
  if (!/^Signature=adhoc$/m.test(signature)) return "sign the copy ad hoc first (codesign --force --deep -s - <Ardia.app>): a release build ignores the test unlock";
  return null;
}

export function scrubber(secrets) {
  const hidden = secrets.filter(Boolean).sort((a, b) => b.length - a.length);
  return (text) => hidden.reduce((left, secret) => left.replaceAll(secret, "[hidden]"), String(text));
}

export function whichPassword(sent, known) {
  if (!sent) return "no password";
  const name = Object.keys(known).find((one) => known[one] === sent);
  return name ? `the ${name} password` : "something else";
}

export function controlsIn(tree) {
  const settings = (tree.windows ?? []).filter((window) => /settings/i.test(window.title));
  return settings.flatMap((window) => window.nodes).filter((node) => node.w > 0 && node.h > 0)
    .map(({ role, title, label, value, x, y, w, h }) => ({ role, name: label || title || "", value: value ?? "", x: x + w / 2, y: y + h / 2 }));
}

const isField = ({ role }) => /text|entry|field|password/i.test(role);

async function until(what, read, { timeoutMs = WAIT_MS, everyMs = 250, between = () => {} } = {}) {
  for (const end = Date.now() + timeoutMs; ; await sleep(everyMs)) {
    await between();
    const found = await read();
    if (found) return found;
    if (Date.now() > end) throw new Error(`${what} within ${timeoutMs / 1000} s`);
  }
}

function sessionFor(url) {
  const session = gpuiSeedSession(url, { appearance: "light", warnBeforeQuitting: false });
  session.profiles.default.passwordManager = "ardia";
  return session;
}

async function openOnMac(app, url) {
  const refusal = macRefusal(process.env, spawnSync("codesign", ["-dvvv", app], { encoding: "utf8" }).stderr ?? "");
  if (refusal) throw new Error(refusal);
  const data = mkdtempSync(join(homedir(), ".pe-"));
  const probe = join(data, "probe");
  let instance;
  let control;
  let unreadable;
  const close = async () => {
    control?.close();
    if (instance) await instance.quit().catch(() => instance.kill());
    rmSync(data, { recursive: true, force: true });
  };
  try {
    execFileSync("swiftc", ["-O", "-parse-as-library", fileURLToPath(new URL("./lib/gpui-ux-probe.swift", import.meta.url)), "-o", probe], { timeout: 120_000, stdio: "ignore" });
    const allowed = spawnSync(probe, ["ax", String(process.pid)], { encoding: "utf8", timeout: 20_000 });
    if (allowed.status !== 0) unreadable = allowed.stderr.trim().split("\n").at(-1);
    writeGpuiAccess(data);
    instance = await launch(app, { data, js: "none", ready: false, onboarded: true, session: sessionFor(url), test: { reauth: "granted" }, env: { ARDIA_BACKGROUND: "1", ARDIA_TEST_INPUT: "1" }, args: ["--use-mock-keychain"] });
    control = await GpuiControl.open(data);
  } catch (error) {
    await close();
    throw error;
  }
  const tree = () => {
    const read = spawnSync(probe, ["ax", String(instance.pid)], { encoding: "utf8", timeout: 20_000, maxBuffer: 1 << 26 });
    if (read.status !== 0) throw new Error(`the accessibility probe failed: ${read.stderr.trim().split("\n").at(-1)}`);
    return JSON.parse(read.stdout);
  };
  return { control, port: instance.port, tree, unreadable, unlock: () => {}, picture: () => {}, record: () => () => {}, close };
}

async function openOnLinux(app, url) {
  const { RUN_MARKER, SOCKET_NAME, XVFB_SCREEN, captureX11Frame, clickX11, encodePng, finishRecording, keysX11, markedEnvirons, recorderCommand, resolveAppLayout, startRecorder, watchProcessFamily, xDisplayOf } = await import("./linux/smoke-gpui.mjs");
  const { CHKPWD_PATHS, CONFIRM_TITLE, LOGIN_PASSWORD_ENV, launchPlan, viewableWindow } = await import("./linux/reauth-check.mjs");
  const login = process.env[LOGIN_PASSWORD_ENV] ?? "";
  if (!/^[a-z0-9]{8,64}$/.test(login)) throw new Error(`set ${LOGIN_PASSWORD_ENV} to the login password of a throwaway user, 8 to 64 lowercase letters and digits`);
  if (!CHKPWD_PATHS.some((path) => existsSync(path))) throw new Error("no unix_chkpwd here, so Ardia can't check a login password");
  const scratch = mkdtempSync(join(tmpdir(), "pe-"));
  const data = join(scratch, "data");
  const marker = randomUUID();
  const port = await freePort();
  let family;
  let control;
  let exited = null;
  const close = async () => {
    await control?.call("quit", undefined, 5000);
    control?.close();
    await family?.stop();
    rmSync(scratch, { recursive: true, force: true });
  };
  try {
    const layout = resolveAppLayout(app);
    mkdirSync(data, { mode: 0o700 });
    writeFileSync(join(data, "session.json"), JSON.stringify(sessionFor(url)));
    writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
    const args = ["--no-onboarding", "--ozone-platform=x11", "--no-sandbox", `--remote-debugging-port=${port}`];
    const plan = launchPlan({ launcher: layout.launcher, args, scratch, dataDir: data, marker });
    for (const path of [plan.env.HOME, plan.env.XDG_RUNTIME_DIR]) mkdirSync(path, { mode: 0o700 });
    const child = spawn(plan.command, plan.args, { cwd: layout.runtime, env: plan.env, detached: true, stdio: "ignore" });
    family = watchProcessFamily(child.pid, { marker });
    child.on("exit", (code, signal) => (exited = `code ${code}, signal ${signal}`));
    child.on("error", (error) => (exited = error.message));
    await until(`Ardia opened no ${SOCKET_NAME}`, () => existsSync(join(data, SOCKET_NAME)), {
      timeoutMs: 90_000, between: () => { if (exited) throw new Error(`Ardia exited (${exited})`); },
    });
    control = await GpuiControl.open(data, { alive: () => !exited });
    const environs = markedEnvirons(marker);
    const display = xDisplayOf(environs, {});
    const bus = environs.map((environ) => /(?:^|\0)DBUS_SESSION_BUS_ADDRESS=([^\0]+)/.exec(environ)?.[1]).find(Boolean);
    if (!display || !bus) throw new Error("found no display or session bus for Ardia");
    const env = { ...process.env, DISPLAY: display.DISPLAY, ...(display.XAUTHORITY ? { XAUTHORITY: display.XAUTHORITY } : {}), DBUS_SESSION_BUS_ADDRESS: bus };
    const reader = fileURLToPath(new URL("./linux/a11y_tree.py", import.meta.url));
    const tree = (...args) => {
      const read = spawnSync("/usr/bin/python3", [reader, ...args], { env, encoding: "utf8", timeout: 60_000, maxBuffer: 1 << 26 });
      if (read.status !== 0) throw new Error(`a11y_tree.py failed: ${(read.stderr ?? "").trim().split("\n").at(-1)}`);
      return JSON.parse(read.stdout);
    };
    tree("--enable");
    const asked = new Set();
    const unlock = async () => {
      const found = viewableWindow(spawnSync("xwininfo", ["-name", CONFIRM_TITLE], { env, encoding: "utf8", timeout: 20_000 }).stdout ?? "");
      if (!found?.id || asked.has(found.id)) return;
      if (asked.size > 5) throw new Error(`"${CONFIRM_TITLE}" keeps asking`);
      asked.add(found.id);
      clickX11(display, { x: found.x + Math.round(found.width / 2), y: found.y + Math.round(found.height * 0.55) }, 1);
      for (const key of login) keysX11(display, key);
      keysX11(display, "Return");
    };
    const picture = (file) => writeFileSync(file, encodePng(captureX11Frame(display, join(scratch, "frame.ppm"))));
    const record = async (file) => {
      const recording = await startRecorder({ ...recorderCommand({ display: display.DISPLAY, size: XVFB_SCREEN, file }), env, file, log: join(scratch, "recorder.log") });
      return () => finishRecording(recording, { strict: true });
    };
    return { control, port, tree, unlock, picture, record, close };
  } catch (error) {
    await close();
    throw error;
  }
}

function loginSite(known) {
  const sent = [];
  const site = { sent, accepts: "old" };
  const server = createServer((req, res) => {
    if (req.method === "POST" && req.url === "/login") {
      let body = "";
      req.on("data", (chunk) => (body += chunk));
      req.on("end", () => {
        const fields = new URLSearchParams(body);
        const password = fields.get("password");
        sent.push({ user: fields.get("username") === known.username, password: whichPassword(password, known.passwords) });
        res.writeHead(303, { location: password === known.passwords[site.accepts] ? "/done" : "/wrong" }).end();
      });
      return;
    }
    const says = { "/done": "Signed in", "/wrong": "Wrong password" }[req.url];
    const page = says ? `<title>${says}</title><h1>${says}</h1>` : req.url.startsWith("/form") ? FORM : null;
    if (!page) return void res.writeHead(404).end();
    res.setHeader("Content-Type", "text/html");
    res.setHeader("Cache-Control", "no-store");
    res.end(page);
  });
  return new Promise((ready) => server.listen(0, "127.0.0.1", () => ready(Object.assign(site, { server, origin: `http://127.0.0.1:${server.address().port}` }))));
}

async function saveLogin(port, origin, { username, passwords }) {
  const page = await openPage(port, Date.now() + 60_000);
  try {
    await page.navigate("chrome://password-manager/passwords");
    await until("Chromium's password page didn't load", () => page.evaluate('typeof globalThis.chrome?.passwordsPrivate?.addPassword === "function"').catch(() => false));
    const login = JSON.stringify({ url: `${origin}/form`, username, password: passwords.old, note: "", useAccountStore: false });
    const saved = await page.evaluate(`chrome.passwordsPrivate.addPassword(${login}).then(() => true, () => false)`).catch(() => false);
    if (!saved) throw new Error("Chromium's password page didn't take the login");
  } finally {
    await page.close();
  }
}

function settingsOf(app) {
  const controls = () => controlsIn(app.tree());
  const find = (what, test) => until(`Settings showed no ${what}`, () => controls().find(test), { between: app.unlock }).catch((error) => {
    const names = [...new Set(controls().map((node) => node.name).filter(Boolean))].slice(0, 60);
    throw new Error(`${error.message}; it shows ${names.length ? names.join(" | ") : "no named controls"}`);
  });
  const named = (name) => find(`"${name}"`, (node) => node.name === name);
  const send = (...actions) => app.control.must("input", { window: "settings", actions });
  const click = async (node) => {
    await send({ type: "click", x: node.x, y: node.y });
    await sleep(400);
  };
  const press = async (name) => click(await named(name));
  const field = (name) => find(`${name} field`, (node) => node.name === name && isField(node));
  const gone = (name) => until(`"${name}" stayed open`, () => !controls().some((node) => node.name === name), { between: app.unlock });
  return { controls, find, named, send, click, press, field, gone };
}

async function openEntry(app, settings, host) {
  await app.control.must("open_url", { url: "ardia://settings/passwords" });
  const isRow = (node) => node.name.startsWith(host) && !isField(node);
  const first = await settings.find("saved login or Unlock button", (node) => node.name === "Unlock" || isRow(node));
  if (first.name === "Unlock") await settings.click(first);
  await settings.click(await settings.find("saved login", isRow));
  await settings.named("Done");
}

async function shownPassword(app, settings, host, known, showing) {
  await openEntry(app, settings, host);
  showing(true);
  await settings.press("Show Password");
  await settings.named("Hide Password");
  await settings.press("Edit");
  const field = await settings.field("Password");
  const which = whichPassword(field.value, known.passwords);
  await settings.press("Cancel");
  await settings.press("Done");
  await settings.gone("Done");
  showing(false);
  return which;
}

async function editPassword(app, settings, host, password) {
  await openEntry(app, settings, host);
  await settings.press("Edit");
  await settings.click(await settings.field("Password"));
  await settings.send({ type: "key", key: SELECT_ALL }, { type: "text", text: password });
  await sleep(400);
  await settings.press("Save");
  await settings.gone("Save");
}

async function freshForm(app, origin) {
  const url = `${origin}/form?${randomBytes(4).toString("hex")}`;
  await app.control.must("new_tab", { url });
  const target = await until("the login page didn't open", async () =>
    (await (await fetch(`http://127.0.0.1:${app.port}/json/list`)).json()).find((one) => one.type === "page" && one.url === url));
  const page = await devtools(target, { name: "the login page" });
  await until("the login page didn't load", () => page.eval('document.readyState === "complete"'));
  const click = async (selector) => {
    const at = await page.eval(`(() => { const box = document.querySelector("${selector}").getBoundingClientRect(); return { x: box.x + box.width / 2, y: box.y + box.height / 2 }; })()`);
    for (const type of ["mousePressed", "mouseReleased"]) await page.send("Input.dispatchMouseEvent", { type, ...at, button: "left", clickCount: 1 });
  };
  await until("the login form wasn't filled in", () => page.eval('document.querySelector("[name=password]").matches(":autofill")'), { between: app.unlock });
  return { page, click };
}

async function submit({ page, click }, sent) {
  const before = sent.length;
  await click("button");
  await until("the login form didn't reach the server", () => sent.length > before);
  page.close();
  return sent.at(-1);
}

async function filledPassword(app, origin, sent) {
  const got = await submit(await freshForm(app, origin), sent);
  return got.user ? got.password : `${got.password}, with another username`;
}

async function withoutSettings(app, { origin, sent }, known, { note, untested }) {
  const listed = (await app.control.must("passwords.list")).some((login) => login.origin === origin && login.username === known.username);
  note(listed, `edit: the saved login is ${listed ? "" : "not "}listed`);
  const filled = await filledPassword(app, origin, sent);
  note(filled === "the old password", `edit: a fresh login form gets ${filled}`);
  untested(`edit: Settings can't be read or used here (${app.unreadable}), so no password was edited and none was read back`);
}

async function editStep(app, site, known, { note, untested, showing, video }) {
  const { origin, sent } = site;
  if (app.unreadable) return withoutSettings(app, site, known, { note, untested });
  const host = origin.replace("http://", "");
  const settings = settingsOf(app);
  const start = await shownPassword(app, settings, host, known, showing);
  if (start !== "the old password") throw new Error(`before the edit the entry shows ${start}, not the old password, so this proves nothing`);
  const filled = await filledPassword(app, origin, sent);
  if (filled !== "the old password") throw new Error(`before the edit a login form gets ${filled}, not the old password, so this proves nothing`);
  note(true, "edit: the entry shows the old password and a fresh login form gets it");
  site.accepts = "new";
  const stop = video ? await app.record(video) : () => {};
  let next;
  try {
    await editPassword(app, settings, host, known.passwords.new);
    note(true, "edit: the new password was typed and Save closed the editor");
    next = await filledPassword(app, origin, sent);
    if (video) await sleep(1500);
  } finally {
    await stop();
  }
  note(next === "the new password", `edit: after it a fresh login form gets ${next}`);
  const after = await shownPassword(app, settings, host, known, showing);
  note(after === "the new password", `edit: the reopened entry shows ${after}`);
}

async function offerStep(app, site, known, { note }) {
  const { origin, sent } = site;
  site.accepts = "changed";
  const form = await freshForm(app, origin);
  await form.click("[name=password]");
  await form.page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "a", code: "KeyA", modifiers: MAC ? 4 : 2, commands: ["selectAll"] });
  await form.page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "a", code: "KeyA", modifiers: MAC ? 4 : 2 });
  await form.page.send("Input.insertText", { text: known.passwords.changed });
  const got = await submit(form, sent);
  if (got.password !== "the changed password") throw new Error(`the site got ${got.password}, not the changed password, so this proves nothing`);
  const offers = async () => (await app.control.must("passwords.prompts")).filter((prompt) => prompt.origin === origin);
  const offer = await until("no offer", async () => (await offers())[0], { timeoutMs: 10_000 }).catch(() => null);
  note(offer?.state === "update", `offer: after signing in with a changed password Ardia offers ${offer ? `to ${offer.state === "update" ? "update" : "save"} it` : "nothing"}`);
}

export async function run(options) {
  const secret = () => randomBytes(8).toString("hex");
  const known = { username: `user${secret()}`, passwords: { old: `old${secret()}`, new: `new${secret()}`, changed: `changed${secret()}` } };
  const scrub = scrubber([known.username, ...Object.values(known.passwords), process.env.ARDIA_LOGIN_PASSWORD]);
  let failed = 0;
  let skipped = 0;
  let showsPassword = false;
  const note = (passed, line) => {
    failed += !passed;
    console.log(scrub(`${passed ? "PASS" : "FAIL"}  ${line}`));
  };
  const untested = (line) => {
    skipped += 1;
    console.log(scrub(`NOT TESTED  ${line}`));
  };
  const site = await loginSite(known);
  let app;
  try {
    if (options.out) mkdirSync(options.out, { recursive: true });
    app = await (MAC ? openOnMac : openOnLinux)(options.app, `${site.origin}/form`);
    if (!app.unreadable) app.tree();
    await saveLogin(app.port, site.origin, known);
    for (const step of options.steps) {
      try {
        const video = options.record ? join(options.out, "edit.mp4") : null;
        await { edit: editStep, offer: offerStep }[step](app, site, known, { note, untested, showing: (now) => (showsPassword = now), video });
      } catch (error) {
        note(false, `${step}: ${error.message}`);
        if (options.out && !showsPassword) app.picture(join(options.out, `failed-${step}.png`));
      }
    }
  } catch (error) {
    note(false, error.message);
  } finally {
    await app?.close();
    site.server.closeAllConnections();
    site.server.close();
  }
  console.log(`RESULT  ${failed ? "failed" : skipped ? "incomplete: the edit was not tested" : "passed"}`);
  return failed ? 1 : skipped ? 2 : 0;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  if (process.argv.includes("--help")) console.log(USAGE);
  else {
    let options;
    try {
      options = parseArgs(process.argv.slice(2));
    } catch (error) {
      console.error(`password-edit-check: ${error.message}\n\n${USAGE}`);
      process.exit(64);
    }
    process.exitCode = await run(options);
  }
}
