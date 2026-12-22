import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { test } from "node:test";

import { CHROMIUM, CHROMIUM_MISSING } from "../../../scripts/lib/test-chromium.mjs";
import { OfflineError, patchedUblock } from "../../../scripts/lib/ublock-pinned.mjs";
import { dumpDom, dumpEnd, QUIET_CHROME_FLAGS } from "./headless-dom.mjs";

const UBO_SCRIPT = new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url);

let built;

async function patchedFiles(t) {
  built ??= readPatchedFiles();
  try {
    return await built;
  } catch (error) {
    if (!(error instanceof OfflineError)) throw error;
    return t.skip(error.message);
  }
}

async function readPatchedFiles() {
  const { ext, remove } = await patchedUblock(UBO_SCRIPT);
  try {
    const read = (file) => readFileSync(new URL(file, ext), "utf8");
    return { contentscript: read("js/contentscript.js"), storage: read("js/storage.js"), about: read("js/about.js"), assets: read("assets/assets.json") };
  } finally {
    remove();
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
      CHROMIUM,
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

test("the DOM watcher stays idle until a listener actually requests DOM changes", { skip: CHROMIUM_MISSING, timeout: 180_000 }, async (t) => {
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

test("the DOM surveyor delegates selector token observation to heliumObserveSelectorTokens without attaching a JS MutationObserver", { skip: CHROMIUM_MISSING, timeout: 180_000 }, async (t) => {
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
