#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { createReadStream, existsSync, realpathSync } from "node:fs";
import { mkdir, open, rename, rm, stat } from "node:fs/promises";
import http from "node:http";
import https from "node:https";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import { crc32 } from "node:zlib";

const USAGE = `node scripts/release/artifact-entry-fetch.mjs --out <dir> --match <glob> (--run <id> [--repo <owner/name>] [--artifact <name>] | --url <zip url>)
  [--streams <n>] [--chunk-mb <n>] [--retries <n>]

Fetches one stored (uncompressed) entry out of a GitHub Actions artifact zip without downloading the rest:
reads the zip's central directory with HTTP Range requests (ZIP64 too), then pulls only that entry's bytes over
parallel IPv4 Range streams, resuming each chunk where it broke off, and checks the exact size and CRC32.
Prints the fetched file's path. Exits 0 on success, 3 when this can't apply (no Range support, the entry is
compressed, encrypted or absent: download the whole artifact instead), 1 on any other failure, 64 on bad usage.`;

export const EXIT_FALLBACK = 3;

const EOCD_SIG = 0x06054b50;
const ZIP64_LOCATOR_SIG = 0x07064b50;
const ZIP64_EOCD_SIG = 0x06064b50;
const CENTRAL_SIG = 0x02014b50;
const LOCAL_SIG = 0x04034b50;
const EOCD_SIZE = 22;
const ZIP64_LOCATOR_SIZE = 20;
const ZIP64_EOCD_SIZE = 56;
const CENTRAL_SIZE = 46;
const LOCAL_SIZE = 30;
const MAX_COMMENT = 0xffff;
const MAX_CENTRAL_DIRECTORY = 256 * 1024 * 1024;

export class FallbackError extends Error {}

function safeNumber(value, what) {
  if (value > BigInt(Number.MAX_SAFE_INTEGER)) throw new Error(`the zip's ${what} (${value}) is past what this reader handles`);
  return Number(value);
}

export function tailLength(total) {
  return Math.min(total, EOCD_SIZE + MAX_COMMENT + ZIP64_LOCATOR_SIZE + ZIP64_EOCD_SIZE);
}

export function findEndOfCentralDirectory(tail, tailStart) {
  for (let at = tail.length - EOCD_SIZE; at >= 0; at--) {
    if (tail.readUInt32LE(at) !== EOCD_SIG) continue;
    const commentLength = tail.readUInt16LE(at + 20);
    if (at + EOCD_SIZE + commentLength !== tail.length) continue;
    const record = {
      offset: tailStart + at,
      disk: tail.readUInt16LE(at + 4),
      centralDisk: tail.readUInt16LE(at + 6),
      entries: tail.readUInt16LE(at + 10),
      centralSize: tail.readUInt32LE(at + 12),
      centralOffset: tail.readUInt32LE(at + 16),
    };
    const needsZip64 = record.entries === 0xffff || record.centralSize === 0xffffffff || record.centralOffset === 0xffffffff || record.disk === 0xffff || record.centralDisk === 0xffff;
    const locatorAt = at - ZIP64_LOCATOR_SIZE;
    const hasLocator = locatorAt >= 0 && tail.readUInt32LE(locatorAt) === ZIP64_LOCATOR_SIG;
    if (hasLocator) {
      record.zip64Offset = safeNumber(tail.readBigUInt64LE(locatorAt + 8), "ZIP64 end record offset");
      if (tail.readUInt32LE(locatorAt + 16) > 1) throw new FallbackError("the zip spans several disks");
    } else if (needsZip64) {
      throw new Error("the zip's end record marks ZIP64 fields but has no ZIP64 locator");
    } else if (record.disk !== 0 || record.centralDisk !== 0) {
      throw new FallbackError("the zip spans several disks");
    }
    return record;
  }
  throw new Error("no end-of-central-directory record in the zip's last bytes: not a zip");
}

export function parseZip64EndRecord(buffer) {
  if (buffer.length < ZIP64_EOCD_SIZE || buffer.readUInt32LE(0) !== ZIP64_EOCD_SIG) throw new Error("the ZIP64 locator doesn't point at a ZIP64 end record");
  if (buffer.readUInt32LE(16) !== 0 || buffer.readUInt32LE(20) !== 0) throw new FallbackError("the zip spans several disks");
  return {
    entries: safeNumber(buffer.readBigUInt64LE(32), "entry count"),
    centralSize: safeNumber(buffer.readBigUInt64LE(40), "central directory size"),
    centralOffset: safeNumber(buffer.readBigUInt64LE(48), "central directory offset"),
  };
}

function zip64Extra(extra, wants) {
  let at = 0;
  while (at + 4 <= extra.length) {
    const id = extra.readUInt16LE(at);
    const size = extra.readUInt16LE(at + 2);
    const body = at + 4;
    if (body + size > extra.length) break;
    if (id === 0x0001) {
      const values = {};
      let cursor = body;
      for (const field of ["uncompressedSize", "compressedSize", "localHeaderOffset"]) {
        if (!wants[field]) continue;
        if (cursor + 8 > body + size) throw new Error(`a ZIP64 extra field is missing its ${field}`);
        values[field] = safeNumber(extra.readBigUInt64LE(cursor), field);
        cursor += 8;
      }
      return values;
    }
    at = body + size;
  }
  if (Object.values(wants).some(Boolean)) throw new Error("an entry marks ZIP64 sizes but has no ZIP64 extra field");
  return {};
}

export function parseCentralDirectory(buffer, expectedEntries) {
  const entries = [];
  let at = 0;
  while (at < buffer.length) {
    if (at + CENTRAL_SIZE > buffer.length || buffer.readUInt32LE(at) !== CENTRAL_SIG) throw new Error(`the central directory breaks at byte ${at}`);
    const nameLength = buffer.readUInt16LE(at + 28);
    const extraLength = buffer.readUInt16LE(at + 30);
    const commentLength = buffer.readUInt16LE(at + 32);
    const end = at + CENTRAL_SIZE + nameLength + extraLength + commentLength;
    if (end > buffer.length) throw new Error(`the central directory entry at byte ${at} runs past its end`);
    const entry = {
      flags: buffer.readUInt16LE(at + 8),
      method: buffer.readUInt16LE(at + 10),
      crc32: buffer.readUInt32LE(at + 16),
      compressedSize: buffer.readUInt32LE(at + 20),
      uncompressedSize: buffer.readUInt32LE(at + 24),
      disk: buffer.readUInt16LE(at + 34),
      localHeaderOffset: buffer.readUInt32LE(at + 42),
      name: buffer.toString("utf8", at + CENTRAL_SIZE, at + CENTRAL_SIZE + nameLength),
    };
    Object.assign(entry, zip64Extra(buffer.subarray(at + CENTRAL_SIZE + nameLength, at + CENTRAL_SIZE + nameLength + extraLength), {
      uncompressedSize: entry.uncompressedSize === 0xffffffff,
      compressedSize: entry.compressedSize === 0xffffffff,
      localHeaderOffset: entry.localHeaderOffset === 0xffffffff,
    }));
    entries.push(entry);
    at = end;
  }
  if (expectedEntries !== undefined && entries.length !== expectedEntries) throw new Error(`the central directory lists ${entries.length} entries, the end record says ${expectedEntries}`);
  return entries;
}

export function globToRegExp(glob) {
  const escaped = glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, "[^/]*").replace(/\?/g, "[^/]");
  return new RegExp(`^${escaped}$`);
}

export function pickEntry(entries, glob) {
  const pattern = globToRegExp(glob);
  const matches = entries.filter((entry) => pattern.test(entry.name)).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  if (matches.length === 0) throw new FallbackError(`no entry matches ${glob}`);
  const entry = matches[0];
  if (entry.flags & 0x1) throw new FallbackError(`${entry.name} is encrypted`);
  if (entry.method !== 0) throw new FallbackError(`${entry.name} is compressed (method ${entry.method}), not stored`);
  if (entry.compressedSize !== entry.uncompressedSize) throw new Error(`${entry.name} is stored but its sizes differ (${entry.compressedSize} vs ${entry.uncompressedSize})`);
  if (entry.disk !== 0 && entry.disk !== 0xffff) throw new FallbackError(`${entry.name} sits on another disk`);
  return entry;
}

export function entryDataOffset(localHeader, entry) {
  if (localHeader.length < LOCAL_SIZE || localHeader.readUInt32LE(0) !== LOCAL_SIG) throw new Error(`no local file header at ${entry.name}'s offset ${entry.localHeaderOffset}`);
  const nameLength = localHeader.readUInt16LE(26);
  const extraLength = localHeader.readUInt16LE(28);
  if (localHeader.readUInt16LE(8) !== entry.method) throw new Error(`${entry.name}'s local header names another compression method`);
  if (localHeader.length >= LOCAL_SIZE + nameLength) {
    const localName = localHeader.toString("utf8", LOCAL_SIZE, LOCAL_SIZE + nameLength);
    if (localName !== entry.name) throw new Error(`the local header at ${entry.localHeaderOffset} is ${localName}, not ${entry.name}`);
  }
  return entry.localHeaderOffset + LOCAL_SIZE + nameLength + extraLength;
}

export function contentRange(header) {
  const match = /^bytes (\d+)-(\d+)\/(\d+|\*)$/.exec(header ?? "");
  if (!match) return null;
  return { start: Number(match[1]), end: Number(match[2]), total: match[3] === "*" ? null : Number(match[3]) };
}

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

class HttpStatusError extends Error {
  constructor(status, url) {
    super(`HTTP ${status} from ${new URL(url).host}`);
    this.status = status;
  }
}

function transport(url) {
  return new URL(url).protocol === "http:" ? http : https;
}

export function request(url, { headers = {}, family = 4, timeoutMs = 30_000, method = "GET" } = {}) {
  return new Promise((resolve, reject) => {
    const req = transport(url).request(url, { method, headers: { "user-agent": "ardia-artifact-entry-fetch", ...headers }, family, timeout: timeoutMs }, resolve);
    req.on("timeout", () => req.destroy(new Error(`no answer from ${new URL(url).host} for ${timeoutMs} ms`)));
    req.on("error", reject);
    req.end();
  });
}

async function readBody(response, limit) {
  const parts = [];
  let length = 0;
  for await (const part of response) {
    length += part.length;
    if (length > limit) {
      response.destroy();
      throw new Error(`the answer ran past ${limit} bytes`);
    }
    parts.push(part);
  }
  return Buffer.concat(parts);
}

export class RangeSource {
  constructor({ resolveUrl, family = 4, timeoutMs = 30_000, retries = 4, backoffMs = 250, sleep = pause }) {
    this.resolveUrl = resolveUrl;
    this.family = family;
    this.timeoutMs = timeoutMs;
    this.retries = retries;
    this.backoffMs = backoffMs;
    this.sleep = sleep;
    this.url = null;
    this.refreshing = null;
    this.total = null;
  }

  async currentUrl() {
    if (!this.url) await this.refresh(null);
    return this.url;
  }

  async refresh(stale) {
    if (this.url !== stale && this.url) return this.url;
    if (!this.refreshing) {
      this.refreshing = Promise.resolve(this.resolveUrl()).then((url) => {
        this.url = url;
        this.refreshing = null;
        return url;
      }, (error) => {
        this.refreshing = null;
        throw error;
      });
    }
    return this.refreshing;
  }

  async open(start, end) {
    for (let attempt = 0; ; attempt++) {
      const url = await this.currentUrl();
      const response = await request(url, { headers: { range: `bytes=${start}-${end}` }, family: this.family, timeoutMs: this.timeoutMs });
      if (response.statusCode === 206) {
        const range = contentRange(response.headers["content-range"]);
        if (!range || range.start !== start || range.end > end) {
          response.destroy();
          throw new FallbackError(`asked for bytes ${start}-${end}, the server answered ${response.headers["content-range"] ?? "without a Content-Range"}`);
        }
        if (range.total !== null) this.total = range.total;
        return response;
      }
      response.resume();
      if (response.statusCode === 200) {
        response.destroy();
        throw new FallbackError("the server ignores Range requests");
      }
      if (response.statusCode === 416) throw new Error(`bytes ${start}-${end} lie outside the file`);
      if ((response.statusCode === 401 || response.statusCode === 403) && attempt === 0) {
        await this.refresh(url);
        continue;
      }
      throw new HttpStatusError(response.statusCode, url);
    }
  }

  async read(start, end) {
    for (let attempt = 0; ; attempt++) {
      try {
        const response = await this.open(start, end);
        const body = await readBody(response, end - start + 1);
        if (body.length !== end - start + 1) throw new Error(`asked for ${end - start + 1} bytes at ${start}, got ${body.length}`);
        return body;
      } catch (error) {
        if (error instanceof FallbackError || attempt >= this.retries) throw error;
        await this.sleep(this.backoffMs * 2 ** attempt);
      }
    }
  }

  async size() {
    if (this.total === null) await this.read(0, 0);
    if (this.total === null) throw new FallbackError("the server doesn't say how large the zip is");
    return this.total;
  }
}

export async function locateEntry(source, glob) {
  const total = await source.size();
  const tailStart = total - tailLength(total);
  const tail = await source.read(tailStart, total - 1);
  const end = findEndOfCentralDirectory(tail, tailStart);
  let directory = { entries: end.entries, centralSize: end.centralSize, centralOffset: end.centralOffset };
  if (end.zip64Offset !== undefined) {
    const record = end.zip64Offset >= tailStart && end.zip64Offset + ZIP64_EOCD_SIZE <= total
      ? tail.subarray(end.zip64Offset - tailStart, end.zip64Offset - tailStart + ZIP64_EOCD_SIZE)
      : await source.read(end.zip64Offset, end.zip64Offset + ZIP64_EOCD_SIZE - 1);
    directory = parseZip64EndRecord(record);
  }
  if (directory.centralOffset + directory.centralSize > (end.zip64Offset ?? end.offset)) throw new Error("the central directory overlaps the end record");
  if (directory.centralSize > MAX_CENTRAL_DIRECTORY) throw new Error(`the central directory is ${directory.centralSize} bytes, past the ${MAX_CENTRAL_DIRECTORY} this reads`);
  const centralEnd = directory.centralOffset + directory.centralSize;
  const central = directory.centralSize === 0
    ? Buffer.alloc(0)
    : directory.centralOffset >= tailStart && centralEnd <= total
      ? tail.subarray(directory.centralOffset - tailStart, centralEnd - tailStart)
      : await source.read(directory.centralOffset, centralEnd - 1);
  const entry = pickEntry(parseCentralDirectory(central, directory.entries), glob);
  const nameBytes = Buffer.byteLength(entry.name);
  const header = await source.read(entry.localHeaderOffset, Math.min(total, entry.localHeaderOffset + LOCAL_SIZE + nameBytes) - 1);
  const dataStart = entryDataOffset(header, entry);
  if (dataStart + entry.compressedSize > directory.centralOffset) throw new Error(`${entry.name}'s bytes run into the central directory`);
  return { ...entry, dataStart, size: entry.compressedSize, zipSize: total };
}

export function planChunks(start, length, chunkSize) {
  const chunks = [];
  for (let offset = 0; offset < length; offset += chunkSize) chunks.push({ offset, length: Math.min(chunkSize, length - offset), sourceStart: start + offset });
  return chunks;
}

export async function downloadRange(source, { start, length, path, streams = 16, chunkSize = 8 * 1024 * 1024, retries = 6, backoffMs = 250, sleep = pause, onProgress = () => {} }) {
  const file = await open(path, "w");
  let done = 0;
  try {
    await file.truncate(length);
    const queue = planChunks(start, length, chunkSize);
    const fetchChunk = async (chunk) => {
      let written = 0;
      for (let attempt = 0; ; attempt++) {
        try {
          const response = await source.open(chunk.sourceStart + written, chunk.sourceStart + chunk.length - 1);
          for await (const part of response) {
            const room = chunk.length - written;
            const piece = part.length > room ? part.subarray(0, room) : part;
            await file.write(piece, 0, piece.length, chunk.offset + written);
            written += piece.length;
            done += piece.length;
            onProgress(done, length);
            if (written === chunk.length) {
              response.destroy();
              break;
            }
          }
          if (written === chunk.length) return;
          throw new Error(`a range closed after ${written} of ${chunk.length} bytes`);
        } catch (error) {
          if (error instanceof FallbackError || attempt >= retries) throw error;
          await sleep(backoffMs * 2 ** attempt);
        }
      }
    };
    let failure = null;
    const worker = async () => {
      while (queue.length && !failure) {
        const chunk = queue.shift();
        try {
          await fetchChunk(chunk);
        } catch (error) {
          failure ??= error;
        }
      }
    };
    await Promise.all(Array.from({ length: Math.max(1, Math.min(streams, queue.length)) }, worker));
    if (failure) throw failure;
  } finally {
    await file.close();
  }
  return done;
}

export async function fetchVerifiedArtifact(source, path, digest, options = {}) {
  const expected = digest?.replace(/^sha256:/, "");
  if (!/^[a-f0-9]{64}$/.test(expected)) throw new Error("missing artifact SHA-256");
  const partial = `${path}.${randomBytes(6).toString("hex")}.part`;
  try {
    await downloadRange(source, { ...options, start: 0, length: await source.size(), path: partial });
    const hash = createHash("sha256");
    for await (const part of createReadStream(partial, { highWaterMark: 4 * 1024 * 1024 })) hash.update(part);
    if (hash.digest("hex") !== expected) throw new Error("artifact SHA-256 mismatch");
    await rename(partial, path);
  } finally {
    await rm(partial, { force: true });
  }
}

export async function fileCrc32(path) {
  let value = 0;
  for await (const part of createReadStream(path, { highWaterMark: 4 * 1024 * 1024 })) value = crc32(part, value);
  return value >>> 0;
}

export async function fetchEntry(source, { glob, outDir, streams, chunkSize, retries, backoffMs, sleep, onProgress }) {
  const entry = await locateEntry(source, glob);
  const name = basename(entry.name);
  await mkdir(outDir, { recursive: true });
  const target = join(outDir, name);
  const partial = `${target}.${process.pid}.${randomBytes(6).toString("hex")}.part`;
  try {
    await downloadRange(source, { start: entry.dataStart, length: entry.size, path: partial, streams, chunkSize, retries, backoffMs, sleep, onProgress });
    const { size } = await stat(partial);
    if (size !== entry.size) throw new Error(`${name} came out ${size} bytes, the zip says ${entry.size}`);
    const actual = await fileCrc32(partial);
    if (actual !== entry.crc32) throw new Error(`${name}'s CRC32 is ${actual.toString(16).padStart(8, "0")}, the zip says ${entry.crc32.toString(16).padStart(8, "0")}`);
    await rename(partial, target);
  } catch (error) {
    await rm(partial, { force: true });
    throw error;
  }
  return { path: target, entry };
}

function githubToken(env) {
  if (env.GH_TOKEN) return env.GH_TOKEN;
  if (env.GITHUB_TOKEN) return env.GITHUB_TOKEN;
  const result = spawnSync("gh", ["auth", "token"], { encoding: "utf8" });
  const token = result.status === 0 ? result.stdout.trim() : "";
  if (!token) throw new FallbackError("no GitHub token (GH_TOKEN, GITHUB_TOKEN or gh auth token)");
  return token;
}

export function artifactResolver({ repo, run, artifact, id, env = process.env, family = 4, attempts = 3, backoffMs = 500, sleep = pause }) {
  const api = (env.GITHUB_API_URL || "https://api.github.com").replace(/\/+$/, "");
  const token = githubToken(env);
  const headers = { authorization: `Bearer ${token}`, accept: "application/vnd.github+json", "x-github-api-version": "2022-11-28" };
  let artifactId = /^[1-9]\d*$/.test(id) ? id : null;
  const resolve = async () => {
    if (artifactId === null) {
      const response = await request(`${api}/repos/${repo}/actions/runs/${run}/artifacts?name=${encodeURIComponent(artifact)}&per_page=100`, { headers, family });
      const body = await readBody(response, 4 * 1024 * 1024);
      if (response.statusCode !== 200) throw new HttpStatusError(response.statusCode, api);
      const found = (JSON.parse(body.toString("utf8")).artifacts ?? []).filter((item) => item.name === artifact && !item.expired).sort((a, b) => b.id - a.id)[0];
      if (!found) throw new FallbackError(`run ${run} has no live ${artifact} artifact`);
      artifactId = found.id;
    }
    const response = await request(`${api}/repos/${repo}/actions/artifacts/${artifactId}/zip`, { headers, family });
    response.resume();
    const location = response.headers.location;
    if (response.statusCode === 429 || response.statusCode >= 500) throw new HttpStatusError(response.statusCode, api);
    if (response.statusCode < 300 || response.statusCode >= 400 || !location) throw new FallbackError(`the artifact download answered ${response.statusCode} without a redirect`);
    return new URL(location, api).toString();
  };
  return async () => {
    for (let attempt = 1; ; attempt++) {
      try {
        return await resolve();
      } catch (error) {
        if (error instanceof FallbackError) throw error;
        if (attempt >= attempts) throw new FallbackError(`couldn't resolve run ${run}'s ${artifact} artifact after ${attempts} tries: ${error.message}`);
        await sleep(backoffMs * 2 ** (attempt - 1));
      }
    }
  };
}

export function parseArgs(argv) {
  const options = { repo: "ardia-browser/ardia", artifact: "release", streams: 16, chunkMb: 8, retries: 6 };
  const flags = { "--out": "out", "--match": "match", "--run": "run", "--repo": "repo", "--artifact": "artifact", "--url": "url", "--streams": "streams", "--chunk-mb": "chunkMb", "--retries": "retries" };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "-h" || argv[i] === "--help") return { help: true };
    const key = flags[argv[i]];
    if (!key || i + 1 >= argv.length) throw new Error(`unknown or incomplete option ${argv[i]}`);
    options[key] = argv[++i];
  }
  for (const key of ["streams", "chunkMb", "retries"]) {
    options[key] = Number(options[key]);
    if (!Number.isInteger(options[key]) || options[key] < (key === "retries" ? 0 : 1)) throw new Error(`--${key === "chunkMb" ? "chunk-mb" : key} needs a whole number`);
  }
  if (!options.out || !options.match || (!options.run === !options.url)) throw new Error("give --out, --match and exactly one of --run or --url");
  return options;
}

export async function main(argv = process.argv.slice(2), env = process.env) {
  let options;
  try {
    options = parseArgs(argv);
  } catch (error) {
    process.stderr.write(`artifact-entry-fetch: ${error.message}\n${USAGE}\n`);
    return 64;
  }
  if (options.help) {
    process.stdout.write(`${USAGE}\n`);
    return 0;
  }
  const started = Date.now();
  let reported = started;
  try {
    const resolveUrl = options.url ? () => options.url : artifactResolver({ repo: options.repo, run: options.run, artifact: options.artifact, env });
    const source = new RangeSource({ resolveUrl, retries: options.retries });
    const { path, entry } = await fetchEntry(source, {
      glob: options.match,
      outDir: options.out,
      streams: options.streams,
      chunkSize: options.chunkMb * 1024 * 1024,
      retries: options.retries,
      onProgress: (done, total) => {
        const now = Date.now();
        if (now - reported < 15_000) return;
        reported = now;
        process.stderr.write(`artifact-entry-fetch: ${(done / 1e6).toFixed(1)} of ${(total / 1e6).toFixed(1)} MB\n`);
      },
    });
    const seconds = (Date.now() - started) / 1000;
    process.stderr.write(`artifact-entry-fetch: ${entry.name}: ${(entry.size / 1e6).toFixed(1)} of the zip's ${(entry.zipSize / 1e6).toFixed(1)} MB in ${seconds.toFixed(1)} s (${(entry.size / 1e6 / Math.max(seconds, 0.001)).toFixed(1)} MB/s, ${options.streams} streams), CRC32 ${entry.crc32.toString(16).padStart(8, "0")} matches\n`);
    process.stdout.write(`${path}\n`);
    return 0;
  } catch (error) {
    process.stderr.write(`artifact-entry-fetch: ${error.message}\n`);
    return error instanceof FallbackError ? EXIT_FALLBACK : 1;
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  process.exitCode = await main();
}
