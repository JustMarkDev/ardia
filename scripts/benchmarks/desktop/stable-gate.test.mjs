import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { GATE_ROWS } from "./gate-verdict.mjs";
import { GPUI_PHASES } from "./gpui-driver.mjs";
import { findPreviousStable, PAGE_SIZE, previousStable } from "./stable-gate-previous.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const macOnly = { skip: process.platform !== "darwin" && "stable-gate.sh unpacks with ditto and reads plists with PlistBuddy" };

const BENCH_STUB = `#!/bin/sh
printf '%s\\n' "$*" >> "$SG_CALLS"
case "$1" in
  */gate-verdict.mjs) printf '%s' "$SG_VERDICT"; exit "\${SG_VERDICT_STATUS:-0}" ;;
  */stable-gate-previous.mjs) printf '%s' "$SG_PREVIOUS"; exit 0 ;;
  */bench-sweep.mjs) exit 0 ;;
esac
case "$*" in
  *"--only prepare"*) exit "\${SG_PREP_STATUS:-0}" ;;
esac
if [ -n "$SG_ROUND_PID" ]; then
  printf '%s\n' "$$" > "$SG_ROUND_PID"
  exec sleep 120
fi
exit "\${SG_ROUND_STATUS:-0}"
`;

function executable(file, text) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, text);
  chmodSync(file, 0o755);
}

function fakeApp(dir, version, gpui = true) {
  const contents = join(dir, "Ardia.app", "Contents");
  mkdirSync(contents, { recursive: true });
  writeFileSync(join(contents, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>${gpui ? "<key>ArdiaMacApp</key><string>gpui</string>" : ""}<key>CFBundleShortVersionString</key><string>${version}</string></dict></plist>`);
  return join(dir, "Ardia.app");
}

function withGate({ candidate = ["0.2.51", true], control = ["0.2.50", false], args = () => [], env = {}, locked = true, before = () => {} }, inspect) {
  const scratch = mkdtempSync("/tmp/sgh-");
  try {
    const repo = join(scratch, "repo");
    const script = join(repo, "scripts/benchmarks/desktop/stable-gate.sh");
    mkdirSync(dirname(script), { recursive: true });
    copyFileSync(join(here, "stable-gate.sh"), script);
    copyFileSync(join(here, "stable-gate-previous.mjs"), join(dirname(script), "stable-gate-previous.mjs"));
    executable(join(repo, "scripts/agent/unregister-builds"), "#!/bin/sh\nexit 0\n");
    executable(join(repo, "scripts/agent/locked"), `#!/bin/sh\nprintf '%s\\n' "$*" > "${join(scratch, "locked.args")}"\nexit 75\n`);
    execFileSync("git", ["init", "-q", repo]);
    executable(join(scratch, "bin", "node"), BENCH_STUB);
    executable(join(scratch, "bin", "curl"), `#!/bin/sh\nprintf 'curl %s\\n' "$*" >> "$SG_CALLS"\nexit 22\n`);
    const ctx = {
      scratch,
      candidate: fakeApp(join(scratch, "candidate"), ...candidate),
      control: fakeApp(join(scratch, "control"), ...control),
      bundle: join(scratch, "control.jsbundle"),
      out: join(scratch, "o"),
    };
    writeFileSync(ctx.bundle, "bench bundle");
    before(ctx);
    const calls = join(scratch, "calls");
    const run = spawnSync("bash", [script, ...args(ctx)], {
      encoding: "utf8",
      timeout: 60_000,
      env: { PATH: `${join(scratch, "bin")}:${process.env.PATH}`, HOME: scratch, SG_CALLS: calls, ...(locked ? { STABLE_GATE_LOCKED: "1" } : {}), ...env },
    });
    const lockArgs = existsSync(join(scratch, "locked.args")) ? readFileSync(join(scratch, "locked.args"), "utf8").trim() : null;
    const callLines = existsSync(calls) ? readFileSync(calls, "utf8").trim().split("\n") : [];
    return inspect({ ...ctx, run, lockArgs, calls: callLines, log: `${run.stdout}${run.stderr}` });
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("the gate runs under the perflab lock, waiting GATE_LOCK_WAIT seconds, with every argument passed on", macOnly, () => {
  withGate({ locked: false, args: (c) => [c.candidate, "--control", c.control, "--control-bundle", c.bundle, "--rounds", "3"] }, ({ run, lockArgs, calls, candidate, control, bundle, scratch, log }) => {
    assert.equal(run.status, 75, log);
    assert.equal(lockArgs, `perflab --wait 3600 -- env STABLE_GATE_LOCKED=1 ${join(scratch, "repo/scripts/benchmarks/desktop/stable-gate.sh")} ${candidate} --control ${control} --control-bundle ${bundle} --rounds 3`);
    assert.deepEqual(calls, []);
  });
  withGate({ locked: false, env: { GATE_LOCK_WAIT: "60" }, args: (c) => [c.candidate] }, ({ lockArgs }) => {
    assert.match(lockArgs, /^perflab --wait 60 -- env STABLE_GATE_LOCKED=1 /);
  });
});

test("bad arguments stop before the lock is taken", macOnly, () => {
  const cases = [
    [() => [], /usage|Stable perf gate/],
    [(c) => [c.candidate, "--rounds", "1"], /--rounds is 2 to 9/],
    [(c) => [c.candidate, "--previous", "0.2.51-nightly.5"], /a nightly is never a control/],
    [(c) => [c.candidate, "--previous", "0.2.50", "--control", c.control], /both name the control/],
    [(c) => [c.candidate, "--port", "x"], /--port takes a port number/],
  ];
  for (const [args, message] of cases) {
    withGate({ locked: false, args }, ({ run, lockArgs, log }) => {
      assert.equal(run.status, 64, log);
      assert.match(log, message);
      assert.equal(lockArgs, null);
    });
  }
});

test("a nightly candidate, a React Native candidate and a nightly control are refused", macOnly, () => {
  withGate({ candidate: ["0.2.51-nightly.5", true], args: (c) => [c.candidate, "--control", c.control, "--control-bundle", c.bundle, "--out", c.out] }, ({ run, calls, log }) => {
    assert.equal(run.status, 64, log);
    assert.match(run.stderr, /not a stable: a nightly takes quick-gate\.sh/);
    assert.deepEqual(calls, []);
  });
  withGate({ candidate: ["0.2.51", false], args: (c) => [c.candidate, "--control", c.control, "--control-bundle", c.bundle] }, ({ run, log }) => {
    assert.equal(run.status, 10, log);
    assert.match(run.stderr, /isn't the GPUI app/);
  });
  withGate({ control: ["0.2.51-nightly.5", true], args: (c) => [c.candidate, "--control", c.control] }, ({ run, log }) => {
    assert.equal(run.status, 64, log);
    assert.match(run.stderr, /a nightly is never a stable's control/);
  });
});

test("a React Native control needs its own bench bundle; a GPUI control takes none", macOnly, () => {
  withGate({ args: (c) => [c.candidate, "--control", c.control] }, ({ run, calls, log }) => {
    assert.equal(run.status, 64, log);
    assert.match(run.stderr, /the control 0\.2\.50 is the React Native app: pass its own bench bundle with --control-bundle/);
    assert.deepEqual(calls, []);
  });
  withGate({ control: ["0.2.51", true], candidate: ["0.2.52", true], args: (c) => [c.candidate, "--control", c.control, "--control-bundle", c.bundle] }, ({ run, log }) => {
    assert.equal(run.status, 64, log);
    assert.match(run.stderr, /is the GPUI app, which runs no bench bundle/);
  });
  withGate({ env: { SG_PREP_STATUS: "1" }, args: (c) => [c.candidate, "--control", c.control, "--control-bundle", c.bundle, "--out", c.out] }, ({ run, calls, bundle, log }) => {
    assert.equal(run.status, 12, log);
    assert.match(run.stdout, /0\.2\.51 \(candidate, gpui\) against 0\.2\.50 \(control, react-native\)/);
    assert.equal(calls.length, 1);
    assert.match(calls[0], /native-bench\.mjs --port 9388 --template-cache .*\/o\/templates --adhoc --only prepare --app .*\/o\/candidate\/Ardia\.app --control .*\/o\/control\/Ardia\.app --control-bundle (\S+) --label candidate --control-label control --out .*\/o\/prep$/);
    assert.equal(calls[0].match(/--control-bundle (\S+)/)[1], bundle);
  });
});

test("the rounds run the full launch, session and windows phases, interleaved, and the verdict judges them pooled", macOnly, () => {
  const verdict = "| row | control | candidate |\ngate: pass (2 rounds)";
  withGate({ control: ["0.2.51", true], candidate: ["0.2.52", true], env: { SG_VERDICT: verdict }, args: (c) => [c.candidate, "--control", c.control, "--out", c.out] }, ({ run, calls, out, log }) => {
    assert.equal(run.status, 0, log);
    assert.equal(calls.length, 4, calls.join("\n"));
    for (const [i, call] of calls.slice(1, 3).entries()) {
      assert.match(call, new RegExp(`--prepared --app .*/o/prep/candidate/app/Ardia\\.app --control .*/o/prep/control/app/Ardia\\.app --only launch,session,windows --launch-runs 6 --runs 2 --label candidate --control-label control --out .*/o/round${i + 1}$`));
      assert.doesNotMatch(call, /--quick|--control-bundle/);
    }
    assert.match(calls[3], /gate-verdict\.mjs --control control --candidate candidate --launch-runs 6 --runs 2 --json .*\/o\/verdict\.json .*\/o\/round1 .*\/o\/round2$/);
    assert.doesNotMatch(calls[3], /--quick/);
    assert.equal(readFileSync(join(out, "verdict.md"), "utf8"), `${verdict}\n`);
  });
  withGate({ control: ["0.2.51", true], candidate: ["0.2.52", true], env: { SG_ROUND_STATUS: "1" }, args: (c) => [c.candidate, "--control", c.control, "--out", c.out] }, ({ run, log }) => {
    assert.equal(run.status, 13, log);
    assert.match(run.stderr, /round 1 failed/);
  });
  withGate({ control: ["0.2.51", true], candidate: ["0.2.52", true], env: { SG_VERDICT: "gate: FAIL (tab switch → shown)", SG_VERDICT_STATUS: "1" }, args: (c) => [c.candidate, "--control", c.control, "--out", c.out] }, ({ run, log }) => {
    assert.equal(run.status, 1, log);
    assert.match(run.stdout, /gate: FAIL \(tab switch → shown\)/);
  });
  withGate({ control: ["0.2.51", true], candidate: ["0.2.52", true], env: { SG_VERDICT: "" }, args: (c) => [c.candidate, "--control", c.control, "--out", c.out] }, ({ run, log }) => {
    assert.equal(run.status, 15, log);
    assert.match(run.stderr, /printed no verdict/);
  });
});

test("an --out too deep for the control socket is refused before anything is prepared", macOnly, () => {
  withGate({ args: (c) => [c.candidate, "--control", c.control, "--control-bundle", c.bundle, "--out", join(c.scratch, "x".repeat(60))] }, ({ run, calls, log }) => {
    assert.equal(run.status, 64, log);
    assert.match(run.stderr, /too deep: .*round2\/candidate\/data\/session-9\/ArdiaControl\.sock/);
    assert.deepEqual(calls, []);
  });
});

test("without --control the gate downloads the newest published stable below the candidate", macOnly, () => {
  withGate({ env: { SG_PREVIOUS: "" }, args: (c) => [c.candidate, "--out", c.out] }, ({ run, calls, log }) => {
    assert.equal(run.status, 10, log);
    assert.match(run.stderr, /no published stable below 0\.2\.51 to compare with/);
    assert.deepEqual(calls.map((call) => call.replace(/^\S*\//, "")), ["stable-gate-previous.mjs 0.2.51"]);
  });
});

test("the previous stable is the newest published stable with a DMG below the candidate, never a nightly, draft or prerelease", () => {
  const release = (tag, extra = {}) => ({ tag_name: tag, draft: false, prerelease: false, assets: [{ name: `Ardia-${tag.replace(/^v/, "")}.dmg` }], ...extra });
  const releases = [
    release("v0.2.51-nightly.5", { prerelease: true }),
    release("v0.2.52"),
    release("v0.2.51"),
    release("v0.2.50"),
    release("v0.2.10"),
    release("v0.2.49", { draft: true }),
    release("v0.2.9"),
    release("nightly", { prerelease: true }),
  ];
  assert.equal(previousStable(releases, "0.2.51"), "0.2.50");
  assert.equal(previousStable(releases, "0.2.53"), "0.2.52");
  assert.equal(previousStable(releases, "0.2.11"), "0.2.10");
  assert.equal(previousStable([release("v0.2.50", { assets: [] }), release("v0.2.48")], "0.2.51"), "0.2.48");
  assert.equal(previousStable(releases, "0.2.9"), "");
  assert.throws(() => previousStable(releases, "0.2.51-nightly.6"), /isn't a stable version/);
});

test("the gate's phases and flags are ones native-bench runs on the GPUI app and gate-verdict judges", () => {
  for (const phase of ["launch", "session", "windows", "prepare"]) assert.ok(GPUI_PHASES.includes(phase), phase);
  const bench = readFileSync(join(here, "native-bench.mjs"), "utf8");
  for (const flag of ["adhoc", "only", "launch-runs", "runs", "control-bundle", "control-label", "prepared", "template-cache", "label", "port"]) {
    assert.match(bench, new RegExp(`(^|\\s|")${flag}"?: \\{ type:`, "m"), flag);
  }
  const verdict = readFileSync(join(here, "gate-verdict.mjs"), "utf8");
  for (const flag of ["launch-runs", "runs", "json", "control", "candidate"]) assert.match(verdict, new RegExp(`"?${flag}"?: \\{ type:`), flag);
  assert.ok(GATE_ROWS.some(([row]) => row === "tab switch → shown"));
  const gate = readFileSync(join(here, "stable-gate.sh"), "utf8");
  assert.match(gate, /--only launch,session,windows --launch-runs 6 --runs 2/);
  assert.match(gate, /gate-verdict\.mjs" --control control --candidate candidate --launch-runs 6 --runs 2/);
});

test("the previous stable is found past whole pages of engine, Windows and Android releases", async () => {
  const filler = (page) => Array.from({ length: PAGE_SIZE }, (_, i) => ({ tag_name: `engine-${page}-${i}`, draft: false, prerelease: true, assets: [] }));
  const stable = { tag_name: "v0.2.50", draft: false, prerelease: false, assets: [{ name: "Ardia-0.2.50.dmg" }] };
  const older = { tag_name: "v0.2.49", draft: false, prerelease: false, assets: [{ name: "Ardia-0.2.49.dmg" }] };
  const pages = [filler(1), filler(2), [{ tag_name: "android-v1.0.3-nightly.2", prerelease: true, assets: [] }, stable, older, ...filler(3).slice(3)], []];
  const asked = [];
  const found = await findPreviousStable("0.2.51", async (page) => { asked.push(page); return pages[page - 1]; });
  assert.equal(found, "0.2.50");
  assert.deepEqual(asked, [1, 2, 3]);
  assert.equal(await findPreviousStable("0.2.51", async (page) => (page === 1 ? filler(1) : [])), "");
  assert.equal(await findPreviousStable("0.2.51", async () => filler(9), { maxPages: 3 }), "");
  await assert.rejects(findPreviousStable("0.2.51", async () => ({ message: "API rate limit exceeded" })), /isn't a list/);
});

const alive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

test("INT or TERM from the lock stops the running bench's whole group, sweeps its app instances and only then exits", macOnly, async () => {
  for (const [signal, code] of [["SIGTERM", 143], ["SIGINT", 130]]) {
    const scratch = mkdtempSync("/tmp/sgs-");
    try {
      const repo = join(scratch, "repo");
      const script = join(repo, "scripts/benchmarks/desktop/stable-gate.sh");
      mkdirSync(dirname(script), { recursive: true });
      copyFileSync(join(here, "stable-gate.sh"), script);
      copyFileSync(join(here, "stable-gate-previous.mjs"), join(dirname(script), "stable-gate-previous.mjs"));
      executable(join(repo, "scripts/agent/unregister-builds"), "#!/bin/sh\nexit 0\n");
      execFileSync("git", ["init", "-q", repo]);
      executable(join(scratch, "bin", "node"), BENCH_STUB);
      const candidate = fakeApp(join(scratch, "candidate"), "0.2.52");
      const control = fakeApp(join(scratch, "control"), "0.2.51");
      const out = join(scratch, "o");
      const calls = join(scratch, "calls");
      const roundPid = join(scratch, "round.pid");
      const gate = spawn("bash", ["--norc", script, candidate, "--control", control, "--out", out], {
        env: { PATH: `${join(scratch, "bin")}:${process.env.PATH}`, HOME: scratch, SG_CALLS: calls, STABLE_GATE_LOCKED: "1", SG_ROUND_PID: roundPid },
      });
      let stderr = "";
      gate.stderr.on("data", (d) => (stderr += d));
      const exited = new Promise((resolve) => gate.on("exit", (status, how) => resolve({ status, how })));
      for (let i = 0; i < 200 && !existsSync(roundPid); i++) await new Promise((r) => setTimeout(r, 100));
      assert.ok(existsSync(roundPid), `${signal}: round 1 never started: ${stderr}`);
      const bench = Number(readFileSync(roundPid, "utf8").trim());
      assert.ok(alive(bench), `${signal}: the bench isn't running`);
      gate.kill(signal);
      const { status } = await exited;
      assert.equal(status, code, `${signal}: ${stderr}`);
      assert.ok(!alive(bench), `${signal}: the bench (pid ${bench}) still runs after the gate exited`);
      assert.match(stderr, new RegExp(`stopped by ${signal}; the bench and its app instances are gone`));
      const recorded = readFileSync(calls, "utf8").trim().split("\n");
      assert.match(recorded.at(-1), new RegExp(`bench-sweep\\.mjs stop --under ${join(realpathSync(scratch), "o").replace(/[.*+?^${}()|[\]\\/]/g, "\\$&")}$`), recorded.join("\n"));
      assert.ok(!recorded.some((line) => /gate-verdict/.test(line)), recorded.join("\n"));
    } finally {
      rmSync(scratch, { recursive: true, force: true });
    }
  }
});
