import { spawn, spawnSync } from "node:child_process";
import { existsSync, realpathSync, rmSync } from "node:fs";
import { constants } from "node:os";
import { parseArgs } from "node:util";
import { fileURLToPath } from "node:url";
import { freeBytesOn } from "./free-space.mjs";

export const LOW_DISK_STATUS = 113;

const pause = (ms) => new Promise((done) => setTimeout(done, ms));

function signalGroup(pid, signal) {
  try {
    process.kill(-pid, signal);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
}

async function stopGroup(pid, graceMs) {
  signalGroup(pid, "SIGTERM");
  for (const deadline = Date.now() + graceMs; Date.now() < deadline && signalGroup(pid, 0); ) await pause(50);
  signalGroup(pid, "SIGKILL");
  for (const deadline = Date.now() + graceMs; Date.now() < deadline && signalGroup(pid, 0); ) await pause(20);
}

function withDescendants(pid) {
  const children = new Map();
  for (const line of spawnSync("ps", ["-A", "-o", "pid=,ppid="], { encoding: "utf8" }).stdout.split("\n")) {
    const [child, parent] = line.trim().split(/\s+/).map(Number);
    if (child) children.set(parent, [...(children.get(parent) ?? []), child]);
  }
  const found = [pid];
  for (const next of found) found.push(...(children.get(next) ?? []));
  return found;
}

async function stopTree(pid, graceMs) {
  const pids = withDescendants(pid);
  const signal = (name) => pids.filter((one) => {
    try {
      return process.kill(one, name);
    } catch {
      return false;
    }
  });
  signal("SIGTERM");
  for (const deadline = Date.now() + graceMs; Date.now() < deadline && signal(0).length; ) await pause(50);
  signal("SIGKILL");
}

export async function guardCommand({ command, volume, floorBytes = 0, cleanup = [], intervalMs = 1000, graceMs = 5000, freeBytes = freeBytesOn, parent = () => process.ppid, owner = parent(), ownGroup = true, signals = process, spawnOptions = {} }) {
  const low = () => floorBytes > 0 && freeBytes(volume) < floorBytes;
  const removeFolders = () => {
    for (const dir of cleanup) rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  };
  if (parent() !== owner) {
    removeFolders();
    return { status: 143, reason: "orphaned" };
  }
  if (low()) return { status: LOW_DISK_STATUS, reason: "low-disk", started: false };
  const child = spawn(command[0], command.slice(1), { stdio: "inherit", detached: ownGroup, env: { ...process.env, ARDIA_DISK_GUARDED: "1" }, ...spawnOptions });
  const stop = async () => {
    if (child.pid) await (ownGroup ? stopGroup : stopTree)(child.pid, graceMs);
  };
  let ended = null;
  const exit = new Promise((done) => {
    child.on("error", (error) => done((ended = { status: 127, error })));
    child.on("exit", (code, signal) => done((ended = { status: code ?? 128 + constants.signals[signal] })));
  });
  let reason = null;
  const interrupt = () => (reason ??= "interrupted");
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) signals.on(signal, interrupt);
  try {
    while (!ended && !reason) {
      await Promise.race([exit, pause(intervalMs)]);
      if (parent() !== owner) reason ??= "orphaned";
      else if (low()) reason ??= "low-disk";
    }
    if (reason === "low-disk" && ended?.status === 0) reason = null;
    if (ownGroup || !ended) await stop();
    if (!reason) return { status: ended.status, reason: null, error: ended.error };
    if (reason !== "low-disk") removeFolders();
    return reason === "low-disk" ? { status: LOW_DISK_STATUS, reason, started: true } : { status: 143, reason };
  } catch (error) {
    await stop();
    removeFolders();
    throw error;
  } finally {
    for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) signals.off(signal, interrupt);
  }
}

const GIB = 1024 ** 3;

function optionsFrom(argv) {
  const { values, positionals } = parseArgs({ args: argv, allowPositionals: true, options: { "floor-gb": { type: "string" }, volume: { type: "string" }, owner: { type: "string" }, advice: { type: "string" } } });
  return { command: positionals, volume: values.volume, floorBytes: Number(values["floor-gb"]) * GIB, owner: Number(values.owner), ownGroup: false, advice: values.advice };
}

const self = fileURLToPath(import.meta.url);
if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(self)) {
  const options = process.argv[2]?.startsWith("{") ? JSON.parse(process.argv[2]) : optionsFrom(process.argv.slice(2));
  const { command, volume, floorBytes, cleanup, owner, advice, ownGroup } = options;
  const result = await guardCommand({ command, volume, floorBytes, cleanup, owner, ownGroup });
  if (advice && result.reason === "low-disk") {
    const gib = (bytes) => (bytes / GIB).toFixed(1);
    console.error(`disk-guard: ${result.started ? "stopped" : "didn't start"} ${command.join(" ")}: ${gib(freeBytesOn(volume))} GiB free on the volume of ${volume}, and a build must leave ${gib(floorBytes)} GiB. ${advice}`);
  }
  if (result.error) console.error(`disk-guard: can't run ${command[0]}: ${result.error.message}`);
  process.exit(result.status);
}
