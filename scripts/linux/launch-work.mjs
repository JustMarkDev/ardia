#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { closeSync, cpSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

import { displayLaunch, onPath, PACKAGED_BROWSER, resolveAppLayout, RUN_MARKER, seedSession, unpackPackage, watchProcessFamily } from "./smoke-gpui.mjs";

const USAGE = `usage: node scripts/linux/launch-work.mjs (--app DIR | --package FILE) --out DIR [--launches N]

Counts what the main thread of a packaged Linux Ardia does before its first window, and fails when a count is over its
ceiling in scripts/linux/launch-work.json. It launches once to fill a scratch data folder, then N times (default 10)
from copies of that folder. Needs strace, cc and xvfb-run.`;

const POLICY = "scripts/linux/launch-work.json";
const JOINS_SOURCE = fileURLToPath(new URL("./launch-work-joins.c", import.meta.url));
const FONT_INDEX = "Cache/font-index";
const FIRST_WINDOW = /^writev\(.*?iov_base="\\10\\0\\2\\0/;

export const COUNTS = {
  fontFilesParsed: {
    what: "font files the main thread opened on a launch with unchanged fonts",
    look: "third_party/gpui/gpui_linux/src/linux/font_index.rs, which should reuse its index (#13637)",
    from: (call) => call.match(/^open(?:at)?\(.*?"([^"]+\.(?:ttf|ttc|otf|otc))"/i)?.[1],
  },
  filesFlushed: {
    what: "files the main thread waited for the disk to store",
    look: "the paths above, then move the save to a worker or drop its flush (#13666)",
    from: (call) => call.match(/^(?:fsync|fdatasync|syncfs)\(\d+<([^>]*)>/)?.[1] ?? call.match(/^(?:fsync|fdatasync|syncfs|sync)\(/)?.[0],
  },
  threadsJoined: {
    what: "threads the main thread joined",
    look: "join() calls in crates/ardia-state/src/store.rs, crates/ardia-app/src/boot.rs and crates/ardia-app/src/coordinator/launch.rs",
    from: (call) => (call.startsWith('write(-1, "launch-work: join"') ? "" : undefined),
  },
};

export function readTrace(text) {
  const calls = text.split("\n");
  const started = calls.findLastIndex((call) => call.startsWith("execve(") && call.endsWith(" = 0") && basename(call.split('"')[1] ?? "") === PACKAGED_BROWSER);
  const window = calls.findIndex((call, at) => at > started && FIRST_WINDOW.test(call));
  if (started < 0 || window < 0) return null;
  const before = calls.slice(started, window);
  const found = Object.fromEntries(Object.entries(COUNTS).map(([name, { from }]) => [name, before.map(from).filter((item) => item !== undefined)]));
  if (!before.some((call) => call.startsWith('write(-1, "launch-work: ready"'))) throw new Error("launch work: the join counter wasn't loaded into Ardia, so joins can't be counted (launch-work-joins.c)");
  if (!found.fontFilesParsed.length && !before.some((call) => call.includes(FONT_INDEX))) {
    throw new Error(`launch work: the main thread read neither ${FONT_INDEX} nor a font, so fonts are loaded somewhere this check can't see. Update COUNTS in scripts/linux/launch-work.mjs`);
  }
  return found;
}

export function verdict(found, ceilings) {
  const lines = [];
  for (const [name, { what, look }] of Object.entries(COUNTS)) {
    const count = found[name].length;
    const ceiling = ceilings[name];
    if (count > ceiling) {
      const items = found[name].filter(Boolean);
      const shown = items.length ? `: ${items.slice(0, 5).join(", ")}${items.length > 5 ? `, and ${items.length - 5} more` : ""}` : "";
      lines.push(`FAIL  launch work: ${name} is ${count}, ${count - ceiling} over its ceiling of ${ceiling} (${what} before the first window${shown}). Look at ${look}`);
    } else if (count < ceiling) lines.push(`WARN  launch work: ${name} fell to ${count}. Lower its ceiling in ${POLICY} from ${ceiling} to ${count} so it stays there`);
    else lines.push(`PASS  launch work: ${name} is ${count}, at its ceiling`);
  }
  return lines;
}

export const readCeilings = () => JSON.parse(readFileSync(new URL("./launch-work.json", import.meta.url), "utf8")).ceilings;

export function skipReason({ wayland = false, xvfb = true, browser = PACKAGED_BROWSER }, env = process.env, arch = process.arch) {
  if (basename(browser) !== PACKAGED_BROWSER) return `its ceilings are for the packaged app, not a build named ${basename(browser)}`;
  if (wayland || !xvfb) return "it finds the first window on Xvfb only";
  if (arch !== "x64") return `its ceilings were measured on x64, not ${arch}`;
  if (env.CI && env.RELEASE_MODE !== "false") return "only linux.yml's verify job counts it on CI, never a release";
  const missing = ["strace", "cc"].filter((tool) => !onPath(tool, env.PATH));
  if (missing.length && !env.CI) return `needs ${missing.join(" and ")}`;
  return null;
}

export async function countLaunch({ layout, dataDir, env, out, noSandbox = false, timeoutMs = 60_000, onFamily = () => {}, settled = () => true }) {
  const joins = join(out, "launch-work-joins.so");
  const built = spawnSync("cc", ["-shared", "-fPIC", "-O2", "-Wall", "-Werror", "-o", joins, JOINS_SOURCE, "-ldl"], { encoding: "utf8" });
  if (built.status !== 0) throw new Error(`launch work: cc couldn't build the join counter: ${built.error?.message ?? built.stderr.trim()}`);
  const trace = join(out, "launch-work.strace");
  rmSync(trace, { force: true });
  const { command, args, env: launchEnv } = displayLaunch({ noSandbox }, layout.launcher, { ...env, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: dataDir, [RUN_MARKER]: randomUUID() });
  args.splice(args.indexOf(layout.launcher), 0, "strace", "-o", trace, "-y", "-e", "trace=execve,?open,openat,fsync,fdatasync,syncfs,sync,write,writev", "-E", `LD_PRELOAD=${joins}`);
  const log = join(out, "launch-work.log");
  const output = openSync(log, "w");
  const proc = spawn(command, args, { cwd: layout.runtime, env: launchEnv, detached: true, stdio: ["ignore", output, output] });
  closeSync(output);
  let ended = null;
  proc.on("error", (error) => (ended = error.message));
  proc.on("exit", (code, signal) => (ended ??= `exit ${code ?? signal}`));
  const family = proc.pid ? watchProcessFamily(proc.pid, { marker: launchEnv[RUN_MARKER] }) : null;
  if (family) onFamily(family);
  try {
    const deadline = Date.now() + timeoutMs;
    for (;;) {
      const over = ended ?? (Date.now() > deadline ? `nothing after ${timeoutMs / 1000} s` : null);
      const found = existsSync(trace) ? readTrace(readFileSync(trace, "latin1")) : null;
      if (found && settled()) return found;
      if (over) throw new Error(`launch work: Ardia's first window never showed up in the trace (${over}). If the app opens windows differently now, update FIRST_WINDOW in scripts/linux/launch-work.mjs. ${readFileSync(log, "utf8").trim().slice(-600)}`);
      await sleep(50);
    }
  } finally {
    await family?.stop();
  }
}

export async function checkLaunchWork(options) {
  const started = performance.now();
  seedSession(options.dataDir);
  const lines = verdict(await countLaunch(options), readCeilings());
  lines.push(`INFO  launch work: took ${((performance.now() - started) / 1000).toFixed(1)} s`);
  return lines;
}

async function main() {
  const { values } = parseArgs({ options: { app: { type: "string" }, package: { type: "string" }, out: { type: "string" }, launches: { type: "string", default: "10" }, "no-sandbox": { type: "boolean" }, help: { type: "boolean", short: "h" } } });
  const launches = Number(values.launches);
  if (values.help) return console.log(USAGE);
  if (Boolean(values.app) === Boolean(values.package) || !values.out || !Number.isSafeInteger(launches) || launches < 1) {
    console.error(USAGE);
    process.exit(64);
  }
  const out = resolve(values.out);
  mkdirSync(out, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), "ardia-launch-work-"));
  try {
    const layout = values.app ? resolveAppLayout(resolve(values.app)) : unpackPackage(resolve(values.package), scratch);
    const used = join(scratch, "used");
    mkdirSync(used);
    seedSession(used);
    const launch = { layout, env: process.env, out, noSandbox: values["no-sandbox"] };
    const indexed = Date.now() + 15_000;
    const first = await countLaunch({ ...launch, dataDir: used, settled: () => existsSync(join(used, FONT_INDEX)) || Date.now() > indexed });
    console.log(`first launch, new data folder: ${JSON.stringify(first, (_, value) => (Array.isArray(value) ? value.length : value))}`);
    const failures = new Set();
    for (let at = 1; at <= launches; at += 1) {
      const dataDir = join(scratch, `launch-${at}`);
      cpSync(used, dataDir, { recursive: true, filter: (path) => !/(Singleton\w+|\.sock|\.lock)$/.test(path) });
      const lines = await checkLaunchWork({ ...launch, dataDir });
      console.log(`launch ${at}\n  ${lines.join("\n  ")}`);
      for (const line of lines) if (line.startsWith("FAIL")) failures.add(line);
    }
    if (failures.size) process.exitCode = 1;
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  await main();
}
