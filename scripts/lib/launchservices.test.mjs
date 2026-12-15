import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { forgetApps, forgetAppsChecked, installedCopy } from "./launchservices.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const helper = join(here, "launchservices.sh");

function fixture() {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "ac-launchservices-")));
  const log = join(dir, "lsregister.log");
  const dump = join(dir, "dump.txt");
  const tool = join(dir, "lsregister");
  writeFileSync(log, "");
  writeFileSync(dump, "");
  writeFileSync(tool, `#!/usr/bin/env bash\n[ "$1" = -dump ] && { cat ${JSON.stringify(dump)}; exit 0; }\nprintf '%s\\0' "$*" >> ${JSON.stringify(log)}\n[ "$1" = -f ] && [ -n "\${ARDIA_TEST_FAIL_REGISTER:-}" ] && exit 1\n[ "$1" = -u ] && [ -n "\${ARDIA_TEST_FAIL_UNREGISTER:-}" ] && exit 1\nexit 0\n`);
  chmodSync(tool, 0o755);
  const installed = join(dir, "Installed/Ardia.app");
  mkdirSync(join(installed, "Contents"), { recursive: true });
  const env = { ...process.env, ARDIA_LSREGISTER: tool, ARDIA_INSTALLED_APP: installed, ARDIA_LS_HOME: join(dir, "home") };
  const calls = () => readFileSync(log, "utf8").split("\0").filter(Boolean);
  const run = (args, extraEnv = {}) => spawnSync("bash", [helper, ...args], { encoding: "utf8", env: { ...env, ...extraEnv } });
  const app = (path) => {
    mkdirSync(join(path, "Contents/Frameworks/Helper.app/Contents"), { recursive: true });
    return path;
  };
  const record = (path, id) => `--------------------------------------------------------------------------------\nbundle id:                  Ardia (0x1)\npath:                       ${path} (0xe56c)\nname:                       Ardia\nidentifier:                 ${id}\n`;
  return { dir, dump, tool, installed, env, calls, run, app, record };
}

test("forget unregisters each scratch app bundle, never a nested helper or the installed app, then re-registers the installed app", () => {
  const f = fixture();
  const work = join(f.dir, "work");
  const fresh = f.app(join(work, "new/Ardia.app"));
  const old = f.app(join(work, "old/Ardia Old.app"));
  const owned = f.app(join(f.dir, "home/Applications/Ardia Main.app"));
  const res = f.run(["forget", work, f.installed, owned]);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls().sort(), [`-f ${f.installed}`, `-u ${fresh}`, `-u ${old}`].sort());
  assert.equal(f.calls().at(-1), `-f ${f.installed}`);
});

test("forget takes an app path directly, skips missing paths and does nothing without lsregister", () => {
  const f = fixture();
  const one = f.app(join(f.dir, "one/Ardia.app"));
  assert.equal(f.run(["forget", one, join(f.dir, "missing")]).status, 0);
  assert.deepEqual(f.calls(), [`-u ${one}`, `-f ${f.installed}`]);
  const none = fixture();
  const res = none.run(["forget", one], { ARDIA_LSREGISTER: join(none.dir, "no-lsregister") });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(none.calls(), []);
});

test("forget skips re-registering when no app is installed", () => {
  const f = fixture();
  const one = f.app(join(f.dir, "one/Ardia.app"));
  assert.equal(f.run(["forget", one], { ARDIA_INSTALLED_APP: join(f.dir, "nowhere/Ardia.app") }).status, 0);
  assert.deepEqual(f.calls(), [`-u ${one}`]);
});

test("a sourcing script's EXIT trap forgets its scratch copies before deleting them", () => {
  const f = fixture();
  const work = join(f.dir, "trap-work");
  const copy = f.app(join(work, "installed/Ardia.app"));
  const script = `. ${JSON.stringify(helper)}\nset -euo pipefail\nwork=${JSON.stringify(work)}\ntrap 'ardia_ls_forget "$work"; rm -rf "$work"' EXIT\nfalse\n`;
  const res = spawnSync("bash", ["-c", script], { encoding: "utf8", env: f.env });
  assert.equal(res.status, 1);
  assert.deepEqual(f.calls(), [`-u ${copy}`, `-f ${f.installed}`]);
  assert.equal(existsSync(work), false);
});

function sweepFixture() {
  const f = fixture();
  const scratch = f.app(join(f.dir, "home/ardia-scratch/n5-lc/Ardia.app"));
  const stale = "/tmp/ac-gone-8263/Ardia.app";
  writeFileSync(
    f.dump,
    [
      f.record("/Applications/Ardia.app", "com.ardia.browser"),
      f.record(f.installed, "com.ardia.browser"),
      f.record("/Users/owner/Applications/Ardia Main.app", "com.ardia.browser"),
      f.record(scratch, "com.ardia.browser"),
      f.record(`${scratch}/Contents/Frameworks/Helper.app`, "com.ardia.browser"),
      f.record(join(f.dir, "home/ardia-scratch/other/Other.app"), "com.example.other"),
      f.record(stale, "com.ardia.browser"),
    ].join("\n"),
  );
  return { ...f, scratch, stale };
}

test("sweep --dry-run lists scratch com.ardia.browser bundles and changes nothing", () => {
  const f = sweepFixture();
  const res = f.run(["sweep", "--dry-run"]);
  assert.equal(res.status, 0, res.stderr);
  const lines = res.stdout.trim().split("\n").map((line) => line.replace(/\s+/, " "));
  assert.deepEqual(lines.sort(), [`would-register ${f.installed}`, `would-unregister ${f.scratch}`, `stale ${f.stale}`].sort());
  assert.deepEqual(f.calls(), []);
});

test("sweep unregisters the scratch bundles and re-registers the installed app", () => {
  const f = sweepFixture();
  const res = f.run(["sweep"]);
  assert.equal(res.status, 0, res.stderr);
  assert.match(res.stdout, new RegExp(`^unregistered +${f.scratch}$`, "m"));
  assert.match(res.stdout, new RegExp(`^registered +${f.installed}$`, "m"));
  assert.deepEqual(f.calls(), [`-u ${f.scratch}`, `-f ${f.installed}`]);
});

test("sweep exits non-zero when a scratch bundle fails to unregister", () => {
  const f = sweepFixture();
  const res = f.run(["sweep"], { ARDIA_TEST_FAIL_UNREGISTER: "1" });
  assert.equal(res.status, 1, res.stderr);
  assert.match(res.stdout, new RegExp(`^failed +${f.scratch}$`, "m"));
  assert.match(res.stdout, new RegExp(`^registered +${f.installed}$`, "m"));
  assert.deepEqual(f.calls(), [`-u ${f.scratch}`, `-f ${f.installed}`]);
});

test("sweep reports an empty index and refuses unknown flags", () => {
  const f = fixture();
  const res = f.run(["sweep", "--dry-run"]);
  assert.equal(res.status, 0, res.stderr);
  assert.match(res.stdout, /no scratch com\.ardia\.browser bundles registered/);
  assert.equal(f.run(["sweep", "--apply"]).status, 2);
  assert.equal(f.run(["bogus"]).status, 2);
  assert.match(f.run(["--help"]).stdout, /^usage: scripts\/lib\/launchservices\.sh/);
});

test("unregister-builds re-registers the installed app after unregistering agent builds", () => {
  const f = fixture();
  const build = f.app(join(f.dir, "target/gpui-app/Ardia.app"));
  writeFileSync(f.dump, f.record(build, "com.ardia.browser"));
  const res = spawnSync(join(root, "scripts/agent/unregister-builds"), [], { encoding: "utf8", env: f.env });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${build}`, `-f ${f.installed}`]);
});

test("forget unregisters an app whose path holds a newline as one bundle", () => {
  const f = fixture();
  const work = join(f.dir, "nl-work");
  const odd = f.app(join(work, "line one\nline two/Ardia.app"));
  const direct = f.app(join(f.dir, "nl-direct\n/Ardia.app"));
  const res = f.run(["forget", work, direct]);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${odd}`, `-u ${direct}`, `-f ${f.installed}`]);
});

test("reclaim and sweep report a failed re-registration while forget stays best-effort", () => {
  const f = sweepFixture();
  const fail = { ARDIA_TEST_FAIL_REGISTER: "1" };
  assert.notEqual(f.run(["reclaim"], fail).status, 0);
  const sweep = f.run(["sweep"], fail);
  assert.equal(sweep.status, 1, sweep.stderr);
  assert.match(sweep.stdout, new RegExp(`^register-failed +${f.installed}$`, "m"));
  assert.doesNotMatch(sweep.stdout, /^registered /m);
  const copy = f.app(join(f.dir, "fail-work/Ardia.app"));
  const forget = f.run(["forget", join(f.dir, "fail-work")], fail);
  assert.equal(forget.status, 0, forget.stderr);
  assert.ok(f.calls().includes(`-u ${copy}`));
  assert.equal(f.run(["reclaim"]).status, 0);
});

test("unregister-builds never unregisters the installed app or an app the owner keeps in ~/Applications", () => {
  const f = fixture();
  const build = f.app(join(f.dir, "target/gpui-app/Ardia.app"));
  const owned = f.app(join(f.dir, "home/Applications/Ardia Main.app"));
  const candidate = f.app(join(f.dir, "dist/v1-rc/export/Ardia.app"));
  writeFileSync(f.dump, [build, owned, f.installed, candidate].map((path) => f.record(path, "com.ardia.browser")).join("\n"));
  const res = spawnSync(join(root, "scripts/agent/unregister-builds"), [], { encoding: "utf8", env: f.env });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${build}`, `-f ${f.installed}`]);
});

test("forgetApps unregisters copies, protects installed apps and re-registers the installed app", () => {
  const f = fixture();
  const calls = [];
  const copy = f.app(join(f.dir, "copy/Ardia.app"));
  const owned = f.app(join(f.dir, "home/Applications/Ardia Main.app"));
  const forgotten = forgetApps([copy, f.installed, owned, "/Applications/Other.app", ""], { tool: f.tool, installed: f.installed, home: join(f.dir, "home"), run: (tool, args) => calls.push(args.join(" ")) });
  assert.deepEqual(forgotten, [copy]);
  assert.deepEqual(calls, [`-u ${copy}`, `-f ${f.installed}`]);
  assert.deepEqual(forgetApps([copy], { tool: join(f.dir, "missing"), installed: f.installed, run: () => assert.fail("ran") }), []);
  assert.equal(installedCopy("/applications/Ardia.app", f.installed), true);
  assert.equal(installedCopy(copy, f.installed, join(f.dir, "home")), false);
});

test("forget never unregisters an app in an Applications folder reached through a symlink", () => {
  const f = fixture();
  const volume = join(f.dir, "Volumes/Apps");
  const owned = f.app(join(volume, "Ardia Main.app"));
  mkdirSync(join(f.dir, "home"), { recursive: true });
  symlinkSync(volume, join(f.dir, "home/Applications"));
  const res = f.run(["forget", join(f.dir, "home/Applications/Ardia Main.app"), join(f.dir, "home/Applications/")]);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-f ${f.installed}`]);
  const home = join(f.dir, "home");
  assert.equal(installedCopy(join(home, "Applications/Ardia Main.app"), f.installed, home), true);
  assert.equal(installedCopy(owned, f.installed, home), true);
  const calls = [];
  assert.deepEqual(forgetApps([owned], { tool: f.tool, installed: f.installed, home, run: (tool, args) => calls.push(args.join(" ")) }), []);
  assert.deepEqual(calls, [`-f ${f.installed}`]);
});

test("forgetApps reads ARDIA_LSREGISTER and ARDIA_INSTALLED_APP when it runs, not when it is imported", () => {
  const f = fixture();
  const copy = f.app(join(f.dir, "late/Ardia.app"));
  const script = [
    `import { forgetApps } from ${JSON.stringify(join(here, "launchservices.mjs"))};`,
    `process.env.ARDIA_LSREGISTER = ${JSON.stringify(f.tool)};`,
    `process.env.ARDIA_INSTALLED_APP = ${JSON.stringify(f.installed)};`,
    `forgetApps([${JSON.stringify(copy)}]);`,
  ].join("\n");
  const env = { ...process.env, ARDIA_LSREGISTER: join(f.dir, "missing-lsregister"), ARDIA_INSTALLED_APP: join(f.dir, "missing.app") };
  const res = spawnSync(process.execPath, ["--input-type=module", "-e", script], { encoding: "utf8", env });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${copy}`, `-f ${f.installed}`]);
});

test("forget --strict exits non-zero when unregister or reclaim fails and forgetAppsChecked exposes failures", () => {
  const f = fixture();
  const copy = f.app(join(f.dir, "strict-work/Ardia.app"));
  const badUnreg = f.run(["forget", "--strict", join(f.dir, "strict-work")], { ARDIA_TEST_FAIL_UNREGISTER: "1" });
  assert.equal(badUnreg.status, 1);
  assert.match(badUnreg.stderr, /failed to unregister/);

  const badReg = f.run(["forget", "--strict", join(f.dir, "strict-work")], { ARDIA_TEST_FAIL_REGISTER: "1" });
  assert.equal(badReg.status, 1);
  assert.match(badReg.stderr, /failed to register/);

  const okStrict = f.run(["forget", "--strict", join(f.dir, "strict-work")]);
  assert.equal(okStrict.status, 0, okStrict.stderr);

  const failedExit = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => ({ status: 1 }),
  });
  assert.equal(failedExit.ok, false);
  assert.equal(failedExit.forgotten.length, 0);
  assert.equal(failedExit.failures.length, 2);

  const failedSignal = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => ({ status: null, signal: "SIGTERM" }),
  });
  assert.equal(failedSignal.ok, false);
  assert.match(failedSignal.failures[0].reason, /SIGTERM/);

  const failedError = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => ({ status: null, error: new Error("ETIMEDOUT") }),
  });
  assert.equal(failedError.ok, false);
  assert.match(failedError.failures[0].reason, /ETIMEDOUT/);

  const failedThrow = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => {
      throw new Error("boom");
    },
  });
  assert.equal(failedThrow.ok, false);
  assert.match(failedThrow.failures[0].reason, /boom/);
});

const DELETION = /\brm -rf "\$\{?(\w+)\}?"/g;
const COPY_INTO = /^\s*(?:ditto(?: -x -k)?|cp -c?R)\s+\S+\s+"\$\{?(\w+)\}?[/"]/;

function shellScripts() {
  const dirs = [".agents/skills/release/scripts", "scripts/release", "scripts/test-lab"];
  return dirs.flatMap((dir) => readdirSync(join(root, dir)).filter((name) => name.endsWith(".sh")).map((name) => join(dir, name)));
}

test("a script forgets every app copy it made before it deletes that copy, mid-run as well as at exit", () => {
  const late = [];
  for (const file of shellScripts()) {
    const lines = readFileSync(join(root, file), "utf8").split("\n");
    const copied = new Set(lines.map((line) => line.match(COPY_INTO)?.[1]).filter(Boolean));
    lines.forEach((line, index) => {
      for (const [, name] of line.matchAll(DELETION)) {
        if (!copied.has(name)) continue;
        const before = lines.slice(Math.max(0, index - 4), index + 1).join("\n");
        if (!before.includes(`ardia_ls_forget "$${name}"`)) late.push(`${file}:${index + 1} ${name}`);
      }
    });
  }
  assert.deepEqual(late, []);
});
