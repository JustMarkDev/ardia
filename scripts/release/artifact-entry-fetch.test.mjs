import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test, { after } from "node:test";
import { fileURLToPath } from "node:url";
import { crc32 } from "node:zlib";
import {
  artifactResolver,
  contentRange,
  EXIT_FALLBACK,
  FallbackError,
  fetchEntry,
  fetchVerifiedArtifact,
  findEndOfCentralDirectory,
  globToRegExp,
  locateEntry,
  parseArgs,
  parseCentralDirectory,
  planChunks,
  RangeSource,
} from "./artifact-entry-fetch.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const script = join(here, "artifact-entry-fetch.mjs");
const candidate = join(here, "candidate-dmg.sh");
const work = mkdtempSync(join(tmpdir(), "artifact-entry-fetch-"));
after(() => rmSync(work, { recursive: true, force: true }));

function bytes(length, seed) {
  const out = Buffer.alloc(length);
  let state = seed >>> 0;
  for (let i = 0; i < length; i++) {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    out[i] = state >>> 24;
  }
  return out;
}

const DMG = bytes(3 * 1024 * 1024 + 4321, 7);
const SPARKLE = bytes(1024 * 1024, 11);
const SYMBOLS = bytes(300 * 1024, 13);
const DMG_NAME = "Ardia-0.2.51-nightly.6.dmg";

function pythonZip(name, { method, comment = "" }) {
  const path = join(work, name);
  const inputs = { [DMG_NAME]: DMG, "Ardia-0.2.51-nightly.6.zip": SPARKLE, "symbols/Ardia.dSYM.zip": SYMBOLS, "Ardia-0.2.51-nightly.6.delta": bytes(5000, 17) };
  const sources = Object.entries(inputs).map(([entry, data], index) => {
    const source = join(work, `${name}.${index}.bin`);
    writeFileSync(source, data);
    return [entry, source];
  });
  const program = [
    "import json, sys, zipfile",
    "path, method, comment, entries = sys.argv[1], sys.argv[2], sys.argv[3], json.loads(sys.argv[4])",
    "compression = zipfile.ZIP_STORED if method == 'store' else zipfile.ZIP_DEFLATED",
    "with zipfile.ZipFile(path, 'w', compression) as archive:",
    "    archive.comment = bytes.fromhex(comment)",
    "    for entry, source in entries:",
    "        archive.write(source, entry)",
  ].join("\n");
  const result = spawnSync("python3", ["-I", "-c", program, path, method, Buffer.from(comment, "latin1").toString("hex"), JSON.stringify(sources)], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  return readFileSync(path);
}

function zip64(entries) {
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const { name, data } of entries) {
    const nameBytes = Buffer.from(name);
    const sum = crc32(data) >>> 0;
    const localExtra = Buffer.alloc(20);
    localExtra.writeUInt16LE(0x0001, 0);
    localExtra.writeUInt16LE(16, 2);
    localExtra.writeBigUInt64LE(BigInt(data.length), 4);
    localExtra.writeBigUInt64LE(BigInt(data.length), 12);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(45, 4);
    local.writeUInt16LE(0, 8);
    local.writeUInt16LE(0x21, 12);
    local.writeUInt32LE(sum, 14);
    local.writeUInt32LE(0xffffffff, 18);
    local.writeUInt32LE(0xffffffff, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    local.writeUInt16LE(localExtra.length, 28);
    const centralExtra = Buffer.alloc(28);
    centralExtra.writeUInt16LE(0x0001, 0);
    centralExtra.writeUInt16LE(24, 2);
    centralExtra.writeBigUInt64LE(BigInt(data.length), 4);
    centralExtra.writeBigUInt64LE(BigInt(data.length), 12);
    centralExtra.writeBigUInt64LE(BigInt(offset), 20);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(45, 4);
    central.writeUInt16LE(45, 6);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(0x21, 14);
    central.writeUInt32LE(sum, 16);
    central.writeUInt32LE(0xffffffff, 20);
    central.writeUInt32LE(0xffffffff, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt16LE(centralExtra.length, 30);
    central.writeUInt32LE(0xffffffff, 42);
    const record = Buffer.concat([local, nameBytes, localExtra, data]);
    locals.push(record);
    centrals.push(Buffer.concat([central, nameBytes, centralExtra]));
    offset += record.length;
  }
  const directory = Buffer.concat(centrals);
  const end64 = Buffer.alloc(56);
  end64.writeUInt32LE(0x06064b50, 0);
  end64.writeBigUInt64LE(44n, 4);
  end64.writeUInt16LE(45, 12);
  end64.writeUInt16LE(45, 14);
  end64.writeBigUInt64LE(BigInt(entries.length), 24);
  end64.writeBigUInt64LE(BigInt(entries.length), 32);
  end64.writeBigUInt64LE(BigInt(directory.length), 40);
  end64.writeBigUInt64LE(BigInt(offset), 48);
  const locator = Buffer.alloc(20);
  locator.writeUInt32LE(0x07064b50, 0);
  locator.writeBigUInt64LE(BigInt(offset + directory.length), 8);
  locator.writeUInt32LE(1, 16);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(0xffff, 8);
  end.writeUInt16LE(0xffff, 10);
  end.writeUInt32LE(0xffffffff, 12);
  end.writeUInt32LE(0xffffffff, 16);
  return Buffer.concat([...locals, directory, end64, locator, end]);
}

const STORED = pythonZip("stored.zip", { method: "store" });
const DEFLATED = pythonZip("deflated.zip", { method: "deflate" });
const COMMENTED = pythonZip("commented.zip", { method: "store", comment: `release PK\x05\x06${"\0".repeat(18)} tail` });
const ZIP64 = zip64([{ name: "Ardia-0.2.51-nightly.6.zip", data: SPARKLE }, { name: DMG_NAME, data: DMG }, { name: "symbols/Ardia.dSYM.zip", data: SYMBOLS }]);

function serve(data, options = {}) {
  const state = { requests: [], token: "a", served: 0, cut: new Set(), ...options };
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://x");
    state.requests.push({ path: url.pathname, token: url.searchParams.get("t"), range: req.headers.range ?? null });
    if (state.rotateAfter && state.requests.length === state.rotateAfter) state.token = "b";
    if (url.searchParams.get("t") !== state.token) {
      res.writeHead(403).end("expired");
      return;
    }
    const match = /^bytes=(\d+)-(\d+)$/.exec(req.headers.range ?? "");
    if (!match || state.ignoreRange) {
      res.writeHead(200, { "content-length": data.length });
      res.end(data);
      return;
    }
    const start = Number(match[1]);
    const end = Math.min(Number(match[2]), data.length - 1);
    if (start >= data.length) {
      res.writeHead(416, { "content-range": `bytes */${data.length}` }).end();
      return;
    }
    let body = Buffer.from(data.subarray(start, end + 1));
    if (state.corruptAt >= start && state.corruptAt <= end) body[state.corruptAt - start] ^= 0xff;
    res.writeHead(206, { "content-range": `bytes ${start}-${end}/${data.length}`, "content-length": body.length });
    if (state.cutLargerThan && body.length > state.cutLargerThan && !state.cut.has(start)) {
      state.cut.add(start);
      const half = body.subarray(0, Math.floor(body.length / 2));
      state.served += half.length;
      res.write(half, () => res.socket.destroy());
      return;
    }
    state.served += body.length;
    res.end(body);
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => {
    state.base = `http://127.0.0.1:${server.address().port}`;
    state.url = () => `${state.base}/artifact.zip?t=${state.token}`;
    state.close = () => new Promise((done) => { server.closeAllConnections(); server.close(done); });
    resolve(state);
  }));
}

const quick = { streams: 8, chunkSize: 256 * 1024, retries: 4, backoffMs: 1, sleep: async () => {} };

async function fetchFrom(zip, options = {}, fetchOptions = {}) {
  const server = await serve(zip, options);
  const outDir = mkdtempSync(join(work, "out-"));
  let resolutions = 0;
  const source = new RangeSource({ resolveUrl: () => { resolutions++; return server.url(); }, backoffMs: 1, sleep: async () => {} });
  try {
    const result = await fetchEntry(source, { glob: "Ardia-*.dmg", outDir, ...quick, ...fetchOptions });
    return { result, server, outDir, resolutions };
  } catch (error) {
    return { error, server, outDir, resolutions };
  } finally {
    await server.close();
  }
}

test("a stored DMG comes out byte for byte from its exact range, and nothing else in the zip is downloaded", async () => {
  const { result, server, outDir, error } = await fetchFrom(STORED);
  assert.equal(error, undefined, error?.stack);
  assert.equal(result.path, join(outDir, DMG_NAME));
  assert.ok(readFileSync(result.path).equals(DMG));
  assert.deepEqual(readdirSync(outDir), [DMG_NAME]);
  const at = STORED.indexOf(DMG.subarray(0, 64));
  assert.equal(result.entry.dataStart, at);
  assert.equal(result.entry.size, DMG.length);
  const overhead = server.served - DMG.length;
  assert.ok(overhead >= 0 && overhead < 70 * 1024, `fetched ${overhead} bytes beyond the DMG`);
  assert.ok(server.served < STORED.length / 1.3, `fetched ${server.served} of the zip's ${STORED.length} bytes`);
  const dataRanges = server.requests.map((entry) => entry.range).filter((range) => Number(/bytes=(\d+)/.exec(range)[1]) >= at && Number(/-(\d+)$/.exec(range)[1]) < at + DMG.length);
  assert.equal(dataRanges.length, Math.ceil(DMG.length / quick.chunkSize));
});

test("parallel whole-artifact downloads verify every byte before exposing the archive", async () => {
  const digest = createHash("sha256").update(STORED).digest("hex");
  for (const options of [{}, { corruptAt: STORED.length - 1 }, { ignoreRange: true }]) {
    const server = await serve(STORED, options);
    const dir = mkdtempSync(join(work, "verified-"));
    const path = join(dir, "artifact.zip");
    const source = new RangeSource({ resolveUrl: server.url });
    try {
      const fetch = (hash) => fetchVerifiedArtifact(source, path, hash, quick);
      await assert.rejects(fetch(""), /missing artifact SHA-256/);
      if (options.ignoreRange) await assert.rejects(fetch(digest), FallbackError);
      else if (options.corruptAt) await assert.rejects(fetch(digest), /SHA-256 mismatch/);
      else {
        await fetch("sha256:" + digest);
        assert.deepEqual(readFileSync(path), STORED);
        assert.ok(server.requests.length > 2);
        continue;
      }
      assert.deepEqual(readdirSync(dir), []);
    } finally {
      await server.close();
    }
  }
});

test("parallel streams resume each broken chunk where it stopped instead of starting it over", async () => {
  const { result, server, error } = await fetchFrom(STORED, { cutLargerThan: 64 * 1024 });
  assert.equal(error, undefined, error?.stack);
  assert.ok(readFileSync(result.path).equals(DMG));
  const at = result.entry.dataStart;
  const starts = server.requests.map((entry) => Number(/bytes=(\d+)/.exec(entry.range ?? "bytes=0")[1]) - at).filter((offset) => offset >= 0 && offset < DMG.length);
  const midChunk = starts.filter((offset) => offset % quick.chunkSize !== 0);
  assert.ok(midChunk.length >= Math.ceil(DMG.length / quick.chunkSize), `resumed only ${midChunk.length} chunks mid-way`);
  assert.ok(server.served - DMG.length < 140 * 1024, `re-fetched ${server.served - DMG.length} bytes`);
});

test("a byte flipped in transit fails the CRC32 check and leaves no file behind", async () => {
  const at = STORED.indexOf(DMG.subarray(0, 64));
  const { error, outDir } = await fetchFrom(STORED, { corruptAt: at + 1_000_000 });
  assert.match(error?.message ?? "", /CRC32 is [0-9a-f]{8}, the zip says [0-9a-f]{8}/);
  assert.ok(!(error instanceof FallbackError));
  assert.deepEqual(readdirSync(outDir), []);
});

test("an expired signed URL is resolved again once, not once per stream", async () => {
  const { result, error, resolutions } = await fetchFrom(STORED, { rotateAfter: 4 });
  assert.equal(error, undefined, error?.stack);
  assert.ok(readFileSync(result.path).equals(DMG));
  assert.equal(resolutions, 2);
});

test("a compressed DMG asks for the whole-artifact fallback before downloading any of it", async () => {
  const { error, server, outDir } = await fetchFrom(DEFLATED);
  assert.ok(error instanceof FallbackError, error?.stack);
  assert.match(error.message, /Ardia-0\.2\.51-nightly\.6\.dmg is compressed \(method 8\), not stored/);
  assert.ok(server.served < 70 * 1024, `fetched ${server.served} bytes`);
  assert.deepEqual(readdirSync(outDir), []);
});

test("a server that ignores Range asks for the fallback", async () => {
  const { error } = await fetchFrom(STORED, { ignoreRange: true });
  assert.ok(error instanceof FallbackError, error?.stack);
  assert.match(error.message, /ignores Range requests/);
});

test("a zip with no matching entry asks for the fallback", async () => {
  const { error } = await fetchFrom(STORED, {}, { glob: "Ardia-*.pkg" });
  assert.ok(error instanceof FallbackError, error?.stack);
  assert.match(error.message, /no entry matches Ardia-\*\.pkg/);
});

test("ZIP64 sizes, offsets and end records are read from their extra fields and records", async () => {
  writeFileSync(join(work, "zip64.zip"), ZIP64);
  const reread = spawnSync("python3", ["-I", "-c", "import sys, zipfile; z = zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print(len(z.read(sys.argv[2])))", join(work, "zip64.zip"), DMG_NAME], { encoding: "utf8" });
  assert.equal(reread.status, 0, reread.stderr);
  assert.equal(reread.stdout.trim(), String(DMG.length));
  const { result, error } = await fetchFrom(ZIP64);
  assert.equal(error, undefined, error?.stack);
  assert.ok(readFileSync(result.path).equals(DMG));
  assert.equal(result.entry.localHeaderOffset, 30 + "Ardia-0.2.51-nightly.6.zip".length + 20 + SPARKLE.length);
});

test("an end-record signature inside the archive comment isn't mistaken for the real one", async () => {
  const { result, error } = await fetchFrom(COMMENTED);
  assert.equal(error, undefined, error?.stack);
  assert.ok(readFileSync(result.path).equals(DMG));
});

test("zip structure that doesn't add up is refused instead of read past", () => {
  assert.throws(() => findEndOfCentralDirectory(Buffer.alloc(100), 0), /not a zip/);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt32LE(0xffffffff, 16);
  assert.throws(() => findEndOfCentralDirectory(end, 0), /marks ZIP64 fields but has no ZIP64 locator/);
  const multi = Buffer.alloc(22);
  multi.writeUInt32LE(0x06054b50, 0);
  multi.writeUInt16LE(1, 4);
  assert.throws(() => findEndOfCentralDirectory(multi, 0), FallbackError);
  assert.throws(() => parseCentralDirectory(Buffer.from("PK\x01\x02short"), 1), /breaks at byte 0/);
  const stored = STORED.subarray(STORED.lastIndexOf(Buffer.from([0x50, 0x4b, 0x01, 0x02]), STORED.length));
  const truncated = Buffer.from(stored.subarray(0, 46 + 4));
  truncated.writeUInt16LE(500, 28);
  assert.throws(() => parseCentralDirectory(truncated), /runs past its end/);
});

test("a zip whose central directory sits beyond the tail is read with one extra range", async () => {
  const entries = Array.from({ length: 1500 }, (_, index) => ({ name: `deltas/${"d".repeat(40)}-${index}.delta`, data: Buffer.from([index & 0xff]) }));
  const big = zip64([...entries, { name: DMG_NAME, data: DMG }]);
  const server = await serve(big);
  try {
    const entry = await locateEntry(new RangeSource({ resolveUrl: server.url }), "Ardia-*.dmg");
    assert.equal(entry.name, DMG_NAME);
    assert.equal(entry.size, DMG.length);
    assert.equal(server.requests.length, 4);
  } finally {
    await server.close();
  }
});

test("the small helpers read ranges, globs, chunk plans and arguments exactly", () => {
  assert.deepEqual(contentRange("bytes 5-9/100"), { start: 5, end: 9, total: 100 });
  assert.deepEqual(contentRange("bytes 5-9/*"), { start: 5, end: 9, total: null });
  assert.equal(contentRange("items 1-2/3"), null);
  assert.ok(globToRegExp("Ardia-*.dmg").test("Ardia-0.2.51-nightly.6.dmg"));
  assert.ok(!globToRegExp("Ardia-*.dmg").test("sub/Ardia-1.dmg"));
  assert.ok(!globToRegExp("Ardia-*.dmg").test("Ardia-1.dmg.zip"));
  assert.ok(!globToRegExp("Ardia-*.dmg").test("ArdiaX1Xdmg"));
  assert.deepEqual(planChunks(100, 25, 10), [{ offset: 0, length: 10, sourceStart: 100 }, { offset: 10, length: 10, sourceStart: 110 }, { offset: 20, length: 5, sourceStart: 120 }]);
  assert.deepEqual(planChunks(0, 0, 10), []);
  assert.equal(parseArgs(["--out", "d", "--match", "*.dmg", "--run", "1"]).streams, 16);
  assert.throws(() => parseArgs(["--out", "d", "--match", "*.dmg"]), /exactly one of --run or --url/);
  assert.throws(() => parseArgs(["--out", "d", "--match", "*.dmg", "--run", "1", "--url", "u"]), /exactly one of --run or --url/);
  assert.throws(() => parseArgs(["--out", "d", "--match", "*.dmg", "--run", "1", "--streams", "0"]), /--streams needs a whole number/);
  assert.throws(() => parseArgs(["--bogus"]), /unknown or incomplete option --bogus/);
});

function runNode(args, env) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, ["--no-warnings", script, ...args], { env: { ...process.env, ...env } });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (part) => { stdout += part; });
    child.stderr.on("data", (part) => { stderr += part; });
    child.on("close", (status) => resolve({ status, stdout, stderr }));
  });
}

function runBash(args, env) {
  return new Promise((resolve) => {
    const child = spawn("bash", [candidate, ...args], { env: { ...process.env, ...env } });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (part) => { stdout += part; });
    child.stderr.on("data", (part) => { stderr += part; });
    child.on("close", (status) => resolve({ status, stdout, stderr }));
  });
}

async function fakeGitHub(zipServer, { failFirst = 0, zipFailures = [], listed = "release" } = {}) {
  const seen = [];
  const zipAnswers = [...zipFailures];
  const server = http.createServer((req, res) => {
    seen.push({ url: req.url, auth: req.headers.authorization });
    if (seen.length <= failFirst) return res.writeHead(502).end();
    if (req.url.endsWith("/zip") && zipAnswers.length) return res.writeHead(zipAnswers.shift()).end();
    if (req.headers.authorization !== "Bearer test-token") return res.writeHead(401).end();
    if (req.url.startsWith("/repos/o/r/actions/runs/77/artifacts?name=")) {
      res.writeHead(200, { "content-type": "application/json" });
      return res.end(JSON.stringify({ artifacts: [{ id: 9, name: listed, expired: true }, { id: 5, name: listed, expired: false }, { id: 6, name: "release-linux", expired: false }] }));
    }
    if (req.url === "/repos/o/r/actions/artifacts/5/zip") return res.writeHead(302, { location: zipServer.url() }).end();
    res.writeHead(404).end();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { api: `http://127.0.0.1:${server.address().port}`, seen, close: () => new Promise((done) => { server.closeAllConnections(); server.close(done); }) };
}

test("the signed artifact ID goes directly to the authenticated redirect", async (t) => {
  const github = await fakeGitHub({ url: () => "https://example.org/zip" });
  t.after(github.close);
  const resolve = artifactResolver({ repo: "o/r", run: "77", artifact: "release", id: "5", env: { GITHUB_API_URL: github.api, GH_TOKEN: "test-token" } });
  assert.equal(await resolve(), "https://example.org/zip");
  assert.deepEqual(github.seen, [{ url: "/repos/o/r/actions/artifacts/5/zip", auth: "Bearer test-token" }]);
});

test("the CLI resolves the live artifact's signed redirect through the API, past a GitHub blip, and fetches only the DMG", async () => {
  const zipServer = await serve(STORED);
  const github = await fakeGitHub(zipServer, { failFirst: 1 });
  const out = join(work, "cli-out");
  try {
    const run = await runNode(["--run", "77", "--repo", "o/r", "--out", out, "--match", "Ardia-*.dmg", "--chunk-mb", "1", "--streams", "4"], { GITHUB_API_URL: github.api, GH_TOKEN: "test-token" });
    assert.equal(run.status, 0, run.stderr);
    assert.equal(run.stdout.trim(), join(out, DMG_NAME));
    assert.ok(readFileSync(join(out, DMG_NAME)).equals(DMG));
    assert.match(run.stderr, /Ardia-0\.2\.51-nightly\.6\.dmg: 3\.2 of the zip's \d+\.\d MB in [\d.]+ s \([\d.]+ MB\/s, 4 streams\), CRC32 [0-9a-f]{8} matches/);
    assert.ok(github.seen.some((entry) => entry.url === "/repos/o/r/actions/artifacts/5/zip"));
    assert.equal(github.seen.filter((entry) => entry.url.includes("/runs/77/artifacts")).length, 2);
  } finally {
    await github.close();
    await zipServer.close();
  }
});

test("a temporary failure of the artifact's redirect is retried, while a lasting refusal asks for the fallback", async () => {
  const zipServer = await serve(STORED);
  const flaky = await fakeGitHub(zipServer, { zipFailures: [502, 503] });
  const refused = await fakeGitHub(zipServer, { zipFailures: [404, 404, 404] });
  try {
    const retried = await runNode(["--run", "77", "--repo", "o/r", "--out", join(work, "zip-flaky"), "--match", "Ardia-*.dmg"], { GITHUB_API_URL: flaky.api, GH_TOKEN: "test-token" });
    assert.equal(retried.status, 0, retried.stderr);
    assert.ok(readFileSync(join(work, "zip-flaky", DMG_NAME)).equals(DMG));
    assert.equal(flaky.seen.filter((entry) => entry.url.endsWith("/zip")).length, 3);
    const fallback = await runNode(["--run", "77", "--repo", "o/r", "--out", join(work, "zip-refused"), "--match", "Ardia-*.dmg"], { GITHUB_API_URL: refused.api, GH_TOKEN: "test-token" });
    assert.equal(fallback.status, EXIT_FALLBACK, fallback.stderr);
    assert.match(fallback.stderr, /the artifact download answered 404 without a redirect/);
    assert.equal(refused.seen.filter((entry) => entry.url.endsWith("/zip")).length, 1);
  } finally {
    await flaky.close();
    await refused.close();
    await zipServer.close();
  }
});

test("two overlapping fetches into one folder each write their own unfinished file and both finish whole", async () => {
  const server = await serve(STORED);
  const outDir = mkdtempSync(join(work, "overlap-"));
  const fetchOnce = () => fetchEntry(new RangeSource({ resolveUrl: server.url, backoffMs: 1, sleep: async () => {} }), { glob: "Ardia-*.dmg", outDir, ...quick });
  try {
    const results = await Promise.allSettled([fetchOnce(), fetchOnce()]);
    assert.deepEqual(results.map((result) => result.status), ["fulfilled", "fulfilled"], results.map((result) => result.reason?.message).join("; "));
    assert.ok(readFileSync(join(outDir, DMG_NAME)).equals(DMG));
    assert.deepEqual(readdirSync(outDir), [DMG_NAME]);
  } finally {
    await server.close();
  }
});

test("the CLI exits 3 for the fallback cases and 1 for a corrupt download", async () => {
  const deflated = await serve(DEFLATED);
  const corrupt = await serve(STORED, { corruptAt: STORED.indexOf(DMG.subarray(0, 64)) + 10 });
  try {
    const fallback = await runNode(["--url", deflated.url(), "--out", join(work, "cli-deflated"), "--match", "Ardia-*.dmg"], {});
    assert.equal(fallback.status, EXIT_FALLBACK, fallback.stderr);
    assert.match(fallback.stderr, /compressed \(method 8\)/);
    const broken = await runNode(["--url", corrupt.url(), "--out", join(work, "cli-corrupt"), "--match", "Ardia-*.dmg", "--retries", "0"], {});
    assert.equal(broken.status, 1, broken.stderr);
    assert.match(broken.stderr, /CRC32/);
    const usage = await runNode(["--out", "x"], {});
    assert.equal(usage.status, 64);
  } finally {
    await deflated.close();
    await corrupt.close();
  }
});

function ghStub(dir, listed) {
  const bin = join(dir, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "gh"), `#!/usr/bin/env bash\nprintf '%s\\n' "$*" >> "${join(dir, "gh-calls")}"\nwhile [ $# -gt 0 ]; do [ "$1" = -n ] && name="$2"; [ "$1" = -D ] && out="$2"; shift; done\n[ "$name" = "${listed}" ] || { echo "no artifact matches $name" >&2; exit 1; }\nmkdir -p "$out"\nprintf 'whole' > "$out/${DMG_NAME}"\nprintf 'sparkle' > "$out/Ardia.zip"\n`);
  chmodSync(join(bin, "gh"), 0o755);
  return bin;
}

test("candidate-dmg.sh takes the range path when it applies and falls back to gh run download when it doesn't", async () => {
  for (const listed of ["release-dmg", "release"]) {
    for (const [method, zip, expectGh] of [["stored", STORED, false], ["deflated", DEFLATED, true]]) {
      const label = `${listed} ${method}`;
      const dir = mkdtempSync(join(work, `candidate-${listed}-${method}-`));
      const bin = ghStub(dir, listed);
      mkdirSync(join(dir, "artifact"));
      writeFileSync(join(dir, "artifact", DMG_NAME), "stale from an earlier attempt");
      const zipServer = await serve(zip);
      const github = await fakeGitHub(zipServer, { listed });
      try {
        const run = await runBash(["77", join(dir, "artifact"), "--repo", "o/r"], { PATH: `${bin}:${process.env.PATH}`, GITHUB_API_URL: github.api, GH_TOKEN: "test-token" });
        assert.equal(run.status, 0, `${label}: ${run.stderr}`);
        assert.equal(run.stdout.trim(), join(dir, "artifact", DMG_NAME), label);
        const lookups = github.seen.filter((entry) => entry.url.includes("/runs/77/artifacts?")).map((entry) => new URL(entry.url, "http://x").searchParams.get("name"));
        assert.equal(lookups[0], "release-dmg", label);
        if (listed === "release") assert.match(run.stderr, /range fetch from run 77's release-dmg artifact didn't apply \(exit 3\)/, label);
        const calls = existsSync(join(dir, "gh-calls")) ? readFileSync(join(dir, "gh-calls"), "utf8") : "";
        if (expectGh) {
          const names = [...calls.matchAll(/^run download 77 -R o\/r -n (\S+) -D .*artifact\/whole\.\w+\/\1$/gm)].map((match) => match[1]);
          assert.deepEqual(names, listed === "release" ? ["release-dmg", "release"] : ["release-dmg"], label);
          assert.match(run.stderr, new RegExp(`range fetch from run 77's ${listed} artifact didn't apply \\(exit 3\\)`), label);
          assert.equal(readFileSync(run.stdout.trim(), "utf8"), "whole");
          assert.deepEqual(readdirSync(join(dir, "artifact")), [DMG_NAME]);
        } else {
          assert.equal(calls, "", label);
          assert.ok(readFileSync(run.stdout.trim()).equals(DMG), label);
        }
      } finally {
        await github.close();
        await zipServer.close();
      }
    }
  }
});

test("candidate-dmg.sh exits 10 when the fallback artifact has no DMG either", async () => {
  const dir = mkdtempSync(join(work, "candidate-empty-"));
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "gh"), "#!/usr/bin/env bash\nexit 0\n");
  chmodSync(join(bin, "gh"), 0o755);
  const run = await runBash(["77", join(dir, "artifact")], { PATH: `${bin}:${process.env.PATH}`, GITHUB_API_URL: "http://127.0.0.1:9", GH_TOKEN: "test-token" });
  assert.equal(run.status, 10, run.stderr);
  assert.match(run.stderr, /couldn't resolve run 77's release-dmg artifact after 3 tries/);
  assert.match(run.stderr, /couldn't resolve run 77's release artifact after 3 tries/);
  assert.deepEqual(readdirSync(join(dir, "artifact")), []);
  assert.match(run.stderr, /run 77's release-dmg artifact has no Ardia-\*\.dmg/);
  assert.match(run.stderr, /run 77's release artifact has no Ardia-\*\.dmg/);
});
