import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { dumpDom, dumpEnd, QUIET_CHROME_FLAGS } from "./headless-dom.mjs";

const UBO_SCRIPT = fileURLToPath(new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url));
const UBO_SOURCE = readFileSync(UBO_SCRIPT, "utf8");
const UBO_REPO = /^UBO_REPO="([^"]+)"/m.exec(UBO_SOURCE)?.[1] ?? "imputnet/uBlock";
const UBO_VERSION = /^UBO_VERSION="([^"]+)"/m.exec(UBO_SOURCE)[1];
const UBO_SHA256 = /^UBO_SHA256="([0-9a-f]{64})"/m.exec(UBO_SOURCE)[1];
const UBO_CACHE = fileURLToPath(new URL("../../../apps/browser/node_modules/.cache/ublock/", import.meta.url));
const sha256 = (path) => createHash("sha256").update(readFileSync(path)).digest("hex");

async function pinnedZip() {
  const cached = join(UBO_CACHE, `${UBO_SHA256}.zip`);
  if (existsSync(cached) && sha256(cached) === UBO_SHA256) return cached;
  let body;
  try {
    const response = await fetch(`https://github.com/${UBO_REPO}/releases/download/${UBO_VERSION}/uBlock0_${UBO_VERSION}.chromium.zip`, { signal: AbortSignal.timeout(60_000) });
    if (!response.ok) return null;
    body = Buffer.from(await response.arrayBuffer());
  } catch {
    return null;
  }
  mkdirSync(UBO_CACHE, { recursive: true });
  const partial = `${cached}.${process.pid}`;
  writeFileSync(partial, body);
  assert.equal(sha256(partial), UBO_SHA256, `uBlock Origin ${UBO_VERSION} matches the SHA-256 ubo.sh pins`);
  renameSync(partial, cached);
  return cached;
}

function findChromium() {
  const candidates = [process.env.ARDIA_TEST_CHROMIUM];
  const playwright = join(homedir(), "Library/Caches/ms-playwright");
  if (existsSync(playwright))
    for (const dir of readdirSync(playwright).filter((d) => d.startsWith("chromium_headless_shell-")).sort().reverse())
      candidates.push(join(playwright, dir, "chrome-headless-shell-mac-arm64/chrome-headless-shell"), join(playwright, dir, "chrome-headless-shell-mac-x64/chrome-headless-shell"));
  candidates.push(
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
  );
  return candidates.find((path) => path && existsSync(path)) ?? null;
}

const chromium = findChromium();
const NO_CHROMIUM = !chromium && "no Chromium to run uBlock Origin's content script in (set ARDIA_TEST_CHROMIUM)";

let built;

async function patchedFiles(t) {
  built ??= buildPatchedFiles();
  const files = await built;
  if (!files) t.skip(`couldn't download uBlock Origin ${UBO_VERSION}`);
  return files;
}

async function buildPatchedFiles() {
  const zip = await pinnedZip();
  if (!zip) return null;
  const vendor = mkdtempSync(join(tmpdir(), "ubo-dom-watcher-"));
  try {
    mkdirSync(join(vendor, "ubo"), { recursive: true });
    copyFileSync(zip, join(vendor, "ubo", `uBlock0_${UBO_VERSION}.chromium.zip`));
    execFileSync("bash", [UBO_SCRIPT], { env: { ...process.env, UBO_VENDOR_DIR: vendor, UBO_LOCKED: "1" }, stdio: ["ignore", "ignore", "pipe"] });
    return {
      contentscript: readFileSync(join(vendor, "ubo/ext/js/contentscript.js"), "utf8"),
      storage: readFileSync(join(vendor, "ubo/ext/js/storage.js"), "utf8"),
      about: readFileSync(join(vendor, "ubo/ext/js/about.js"), "utf8"),
      assets: readFileSync(join(vendor, "ubo/ext/assets/assets.json"), "utf8"),
    };
  } finally {
    rmSync(vendor, { recursive: true, force: true });
  }
}

function block(source, name) {
  const start = source.indexOf(`// vAPI.${name}\n`);
  assert.notEqual(start, -1, `contentscript.js has vAPI.${name}`);
  const end = source.indexOf("\n/****", start);
  return source.slice(start, end);
}

async function runInChromium(body, name) {
  const dir = mkdtempSync(join(tmpdir(), `ubo-${name}-`));
  const end = dumpEnd();
  try {
    const page = join(dir, "run.html");
    writeFileSync(
      page,
      `<!doctype html><meta charset="utf-8"><body><pre id="out"></pre><script>
self.vAPI = {
  setTimeout: (fn, ms) => setTimeout(fn, ms),
  SafeAnimationFrame: class {
    constructor(cb) { this.cb = cb; this.id = 0; }
    start() { if (!this.id) this.id = setTimeout(() => { this.id = 0; this.cb(); }, 16); }
    clear() { if (this.id) { clearTimeout(this.id); this.id = 0; } }
  },
  shutdown: {
    jobs: [],
    add(job) { this.jobs.push(job); },
    remove(job) { const at = this.jobs.indexOf(job); if (at !== -1) this.jobs.splice(at, 1); },
    exec() { for (const job of this.jobs.splice(0)) job(); },
  },
};
const finish = (value) => {
  document.getElementById("out").textContent = btoa(JSON.stringify(value));
  ${end.script}
};
${body}
</script></body>`,
    );
    const dom = await dumpDom(
      chromium,
      ["--headless", "--disable-gpu", ...QUIET_CHROME_FLAGS, `--user-data-dir=${join(dir, "profile")}`, "--virtual-time-budget=30000", "--dump-dom", `file://${page}`],
      { marker: end.marker, profile: join(dir, "profile"), timeoutMs: 120_000 },
    );
    const out = /<pre id="out">([A-Za-z0-9+/=]*)<\/pre>/.exec(dom)?.[1];
    assert.ok(out, `${basename(page)} produced no result`);
    return JSON.parse(Buffer.from(out, "base64").toString("utf8"));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("the DOM watcher stays idle until a listener actually requests DOM changes", { skip: NO_CHROMIUM, timeout: 180_000 }, async (t) => {
  const files = await patchedFiles(t);
  if (!files) return;
  const result = await runInChromium(
    `let observes = 0;
const origObserve = MutationObserver.prototype.observe;
MutationObserver.prototype.observe = function (...args) {
  observes += 1;
  return origObserve.apply(this, args);
};
${block(files.contentscript, "domWatcher")}
let created = 0;
vAPI.domWatcher.addListener({ onDOMCreated() { created += 1; } });
vAPI.domWatcher.start();
const observesWithCreatedOnly = observes;
const reported = [];
vAPI.domWatcher.addListener({
  onDOMCreated() {},
  onDOMChanged(added) {
    for (const node of added) if (node.id === "late") reported.push(node.id);
  },
});
const observesAfterChangeListener = observes;
const late = document.createElement("iframe");
late.id = "late";
document.body.appendChild(late);
setTimeout(() => finish({ created, observesWithCreatedOnly, observesAfterChangeListener, reported }), 1000);`,
    "dom-watcher-lazy",
  );
  assert.equal(result.created, 1);
  assert.equal(result.observesWithCreatedOnly, 0);
  assert.equal(result.observesAfterChangeListener, 1);
  assert.deepEqual(result.reported, ["late"]);
});

test("the DOM surveyor delegates selector token observation to heliumObserveSelectorTokens without attaching a JS MutationObserver", { skip: NO_CHROMIUM, timeout: 180_000 }, async (t) => {
  const files = await patchedFiles(t);
  if (!files) return;
  const result = await runInChromium(
    `let observes = 0;
const origObserve = MutationObserver.prototype.observe;
MutationObserver.prototype.observe = function (...args) {
  observes += 1;
  return origObserve.apply(this, args);
};
let tokenCallback = null;
self.heliumObserveSelectorTokens = (cb) => {
  tokenCallback = cb;
  cb(["promo"], ["banner"]);
};
const queries = [];
vAPI.domFilterer = { exceptions: [], addCSS() {}, exceptCSSRules() {} };
vAPI.messaging = {
  send(channel, message) {
    if (message.what === "retrieveGenericCosmeticSelectors") queries.push(message.hashes);
    return Promise.resolve(null);
  },
};
${block(files.contentscript, "domSurveyor")}
vAPI.domSurveyor.start({ hostname: "example.com" });
setTimeout(() => {
  tokenCallback(["late-ad"], []);
  setTimeout(() => {
    finish({ observes, queryCount: queries.length, hashCount: queries.flat().length });
  }, 200);
}, 200);`,
    "dom-surveyor-helium-tokens",
  );
  assert.equal(result.observes, 0);
  assert.ok(result.queryCount >= 2);
  assert.equal(result.hashCount, 3);
});

test("patched Helium uBO strips Helium branding, restores filter updates, and avoids startup suspend-reload", { timeout: 180_000 }, async (t) => {
  const files = await patchedFiles(t);
  if (!files) return;
  assert.ok(!files.about.includes("(Helium)"), "about.js does not show Helium branding");
  assert.ok(!files.assets.includes('"Helium filters"'), "assets.json renames Helium filters");
  assert.ok(!files.assets.includes('"^cdnURLs"') && !files.assets.includes('"^patchURLs"'), "assets.json restores CDN and patch update URLs");
  const registry = JSON.parse(files.assets);
  for (const key of ["easylist", "easyprivacy", "ublock-filters", "ublock-badware", "ublock-privacy", "ublock-unbreak", "ublock-quick-fixes", "urlhaus-1"]) {
    assert.ok(Array.isArray(registry[key]?.cdnURLs) && registry[key].cdnURLs.some((u) => u.startsWith("https://")), `${key} has cdnURLs`);
    assert.ok(Array.isArray(registry[key]?.contentURL) && registry[key].contentURL.some((u) => u.startsWith("https://")), `${key} has remote contentURL for hasRemoteURL`);
    assert.ok(registry[key].contentURL.some((u) => u.startsWith("assets/")), `${key} keeps bundled fallback`);
  }
  assert.ok(Array.isArray(registry.easylist?.patchURLs) && registry.easylist.patchURLs.some((u) => u.startsWith("https://")));
  assert.ok(registry["plowe-0"]?.contentURL?.some((u) => u.startsWith("https://")));
  assert.ok(registry["public_suffix_list.dat"]?.contentURL?.some((u) => u.startsWith("https://")));
  for (const key of ["adguard-generic", "adguard-cookies", "adguard-spyware-url", "easylist-newsletters", "easylist-notifications", "fanboy-cookiemonster", "ublock-annoyances", "ublock-cookies-easylist"]) {
    assert.equal(registry[key]?.off, true, `${key} defaults off`);
    assert.ok(Array.isArray(registry[key]?.contentURL) && registry[key].contentURL.some((u) => u.startsWith("https://")), `${key} has remote contentURL`);
  }
  assert.ok(files.contentscript.includes("document.getElementsByTagName('noscript').length !== 0"), "noscript check skips IPC when no noscript tag exists");
  assert.ok(files.storage.includes("vAPI.Net.canSuspend() && µb.readyToFilter"), "startup filter load does not suspend before readyToFilter");
  assert.ok(files.storage.includes("if ( suspended ) {\n            suspended = false;\n            vAPI.net.unsuspend();\n        }"), "startup filter load only unsuspends when it suspended");
});
