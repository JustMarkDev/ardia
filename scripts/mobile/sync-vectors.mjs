#!/usr/bin/env node
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { canonical } from "../../packages/sync/src/canon.ts";
import { Clock, hlcWall } from "../../packages/sync/src/hlc.ts";
import { assignPositions } from "../../packages/sync/src/order.ts";
import { parseSyncFile, syncScope } from "../../packages/sync/src/scope.ts";
import { emptyScope } from "../../packages/sync/src/scopeState.ts";
import { dayOf, isWebUrl } from "../../packages/sync/src/companion/adapters.ts";
import { fromLegacyUrl } from "../../packages/sync/src/companion/legacy.ts";
import { escapedBytes, fillableOrigin } from "../../packages/sync/src/companion/logins.ts";
import { themeOf } from "../../packages/sync/src/companion/theme.ts";
import { dataOwner } from "../../packages/sync/src/companion/view.ts";
import { keysOf, LOCAL, nonceFor, open, phraseOf, seal, sealPassword, wordlist } from "./sync-vectors/crypto.mjs";
import { START } from "./sync-vectors/harness.mjs";
import { record, scenarios } from "./sync-vectors/scenarios.mjs";

const HELP = `usage: node scripts/mobile/sync-vectors.mjs [--check]

Runs the TypeScript sync companion and writes the JSON and .nns fixtures that
crates/ardia-mobile-sync replays. --check regenerates in memory and fails if the
committed fixtures differ. When crates/ardia-mobile-sync/tests/vectors/rust-folder
exists, the files the Rust crate wrote are opened and merged by the TypeScript code.`;

const repo = join(dirname(fileURLToPath(import.meta.url)), "../..");
const out = join(repo, "crates/ardia-mobile-sync/tests/vectors");
const syncFixtures = join(repo, "packages/sync/tests/fixtures/sync-vectors");
const args = process.argv.slice(2);
if (args.includes("--help")) {
  console.log(HELP);
  process.exit(0);
}
const checking = args.includes("--check");
Date.now = () => START;

const files = new Map();
const put = (path, data) => files.set(path, typeof data === "string" || Buffer.isBuffer(data) ? data : `${JSON.stringify(data)}\n`);

function cryptoVectors() {
  const inputs = JSON.parse(readFileSync(join(syncFixtures, "inputs.json"), "utf8"));
  const expected = JSON.parse(readFileSync(join(syncFixtures, "expected.json"), "utf8"));
  const words = wordlist(join(repo, "packages/core-rs/crates/ardia-sync-core/src/wordlist.rs"));
  const scopes = ["app", "p:personal000000000000000000", "p:ünïcode ✓", "local-ish", ""];
  const chains = {};
  for (const [name, hex] of Object.entries(inputs.entropies)) {
    const entropy = Buffer.from(hex, "hex");
    const keys = keysOf(entropy);
    const phrase = phraseOf(words, entropy);
    assert.equal(keys.chainTag, expected.chains[name].chainTag, `${name} chain tag`);
    assert.equal(phrase, expected.chains[name].phrase, `${name} phrase`);
    for (const [scope, tag] of Object.entries(expected.chains[name].scopeTags)) assert.equal(keys.scopeTag(scope), tag);
    chains[name] = { entropy: hex, phrase, chainTag: keys.chainTag, scopeTags: Object.fromEntries(scopes.map((s) => [s, keys.scopeTag(s)])) };
  }
  for (const local of expected.localStates) {
    const input = inputs.localStates.find((l) => l.entropy === local.entropy && l.fileId === local.fileId);
    const keys = keysOf(Buffer.from(inputs.entropies[local.entropy], "hex"));
    const sealed = seal(keys, Buffer.from(inputs.payloads[input.payload], "base64"), LOCAL, input.fileId, Buffer.from(input.nonce, "hex"));
    assert.equal(sealed.toString("base64"), local.sealed, "the node sealer matches the shared vectors");
  }
  for (const p of expected.passwords) {
    assert.equal(sealPassword(keysOf(Buffer.from(inputs.entropies[p.entropy], "hex")), p.password, p.origin, p.username), p.sealed);
  }
  const payloads = { empty: "", short: "{\"v\":1}", unicode: JSON.stringify({ t: "Tromsø ✓ 😀", u: "https://ex.ample/ü" }) };
  for (const n of [1015, 1019, 1020, 1021, 2044, 2045]) payloads[`ascii-${n}`] = "x".repeat(n);
  const seals = [];
  for (const [entropyName, hex] of Object.entries(inputs.entropies)) {
    const keys = keysOf(Buffer.from(hex, "hex"));
    for (const [payloadName, text] of Object.entries(payloads)) {
      for (const [scopeTag, fileId] of [[keys.scopeTag("app"), "aaaaaaaaaaaaaaaaaaaaaaaaaa"], [LOCAL, "state"], [LOCAL, "journal"]]) {
        const nonce = nonceFor(`${entropyName}/${payloadName}/${scopeTag}/${fileId}`);
        const sealed = seal(keys, Buffer.from(text), scopeTag, fileId, nonce);
        assert.equal(open(keys, sealed, scopeTag, fileId).toString(), text);
        seals.push({ entropy: entropyName, payload: text, scopeTag, fileId, nonce: nonce.toString("hex"), sealed: sealed.toString("base64") });
      }
    }
  }
  const passwords = [];
  for (const [entropyName, hex] of Object.entries(inputs.entropies)) {
    const keys = keysOf(Buffer.from(hex, "hex"));
    for (const [password, origin, username] of [["hunter2", "https://bank.example", "luke"], ["", "https://a.example", ""], ["påsswörd 😀", "https://ex.ample:8443", "ada@example.com"], ["x".repeat(100), "https://b.example", "x\ny"]]) {
      passwords.push({ entropy: entropyName, password, origin, username, sealed: sealPassword(keys, password, origin, username) });
    }
  }
  put("crypto.json", { chains, seals, passwords });
}

function pureVectors() {
  const values = [null, true, false, 0, -0, 1, -1.5, 1e21, 1e-7, 123456789012345680000, 0.1 + 0.2, "", "a\"b\\c\n \u0001", "😀ü", [], [1, [2, [3]]], {}, { b: 1, a: 2, "": 3, A: 4, é: 5, "😀": 6, "￿": 7 }, { z: [{ y: null, x: undefined }], k: undefined }];
  const canonicalCases = values.map((value) => ({ value: JSON.parse(JSON.stringify(value ?? null)), canonical: canonical(value) }));
  const now = () => clockNow;
  let clockNow = START;
  const clock = new Clock("devaaaaaaaaaaaaaaaaaaaaaaa", null, now);
  const hlc = [];
  const tick = (label, fn) => hlc.push({ op: label, now: clockNow, out: fn() });
  tick("tick", () => clock.tick());
  tick("tick", () => clock.tick());
  clockNow -= 5000;
  tick("tick", () => clock.tick());
  tick("at", () => clock.at(clockNow - 100));
  tick("at", () => clock.at(clockNow + 100));
  for (const seen of [`${(START + DAY_MS).toString(36).padStart(9, "0")}.zzzz.other`, "00000001a.0001.x", `${(START + 60_000).toString(36).padStart(9, "0")}.00000000zzzz.far`, "bad", "a.b.c", ""]) {
    clock.observe(seen);
    hlc.push({ op: "observe", in: seen, out: clock.last });
    tick("tick", () => clock.tick());
  }
  const walls = ["000000000.0000.x", "lz3q9k5c0.0001.d", "zzzzzzzzz.zzzz.d", "abc"].map((h) => ({ h, wall: hlcWall(h) }));
  let seed = 42;
  const random = () => ((seed = (seed * 1103515245 + 12345) % 2 ** 31) / 2 ** 31);
  const digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
  const order = [[], [undefined], [undefined, undefined, undefined], ["1", "2", undefined], ["5", "3", "4", undefined], ["10", "1", "z", "zz", undefined], [undefined, "V"], ["a", "a", "a"], ["0", "A0", "B", undefined], ["ü", "x-y", 5, null, "Z"]];
  for (let i = 0; i < 40; i++) order.push(Array.from({ length: 1 + Math.floor(random() * 8) }, () => (random() < 0.2 ? undefined : Array.from({ length: 1 + Math.floor(random() * 3) }, () => digits[Math.floor(random() * 62)]).join(""))));
  const orderCases = order.map((input) => ({ input: input.map((p) => (p === undefined ? null : p)), out: assignPositions(input) }));
  const urls = ["netnyahoo://yahu", "netnyahoo://yahu/x", "netnyahoo://yahux", "NETNYAHOO://settings", "view-source:netnyahoo://yahu?q", "chrome://yahu#a", "https://netnyahoo.com", "netnyahoo://", ""];
  const origins = ["https://a.example", "https://A.example", "http://a.example", "https://a.example/", "https://a.example:443", "https://a.example:8443", "https://a.example:65536", "https://1.2.3.4", "https://256.1.1.1", "https://01.2.3.4", "https://0x7f.1", "https://a_b.example", "https://-a.example", "https://a.example.", "https://user@a.example", "https://xn--bcher-kva.example", `https://${"a".repeat(64)}.example`, "https://ünï.example"];
  const strings = ["", "abc", "\"\\/", "\u0000\u001f", "  ", "é", "€", "😀", "\ud800", "\udc00x", "𐀀"];
  const days = [0, START, START + DAY_MS - 1, Date.UTC(2026, 0, 1), 1e15].map((at) => ({ at, day: dayOf(at) }));
  const webUrls = ["https://a", "HTTP://a", "http:/a", "ftp://a", "javascript:alert(1)", " https://a", "httpsx://a"].map((url) => ({ url, web: isWebUrl(url) }));
  const themes = [
    [{}, null],
    [{ "pth:p": { v: { preset: true } } }, { stops: [{ color: { r: 1, g: 0, b: 0 } }] }],
    [{}, { stops: [{ color: { r: 1, g: 0, b: 0, a: 0.25 } }, { color: { r: 5, g: 0, b: 0 } }, { color: { r: -0.1, g: 2, b: 0.5, a: 2 } }, { color: { r: 0, g: 0, b: 0 } }], angle: -45, dark: { stops: [{ color: { r: 0, g: 0, b: 0 } }] }, mode: "dark", texture: "sand", grain: "x" }],
    [{ "pth:p": { v: { t: { stops: [{ color: { r: 0.5, g: 0.5, b: 0.5 }, x: 3, y: "a" }], angle: 720 } } }, "pth:p:angle": { v: { a: 400, d: -10 } } }, null],
    [{ "pth:p": { v: { t: { stops: [], dark: null } } } }, { stops: [{ color: { r: 1, g: 1, b: 1 } }] }],
    [{ "pth:p": { v: { t: { stops: [{ color: { r: 1, g: 1, b: 1 } }], dark: { stops: [{ color: { r: 1, g: 0, b: 1 } }], angle: 30 } } } }, "pth:p:angle": { v: { a: 20 } } }, null],
  ].map(([records, profileTheme]) => {
    const app = { ...emptyScope(), records: Object.fromEntries(Object.entries(records).map(([k, r]) => [k, { h: "x", v: r.v, o: ["d", 1] }])) };
    return { records, profileTheme, theme: themeOf(app, "p", profileTheme) ?? null };
  });
  const owners = [
    [{ "prof:a": {}, "prof:b": {}, "share:a": { o: "b" } }, ["a", "b", "c"]],
    [{ "prof:a": {}, "prof:b": {}, "prof:c": {}, "share:a": { o: "b" }, "share:b": { o: "c" }, "share:c": { o: "a" } }, ["a", "b", "c"]],
    [{ "prof:a": {}, "share:a": { o: "gone" } }, ["a"]],
    [{ "prof:a": {}, "prof:b": {}, "share:a": { o: "b" }, "share:b": { o: "b" } }, ["a", "b"]],
  ].map(([records, ids]) => {
    const app = { ...emptyScope(), records: Object.fromEntries(Object.entries(records).map(([k, v]) => [k, { h: "x", v, o: ["d", 1] }])) };
    return { records, owners: Object.fromEntries(ids.map((id) => [id, dataOwner(app, id)])) };
  });
  const parseCases = [
    "{\"v\":1,\"kind\":\"log\",\"device\":\"d\",\"seq\":1,\"at\":5,\"ops\":[{\"k\":\"a\",\"h\":\"h\",\"v\":null}]}",
    "{\"v\":1,\"kind\":\"log\",\"device\":\"d\",\"seq\":1,\"at\":5,\"ops\":[{\"k\":\"a\",\"h\":\"h\"}]}",
    "{\"v\":1,\"kind\":\"log\",\"device\":\"d\",\"seq\":-1,\"at\":5,\"ops\":[]}",
    "{\"v\":1,\"kind\":\"log\",\"device\":\"d\",\"seq\":1.5,\"at\":5,\"ops\":[]}",
    "{\"v\":2,\"kind\":\"log\",\"device\":\"d\",\"seq\":1,\"at\":5,\"ops\":[]}",
    "{\"v\":1,\"kind\":\"delta\",\"device\":\"d\",\"at\":5}",
    "{\"v\":1,\"kind\":\"log\",\"device\":7,\"seq\":1,\"at\":5,\"ops\":[]}",
    "{\"v\":1,\"kind\":\"log\",\"device\":\"d\",\"seq\":1,\"at\":\"5\",\"ops\":[]}",
    "{\"v\":1,\"kind\":\"snapshot\",\"device\":\"d\",\"at\":5,\"vv\":{\"d\":2},\"seen\":{\"d\":4},\"records\":{\"k\":{\"h\":\"h\",\"v\":{\"x\":1},\"o\":[\"d\",2]}},\"extra\":1}",
    "{\"v\":1,\"kind\":\"snapshot\",\"device\":\"d\",\"at\":5,\"vv\":{\"d\":-2},\"seen\":{},\"records\":{}}",
    "{\"v\":1,\"kind\":\"snapshot\",\"device\":\"d\",\"at\":5,\"vv\":{},\"seen\":{},\"records\":{\"k\":{\"h\":\"h\",\"v\":1,\"o\":[\"d\"]}}}",
    "[1]",
    "null",
    "{\"v\":1",
    "",
  ].map((payload) => ({ payload, file: parseSyncFile(payload) }));
  put("pure.json", { canonical: canonicalCases, hlc, walls, order: orderCases, legacy: urls.map((url) => ({ url, out: fromLegacyUrl(url) })), origins: origins.map((origin) => ({ origin, fillable: fillableOrigin(origin) })), escapedBytes: strings.map((text) => ({ text, bytes: escapedBytes(text) })), days, webUrls, themes, owners, parse: parseCases });
}

const DAY_MS = 86_400_000;

async function scenarioVectors() {
  for (const name of Object.keys(scenarios)) put(`scenarios/${name}.json`, await record(name));
}

function folderVectors(scenario) {
  const entropy = Buffer.from(JSON.parse(readFileSync(join(syncFixtures, "inputs.json"), "utf8")).entropies.ordinary, "hex");
  const keys = keysOf(entropy);
  const content = new Map();
  let state = null;
  let device = null;
  for (const step of scenario.steps) {
    for (const f of step.external.added) content.set(`${f.scope}\n${f.id}`, f);
    for (const f of step.external.removed) content.delete(`${f.scope}\n${f.id}`);
    for (const f of step.wrote) content.set(`${f.scope}\n${f.id}`, { ...f, partial: false });
    if (step.persisted) state = step.persisted === "state" ? step.state : step.persisted;
    device = step.device;
  }
  const manifest = { entropy: entropy.toString("hex"), device, chainTag: keys.chainTag, scopes: {}, files: [] };
  for (const f of content.values()) {
    const tag = keys.scopeTag(f.scope);
    manifest.scopes[f.scope] = tag;
    const sealed = seal(keys, Buffer.from(f.payload), tag, f.id, nonceFor(`folder/${f.scope}/${f.id}`));
    put(`ts-folder/${keys.chainTag}/${tag}/${f.id}.nns`, sealed);
    manifest.files.push({ scope: f.scope, id: f.id, payload: f.payload });
  }
  put("ts-folder/local/sync-state.nns", seal(keys, Buffer.from(JSON.stringify(state)), LOCAL, "state", nonceFor("local/state")));
  manifest.state = state;
  put("ts-folder/manifest.json", manifest);
}

async function verifyRustFolder() {
  const dir = join(out, "rust-folder");
  if (!existsSync(join(dir, "manifest.json"))) return false;
  const manifest = JSON.parse(readFileSync(join(dir, "manifest.json"), "utf8"));
  const keys = keysOf(Buffer.from(manifest.entropy, "hex"));
  assert.equal(keys.chainTag, manifest.chainTag);
  const listings = {};
  for (const [scope, tag] of Object.entries(manifest.scopes)) {
    assert.equal(keys.scopeTag(scope), tag, `scope tag of ${scope}`);
    const folder = join(dir, manifest.chainTag, tag);
    listings[scope] = readdirSync(folder).filter((n) => n.endsWith(".nns")).sort().map((name) => {
      const id = name.slice(0, -4);
      const payload = open(keys, readFileSync(join(folder, name)), tag, id).toString("utf8");
      assert.ok(parseSyncFile(payload), `${scope}/${id} is a sync file the TypeScript engine accepts`);
      return { id, payload };
    });
  }
  const local = open(keys, readFileSync(join(dir, "local/sync-state.nns")), LOCAL, "state").toString("utf8");
  assert.equal(canonical(JSON.parse(local)), canonical(manifest.state), "the Rust local state opens with node crypto");
  const clock = new Clock("verifieraaaaaaaaaaaaaaaaaa", null, () => manifest.now);
  for (const [scope, list] of Object.entries(listings)) {
    const records = new Map();
    const transport = { read: async () => ({ files: list, pending: [], damaged: [], present: list.map((f) => f.id) }), write: async () => assert.fail("read only"), remove: async () => assert.fail("read only") };
    const state = emptyScope();
    const adapter = { prefix: "", extract: () => null, apply: (view, changed) => { for (const k of changed) view.has(k) ? records.set(k, view.get(k)) : records.delete(k); } };
    await syncScope({ scope, state, transport, adapters: [adapter], clock, device: clock.device, now: () => manifest.now, options: { compactAfterFiles: Infinity } });
    assert.equal(canonical(Object.fromEntries(records)), canonical(manifest.visible[scope] ?? {}), `TypeScript merges what Rust wrote into ${scope}`);
  }
  return true;
}

await scenarioVectors();
cryptoVectors();
pureVectors();
folderVectors(JSON.parse(files.get("scenarios/join.json")));

const stale = [];
for (const [path, data] of files) {
  const target = join(out, path);
  const bytes = Buffer.isBuffer(data) ? data : Buffer.from(data);
  if (checking) {
    if (!existsSync(target) || !readFileSync(target).equals(bytes)) stale.push(relative(repo, target));
    continue;
  }
  mkdirSync(dirname(target), { recursive: true });
  writeFileSync(target, bytes);
}
if (!checking) {
  for (const sub of ["scenarios", "ts-folder"]) {
    const walk = (dir) => (existsSync(dir) ? readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)])) : []);
    for (const path of walk(join(out, sub))) if (!files.has(relative(out, path))) rmSync(path);
  }
}
const verified = await verifyRustFolder();
if (stale.length) {
  console.error(`stale sync vectors (run node scripts/mobile/sync-vectors.mjs):\n${stale.join("\n")}`);
  process.exit(1);
}
console.log(`${checking ? "checked" : "wrote"} ${files.size} sync vector files${verified ? ", and TypeScript opened and merged the Rust-written folder" : ""}`);
