import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdtempSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname, relative } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { fixtureSeed, writeSeededBlocker } from "./ubo/fixture.mjs";
import { SEED_PATH } from "./ubo/seed.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const bundler = join(root, "scripts/build-gpui-macos.sh");
const onMac = { skip: process.platform !== "darwin" && "the bundler packages a macOS app and runs only on a Mac" };

function dryRun(t, ...extra) {
  const out = mkdtempSync(join(tmpdir(), "gpui-bundle-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const result = spawnSync("bash", [bundler, "--dry-run", "--no-framework", "--skip-build", "--out", out, ...extra], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, CARGO_TARGET_DIR: join(out, "target") },
  });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout;
}

function makeFakeTools(binDir, { failActool = false, build = false, failClone = false } = {}) {
  const writeTool = (name, body) => {
    const file = join(binDir, name);
    writeFileSync(file, `#!/usr/bin/env bash\nset -euo pipefail\n${body}\n`);
    chmodSync(file, 0o755);
  };
  writeTool(
    "xcrun",
    `if [[ "\${1:-}" == actool ]]; then
  shift
  ${failActool ? "exit 1" : ""}
  out_dir=""
  app_icon=""
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --compile) out_dir="$2"; shift 2 ;;
      --app-icon) app_icon="$2"; shift 2 ;;
      *) shift ;;
    esac
  done
  printf fake-car-%s "$app_icon" > "$out_dir/Assets.car"
  printf fake-icns-%s "$app_icon" > "$out_dir/$app_icon.icns"
  exit 0
fi
exit 1`,
  );
  writeTool(
    "xmllint",
    `if [[ -p "$CARGO_TARGET_DIR/icons" ]]; then echo ready > "$CARGO_TARGET_DIR/icons"; fi
exec /usr/bin/xmllint "$@"`,
  );
  writeTool("iconutil", `out=""\nwhile [[ $# -gt 0 ]]; do [[ "$1" == -o ]] && { out="$2"; shift 2; } || shift; done\nprintf flat-icns > "$out"`);
  writeTool("otool", `echo "@executable_path/../Frameworks"`);
  writeTool("install_name_tool", `exit 0`);
  writeTool("codesign", `exit 0`);
  writeTool("curl", `exit 1`);
  if (failClone) {
    writeTool("cp", `if [[ "$1" == -c && "$2" == "$CARGO_TARGET_DIR/debug/ardia" ]]; then
  touch "$CARGO_TARGET_DIR/clone-attempted"
  exit 1
fi
exec /bin/cp "$@"`);
  }
  if (build) {
    writeTool("rustup", `[[ "$1" == which ]] && echo "${binDir}/$2"`);
    writeTool("cargo", `cd "$CARGO_TARGET_DIR"
for dir in gpui-ubol-webkit gpui-hsts-preload gpui-ubo/ubo; do
  until [[ -d "$dir" ]]; do
    (( SECONDS < 10 )) || { echo "Cargo never saw $dir" >&2; exit 1; }
    sleep 0.05
  done
done`);
  }
}

function preparedUbo(target, seed) {
  const script = readFileSync(join(root, "crates/ardia-app/resources/ubo.sh"), "utf8");
  const setting = (name) => new RegExp(`^${name}="([^"]+)"`, "m").exec(script)[1];
  const ubo = join(target, "gpui-ubo/ubo");
  writeSeededBlocker(join(ubo, "ext"), { seed });
  writeFileSync(join(ubo, ".version"), `${setting("UBO_VERSION")}-${setting("UBO_PATCH")}\n`);
}

function realPackage(t, extra, opts = {}) {
  const work = mkdtempSync(join(tmpdir(), "gpui-real-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const target = join(work, "target");
  const debugDir = join(target, "debug");
  const binDir = join(work, "bin");
  const out = swapOut(t, join(work, "out"));
  mkdirSync(debugDir, { recursive: true });
  mkdirSync(binDir, { recursive: true });
  writeFileSync(join(debugDir, "ardia"), "stub-ardia");
  chmodSync(join(debugDir, "ardia"), 0o755);
  makeFakeTools(binDir, opts);
  if (opts.ubo !== undefined) preparedUbo(target, opts.ubo);
  const result = spawnSync("bash", [bundler, "--no-framework", ...(opts.build ? [] : ["--skip-build"]), "--out", out, ...extra], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, CI: "1", CARGO_TARGET_DIR: target, PATH: `${binDir}:${process.env.PATH}`, ...(opts.env ?? {}) },
  });
  if (opts.expectFailure) {
    assert.notEqual(result.status, 0, "the bundler should refuse");
    return { app: join(out, "Ardia.app"), target, stderr: result.stderr };
  }
  assert.equal(result.status, 0, result.stderr);
  return { app: join(out, "Ardia.app"), target, stderr: result.stderr };
}

test("the app executable falls back to a regular copy when cloning fails", onMac, (t) => {
  const { app, target } = realPackage(t, [], { failClone: true });
  assert.ok(existsSync(join(target, "clone-attempted")));
  assert.equal(readFileSync(join(app, "Contents/MacOS/ardia"), "utf8"), "stub-ardia");
});

test("Cargo sees all three resource builds and failed downloads still warn and package offline", onMac, (t) => {
  const { app, stderr } = realPackage(t, [], { build: true });
  assert.match(stderr, /the WebKit content rules could not be built; WebKit tabs have no ad blocking/);
  assert.match(stderr, /the HSTS preload list could not be built; WebKit tabs upgrade only known hosts/);
  assert.match(stderr, /uBlock Origin could not be prepared; the app has no content blocker/);
  assert.ok(existsSync(join(app, "Contents/MacOS/ardia")));
});

test("unsigned releases assemble assets during Cargo and only stage successful compiler outputs", onMac, (t) => {
  const work = mkdtempSync(join(tmpdir(), "gpui-unsigned-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const bin = join(work, "bin");
  const out = swapOut(t, join(work, "out"));
  const target = join(work, "target");
  const binary = join(target, "release/ardia");
  mkdirSync(dirname(binary), { recursive: true });
  mkdirSync(bin);
  makeFakeTools(bin, { build: true });
  writeFileSync(binary, "stale", { mode: 0o755 });
  assert.equal(spawnSync("mkfifo", [join(target, "icons")]).status, 0);
  writeFileSync(join(bin, "cargo"), `#!/usr/bin/env bash
set -eu
cd "$CARGO_TARGET_DIR"
read -r ready < icons
if [[ "$CARGO_RESULT" != 0 ]]; then exit "$CARGO_RESULT"; fi
printf fresh > release/ardia
printf popovers > release/libardia_popovers.dylib
`);
  const build = (code, args = ["--release", "--brand", "release", "--no-framework", "--out", out], defer = "1") =>
    spawnSync("bash", [bundler, ...args], {
      cwd: root, encoding: "utf8", timeout: 30000,
      env: { ...process.env, CI: "true", CARGO_TARGET_DIR: target, CARGO_RESULT: String(code), ARDIA_DEFER_SIGNING: defer, PATH: `${bin}:${process.env.PATH}` },
    });
  const failed = build(42);
  assert.equal(failed.status, 42, failed.stderr);
  assert.deepEqual(readdirSync(out), []);
  const built = build(0);
  assert.equal(built.status, 0, built.stderr);
  const contents = join(out, "Ardia.app/Contents");
  assert.equal(readFileSync(join(contents, "MacOS/ardia"), "utf8"), "fresh");
  assert.equal(readFileSync(join(contents, "Frameworks/libardia_popovers.dylib"), "utf8"), "popovers");
  assert.equal(readFileSync(join(contents, "Resources/Assets.car"), "utf8"), "fake-car-AppIcon");
  const devOut = swapOut(t, join(work, "dev-out"));
  const devBinary = join(target, "debug/ardia");
  mkdirSync(dirname(devBinary), { recursive: true });
  writeFileSync(devBinary, "stale", { mode: 0o755 });
  writeFileSync(join(bin, "cargo"), `#!/usr/bin/env bash
set -eu
cd "$CARGO_TARGET_DIR"
read -r ready < icons
if [[ "$CARGO_RESULT" != 0 ]]; then exit "$CARGO_RESULT"; fi
printf fresh-dev > debug/ardia
`);
  const devFailed = build(42, ["--no-framework", "--out", devOut], "0");
  assert.equal(devFailed.status, 42, devFailed.stderr);
  assert.deepEqual(readdirSync(devOut), []);
  const devBuilt = build(0, ["--no-framework", "--out", devOut], "0");
  assert.equal(devBuilt.status, 0, devBuilt.stderr);
  assert.equal(readFileSync(join(devOut, "Ardia.app/Contents/MacOS/ardia"), "utf8"), "fresh-dev");
  assert.equal(readFileSync(join(devOut, "Ardia.app/Contents/Resources/Assets.car"), "utf8"), "fake-car-AppIcon-Dev");
});

function swapLockOf(out) {
  return `/tmp/ardia-app-swap-${createHash("sha256").update(realpathSync(out)).digest("hex").slice(0, 16)}.lockf`;
}

function swapOut(t, out) {
  mkdirSync(out, { recursive: true });
  const lock = swapLockOf(out);
  t.after(() => rmSync(lock, { force: true }));
  return out;
}

function swapRig(t) {
  const work = mkdtempSync(join(tmpdir(), "gpui-swap-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const out = swapOut(t, join(work, "out"));
  const lock = swapLockOf(out);
  const log = join(work, "swap.log");
  const binDir = join(work, "bin");
  mkdirSync(binDir, { recursive: true });
  makeFakeTools(binDir);
  writeFileSync(
    join(binDir, "mv"),
    `#!/usr/bin/env bash
if [[ "\${2:-}" == "$SWAP_APP" ]]; then
  printf 'start %s\\n' "$BUILD_NAME" >> "$SWAP_LOG"
  sleep "$SWAP_HOLD"
  /bin/mv "$@" || exit
  printf 'end %s\\n' "$BUILD_NAME" >> "$SWAP_LOG"
  exit 0
fi
exec /bin/mv "$@"
`,
  );
  chmodSync(join(binDir, "mv"), 0o755);
  const build = (name, hold) => {
    const target = join(work, `target-${name}`);
    mkdirSync(join(target, "debug"), { recursive: true });
    writeFileSync(join(target, "debug/ardia"), `stub-${name}`);
    chmodSync(join(target, "debug/ardia"), 0o755);
    return {
      args: [bundler, "--no-framework", "--skip-build", "--out", out],
      options: {
        cwd: root,
        encoding: "utf8",
        env: {
          ...process.env,
          CI: "1",
          CARGO_TARGET_DIR: target,
          PATH: `${binDir}:${process.env.PATH}`,
          SWAP_APP: join(out, "Ardia.app"),
          SWAP_LOG: log,
          SWAP_HOLD: String(hold),
          BUILD_NAME: name,
        },
      },
    };
  };
  const swaps = () => (existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : []);
  const runToEnd = (name, hold) => {
    const { args, options } = build(name, hold);
    const started = Date.now();
    const result = spawnSync("bash", args, { ...options, timeout: 40_000 });
    return { ...result, seconds: (Date.now() - started) / 1000 };
  };
  const start = (name, hold) => {
    const { args, options } = build(name, hold);
    const child = spawn("bash", args, { ...options, detached: true, stdio: ["ignore", "ignore", "pipe"] });
    let stderr = "";
    child.stderr.setEncoding("utf8").on("data", (chunk) => (stderr += chunk));
    const exited = new Promise((resolve) => child.on("exit", (status, signal) => resolve({ status, signal, stderr })));
    t.after(() => {
      try {
        process.kill(-child.pid, "SIGKILL");
      } catch {}
    });
    return { child, exited };
  };
  const appBinary = () => readFileSync(join(out, "Ardia.app/Contents/MacOS/ardia"), "utf8");
  const outEntries = () => readdirSync(out).sort();
  return { out, lock, swaps, runToEnd, start, appBinary, outEntries };
}

async function until(check, what, seconds = 40) {
  const deadline = Date.now() + seconds * 1000;
  while (!check() && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 50));
  assert.ok(check(), `timed out waiting for ${what}`);
}

test("a build SIGKILLed while it swaps the app in leaves no lock behind, so the next build into that folder swaps at once (#12194)", onMac, async (t) => {
  const rig = swapRig(t);
  const killed = rig.start("killed", 60);
  await until(() => rig.swaps().includes("start killed"), "the first build to start its swap");
  process.kill(-killed.child.pid, "SIGKILL");
  assert.equal((await killed.exited).signal, "SIGKILL");
  const next = rig.runToEnd("next", 0);
  assert.equal(next.status, 0, next.stderr);
  assert.ok(next.seconds < 30, `the next build waited ${next.seconds}s on a dead build's lock`);
  assert.deepEqual(rig.swaps(), ["start killed", "start next", "end next"]);
  assert.equal(rig.appBinary(), "stub-next");
  assert.ok(existsSync(rig.lock), `the swap ran under ${rig.lock}`);
});

test("a stale .ardia-app-swap folder an older killed build left behind does not block the next build (#12194)", onMac, (t) => {
  const rig = swapRig(t);
  mkdirSync(join(rig.out, ".ardia-app-swap"), { recursive: true });
  const next = rig.runToEnd("next", 0);
  assert.equal(next.status, 0, next.stderr);
  assert.ok(next.seconds < 30, `the build waited ${next.seconds}s on a stale swap folder`);
  assert.equal(rig.appBinary(), "stub-next");
});

test("concurrent builds into one folder swap the app in one at a time, and all of them finish", onMac, async (t) => {
  const rig = swapRig(t);
  const builds = ["a", "b", "c"].map((name) => rig.start(name, 1.5));
  const results = await Promise.all(builds.map((build) => build.exited));
  for (const result of results) assert.equal(result.status, 0, result.stderr);
  const swaps = rig.swaps();
  assert.equal(swaps.length, 6, swaps.join(", "));
  for (let i = 0; i < swaps.length; i += 2) {
    const name = swaps[i].replace(/^start /, "");
    assert.deepEqual(swaps.slice(i, i + 2), [`start ${name}`, `end ${name}`], `swaps overlapped: ${swaps.join(", ")}`);
  }
  assert.equal(rig.appBinary(), `stub-${swaps.at(-1).replace(/^end /, "")}`);
  assert.deepEqual(rig.outEntries(), ["Ardia.app"]);
});

test("the swap lock lives outside the output folder, keyed by the folder's real path, so a symlinked or relative --out shares it (#12194)", onMac, (t) => {
  const work = mkdtempSync(join(tmpdir(), "gpui-swap-key-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const out = join(work, "real-out");
  mkdirSync(out);
  symlinkSync(out, join(work, "linked-out"));
  const lockIn = (outArg, cwd) => {
    const result = spawnSync("bash", [bundler, "--dry-run", "--no-framework", "--skip-build", "--out", outArg], {
      cwd,
      encoding: "utf8",
      env: { ...process.env, CARGO_TARGET_DIR: join(work, "target") },
    });
    assert.equal(result.status, 0, result.stderr);
    const swap = result.stdout.match(/\n\+ lockf -s -k -t 60 (\S+) \/bin\/sh -c .+ swap-in-app \S+\/Ardia\.app \S+\/\.ardia-app-partial\.\w+\/Ardia\.app\n/);
    assert.ok(swap, result.stdout);
    assert.doesNotMatch(result.stdout, /\+ (mkdir|rmdir) \S*\.ardia-app-swap\b/);
    return swap[1];
  };
  const direct = lockIn(out, root);
  assert.match(direct, /^\/tmp\/ardia-app-swap-[0-9a-f]{16}\.lockf$/);
  assert.equal(direct, swapLockOf(out));
  assert.equal(lockIn(join(work, "linked-out"), root), direct);
  assert.equal(lockIn(relative(root, out), root), direct);
  assert.equal(lockIn(`${out}/`, root), direct);
  assert.notEqual(lockIn(join(work, "other-out"), root), direct);
});

test("--require-ubo-seed bundles a seeded uBlock Origin and its seed, so a new profile's first page skips compiling every list (#13004)", onMac, (t) => {
  for (const extra of [["--require-ubo-seed"], []]) {
    const env = extra.length ? {} : { ARDIA_REQUIRE_UBO_SEED: "1" };
    const { app } = realPackage(t, extra, { ubo: fixtureSeed(), env });
    const bundled = join(app, "Contents/Resources/Extensions/ublock");
    assert.deepEqual(JSON.parse(readFileSync(join(bundled, SEED_PATH), "utf8")), fixtureSeed());
    assert.ok(existsSync(join(app, "Contents/Resources/Extensions/ublock.fingerprint")));
  }
});

test("--require-ubo-seed refuses a bundle whose uBlock Origin has no seed or a stale one, and a plain build still ships it unseeded (#13004)", onMac, (t) => {
  for (const seed of [null, fixtureSeed({ version: "1.77.4b46" })]) {
    const { stderr } = realPackage(t, ["--require-ubo-seed"], { ubo: seed, expectFailure: true });
    assert.match(stderr, /the bundled uBlock Origin has no seed for this build/);
  }
  const { app } = realPackage(t, [], { ubo: null });
  assert.ok(existsSync(join(app, "Contents/Resources/Extensions/ublock/manifest.json")));
  assert.ok(!existsSync(join(app, "Contents/Resources/Extensions/ublock", SEED_PATH)));
});

test("--require-ubo-seed refuses a bundle when uBlock Origin could not be prepared at all (#13004)", onMac, (t) => {
  const { stderr } = realPackage(t, ["--require-ubo-seed"], { build: true, expectFailure: true });
  assert.match(stderr, /uBlock Origin could not be prepared, and --require-ubo-seed needs a seeded content blocker/);
});

function workflowJob(workflow, name) {
  const start = workflow.indexOf(`\n  ${name}:\n`);
  assert.ok(start >= 0, `release.yml has a ${name} job`);
  const rest = workflow.slice(start + 1);
  const next = rest.slice(1).search(/\n  [a-z][\w-]*:\n/);
  return next < 0 ? rest : rest.slice(0, next + 1);
}

test("macOS release builds bundle the seed the release's own Linux job makes, handed over as an artifact (#13004)", () => {
  const release = readFileSync(join(root, ".github/workflows/release.yml"), "utf8");
  const linux = readFileSync(join(root, ".github/workflows/linux.yml"), "utf8");
  const seeder = workflowJob(release, "ubo-seed");
  assert.match(seeder, /\n    runs-on: ubuntu-24\.04\n/);
  assert.match(seeder, /ref: \$\{\{ needs\.preflight\.outputs\.port_sha \}\}/, "the seed is made for the commit the Mac app is built from");
  const linuxOutDir = /uses: \.\/\.github\/actions\/ubo-seed\n\s+with:\n\s+out_dir: (.*)\n/.exec(linux)[1];
  assert.match(seeder, new RegExp(`uses: \\./\\.github/actions/ubo\\n\\s+with:\\n\\s+out_dir: ${linuxOutDir.replace(/[$.{}]/g, "\\$&")}\\n`), "the release restores Linux CI's gpui-ubo-v2 entry at the path it was saved from");
  assert.match(seeder, /if: steps\.seeded\.outputs\.valid != 'true'\n\s+uses: \.\/\.github\/actions\/ubo-seed\n/, "a seed Linux CI already made is never redone");
  assert.match(seeder, /actions\/upload-artifact@[0-9a-f]{40}\n\s+with:\n\s+name: ubo-seeded\n/);
  assert.match(seeder, /include-hidden-files: true/, "ubo.sh's .version stamp travels with the seed, so the Mac build keeps it");
  assert.match(seeder, /gpui-ubo\/ubo\/\.version\n/);
  for (const name of ["build", "intel-build"]) {
    const job = workflowJob(release, name);
    assert.match(job, /\n    needs: \[preflight, ubo-seed\]\n/, name);
    const order = [
      /actions\/download-artifact@[0-9a-f]{40}\n\s+with:\n\s+name: ubo-seeded\n\s+path: \$\{\{ runner\.temp \}\}\/ubo-seeded\n/,
      /- id: gpui-cache\n/,
      /rm -rf "\$GPUI_TARGET_DIR\/gpui-ubo\/ubo"\n\s+mkdir -p "\$GPUI_TARGET_DIR\/gpui-ubo"\n\s+mv "\$RUNNER_TEMP\/ubo-seeded" "\$GPUI_TARGET_DIR\/gpui-ubo\/ubo"\n\s+node "\$GPUI_TREE\/scripts\/ubo\/seed\.mjs" --check --blocker "\$GPUI_TARGET_DIR\/gpui-ubo\/ubo\/ext"\n/,
      /- name: Build\n(?:.*\n){1,4}?\s+ARDIA_REQUIRE_UBO_SEED: "1"\n/,
    ].map((step) => job.search(step));
    assert.ok(order.every((at) => at >= 0), `${name} downloads, stages, checks and requires the seed: ${order}`);
    assert.deepEqual([...order].sort((x, y) => x - y), order, `${name} does those in order, before Build`);
    assert.doesNotMatch(job, /\*release-videos/, `${name} skips release videos since --phase build never reads them`);
  }
});

function localDependencies(file, text) {
  const deps = new Set();
  const dir = dirname(file);
  const add = (path) => {
    const rel = relative(root, join(root, path));
    if (!rel.startsWith("..") && existsSync(join(root, rel)) && statSync(join(root, rel)).isFile()) deps.add(rel);
  };
  if (/\.ya?ml$/.test(file)) {
    for (const [, path] of text.matchAll(/(?:^|[\s"'=(])\.?\/?((?:scripts|crates|packages|engine|apps)\/[\w./-]+\.(?:sh|py|mjs|cjs|js|tsv))\b/g)) add(path);
    for (const [, action] of text.matchAll(/uses: \.\/(\.github\/actions\/[\w-]+)/g)) add(`${action}/action.yml`);
  }
  if (/\.(sh|bash)$/.test(file) || /^#!.*bash/.test(text)) {
    for (const [, path] of text.matchAll(/\$\{?here\}?\/([\w./-]+)/g)) add(join(dir, path));
    for (const [, path] of text.matchAll(/\$\{?root\}?\/([\w./-]+)/g)) add(path);
  }
  if (file.endsWith(".py")) {
    for (const [, name] of text.matchAll(/^\s*(?:from|import) (\w+)/gm)) add(join(dir, `${name}.py`));
    for (const [, name] of text.matchAll(/HERE \/ '([\w./-]+)'/g)) add(join(dir, name));
  }
  if (file.endsWith(".mjs")) {
    for (const [, path] of text.matchAll(/from "(\.{1,2}\/[^"]+)"/g)) add(join(dir, path));
    for (const [, path] of text.matchAll(/new URL\("(\.{1,2}\/[^"]+)", import\.meta\.url\)/g)) add(join(dir, path));
  }
  return deps;
}

function dependencyClosure(entryText) {
  const seen = new Set();
  const queue = [...localDependencies(".github/workflows/release.yml", entryText)];
  while (queue.length) {
    const file = queue.shift();
    if (seen.has(file)) continue;
    seen.add(file);
    for (const dep of localDependencies(file, readFileSync(join(root, file), "utf8"))) queue.push(dep);
  }
  return [...seen].sort();
}

test("the release's ubo-seed job checks out every local file it runs, down to the engine fetch's Python helpers (#13004)", () => {
  const release = readFileSync(join(root, ".github/workflows/release.yml"), "utf8");
  const job = workflowJob(release, "ubo-seed");
  const sparse = /sparse-checkout: \|\n((?:\s{12}\/.*\n)+)/.exec(job)[1].trim().split(/\s+/).map((path) => path.slice(1));
  const covered = (path) => sparse.some((entry) => (entry.endsWith("/") ? path.startsWith(entry) : path === entry));
  const closure = dependencyClosure(job);
  for (const needed of ["scripts/linux/runtime_files.py", "scripts/linux/glibc_baseline.py", "scripts/linux/wayland_dispatch_probe.py", "engine/engine-key.sh", "crates/ardia-app/resources/ubo.sh", "scripts/ubo/seed.mjs"]) {
    assert.ok(closure.includes(needed), `the dependency walk reaches ${needed}: ${closure.join(", ")}`);
  }
  assert.deepEqual(closure.filter((path) => !covered(path)), [], "ubo-seed's sparse checkout misses files the job runs");
});

test("no workflow or action hands the uBlock Origin seed across operating systems through actions/cache (#13004)", () => {
  const files = [".github/workflows", ".github/actions"].flatMap((dir) =>
    readdirSync(join(root, dir), { recursive: true }).filter((file) => /\.ya?ml$/.test(file)).map((file) => join(root, dir, file)),
  );
  for (const file of files) {
    assert.doesNotMatch(readFileSync(file, "utf8"), /gpui-ubo-seeded|ubo-seed-restore/, relative(root, file));
  }
});

test("a real build leaves nothing but Ardia.app in its output folder", onMac, (t) => {
  const rig = swapRig(t);
  const built = rig.runToEnd("only", 0);
  assert.equal(built.status, 0, built.stderr);
  assert.deepEqual(rig.outEntries(), ["Ardia.app"]);
});

function plistValue(app, key) {
  const result = spawnSync("/usr/libexec/PlistBuddy", ["-c", `Print :${key}`, join(app, "Contents/Info.plist")], {
    encoding: "utf8",
  });
  return result.status === 0 ? result.stdout.trim() : null;
}

test("a release bundle compiles AppIcon.icon into its asset catalog, so the icon follows the Dark, Clear and Tinted styles", onMac, (t) => {
  const steps = dryRun(t, "--brand", "release");
  assert.match(steps, /actool --compile .* --app-icon AppIcon .*crates\/ardia-app\/resources\/AppIcon\.icon/);
  assert.doesNotMatch(steps, /Ardia\\? Dev/);
});

test("a dev bundle compiles the Debug icon instead and is named Ardia Dev", onMac, (t) => {
  const steps = dryRun(t);
  assert.match(steps, /actool --compile .* --app-icon AppIcon-Dev .*crates\/ardia-app\/resources\/AppIcon-Dev\.icon/);
  assert.match(steps, /CFBundleDisplayName -string Ardia\\ Dev/);
});

test("real release packaging copies Assets.car and AppIcon.icns and sets both icon keys in Info.plist", onMac, (t) => {
  const { app } = realPackage(t, ["--brand", "release"]);
  const resources = join(app, "Contents/Resources");
  assert.equal(readFileSync(join(resources, "Assets.car"), "utf8"), "fake-car-AppIcon");
  assert.equal(readFileSync(join(resources, "AppIcon.icns"), "utf8"), "fake-icns-AppIcon");
  assert.equal(plistValue(app, "CFBundleDisplayName"), "Ardia");
  assert.equal(plistValue(app, "CFBundleIconFile"), "AppIcon");
  assert.equal(plistValue(app, "CFBundleIconName"), "AppIcon");
});

test("real dev packaging copies Assets.car and AppIcon-Dev.icns and sets both icon keys in Info.plist", onMac, (t) => {
  const { app } = realPackage(t, []);
  const resources = join(app, "Contents/Resources");
  assert.equal(readFileSync(join(resources, "Assets.car"), "utf8"), "fake-car-AppIcon-Dev");
  assert.equal(readFileSync(join(resources, "AppIcon-Dev.icns"), "utf8"), "fake-icns-AppIcon-Dev");
  assert.equal(plistValue(app, "CFBundleDisplayName"), "Ardia Dev");
  assert.equal(plistValue(app, "CFBundleIconFile"), "AppIcon-Dev");
  assert.equal(plistValue(app, "CFBundleIconName"), "AppIcon-Dev");
});

test("the bundler names the engine's Alerts helpers after the app, so the notification prompt does not say Chromium", onMac, () => {
  const script = readFileSync(bundler, "utf8");
  assert.match(script, /\*"Alerts\)\.app"/);
  assert.match(script, /plutil -replace CFBundleName -string "\$app_name" "\$helper\/Contents\/Info\.plist"/);
  assert.match(script, /plutil -replace CFBundleDisplayName -string "\$app_name" "\$helper\/Contents\/Info\.plist"/);
});

test("when actool fails, release packaging keeps the flat AppIcon.icns and drops Assets.car", onMac, (t) => {
  const { app, stderr } = realPackage(t, ["--brand", "release"], { failActool: true });
  const resources = join(app, "Contents/Resources");
  assert.equal(existsSync(join(resources, "Assets.car")), false);
  assert.equal(readFileSync(join(resources, "AppIcon.icns"), "utf8"), "flat-icns");
  assert.equal(plistValue(app, "CFBundleIconFile"), "AppIcon");
  assert.equal(plistValue(app, "CFBundleIconName"), null);
  assert.match(stderr, /AppIcon\.icon could not be compiled/);
});

function planBuild(t, env, ...extra) {
  const out = mkdtempSync(join(tmpdir(), "gpui-bundle-arch-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  return spawnSync("bash", [bundler, "--dry-run", "--no-framework", "--release", "--out", out, ...extra], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, CARGO_TARGET_DIR: join(out, "target"), CI: "1", ARDIA_ARCH: "", ...env },
  });
}

test("release CI defers ad hoc signing to the packaging runner", onMac, (t) => {
  for (const defer of ["0", "1"]) {
    const result = planBuild(t, { ARDIA_DEFER_SIGNING: defer }, "--brand", "release");
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.includes("codesign --force"), defer === "0");
  }
});

test("an Intel build compiles for x86_64-apple-darwin and bundles from that target's folder", onMac, (t) => {
  for (const [how, env, extra] of [["--arch", {}, ["--arch", "x86_64"]], ["ARDIA_ARCH", { ARDIA_ARCH: "x86_64" }, []]]) {
    const result = planBuild(t, env, ...extra);
    assert.equal(result.status, 0, `${how}: ${result.stderr}`);
    const cargo = result.stdout.split("\n").filter((line) => / cargo build /.test(line));
    assert.equal(cargo.length, 1, `${how}: ${result.stdout}`);
    for (const line of cargo) assert.match(line, /--target x86_64-apple-darwin/, how);
    assert.match(result.stdout, /rustup.* rustup-target \S+ x86_64-apple-darwin\n/, how);
    assert.match(result.stdout, /\+ cp \S*\/target\/x86_64-apple-darwin\/release\/ardia \S*\/Contents\/MacOS\/ardia/, how);
  }
});

function planShaders(t, { metal, env = {} }, ...extra) {
  const work = mkdtempSync(join(tmpdir(), "gpui-bundle-shaders-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const bin = join(work, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "xcrun"), `#!/usr/bin/env bash\n[[ " $* " == *" metal "* ]] && exit ${metal ? 0 : 1}\nexit 1\n`);
  chmodSync(join(bin, "xcrun"), 0o755);
  const metadata = join(work, "metadata.json");
  const member = (name, features, dependencies = []) => ({ name, features: Object.fromEntries(features.map((feature) => [feature, []])), dependencies: dependencies.map((dependency) => ({ name: dependency })) });
  writeFileSync(metadata, JSON.stringify({ packages: [
    member("ardia-app", ["default", "test-build"], ["gpui_platform", "gpui_macos"]),
    member("gpui_macos", ["default", "runtime_shaders"], ["gpui_apple"]),
    member("gpui_platform", ["default", "runtime_shaders"], ["gpui_macos"]),
  ] }));
  writeFileSync(join(bin, "cargo"), `#!/usr/bin/env bash\n[[ "$1" == metadata ]] || exit 1\ncat ${JSON.stringify(metadata)}\n`);
  chmodSync(join(bin, "cargo"), 0o755);
  const clean = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^(CI|GITHUB_ACTIONS|GPUI_CHECKS_|ARDIA_)/.test(name)));
  const result = spawnSync("bash", [bundler, "--dry-run", "--no-framework", "--out", join(work, "out"), ...extra], {
    cwd: root,
    encoding: "utf8",
    env: { ...clean, CARGO: join(bin, "cargo"), CARGO_TARGET_DIR: join(work, "target"), PATH: `${bin}:${process.env.PATH}`, ...env },
  });
  assert.equal(result.status, 0, result.stderr);
  const cargo = result.stdout.split("\n").filter((line) => / cargo build /.test(line));
  assert.equal(cargo.length, 1, result.stdout);
  return { cargo: cargo[0], stderr: result.stderr, stdout: result.stdout };
}

const runtimeShaders = /--features gpui_macos\/runtime_shaders\\?,gpui_platform\/runtime_shaders /;

test("ardia-app depends on the GPUI crates whose runtime_shaders feature the bundler turns on", () => {
  const app = readFileSync(join(root, "crates/ardia-app/Cargo.toml"), "utf8");
  for (const crate of ["gpui_macos", "gpui_platform"]) {
    assert.match(app, new RegExp(`^${crate}(?:\\.workspace = true| = \\{ workspace = true)`, "m"), crate);
    assert.match(readFileSync(join(root, "third_party/gpui", crate, "Cargo.toml"), "utf8"), /^runtime_shaders = \[/m, crate);
  }
});

test("a dev build on a Mac without the Metal compiler builds GPUI's shaders at run time instead of failing (#8790)", onMac, (t) => {
  const { cargo, stderr } = planShaders(t, { metal: false });
  assert.match(cargo, runtimeShaders);
  assert.match(stderr, /no Metal compiler/);
});

test("a Mac with the Metal compiler keeps precompiled shaders unless --runtime-shaders asks for run-time ones", onMac, (t) => {
  assert.doesNotMatch(planShaders(t, { metal: true }).cargo, /runtime_shaders/);
  assert.match(planShaders(t, { metal: true }, "--runtime-shaders").cargo, runtimeShaders);
  assert.match(planShaders(t, { metal: true, env: { GPUI_CHECKS_RUNTIME_SHADERS: "1" } }).cargo, runtimeShaders);
});

test("a strict build never turns on run-time shaders by itself, so a shipped app never compiles them at launch", onMac, (t) => {
  for (const [extra, env] of [[["--release"], {}], [["--brand", "release"], {}], [[], { CI: "1" }], [["--strict-engine"], {}]]) {
    assert.doesNotMatch(planShaders(t, { metal: false, env }, ...extra).cargo, /runtime_shaders/, extra.join(" ") || JSON.stringify(env));
  }
  assert.match(planShaders(t, { metal: false }, "--release", "--runtime-shaders").cargo, runtimeShaders);
});

test("an Apple Silicon release build asks for compact unwind, so its executable keeps ~60 KB of DWARF __eh_frame instead of ~9 MB that macOS scans on a first launch (#8235)", onMac, (t) => {
  const quiet = { RUSTFLAGS: "", CARGO_ENCODED_RUSTFLAGS: "", CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS: "", CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS: "" };
  const compact = "-C\\ force-unwind-tables=no\\ -C\\ llvm-args=--emit-compact-unwind-non-canonical=true";
  const release = planShaders(t, { metal: true, env: quiet }, "--release");
  assert.ok(release.cargo.includes(` CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS=${compact} `), release.cargo);
  assert.doesNotMatch(release.cargo, /X86_64_APPLE_DARWIN_RUSTFLAGS/);
  assert.doesNotMatch(release.stderr, /RUSTFLAGS overrides/);
  assert.doesNotMatch(planShaders(t, { metal: true, env: quiet }).cargo, /force-unwind-tables|compact-unwind/);
  const kept = planShaders(t, { metal: true, env: { ...quiet, CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS: "-C target-cpu=apple-m1" } }, "--release");
  assert.ok(kept.cargo.includes(` CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS=-C\\ target-cpu=apple-m1\\ ${compact} `), kept.cargo);
  for (const name of ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"]) {
    const overridden = planShaders(t, { metal: true, env: { ...quiet, [name]: "-C debuginfo=0" } }, "--release");
    assert.match(overridden.stderr, new RegExp(`warning: ${name} overrides the release build's compact unwind flags`), name);
    assert.ok(!overridden.cargo.includes(` -u ${name} `), overridden.cargo);
  }
});

test("a release build drops an exported but empty RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS, which Cargo would otherwise take as an override of the compact unwind flags (#8235)", onMac, (t) => {
  const unset = { RUSTFLAGS: undefined, CARGO_ENCODED_RUSTFLAGS: undefined, CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS: undefined };
  const bothEmpty = planShaders(t, { metal: true, env: { ...unset, RUSTFLAGS: "", CARGO_ENCODED_RUSTFLAGS: "" } }, "--release");
  assert.ok(bothEmpty.cargo.includes(" env -u RUSTFLAGS -u CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR="), bothEmpty.cargo);
  assert.doesNotMatch(bothEmpty.stderr, /overrides the release build/);
  for (const name of ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"]) {
    const one = planShaders(t, { metal: true, env: { ...unset, [name]: "" } }, "--release");
    assert.ok(one.cargo.includes(` env -u ${name} CARGO_TARGET_DIR=`), one.cargo);
    assert.doesNotMatch(one.stderr, /overrides the release build/);
  }
  assert.doesNotMatch(planShaders(t, { metal: true, env: unset }, "--release").cargo, / -u /);
  assert.doesNotMatch(planShaders(t, { metal: true, env: { ...unset, RUSTFLAGS: "" } }).cargo, / -u /);
});

const devQuiet = { RUSTFLAGS: undefined, CARGO_ENCODED_RUSTFLAGS: undefined, CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS: undefined, CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS: undefined, ARDIA_ARCH: "" };
const devFlags = (cargo) => cargo.match(/ CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS=((?:\\.|[^\s\\])+) /)?.[1].replace(/\\(.)/g, "$1").split(" ") ?? [];
const definesDevFast = () => /^\[profile\.dev-fast\]$/m.test(readFileSync(join(root, "Cargo.toml"), "utf8"));

function refused(t, ...extra) {
  const work = mkdtempSync(join(tmpdir(), "gpui-bundle-refused-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  return spawnSync("bash", [bundler, "--dry-run", "--no-framework", "--out", join(work, "out"), ...extra], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, CARGO_TARGET_DIR: join(work, "target") },
  });
}

test("--profile dev-hot --hot-reload builds the dev-hot profile with GPUI hot reload and links for ardia-hotpatch", onMac, (t) => {
  const plan = planShaders(t, { metal: true, env: devQuiet }, "--arch", "arm64", "--profile", "dev-hot", "--hot-reload");
  assert.match(plan.cargo, / --profile dev-hot /);
  assert.match(plan.cargo, / --features (?:hot-reload|gpui\/hot-reload) /);
  assert.deepEqual(devFlags(plan.cargo), ["-C", "link-arg=-Wl,-export_dynamic", "-C", "link-arg=-Wl,-no_deduplicate", "-C", "symbol-mangling-version=v0", "-Z", "default-visibility=interposable", "-Z", "direct-access-external-data=no"]);
  assert.match(plan.cargo, / RUSTC_BOOTSTRAP=1 /);
  assert.match(plan.stdout, /\+ cp \S*\/dev-hot\/ardia \S*\/Contents\/MacOS\/ardia/);
});

test("--dev-fast links without ld-prime's dedup pass, and only dev builds get it", onMac, (t) => {
  const fast = planShaders(t, { metal: true, env: devQuiet }, "--arch", "arm64", "--dev-fast");
  assert.deepEqual(devFlags(fast.cargo), ["-C", "link-arg=-Wl,-no_deduplicate"]);
  assert.doesNotMatch(fast.cargo, /export_dynamic|symbol-mangling|default-visibility|RUSTC_BOOTSTRAP|--features \S*hot-reload/);
  if (definesDevFast()) {
    assert.match(fast.cargo, / --profile dev-fast /);
  } else {
    assert.doesNotMatch(fast.cargo, / --profile /);
    assert.match(fast.stdout, /\+ cp \S*\/debug\/ardia /);
  }
  const both = planShaders(t, { metal: true, env: devQuiet }, "--arch", "arm64", "--dev-fast", "--hot-reload");
  assert.equal(devFlags(both.cargo).filter((flag) => flag === "link-arg=-Wl,-no_deduplicate").length, 1, both.cargo);
  for (const extra of [[], ["--release"]]) {
    assert.doesNotMatch(planShaders(t, { metal: true, env: devQuiet }, ...extra).cargo, /no_deduplicate|export_dynamic|symbol-mangling/, extra.join(" ") || "dev");
  }
});

test("--hot-reload refuses RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS that would replace its patch flags, while --dev-fast only warns", onMac, (t) => {
  for (const name of ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"]) {
    const work = mkdtempSync(join(tmpdir(), "gpui-bundle-hot-flags-"));
    t.after(() => rmSync(work, { recursive: true, force: true }));
    const run = (...extra) => spawnSync("bash", [bundler, "--dry-run", "--no-framework", "--skip-build", "--arch", "arm64", "--out", join(work, "out"), ...extra], {
      cwd: root,
      encoding: "utf8",
      env: { ...process.env, RUSTFLAGS: undefined, CARGO_ENCODED_RUSTFLAGS: undefined, CARGO_TARGET_DIR: join(work, "target"), [name]: "-C debuginfo=1" },
    });
    const hot = run("--profile", "dev-hot", "--hot-reload");
    assert.notEqual(hot.status, 0, name);
    assert.match(hot.stderr, new RegExp(`${name} replaces the hot reload flags`), name);
    const fast = run("--dev-fast");
    assert.equal(fast.status, 0, fast.stderr);
    assert.match(fast.stderr, new RegExp(`warning: ${name} overrides the dev link flags`), name);
  }
});

test("--release, --brand release and Intel builds refuse the dev-only profiles and link flags", onMac, (t) => {
  for (const extra of [
    ["--release", "--hot-reload"],
    ["--release", "--dev-fast"],
    ["--release", "--profile", "dev-hot"],
    ["--brand", "release", "--profile", "dev-hot"],
  ]) {
    const result = refused(t, ...extra);
    assert.notEqual(result.status, 0, extra.join(" "));
    assert.match(result.stderr, /are dev builds; drop --release and --brand release/, extra.join(" "));
  }
  const intel = refused(t, "--arch", "x86_64", "--hot-reload");
  assert.notEqual(intel.status, 0);
  assert.match(intel.stderr, /--hot-reload patches arm64 code/);
  const unknown = refused(t, "--profile", "release");
  assert.notEqual(unknown.status, 0);
  assert.match(unknown.stderr, /--profile needs dev-hot or dev-fast/);
  if (!definesDevFast()) assert.match(refused(t, "--profile", "dev-fast").stderr, /Cargo\.toml has no \[profile\.dev-fast\]/);
});

const shippedFloor = () => readFileSync(join(root, "version.env"), "utf8").match(/^ARDIA_MIN_MACOS=(.+)$/m)?.[1].trim();

test("every Mac build compiles and links for the macOS floor releases ship, so the Swift runtime is the OS's /usr/lib/swift and not @rpath (#8687)", onMac, (t) => {
  const floor = shippedFloor();
  assert.ok(floor, "version.env names ARDIA_MIN_MACOS");
  for (const [cpu, host] of [["x86_64", "arm64"], ["arm64", "arm64"], ["arm64", "x86_64"]]) {
    const result = planBuild(t, { ARDIA_HOST_ARCH: host, MACOSX_DEPLOYMENT_TARGET: "" }, "--arch", cpu);
    assert.equal(result.status, 0, result.stderr);
    const cargo = result.stdout.split("\n").filter((line) => / cargo build /.test(line));
    assert.equal(cargo.length, 1, result.stdout);
    assert.ok(cargo[0].includes(` MACOSX_DEPLOYMENT_TARGET=${floor} cargo build `), `${cpu} on ${host}: ${cargo[0]}`);
  }
  const pinned = planBuild(t, { MACOSX_DEPLOYMENT_TARGET: "15.0" }, "--arch", "x86_64");
  assert.equal(pinned.status, 0, pinned.stderr);
  assert.match(pinned.stdout, / MACOSX_DEPLOYMENT_TARGET=15\.0 cargo build /);
});

test("the bundle declares the floor it is built for, and the Swift shim targets no newer a macOS", () => {
  const version = (text) => text.split(".").map(Number);
  const atLeast = (a, b) => {
    for (let i = 0; i < Math.max(a.length, b.length); i++) if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) > (b[i] ?? 0);
    return true;
  };
  const floor = shippedFloor();
  const plist = readFileSync(join(root, "crates/ardia-app/resources/Info.plist"), "utf8");
  assert.equal(plist.match(/<key>LSMinimumSystemVersion<\/key>\s*<string>([^<]+)<\/string>/)?.[1], floor);
  const shim = readFileSync(join(root, "crates/ardia-app/build.rs"), "utf8").match(/"\{arch\}-apple-macos([0-9.]+)"/)?.[1];
  assert.ok(shim, "build.rs passes swiftc -target {arch}-apple-macos<version>");
  assert.ok(atLeast(version(floor), version(shim)), `the shim targets ${shim}, newer than the ${floor} floor`);
  assert.ok(atLeast(version(floor), [10, 14, 4]), `${floor} is below 10.14.4, where the SDK starts naming the OS Swift runtime /usr/lib/swift`);
});

test("an Apple Silicon build is unchanged: no --target, no rustup, binaries from target/release", onMac, (t) => {
  for (const env of [{}, { ARDIA_ARCH: "arm64" }]) {
    const result = planBuild(t, { ARDIA_HOST_ARCH: "arm64", ...env });
    assert.equal(result.status, 0, result.stderr);
    assert.doesNotMatch(result.stdout, /--target|rustup/);
    assert.match(result.stdout, /\+ cp \S*\/target\/release\/ardia \S*\/Contents\/MacOS\/ardia/);
  }
});

test("an unknown architecture is refused before anything runs", onMac, (t) => {
  const result = planBuild(t, {}, "--arch", "ppc");
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /--arch \(or ARDIA_ARCH\) is arm64 or x86_64, got 'ppc'/);
  assert.equal(result.stdout, "");
});

test("the Intel build picks the mac-x64 engine table and archive", () => {
  const names = spawnSync("bash", ["-c", `. scripts/lib/releases.sh; mac_engine_table x86_64; mac_engine_table arm64; mac_engine_asset 0123456789abcdef x86_64; mac_engine_asset 0123456789abcdef arm64; mac_engine_asset 0123456789abcdef x86_64 -source`], { cwd: root, encoding: "utf8" });
  assert.deepEqual(names.stdout.trim().split("\n"), [
    "prebuilt-engines-mac-x64.tsv",
    "prebuilt-engines.tsv",
    "ArdiaCore-0123456789ab-mac-x64.tar.xz",
    "ArdiaCore-0123456789ab.tar.xz",
    "ArdiaCore-0123456789ab-mac-x64-source.tar.xz",
  ]);
});

function compileFor(arch, dir, name) {
  const source = join(dir, `${name}.c`);
  writeFileSync(source, "int main(void) { return 0; }\n");
  const built = spawnSync("cc", ["-arch", arch, "-o", join(dir, name), source], { encoding: "utf8" });
  rmSync(source, { force: true });
  return built.status === 0;
}

test("real Intel packaging bundles x86_64 binaries and refuses arm64 ones", onMac, (t) => {
  const work = mkdtempSync(join(tmpdir(), "gpui-real-intel-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const binDir = join(work, "bin");
  mkdirSync(binDir, { recursive: true });
  makeFakeTools(binDir);
  const pack = (arch) => {
    const target = join(work, `target-${arch}`);
    const built = join(target, "x86_64-apple-darwin/debug");
    mkdirSync(built, { recursive: true });
    if (!compileFor(arch, built, "ardia")) return null;
    return spawnSync("bash", [bundler, "--no-framework", "--skip-build", "--arch", "x86_64", "--out", swapOut(t, join(work, `out-${arch}`))], {
      cwd: root,
      encoding: "utf8",
      env: { ...process.env, CARGO_TARGET_DIR: target, PATH: `${binDir}:${process.env.PATH}` },
    });
  };
  const intel = pack("x86_64");
  if (!intel) return t.skip("this Mac's compiler can't build x86_64");
  assert.equal(intel.status, 0, intel.stderr);
  const app = join(work, "out-x86_64/Ardia.app/Contents");
  assert.equal(spawnSync("lipo", ["-archs", join(app, "MacOS/ardia")], { encoding: "utf8" }).stdout.trim(), "x86_64");
  const wrong = pack("arm64");
  assert.notEqual(wrong.status, 0);
  assert.match(wrong.stderr, /ardia has no x86_64 slice \(arm64\)/);
});

test("a binary that loads a library from the bundle before main() is refused before it is bundled", onMac, (t) => {
  const work = mkdtempSync(join(tmpdir(), "gpui-premain-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const binDir = join(work, "bin");
  const debugDir = join(work, "target", "debug");
  mkdirSync(binDir, { recursive: true });
  mkdirSync(debugDir, { recursive: true });
  writeFileSync(join(debugDir, "ardia"), "stub-ardia");
  chmodSync(join(debugDir, "ardia"), 0o755);
  makeFakeTools(binDir);
  const otool = (loads) =>
    writeFileSync(join(binDir, "otool"), `#!/usr/bin/env bash\ncat <<'EOF'\n${loads}          cmd LC_RPATH\n         path @executable_path/../Frameworks (offset 12)\nEOF\n`);
  const pack = () =>
    spawnSync("bash", [bundler, "--no-framework", "--skip-build", "--out", swapOut(t, join(work, "out"))], {
      cwd: root,
      encoding: "utf8",
      env: { ...process.env, CARGO_TARGET_DIR: join(work, "target"), PATH: `${binDir}:${process.env.PATH}` },
    });
  otool("          cmd LC_LOAD_DYLIB\n         name /usr/lib/libSystem.B.dylib (offset 24)\n          cmd LC_LOAD_WEAK_DYLIB\n         name @executable_path/../Frameworks/Big.framework/Versions/A/Big (offset 24)\n");
  const refused = pack();
  assert.notEqual(refused.status, 0);
  assert.match(refused.stderr, /LC_LOAD_WEAK_DYLIB @executable_path\/\.\.\/Frameworks\/Big\.framework/);
  assert.match(refused.stderr, /loads a library from outside the OS before main\(\)/);
  assert.equal(existsSync(join(work, "out", "Ardia.app")), false);
  otool("          cmd LC_LOAD_DYLIB\n         name /usr/lib/libSystem.B.dylib (offset 24)\n");
  const clean = pack();
  assert.equal(clean.status, 0, clean.stderr);
});

test("an Apple Silicon build on an Intel Mac targets aarch64-apple-darwin, and a build without --arch stays the host's", onMac, (t) => {
  const arm = planBuild(t, { ARDIA_HOST_ARCH: "x86_64" }, "--arch", "arm64");
  assert.equal(arm.status, 0, arm.stderr);
  for (const line of arm.stdout.split("\n").filter((line) => / cargo build /.test(line))) assert.match(line, /--target aarch64-apple-darwin/);
  assert.match(arm.stdout, /\+ cp \S*\/target\/aarch64-apple-darwin\/release\/ardia \S*\/Contents\/MacOS\/ardia/);
  const host = planBuild(t, { ARDIA_HOST_ARCH: "x86_64" });
  assert.equal(host.status, 0, host.stderr);
  assert.doesNotMatch(host.stdout, /--target/);
  const names = spawnSync("bash", ["-c", ". scripts/lib/releases.sh; ARDIA_HOST_ARCH=arm64 mac_rust_target arm64; echo -; ARDIA_HOST_ARCH=x86_64 mac_rust_target arm64; ARDIA_HOST_ARCH=arm64 mac_rust_target x86_64"], { cwd: root, encoding: "utf8" });
  assert.deepEqual(names.stdout.trim().split("\n"), ["-", "aarch64-apple-darwin", "x86_64-apple-darwin"]);
});

test("ARDIACORE_ENGINE_TABLE names the table the Intel engine's row is read from first", onMac, (t) => {
  const work = mkdtempSync(join(tmpdir(), "gpui-engine-table-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const key = spawnSync(join(root, "engine/engine-key.sh"), ["--platform", "macos"], { cwd: root, encoding: "utf8" }).stdout.trim();
  assert.match(key, /^[0-9a-f]{40}$/);
  const table = join(work, "prebuilt-engines-mac-x64.tsv");
  writeFileSync(table, `${key}\tengine-from-release-checkout\t${"0".repeat(64)}\n`);
  const result = spawnSync("bash", [bundler, "--dry-run", "--arch", "x86_64", "--print-framework"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, ARDIA_ARCH: "", ARDIACORE_ENGINE_TABLE: table, ARDIA_ENGINE_CACHE: join(work, "cache") },
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, new RegExp(`\\+ download engine ${key.slice(0, 12)} \\(engine-from-release-checkout, ArdiaCore-${key.slice(0, 12)}-mac-x64\\.tar\\.xz\\)`));
  assert.equal(result.stdout.trim(), join(work, "cache", `${key.slice(0, 12)}-mac-x64`, "Chromium Framework.framework"));
});

test("ARDIACORE_ENGINE_TABLE serves --engine-commit's key, as the Release workflow fetches a pinned port's Intel engine", onMac, (t) => {
  const work = mkdtempSync(join(tmpdir(), "gpui-engine-commit-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const commit = spawnSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" }).stdout.trim();
  assert.match(commit, /^[0-9a-f]{40}$/);
  const key = spawnSync(join(root, "engine/engine-key.sh"), ["--platform", "macos", commit], { cwd: root, encoding: "utf8" }).stdout.trim();
  assert.match(key, /^[0-9a-f]{40}$/);
  const table = join(work, "prebuilt-engines-mac-x64.tsv");
  writeFileSync(table, `${key}\tengine-pinned-port\t${"0".repeat(64)}\n`);
  const result = spawnSync("bash", [bundler, "--dry-run", "--arch", "x86_64", "--engine-commit", commit, "--print-framework"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, ARDIA_ARCH: "", ARDIACORE_ENGINE_TABLE: table, ARDIA_ENGINE_CACHE: join(work, "cache") },
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, new RegExp(`download engine ${key.slice(0, 12)} \\(engine-pinned-port, ArdiaCore-${key.slice(0, 12)}-mac-x64\\.tar\\.xz\\)`));
});

test("compile_styled_icon caches compiled Assets.car and icns under CARGO_TARGET_DIR and invalidates on stamp mismatch", onMac, (t) => {
  const work = mkdtempSync(join(tmpdir(), "gpui-styled-icon-cache-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const targetDir = join(work, "target");
  const binDir = join(work, "bin");
  const actoolLog = join(work, "actool.log");
  mkdirSync(join(targetDir, "debug"), { recursive: true });
  mkdirSync(binDir, { recursive: true });
  writeFileSync(join(targetDir, "debug", "ardia"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  makeFakeTools(binDir);
  writeFileSync(
    join(binDir, "xcrun"),
    `#!/usr/bin/env bash
if [ "$1" = "actool" ]; then
  out=""
  name=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --compile) out="$2"; shift 2 ;;
      --app-icon) name="$2"; shift 2 ;;
      --version) echo "actool-fake-1"; exit 0 ;;
      *) shift ;;
    esac
  done
  echo "compile:$name" >> "${actoolLog}"
  printf 'car-bytes' > "$out/Assets.car"
  printf 'icns-bytes' > "$out/$name.icns"
  exit 0
fi
exec /usr/bin/xcrun "$@"
`,
    { mode: 0o755 },
  );
  const pack = (outName) =>
    spawnSync("bash", [bundler, "--no-framework", "--skip-build", "--out", swapOut(t, join(work, outName))], {
      cwd: root,
      encoding: "utf8",
      env: { ...process.env, CARGO_TARGET_DIR: targetDir, PATH: `${binDir}:${process.env.PATH}` },
    });
  const first = pack("out-1");
  assert.equal(first.status, 0, first.stderr);
  assert.equal(readFileSync(actoolLog, "utf8").trim().split("\n").length, 1);
  const iconRoot = join(targetDir, "gpui-app-icon", "styled", "AppIcon-Dev");
  const generations = () => readdirSync(iconRoot).filter((entry) => !entry.startsWith("."));
  assert.equal(generations().length, 1);
  const cacheDir = join(iconRoot, generations()[0]);
  assert.equal(readFileSync(join(cacheDir, "Assets.car"), "utf8"), "car-bytes");
  assert.equal(readFileSync(join(cacheDir, "AppIcon-Dev.icns"), "utf8"), "icns-bytes");
  const second = pack("out-2");
  assert.equal(second.status, 0, second.stderr);
  assert.equal(readFileSync(actoolLog, "utf8").trim().split("\n").length, 1);
  assert.equal(readFileSync(join(work, "out-2", "Ardia.app", "Contents", "Resources", "Assets.car"), "utf8"), "car-bytes");
  rmSync(cacheDir, { recursive: true, force: true });
  mkdirSync(join(iconRoot, "stale"), { recursive: true });
  const siblingRelease = join(targetDir, "gpui-app-icon", "styled", "AppIcon", "keep");
  mkdirSync(siblingRelease, { recursive: true });
  const third = pack("out-3");
  assert.equal(third.status, 0, third.stderr);
  assert.equal(readFileSync(actoolLog, "utf8").trim().split("\n").length, 2);
  assert.equal(existsSync(join(iconRoot, "stale")), false);
  assert.equal(existsSync(siblingRelease), true);
  assert.equal(generations().length, 1);
});
