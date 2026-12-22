import { spawnSync } from "node:child_process";
import { createWriteStream, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { gunzipSync, gzipSync } from "node:zlib";
import { BUILD_ID } from "./frames.mjs";
import { buildMap, parseMap, serializeMap } from "./symbol-map.mjs";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const TAG = /^(v\d+\.\d+\.\d+(-nightly\.\d+)?|engine-[0-9a-f]{12})$/;
const UUIDS_ASSET = /^[A-Za-z0-9._-]+-uuids\.txt$/;
const MAP_ASSET = /^[A-Za-z0-9._-]+-symbol-map\.tsv\.gz$/;
const DWARF_PATH = /^[A-Za-z0-9 ._()+-]+\.dSYM\/Contents\/Resources\/DWARF\/[A-Za-z0-9 ._()+-]+$/;
const LINUX_ARCHIVE = /^Ardia-[0-9A-Za-z.-]+-linux-(x64|arm64)-symbols\.tar\.xz$/;
const LINUX_ENGINES = { x64: "prebuilt-engines-linux.tsv", arm64: "prebuilt-engines-linux-arm64.tsv" };
const DEBUG_PATH = /^(?:ardiacore-linux-(?:x64|arm64)-symbols\/)?\.build-id\/([0-9a-f]{2})\/([0-9a-f]{38})\.debug$/;
const LINUX_DOWNLOADS = 24;

export function parseBuildIds(listing) {
  return listing.split("\n").flatMap((rel) => {
    const [, head, rest] = rel.match(DEBUG_PATH) ?? [];
    return head ? [{ uuid: head + rest, rel }] : [];
  });
}

export function parseUuids(text) {
  const rows = [];
  for (const line of text.split("\n")) {
    const [uuid, arch, rel] = line.split("\t");
    if (UUID.test(uuid ?? "") && /^[a-z0-9_]+$/.test(arch ?? "") && DWARF_PATH.test(rel ?? "") && !rel.split("/").includes("..")) rows.push({ uuid, arch, rel });
  }
  return rows;
}

function readMapFile(path) {
  const raw = readFileSync(path);
  return parseMap((raw[0] === 0x1f && raw[1] === 0x8b ? gunzipSync(raw) : raw).toString("utf8"));
}

export class SymbolStore {
  constructor({ cache, repo, fetch = globalThis.fetch, token, mapDirs = [], log = () => {}, tar = "tar", entryLimit = 1 << 29 }) {
    this.cache = cache;
    this.repo = repo;
    this.fetch = fetch;
    this.token = token;
    this.mapDirs = mapDirs;
    this.log = log;
    this.tar = tar;
    this.entryLimit = entryLimit;
    this.linuxReleases = [];
    this.loaded = new Map();
    this.index = null;
    for (const dir of ["maps", "uuids", "work"]) mkdirSync(join(cache, dir), { recursive: true });
  }

  mapPath(uuid) {
    return join(this.cache, "maps", `${uuid}.map.gz`);
  }

  loadCached(uuid) {
    if (this.loaded.has(uuid) || !existsSync(this.mapPath(uuid))) return;
    try {
      this.loaded.set(uuid, readMapFile(this.mapPath(uuid)));
    } catch (error) {
      this.log(`dropping the unreadable cached map for ${uuid}: ${error.message}`);
      rmSync(this.mapPath(uuid), { force: true });
    }
  }

  saveMap(map) {
    const path = this.mapPath(map.uuid);
    writeFileSync(`${path}.part`, gzipSync(serializeMap(map)));
    renameSync(`${path}.part`, path);
  }

  async get(url, api) {
    const headers = { "User-Agent": "ardia-symbolicate-frames" };
    if (api) headers.Accept = "application/vnd.github+json";
    if (this.token) headers.Authorization = `Bearer ${this.token}`;
    for (let attempt = 1; ; attempt++) {
      try {
        const res = await this.fetch(url, { headers, redirect: "follow", signal: AbortSignal.timeout(300_000) });
        if (res.ok) return res;
        if (res.status < 500 || attempt >= 3) throw Object.assign(new Error(`GET ${url}: HTTP ${res.status}`), { final: true });
      } catch (error) {
        if (error.final || attempt >= 3) throw error;
      }
      await new Promise((done) => setTimeout(done, 1000 * attempt));
    }
  }

  assetUrl(tag, name) {
    return `https://github.com/${this.repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(name)}`;
  }

  importMapDirs() {
    for (const dir of this.mapDirs) {
      for (const name of readdirSync(dir)) {
        if (!/\.(map|map\.gz|tsv|tsv\.gz)$/.test(name)) continue;
        try {
          const map = readMapFile(join(dir, name));
          if (!existsSync(this.mapPath(map.uuid))) this.saveMap(map);
        } catch (error) {
          this.log(`skipping ${join(dir, name)}: ${error.message}`);
        }
      }
    }
  }

  async releaseIndex() {
    if (this.index) return this.index;
    const index = new Map();
    this.linuxReleases = [];
    for (let page = 1; page <= 20; page++) {
      let releases;
      try {
        releases = await (await this.get(`https://api.github.com/repos/${this.repo}/releases?per_page=100&page=${page}`, true)).json();
      } catch (error) {
        if (!index.size && !this.linuxReleases.length) throw error;
        this.log(`release listing stopped at page ${page}, using the ${index.size} images and ${this.linuxReleases.length} Linux releases found so far: ${error.message}`);
        return index;
      }
      if (!Array.isArray(releases) || !releases.length) break;
      for (const release of releases) {
        const tag = String(release?.tag_name ?? "");
        if (!TAG.test(tag)) continue;
        const names = (release.assets ?? []).map((a) => String(a?.name ?? ""));
        const archives = names.filter((n) => LINUX_ARCHIVE.test(n));
        if (archives.length) this.linuxReleases.push({ tag, archives });
        for (const name of names.filter((n) => MAP_ASSET.test(n))) await this.importMapAsset(tag, name);
        for (const name of names.filter((n) => UUIDS_ASSET.test(n))) {
          const archive = name.replace(/-uuids\.txt$/, "-symbols.tar.xz");
          if (!names.includes(archive)) continue;
          let text;
          try {
            text = await this.uuidsText(tag, name);
          } catch (error) {
            this.log(`skipping ${tag}/${name}: ${error.message}`);
            continue;
          }
          for (const row of parseUuids(text)) index.set(row.uuid, [...(index.get(row.uuid) ?? []), { ...row, tag, archive }]);
        }
      }
    }
    this.index = index;
    return index;
  }

  async uuidsText(tag, name) {
    const path = join(this.cache, "uuids", `${tag}--${name}`);
    if (existsSync(path)) return readFileSync(path, "utf8");
    const text = await (await this.get(this.assetUrl(tag, name))).text();
    writeFileSync(path, text);
    return text;
  }

  async importMapAsset(tag, name) {
    const marker = join(this.cache, "uuids", `${tag}--${name}.seen`);
    if (existsSync(marker) && existsSync(this.mapPath(readFileSync(marker, "utf8").trim()))) return;
    try {
      const raw = Buffer.from(await (await this.get(this.assetUrl(tag, name))).arrayBuffer());
      const map = parseMap(gunzipSync(raw).toString("utf8"));
      if (!existsSync(this.mapPath(map.uuid))) this.saveMap(map);
      writeFileSync(marker, map.uuid);
    } catch (error) {
      this.log(`skipping ${tag}/${name}: ${error.message}`);
    }
  }

  async *linuxArchives() {
    const seen = new Set();
    for (const { tag, archives } of this.linuxReleases) {
      for (const archive of archives) yield { tag, archive };
      const engines = [];
      for (const cpu of archives.map((name) => name.match(LINUX_ARCHIVE)[1])) {
        try {
          const table = await (await this.get(`https://raw.githubusercontent.com/${this.repo}/${tag}/packages/ardiacore/${LINUX_ENGINES[cpu]}`)).text();
          const rows = table.split("\n").map((row) => row.split("\t")[1] ?? "").filter((engine) => /^engine-[0-9a-f]{12}$/.test(engine));
          rows.slice(-2).reverse().forEach((engine, age) => engines.push({ age, tag: engine, archive: `${engine.replace("engine-", "ArdiaCore-")}-linux-${cpu}-symbols.tar.xz` }));
        } catch (error) {
          this.log(`no engine list for ${tag}: ${error.message}`);
        }
      }
      for (const engine of engines.sort((x, y) => x.age - y.age)) {
        if (!seen.has(engine.archive)) yield engine;
        seen.add(engine.archive);
      }
    }
  }

  unpack(args, maxBuffer) {
    const run = spawnSync(this.tar, args, { maxBuffer });
    if (run.status !== 0 || run.error) throw new Error(run.error?.code === "ENOBUFS" ? `an entry is over ${maxBuffer} bytes` : `tar failed: ${(run.error?.message || String(run.stderr)).trim()}`);
    return run.stdout;
  }

  async buildFromLinuxReleases(ids) {
    let downloads = 0;
    for await (const { tag, archive } of this.linuxArchives()) {
      const wanted = ids.filter((id) => this.loaded.get(id)?.source !== "dsym");
      if (!wanted.length) return;
      const list = join(this.cache, "maps", `${tag}--${archive}.ids`);
      if (existsSync(list) && !wanted.some((id) => readFileSync(list, "utf8").includes(id))) continue;
      if (++downloads > LINUX_DOWNLOADS) return this.log(`stopped after ${LINUX_DOWNLOADS} Linux archives with ${wanted.length} builds not found`);
      try {
        await this.withArchive(tag, archive, (file) => {
          const rows = parseBuildIds(this.unpack(["-tJf", file], 1 << 24).toString("utf8"));
          writeFileSync(list, rows.map((row) => row.uuid).join("\n"));
          for (const { uuid, rel } of rows.filter((row) => wanted.includes(row.uuid))) this.keep(buildMap(this.unpack(["-xOJf", file, "--", rel], this.entryLimit), uuid));
        });
      } catch (error) {
        this.log(`no symbols from ${tag}/${archive}: ${error.message}`);
      }
    }
  }

  keep(map) {
    this.saveMap(map);
    this.loaded.set(map.uuid, map);
  }

  async withArchive(tag, archive, use) {
    const work = join(this.cache, "work", tag);
    rmSync(work, { recursive: true, force: true });
    mkdirSync(join(work, "x"), { recursive: true });
    try {
      const file = join(work, archive);
      this.log(`downloading ${tag}/${archive}`);
      const res = await this.get(this.assetUrl(tag, archive));
      await pipeline(Readable.fromWeb(res.body), createWriteStream(file));
      use(file, work);
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  }

  async buildFromRelease(entries) {
    const { tag, archive } = entries[0];
    await this.withArchive(tag, archive, (file, work) => {
      const rels = [...new Set(entries.map((e) => e.rel))];
      const run = spawnSync(this.tar, ["-xJf", file, "-C", join(work, "x"), "--", ...rels], { encoding: "utf8", maxBuffer: 1 << 24 });
      if (run.status !== 0) throw new Error(`couldn't unpack ${rels.join(", ")} from ${archive}: ${(run.stderr || run.error?.message || "").trim()}`);
      rmSync(file, { force: true });
      for (const entry of entries) {
        const dwarf = join(work, "x", entry.rel);
        if (!lstatSync(dwarf).isFile()) throw new Error(`${entry.rel} in ${archive} isn't a regular file`);
        this.keep(buildMap(readFileSync(dwarf), entry.uuid));
      }
    });
  }

  async maps(uuids) {
    this.importMapDirs();
    const missing = [];
    for (const uuid of uuids) {
      this.loadCached(uuid);
      if (this.loaded.get(uuid)?.source !== "dsym") missing.push(uuid);
    }
    let index = null;
    if (missing.length) {
      try {
        index = await this.releaseIndex();
      } catch (error) {
        this.log(`couldn't list releases, using cached maps only: ${error.message}`);
      }
    }
    for (const uuid of missing) this.loadCached(uuid);
    if (index) {
      await this.buildFromLinuxReleases(missing.filter((id) => BUILD_ID.test(id)));
      const failed = new Set();
      for (let round = 0; round < 8; round++) {
        const byArchive = new Map();
        for (const uuid of missing) {
          if (this.loaded.get(uuid)?.source === "dsym") continue;
          const entry = (index.get(uuid) ?? []).find((e) => !failed.has(`${e.tag}/${e.archive}`));
          if (!entry) continue;
          const key = `${entry.tag}/${entry.archive}`;
          byArchive.set(key, [...(byArchive.get(key) ?? []), entry]);
        }
        if (!byArchive.size) break;
        for (const [key, entries] of byArchive) {
          try {
            await this.buildFromRelease(entries);
          } catch (error) {
            failed.add(key);
            this.log(`no symbols from ${key}: ${error.message}`);
          }
        }
      }
    }
    return new Map(uuids.filter((u) => this.loaded.has(u)).map((u) => [u, this.loaded.get(u)]));
  }
}
