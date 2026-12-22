import { spawn } from "node:child_process";
import { existsSync, realpathSync, rmSync } from "node:fs";
import { constants } from "node:os";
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

export async function guardCommand({ command, volume, floorBytes = 0, cleanup = [], intervalMs = 1000, graceMs = 5000, freeBytes = freeBytesOn, parent = () => process.ppid, owner = parent(), signals = process, spawnOptions = {} }) {
  const low = () => floorBytes > 0 && freeBytes(volume) < floorBytes;
  const removeFolders = () => {
    for (const dir of cleanup) rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  };
  if (parent() !== owner) {
    removeFolders();
    return { status: 143, reason: "orphaned" };
  }
  if (low()) return { status: LOW_DISK_STATUS, reason: "low-disk" };
  const child = spawn(command[0], command.slice(1), { stdio: "inherit", detached: true, ...spawnOptions });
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
    if (child.pid) await stopGroup(child.pid, graceMs);
    if (reason === "low-disk" && ended?.status === 0) reason = null;
    if (!reason) return { status: ended.status, reason: null, error: ended.error };
    if (reason !== "low-disk") removeFolders();
    return { status: reason === "low-disk" ? LOW_DISK_STATUS : 143, reason };
  } catch (error) {
    if (child.pid) await stopGroup(child.pid, graceMs);
    removeFolders();
    throw error;
  } finally {
    for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) signals.off(signal, interrupt);
  }
}

const self = fileURLToPath(import.meta.url);
if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(self)) {
  const { command, volume, floorBytes, cleanup, owner } = JSON.parse(process.argv[2]);
  const result = await guardCommand({ command, volume, floorBytes, cleanup, owner });
  if (result.error) console.error(`disk-guard: can't run ${command[0]}: ${result.error.message}`);
  process.exit(result.status);
}
