import { test } from "node:test";
import assert from "node:assert/strict";

import {
  DarklineClient,
  ERROR_BAD_PASSWORD,
  ERROR_EXITED,
  ERROR_PASSWORD,
  ERROR_TIMEOUT,
  LineFramer,
  MAX_LINE,
  RpcError,
  isPasswordError,
  joinPath,
  resolveLaunch,
} from "../src/client.ts";
import type { Exited, FindProgress, Output, ProcessPort, TileEvent, Timers } from "../src/client.ts";

const settle = () => new Promise((done) => setTimeout(done, 0));

function fakeTimers() {
  let next = 1;
  const pending = new Map<number, { callback: () => void; ms: number }>();
  const timers: Timers = {
    set: (callback, ms) => {
      const id = next++;
      pending.set(id, { callback, ms });
      return id;
    },
    clear: (handle) => {
      pending.delete(handle as number);
    },
  };
  const fireAll = () => {
    const due = [...pending.entries()];
    pending.clear();
    for (const [, entry] of due) entry.callback();
  };
  return { timers, pending, fireAll };
}

function fakePort() {
  const outputs: Array<(event: Output) => void> = [];
  const exits: Array<(event: Exited) => void> = [];
  const spawned: Array<{ command: string; args: string[]; id: number }> = [];
  const writes: Array<{ id: number; data: string }> = [];
  const killed: number[] = [];
  let nextId = 10;
  let failWrites = false;
  let earlyOutput: string | null = null;
  const port: ProcessPort = {
    spawn: async (command, args) => {
      const id = nextId++;
      spawned.push({ command, args, id });
      if (earlyOutput !== null) {
        const data = earlyOutput;
        earlyOutput = null;
        for (const listener of outputs) listener({ id, stream: "stdout", data });
      }
      return { id };
    },
    write: async (id, data) => {
      if (failWrites) throw new Error("broken pipe");
      writes.push({ id, data });
    },
    kill: async (id) => {
      killed.push(id);
    },
    onOutput: (listener) => outputs.push(listener),
    onExit: (listener) => exits.push(listener),
  };
  const emit = (id: number, data: string, stream: "stdout" | "stderr" = "stdout") => outputs.forEach((listener) => listener({ id, stream, data }));
  const exit = (id: number, code = 1) => exits.forEach((listener) => listener({ id, code, signal: null }));
  const sent = () => writes.map((entry) => JSON.parse(entry.data.trim()) as { id: number; method: string; params: Record<string, unknown> });
  return {
    port,
    spawned,
    writes,
    killed,
    emit,
    exit,
    sent,
    breakWrites: () => (failWrites = true),
    emitDuringSpawn: (data: string) => (earlyOutput = data),
  };
}

function client(fake: ReturnType<typeof fakePort>, timers: Timers, extra: Partial<ConstructorParameters<typeof DarklineClient>[0]> = {}) {
  let now = 0;
  return new DarklineClient({
    port: fake.port,
    launch: async () => ({ command: "/plugin/bin/ardia-darkline", args: ["--cache-dir", "/storage/tile-cache"] }),
    timers,
    now: () => (now += 1000),
    ...extra,
  });
}

test("the line framer splits chunks into whole lines", () => {
  const framer = new LineFramer();
  assert.deepEqual(framer.push('{"a":1}\n{"b"'), ['{"a":1}']);
  assert.deepEqual(framer.push(':2}\r\n\n  \n{"c":3}'), ['{"b":2}']);
  assert.deepEqual(framer.finish(), ['{"c":3}']);
  assert.deepEqual(framer.finish(), []);
  const huge = new LineFramer();
  assert.deepEqual(huge.push("x".repeat(MAX_LINE + 1)), []);
  assert.equal(huge.overflowed, true);
  assert.deepEqual(huge.push("ok\n"), ["ok"]);
});

test("requests start the daemon once and match answers by id", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  const engine = client(fake, timers);
  const first = engine.request("ping");
  const second = engine.request<{ docId: string }>("open", { path: "/a.pdf" });
  await settle();
  assert.equal(fake.spawned.length, 1);
  assert.deepEqual(fake.spawned[0].args, ["--cache-dir", "/storage/tile-cache"]);
  const [ping, open] = fake.sent();
  assert.equal(ping.method, "ping");
  assert.deepEqual(open.params, { path: "/a.pdf" });
  assert.ok(fake.writes.every((entry) => entry.data.endsWith("\n") && entry.data.split("\n").length === 2));
  const pid = fake.spawned[0].id;
  fake.emit(pid, `{"id":${open.id},"result":{"docId":"d1"}}\n{"id":${ping.id},"re`);
  fake.emit(pid, 'sult":{"version":"1"}}\n');
  assert.deepEqual(await second, { docId: "d1" });
  assert.deepEqual(await first, { version: "1" });
  assert.equal(engine.pendingCount(), 0);
  assert.equal(engine.state, "ready");
});

test("errors come back as RpcError with the daemon's code and message", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  const engine = client(fake, timers);
  const pending = engine.request("open", { path: "/locked.pdf" });
  await settle();
  const [sent] = fake.sent();
  fake.emit(fake.spawned[0].id, `${JSON.stringify({ id: sent.id, error: { code: ERROR_PASSWORD, message: "Password required" } })}\n`);
  await assert.rejects(pending, (error: unknown) => error instanceof RpcError && error.code === ERROR_PASSWORD && error.message === "Password required");
  assert.equal(isPasswordError(new RpcError(ERROR_PASSWORD, "x")), "required");
  assert.equal(isPasswordError(new RpcError(ERROR_BAD_PASSWORD, "x")), "wrong");
  assert.equal(isPasswordError(new RpcError(1, "Incorrect password")), "wrong");
  assert.equal(isPasswordError(new RpcError(1, "needs a password")), "required");
  assert.equal(isPasswordError(new RpcError(1, "corrupt xref")), null);
  assert.equal(isPasswordError(new Error("password")), null);
});

test("tile and find events reach their listeners and junk lines are ignored", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  const engine = client(fake, timers);
  const tiles: TileEvent[] = [];
  const finds: FindProgress[] = [];
  const stopTiles = engine.onTile((event) => tiles.push(event));
  engine.onFind((event) => finds.push(event));
  engine.onTile(() => {
    throw new Error("a broken listener doesn't stop the others");
  });
  void engine.request("ping");
  await settle();
  const pid = fake.spawned[0].id;
  fake.emit(pid, "not json\n[1,2]\n");
  fake.emit(pid, `${JSON.stringify({ event: "tile", params: { docId: "d", key: "0.0:512:0:0", page: 0 } })}\n`);
  fake.emit(pid, `${JSON.stringify({ event: "findProgress", params: { docId: "d", searchId: 1, matches: [], done: true } })}\n`);
  fake.emit(pid, `${JSON.stringify({ event: "unknown", params: {} })}\n`);
  fake.emit(pid, "warning: slow font\n", "stderr");
  assert.equal(tiles.length, 1);
  assert.equal(tiles[0].key, "0.0:512:0:0");
  assert.equal(finds.length, 1);
  assert.equal(engine.stderr, "warning: slow font\n");
  stopTiles();
  fake.emit(pid, `${JSON.stringify({ event: "tile", params: { docId: "d", key: "k2" } })}\n`);
  assert.equal(tiles.length, 1);
});

test("output that arrives before spawn resolves is replayed for that process", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  const engine = client(fake, timers);
  const tiles: TileEvent[] = [];
  engine.onTile((event) => tiles.push(event));
  fake.emitDuringSpawn(`${JSON.stringify({ event: "tile", params: { docId: "d", key: "early" } })}\n`);
  void engine.request("ping");
  await settle();
  assert.deepEqual(tiles.map((tile) => tile.key), ["early"]);
});

test("a request that gets no answer times out and is forgotten", async () => {
  const fake = fakePort();
  const { timers, fireAll } = fakeTimers();
  const engine = client(fake, timers);
  const pending = engine.request("renderTiles", {}, { timeoutMs: 5 });
  await settle();
  fireAll();
  await assert.rejects(pending, (error: unknown) => error instanceof RpcError && error.code === ERROR_TIMEOUT);
  assert.equal(engine.pendingCount(), 0);
  const [sent] = fake.sent();
  fake.emit(fake.spawned[0].id, `{"id":${sent.id},"result":1}\n`);
  assert.equal(engine.pendingCount(), 0);
});

test("a failed write rejects at once", async () => {
  const fake = fakePort();
  const { timers, pending } = fakeTimers();
  const engine = client(fake, timers);
  fake.breakWrites();
  await assert.rejects(engine.request("ping"), /broken pipe/);
  assert.equal(engine.pendingCount(), 0);
  assert.equal(pending.size, 0);
});

test("an unexpected exit fails pending requests and restarts the daemon", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  const engine = client(fake, timers);
  let restarts = 0;
  engine.onRestart(() => restarts++);
  const pending = engine.request("open", { path: "/a.pdf" });
  await settle();
  fake.emit(fake.spawned[0].id, "thread panicked at render\n", "stderr");
  fake.exit(fake.spawned[0].id, 101);
  await assert.rejects(pending, (error: unknown) => error instanceof RpcError && error.code === ERROR_EXITED && /panicked/.test(error.message));
  await settle();
  assert.equal(fake.spawned.length, 2);
  assert.equal(restarts, 1);
  assert.equal(engine.state, "ready");
  const again = engine.request("ping");
  await settle();
  const last = fake.sent().pop();
  assert.equal(fake.writes[fake.writes.length - 1].id, fake.spawned[1].id);
  fake.emit(fake.spawned[1].id, `{"id":${last?.id},"result":"pong"}\n`);
  assert.equal(await again, "pong");
});

test("exits from an old process are ignored", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  const engine = client(fake, timers);
  void engine.request("ping").catch(() => {});
  await settle();
  fake.exit(9999);
  assert.equal(engine.state, "ready");
  assert.equal(fake.spawned.length, 1);
});

test("a daemon that keeps crashing stops restarting and says so", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  let now = 0;
  const engine = new DarklineClient({
    port: fake.port,
    launch: async () => ({ command: "ardia-darkline", args: [] }),
    timers,
    maxRestarts: 2,
    restartWindowMs: 60000,
    now: () => now,
  });
  void engine.request("ping").catch(() => {});
  await settle();
  for (let crash = 0; crash < 3; crash++) {
    now += 10;
    fake.exit(fake.spawned[fake.spawned.length - 1].id);
    await settle();
  }
  assert.equal(engine.state, "failed");
  assert.equal(fake.spawned.length, 3);
  await assert.rejects(engine.request("ping"), /keeps stopping/);
  engine.reset();
  assert.equal(engine.state, "idle");
});

test("stopping kills the daemon and refuses new work", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  const engine = client(fake, timers);
  const pending = engine.request("ping");
  await settle();
  await engine.stop();
  await assert.rejects(pending, /stopped/);
  assert.deepEqual(fake.killed, [fake.spawned[0].id]);
  await assert.rejects(engine.request("ping"), /stopped/);
  fake.exit(fake.spawned[0].id);
  assert.equal(fake.spawned.length, 1);
});

test("a launch that can't start reports why and lets the next request try again", async () => {
  const fake = fakePort();
  const { timers } = fakeTimers();
  let attempts = 0;
  const engine = new DarklineClient({
    port: fake.port,
    launch: async () => {
      attempts++;
      if (attempts === 1) throw new Error("ardia-darkline not found");
      return { command: "ardia-darkline", args: [] };
    },
    timers,
  });
  await assert.rejects(engine.request("ping"), /Couldn't start the PDF engine: ardia-darkline not found/);
  assert.equal(engine.state, "idle");
  void engine.request("ping").catch(() => {});
  await settle();
  assert.equal(fake.spawned.length, 1);
});

test("the bundled engine is preferred and the cache lives in plugin storage", async () => {
  const mac = await resolveLaunch({ pluginDir: "/plugins/pdf-viewer", storageDir: "/data/PluginStorage/pdf-viewer" }, async (path) => path === "/plugins/pdf-viewer/bin/ardia-darkline");
  assert.deepEqual(mac, { command: "/plugins/pdf-viewer/bin/ardia-darkline", args: ["--cache-dir", "/data/PluginStorage/pdf-viewer/tile-cache"] });
  const path = await resolveLaunch({ pluginDir: "/plugins/pdf-viewer", storageDir: "/s" }, async () => false);
  assert.equal(path.command, "ardia-darkline");
  const windows = await resolveLaunch({ pluginDir: "C:\\Ardia\\Plugins\\pdf-viewer", storageDir: "C:\\Ardia\\Storage" }, async () => true);
  assert.equal(windows.command, "C:\\Ardia\\Plugins\\pdf-viewer\\bin\\ardia-darkline.exe");
  assert.equal(windows.args[1], "C:\\Ardia\\Storage\\tile-cache");
  const broken = await resolveLaunch({ pluginDir: "/p", storageDir: "/s" }, async () => {
    throw new Error("denied");
  });
  assert.equal(broken.command, "ardia-darkline");
  assert.equal(joinPath("/a/", "/b/", "c"), "/a/b/c");
});
