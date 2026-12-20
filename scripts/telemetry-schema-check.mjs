import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { emittedKeys } from "./telemetry-emitters.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const read = (path) => readFileSync(join(root, path), "utf8");
const ops = ".agents/skills/ardia-ops/scripts/prod-telemetry.mjs";
const privacy = new Set(["SafeCount", "SafeMs", "SafeEnum", "HashedBucket", "Diagnostic"]);

export function parseSchema(text) {
  const events = new Map();
  let event;
  let groups;
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line) continue;
    const table = /^\[(\w+|"\$\w+")\]$/.exec(line);
    if (table) {
      event = table[1].replaceAll('"', "");
      if (events.has(event)) throw new Error(`Duplicate event ${event}`);
      events.set(event, new Map());
      groups = new Set();
      continue;
    }
    const match = /^(\w+)\s*=\s*(\[.*)$/.exec(line);
    if (!event || !match) throw new Error(`Invalid telemetry/schema.toml line ${i + 1}`);
    const [, type] = match;
    if (event === "query_only" ? type !== "External" : !privacy.has(type)) throw new Error(`Unknown privacy class ${type}`);
    if (groups.has(type)) throw new Error(`Duplicate ${event}.${type}`);
    groups.add(type);
    let array = match[2];
    while (!array.endsWith("]") && i + 1 < lines.length) array += "\n" + lines[++i].trimEnd();
    const names = JSON.parse(array.replace(/,\s*\]$/, "]"));
    for (const key of names) {
      if (typeof key !== "string" || !/^\$?[a-z][a-z0-9_]{0,48}$/.test(key)) throw new Error(`Invalid property ${event}.${key}`);
      if (events.get(event).has(key)) throw new Error(`Duplicate property ${event}.${key}`);
      if (type !== "External" && (type === "SafeMs") !== key.endsWith("_ms")) throw new Error(`Check units of ${event}.${key}`);
      events.get(event).set(key, type);
    }
  }
  return events;
}

export function checkEmitters(schema, sources = read) {
  const emitted = emittedKeys(sources);
  const errors = [];
  for (const event of new Set([...schema.keys(), ...Object.keys(emitted)])) {
    if (event === "query_only") continue;
    const declared = schema.get(event);
    const actual = new Set(emitted[event]);
    if (!declared?.size || !actual.size) errors.push(`Missing schema or emitter for ${event}`);
    for (const key of actual) if (!declared?.has(key)) errors.push(`Undeclared emission ${event}.${key}`);
    for (const key of declared?.keys() ?? []) if (!actual.has(key)) errors.push(`No emitter for ${event}.${key}`);
  }
  if (errors.length) throw new Error(errors.join("\n"));
}

function queryFiles(dir) {
  const paths = [];
  for (const entry of readdirSync(join(root, dir), { withFileTypes: true })) {
    const path = `${dir}/${entry.name}`;
    if (entry.isDirectory() && !["node_modules", "target", ".git"].includes(entry.name)) paths.push(...queryFiles(path));
    if (!entry.isFile() || /\.test\.|\/tests?\//.test(path)) continue;
    if (!entry.name.includes(".") || /\.(?:[cm]?[jt]sx?|sql|py|sh|bash|rb|go|rs|ya?ml|json)$/.test(path)) paths.push(path);
  }
  return paths.sort();
}

function allowed(schema, query) {
  const scoped = [...query.matchAll(/\b(?:where|prewhere|and)\s+(?:\w+\.)?event\s*(?:={1,2}\s*['"]([\w$]+)['"]|in\s*\(([^)]+)\))/gi)]
    .flatMap(([, single, list]) => single ? [single] : Array.from(list.matchAll(/['"]([\w$]+)['"]/g), (m) => m[1]));
  const events = scoped.length && scoped.every((e) => schema.has(e)) ? new Set(scoped) : new Set(schema.keys());
  const phoneOnly = ["app_crashed", "app_background_evicted"];
  if (scoped.some((event) => event !== "daily_active" && !phoneOnly.includes(event))) events.add("context");
  if (phoneOnly.some((event) => events.has(event)) || events.has("perf_launch")) events.add("phone_context");
  const tables = Array.from(events, (event) => schema.get(event));
  return (key) => tables.some((table) => table.has(key));
}

export function checkQuery(schema, path, text) {
  if (!/properties|LogAttributes|\{p\}/i.test(text)) return 0;
  const errors = [];
  let count = 0;
  const source = text.replaceAll("\\'", "'").replaceAll('\\"', '"')
    .replace(/([`"])(properties|LogAttributes)\1/gi, "$2");
  const access = new RegExp([
    /(?:\b(?:properties|LogAttributes)|\{p\})\s*\[\s*([^\]]+)\]/.source,
    /\b(?:mapContains|mapGet(?:OrDefault)?|arrayElement(?:OrNull)?|JSONExtract\w*|JSONHas|JSON_VALUE|JSON_EXISTS|JSON_QUERY)\s*\(\s*(?:\w+\.)?(?:properties|LogAttributes)\s*,\s*([^,)]+)/.source,
    /\b(?:properties|LogAttributes)\.["`]?([\w$]+)["`]?(?![\w$]|\s*\()/.source,
  ].join("|"), "gi");
  for (const statement of source.matchAll(/[^;]+/g)) {
    const query = statement[0];
    const has = allowed(schema, query);
    for (const hit of query.matchAll(access)) {
      const line = source.slice(0, statement.index + hit.index).split("\n").length;
      const field = (hit[1] ?? hit[2])?.trim();
      let key = hit[3] ?? /^(['"`])([^'"`]+)\1$/.exec(field)?.[2];
      if (/^JSON_/i.test(hit[0])) key = key?.replace(/^\$\./, "");
      const variable = /^\$\{(\w+)\}$/.exec(key)?.[1] ?? /^(\w+)$/.exec(field ?? "")?.[1];
      if (variable) {
        if (path === "scripts/stats.mjs" && hit[0].startsWith("{p}") && variable === "key"
          && query.slice(0, hit.index).includes("visitorOnSql(")) {
          const site = read("apps/site/src/data/telemetry.ts");
          const keys = [...site.matchAll(/\bprop\("([^"]+)"\)/g)];
          if (!keys.length) throw new Error("Cannot resolve visitorOnSql properties");
          for (const [, name] of keys) {
            if (!has(name)) errors.push(`${path}:${line} undeclared visitor property ${name}`);
          }
          continue;
        }
        key = new RegExp(`\\bconst\\s+${variable}\\s*=\\s*['"]([\\w$]+)['"]`).exec(source)?.[1];
      }
      if (!key || !has(key)) errors.push(`${path}:${line} undeclared or dynamic telemetry property ${key ?? field}`);
      count++;
    }
  }
  if (errors.length) throw new Error(errors.join("\n"));
  return count;
}

export function checkRepository(extra = []) {
  const schema = parseSchema(read("telemetry/schema.toml"));
  checkEmitters(schema);
  const files = [...queryFiles("scripts"), ...queryFiles("infra")];
  if (existsSync(join(root, ops))) files.push(ops);
  let reads = 0;
  for (const path of [...files, ...extra]) {
    const count = checkQuery(schema, path, extra.includes(path) ? readFileSync(path, "utf8") : read(path));
    if ((path === ops || extra.includes(path)) && !count) throw new Error(`No telemetry property reads resolved in ${path}`);
    reads += count;
  }
  const keys = [...schema.values()].reduce((sum, fields) => sum + fields.size, 0);
  return { keys, reads, ops: files.includes(ops) };
}

if (import.meta.main) {
  const result = checkRepository(process.argv.slice(2));
  console.log(`${result.keys} declared keys, ${result.reads} query reads, prod-telemetry.mjs ${result.ops ? "checked" : "absent"}`);
}
