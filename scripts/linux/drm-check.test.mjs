import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { CDM_LIBRARY, CDM_MARKER, FETCH_SWITCH, PAGE, installedCdm, parseArgs, runCheck, verdictOf } from "./drm-check.mjs";

function makeTempDir(t) {
  const dir = mkdtempSync(join(tmpdir(), "drm-check-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function fakeApp({ installs = true, plays = true } = {}) {
  return `#!/usr/bin/env node
import { appendFileSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { join } from "node:path";

const dataDir = process.env.ARDIA_DATA_DIR;
const marker = join(dataDir, ${JSON.stringify(CDM_MARKER)});
const cdmAtStart = existsSync(marker);
appendFileSync(process.argv[1] + ".trace", JSON.stringify({ args: process.argv.slice(2), cdmAtStart }) + "\\n");
if (${installs} && process.argv.includes(${JSON.stringify(FETCH_SWITCH)})) {
  setTimeout(() => {
    const folder = join(dataDir, "Chromium/WidevineCdm/4.10.3112.0");
    mkdirSync(join(folder, ${JSON.stringify(CDM_LIBRARY)}, ".."), { recursive: true });
    writeFileSync(join(folder, ${JSON.stringify(CDM_LIBRARY)}), "cdm");
    writeFileSync(marker, JSON.stringify({ Path: folder }));
  }, 300);
}
const tabs = [];
const server = net.createServer((socket) => {
  let buf = "";
  socket.setEncoding("utf8");
  socket.on("data", (chunk) => {
    buf += chunk;
    let nl = buf.indexOf("\\n");
    while (nl >= 0) {
      const req = JSON.parse(buf.slice(0, nl));
      buf = buf.slice(nl + 1);
      const reply = (result) => socket.write(JSON.stringify({ id: req.id, result }) + "\\n");
      if (req.method === "hello") reply({ app: "Ardia", version: "0.2.51-nightly.2", protocol: 4 });
      else if (req.method === "status") reply({ started: true, windows: 1 });
      else if (req.method === "new_tab") {
        const tab = { id: "tab-1", url: req.params.url, title: "", loading: true };
        tabs.push(tab);
        http.get(req.params.url, (res) => {
          let html = "";
          res.setEncoding("utf8");
          res.on("data", (c) => { html += c; });
          res.on("end", () => {
            tab.title = html.match(/<title>([^<]+)<\\/title>/)[1];
            tab.loading = false;
            setTimeout(() => {
              tab.title = cdmAtStart && ${plays} ? "drm: pass com.widevine.alpha played 5.1 s, 128 frames, 1 licence" : "drm: fail shaka 6001";
            }, 300);
          });
        });
        reply({ tab: tab.id });
      } else if (req.method === "list_tabs") reply(tabs);
      else if (req.method === "quit") {
        socket.end(JSON.stringify({ id: req.id, result: { quitting: true } }) + "\\n");
        server.close(() => process.exit(0));
      }
      nl = buf.indexOf("\\n");
    }
  });
});
server.listen(join(dataDir, "ArdiaControl.sock"));
`;
}

function fakeInstall(dir, options) {
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), fakeApp(options), "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  return { app: join(dir, "app"), trace: join(runtime, "chrome.trace") };
}

function checkOptions(app, out, overrides = {}) {
  return { app, pkg: null, out, cdmTimeoutSeconds: 15, playTimeoutSeconds: 15, xvfb: false, noSandbox: false, ...overrides };
}

function launches(trace) {
  return readFileSync(trace, "utf8").trim().split("\n").map((line) => JSON.parse(line));
}

test("parseArgs takes the package, the report folder and both deadlines", () => {
  const parsed = parseArgs(["--package", "/tmp/a.tar.xz", "--out", "/tmp/out", "--cdm-timeout-seconds", "60", "--play-timeout-seconds", "30", "--no-xvfb", "--no-sandbox"]);
  assert.equal(parsed.pkg, "/tmp/a.tar.xz");
  assert.equal(parsed.cdmTimeoutSeconds, 60);
  assert.equal(parsed.playTimeoutSeconds, 30);
  assert.equal(parsed.xvfb, false);
  assert.equal(parsed.noSandbox, true);
  assert.equal(parseArgs(["--app", "/tmp/a", "--out", "/tmp/out"]).cdmTimeoutSeconds, 600);
  assert.throws(() => parseArgs(["--out", "/tmp/out"]), /exactly one of --app and --package/);
  assert.throws(() => parseArgs(["--app", "/tmp/a"]), /--out is required/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--cdm-timeout-seconds", "0"]), /positive number/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--play"]), /unknown argument --play/);
});

test("only a title the page settled on is a verdict", () => {
  assert.deepEqual(verdictOf("drm: pass com.widevine.alpha played 5.0 s"), { state: "pass", detail: "com.widevine.alpha played 5.0 s" });
  assert.deepEqual(verdictOf("drm: fail shaka 6001"), { state: "fail", detail: "shaka 6001" });
  assert.equal(verdictOf("drm: playing 2.0 s, 40 frames, 1 licences").state, "pending");
  assert.equal(verdictOf("drm: loading").state, "pending");
  assert.equal(verdictOf("drm: passing").state, "pending");
  assert.equal(verdictOf("127.0.0.1:4000/widevine").state, "pending");
  assert.equal(verdictOf(undefined).state, "pending");
});

test("a CDM counts as installed only when the updater's marker names a folder holding the library", (t) => {
  const dir = makeTempDir(t);
  assert.equal(installedCdm(dir), null);
  const folder = join(dir, "Chromium/WidevineCdm/4.10.3112.0");
  mkdirSync(join(dir, "Chromium/WidevineCdm"), { recursive: true });
  writeFileSync(join(dir, CDM_MARKER), "not json");
  assert.equal(installedCdm(dir), null);
  writeFileSync(join(dir, CDM_MARKER), JSON.stringify({ Path: folder }));
  assert.equal(installedCdm(dir), null);
  mkdirSync(join(folder, CDM_LIBRARY), { recursive: true });
  assert.equal(installedCdm(dir), null);
  rmSync(join(folder, CDM_LIBRARY), { recursive: true });
  writeFileSync(join(folder, CDM_LIBRARY), "cdm");
  assert.deepEqual(installedCdm(dir), { version: "4.10.3112.0", library: join(folder, CDM_LIBRARY) });
});

test("the check waits for the CDM with component updates on, restarts, and passes on the page's verdict", async (t) => {
  const dir = makeTempDir(t);
  const { app, trace } = fakeInstall(dir);
  const out = join(dir, "out");
  const res = await runCheck(checkOptions(app, out));
  assert.equal(res.ok, true);
  const runs = launches(trace);
  assert.equal(runs.length, 2);
  assert.ok(runs[0].args.includes(FETCH_SWITCH));
  assert.equal(runs[0].cdmAtStart, false);
  assert.ok(!runs[1].args.includes(FETCH_SWITCH));
  assert.equal(runs[1].cdmAtStart, true);
  assert.ok(!runs.some((run) => run.args.includes("--disable-component-update")));
  const report = readFileSync(join(out, "drm-check.md"), "utf8");
  assert.match(report, /PASS  the component updater installed Widevine CDM 4\.10\.3112\.0 in \d+ s/);
  assert.match(report, /PASS  after a restart, Shaka's Angel One stream played: com\.widevine\.alpha played 5\.1 s/);
  assert.match(report, /PASS  quit -> exited cleanly with code 0/);
  assert.equal(JSON.parse(readFileSync(join(out, "results.json"), "utf8")).ok, true);
  assert.ok(existsSync(join(out, "fetch.stderr.log")) && existsSync(join(out, "play.stderr.log")));
});

test("the Debian package check extracts the launcher and runs both Widevine launches", async (t) => {
  const dir = makeTempDir(t);
  const pkg = join(dir, "ardia.deb");
  writeFileSync(pkg, fakeApp() + '\n"Ardia hand-off: ";\n', { mode: 0o755 });
  writeFileSync(join(dir, "dpkg-deb"), `#!/bin/sh
set -eu
test "$1" = -x
runtime="$3/usr/lib/ardia"
mkdir -p "$runtime"
cp "$2" "$runtime/ardia"
touch "$runtime/libardia_app.so"
printf '#!/bin/sh\\nexec ./ardia "$@"\\n' >"$runtime/chrome"
chmod +x "$runtime/chrome"
cp "$runtime/chrome" "$runtime/ardia-launch"
`, { mode: 0o755 });
  const path = process.env.PATH;
  t.after(() => { process.env.PATH = path; });
  process.env.PATH = `${dir}:${path}`;
  const { results } = await runCheck(checkOptions(null, join(dir, "out"), { pkg }));
  assert.ok(results.some((line) => line.includes("the component updater installed Widevine CDM")));
  assert.ok(results.some((line) => line.includes("after a restart, Shaka's Angel One stream played")));
});

test("a CDM that never arrives fails the check at its deadline without a second launch", async (t) => {
  const dir = makeTempDir(t);
  const { app, trace } = fakeInstall(dir, { installs: false });
  const out = join(dir, "out");
  await assert.rejects(runCheck(checkOptions(app, out, { cdmTimeoutSeconds: 2 })), /did not install the Widevine CDM within 2 s/);
  assert.equal(launches(trace).length, 1);
  assert.match(readFileSync(join(out, "drm-check.md"), "utf8"), /FAIL  the component updater did not install the Widevine CDM/);
  assert.equal(JSON.parse(readFileSync(join(out, "results.json"), "utf8")).ok, false);
});

test("a page that fails to play fails the check with the player's error", async (t) => {
  const dir = makeTempDir(t);
  const { app } = fakeInstall(dir, { plays: false });
  const out = join(dir, "out");
  await assert.rejects(runCheck(checkOptions(app, out)), /Widevine playback failed after a restart: shaka 6001/);
});

test("a page that never settles fails the check at its deadline with its last status", async (t) => {
  const dir = makeTempDir(t);
  const { app } = fakeInstall(dir);
  const page = join(dir, "page.html");
  writeFileSync(page, "<title>drm: loading manifest</title>");
  const out = join(dir, "out");
  const stuck = fakeApp();
  writeFileSync(join(app, "lib/ardia/chrome"), stuck.replace("setTimeout(() => {\n              tab.title", "false && setTimeout(() => {\n              tab.title"));
  await assert.rejects(runCheck(checkOptions(app, out, { playTimeoutSeconds: 2 }), { page }), /neither passed nor failed within 2 s \(last status: loading manifest\)/);
});

test("the page plays Angel One with the cwip-shaka-proxy licence through a pinned, integrity-checked Shaka", () => {
  const html = readFileSync(PAGE, "utf8");
  assert.match(html, /<title>drm: loading<\/title>/);
  assert.match(html, /<script src="https:\/\/cdn\.jsdelivr\.net\/npm\/shaka-player@\d+\.\d+\.\d+\/dist\/shaka-player\.compiled\.js" integrity="sha384-[A-Za-z0-9+/=]{64}" crossorigin="anonymous">/);
  assert.match(html, /angel-one-widevine\/dash\.mpd/);
  assert.match(html, /cwip-shaka-proxy\.appspot\.com\/no_auth/);
  assert.match(html, /com\.widevine\.alpha/);
});
