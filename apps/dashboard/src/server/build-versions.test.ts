import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { buildVersions, FILES_PER_LOAD, publishedBuildReader } from "./build-versions.ts";

const APP = "Ardia.app.dSYM/Contents/Resources/DWARF/Ardia";
const id = (n: number) => `${String(n).padStart(8, "0")}-1111-1111-1111-111111111111`;
const list = (n: number) => `${id(n)}\tarm64\t${APP}\n`;
const MINUTE = 60_000;
const settled = () => new Promise((resolve) => setImmediate(resolve));
const realFetch = globalThis.fetch;
const realWarn = console.warn;

afterEach(() => {
  globalThis.fetch = realFetch;
  console.warn = realWarn;
});

function releases(files: Record<string, string>, tags: string[]) {
  const state = { at: 1_000_000, down: false, asked: [] as string[], tagsAsked: 0 };
  const read = publishedBuildReader({
    now: () => state.at,
    tags: async () => {
      state.tagsAsked++;
      if (state.down) throw new Error("offline");
      return tags;
    },
    text: async (url) => {
      const name = url.split("/").at(-1)!;
      state.asked.push(name);
      if (state.down) throw new Error("offline");
      return files[name] ?? null;
    },
  });
  return { state, read };
}

test("a forged freeze changes nothing: builds come from the published releases and telemetry is never asked", async () => {
  process.env.CLICKHOUSE_URL = "http://clickhouse.test:8123/";
  process.env.CLICKHOUSE_USER = "dashboard";
  process.env.CLICKHOUSE_PASSWORD = "secret";
  const hosts = new Set<string>();
  globalThis.fetch = (async (input: string | URL | Request) => {
    const url = new URL(String(input instanceof Request ? input.url : input));
    hosts.add(url.hostname);
    if (url.hostname === "api.github.com") return Response.json([{ ref: "refs/tags/v0.2.52" }]);
    if (url.pathname.endsWith("/Ardia-0.2.52-uuids.txt")) return new Response(list(1));
    if (url.hostname === "github.com") return new Response("", { status: 404 });
    return Response.json({ meta: [], data: [[id(1), "9.9.9"], [id(2), "0.2.52"]], statistics: { elapsed: 0, rows_read: 0, bytes_read: 0 } });
  }) as typeof fetch;
  const { builds, problem } = await buildVersions();
  assert.deepEqual([...builds], [[id(1), "0.2.52"]]);
  assert.equal(problem, "");
  assert.deepEqual([...hosts].sort(), ["api.github.com", "github.com"]);
});

test("a published list is read once, and a version without one is asked again after an hour without holding the page or warning", async () => {
  const { state, read } = releases({ "Ardia-0.2.52-uuids.txt": list(1) }, ["v0.2.52", "engine-0123456789ab", "v0.2", "v0.2.52/../x"]);
  assert.deepEqual([...(await read()).builds], [[id(1), "0.2.52"]]);
  assert.deepEqual(state.asked, ["Ardia-0.2.52-uuids.txt", "Ardia-0.2.52-x86_64-uuids.txt"]);
  state.at += 59 * MINUTE;
  await read();
  await settled();
  assert.equal(state.asked.length, 2);
  state.at += MINUTE;
  assert.equal((await read()).problem, "");
  await settled();
  assert.deepEqual(state.asked.slice(2), ["Ardia-0.2.52-x86_64-uuids.txt"]);
});

test("one load reads a limited number of files, newest version first, and the next goes on from there", async () => {
  const count = FILES_PER_LOAD / 2 + 3;
  const versions = Array.from({ length: count }, (_, n) => `0.3.${n}`);
  const { state, read } = releases(Object.fromEntries(versions.map((v, n) => [`Ardia-${v}-uuids.txt`, list(n)])), versions.map((v) => `v${v}`));
  const first = await read();
  assert.equal(state.asked.length, FILES_PER_LOAD);
  assert.equal(state.asked[0], `Ardia-0.3.${count - 1}-uuids.txt`);
  assert.equal(first.builds.size, FILES_PER_LOAD / 2);
  assert.match(first.problem, /build IDs/);
  const second = await read();
  assert.equal(second.builds.size, count);
  assert.equal(second.problem, "");
  assert.equal(state.tagsAsked, 1);
});

test("asking again for missing lists never keeps an older version's list from being read", async () => {
  const versions = Array.from({ length: FILES_PER_LOAD * 2 }, (_, n) => `0.3.${n}`);
  const { state, read } = releases({ "Ardia-0.3.0-uuids.txt": list(1) }, versions.map((v) => `v${v}`));
  for (let load = 0; load < 4; load++) {
    await read();
    state.at += 61 * MINUTE;
  }
  assert.deepEqual([...(await read()).builds], [[id(1), "0.3.0"]]);
});

test("files that fail don't keep the others in the same load from being read", async () => {
  console.warn = () => {};
  const read = publishedBuildReader({
    now: () => 0,
    tags: async () => Array.from({ length: 20 }, (_, n) => `v0.3.${n}`),
    text: async (url) => {
      const n = Number(/Ardia-0\.3\.(\d+)/.exec(url)![1]);
      if (n >= 10) throw new Error("offline");
      return url.includes("x86_64") ? null : list(n);
    },
  });
  const { builds, problem } = await read();
  assert.equal(builds.size, 10);
  assert.match(problem, /build IDs/);
});

test("when GitHub doesn't answer, what was read stays, the page is told, and it isn't asked again for a minute", async () => {
  console.warn = () => {};
  const { state, read } = releases({ "Ardia-0.2.52-uuids.txt": list(1) }, ["v0.2.52"]);
  state.down = true;
  const none = await read();
  assert.equal(none.builds.size, 0);
  assert.match(none.problem, /version their report names/);
  await read();
  assert.equal(state.tagsAsked, 1);
  state.down = false;
  state.at += MINUTE;
  assert.deepEqual(await read(), { builds: new Map([[id(1), "0.2.52"]]), problem: "" });
  state.down = true;
  state.at += 10 * MINUTE;
  await read();
  await settled();
  const kept = await read();
  assert.equal(kept.builds.size, 1);
  assert.match(kept.problem, /build IDs/);
});

test("once every list is answered, a slow GitHub never holds a page", async () => {
  let at = 0;
  let answer = async () => ["v0.2.52"];
  const read = publishedBuildReader({ now: () => at, tags: () => answer(), text: async () => list(1) });
  assert.equal((await read()).builds.size, 1);
  answer = () => new Promise<string[]>(() => {});
  at += 60 * MINUTE;
  assert.deepEqual(await read(), { builds: new Map([[id(1), "0.2.52"]]), problem: "" });
});

test("pages loading together share one read", async () => {
  const { state, read } = releases({}, ["v0.2.52"]);
  await Promise.all([read(), read(), read()]);
  assert.equal(state.tagsAsked, 1);
  assert.equal(state.asked.length, 2);
});
