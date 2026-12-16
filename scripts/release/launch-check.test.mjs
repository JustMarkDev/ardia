import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

function walk(dir) {
  if (!existsSync(dir)) return [];
  const files = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    const stat = statSync(full);
    if (stat.isDirectory()) files.push(...walk(full));
    else if (!entry.endsWith(".test.mjs")) files.push(full);
  }
  return files;
}

test("release scripts and workflows only invoke local scripts that exist", () => {
  const rootRefPattern = /(?:\$root|\$harness_root|\$REPO)\/((?:scripts|\.github|\.claude|packages|apps|crates|engine|infra)\/[\w./-]+)/g;
  const relRefPattern = /(\$(?:here|stages))\/([\w./-]+)/g;
  const optional = new Set(["scripts/.notary.env"]);
  const missing = [];
  for (const folder of ["scripts/release", ".github/release", ".github/workflows", ".claude/skills/release/scripts"]) {
    for (const file of walk(join(root, folder))) {
      const lines = readFileSync(file, "utf8").split("\n");
      lines.forEach((line, index) => {
        for (const match of line.matchAll(rootRefPattern)) {
          const rel = match[1];
          if (optional.has(rel)) continue;
          if (!existsSync(join(root, rel))) missing.push(`${file.slice(root.length + 1)}:${index + 1} -> ${rel}`);
        }
        for (const match of line.matchAll(relRefPattern)) {
          const [, baseVar, rel] = match;
          const baseDir = baseVar === "$stages" ? join(root, "scripts/release") : dirname(file);
          const resolved = join(baseDir, rel);
          if (!existsSync(resolved)) missing.push(`${file.slice(root.length + 1)}:${index + 1} -> ${baseVar}/${rel}`);
        }
      });
    }
  }
  assert.deepEqual(missing, []);
});

test("launch-check.sh launches, runs the packaged feature checks, quits cleanly, and verifies codesign", () => {
  const fixture = mkdtempSync(join(tmpdir(), "ac-launch-check-"));
  mkdirSync(join(fixture, "scripts/release"), { recursive: true });
  mkdirSync(join(fixture, "scripts/lib"), { recursive: true });
  mkdirSync(join(fixture, "bin"), { recursive: true });
  mkdirSync(join(fixture, "Ardia.app"), { recursive: true });
  copyFileSync(join(root, "scripts/release/launch-check.sh"), join(fixture, "scripts/release/launch-check.sh"));
  copyFileSync(join(root, "scripts/release/lib.sh"), join(fixture, "scripts/release/lib.sh"));
  copyFileSync(join(root, "scripts/lib/releases.sh"), join(fixture, "scripts/lib/releases.sh"));
  copyFileSync(join(root, "scripts/lib/launchservices.sh"), join(fixture, "scripts/lib/launchservices.sh"));

  const events = join(fixture, "events.log");
  writeFileSync(join(fixture, "scripts/lib/instance.mjs"), `
import { appendFileSync, existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const events = ${JSON.stringify(events)};
export async function launch(app, opts) {
  appendFileSync(events, \`launch:\${app}:\${opts.js}:\${opts.ready}\\n\`);
  writeFileSync(join(opts.data, "instance.json"), JSON.stringify({ pid: 4242, port: 49152 }));
  return { pid: 4242, port: 49152, data: opts.data, log: join(opts.data, "app.out.log") };
}
export function attach(dir) {
  if (process.env.FAKE_APP_GONE === "1" || !existsSync(join(dir, "instance.json"))) {
    throw new Error("gone");
  }
  return {
    async quit({ graceful }) {
      appendFileSync(events, \`quit:\${graceful}\\n\`);
      return { how: graceful ? "quit" : "SIGKILL" };
    },
  };
}
`);
  writeFileSync(join(fixture, "scripts/verify-packaged-features.mjs"), `
import { appendFileSync, existsSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";
const events = ${JSON.stringify(events)};
export function seedSession(dir) {
  appendFileSync(events, "seed\\n");
}
if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  const args = process.argv.slice(2);
  const flag = (name) => args[args.indexOf(name) + 1];
  appendFileSync(events, \`features:\${flag("--cdp-port")}:\${flag("--platform")}:\${flag("--timeout-seconds")}:\${flag("--attach-socket").endsWith("ArdiaControl.sock")}\\n\`);
  process.exit(process.env.FAKE_FEATURES_FAIL === "1" ? 1 : 0);
}
`);
  writeFileSync(join(fixture, "scripts/release/gpui-premain-dylibs.mjs"), `
import { appendFileSync } from "node:fs";
appendFileSync(${JSON.stringify(events)}, \`premain:\${process.argv[2]}\\n\`);
process.exit(process.env.FAKE_PREMAIN_FAIL === "1" ? 1 : 0);
`);
  const stub = (name, body) => {
    const file = join(fixture, "bin", name);
    writeFileSync(file, `#!/usr/bin/env bash\n${body}\n`);
    chmodSync(file, 0o755);
  };
  stub("codesign", `printf "codesign:%s\\n" "$*" >> ${JSON.stringify(events)}`);
  stub("sleep", `printf "sleep:%s\\n" "$*" >> ${JSON.stringify(events)}`);
  stub("lsregister", `printf "lsregister:%s\\n" "$*" >> ${JSON.stringify(events)}`);
  const installed = join(fixture, "Installed/Ardia.app");
  mkdirSync(installed, { recursive: true });

  const runCheck = (extraEnv = {}) => spawnSync("bash", [join(fixture, "scripts/release/launch-check.sh"), join(fixture, "Ardia.app")], {
    encoding: "utf8",
    env: { ...process.env, PATH: `${join(fixture, "bin")}:${process.env.PATH}`, ARDIA_LSREGISTER: join(fixture, "bin/lsregister"), ARDIA_INSTALLED_APP: installed, ...extraEnv },
  });

  const ok = runCheck();
  assert.equal(ok.status, 0, ok.stdout + ok.stderr);
  const log = readFileSync(events, "utf8").trim().split("\n");
  assert.deepEqual(log.slice(0, 6), [
    `premain:${join(fixture, "Ardia.app")}`,
    "seed",
    `launch:${join(fixture, "Ardia.app")}:none:false`,
    "features:49152:macos:90:true",
    "quit:true",
    `codesign:--verify --deep --strict ${join(fixture, "Ardia.app")}`,
  ]);
  assert.ok(!log.some((entry) => entry.startsWith("sleep:")));
  assert.deepEqual(log.slice(-2), [`lsregister:-u ${join(fixture, "Ardia.app")}`, `lsregister:-f ${installed}`]);

  writeFileSync(events, "");
  const gone = runCheck({ FAKE_APP_GONE: "1" });
  assert.notEqual(gone.status, 0);
  assert.match(gone.stderr, /the app quit before the check ended/);
  assert.deepEqual(readFileSync(events, "utf8").trim().split("\n").slice(-2), [`lsregister:-u ${join(fixture, "Ardia.app")}`, `lsregister:-f ${installed}`]);

  writeFileSync(events, "");
  const premainFail = runCheck({ FAKE_PREMAIN_FAIL: "1" });
  assert.notEqual(premainFail.status, 0);
  assert.match(premainFail.stderr, /loads a library from outside the OS before main\(\)/);
  assert.deepEqual(readFileSync(events, "utf8").trim().split("\n"), [`premain:${join(fixture, "Ardia.app")}`]);

  const featuresFail = runCheck({ FAKE_FEATURES_FAIL: "1" });
  assert.notEqual(featuresFail.status, 0);
  assert.match(featuresFail.stderr, /failed its packaged feature checks, uBlock Origin blocking among them/);
});

test("launch-check.sh runs an Intel app under Rosetta, and without Rosetta checks its x86_64 slice instead of launching", () => {
  const fixture = mkdtempSync(join(tmpdir(), "ac-launch-intel-"));
  for (const dir of ["scripts/release", "scripts/lib", "bin", "Ardia.app/Contents/MacOS"]) mkdirSync(join(fixture, dir), { recursive: true });
  copyFileSync(join(root, "scripts/release/launch-check.sh"), join(fixture, "scripts/release/launch-check.sh"));
  copyFileSync(join(root, "scripts/release/lib.sh"), join(fixture, "scripts/release/lib.sh"));
  copyFileSync(join(root, "scripts/lib/releases.sh"), join(fixture, "scripts/lib/releases.sh"));
  copyFileSync(join(root, "scripts/lib/launchservices.sh"), join(fixture, "scripts/lib/launchservices.sh"));
  const events = join(fixture, "events.log");
  writeFileSync(events, "");
  writeFileSync(join(fixture, "scripts/lib/instance.mjs"), `
import { appendFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
export async function launch(app, opts) {
  appendFileSync(${JSON.stringify(events)}, "launch:" + opts.startTimeout + "\\n");
  if (process.env.FAKE_LAUNCH_FAIL === "1") {
    writeFileSync(join(opts.data, "app.out.log"), "intel startup line one\\nintel startup fatal: dyld missing symbol\\n");
    throw new Error("the app didn't listen on DevTools port 2 within " + opts.startTimeout / 1000 + " s");
  }
  return { pid: 1, port: 2, data: opts.data, log: "" };
}
export function attach() { return { async quit() { appendFileSync(${JSON.stringify(events)}, "quit\\n"); } }; }
`);
  writeFileSync(join(fixture, "scripts/verify-packaged-features.mjs"), `
import { appendFileSync } from "node:fs";
export function seedSession() {}
if (process.argv.includes("--timeout-seconds")) {
  appendFileSync(${JSON.stringify(events)}, "timeout:" + process.argv[process.argv.indexOf("--timeout-seconds") + 1] + "\\n");
}
`);
  writeFileSync(join(fixture, "scripts/release/gpui-premain-dylibs.mjs"), "");
  const stub = (name, body) => {
    writeFileSync(join(fixture, "bin", name), `#!/usr/bin/env bash\n${body}\n`);
    chmodSync(join(fixture, "bin", name), 0o755);
  };
  stub("codesign", `printf "codesign:%s\\n" "$*" >> ${JSON.stringify(events)}`);
  stub("sleep", "exit 0");
  stub("plutil", "exit 1");
  stub("lipo", `echo "$FAKE_SLICES"`);
  stub("arch", `[ "$FAKE_ROSETTA" = 1 ]`);
  stub("lsregister", `printf "lsregister:%s\\n" "$*" >> ${JSON.stringify(events)}`);
  const app = join(fixture, "Ardia.app");
  const scratch = join(fixture, "tmp");
  mkdirSync(scratch, { recursive: true });
  const runCheck = (env) => {
    writeFileSync(events, "");
    const result = spawnSync("bash", [join(fixture, "scripts/release/launch-check.sh"), app], {
      encoding: "utf8",
      env: { ...process.env, PATH: `${join(fixture, "bin")}:${process.env.PATH}`, ARDIA_LSREGISTER: join(fixture, "bin/lsregister"), ARDIA_INSTALLED_APP: join(fixture, "Installed/Ardia.app"), ARDIA_ARCH: "x86_64", LAUNCH_CHECK_HOST_ARCH: "arm64", TMPDIR: scratch, ...env },
    });
    return { ...result, events: readFileSync(events, "utf8").trim().split("\n").filter(Boolean) };
  };

  const native = runCheck({ LAUNCH_CHECK_HOST_ARCH: "x86_64" });
  assert.equal(native.status, 0, native.stderr);
  assert.deepEqual(native.events.slice(0, 3), ["launch:60000", "timeout:90", "quit"]);

  const rosetta = runCheck({ FAKE_SLICES: "x86_64", FAKE_ROSETTA: "1" });
  assert.equal(rosetta.status, 0, rosetta.stderr);
  assert.match(rosetta.stdout, /the x86_64 app runs under Rosetta 2 on this arm64 Mac/);
  assert.deepEqual(rosetta.events.slice(0, 3), ["launch:180000", "timeout:180", "quit"]);

  const rosettaFail = runCheck({ FAKE_SLICES: "x86_64", FAKE_ROSETTA: "1", FAKE_LAUNCH_FAIL: "1" });
  assert.notEqual(rosettaFail.status, 0);
  assert.deepEqual(rosettaFail.events.slice(0, 1), ["launch:180000"]);
  assert.match(rosettaFail.stderr, /intel startup line one\nintel startup fatal: dyld missing symbol\n[\s\S]*the app didn't start within 180 s/);
  assert.deepEqual(readdirSync(scratch), []);

  const nativeFail = runCheck({ LAUNCH_CHECK_HOST_ARCH: "x86_64", FAKE_LAUNCH_FAIL: "1" });
  assert.notEqual(nativeFail.status, 0);
  assert.deepEqual(nativeFail.events.slice(0, 1), ["launch:60000"]);
  assert.match(nativeFail.stderr, /intel startup fatal: dyld missing symbol[\s\S]*the app didn't start within 60 s/);
  assert.deepEqual(readdirSync(scratch), []);

  const none = runCheck({ FAKE_SLICES: "x86_64", FAKE_ROSETTA: "0" });
  assert.equal(none.status, 0, none.stderr);
  assert.match(none.stdout, /^SKIP {2}launch: this arm64 Mac has no Rosetta 2 to run the x86_64 app/m);
  assert.deepEqual(none.events, [`codesign:--verify --deep --strict ${app}`]);

  const wrong = runCheck({ FAKE_SLICES: "arm64", FAKE_ROSETTA: "1" });
  assert.notEqual(wrong.status, 0);
  assert.match(wrong.stderr, /Ardia is arm64, with no x86_64 slice for the x86_64 app/);
  assert.deepEqual(wrong.events, []);
});
