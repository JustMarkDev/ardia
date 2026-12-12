#!/usr/bin/env node
// Stops the app instances a gate's jobs launched, found by where their data lives, never by executable or pid alone.
//
//   node scripts/benchmarks/desktop/bench-sweep.mjs stop --under <dir> [--under <dir> …] [--quit-secs <n>] [--kill-secs <n>]
//   node scripts/benchmarks/desktop/bench-sweep.mjs list --under <dir> [--under <dir> …]
//
// `open` starts an app outside every process group, so no signal to a bench reaches it. Every instance a bench or the
// smoke test launches gets ARDIA_DATA_DIR (or, for carryover, HOME) in its environment, and Chromium's helpers inherit
// the browser's environment. A process is this gate's only when that variable names a path inside one of the --under
// folders (gate.sh passes its own scratch folder and its --out). The owner's Ardia, or any other agent's, never has
// one, so it is never signalled. A --under that is shallower than two folders, a shared temporary folder, or the
// home folder or one above it is refused (exit 64): it could hold someone else's instances. The environment is read again just before every signal (SIGTERM, then SIGKILL after
// --quit-secs, default 15), and this process and its ancestors are never candidates. Exit 0 once none is left, 1 when
// some are still there after --kill-secs (default 5) more, listed on stdout, or when the environments can't be read at
// all. On Linux they come from /proc/<pid>/environ; on macOS from the kernel's KERN_PROCARGS2 through python3, because
// `ps -E` joins the environment with spaces, so a folder with a space in its name can't be told from the next variable.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { isAlive } from "../../lib/pid.mjs";

const MARKER_VARIABLES = ["ARDIA_DATA_DIR", "HOME"];

const PROCARGS2_HELPER = `import base64, ctypes, sys
CTL_KERN, KERN_PROCARGS2 = 1, 49
libc = ctypes.CDLL(None, use_errno=True)
libc.sysctl.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.c_uint, ctypes.c_void_p, ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p, ctypes.c_size_t]
def procargs2(pid):
    mib = (ctypes.c_int * 3)(CTL_KERN, KERN_PROCARGS2, pid)
    size = ctypes.c_size_t(0)
    if libc.sysctl(mib, 3, None, ctypes.byref(size), None, 0) != 0 or size.value == 0:
        return None
    buf = ctypes.create_string_buffer(size.value)
    if libc.sysctl(mib, 3, buf, ctypes.byref(size), None, 0) != 0:
        return None
    return ctypes.string_at(buf, size.value)
for arg in sys.argv[1:]:
    raw = procargs2(int(arg))
    if raw:
        print(arg, base64.b64encode(raw).decode())
`;

const real = (dir) => {
  try {
    return realpathSync(dir).replace(/\/+$/, "");
  } catch {
    return dir.replace(/\/+$/, "");
  }
};

export function markerProblem(dir, { home = homedir(), temps = ["/tmp", "/private/tmp", "/var/tmp", tmpdir()] } = {}) {
  const d = real(resolve(dir));
  const h = real(home);
  if (d.split("/").filter(Boolean).length < 2) return `${dir} is too shallow to be a gate's own folder`;
  if (h === d || h.startsWith(`${d}/`)) return `${dir} holds the home folder`;
  if (temps.map(real).includes(d)) return `${dir} is a shared temporary folder`;
  return null;
}

const forms = (dir) => {
  const problem = markerProblem(dir);
  if (problem) throw new Error(`bench-sweep: refusing --under ${problem}`);
  return [...new Set([resolve(dir).replace(/\/+$/, ""), real(resolve(dir))])];
};

export const insideAny = (value, dirs) => dirs.some((d) => value === d || value.startsWith(`${d}/`));

export function canonical(path) {
  const rest = [];
  let dir = resolve(path);
  for (let i = 0; i < 256; i++) {
    try {
      return [realpathSync(dir), ...rest].join("/").replace(/\/+$/, "") || "/";
    } catch {
      const up = dirname(dir);
      if (up === dir) return resolve(path);
      rest.unshift(basename(dir));
      dir = up;
    }
  }
  return resolve(path);
}

export function markedBy(env, dirs) {
  return MARKER_VARIABLES.some((name) => typeof env[name] === "string" && env[name].startsWith("/") && (insideAny(env[name], dirs) || insideAny(canonical(env[name]), dirs)));
}

export function decodeProcArgs2(bytes) {
  if (bytes.length < 4) return null;
  let argc = bytes.readInt32LE(0);
  if (argc < 0) return null;
  let at = bytes.indexOf(0, 4);
  if (at === -1) return null;
  while (at < bytes.length && bytes[at] === 0) at++;
  for (; argc > 0; argc--) {
    const end = bytes.indexOf(0, at);
    if (at >= bytes.length || end === -1) return null;
    at = end + 1;
  }
  const env = {};
  while (at < bytes.length && bytes[at] !== 0) {
    const end = bytes.indexOf(0, at);
    if (end === -1) return null;
    const entry = bytes.toString("utf8", at, end);
    const equals = entry.indexOf("=");
    if (equals > 0) env[entry.slice(0, equals)] = entry.slice(equals + 1);
    at = end + 1;
  }
  return env;
}

export function readProcArgs2(pids, python = "python3") {
  const read = new Map();
  if (!pids.length) return read;
  let output;
  try {
    output = execFileSync(python, ["-I", "-c", PROCARGS2_HELPER, ...pids.map(String)], { encoding: "utf8", maxBuffer: 256 << 20, stdio: ["ignore", "pipe", "pipe"] });
  } catch (error) {
    const reason = String(error.stderr ?? "").trim().split("\n").at(-1) || error.message;
    throw new Error(`bench-sweep: couldn't read process environments with ${python}: ${reason}`);
  }
  for (const line of output.split("\n")) {
    const [pid, encoded] = line.split(" ");
    const env = encoded ? decodeProcArgs2(Buffer.from(encoded, "base64")) : null;
    if (env) read.set(+pid, env);
  }
  return read;
}

export function environmentOf(pid) {
  if (process.platform === "linux") {
    try {
      return Object.fromEntries(readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").filter(Boolean).map((kv) => [kv.slice(0, kv.indexOf("=")), kv.slice(kv.indexOf("=") + 1)]));
    } catch {
      return null;
    }
  }
  return readProcArgs2([pid]).get(pid) ?? null;
}

function environments() {
  if (process.platform === "linux") return readdirSync("/proc").filter((n) => /^\d+$/.test(n)).map((n) => [+n, environmentOf(+n)]);
  const pids = execFileSync("ps", ["-axo", "pid="], { encoding: "utf8", maxBuffer: 256 << 20, stdio: ["ignore", "pipe", "ignore"] }).split("\n").map((l) => +l.trim()).filter((pid) => pid > 0);
  const read = readProcArgs2(pids);
  if (!read.size) throw new Error("bench-sweep: couldn't read any process environments with KERN_PROCARGS2");
  return pids.map((pid) => [pid, read.get(pid) ?? null]);
}

export function parentOf(pid) {
  try {
    if (process.platform === "linux") return +readFileSync(`/proc/${pid}/stat`, "utf8").split(") ").pop().split(" ")[1];
    return +execFileSync("ps", ["-o", "ppid=", "-p", String(pid)], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch {
    return NaN;
  }
}

function ancestors() {
  const mine = new Set([process.pid]);
  let pid = process.ppid;
  for (let i = 0; i < 64 && pid > 1 && !mine.has(pid); i++) {
    mine.add(pid);
    pid = parentOf(pid);
  }
  return mine;
}

export function findMarked(dirs, { exclude = ancestors() } = {}) {
  const all = dirs.flatMap(forms);
  return environments().filter(([pid, env]) => !exclude.has(pid) && env && markedBy(env, all)).map(([pid]) => pid);
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export function isDeadProcStat(stat) {
  const end = stat.lastIndexOf(") ");
  if (end === -1) return false;
  const state = stat[end + 2];
  return state === "Z" || state === "X" || state === "x";
}

export function isDeadPsStat(stat) {
  const trimmed = stat.trim();
  return !trimmed || /^[ZXx]/.test(trimmed);
}

export function exited(pid) {
  if (!isAlive(pid)) return true;
  try {
    if (process.platform === "linux") return isDeadProcStat(readFileSync(`/proc/${pid}/stat`, "utf8"));
    return isDeadPsStat(execFileSync("ps", ["-o", "stat=", "-p", String(pid)], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }));
  } catch {
    return true;
  }
}

export async function stopMarked(dirs, { quitSecs = 15, killSecs = 5 } = {}) {
  const all = dirs.flatMap(forms);
  const exclude = ancestors();
  const stillMarked = (pid) => {
    const env = environmentOf(pid);
    return !!env && markedBy(env, all);
  };
  const signal = (pid, sig) => {
    if (!stillMarked(pid)) return false;
    try {
      process.kill(pid, sig);
      return true;
    } catch {
      return false;
    }
  };
  const found = findMarked(dirs, { exclude });
  for (const pid of found) signal(pid, "SIGTERM");
  const stillThere = (pid) => {
    if (exited(pid)) return false;
    const env = environmentOf(pid);
    return !env || !Object.keys(env).length || markedBy(env, all);
  };
  const left = () => [...new Set([...found.filter(stillThere), ...findMarked(dirs, { exclude })])];
  for (const end = Date.now() + quitSecs * 1000; left().length && Date.now() < end; ) await sleep(250);
  for (const pid of left()) signal(pid, "SIGKILL");
  let remaining = left();
  for (const end = Date.now() + killSecs * 1000; remaining.length && Date.now() < end; remaining = left()) await sleep(100);
  return { found, left: remaining };
}

async function main() {
  const { values: opt, positionals } = parseArgs({ allowPositionals: true, options: { under: { type: "string", multiple: true, default: [] }, "quit-secs": { type: "string", default: "15" }, "kill-secs": { type: "string", default: "5" }, help: { type: "boolean", short: "h" } } });
  if (opt.help || !["stop", "list"].includes(positionals[0]) || !opt.under.length) {
    const lines = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
    console.log(lines.slice(0, lines.findIndex((l) => !l.startsWith("//"))).map((l) => l.replace(/^\/\/ ?/, "")).join("\n"));
    process.exit(opt.help ? 0 : 64);
  }
  if (positionals[0] === "list") {
    for (const pid of findMarked(opt.under)) console.log(pid);
    return;
  }
  for (const dir of opt.under) {
    const problem = markerProblem(dir);
    if (problem) {
      console.log(`bench-sweep: refusing --under ${problem}`);
      process.exit(64);
    }
  }
  const { found, left } = await stopMarked(opt.under, { quitSecs: +opt["quit-secs"], killSecs: +opt["kill-secs"] });
  if (found.length) console.log(`bench-sweep: stopped ${found.join(", ")}`);
  if (left.length) console.log(`bench-sweep: still running: ${left.join(", ")}`);
  process.exit(left.length ? 1 : 0);
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  main().catch((error) => {
    console.log(error.message);
    process.exit(1);
  });
}
