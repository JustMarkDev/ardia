import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { FIXTURE_APP_VERSION, fixtureSeed, writeSeededBlocker } from "./fixture.mjs";
import { blockerSeedProblems, browserArguments, launchPlan, testEngine, WINDOWS_TEST_BUILD_MARKER, defaultLists, envProblems, headfulUserAgent, loaderProblems, parse, patchStart, saved, seed, SEED_LOADER_CALL, SEED_PATH, seedDocument, seedLoaderPatch, seedProblems, seedStorage, selfieKeys, UBO_SCRIPT, uboAppVersion } from "./seed.mjs";

const UBO_SCRIPTS = [UBO_SCRIPT, fileURLToPath(new URL("../../packages/ardiacore/scripts/ubo.sh", import.meta.url))];
const UBO = readFileSync(UBO_SCRIPT, "utf8");
const START = "const x = 1;\n\nµb.isReadyPromise = (async function start() {\n    try {\n        await µb.restoreAdminSettings();\n    } catch (ex) {}\n})();\n";
const ASSETS = {
  "assets.json": { content: "internal" },
  "ublock-filters": { content: "filters" },
  easylist: { content: "filters" },
  "DEU-0": { content: "filters", off: true, lang: "de" },
  "public_suffix_list.dat": { content: "internal" },
};
const VERSION = "1.76.0b25";
const ENV = ["ublock", "webext", "ipaddress", "devbuild", "native_css_has", "chromium"];
const SELFIE_KEYS = ["Main", "NetFilteringEngine", "ExtFilteringEngine"].map((component) => `cache/selfie/staticArdia2${component}`);
const STORAGE_SOURCE = SELFIE_KEYS.map((key) => `io.toCache('${key.slice("cache/".length)}', {});`).join("\n");

function storage(overrides = {}) {
  const base = { version: VERSION, selectedFilterLists: ["user-filters", "ublock-filters", "easylist"], "cache/easylist": "raw", "cache/compiled/easylist": "compiled", "cache/compiled/ublock-filters": "compiled", "cache/assets.json": "{}", assetCacheRegistry: `UOSC_1 ${SELFIE_KEYS.map((key) => key.slice("cache/".length)).join(" ")}`, ardiaReloadPending: true };
  for (const key of SELFIE_KEYS) base[key] = `selfie ${key}`;
  return { ...base, ...overrides };
}

function cachePatch(script) {
  return script.match(/"""( +async seedFilteringEngines\(storage\) \{[\s\S]*?\n        \},)\n/)[1];
}

async function runLoader({ failure, stored = {}, seed = { env: ENV, storage: storage() }, languages = ["en"], appVersion = VERSION, env = ENV, seedMissing = false } = {}) {
  const loader = patchStart(START, UBO).split("µb.isReadyPromise")[0];
  const writes = [];
  const fetched = [];
  const cached = [];
  const cache = new Function("extensionStorage", "decompress", "idbStorage", `return { ${cachePatch(UBO)} }`);
  const cacheStorage = cache({
    async set(bin) {
      if (failure === "save") throw new Error("storage full");
      writes.push(bin);
    },
  }, async (bin, key) => {
    if (failure === key) throw new Error("decode failed");
    bin[key] = bin[key] && { decoded: bin[key] };
  }, {
    async set(bin) {
      if (failure === "cache") throw new Error("no IndexedDB");
      cached.push(bin);
    },
  });
  const vAPI = { T0: 0, app: { version: appVersion }, webextFlavor: { get env() { return [...env]; } }, storage: { get: async () => stored } };
  const µb = { listMatchesEnvironment: (list) => typeof list.lang === "string" && list.lang.split(/\s+/).some((lang) => languages.includes(lang)) };
  const fetch = async (path) => {
    fetched.push(path);
    if (path === `/${SEED_PATH}`) {
      if (seedMissing) throw new TypeError("Failed to fetch");
      return { ok: true, json: async () => seed };
    }
    if (path === "/assets/assets.json") return { ok: true, json: async () => ASSETS };
    throw new Error(`unexpected fetch ${path}`);
  };
  const run = new Function("vAPI", "µb", "fetch", "ubolog", "cacheStorage", `${loader}\nreturn ardiaSeedFromPackage();`);
  await run(vAPI, µb, fetch, () => {}, cacheStorage);
  return { writes, fetched, cached };
}

test("both ubo.sh copies patch the same seed loader into start.js, ahead of uBlock Origin's start sequence", () => {
  const [gpui, ardiacore] = UBO_SCRIPTS.map((path) => seedLoaderPatch(readFileSync(path, "utf8")));
  assert.deepEqual(ardiacore, gpui);
  assert.equal(cachePatch(readFileSync(UBO_SCRIPTS[1], "utf8")), cachePatch(UBO));
  const patched = patchStart(START, UBO);
  assert.match(patched, /const ardiaSeedFromPackage = async/);
  assert.ok(patched.indexOf(SEED_LOADER_CALL) < patched.indexOf("await µb.restoreAdminSettings();"));
  assert.deepEqual(loaderProblems(patched), []);
  assert.equal(loaderProblems(START).length, 1);
  assert.throws(() => patchStart("const x = 1;", UBO), /no longer has exactly one start sequence/);
  assert.throws(() => seedLoaderPatch(UBO.replace("const ardiaSeedFromPackage = ", "const somethingElse = ")), /no longer patches the package seed loader/);
});

test("an empty profile in an English locale takes the seed", async () => {
  const { writes } = await runLoader();
  assert.equal(writes.length, 1);
  assert.equal(writes[0].version, VERSION);
  assert.equal(writes[0][SELFIE_KEYS[0]], `selfie ${SELFIE_KEYS[0]}`);
});

test("the package primes IndexedDB with only the decoded engines and keeps the serialized fallback", async () => {
  const { writes, cached } = await runLoader();
  assert.deepEqual(writes, [storage()]);
  assert.deepEqual(cached, [Object.fromEntries(SELFIE_KEYS.map((key) => [key, { decoded: storage()[key] }]))]);
});

test("a failed save or incomplete decode never publishes a partial engine cache", async () => {
  for (const failure of ["save", "cache", ...SELFIE_KEYS]) {
    const { writes, cached } = await runLoader({ failure });
    assert.deepEqual(cached, []);
    assert.deepEqual(writes, failure === "save" ? [] : [storage()]);
  }
  for (const key of SELFIE_KEYS) {
    const seed = { env: ENV, storage: storage({ [key]: undefined }) };
    assert.deepEqual((await runLoader({ seed })).cached, []);
  }
});

test("the seed applies whatever order the environment lists its tokens in", async () => {
  assert.equal((await runLoader({ env: [...ENV].reverse() })).writes.length, 1);
});

test("a profile uBlock Origin already started in keeps its own storage", async () => {
  const { writes, fetched } = await runLoader({ stored: { version: "1.75.0b22" } });
  assert.deepEqual(writes, []);
  assert.deepEqual(fetched, []);
});

test("a locale that selects a regional list the seed lacks compiles its own lists", async () => {
  assert.deepEqual((await runLoader({ languages: ["de", "en"] })).writes, []);
  const withGerman = storage({ selectedFilterLists: ["user-filters", "ublock-filters", "easylist", "DEU-0"] });
  assert.equal((await runLoader({ languages: ["de"], seed: { env: ENV, storage: withGerman } })).writes.length, 1);
});

test("a seed compiled in another uBlock Origin environment is ignored, so every filter the runtime would compile still applies", async () => {
  assert.deepEqual((await runLoader({ env: ENV.filter((token) => token !== "chromium") })).writes, []);
  assert.deepEqual((await runLoader({ env: [...ENV, "mobile"] })).writes, []);
  assert.deepEqual((await runLoader({ seed: { storage: storage() } })).writes, []);
  assert.deepEqual((await runLoader({ seed: { env: "chromium", storage: storage() } })).writes, []);
});

test("a seed from another uBlock Origin build, a malformed seed or no seed is ignored", async () => {
  assert.deepEqual((await runLoader({ appVersion: "1.77.0b26" })).writes, []);
  assert.deepEqual((await runLoader({ seed: { env: ENV, storage: storage({ selectedFilterLists: "all" }) } })).writes, []);
  assert.deepEqual((await runLoader({ seed: [] })).writes, []);
  assert.deepEqual((await runLoader({ seedMissing: true })).writes, []);
});

test("the default selection is user filters and every list not off by default", () => {
  assert.deepEqual(defaultLists(ASSETS), ["user-filters", "ublock-filters", "easylist"]);
});

test("the seed discovers the bundled snapshot keys and requires one key per component", () => {
  assert.deepEqual(selfieKeys(STORAGE_SOURCE), SELFIE_KEYS);
  assert.deepEqual(selfieKeys(STORAGE_SOURCE.replaceAll("Ardia2", "")), SELFIE_KEYS.map((key) => key.replace("Ardia2", "")));
  assert.throws(() => selfieKeys(STORAGE_SOURCE.replace("ExtFilteringEngine", "Other")), /exactly one selfie key for ExtFilteringEngine/);
  assert.throws(() => selfieKeys(STORAGE_SOURCE.repeat(2)), /exactly one selfie key for Main/);
});

test("a seed must hold a saved engine compiled from every default list and no other", () => {
  const validate = (input) => seedProblems(input, ASSETS, SELFIE_KEYS);
  assert.deepEqual(validate(storage()), []);
  assert.deepEqual(validate(storage({ [SELFIE_KEYS[1]]: "" })), [`no ${SELFIE_KEYS[1]}`]);
  assert.deepEqual(validate(storage({ selectedFilterLists: ["user-filters", "ublock-filters", "easylist", "DEU-0"], "cache/compiled/DEU-0": "x" })), ["selects lists beyond the defaults: DEU-0"]);
  assert.deepEqual(validate(storage({ selectedFilterLists: ["user-filters", "easylist"] })), ["misses default lists: ublock-filters"]);
  assert.deepEqual(validate(storage({ "cache/compiled/ublock-filters": undefined })), ["never compiled ublock-filters (no packaged copy?)"]);
  assert.deepEqual(validate(storage({ assetCacheRegistry: "UOSC_1 selfie/staticArdia2Main" })), [`the asset cache registry doesn't list ${SELFIE_KEYS.slice(1).join(", ")}, so uBlock Origin would ignore it`]);
  assert.deepEqual(validate({}), ["no version", ...SELFIE_KEYS.map((key) => `no ${key}`), "no selectedFilterLists"]);
});

test("a seed must come from a desktop Chromium environment", () => {
  assert.deepEqual(envProblems(ENV), []);
  assert.deepEqual(envProblems(ENV.filter((token) => token !== "chromium")), ["the environment lacks chromium (is the user agent still HeadlessChrome?)"]);
  assert.deepEqual(envProblems([...ENV, "mobile"]), ["the environment is mobile"]);
  assert.deepEqual(envProblems(undefined), ["no uBlock Origin environment"]);
});

test("the seed keeps the saved engine and drops list copies uBlock Origin can rebuild and the bridge's own keys", () => {
  const kept = seedStorage(storage(), ASSETS);
  for (const key of [...SELFIE_KEYS, "version", "selectedFilterLists", "cache/assets.json", "assetCacheRegistry"]) assert.ok(key in kept, key);
  for (const key of ["cache/easylist", "cache/compiled/easylist", "ardiaReloadPending"]) assert.ok(!(key in kept), key);
  assert.deepEqual(seedDocument({ storage: kept, env: [...ENV].reverse() }).env, [...ENV].sort());
});

test("the seed engine runs headless and offline, but tells uBlock Origin it is desktop Chrome", () => {
  const ua = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/143.0.7499.40 Safari/537.36";
  assert.equal(headfulUserAgent(ua), "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.7499.40 Safari/537.36");
  assert.match(headfulUserAgent(ua), /\bChrom(?:e|ium)\/(\d+)/);
  assert.throws(() => headfulUserAgent("Mozilla/5.0 Chrome/143.0"), /unexpected headless user agent/);
  const args = browserArguments({ profile: "/p", extension: "/e", userAgent: "UA", platform: "linux" });
  for (const arg of ["--headless=new", "--user-data-dir=/p", "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1", "--user-agent=UA", "--load-extension=/e", "--disable-features=DisableLoadExtensionCommandLineSwitch", "--no-sandbox"]) assert.ok(args.includes(arg), arg);
  assert.ok(!browserArguments({ profile: "/p", platform: "win32" }).includes("--no-sandbox"));
  assert.ok(!browserArguments({ profile: "/p", platform: "win32" }).some((arg) => arg.startsWith("--load-extension")));
});

test("the engine counts as saved only once uBlock Origin filters and every snapshot part is written and registered", () => {
  const registered = [true, true, true];
  assert.equal(saved({ ready: true, selfie: [1, 2, 3], registered }), true);
  assert.equal(saved({ ready: false, selfie: [1, 2, 3], registered }), false);
  assert.equal(saved({ ready: true, selfie: [1, 0, 3], registered }), false);
  assert.equal(saved({ ready: true, selfie: [1, 2, 3], registered: [true, false, true] }), false);
  assert.equal(saved(null), false);
});

test("the command line names the engine and the blocker", () => {
  assert.equal(parse(["--help"]).help, true);
  assert.throws(() => parse(["--chrome", "/c"]), /--chrome and --blocker are required/);
  assert.throws(() => parse(["--chrome", "/c", "--blocker", "/b", "--timeout-ms", "0"]), /positive number/);
  assert.throws(() => parse(["--ui", "/u"]), /unknown option --ui/);
  assert.deepEqual(parse(["--chrome", "/c", "--blocker", "/b"]), { chrome: "/c", blocker: "/b" });
  assert.deepEqual(parse(["--if-unseeded", "--chrome", "/c", "--blocker", "/b"]), { ifUnseeded: true, chrome: "/c", blocker: "/b" });
  assert.deepEqual(parse(["--check", "--blocker", "/b"]), { check: true, blocker: "/b" });
  assert.throws(() => parse(["--check"]), /--check needs --blocker/);
});

test("uBlock Origin names its build the way the loader compares it", () => {
  assert.equal(uboAppVersion("1.77.4.47"), "1.77.4b47");
  assert.equal(uboAppVersion("1.77.4.101"), "1.77.4rc1");
  assert.equal(uboAppVersion("1.77.4"), "1.77.4");
});

function blockerDir(t, options) {
  const dir = mkdtempSync(join(tmpdir(), "ubo-seed-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return writeSeededBlocker(join(dir, "ublock"), options);
}

test("a packaged blocker counts as seeded only with the loader and a seed the loader would take", async (t) => {
  assert.deepEqual(await blockerSeedProblems(blockerDir(t)), []);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { seed: null })), [`no readable ${SEED_PATH}`]);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { loader: false })), ["js/start.js doesn't load the package seed (rebuild it with crates/ardia-app/resources/ubo.sh)"]);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { seed: fixtureSeed({ version: "1.77.4b46" }) })), [`the seed is for uBlock Origin 1.77.4b46, not ${FIXTURE_APP_VERSION}`]);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { seed: { ...fixtureSeed(), env: ["ublock", "webext"] } })), ["the environment lacks chromium (is the user agent still HeadlessChrome?)"]);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { seed: fixtureSeed({ assetCacheRegistry: "UOSC_1" }) })), ["the asset cache registry doesn't list cache/selfie/staticArdia2Main, cache/selfie/staticArdia2NetFilteringEngine, cache/selfie/staticArdia2ExtFilteringEngine, so uBlock Origin would ignore it"]);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { seed: fixtureSeed({ selectedFilterLists: ["user-filters"] }) })), ["misses default lists: easylist"]);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { seed: "{" })), [`no readable ${SEED_PATH}`]);
  assert.deepEqual(await blockerSeedProblems(blockerDir(t, { seed: fixtureSeed({ selectedFilterLists: "all" }) })), ["no selectedFilterLists"]);
});

test("--if-unseeded keeps a seed that already fits this build and never starts the engine", async (t) => {
  const blocker = blockerDir(t);
  const logged = [];
  assert.equal(await seed({ chrome: "/nonexistent/engine", blocker, ifUnseeded: true, log: (line) => logged.push(line) }), join(blocker, SEED_PATH));
  assert.match(logged.join("\n"), /already seeds this uBlock Origin build/);
  await assert.rejects(seed({ chrome: "/nonexistent/engine", blocker: blockerDir(t, { seed: fixtureSeed({ version: "1.77.4b46" }) }), ifUnseeded: true, timeoutMs: 1000, log: () => {} }), /DevTools port|ENOENT|exited/);
});

test("Windows launches open their DevTools port through the engine's test gate: a scratch ARDIA_DATA_DIR whose Chromium folder is the profile", () => {
  const windows = launchPlan({ chrome: "C:\\a\\engine-copy\\chrome.exe", scratch: "/s", name: "profile", extension: "/e", userAgent: "UA", platform: "win32" });
  assert.equal(windows.executable, "C:\\a\\engine-copy\\chrome.exe");
  assert.deepEqual(windows.env, { ARDIA_DATA_DIR: join("/s", "profile-data"), ARDIA_REMOTE_DEBUGGING_PORT: "0" });
  assert.ok(windows.args.includes(`--user-data-dir=${join("/s", "profile-data", "Chromium")}`));
  assert.ok(!windows.args.includes("--no-sandbox"));
  const linux = launchPlan({ chrome: "/e/ardia", scratch: "/s", name: "profile", platform: "linux" });
  assert.deepEqual(linux.env, {});
  assert.ok(linux.args.includes(`--user-data-dir=${join("/s", "profile")}`));
});

test("Windows seeds through a marked, hard-linked copy of the engine and never marks the staged folder", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "ubo-seed-engine-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const staged = join(dir, "ArdiaGPUI");
  mkdirSync(join(staged, "locales"), { recursive: true });
  writeFileSync(join(staged, "chrome.exe"), "exe");
  writeFileSync(join(staged, "locales", "en-US.pak"), "pak");
  const engine = await testEngine(join(staged, "chrome.exe"), "win32");
  assert.notEqual(dirname(engine.chrome), staged);
  assert.equal(dirname(dirname(engine.chrome)), dir);
  assert.ok(existsSync(join(dirname(engine.chrome), WINDOWS_TEST_BUILD_MARKER)));
  assert.ok(!existsSync(join(staged, WINDOWS_TEST_BUILD_MARKER)));
  assert.equal(statSync(engine.chrome).ino, statSync(join(staged, "chrome.exe")).ino);
  assert.equal(readFileSync(join(dirname(engine.chrome), "locales", "en-US.pak"), "utf8"), "pak");
  await engine.remove();
  assert.ok(!existsSync(dirname(engine.chrome)));
  assert.ok(existsSync(join(staged, "chrome.exe")));
  const linux = await testEngine(join(staged, "chrome.exe"), "linux");
  assert.equal(linux.chrome, join(staged, "chrome.exe"));
});
