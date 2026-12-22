import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { homedir, hostname, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const canLock = process.platform !== "win32" && spawnSync("bash", ["-c", "command -v lockf || command -v flock"]).status === 0;
const scratch = realpathSync(mkdtempSync(join(tmpdir(), "agent-run-test-")));
test.after(() => rmSync(scratch, { recursive: true, force: true }));

const repo = join(scratch, "repo");
const origin = join(scratch, "origin.git");
const bin = join(scratch, "bin");
const locks = join(scratch, "locks");
const ghLog = join(scratch, "gh.log");
const sshLog = join(scratch, "ssh.log");
const pickLog = join(scratch, "pick.log");
const remotes = join(scratch, "remotes");
const author = ["-c", "user.name=t", "-c", "user.email=t@t"];
const git = (...args) => execFileSync("git", ["-C", repo, ...author, ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();

mkdirSync(join(repo, "scripts", "agent"), { recursive: true });
mkdirSync(join(repo, "crates", "ardia-ui", "src"), { recursive: true });
mkdirSync(bin);
mkdirSync(locks);
for (const name of ["run", "locked", "ci-status", "warm-main", "warm-main-lib.mjs", "build-folders", "build-folders-lib.mjs", "reclaim-lib.mjs", "disk-guard.mjs", "free-space.mjs"]) copyFileSync(join(here, name), join(repo, "scripts", "agent", name));
copyFileSync(join(here, "..", "gpui-checks.sh"), join(repo, "scripts", "gpui-checks.sh"));
writeFileSync(join(repo, "scripts", "agent", "pick-host"), `#!/bin/bash\necho "$PICK_HOSTS" >> "${pickLog}"\necho "\${FAKE_PICK:-localhost}"\n`);
chmodSync(join(repo, "scripts", "agent", "pick-host"), 0o755);
mkdirSync(join(repo, "scripts", "lib"), { recursive: true });
copyFileSync(join(here, "..", "lib", "current-copy.sh"), join(repo, "scripts", "lib", "current-copy.sh"));
copyFileSync(join(here, "..", "lib", "runtime-shaders.sh"), join(repo, "scripts", "lib", "runtime-shaders.sh"));
for (const name of ["warm-seed.sh", "worktree-deps.mjs", "worktree-push.mjs", "unique-blocks.py"]) copyFileSync(join(here, "..", "lib", name), join(repo, "scripts", "lib", name));
writeFileSync(join(repo, "Cargo.toml"), "[workspace]\n");
writeFileSync(join(repo, ".gitignore"), "/target\n");
writeFileSync(join(repo, "crates", "ardia-ui", "Cargo.toml"), "[package]\n");
writeFileSync(join(repo, "crates", "ardia-ui", "src", "lib.rs"), "pub fn ui() {}\n");
execFileSync("git", ["init", "-q", "--bare", "-b", "main", origin]);
git("init", "-q", "-b", "main");
git("add", ".");
git("commit", "-q", "-m", "init");
git("remote", "add", "origin", origin);
git("push", "-q", "-u", "origin", "main");
git("switch", "-q", "-c", "topic");

writeFileSync(
  join(bin, "gh"),
  `#!/bin/bash
echo "$*" >> "${ghLog}"
case "$*" in
  "auth status") echo "API rate limit exceeded for user ID 1." >&2; exit 1 ;;
  "auth token") [ -n "$FAKE_GH_SIGNED_IN" ] ;;
  *dispatches*)
    [ -z "$FAKE_GH_STARTS" ] || date +%s >> "$FAKE_GH_STARTS"
    if [ -s "$FAKE_GH_LIMITS" ]; then
      printf 'HTTP/2.0 403 Forbidden\\r\\nX-Ratelimit-Remaining: 0\\r\\nX-Ratelimit-Reset: %s\\r\\n\\r\\n{"message":"API rate limit exceeded"}\\n' "$(head -n 1 "$FAKE_GH_LIMITS")"
      sed -i.old 1d "$FAKE_GH_LIMITS"; echo "gh: API rate limit exceeded (HTTP 403)" >&2; exit 1
    fi
    printf 'HTTP/2.0 200 OK\\r\\nX-Ratelimit-Remaining: 0\\r\\nX-Ratelimit-Reset: 4102444800\\r\\n\\r\\n'
    echo '{"workflow_run_id": 5150, "html_url": "https://example.invalid/runs/5150"}' ;;
  "api graphql"*) [ -z "$FAKE_GH_NO_CACHE" ] && echo '{"data":{"rateLimit":{"cost":1,"remaining":4999},"recent":{"nodes":[]}}}' || exit 1 ;;
  *"actions/runs?per_page=50") [ -z "$FAKE_GH_NO_CACHE" ] || exit 1; echo '{"workflow_runs":[{"id":5150,"path":".github/workflows/agent-check.yml","event":"workflow_dispatch","head_branch":"main","status":"completed","conclusion":"'"$FAKE_GH_CONCLUSION"'"}]}' ;;
  *"actions/runs/5150 --jq .html_url") echo https://example.invalid/runs/5150 ;;
  *"actions/runs/5150 --jq"*) echo "completed $FAKE_GH_CONCLUSION" ;;
  *"actions/runs/5150/jobs"*) ;;
  *) exit 1 ;;
esac
`,
);
chmodSync(join(bin, "gh"), 0o755);
writeFileSync(
  join(bin, "ssh"),
  `#!/bin/bash
echo "$*" >> "${sshLog}"
while [ $# -gt 0 ]; do
  case "$1" in
    -G)
      for pair in $FAKE_SSH_HOSTNAMES; do [ "\${pair%%=*}" = "$2" ] && { echo "hostname \${pair#*=}"; exit 0; }; done
      echo "hostname 203.0.113.9"
      exit 0
      ;;
    -o | -p | -l | -i | -F) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
target=$1
shift
case " $FAKE_SSH_DOWN " in *" $target "*) echo "ssh: connect to host $target port 22: Connection refused" >&2; exit 255 ;; esac
case "$*" in git-*) ;; *) case " $FAKE_SSH_DROP " in *" $target "*) echo "Connection to $target closed by remote host." >&2; exit 255 ;; esac ;; esac
[ -d "${remotes}/$target" ] || { echo "ssh: Could not resolve hostname $target" >&2; exit 255; }
cd "${remotes}/$target" || exit 255
export HOME="${remotes}/$target" PATH="\${FAKE_REMOTE_PATH:+$FAKE_REMOTE_PATH:}$(git --exec-path):$PATH"
case " $FAKE_SSH_CUT_STREAM " in
  *" $target "*)
    if [ "$*" = "bash -s" ]; then
      script=$(cat)
      case $script in *"nohup bash"*) bash -c "$script" >/dev/null 2>&1; exit 255 ;; esac
      exec bash -c "$script"
    fi
    ;;
esac
case " $FAKE_SSH_FINISH_LATE " in
  *" $target "*)
    if [ "$*" = "bash -s" ]; then
      script=$(cat)
      case $script in
        *"nohup bash"*) bash -c "$script"; streamed=$?; : >"$HOME/stream-ended"; exit "$streamed" ;;
        *"keep="*) for _ in $(seq 1 300); do ls .cache/ardia-agent-run/*/status >/dev/null 2>&1 && break; sleep 0.1; done ;;
      esac
      exec bash -c "$script"
    fi
    ;;
esac
exec bash -c "$*"
`,
);
chmodSync(join(bin, "ssh"), 0o755);
writeFileSync(join(bin, "ifconfig"), `#!/bin/sh\nprintf 'lo0: flags=8049<UP,LOOPBACK>\\n\\tinet 127.0.0.1 netmask 0xff000000\\n\\tinet6 ::1 prefixlen 128\\nen0: flags=8863<UP>\\n\\tinet 192.0.2.5 netmask 0xffffff00\\n'\n`);
chmodSync(join(bin, "ifconfig"), 0o755);
writeFileSync(join(bin, "dscacheutil"), `#!/bin/sh\ncase "$5" in *dead*) exec sleep 30 ;; *alias*) echo "name: $5"; echo "ip_address: 192.0.2.5" ;; esac\n`);
chmodSync(join(bin, "dscacheutil"), 0o755);
writeFileSync(join(bin, "pmset"), `#!/bin/sh\necho "Now drawing from '$FAKE_POWER'"\n`);
chmodSync(join(bin, "pmset"), 0o755);

let caches = 0;
function env(extra = {}) {
  const out = { ...process.env, PATH: `${bin}:${process.env.PATH}`, AC_CARGO_FLOOR_GB: "0", AC_LOCK_ROOT: locks, AC_CARGO_BUILD_SLOTS: "1", AC_CARGO_CHECK_SLOTS: "1", AC_CARGO_CAP_FILE: join(scratch, "no-cargo-cap"), RUSTC_WRAPPER: "", ARDIA_WARM_SEED: "0", FAKE_POWER: "AC Power", AC_RUN_MIN_FREE_GB: "0", AC_RUN_FIRST_POLL: "0", AC_RUN_POLL: "0", AC_CI_CACHE: join(scratch, `ci-cache-${++caches}`), AC_CI_POLL: "1", AC_CI_IDLE_EXIT: "3", AC_OWNER_MAC_MARKER: join(scratch, "no-owner-mac"), AC_RUN_HOSTS: "", ...extra };
  for (const name of ["AC_LOCKED_HELD", "AC_LOCKED_INNER", "AC_LOCKED_AS", "AC_LOCKED_DEADLINE", "AC_LOCKED_CARGO_SLOT", "AC_LOCKED_STARTED", "AC_LOCKED_QUIET_BUSY", "CI", "GPUI_CHECKS_HERE", "ARDIA_AGENT_GUARDS", "AC_RUN_REMOTE_REPO", "PICK_HOSTS", "GIT_SSH_COMMAND", "GIT_SSH"]) {
    if (!(name in extra)) delete out[name];
  }
  return out;
}

const runScript = join(repo, "scripts", "agent", "run");

test("a free slot runs the command here with the slot's jobs", { skip: !canLock && "needs lockf or flock" }, () => {
  const result = spawnSync(runScript, ["--wait", "1", "--", "bash", "-c", 'echo "$AC_LOCKED_CARGO_SLOT $CARGO_BUILD_JOBS"; exit 3'], { cwd: repo, env: env(), encoding: "utf8", timeout: 30_000 });
  assert.equal(result.status, 3, result.stderr);
  assert.match(result.stdout, /^cargo-build-1 [0-9]+$/m);
});

test("on battery the command goes to CI: a snapshot of the working tree is pushed, dispatched, recorded and cleaned up", { skip: !canLock && "needs lockf or flock" }, () => {
  writeFileSync(join(repo, "crates", "ardia-ui", "src", "lib.rs"), "pub fn ui() {}\npub fn edited() {}\n");
  writeFileSync(join(repo, ".env"), "TOKEN=x\n");
  writeFileSync(join(repo, "notes.txt"), "a new file\n");
  writeFileSync(join(repo, "big.bin"), Buffer.alloc(5 * 1024 * 1024 + 1));
  symlinkSync("/dev/zero", join(repo, "endless"));
  symlinkSync("big.bin", join(repo, "to-big"));
  const head = git("rev-parse", "HEAD");
  const result = spawnSync(runScript, ["--as", "tester", "--", "scripts/gpui-checks.sh", "--touched", "fmt", "clippy", "test"], {
    cwd: repo,
    env: env({ FAKE_POWER: "Battery Power", FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success" }),
    encoding: "utf8",
    timeout: 60_000,
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /on battery; sending it to CI/);
  assert.match(result.stderr, /left out of the snapshot: \.env/);
  const dispatch = readFileSync(ghLog, "utf8").split("\n").find((line) => line.includes("dispatches"));
  assert.match(dispatch, /-f ref=main/);
  assert.match(dispatch, /inputs\[command\]=scripts\/gpui-checks\.sh --crates ardia-ui fmt clippy test/);
  const sha = dispatch.match(/inputs\[sha\]=([0-9a-f]{40})/)[1];
  assert.notEqual(sha, head, "the uncommitted edit is in the snapshot");
  assert.match(execFileSync("git", ["-C", repo, "show", `${sha}:crates/ardia-ui/src/lib.rs`], { encoding: "utf8" }), /edited/);
  assert.throws(() => execFileSync("git", ["-C", repo, "cat-file", "-e", `${sha}:.env`], { stdio: "ignore" }));
  assert.equal(execFileSync("git", ["-C", repo, "show", `${sha}:notes.txt`], { encoding: "utf8" }), "a new file\n");
  assert.match(result.stderr, /big\.bin \(over 5 MB\)/);
  assert.throws(() => execFileSync("git", ["-C", repo, "cat-file", "-e", `${sha}:big.bin`], { stdio: "ignore" }));
  assert.equal(execFileSync("git", ["-C", repo, "show", `${sha}:endless`], { encoding: "utf8" }), "/dev/zero");
  assert.equal(execFileSync("git", ["-C", repo, "show", `${sha}:to-big`], { encoding: "utf8" }), "big.bin");
  assert.equal(git("rev-parse", "HEAD"), head, "HEAD and the index are untouched");
  assert.equal(execFileSync("git", ["-C", origin, "branch", "--list", "agent-check/*"], { encoding: "utf8" }).trim(), "", "the scratch branch is deleted");
  assert.doesNotMatch(readFileSync(ghLog, "utf8"), /actions\/runs\/5150 --jq \.status/, "the wait read the shared CI status cache, not GitHub");
});

test("a spent rate limit delays the CI run until it resets, and never past --timeout", () => {
  const [limits, starts, now, clockBin] = ["gh-limits", "gh-starts", "fake-now", "clock-bin"].map((name) => join(scratch, name));
  const began = 1_800_000_000;
  mkdirSync(clockBin);
  writeFileSync(join(clockBin, "date"), `#!/bin/bash\n[ "$*" = "+%s" ] && exec cat "${now}"\nexec /bin/date "$@"\n`);
  writeFileSync(join(clockBin, "sleep"), `#!/bin/bash\necho $(($(cat "${now}") + $1)) > "${now}"\n`);
  for (const name of ["date", "sleep"]) chmodSync(join(clockBin, name), 0o755);
  const start = (resets, ...options) => {
    writeFileSync(limits, resets.map((reset) => `${began + reset}\n`).join(""));
    writeFileSync(starts, "");
    writeFileSync(now, `${began}\n`);
    const result = spawnSync(runScript, ["--ci", ...options, "--", "true"], {
      cwd: repo,
      env: env({ PATH: `${clockBin}:${bin}:${process.env.PATH}`, FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", FAKE_GH_LIMITS: limits, FAKE_GH_STARTS: starts }),
      encoding: "utf8",
      timeout: 60_000,
    });
    return { ...result, triedAt: readFileSync(starts, "utf8").trim().split("\n").map((at) => Number(at) - began) };
  };
  const waited = start([20, -3600]);
  assert.equal(waited.status, 0, waited.stderr);
  assert.deepEqual(waited.triedAt, [0, 21, 24], "each try comes after the reset, or after the growing pause when the reset is already past");
  assert.match(waited.stderr, /GitHub's rate limit is used up until \d\d:\d\d; the CI run starts then/);
  const outlasted = start([7200], "--timeout", "60");
  assert.equal(outlasted.status, 75, outlasted.stderr);
  assert.deepEqual(outlasted.triedAt, [0]);
  assert.match(outlasted.stderr, /didn't start: \{"message":"API rate limit exceeded"\}/);
  assert.doesNotMatch(outlasted.stderr, /X-Ratelimit/i);
  const stuck = start(Array(20).fill(-3600), "--timeout", "60");
  assert.equal(stuck.status, 75, stuck.stderr);
  assert.deepEqual(stuck.triedAt, [0, 2, 5, 10, 19, 36], "a reset that stays in the past ends inside --timeout");
});

test("no script asks GitHub whether gh is signed in, since a spent rate limit answers no", () => {
  const { status, stdout } = spawnSync("git", ["-C", join(here, "..", ".."), "grep", "-l", ["gh", "auth", "status"].join(" "), "--", "scripts", "infra", "engine", "packages", ".agents/skills"], { encoding: "utf8" });
  assert.deepEqual([status, stdout], [1, ""], "use gh auth token, which answers from this machine");
});

test("a failed CI run fails the command", { skip: !canLock && "needs lockf or flock" }, () => {
  const result = spawnSync(runScript, ["--ci", "--", "true"], { cwd: repo, env: env({ FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "failure" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stderr, /CI run failed \(failure\)/);
});

test("when the shared CI status cache can't answer, the wait asks GitHub itself", { skip: !canLock && "needs lockf or flock" }, () => {
  const before = readFileSync(ghLog, "utf8").length;
  const result = spawnSync(runScript, ["--ci", "--", "true"], { cwd: repo, env: env({ FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", FAKE_GH_NO_CACHE: "1", AC_CI_CACHE: join(scratch, "ci-cache-down") }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.match(readFileSync(ghLog, "utf8").slice(before), /actions\/runs\/5150 --jq \.status/);
});

test("with every slot busy and no gh sign-in it waits for a slot here instead", { skip: !canLock && "needs lockf or flock" }, async () => {
  const gate = join(scratch, "gate");
  const ready = join(scratch, "ready");
  const holder = spawn(join(repo, "scripts", "agent", "locked"), ["cargo", "--wait", "10", "--", "bash", "-c", `touch "${ready}"; sleep 3`], { env: env(), stdio: "ignore" });
  const exited = new Promise((resolve) => holder.once("exit", resolve));
  const deadline = Date.now() + 10_000;
  while (!existsSync(ready) && Date.now() < deadline) await new Promise((r) => setTimeout(r, 50));
  assert.equal(existsSync(ready), true);
  const result = spawnSync(runScript, ["--wait", "1", "--", "echo", "RAN"], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /gh isn't signed in here, so CI can't take it; waiting for a slot here instead/);
  assert.doesNotMatch(result.stderr, /left out of the snapshot/, "with no other Mac to try it waits before taking a snapshot");
  assert.match(result.stdout, /RAN/);
  await exited;
  void gate;
});

function remoteMac(name) {
  const home = join(remotes, name);
  if (!existsSync(join(home, "ardia"))) {
    mkdirSync(home, { recursive: true });
    execFileSync("git", ["clone", "-q", origin, join(home, "ardia")]);
  }
  return home;
}
const logTail = (path, before) => (existsSync(path) ? readFileSync(path, "utf8").slice(before) : "");
const logSize = (path) => (existsSync(path) ? readFileSync(path, "utf8").length : 0);
function remoteLeftovers(home) {
  const checkout = join(home, "ardia");
  return {
    worktrees: execFileSync("git", ["-C", checkout, "worktree", "list", "--porcelain"], { encoding: "utf8" }).split("\n").filter((line) => line.startsWith("worktree ")).length,
    refs: execFileSync("git", ["-C", checkout, "for-each-ref", "refs/agent-check"], { encoding: "utf8" }).trim(),
    runs: existsSync(join(home, ".cache", "ardia-agent-run")) ? execFileSync("ls", ["-A", join(home, ".cache", "ardia-agent-run")], { encoding: "utf8" }).trim() : "",
  };
}

test("--host runs the working tree's snapshot on that Mac over SSH, streams its output, copies the artifact back and cleans up", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  const checkout = join(home, "ardia");
  const stale = join(home, ".cache", "ardia-agent-run", "old-1000000000-1");
  execFileSync("git", ["-C", checkout, "update-ref", "refs/agent-check/old-1000000000-1", "HEAD"]);
  mkdirSync(stale, { recursive: true });
  execFileSync("git", ["-C", checkout, "worktree", "add", "-q", "--detach", join(stale, "tree"), "HEAD"]);
  utimesSync(stale, new Date(1e12), new Date(1e12));
  const elsewhere = join(scratch, "unmounted-volume-worktree");
  execFileSync("git", ["-C", checkout, "worktree", "add", "-q", "--detach", elsewhere, "HEAD"]);
  rmSync(elsewhere, { recursive: true, force: true });
  writeFileSync(join(repo, "notes.txt"), "edited for the remote run\n");
  rmSync(join(repo, "made"), { recursive: true, force: true });
  const ghBefore = logSize(ghLog);
  const head = git("rev-parse", "HEAD");
  const script = 'cat notes.txt; echo "slot $AC_LOCKED_CARGO_SLOT target $CARGO_TARGET_DIR here $GPUI_CHECKS_HERE"; echo "to stderr" >&2; mkdir -p made/deep; echo built > made/deep/out.txt; exit 4';
  const result = spawnSync(runScript, ["--host", "mini9", "--as", "tester", "--artifact", "made/", "--", "bash", "-c", script], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 4, result.stderr);
  assert.match(result.stdout, /^edited for the remote run$/m, "the uncommitted edit reached the other Mac");
  assert.match(result.stdout, new RegExp(`^slot cargo-build-1 target ${join(home, "ardia", "target", "agent-run-cargo-build-1")} here 1$`, "m"), "one build folder per cargo slot, and gpui-checks.sh runs in place");
  assert.match(result.stderr, /^to stderr$/m);
  assert.match(result.stderr, /running it on mini9 \(commit [0-9a-f]{12}, bash -c /);
  assert.equal(readFileSync(join(repo, "made", "deep", "out.txt"), "utf8"), "built\n", "the artifact came back even though the command failed");
  assert.equal(logTail(ghLog, ghBefore), "", "no GitHub calls");
  assert.equal(execFileSync("git", ["-C", origin, "for-each-ref", "refs/heads/agent-check", "refs/agent-check"], { encoding: "utf8" }).trim(), "", "nothing went to origin");
  assert.deepEqual(remoteLeftovers(home), { worktrees: 2, refs: "", runs: "" }, "a stale run is swept with its worktree");
  assert.match(execFileSync("git", ["-C", checkout, "worktree", "list"], { encoding: "utf8" }), /unmounted-volume-worktree/, "someone else's worktree on a missing volume is left alone");
  execFileSync("git", ["-C", checkout, "worktree", "prune"]);
  assert.equal(git("rev-parse", "HEAD"), head);
});

test("--host reports a Mac it can't reach and never falls back to CI", { skip: !canLock && "needs lockf or flock" }, () => {
  const ghBefore = logSize(ghLog);
  const result = spawnSync(runScript, ["--host", "mini9", "--", "echo", "never"], { cwd: repo, env: env({ FAKE_SSH_DOWN: "mini9", FAKE_GH_SIGNED_IN: "1" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 75, result.stderr);
  assert.match(result.stderr, /couldn't push the snapshot to mini9:ardia \(.*Connection refused/);
  assert.doesNotMatch(result.stdout, /never/);
  assert.equal(logTail(ghLog, ghBefore), "");
});

test("--host says so when it loses touch with the Mac after the push", { skip: !canLock && "needs lockf or flock" }, () => {
  remoteMac("mini9");
  const result = spawnSync(runScript, ["--host", "mini9", "--", "echo", "never"], { cwd: repo, env: env({ FAKE_SSH_DROP: "mini9" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 75, result.stderr);
  assert.match(result.stderr, /lost touch with mini9; if the command started it keeps going there/);
  const leftover = execFileSync("git", ["-C", join(remotes, "mini9", "ardia"), "for-each-ref", "--format=%(refname)", "refs/agent-check"], { encoding: "utf8" }).trim();
  assert.match(leftover, /^refs\/agent-check\/agent-[0-9]+-[0-9]+$/, "the pushed ref stays until a later run sweeps it after a day");
  execFileSync("git", ["-C", join(remotes, "mini9", "ardia"), "update-ref", "-d", leftover]);
});

test("stopping a --host run stops the command on that Mac, even right as it starts, and it still cleans up", { skip: !canLock && "needs lockf or flock" }, async () => {
  const home = remoteMac("mini9");
  for (const [label, ready] of [
    ["once the command runs", (stdout) => stdout.includes("LONG-RUN-STARTED")],
    ["right after the push", (stdout, stderr) => stderr.includes("running it on mini9")],
  ]) {
    const marker = join(scratch, "remote-stopped");
    rmSync(marker, { force: true });
    const child = spawn(runScript, ["--host", "mini9", "--", "bash", "-c", `trap 'touch "${marker}"; exit 143' TERM; echo LONG-RUN-STARTED; sleep 30 & wait`], { cwd: repo, env: env(), stdio: ["ignore", "pipe", "pipe"] });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (chunk) => (stdout += chunk));
    child.stderr.on("data", (chunk) => (stderr += chunk));
    const exited = new Promise((resolve) => child.once("exit", (code) => resolve(code)));
    const started = Date.now();
    while (!ready(stdout, stderr) && Date.now() - started < 20_000) await new Promise((r) => setTimeout(r, 20));
    assert.equal(ready(stdout, stderr), true, `${label}: ${stderr}`);
    child.kill("SIGTERM");
    assert.equal(await exited, 143, `${label}: ${stderr}`);
    assert.match(stderr, /stopping it on mini9/, label);
    if (label === "once the command runs") assert.equal(existsSync(marker), true, "the running command got the stop signal");
    const left = remoteLeftovers(home);
    assert.equal(left.worktrees, 1, label);
    assert.equal(left.refs, "", label);
    for (const run of left.runs.split("\n").filter(Boolean)) {
      assert.equal(readFileSync(join(home, ".cache", "ardia-agent-run", run, "status"), "utf8"), "stopped\n", `${label}: only a stopped marker that blocks a late start may stay`);
      rmSync(join(home, ".cache", "ardia-agent-run", run), { recursive: true });
    }
    const slot = spawnSync(join(repo, "scripts", "agent", "locked"), ["cargo", "--wait", "0", "--", "true"], { env: env(), encoding: "utf8", timeout: 10_000 });
    assert.equal(slot.status, 0, `${label}: the cargo slot is free again: ${slot.stderr}`);
  }
});

test("--host says so when the other Mac can't check the snapshot out", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  const failing = mkdtempSync(join(scratch, "remote-git-"));
  const realGit = execFileSync("which", ["git"], { encoding: "utf8" }).trim();
  writeFileSync(join(failing, "git"), `#!/bin/bash\n[[ " $* " == *" worktree add "* ]] && { echo "fatal: simulated checkout failure" >&2; exit 128; }\nexec "${realGit}" "$@"\n`);
  chmodSync(join(failing, "git"), 0o755);
  const result = spawnSync(runScript, ["--host", "mini9", "--", "echo", "never"], { cwd: repo, env: env({ FAKE_REMOTE_PATH: failing }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 75, result.stderr);
  assert.match(result.stderr, /fatal: simulated checkout failure/);
  assert.match(result.stderr, /couldn't check the snapshot out in mini9:ardia/);
  assert.doesNotMatch(result.stderr, /stayed busy/);
  assert.doesNotMatch(result.stdout, /never/);
  assert.equal(remoteLeftovers(home).refs, "");
  rmSync(join(home, ".cache", "ardia-agent-run"), { recursive: true, force: true });
});

test("--host never sends back a file the command left as the snapshot had it", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  git("add", "notes.txt");
  git("commit", "-q", "-m", "notes");
  writeFileSync(join(repo, "notes.txt"), "edited while it runs\n");
  try {
    const result = spawnSync(runScript, ["--host", "mini9", "--artifact", "notes.txt", "--", "cat", "notes.txt"], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stderr, /the command made no notes\.txt on mini9/);
    assert.equal(readFileSync(join(repo, "notes.txt"), "utf8"), "edited while it runs\n");
    const changed = spawnSync(runScript, ["--host", "mini9", "--artifact", "notes.txt", "--", "bash", "-c", "echo rewritten > notes.txt"], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
    assert.equal(changed.status, 0, changed.stderr);
    assert.equal(readFileSync(join(repo, "notes.txt"), "utf8"), "rewritten\n", "a file the command changed comes back");
    assert.deepEqual(remoteLeftovers(home), { worktrees: 1, refs: "", runs: "" });
  } finally {
    git("reset", "-q", "--soft", "HEAD~1");
    git("restore", "--staged", "notes.txt");
  }
});

test("a dropped stream keeps the run's output on the other Mac and says where", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  const result = spawnSync(runScript, ["--host", "mini9", "--", "bash", "-c", "echo LATE-LINE"], { cwd: repo, env: env({ FAKE_SSH_CUT_STREAM: "mini9" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 0, result.stderr);
  const where = result.stderr.match(/dropped before all of its output came back; it is in mini9:(\S+)\/out and err/);
  assert.ok(where, result.stderr);
  assert.equal(readFileSync(join(home, where[1], "out"), "utf8"), "LATE-LINE\n");
  rmSync(join(home, ".cache", "ardia-agent-run"), { recursive: true, force: true });
});

test("a run that ends after the --timeout wait keeps the output it never streamed and says where", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  const streamEnded = join(home, "stream-ended");
  rmSync(streamEnded, { force: true });
  const result = spawnSync(runScript, ["--host", "mini9", "--timeout", "0", "--", "bash", "-c", `for _ in $(seq 1 1200); do [ -e "${streamEnded}" ] && break; sleep 0.025; done; echo AFTER-THE-WAIT; exit 5`], { cwd: repo, env: env({ FAKE_SSH_FINISH_LATE: "mini9" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 5, result.stderr);
  assert.doesNotMatch(result.stdout, /AFTER-THE-WAIT/);
  const where = result.stderr.match(/it ended on mini9 after the 0s wait, before all of its output came back; it is in mini9:(\S+)\/out and err/);
  assert.ok(where, result.stderr);
  assert.equal(readFileSync(join(home, where[1], "out"), "utf8"), "AFTER-THE-WAIT\n");
  rmSync(streamEnded);
  rmSync(join(home, ".cache", "ardia-agent-run"), { recursive: true, force: true });
});

test("an auto run in a checkout with no commit yet still waits for a slot here when gh isn't signed in", { skip: !canLock && "needs lockf or flock" }, () => {
  const unborn = join(scratch, "unborn");
  mkdirSync(unborn, { recursive: true });
  execFileSync("git", ["init", "-q", unborn]);
  writeFileSync(join(unborn, "file.txt"), "x\n");
  const result = spawnSync(runScript, ["--", "echo", "RAN-UNBORN"], { cwd: unborn, env: env({ FAKE_POWER: "Battery Power", AC_RUN_HOSTS: "mini9", FAKE_PICK: "mini9" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /waiting for a slot here instead/);
  assert.match(result.stdout, /RAN-UNBORN/);
});

test("--artifact under target/ comes back from the slot's CARGO_TARGET_DIR on another Mac", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  rmSync(join(repo, "target", "app"), { recursive: true, force: true });
  const result = spawnSync(runScript, ["--host", "mini9", "--artifact", "target/app", "--", "bash", "-c", 'mkdir -p "$CARGO_TARGET_DIR/app"; echo binary > "$CARGO_TARGET_DIR/app/bin"'], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(readFileSync(join(repo, "target", "app", "bin"), "utf8"), "binary\n");
  assert.equal(readFileSync(join(home, "ardia", "target", "agent-run-cargo-build-1", "app", "bin"), "utf8"), "binary\n", "the build output stays for the next incremental build");
  assert.deepEqual(remoteLeftovers(home), { worktrees: 1, refs: "", runs: "" });
  for (const [label, script, status] of [
    ["a run that didn't write it", "true", 0],
    ["a failed run", 'echo partial > "$CARGO_TARGET_DIR/app/bin"; exit 2', 2],
  ]) {
    writeFileSync(join(repo, "target", "app", "bin"), "mine\n");
    const again = spawnSync(runScript, ["--host", "mini9", "--artifact", "target/app", "--", "bash", "-c", script], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
    assert.equal(again.status, status, `${label}: ${again.stderr}`);
    assert.match(again.stderr, /the command made no target\/app on mini9/, label);
    assert.equal(readFileSync(join(repo, "target", "app", "bin"), "utf8"), "mine\n", `${label} never brings back an older build`);
    assert.deepEqual(remoteLeftovers(home), { worktrees: 1, refs: "", runs: "" }, label);
  }
  rmSync(join(repo, "target"), { recursive: true, force: true });
});

test("--artifact under target/ comes back even when the command writes it in the same clock tick as the run's start", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  const fakes = mkdtempSync(join(scratch, "remote-clock-"));
  const ticks = join(fakes, "ticks");
  mkdirSync(ticks);
  const realFind = execFileSync("bash", ["-c", "command -v find"], { encoding: "utf8" }).trim();
  writeFileSync(
    join(fakes, "find"),
    `#!/bin/bash
[ $# = 3 ] && [ "$2" = -newer ] || exec "${realFind}" "$@"
tick() {
  local count=0 boundary
  for boundary in "${ticks}"/*; do
    [ -e "$boundary" ] && [ -n "$("${realFind}" "$1" -prune -newer "$boundary" 2>/dev/null)" ] && count=$((count + 1))
  done
  echo "$count"
}
ref=$(tick "$3")
"${realFind}" "$1" -print 2>/dev/null | while IFS= read -r path; do [ "$(tick "$path")" -gt "$ref" ] && printf '%s\\n' "$path"; done
mktemp "${ticks}/tick.XXXXXX" >/dev/null
exit 0
`,
  );
  chmodSync(join(fakes, "find"), 0o755);
  rmSync(join(repo, "target", "app"), { recursive: true, force: true });
  const result = spawnSync(runScript, ["--host", "mini9", "--artifact", "target/app", "--", "bash", "-c", 'mkdir -p "$CARGO_TARGET_DIR/app"; echo same-tick > "$CARGO_TARGET_DIR/app/bin"'], { cwd: repo, env: env({ FAKE_REMOTE_PATH: fakes }), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.doesNotMatch(result.stderr, /made no target\/app/);
  assert.equal(readFileSync(join(repo, "target", "app", "bin"), "utf8"), "same-tick\n");
  assert.deepEqual(remoteLeftovers(home), { worktrees: 1, refs: "", runs: "" });
  rmSync(join(repo, "target"), { recursive: true, force: true });
});

test("--host refuses an option-like host, a non-Mac runner, and --local or --ci beside it", () => {
  for (const args of [["--host", ""], ["--host", "-oProxyCommand=touch /tmp/x"], ["--host", "mini9", "--runner", "ubuntu"], ["--host", "mini9", "--ci"], ["--local", "--host", "mini9"]]) {
    const result = spawnSync(runScript, [...args, "--", "true"], { cwd: repo, env: env(), encoding: "utf8", timeout: 30_000 });
    assert.equal(result.status, 64, `${JSON.stringify(args)}: ${result.stderr}`);
    assert.match(result.stderr, /--host /);
  }
});

test("a blocked Mac tries the least loaded other Mac, leaving itself out by address, name, localhost or a name that resolves to it, before CI", { skip: !canLock && "needs lockf or flock" }, () => {
  const home = remoteMac("mini9");
  const ghBefore = logSize(ghLog);
  const pickBefore = logSize(pickLog);
  const began = Date.now();
  const result = spawnSync(runScript, ["--", "echo", "RAN-REMOTE"], {
    cwd: repo,
    env: env({ FAKE_POWER: "Battery Power", FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", AC_RUN_HOSTS: "selfmac selfloop selfname selfalias deadmac mini9", FAKE_SSH_HOSTNAMES: `selfmac=192.0.2.5 selfloop=localhost selfname=${hostname().toUpperCase()} selfalias=selfalias.local deadmac=deadmac.local`, FAKE_PICK: "mini9" }),
    encoding: "utf8",
    timeout: 60_000,
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /RAN-REMOTE/);
  assert.match(result.stderr, /this Mac is on battery; trying mini9/);
  assert.equal(logTail(pickLog, pickBefore), "deadmac mini9\n", "this Mac is never a candidate");
  assert.ok(Date.now() - began < 20_000, "a name that never resolves doesn't hold the run up");
  assert.doesNotMatch(logTail(ghLog, ghBefore), /dispatches/);
  assert.deepEqual(remoteLeftovers(home), { worktrees: 1, refs: "", runs: "" });
});

test("with no other Mac free, or the picked one unreachable, it goes to CI", { skip: !canLock && "needs lockf or flock" }, () => {
  remoteMac("mini9");
  for (const [extra, expected] of [
    [{ FAKE_PICK: "localhost" }, /this Mac is on battery; sending it to CI/],
    [{ FAKE_PICK: "mini9", FAKE_SSH_DOWN: "mini9" }, /trying mini9[\s\S]*couldn't push the snapshot to mini9:ardia .*; sending it to CI/],
  ]) {
    const ghBefore = logSize(ghLog);
    const result = spawnSync(runScript, ["--", "true"], {
      cwd: repo,
      env: env({ FAKE_POWER: "Battery Power", FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", AC_RUN_HOSTS: "mini9", ...extra }),
      encoding: "utf8",
      timeout: 60_000,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stderr, expected);
    assert.match(logTail(ghLog, ghBefore), /dispatches/);
  }
});

test("with no gh sign-in, a Mac that can't take it leaves the command waiting for a slot here, from where it was started", { skip: !canLock && "needs lockf or flock" }, () => {
  const temp = mkdtempSync(join(scratch, "tmp-"));
  const result = spawnSync(join("..", "scripts", "agent", "run"), ["--", "bash", "-c", 'echo "RAN-HERE in $PWD"'], {
    cwd: join(repo, "crates"),
    env: env({ FAKE_POWER: "Battery Power", AC_RUN_HOSTS: "mini9", FAKE_PICK: "mini9", FAKE_SSH_DOWN: "mini9", TMPDIR: temp }),
    encoding: "utf8",
    timeout: 60_000,
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, new RegExp(`RAN-HERE in ${join(repo, "crates")}$`, "m"));
  assert.deepEqual(execFileSync("ls", ["-A", temp], { encoding: "utf8" }).trim(), "", "no snapshot index is left behind");
  assert.match(result.stderr, /couldn't push the snapshot to mini9:ardia \(ssh: connect to host mini9 port 22: Connection refused\), and gh isn't signed in here, so CI can't take it; waiting for a slot here instead/);
  assert.match(result.stdout, /RAN-HERE/);
});

test("when the other Mac's cargo slots stay busy too it goes to CI, and cleans up there", { skip: !canLock && "needs lockf or flock" }, async () => {
  const home = remoteMac("mini9");
  const ready = join(scratch, "remote-busy-ready");
  const release = join(scratch, "remote-busy-release");
  const holder = spawn(join(repo, "scripts", "agent", "locked"), ["cargo", "--wait", "10", "--", "bash", "-c", `touch "${ready}"; for _ in $(seq 1 1200); do [ -e "${release}" ] && exit 0; sleep 0.1; done`], { env: env(), stdio: "ignore" });
  const exited = new Promise((resolve) => holder.once("exit", resolve));
  try {
    const deadline = Date.now() + 10_000;
    while (!existsSync(ready) && Date.now() < deadline) await new Promise((r) => setTimeout(r, 50));
    assert.equal(existsSync(ready), true);
    const ghBefore = logSize(ghLog);
    const result = spawnSync(runScript, ["--wait", "1", "--", "echo", "SHOULD-NOT-RUN-REMOTELY"], {
      cwd: repo,
      env: env({ FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", AC_RUN_HOSTS: "mini9", FAKE_PICK: "mini9" }),
      encoding: "utf8",
      timeout: 60_000,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stderr, /every cargo slot here stayed busy for 1s; trying mini9/);
    assert.match(result.stderr, /every cargo slot on mini9 stayed busy for 1s; sending it to CI/);
    assert.doesNotMatch(result.stdout, /SHOULD-NOT-RUN-REMOTELY/);
    assert.match(logTail(ghLog, ghBefore), /dispatches/);
    assert.deepEqual(remoteLeftovers(home), { worktrees: 1, refs: "", runs: "" });
  } finally {
    writeFileSync(release, "");
    await exited;
  }
});

test("a Linux run never goes to another Mac, and the guards' opt-in doesn't keep a gpui-checks run here", { skip: !canLock && "needs lockf or flock" }, () => {
  const pickBefore = logSize(pickLog);
  const sshBefore = logSize(sshLog);
  const linux = spawnSync(runScript, ["--runner", "ubuntu", "--", "true"], {
    cwd: repo,
    env: env({ FAKE_POWER: "Battery Power", FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", AC_RUN_HOSTS: "mini9", FAKE_PICK: "mini9" }),
    encoding: "utf8",
    timeout: 60_000,
  });
  assert.equal(linux.status, 0, linux.stderr);
  assert.equal(logTail(pickLog, pickBefore), "");
  assert.equal(logTail(sshLog, sshBefore), "");
  const ghBefore = logSize(ghLog);
  const checks = spawnSync(runScript, ["--", "scripts/gpui-checks.sh", "--crates", "ardia-ui", "fmt", "clippy"], {
    cwd: repo,
    env: env({ FAKE_POWER: "Battery Power", FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", AC_RUN_HOSTS: "mini9", FAKE_PICK: "mini9", FAKE_SSH_DOWN: "mini9", ARDIA_AGENT_GUARDS: "1" }),
    encoding: "utf8",
    timeout: 60_000,
  });
  assert.equal(checks.status, 0, checks.stderr);
  assert.notEqual(logTail(pickLog, pickBefore), "", checks.stderr);
  assert.match(logTail(ghLog, ghBefore), /dispatches/);
});

function runWithPushWrapper(failCount, errorText) {
  const realGit = execFileSync("which", ["git"], { encoding: "utf8" }).trim();
  const wrapBin = mkdtempSync(join(scratch, "git-wrap-"));
  const pushLog = join(wrapBin, "pushes.log");
  writeFileSync(
    join(wrapBin, "git"),
    `#!/bin/bash
if [ "$1" = "push" ] && [[ " $* " != *" --delete "* ]]; then
  echo "$*" >> "${pushLog}"
  n=$(wc -l < "${pushLog}" | tr -d ' ')
  if [ "$n" -le "${failCount}" ]; then
    echo "${errorText}" >&2
    exit 1
  fi
fi
exec "${realGit}" "$@"
`,
  );
  chmodSync(join(wrapBin, "git"), 0o755);
  const ghBefore = existsSync(ghLog) ? readFileSync(ghLog, "utf8").length : 0;
  const result = spawnSync(runScript, ["--ci", "--", "true"], {
    cwd: repo,
    env: env({
      PATH: `${wrapBin}:${bin}:${process.env.PATH}`,
      FAKE_GH_SIGNED_IN: "1",
      FAKE_GH_CONCLUSION: "success",
    }),
    encoding: "utf8",
    timeout: 60_000,
  });
  const pushes = existsSync(pushLog) ? readFileSync(pushLog, "utf8").trim().split("\n").filter(Boolean).length : 0;
  const dispatched = (existsSync(ghLog) ? readFileSync(ghLog, "utf8").slice(ghBefore) : "").includes("dispatches");
  return { result, pushes, dispatched };
}

function nestedChecksRun(args, extra) {
  const toolchain = mkdtempSync(join(scratch, "toolchain-"));
  const cargoLog = join(toolchain, "cargo.log");
  writeFileSync(join(toolchain, "cargo"), `#!/bin/bash\necho "slot=\${AC_LOCKED_CARGO_SLOT:-none} here=\${GPUI_CHECKS_HERE:-} $*" >> "${cargoLog}"\n`);
  chmodSync(join(toolchain, "cargo"), 0o755);
  const hook = join(origin, "hooks", "pre-receive");
  const pushLog = join(toolchain, "pushes.log");
  writeFileSync(hook, `#!/bin/sh\ncat >> "${pushLog}"\n`);
  chmodSync(hook, 0o755);
  const ghBefore = logSize(ghLog);
  const sshBefore = logSize(sshLog);
  const pickBefore = logSize(pickLog);
  try {
    const base = env({ FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", AC_RUN_HOSTS: "mini9", FAKE_PICK: "mini9", ...extra });
    const result = spawnSync(runScript, args, { cwd: repo, env: { ...base, PATH: `${toolchain}:${base.PATH}` }, encoding: "utf8", timeout: 60_000 });
    return {
      result,
      cargo: existsSync(cargoLog) ? readFileSync(cargoLog, "utf8") : "",
      pushes: existsSync(pushLog) ? readFileSync(pushLog, "utf8") : "",
      gh: logTail(ghLog, ghBefore),
      ssh: logTail(sshLog, sshBefore),
      picked: logTail(pickLog, pickBefore),
    };
  } finally {
    rmSync(hook, { force: true });
  }
}

const lowDisk = { AC_RUN_MIN_FREE_GB: "1000000000" };
const onMac = process.platform === "darwin";

test("--local keeps a gpui-checks.sh run in its slot here when the disk is short, never pushing agent-check or asking CI or another Mac", { skip: (!canLock && "needs lockf or flock") || (!onMac && "gpui-checks.sh hands itself to scripts/agent/run only on a Mac") }, () => {
  for (const extra of [lowDisk, { ...lowDisk, FAKE_POWER: "Battery Power" }]) {
    const { result, cargo, pushes, gh, ssh, picked } = nestedChecksRun(["--check", "--local", "--", "scripts/gpui-checks.sh", "--crates", "ardia-ui", "fmt"], extra);
    assert.equal(result.status, 0, result.stderr);
    assert.match(cargo, /^slot=cargo-check-1 here=1 fmt --check /m, "fmt ran once, inside the check slot run --local took");
    assert.equal(cargo.trim().split("\n").length, 1);
    assert.doesNotMatch(result.stderr, /sending it to CI|trying mini9|GB free beside the checkout|on battery/);
    assert.equal(pushes, "", "nothing was pushed to origin");
    assert.doesNotMatch(gh, /dispatches/);
    assert.equal(ssh, "");
    assert.equal(picked, "");
  }
});

test("--local keeps a gpui-checks.sh run here even when GPUI_CHECKS_CI asks for CI", { skip: !canLock && "needs lockf or flock" }, () => {
  const { result, cargo, pushes, gh } = nestedChecksRun(["--check", "--local", "--", "scripts/gpui-checks.sh", "--crates", "ardia-ui", "fmt"], { ...lowDisk, GPUI_CHECKS_CI: "1" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(cargo, /^slot=cargo-check-1 here=1 fmt --check /m);
  assert.doesNotMatch(result.stderr, /sending it to CI/);
  assert.equal(pushes, "");
  assert.doesNotMatch(gh, /dispatches/);
});

test("waiting here because gh isn't signed in keeps the gpui-checks.sh run here instead of handing it to scripts/agent/run again", { skip: (!canLock && "needs lockf or flock") || (!onMac && "gpui-checks.sh hands itself to scripts/agent/run only on a Mac") }, () => {
  const { result, cargo, pushes, ssh } = nestedChecksRun(["--check", "--", "scripts/gpui-checks.sh", "--crates", "ardia-ui", "fmt"], { ...lowDisk, FAKE_GH_SIGNED_IN: "", AC_RUN_HOSTS: "" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(cargo, /^slot=cargo-check-1 here=1 fmt --check /m);
  assert.equal(result.stderr.match(/waiting for a slot here instead/g)?.length, 1, result.stderr);
  assert.equal(pushes, "");
  assert.equal(ssh, "");
});

test("without --local a gpui-checks.sh run on a short disk still goes to CI", { skip: !canLock && "needs lockf or flock" }, () => {
  const { result, cargo, pushes, gh } = nestedChecksRun(["--check", "--", "scripts/gpui-checks.sh", "--crates", "ardia-ui", "fmt"], { ...lowDisk, AC_RUN_HOSTS: "" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /GB free beside the checkout; sending it to CI/);
  assert.match(gh, /dispatches/);
  assert.match(pushes, /refs\/heads\/agent-check\//);
  assert.equal(cargo, "");
});

test("without --local GPUI_CHECKS_CI still sends a gpui-checks.sh run that found a free slot here to CI", { skip: !canLock && "needs lockf or flock" }, () => {
  const { result, cargo, pushes, gh } = nestedChecksRun(["--check", "--", "scripts/gpui-checks.sh", "--crates", "ardia-ui", "fmt"], { GPUI_CHECKS_CI: "1", AC_RUN_HOSTS: "" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /--ci; sending it to CI/);
  assert.match(gh, /dispatches/);
  assert.match(pushes, /refs\/heads\/agent-check\//);
  assert.equal(cargo, "");
});

test("agent-check push succeeds on the first try, retries once on a failure, and reports git's error after two failures", { skip: !canLock && "needs lockf or flock" }, () => {
  const firstTry = runWithPushWrapper(0, "fatal: unused");
  assert.equal(firstTry.result.status, 0, firstTry.result.stderr);
  assert.equal(firstTry.pushes, 1);
  assert.equal(firstTry.dispatched, true);

  const retrySuccess = runWithPushWrapper(1, "fatal: transient network hiccup");
  assert.equal(retrySuccess.result.status, 0, retrySuccess.result.stderr);
  assert.equal(retrySuccess.pushes, 2);
  assert.equal(retrySuccess.dispatched, true);

  const twoFailures = runWithPushWrapper(2, "fatal: remote hung up unexpectedly");
  assert.equal(twoFailures.result.status, 75, twoFailures.result.stderr);
  assert.equal(twoFailures.pushes, 2);
  assert.equal(twoFailures.dispatched, false);
  assert.match(twoFailures.result.stderr, /after two tries.*fatal: remote hung up unexpectedly/);
});

test("empty, multiline, whitespace, or flag-like --crates values are rejected by both gpui-checks.sh and agent/run", { skip: !canLock && "needs lockf or flock" }, () => {
  writeFileSync(join(repo, "crates", "ardia-ui", "src", "lib.rs"), "pub fn ui() {}\npub fn guard_check() {}\n");
  for (const args of [
    ["--crates", "", "clippy", "test"],
    ["--crates=", "clippy", "test"],
    ["--crates", " , ", "clippy", "test"],
    ["--crates", "none\nardia-app", "clippy", "test"],
    ["--crates=none\nardia-app", "clippy", "test"],
    ["--crates", "ardia-ui\r", "clippy", "test"],
    ["--crates", "no ne", "clippy", "test"],
    ["--crates", "none,ardia-ui", "clippy", "test"],
    ["--crates", "ardia-ui,", "clippy", "test"],
    ["--crates", "--bogus", "fmt", "clippy", "test"],
    ["--crates=--bogus", "fmt", "clippy", "test"],
  ]) {
    const direct = spawnSync(join(repo, "scripts", "gpui-checks.sh"), args, {
      cwd: repo,
      env: env({ GPUI_CHECKS_HERE: "1" }),
      encoding: "utf8",
      timeout: 30_000,
    });
    assert.equal(direct.status, 64, `${JSON.stringify(args)}: ${direct.stderr}`);
    assert.match(direct.stderr, /gpui-checks: (--crates|invalid crate name)/, JSON.stringify(args));

    const ghBefore = existsSync(ghLog) ? readFileSync(ghLog, "utf8").length : 0;
    const viaRun = spawnSync(runScript, ["--ci", "--", "scripts/gpui-checks.sh", ...args], {
      cwd: repo,
      env: env({ FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success" }),
      encoding: "utf8",
      timeout: 30_000,
    });
    assert.equal(viaRun.status, 64, `${JSON.stringify(args)}: ${viaRun.stderr}`);
    assert.match(viaRun.stderr, /--crates has an invalid crate list/, JSON.stringify(args));
    assert.equal((existsSync(ghLog) ? readFileSync(ghLog, "utf8").slice(ghBefore) : "").includes("dispatches"), false);
  }
});

test("--touched CI fallback fails loudly on invalid --print-touched output or failing git status", { skip: !canLock && "needs lockf or flock" }, () => {
  writeFileSync(join(repo, "crates", "ardia-ui", "src", "lib.rs"), "pub fn ui() {}\npub fn touched_guard() {}\n");
  const realChecks = readFileSync(join(repo, "scripts", "gpui-checks.sh"));
  try {
    for (const [label, body, expected] of [
      ["exits non-zero", "#!/bin/bash\nexit 65\n", /couldn't resolve --touched crates/],
      ["prints empty", "#!/bin/bash\nexit 0\n", /invalid crate list: ''/],
      ["prints multiline none+crate", "#!/bin/bash\nprintf 'none\\nardia-app\\n'\n", /invalid crate list:/],
      ["prints trailing blank line", "#!/bin/bash\nprintf 'none\\n\\n'\n", /invalid crate list:/],
      ["prints whitespace split no ne", "#!/bin/bash\nprintf 'no ne\\n'\n", /invalid crate list: 'no ne'/],
      ["prints flag token", "#!/bin/bash\nprintf -- '--bogus\\n'\n", /invalid crate list: '--bogus'/],
      ["prints none with dirty crates", "#!/bin/bash\necho none\n", /returned 'none' while crates\/ has local changes/],
    ]) {
      writeFileSync(join(repo, "scripts", "gpui-checks.sh"), body);
      chmodSync(join(repo, "scripts", "gpui-checks.sh"), 0o755);
      const ghBefore = existsSync(ghLog) ? readFileSync(ghLog, "utf8").length : 0;
      const result = spawnSync(runScript, ["--ci", "--", "scripts/gpui-checks.sh", "--touched", "fmt", "clippy", "test"], {
        cwd: repo,
        env: env({ FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success" }),
        encoding: "utf8",
        timeout: 30_000,
      });
      assert.equal(result.status, 1, `${label}: ${result.stderr}`);
      assert.match(result.stderr, expected, label);
      assert.equal((existsSync(ghLog) ? readFileSync(ghLog, "utf8").slice(ghBefore) : "").includes("dispatches"), false, `${label} must not dispatch CI`);
    }

    writeFileSync(join(repo, "scripts", "gpui-checks.sh"), "#!/bin/bash\necho none\n");
    chmodSync(join(repo, "scripts", "gpui-checks.sh"), 0o755);
    const realGit = execFileSync("which", ["git"], { encoding: "utf8" }).trim();
    const wrapBin = mkdtempSync(join(scratch, "git-status-fail-"));
    writeFileSync(
      join(wrapBin, "git"),
      `#!/bin/bash
if [[ " $* " == *" status --porcelain -- crates"* ]]; then
  echo "fatal: simulated git status failure" >&2
  exit 128
fi
exec "${realGit}" "$@"
`,
    );
    chmodSync(join(wrapBin, "git"), 0o755);
    const ghBefore = existsSync(ghLog) ? readFileSync(ghLog, "utf8").length : 0;
    const statusFail = spawnSync(runScript, ["--ci", "--", "scripts/gpui-checks.sh", "--touched", "fmt", "clippy", "test"], {
      cwd: repo,
      env: env({ PATH: `${wrapBin}:${bin}:${process.env.PATH}`, FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success" }),
      encoding: "utf8",
      timeout: 30_000,
    });
    assert.equal(statusFail.status, 1, statusFail.stderr);
    assert.match(statusFail.stderr, /couldn't check crates\/ status to verify --touched result 'none'/);
    assert.equal((existsSync(ghLog) ? readFileSync(ghLog, "utf8").slice(ghBefore) : "").includes("dispatches"), false);
  } finally {
    writeFileSync(join(repo, "scripts", "gpui-checks.sh"), realChecks);
    chmodSync(join(repo, "scripts", "gpui-checks.sh"), 0o755);
  }
});

function dispatchOf(args, extraEnv = {}) {
  const ghBefore = existsSync(ghLog) ? readFileSync(ghLog, "utf8").length : 0;
  const result = spawnSync(runScript, args, { cwd: repo, env: env({ FAKE_GH_SIGNED_IN: "1", FAKE_GH_CONCLUSION: "success", ...extraEnv }), encoding: "utf8", timeout: 60_000 });
  const dispatch = (existsSync(ghLog) ? readFileSync(ghLog, "utf8").slice(ghBefore) : "").split("\n").find((line) => line.includes("dispatches"));
  return { result, dispatch };
}

test("--runner ubuntu goes to CI even with a free slot here, and dispatches the ubuntu runner", { skip: !canLock && "needs lockf or flock" }, () => {
  const { result, dispatch } = dispatchOf(["--wait", "1", "--runner", "ubuntu", "--", "bash", "-c", "echo RAN_HERE"]);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /--runner ubuntu; sending it to CI/);
  assert.doesNotMatch(result.stdout, /RAN_HERE/, "a Mac slot never runs a Linux command");
  assert.ok(dispatch, "the Agent check workflow is dispatched");
  assert.match(dispatch, /inputs\[runner\]=ubuntu /);
});

test("--runner ubuntu refuses --local, which can't run Linux here", { skip: !canLock && "needs lockf or flock" }, () => {
  const { result, dispatch } = dispatchOf(["--local", "--runner", "ubuntu", "--", "echo", "RAN_HERE"]);
  assert.equal(result.status, 64, result.stderr);
  assert.match(result.stderr, /--runner ubuntu runs only on CI, so it can't take --local/);
  assert.doesNotMatch(result.stdout, /RAN_HERE/);
  assert.equal(dispatch, undefined);
});

test("--runner ubuntu without a gh sign-in stops with 75 instead of running on this Mac", { skip: !canLock && "needs lockf or flock" }, () => {
  const { result, dispatch } = dispatchOf(["--wait", "1", "--runner", "ubuntu", "--", "echo", "RAN_HERE"], { FAKE_GH_SIGNED_IN: "" });
  assert.equal(result.status, 75, result.stderr);
  assert.match(result.stderr, /gh isn't signed in here, so CI can't take it/);
  assert.doesNotMatch(result.stdout, /RAN_HERE/);
  assert.equal(dispatch, undefined);
});

test("--runner macos still runs in a free slot here", { skip: !canLock && "needs lockf or flock" }, () => {
  const { result, dispatch } = dispatchOf(["--wait", "1", "--runner", "macos", "--", "echo", "RAN_HERE"]);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /RAN_HERE/);
  assert.equal(dispatch, undefined);
});

for (const runner of ["windows", "windows-arm"]) {
  test(`--runner ${runner} goes to CI even with a free slot here, and dispatches that runner`, () => {
    const { result, dispatch } = dispatchOf(["--runner", runner, "--", "bash", "-c", "echo RAN_HERE"]);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stderr, new RegExp(`--runner ${runner}; sending it to CI`));
    assert.doesNotMatch(result.stdout, /RAN_HERE/, "a Mac slot never runs a Windows command");
    assert.ok(dispatch, "the Agent check workflow is dispatched");
    assert.match(dispatch, new RegExp(`inputs\\[runner\\]=${runner} `));
    assert.match(dispatch, /-f ref=main/);
  });

  test(`--runner ${runner} with --ci dispatches that runner`, () => {
    const { result, dispatch } = dispatchOf(["--ci", "--runner", runner, "--", "true"]);
    assert.equal(result.status, 0, result.stderr);
    assert.match(dispatch, new RegExp(`inputs\\[runner\\]=${runner} `));
  });

  test(`--runner ${runner} refuses --local, which can't run Windows here`, () => {
    const { result, dispatch } = dispatchOf(["--local", "--runner", runner, "--", "echo", "RAN_HERE"]);
    assert.equal(result.status, 64, result.stderr);
    assert.match(result.stderr, new RegExp(`--runner ${runner} runs only on CI, so it can't take --local`));
    assert.doesNotMatch(result.stdout, /RAN_HERE/);
    assert.equal(dispatch, undefined);
  });

  test(`--runner ${runner} without a gh sign-in stops with 75 instead of running on this Mac`, () => {
    const { result, dispatch } = dispatchOf(["--wait", "1", "--runner", runner, "--", "echo", "RAN_HERE"], { FAKE_GH_SIGNED_IN: "" });
    assert.equal(result.status, 75, result.stderr);
    assert.match(result.stderr, /gh isn't signed in here, so CI can't take it/);
    assert.doesNotMatch(result.stdout, /RAN_HERE/);
    assert.equal(dispatch, undefined);
  });
}

test("--runner keeps macos as the default and ubuntu as a choice", () => {
  const byDefault = dispatchOf(["--ci", "--", "true"]);
  assert.equal(byDefault.result.status, 0, byDefault.result.stderr);
  assert.match(byDefault.dispatch, /inputs\[runner\]=macos /);
  const ubuntu = dispatchOf(["--ci", "--runner", "ubuntu", "--", "true"]);
  assert.equal(ubuntu.result.status, 0, ubuntu.result.stderr);
  assert.match(ubuntu.dispatch, /inputs\[runner\]=ubuntu /);
});

test("an unknown --runner is refused before anything is pushed or dispatched", () => {
  for (const runner of ["win", "windows-x64", "Windows", "windows-latest", "windows-11-arm", ""]) {
    const { result, dispatch } = dispatchOf(["--ci", "--runner", runner, "--", "true"]);
    assert.equal(result.status, 64, `${JSON.stringify(runner)}: ${result.stderr}`);
    assert.match(result.stderr, /--runner is macos, ubuntu, windows or windows-arm/, JSON.stringify(runner));
    assert.equal(dispatch, undefined, JSON.stringify(runner));
  }
});

test("--help names every runner", () => {
  const result = spawnSync(runScript, ["--help"], { cwd: repo, env: env(), encoding: "utf8", timeout: 10_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /--runner macos\|ubuntu\|windows\|windows-arm/);
  assert.match(result.stdout, /windows-latest \(x64\) or windows-11-arm \(Arm64\)/);
  assert.match(result.stdout, /--artifact target\/captures -- bash -c/);
  assert.match(result.stdout, /GPUI_ATTACHED_CAPTURE_DIR="\$\(cygpath -w "\$PWD\/target\/captures"\)" scripts\/gpui-checks\.sh attached/);
});

const workflowText = readFileSync(join(here, "..", "..", ".github", "workflows", "agent-check.yml"), "utf8");
const workflowSteps = workflowText.split(/\n(?=      - )/);
const stepWith = (pattern) => {
  const found = workflowSteps.filter((step) => pattern.test(step));
  assert.equal(found.length, 1, `exactly one Agent check step matches ${pattern}`);
  return found[0];
};

test("the Agent check workflow offers exactly the runners scripts/agent/run accepts", () => {
  const options = workflowText.match(/^        options: \[([^\]]*)\]$/m)[1].split(",").map((name) => name.trim());
  const accepted = readFileSync(runScript, "utf8").match(/^  \*\) say "--runner is ([^"]+)"/m)[1].replace(" or ", ", ").split(", ");
  assert.deepEqual(options.toSorted(), accepted.toSorted());
  assert.deepEqual(options, ["macos", "ubuntu", "windows", "windows-arm"]);
});

test("the Agent check workflow runs each runner on the free GitHub runner gpui.yml saves that cache from", () => {
  const runsOn = workflowText.match(/^  run:\n(?:.*\n)*?    runs-on: (.+)$/m)[1];
  const pick = (runner) => {
    for (const [, name, label] of runsOn.matchAll(/inputs\.runner == '([a-z-]+)' && '([^']+)'/g)) if (name === runner) return label;
    return runsOn.match(/\|\| '([^']+)' \}\}$/)[1];
  };
  assert.equal(pick("windows"), "windows-latest");
  assert.equal(pick("windows-arm"), "windows-11-arm");
  assert.equal(pick("ubuntu"), "ubuntu-24.04");
  assert.equal(pick("macos"), "macos-26");
});

test("on Windows the Agent check workflow checks out committed line endings and runs everything under Git Bash", () => {
  assert.match(workflowText, /    defaults:\n      run:\n        shell: bash\n/);
  const lineEndings = stepWith(/core\.autocrlf false/);
  assert.match(lineEndings, /if: runner\.os == 'Windows'/);
  assert.ok(workflowText.indexOf(lineEndings) < workflowText.indexOf("ref: ${{ inputs.sha }}"), "autocrlf is off before the checkout");
  assert.match(stepWith(/^      - name: Run\n/), /exec bash -c "\$AGENT_COMMAND"/);
});

test("on Windows the Agent check workflow uses the MSVC toolchain, lld-link, and gpui.yml's Windows profile", () => {
  const toolchain = stepWith(/^      - name: Toolchain\n/);
  const hosts = workflowText.match(/^      AGENT_RUST_HOST: (.+)$/m)[1];
  assert.match(hosts, /inputs\.runner == 'windows' && 'x86_64-pc-windows-msvc'/);
  assert.match(hosts, /inputs\.runner == 'windows-arm' && 'aarch64-pc-windows-msvc'/);
  assert.match(hosts, /\|\| '' \}\}$/, "macOS and Ubuntu keep rustup's own host");
  assert.match(toolchain, /rustup set default-host "\$AGENT_RUST_HOST"/);
  assert.ok(toolchain.indexOf("rustup set default-host") < toolchain.indexOf("rustup.sh toolchain install"), "the host is pinned before the toolchain installs");
  assert.match(toolchain, /^ +RUSTUP_INIT_HOST="\$AGENT_RUST_HOST" \.agent-check-tools\/scripts\/ci\/rustup\.sh$/m, "a missing rustup is installed for the runner's own MSVC host, never sh.rustup.rs's windows-gnu guess");
  const helper = readFileSync(join(here, "..", "ci", "rustup.sh"), "utf8");
  assert.match(helper, /static\.rust-lang\.org\/rustup\/dist\/\$host\/rustup-init\$suffix/);
  assert.match(helper, /--default-host "\$host"/);
  assert.match(toolchain, /\[ "\$host" = "\$AGENT_RUST_HOST" \]/);
  assert.match(toolchain, /CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=lld-link/);
  assert.match(toolchain, /CARGO_TARGET_AARCH64_PC_WINDOWS_MSVC_LINKER=lld-link/);
  const gpui = readFileSync(join(here, "..", "..", ".github", "workflows", "gpui.yml"), "utf8");
  const windowsJob = gpui.match(/^  windows-build:\n(?:(?!^  [a-z-]+:\n).*\n)*/m)[0];
  for (const name of ["CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG"]) {
    const value = windowsJob.match(new RegExp(`${name}: "([^"]*)"`))[1];
    assert.match(toolchain, new RegExp(`echo "${name}=${value}"`), `${name} matches gpui.yml's Windows job, so its cache is reused`);
  }
  const optLevel = windowsJob.match(/CARGO_PROFILE_TEST_OPT_LEVEL: "([^"]*)"/)[1];
  const literalOptLevel = workflowText.match(/^      CARGO_PROFILE_TEST_OPT_LEVEL: "(\d)"$/m);
  const jobOptLevel = workflowText.match(/^      CARGO_PROFILE_TEST_OPT_LEVEL: \$\{\{ inputs\.runner == '(\w+)' && '(\d)' \|\| '(\d)' \}\}$/m);
  assert.ok(literalOptLevel || jobOptLevel, "the job env sets the test opt-level");
  for (const runner of ["windows", "windows-arm"]) {
    const value = literalOptLevel ? literalOptLevel[1] : runner === jobOptLevel[1] ? jobOptLevel[2] : jobOptLevel[3];
    assert.equal(value, optLevel, `${runner} starts at gpui.yml's Windows test opt-level, so the Toolchain step's package overrides see it`);
  }
  assert.doesNotMatch(toolchain, /CARGO_PROFILE_TEST_OPT_LEVEL=/, "a later-step opt-level would skip the package overrides gpui.yml's Windows job builds with");
  assert.match(stepWith(/Add-MpPreference/), /if: runner\.os == 'Windows'/);
});

test("windows skips dead Blacksmith cache restores and agent-check never writes a cache", () => {
  assert.doesNotMatch(workflowText, /id: windows-cache\b|gpui-windows-v4-rust-/, "GitHub-hosted agent-check skips Blacksmith-only Windows caches");
  assert.doesNotMatch(workflowText, /actions\/cache\/save@|rust-cache-save/, "the Agent check workflow never writes a cache");
  assert.match(stepWith(/steps\.cargo-cache\.outputs\.main/), /if: runner\.os != 'Windows'/, "the macOS and Linux cache restore stays off Windows");
  assert.match(stepWith(/xcode-cache-build\.sh/), /if: runner\.os == 'macOS'/);
});

test("on Windows the Agent check workflow restores source times with python and packs artifacts to a POSIX path", () => {
  assert.match(stepWith(/actions\/setup-python@/), /if: runner\.os == 'Windows'/);
  assert.match(stepWith(/gpui-cache-times\.py restore/), /if \[ "\$RUNNER_OS" = Windows \]; then python_cmd=python; fi/);
  const pack = stepWith(/^      - name: Pack the artifact\n/);
  assert.match(pack, /packed="\$\(cygpath -u "\$RUNNER_TEMP"\)\/artifact\.tgz"/);
  assert.doesNotMatch(pack, /tar -czf "\$RUNNER_TEMP/, "GNU tar reads D:\\a\\_temp as a remote host");
});

test("--host honours the caller's ARDIA_WARM_SEED=0 on the other Mac and seeds its slot target otherwise", { skip: (process.platform !== "darwin" && "APFS clones need macOS") || (!canLock && "needs lockf or flock") }, () => {
  const home = remoteMac("mini7");
  const warmRoot = join(scratch, "warm-for-mini7");
  mkdirSync(join(warmRoot, "test", "debug"), { recursive: true });
  writeFileSync(join(warmRoot, "test", "debug", "lib.rlib"), "warm");
  writeFileSync(join(warmRoot, "test", ".warm-main-sources.json"), "{}\n");
  writeFileSync(join(warmRoot, "test", ".warm-main-relocated.json"), "[]\n");
  writeFileSync(join(warmRoot, "test", ".warm-main.json"), JSON.stringify({ version: 1, profile: "test", sha: "c".repeat(40), startedAtMs: 1, builtAtMs: 2 }));
  const slotTarget = join(home, "ardia", "target", "agent-run-cargo-build-1");
  const optedOut = spawnSync(runScript, ["--host", "mini7", "--", "true"], { cwd: repo, env: env({ ARDIA_WARM_ROOT: warmRoot, ARDIA_WARM_SEED: "0" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(optedOut.status, 0, optedOut.stderr);
  assert.equal(existsSync(join(slotTarget, ".warm-main.json")), false, "ARDIA_WARM_SEED=0 reaches the other Mac");
  const seeded = spawnSync(runScript, ["--host", "mini7", "--", "true"], { cwd: repo, env: env({ ARDIA_WARM_ROOT: warmRoot, ARDIA_WARM_SEED: "1" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(seeded.status, 0, seeded.stderr);
  assert.equal(readFileSync(join(slotTarget, "debug", "lib.rlib"), "utf8"), "warm");
  rmSync(join(slotTarget, ".ardia-disposable"));
  const unseeded = spawnSync(runScript, ["--host", "mini7", "--", "true"], { cwd: repo, env: env({ ARDIA_WARM_ROOT: warmRoot, ARDIA_WARM_SEED: "0" }), encoding: "utf8", timeout: 60_000 });
  assert.equal(unseeded.status, 0, unseeded.stderr);
  assert.equal(existsSync(join(slotTarget, ".ardia-disposable")), true, "a run without seeding still counts as use");
});

test("--host marks a folder that its build made from nothing as disposable, and keeps the build's exit status", { skip: !canLock && "needs lockf or flock" }, () => {
  const target = join(remoteMac("mini-cold"), "ardia", "target", "agent-run-cargo-build-1");
  for (const status of [0, 3]) {
    rmSync(target, { recursive: true, force: true });
    const cold = spawnSync(runScript, ["--host", "mini-cold", "--", "bash", "-c", `mkdir -p "$CARGO_TARGET_DIR/debug"; exit ${status}`], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
    assert.equal(cold.status, status, cold.stderr);
    const { dev, ino } = statSync(target);
    assert.equal(readFileSync(join(target, ".ardia-disposable"), "utf8"), `${target}\n${dev}:${ino}\n`);
  }
});

const toolHomes = { CARGO_HOME: process.env.CARGO_HOME ?? join(homedir(), ".cargo"), RUSTUP_HOME: process.env.RUSTUP_HOME ?? join(homedir(), ".rustup") };
const toolPath = `${process.env.PATH}:${join(toolHomes.CARGO_HOME, "bin")}:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin`;
const hasCargo = spawnSync("cargo", ["--version"], { cwd: scratch, env: { ...process.env, ...toolHomes, PATH: toolPath } }).status === 0;
const cargoRequired = Boolean(process.env.CI) && process.platform === "darwin";

function writeSharedCrates(tree, library, program) {
  const crates = join(repo, "shared-crates");
  for (const name of ["library", "program"]) mkdirSync(join(crates, name, "src"), { recursive: true });
  writeFileSync(join(crates, "Cargo.toml"), '[workspace]\nresolver = "2"\nmembers = ["library", "program"]\n');
  writeFileSync(join(crates, "library", "Cargo.toml"), '[package]\nname = "library"\nversion = "0.1.0"\nedition = "2021"\n');
  writeFileSync(join(crates, "program", "Cargo.toml"), '[package]\nname = "program"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nlibrary = { path = "../library" }\n');
  writeFileSync(join(crates, "library", "src", "lib.rs"), library);
  writeFileSync(join(crates, "program", "src", "main.rs"), program);
  writeFileSync(join(crates, "tree.txt"), tree);
}

function startRemoteCargo(host, command) {
  const child = spawn(runScript, ["--host", host, "--wait", "120", "--", "bash", "-c", command], { cwd: repo, env: env({ ...toolHomes, PATH: `${bin}:${toolPath}` }), stdio: ["ignore", "pipe", "pipe"] });
  const run = { stdout: "", stderr: "" };
  child.stdout.on("data", (chunk) => (run.stdout += chunk));
  child.stderr.on("data", (chunk) => (run.stderr += chunk));
  run.exited = new Promise((resolve) => child.once("close", resolve));
  return run;
}

async function until(ready, what) {
  const deadline = Date.now() + 30_000;
  while (!ready() && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 20));
  assert.ok(ready(), `timed out waiting for ${what()}`);
}

for (const [host, built, danger] of [
  ["mini-stale-pass", "program", "stale pass"],
  ["mini-false-failure", "library", "false failure"],
]) {
  test(`--host builds its own tree after another run built a different one in the slot folder: no ${danger}`, { skip: !canLock ? "needs lockf or flock" : !hasCargo && !cargoRequired && "needs cargo" }, async () => {
    const home = remoteMac(host);
    const runs = join(home, ".cache", "ardia-agent-run");
    const gate = join(scratch, `${host}-gate`);
    const checkedOut = (tree) => existsSync(runs) && readdirSync(runs).some((name) => existsSync(join(runs, name, "job")) && readFileSync(join(runs, name, "tree", "shared-crates", "tree.txt"), "utf8") === tree);
    try {
      writeSharedCrates("A", "pub fn shared() {}\n", 'fn main() { library::shared(); println!("program from tree A"); }\n');
      const first = startRemoteCargo(host, `echo HOLDING; for _ in $(seq 1 1200); do [ -e "${gate}" ] && break; sleep 0.05; done; cargo build --offline --manifest-path shared-crates/Cargo.toml -p ${built}`);
      await until(() => first.stdout.includes("HOLDING"), () => `tree A to hold the slot: ${first.stderr}`);
      writeSharedCrates("B", 'pub fn shared() {}\npub fn added() -> &\'static str { "program from tree B" }\n', 'fn main() { library::shared(); println!("{}", library::added()); }\n');
      const second = startRemoteCargo(host, "cargo run --offline --manifest-path shared-crates/Cargo.toml -p program");
      await until(() => checkedOut("B"), () => `tree B's checkout: ${second.stderr}`);
      writeFileSync(gate, "");
      assert.equal(await first.exited, 0, first.stderr);
      assert.equal(await second.exited, 0, second.stderr);
      assert.match(second.stdout, /^program from tree B$/m, "the function only tree B has was built and called");
      assert.doesNotMatch(second.stdout, /tree A/);
    } finally {
      writeFileSync(gate, "");
      rmSync(join(repo, "shared-crates"), { recursive: true, force: true });
    }
  });
}

test("--host stops instead of building when it can't mark its sources as new", { skip: !canLock && "needs lockf or flock" }, () => {
  remoteMac("mini-no-touch");
  const broken = join(scratch, "broken-touch");
  mkdirSync(broken);
  writeFileSync(join(broken, "touch"), '#!/bin/sh\n[ "$1" = -h ] && exit 1\nexec /usr/bin/touch "$@"\n');
  chmodSync(join(broken, "touch"), 0o755);
  mkdirSync(join(remotes, "mini-no-touch", ".cargo"), { recursive: true });
  symlinkSync(broken, join(remotes, "mini-no-touch", ".cargo", "bin"));
  const result = spawnSync(runScript, ["--host", "mini-no-touch", "--", "echo", "BUILT"], { cwd: repo, env: env(), encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 70, result.stderr);
  assert.match(result.stderr, /couldn't mark this checkout's sources as new/);
  assert.doesNotMatch(result.stdout, /BUILT/);
});
