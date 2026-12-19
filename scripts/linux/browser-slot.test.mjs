import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const slotScript = join(here, "browser_slot.py");
const workflow = readFileSync(join(here, "../../.github/workflows/linux.yml"), "utf8");
const scratch = mkdtempSync(join(tmpdir(), "browser-slot-test-"));
after(() => rmSync(scratch, { recursive: true, force: true }));

function slot(args, env = {}) {
  return spawnSync("python3", ["-I", slotScript, ...args], { encoding: "utf8", env: { ...process.env, ...env } });
}

function waitFor(test, what, timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs;
  return new Promise((resolveWait, rejectWait) => {
    const poll = () => {
      if (test()) return resolveWait();
      if (Date.now() >= deadline) return rejectWait(new Error(`timed out waiting for ${what}`));
      setTimeout(poll, 20);
    };
    poll();
  });
}

function exitOf(child) {
  return new Promise((resolveExit) => child.on("exit", (code, signal) => resolveExit(code ?? signal)));
}

async function reap(children, exits, release) {
  writeFileSync(release, "");
  let bounded;
  const settled = await Promise.race([
    Promise.all(exits).then(() => true),
    new Promise((resolveLate) => {
      bounded = setTimeout(() => resolveLate(false), 10_000);
    }),
  ]);
  clearTimeout(bounded);
  if (!settled) {
    for (const child of children) {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    }
  }
  return Promise.all(exits);
}

function slotJob(dir, slots, body, env) {
  return spawn("python3", ["-I", slotScript, "--dir", dir, "--slots", String(slots), "--poll", "0.02", "--", "sh", "-c", body], {
    env: { ...process.env, ...env },
    stdio: ["ignore", "ignore", "pipe"],
  });
}

async function runJobs(name, slots, jobs, releaseWhenRunning) {
  const root = join(scratch, name);
  const running = join(root, "running");
  const seen = join(root, "seen");
  const release = join(root, "release");
  mkdirSync(running, { recursive: true });
  mkdirSync(seen, { recursive: true });
  const body = 'mkdir "$RUN/$JOB" && ls "$RUN" | wc -l | tr -d " " > "$SEEN/$JOB" && while [ ! -e "$RELEASE" ]; do sleep 0.02; done && rmdir "$RUN/$JOB"';
  const children = Array.from({ length: jobs }, (_, job) =>
    slotJob(join(root, "slots"), slots, body, { RUN: running, SEEN: seen, RELEASE: release, JOB: String(job) }),
  );
  const exits = children.map(exitOf);
  let codes;
  try {
    await waitFor(() => readdirSync(running).length >= releaseWhenRunning, `${releaseWhenRunning} jobs running at once`);
  } finally {
    codes = await reap(children, exits, release);
  }
  const counts = readdirSync(seen).map((job) => Number(readFileSync(join(seen, job), "utf8")));
  return { codes, counts };
}

test("half the CPUs, at least one, are browser slots, and ARDIA_BROWSER_SLOTS overrides it", () => {
  for (const [cpus, slots] of [[1, 1], [2, 1], [3, 1], [4, 2], [8, 4], [16, 8]]) {
    const result = slot(["--print-slots", "--cpus", String(cpus)]);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), String(slots), `${cpus} CPUs`);
  }
  assert.equal(slot(["--print-slots"], { ARDIA_BROWSER_SLOTS: "3" }).stdout.trim(), "3");
  assert.equal(slot(["--print-slots", "--slots", "5"], { ARDIA_BROWSER_SLOTS: "3" }).stdout.trim(), "5");
});

test("the command's exit status comes back, and a signal death exits 128 plus the signal", () => {
  const dir = join(scratch, "status");
  assert.equal(slot(["--dir", dir, "--", "sh", "-c", "exit 7"]).status, 7);
  assert.equal(slot(["--dir", dir, "--", "sh", "-c", "kill -TERM $$"]).status, 143);
  assert.equal(slot(["--dir", dir, "--", "true"]).status, 0);
  assert.notEqual(slot(["--dir", dir]).status, 0);
});

test("with two slots no more than two commands ever run at once, and every one still runs", async () => {
  const { codes, counts } = await runJobs("two", 2, 5, 2);
  assert.deepEqual(codes, [0, 0, 0, 0, 0]);
  assert.equal(counts.length, 5);
  assert.ok(Math.max(...counts) <= 2, `a command started beside ${Math.max(...counts) - 1} others: ${counts}`);
});

test("with as many slots as commands they all run at once", async () => {
  const { codes, counts } = await runJobs("all", 4, 4, 4);
  assert.deepEqual(codes, [0, 0, 0, 0]);
  assert.equal(counts.length, 4);
});

test("a slot whose holder was killed is free again", () => {
  const dir = join(scratch, "killed");
  const killed = slot(["--dir", dir, "--slots", "1", "--", "sh", "-c", "kill -KILL $$"]);
  assert.equal(killed.status, 137);
  assert.ok(existsSync(join(dir, "slot-0")));
  assert.equal(slot(["--dir", dir, "--slots", "1", "--", "true"]).status, 0);
});

test("a command whose wrapper was killed keeps its slot until the command itself ends", async () => {
  const root = join(scratch, "orphan");
  mkdirSync(root, { recursive: true });
  const env = { STARTED: join(root, "started"), SECOND: join(root, "second"), RELEASE: join(root, "release"), SAW: join(root, "saw") };
  const first = slotJob(join(root, "slots"), 1, 'touch "$STARTED"; while [ ! -e "$RELEASE" ]; do sleep 0.02; done; if [ -e "$SECOND" ]; then echo yes; else echo no; fi > "$SAW"', env);
  const children = [first];
  const exits = [exitOf(first)];
  try {
    await waitFor(() => existsSync(env.STARTED), "the first command to start");
    first.kill("SIGKILL");
    await exits[0];
    const second = slotJob(join(root, "slots"), 1, 'touch "$SECOND"', env);
    children.push(second);
    exits.push(exitOf(second));
    await waitFor(() => existsSync(env.SECOND), "the second command to start", 1_500).catch(() => {});
  } finally {
    await reap(children, exits, env.RELEASE);
  }
  await waitFor(() => existsSync(env.SAW), "the orphaned first command to finish");
  assert.equal(readFileSync(env.SAW, "utf8").trim(), "no", "the second command took the slot while the first was still running");
  assert.ok(existsSync(env.SECOND), "the second command never ran once the slot was free");
});

test("every Ardia a Linux workflow step starts in the background holds a browser slot", () => {
  const launches = workflow.split("\n").filter((line) => /node scripts\/linux\/(?:smoke-gpui|drm-check)\.mjs\b.*&\s*$/.test(line));
  assert.ok(launches.length >= 6, `expected the release step's six background checks, found ${launches.length}`);
  const unslotted = launches.filter((line) => !line.includes('"${browser_slot[@]}" timeout '));
  assert.deepEqual(unslotted.map((line) => line.trim()), [], "background Ardia launches must run through browser_slot.py, or they starve each other on a 4-vCPU runner");
  assert.match(workflow, /browser_slot=\(python3 -I scripts\/linux\/browser_slot\.py --dir "\$RUNNER_TEMP\/browser-slots" --\)/);
});
