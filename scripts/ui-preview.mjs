#!/usr/bin/env node
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, readdirSync, watch } from "node:fs";
import { createInterface } from "node:readline";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const binary = "ui-preview";

export function rebuildLoop(build, launch) {
  let running;
  let pending = false;
  let closed = false;
  let preview;

  async function run() {
    while (pending && !closed) {
      pending = false;
      const executable = await build();
      if (!executable || pending || closed) continue;
      const previous = preview;
      preview = undefined;
      await previous?.stop();
      if (!closed) preview = launch(executable);
    }
  }

  return {
    rebuild() {
      pending = true;
      running ??= run().finally(() => {
        running = undefined;
      });
      return running;
    },
    async close() {
      closed = true;
      await preview?.stop();
      await running;
    },
  };
}

async function buildPopovers(signal) {
  if (process.platform !== "darwin") throw new Error("Native popovers require macOS");
  const sources = "crates/ardia-app/swift/popovers";
  const out = resolve(root, process.env.CARGO_TARGET_DIR || "target", "panel-preview");
  mkdirSync(out, { recursive: true });
  const executable = resolve(out, "ui-preview-popovers");
  const files = readdirSync(resolve(root, sources)).filter((file) => file.endsWith(".swift"));
  const child = spawn("xcrun", [
    "swiftc", "-swift-version", "5", ...files.map((file) => resolve(root, sources, file)),
    "scripts/ui-preview-popovers/main.swift", "-o", executable,
  ], { cwd: root, signal, stdio: "inherit" });
  const [code] = await once(child, "close").catch((error) => {
    if (signal.aborted) return [1];
    throw error;
  });
  return code === 0 ? executable : undefined;
}

async function build(signal) {
  const features = process.platform === "linux" ? "ardia-ui/preview,ardia-app/attached-harness" : "ardia-ui/preview";
  const cargo = [
    "build", "--locked", "-p", "ardia-ui", "-p", "ardia-app", "--bin", binary, "--features", features,
    "--config", "profile.dev.package.ardia-ui.opt-level=0",
    "--config", "profile.dev.package.ardia-ui.debug=0",
    "--message-format=json-render-diagnostics",
  ];
  const command = `
    set -e
    source scripts/lib/runtime-shaders.sh
    set_shader_flags ardia-ui
    if [[ $(uname -s) == Darwin && -z "$MACOSX_DEPLOYMENT_TARGET" ]]; then
      source scripts/lib/releases.sh
      export MACOSX_DEPLOYMENT_TARGET=$(app_version_setting ARDIA_MIN_MACOS)
    fi
    exec cargo "$@" "\${shader_flags[@]}"
  `;
  const child = spawn("scripts/agent/run", ["--local", "--", "bash", "-c", command, binary, ...cargo], {
    cwd: root,
    env: { ...process.env, CARGO_INCREMENTAL: "1" },
    stdio: ["ignore", "pipe", "inherit"],
    detached: true,
  });
  const cancel = () => {
    if (child.pid && child.exitCode === null && !child.signalCode) process.kill(-child.pid, "SIGTERM");
  };
  signal.addEventListener("abort", cancel, { once: true });
  let executable;
  const lines = createInterface({ input: child.stdout });
  lines.on("line", (line) => {
    if (!line.startsWith("{")) return;
    const event = JSON.parse(line);
    if (event.reason === "compiler-artifact" && event.target.name === binary) executable = event.executable;
  });
  try {
    const [code] = await once(child, "close");
    if (code === 0 && !executable) throw new Error("Cargo did not report a ui-preview executable");
    return code === 0 ? executable : undefined;
  } finally {
    signal.removeEventListener("abort", cancel);
  }
}

function launch(executable, args) {
  const child = spawn(executable, args, { cwd: root, stdio: "inherit" });
  const done = once(child, "close").then(([code]) => code, (error) => {
    console.error(error.message);
    return 1;
  });
  return {
    done,
    async stop() {
      if (child.exitCode === null && !child.signalCode) child.kill();
      const timeout = setTimeout(() => child.kill("SIGKILL"), 2000);
      await done;
      clearTimeout(timeout);
    },
  };
}

async function main(args) {
  if (args.includes("--help")) {
    console.log(`Usage: scripts/ui-preview.mjs [--watch] [browser [hover-card | sidebar | tabs] | components [SECTION] [--scroll PIXELS] | switcher | report [sheet] | live [alert] | dialog | menu | history | find | glass | settings | bookmarks | popovers | ntp [ask | check-in | postcard | personalize] | STEP [SOURCE]]
Steps: intro, source (default), layout, tabs, look, searchPrivacy, pins, home, outro
Examples: scripts/ui-preview.mjs --watch layout fresh
          scripts/ui-preview.mjs components buttons --scroll 1200
          scripts/ui-preview.mjs live alert`);
    return;
  }
  const controller = new AbortController();
  const { signal } = controller;
  const stop = () => controller.abort();
  process.once("SIGINT", stop);
  process.once("SIGTERM", stop);
  const native = args[args[0] === "--watch" ? 1 : 0] === "popovers";
  const compile = native ? buildPopovers : build;
  if (args[0] !== "--watch") {
    const executable = await compile(signal);
    if (!executable || signal.aborted) return 1;
    const preview = launch(executable, args);
    signal.addEventListener("abort", () => preview.stop(), { once: true });
    return await preview.done;
  }
  const loop = rebuildLoop(() => compile(signal), (exe) => launch(exe, args.slice(1)));
  let timer;
  const fail = (error) => {
    console.error(error);
    process.exitCode = 1;
    stop();
  };
  const rebuild = () => loop.rebuild().catch(fail);
  const directories = native
    ? ["crates/ardia-app/swift/popovers", "scripts/ui-preview-popovers"]
    : ["crates/ardia-ui", "crates/ardia-theme"];
  for (const dir of directories) {
    const watcher = watch(resolve(root, dir), { recursive: true, signal }, (_, file) => {
      if (file && !/\.(swift|rs|toml|json|svg|png|webp)$/.test(file)) return;
      clearTimeout(timer);
      timer = setTimeout(rebuild, 80);
    });
    watcher.on("error", fail);
  }
  console.error("Watching " + directories.join(" and ") + ". Press Ctrl-C to stop.");
  const stopped = once(signal, "abort");
  rebuild();
  await stopped;
  clearTimeout(timer);
  await loop.close();
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2)) ?? process.exitCode;
