#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

const HELP = `Frees GitHub Actions cache space. A repository gets 10 GB free; above that GitHub bills the
storage, and a $0 Actions budget turns the whole cache read-only (every save fails with "Unable
to reserve cache") until usage drops back under 10 GB, since GitHub only evicts at the
repository's configured storage limit.
Deletes the caches of pull requests that are no longer open, for each --drop-prefix key
prefix every cache on every branch (a key no workflow makes any more), for each --main-only
key prefix every cache outside main (open pull requests too: a cache only main should save),
and for each --newest-only key prefix (optional * wildcard segments) every cache but the newest one of each branch (longest matching prefix wins), since
a branch cannot restore another branch's cache. With --max-total-gb, it then deletes caches
until the rest fit in that many GB: other branches' first, since every branch restores main's,
then main's ordinary keys, then main's --prefer-main keys, each least recently used first.
--reserve-largest lowers the ceiling as needed to leave room under 10 GB for another
save the size of the largest observed cache.

  scripts/ci/prune-caches.mjs [--dry-run] [--repo <owner/name>] [--drop-prefix <key prefix>]...
                              [--main-only <key prefix>]... [--newest-only <key prefix>]...
                              [--prefer-main <key prefix>]... [--max-total-gb <GB>] [--reserve-largest]

--dry-run lists what would go and deletes nothing.`;

const PULL_REF = /^refs\/pull\/(\d+)\/merge$/;
export const MAIN_REF = "refs/heads/main";
export const GB = 1e9;

export function pullNumberOf(ref) {
  const found = PULL_REF.exec(ref || "");
  return found ? Number(found[1]) : null;
}

export function matchesPrefix(key, pattern) {
  if (!pattern.includes("*")) return key.startsWith(pattern);
  const body = pattern
    .split("*")
    .map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
    .join(".+");
  return new RegExp(`^${body}`).test(key);
}

const prefixWeight = (pattern) => pattern.replace(/\*/g, "").length;

export function plan({ caches, openPulls, newestOnly, mainOnly = [], preferMain = [], dropPrefixes = [], maxTotalBytes = Infinity, reserveLargest = false }) {
  const open = new Set(openPulls);
  const doomed = new Map();
  for (const cache of caches) {
    const number = pullNumberOf(cache.ref);
    if (number !== null && !open.has(number)) doomed.set(cache.id, { ...cache, why: `pull request #${number} is closed` });
  }
  for (const prefix of dropPrefixes) {
    for (const cache of caches) {
      if (cache.key.startsWith(prefix) && !doomed.has(cache.id)) doomed.set(cache.id, { ...cache, why: `no workflow makes ${prefix} caches any more` });
    }
  }
  for (const prefix of mainOnly) {
    for (const cache of caches) {
      if (cache.key.startsWith(prefix) && cache.ref !== MAIN_REF && !doomed.has(cache.id)) {
        doomed.set(cache.id, { ...cache, why: `only ${MAIN_REF} keeps ${prefix} caches` });
      }
    }
  }
  const prefixes = [...newestOnly].sort((a, b) => prefixWeight(b) - prefixWeight(a) || b.length - a.length);
  const newestFirst = caches
    .filter((cache) => !doomed.has(cache.id))
    .sort((one, other) => other.createdAt.localeCompare(one.createdAt) || other.id - one.id);
  const seen = new Set();
  for (const cache of newestFirst) {
    const prefix = prefixes.find((candidate) => matchesPrefix(cache.key, candidate));
    if (!prefix) continue;
    const slot = `${cache.ref}:${prefix}`;
    if (seen.has(slot)) doomed.set(cache.id, { ...cache, why: `${cache.ref} has a newer ${prefix} cache` });
    seen.add(slot);
  }
  if (reserveLargest) {
    const largest = caches.reduce((size, cache) => Math.max(size, cache.size), 0);
    maxTotalBytes = Math.min(maxTotalBytes, Math.max(0, 10 * GB - largest - 1));
  }
  const kept = newestFirst.filter((cache) => !doomed.has(cache.id));
  let total = kept.reduce((sum, cache) => sum + cache.size, 0);
  const priority = (cache) => {
    if (cache.ref !== MAIN_REF) return 0;
    return preferMain.some((prefix) => cache.key.startsWith(prefix)) ? 2 : 1;
  };
  const evictionOrder = kept.sort(
    (one, other) =>
      priority(one) - priority(other) ||
      (one.lastAccessedAt || one.createdAt).localeCompare(other.lastAccessedAt || other.createdAt) ||
      one.createdAt.localeCompare(other.createdAt) ||
      one.id - other.id,
  );
  for (const cache of evictionOrder) {
    if (total <= maxTotalBytes) break;
    doomed.set(cache.id, { ...cache, why: `least recently used while caches exceed ${maxTotalBytes / GB} GB` });
    total -= cache.size;
  }
  return [...doomed.values()];
}

export function sweep(doomed, remove) {
  const outcome = { deleted: [], gone: [], failed: [] };
  for (const cache of doomed) {
    try {
      remove(cache);
      outcome.deleted.push(cache);
    } catch (error) {
      if (/\b404\b|Not Found/.test(`${error.stderr || ""}${error.message || ""}`)) outcome.gone.push(cache);
      else outcome.failed.push({ ...cache, error: String(error.stderr || error.message || error).trim() });
    }
  }
  return outcome;
}

export function parse(argv, env = process.env) {
  const options = { dryRun: false, repo: env.GITHUB_REPOSITORY || "", newestOnly: [], mainOnly: [], preferMain: [], dropPrefixes: [], maxTotalBytes: Infinity, help: false };
  const valueAfter = (index, what) => {
    const value = argv[index + 1];
    if (!value || value.startsWith("-")) throw new Error(`${argv[index]} takes ${what}`);
    return value;
  };
  for (let index = 0; index < argv.length; index += 1) {
    const word = argv[index];
    if (word === "-h" || word === "--help") options.help = true;
    else if (word === "--dry-run") options.dryRun = true;
    else if (word === "--reserve-largest") options.reserveLargest = true;
    else if (word === "--repo") options.repo = valueAfter(index++, "<owner/name>");
    else if (word === "--newest-only") options.newestOnly.push(valueAfter(index++, "a key prefix"));
    else if (word === "--prefer-main") options.preferMain.push(valueAfter(index++, "a key prefix"));
    else if (word === "--main-only") options.mainOnly.push(valueAfter(index++, "a key prefix"));
    else if (word === "--drop-prefix") options.dropPrefixes.push(valueAfter(index++, "a key prefix"));
    else if (word === "--max-total-gb") {
      const value = valueAfter(index++, "a positive number of GB");
      if (!/^\d+(\.\d+)?$/.test(value) || Number(value) <= 0) throw new Error(`--max-total-gb takes a positive number of GB, not ${value}`);
      options.maxTotalBytes = Number(value) * GB;
    }
    else throw new Error(`unknown option ${word} (--help)`);
  }
  return options;
}

function gh(args) {
  return execFileSync("gh", args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024, stdio: ["ignore", "pipe", "pipe"] });
}

function listCaches(repo) {
  const rows = gh(["api", "--paginate", `repos/${repo}/actions/caches?per_page=100`, "--jq", ".actions_caches[] | @json"]);
  return rows
    .split("\n")
    .filter(Boolean)
    .map((row) => JSON.parse(row))
    .map((cache) => ({ id: cache.id, ref: cache.ref, key: cache.key, size: cache.size_in_bytes, createdAt: cache.created_at, lastAccessedAt: cache.last_accessed_at }));
}

export function openCachedPulls(repo, caches, request = gh) {
  const numbers = new Set(caches.map((cache) => pullNumberOf(cache.ref)).filter((number) => number !== null));
  if (numbers.size > 20) return listOpenPulls(repo, request);
  return [...numbers].filter((number) => {
    const state = request(["api", `repos/${repo}/pulls/${number}`, "--jq", ".state"]).trim();
    if (state !== "open" && state !== "closed") throw new Error(`unexpected state for pull request #${number}`);
    return state === "open";
  });
}

function listOpenPulls(repo, request) {
  const rows = request(["api", "--paginate", `repos/${repo}/pulls?state=open&per_page=100`, "--jq", ".[].number"]);
  return rows.split("\n").filter(Boolean).map(Number);
}

const megabytes = (bytes) => `${Math.round(bytes / 1e6)} MB`;

function main() {
  const options = parse(process.argv.slice(2));
  if (options.help) {
    console.log(HELP);
    return;
  }
  if (!options.repo) options.repo = gh(["repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner"]).trim();
  const caches = listCaches(options.repo);
  const doomed = plan({ ...options, caches, openPulls: openCachedPulls(options.repo, caches) });
  const total = caches.reduce((sum, cache) => sum + cache.size, 0);
  const sizeOf = (list) => list.reduce((sum, cache) => sum + cache.size, 0);
  for (const cache of doomed) console.log(`${options.dryRun ? "would delete" : "delete"} ${cache.key} (${megabytes(cache.size)}, ${cache.ref}): ${cache.why}`);
  if (options.dryRun) {
    console.log(`${options.repo}: ${caches.length} caches, ${megabytes(total)}; would free ${megabytes(sizeOf(doomed))} in ${doomed.length}, leaving ${megabytes(total - sizeOf(doomed))}`);
    return;
  }
  const outcome = sweep(doomed, (cache) => gh(["api", "-X", "DELETE", `repos/${options.repo}/actions/caches/${cache.id}`]));
  for (const cache of outcome.gone) console.log(`already gone: ${cache.key} (${cache.ref})`);
  for (const cache of outcome.failed) console.error(`could not delete ${cache.key} (${cache.ref}): ${cache.error}`);
  const freed = sizeOf(outcome.deleted) + sizeOf(outcome.gone);
  console.log(`${options.repo}: ${caches.length} caches, ${megabytes(total)}; freed ${megabytes(freed)} in ${outcome.deleted.length + outcome.gone.length}, leaving ${megabytes(total - freed)}`);
  if (outcome.failed.length) throw new Error(`${outcome.failed.length} of ${doomed.length} caches could not be deleted`);
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    main();
  } catch (error) {
    console.error(`error: ${error.message}`);
    process.exit(1);
  }
}
