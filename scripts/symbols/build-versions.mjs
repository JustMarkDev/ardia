import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { buildFiles, buildFileUrl, versionsOfPublishedBuilds } from "../../apps/dashboard/src/lib/published-builds.ts";

const VERSION = /^\d+\.\d+\.\d+(-nightly\.\d+)?$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const AT_ONCE = 12;

async function published(file, { cache, repo, fetch }) {
  const path = cache && join(cache, "uuids", `${file.tag}--${file.name}`);
  if (path && existsSync(path)) return readFileSync(path, "utf8");
  const res = await fetch(buildFileUrl(repo, file), { redirect: "follow", signal: AbortSignal.timeout(20_000) });
  if (res.status === 404) return "";
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const text = await res.text();
  if (path) {
    mkdirSync(join(cache, "uuids"), { recursive: true });
    writeFileSync(`${path}.part`, text);
    renameSync(`${path}.part`, path);
  }
  return text;
}

export async function buildVersions({ versions, cache, repo, fetch = globalThis.fetch, log = () => {} }) {
  const files = buildFiles(versions);
  const read = [];
  const worker = async () => {
    for (let file = files.shift(); file; file = files.shift()) {
      try {
        read.push({ version: file.version, text: await published(file, { cache, repo, fetch }) });
      } catch (error) {
        log(`no build IDs in ${file.name}: ${error.message}`);
      }
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, worker));
  return versionsOfPublishedBuilds(read);
}

export function crashedVersionSql(label, builds) {
  const known = [...builds].filter(([uuid, version]) => UUID.test(uuid) && VERSION.test(version));
  if (!known.length) return label;
  const list = (values) => `[${values.map((value) => `'${value}'`).join(", ")}]`;
  const build = "lower(JSONExtractString(arrayFirst(i -> JSONExtractString(i, 'name') = 'Ardia', JSONExtractArrayRaw(properties['crash_images'])), 'uuid'))";
  return `transform(${build}, ${list(known.map(([uuid]) => uuid))}, ${list(known.map(([, version]) => version))}, ${label})`;
}
