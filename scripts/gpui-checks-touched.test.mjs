import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, chmodSync, closeSync, constants, copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

process.env.GIT_CONFIG_GLOBAL = "/dev/null";
process.env.GIT_CONFIG_NOSYSTEM = "1";

const scripts = dirname(fileURLToPath(import.meta.url));
const root = realpathSync(mkdtempSync(join(tmpdir(), "gpui-checks-touched-")));
test.after(() => rmSync(root, { recursive: true, force: true }));

const author = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgSign=false", "-c", "tag.gpgSign=false"];
const fakeBin = join(root, "bin");
mkdirSync(fakeBin);
writeFileSync(join(fakeBin, "cargo"), '#!/bin/sh\necho "cargo $*" >> "${FAKE_CARGO_LOG:-/dev/null}"\n[ -z "$FAKE_CARGO_FAILS" ]\n');
chmodSync(join(fakeBin, "cargo"), 0o755);
let fixtures = 0;

function quietEnv(extra = {}) {
  const env = { ...process.env, GPUI_CHECKS_RUNTIME_SHADERS: "0", ...extra };
  for (const name of ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "CI"]) if (!(name in extra)) delete env[name];
  return env;
}

const gitResult = (directory, args) => spawnSync("git", ["-C", directory, ...author, ...args], { encoding: "utf8", env: quietEnv() });

function rustGit(directory, ...args) {
  const result = gitResult(directory, args);
  assert.equal(result.status, 0, `git ${args.join(" ")}: ${result.stderr}`);
  return result.stdout.trim();
}

function write(directory, path, text) {
  mkdirSync(dirname(join(directory, path)), { recursive: true });
  writeFileSync(join(directory, path), text);
}

function commitFile(directory, path, text) {
  mkdirSync(dirname(join(directory, path)), { recursive: true });
  appendFileSync(join(directory, path), text);
  rustGit(directory, "add", path);
  rustGit(directory, "commit", "-q", "-m", path);
}

function rustFixture() {
  const base = join(root, `repo-${++fixtures}`);
  const tree = join(base, "tree");
  const origin = join(base, "origin.git");
  for (const path of ["gpui-checks.sh", "lib/current-copy.sh", "lib/runtime-shaders.sh", "agent/deadline"]) {
    mkdirSync(dirname(join(tree, "scripts", path)), { recursive: true });
    copyFileSync(join(scripts, path), join(tree, "scripts", path));
  }
  write(tree, "Cargo.toml", "[workspace]\n");
  for (const crate of ["ardia-ui", "ardia-state"]) {
    write(tree, `crates/${crate}/Cargo.toml`, "[package]\n");
    write(tree, `crates/${crate}/src/lib.rs`, `pub fn ${crate.replace("-", "_")}() {}\n`);
  }
  execFileSync("git", ["init", "-q", "--bare", "-b", "main", origin], { env: quietEnv() });
  rustGit(tree, "init", "-q", "-b", "main");
  rustGit(tree, "add", ".");
  rustGit(tree, "commit", "-q", "-m", "init");
  rustGit(tree, "remote", "add", "origin", origin);
  rustGit(tree, "push", "-q", "-u", "origin", "main");
  rustGit(tree, "switch", "-q", "-c", "topic");
  return { base, tree, origin };
}

function checks(directory, args, { failing = false, log } = {}) {
  const extra = { PATH: `${fakeBin}:${process.env.PATH}`, GPUI_CHECKS_HERE: "1" };
  if (failing) extra.FAKE_CARGO_FAILS = "1";
  if (log) extra.FAKE_CARGO_LOG = log;
  return spawnSync(join(directory, "scripts", "gpui-checks.sh"), args, { cwd: directory, encoding: "utf8", env: quietEnv(extra) });
}

function passingChecks(directory, args = ["--touched", "fmt", "clippy", "test"]) {
  const result = checks(directory, args);
  assert.equal(result.status, 0, result.stderr);
  return result;
}

function scopeOf(directory) {
  const result = checks(directory, ["--print-scope"]);
  assert.equal(result.status, 0, result.stderr);
  const [base, crates] = result.stdout.trim().split("\n");
  return { base, crates: crates.split(",").sort(), said: result.stderr };
}

const markerOf = (directory) => join(rustGit(directory, "rev-parse", "--path-format=absolute", "--git-dir"), "gpui-checks-ok");

function fixtureWithNewerChecksOnMain() {
  const fixture = rustFixture();
  const { base, tree } = fixture;
  const old = join(base, "old");
  rustGit(tree, "worktree", "add", "-q", "-b", "old-branch", old, "origin/main");
  rustGit(tree, "switch", "-q", "main");
  appendFileSync(join(tree, "scripts", "gpui-checks.sh"), ":\n");
  rustGit(tree, "commit", "-q", "-am", "newer gpui-checks");
  rustGit(tree, "push", "-q", "origin", "main");
  rustGit(tree, "switch", "-q", "topic");
  rustGit(tree, "merge", "-q", "--no-edit", "main");
  return { ...fixture, old };
}

test("a stacked branch tests only its own crates, and says when it can't find its base", () => {
  const { tree } = rustFixture();
  rustGit(tree, "switch", "-q", "-c", "stack-base");
  commitFile(tree, "crates/ardia-state/src/lib.rs", "pub fn base_change() {}\n");
  rustGit(tree, "push", "-q", "origin", "stack-base");
  rustGit(tree, "switch", "-q", "-c", "layer");
  commitFile(tree, "crates/ardia-ui/src/lib.rs", "pub fn layer_change() {}\n");
  const main = rustGit(tree, "rev-parse", "origin/main");
  const unstacked = scopeOf(tree);
  assert.equal(unstacked.base, main);
  assert.deepEqual(unstacked.crates, ["ardia-state", "ardia-ui"]);

  rustGit(tree, "config", "branch.layer.ardiaBase", "stack-base");
  const stacked = scopeOf(tree);
  assert.equal(stacked.base, rustGit(tree, "rev-parse", "stack-base"));
  assert.deepEqual(stacked.crates, ["ardia-ui"]);
  assert.match(stacked.said, /measuring against origin\/stack-base at [0-9a-f]{10}/);
  rustGit(tree, "tag", "layer");
  assert.deepEqual(scopeOf(tree), stacked);

  rustGit(tree, "config", "branch.layer.ardiaBase", "gone");
  const missing = scopeOf(tree);
  assert.equal(missing.base, main);
  assert.deepEqual(missing.crates, ["ardia-state", "ardia-ui"]);
  assert.match(missing.said, /measuring against origin\/main: branch\.layer\.ardiaBase names gone, but origin\/gone isn't here/);
});

test("gpui-checks.sh refuses an unknown step before it runs any step", () => {
  const { tree } = rustFixture();
  commitFile(tree, "crates/ardia-ui/src/lib.rs", "pub fn unknown_step() {}\n");
  const log = join(tree, "cargo.log");
  for (const args of [["schema"], ["--touched", "fmt", "clippy", "test", "schema"], ["--crates", "ardia-ui", "fmt", "bogus"], ["fmt", "--touched"]]) {
    const result = checks(tree, args, { log });
    assert.equal(result.status, 64, args.join(" "));
    assert.match(result.stderr, /gpui-checks: no step '[^']+' \(fmt lint check clippy test bundle attached dialogs apphost\); nothing ran/, args.join(" "));
    assert.doesNotMatch(result.stdout, /==> /, args.join(" "));
    assert.equal(existsSync(log), false, args.join(" "));
  }
});

test("touched Clippy scopes the pre-push check while workspace Clippy covers all crates", () => {
  const { tree } = rustFixture();
  commitFile(tree, "crates/ardia-ui/src/lib.rs", "pub fn more() {}\n");
  const log = join(tree, "cargo.log");
  assert.equal(checks(tree, ["--touched", "clippy"], { log }).status, 0);
  assert.match(readFileSync(log, "utf8"), /^cargo clippy --locked --no-deps -p ardia-ui --all-targets --/m);
  assert.equal(checks(tree, ["clippy"], { log }).status, 0);
  assert.match(readFileSync(log, "utf8"), /cargo clippy .* -p ardia-state .* -p ardia-ui /);
});

test("a test lane stopped mid-selection starts no further selection and leaves none running", () => {
  const { base, tree } = rustFixture();
  const lane = join(base, "lane");
  const bin = join(lane, "bin");
  mkdirSync(bin, { recursive: true });
  for (const fifo of ["gap", "next", "never"]) execFileSync("mkfifo", [join(lane, fifo)]);
  writeFileSync(join(bin, "cargo"), `#!/bin/sh
case "$*" in
  *"--skip race_lab::"*)
    echo $$ >> "$LANE/pids"
    ps -o ppid= -p "$PPID" | tr -d ' ' > "$LANE/lane"
    kill -TERM "$(cat "$LANE/main.pid")"
    read gap < "$LANE/gap" ;;
  *--bins*)
    echo $$ >> "$LANE/pids"
    echo up > "$LANE/next"
    read never < "$LANE/never" ;;
esac
exit 0
`);
  writeFileSync(join(bin, "pgrep"), `#!/bin/sh
echo $$ >> "$LANE/helpers"
found=$("$REAL_PGREP" "$@")
if [ "$2" = "$(cat "$LANE/lane" 2>/dev/null)" ]; then echo go > "$LANE/gap"; read up < "$LANE/next"; fi
[ -z "$found" ] || echo "$found"
`);
  chmodSync(join(bin, "cargo"), 0o755);
  chmodSync(join(bin, "pgrep"), 0o755);
  const realPgrep = execFileSync("sh", ["-c", "command -v pgrep"], { encoding: "utf8" }).trim();
  const env = quietEnv({ PATH: `${bin}:${process.env.PATH}`, GPUI_CHECKS_HERE: "1", LANE: lane, REAL_PGREP: realPgrep });
  const alive = (pid) => {
    try {
      process.kill(pid, 0);
      return true;
    } catch {
      return false;
    }
  };
  const started = () => (existsSync(join(lane, "pids")) ? readFileSync(join(lane, "pids"), "utf8").split("\n").filter(Boolean).map(Number) : []);
  try {
    const result = spawnSync("bash", ["-c", 'echo $$ > "$LANE/main.pid"; exec "$0" --crates ardia-ui test', join(tree, "scripts", "gpui-checks.sh")], { cwd: tree, encoding: "utf8", env, timeout: 60000, killSignal: "SIGKILL" });
    assert.equal(result.status, 143, result.stderr);
    assert.deepEqual(started().filter(alive), [], "a selection the lane started while it was being stopped is still running");
  } finally {
    const helpers = existsSync(join(lane, "helpers")) ? readFileSync(join(lane, "helpers"), "utf8").split("\n").filter(Boolean).map(Number) : [];
    for (const pid of [...started(), ...helpers].filter(alive)) process.kill(pid, "SIGKILL");
    for (const fifo of ["gap", "next", "never"]) closeSync(openSync(join(lane, fifo), constants.O_RDWR | constants.O_NONBLOCK));
  }
});

test("a manifest change among thousands of crate changes still tests every crate", () => {
  const { tree } = rustFixture();
  for (let index = 0; index < 3000; index += 1) {
    write(tree, `crates/ardia-ui/src/generated_${index}.rs`, `pub fn generated_${index}() {}\n`);
  }
  write(tree, "Cargo.lock", "# lock\n");
  rustGit(tree, "add", "-A");
  rustGit(tree, "commit", "-q", "-m", "many");
  assert.deepEqual(scopeOf(tree).crates, ["all"]);
});

test("a failing run removes the record", () => {
  const { tree } = rustFixture();
  commitFile(tree, "crates/ardia-ui/src/lib.rs", "pub fn more() {}\n");
  passingChecks(tree);
  assert.notEqual(checks(tree, ["--touched", "fmt", "clippy", "test"], { failing: true }).status, 0);
  assert.equal(existsSync(markerOf(tree)), false);
});

test("--record runs fmt and the touched crates' tests after a per-crate clippy", () => {
  const { base, tree } = rustFixture();
  commitFile(tree, "crates/ardia-ui/src/lib.rs", "pub fn more() {}\n");
  const log = join(base, "record.log");
  const result = checks(tree, ["--record"], { log });
  assert.equal(result.status, 0, result.stderr);
  const ran = readFileSync(log, "utf8");
  assert.match(ran, /cargo fmt --check/);
  assert.match(ran, /cargo test --locked --no-run -p ardia-ui\n/);
  for (const selection of ["--lib race_lab::", "--lib -- --skip race_lab::", "--bins", "--doc"]) {
    assert.match(ran, new RegExp(`cargo test --locked --no-fail-fast -p ardia-ui ${selection}\\n`), `the touched crate's ${selection} tests run`);
  }
  assert.doesNotMatch(ran, /cargo clippy/);
  assert.ok(existsSync(markerOf(tree)));
});

test("an old copy refuses to run by itself, outside CI", () => {
  const { tree, old } = fixtureWithNewerChecksOnMain();
  const run = (directory, extra = {}) =>
    spawnSync(join(directory, "scripts", "gpui-checks.sh"), ["--inputs"], { cwd: directory, encoding: "utf8", env: quietEnv(extra) });
  const refused = run(old);
  assert.equal(refused.status, 65);
  assert.match(refused.stderr, /scripts\/gpui-checks\.sh: this is an old copy; origin\/main has a newer one/);
  assert.equal(run(old, { CI: "true" }).status, 0);
  assert.equal(run(tree).status, 0);
});

test("an old copy is still recognised when a merge took another branch's version of the script", () => {
  const fixture = rustFixture();
  const { base, tree } = fixture;
  const initial = rustGit(tree, "rev-parse", "HEAD");
  rustGit(tree, "switch", "-q", "main");
  appendFileSync(join(tree, "scripts", "gpui-checks.sh"), ":\n");
  rustGit(tree, "commit", "-q", "-am", "version B on main");
  const onB = join(base, "on-b");
  rustGit(tree, "worktree", "add", "-q", "--detach", onB, "HEAD");
  rustGit(tree, "switch", "-q", "-c", "side", initial);
  appendFileSync(join(tree, "scripts", "gpui-checks.sh"), "true\n");
  rustGit(tree, "commit", "-q", "-am", "version C on a side branch");
  rustGit(tree, "switch", "-q", "main");
  gitResult(tree, ["merge", "-q", "--no-edit", "side"]);
  rustGit(tree, "checkout", "side", "--", "scripts/gpui-checks.sh");
  rustGit(tree, "commit", "-q", "-am", "merge side, keeping C");
  rustGit(tree, "push", "-q", "origin", "main");
  const refused = spawnSync(join(onB, "scripts", "gpui-checks.sh"), ["--inputs"], { cwd: onB, encoding: "utf8", env: quietEnv() });
  assert.equal(refused.status, 65, refused.stderr);
});

test("an old copy is recognised when its version only ever existed as a merge resolution", () => {
  const fixture = rustFixture();
  const { base, tree } = fixture;
  const initial = rustGit(tree, "rev-parse", "HEAD");
  rustGit(tree, "switch", "-q", "main");
  appendFileSync(join(tree, "scripts", "gpui-checks.sh"), ":\n");
  rustGit(tree, "commit", "-q", "-am", "version B on main");
  rustGit(tree, "switch", "-q", "-c", "side", initial);
  appendFileSync(join(tree, "scripts", "gpui-checks.sh"), "true\n");
  rustGit(tree, "commit", "-q", "-am", "version C on a side branch");
  rustGit(tree, "switch", "-q", "main");
  gitResult(tree, ["merge", "-q", "--no-edit", "side"]);
  appendFileSync(join(tree, "scripts", "gpui-checks.sh"), "true\n");
  writeFileSync(join(tree, "scripts", "gpui-checks.sh"), readFileSync(join(tree, "scripts", "gpui-checks.sh"), "utf8").replace(/^(<<<<<<<|=======|>>>>>>>).*\n/gm, ""));
  rustGit(tree, "commit", "-q", "-am", "merge side with a resolution of its own");
  const onResolution = join(base, "on-resolution");
  rustGit(tree, "worktree", "add", "-q", "--detach", onResolution, "HEAD");
  rustGit(tree, "switch", "-q", "-c", "replacement", initial);
  appendFileSync(join(tree, "scripts", "gpui-checks.sh"), "false || true\n");
  rustGit(tree, "commit", "-q", "-am", "version F on another branch");
  rustGit(tree, "switch", "-q", "main");
  gitResult(tree, ["merge", "-q", "--no-edit", "replacement"]);
  rustGit(tree, "checkout", "replacement", "--", "scripts/gpui-checks.sh");
  rustGit(tree, "commit", "-q", "-am", "merge the replacement, keeping F");
  rustGit(tree, "push", "-q", "origin", "main");
  const refused = spawnSync(join(onResolution, "scripts", "gpui-checks.sh"), ["--inputs"], { cwd: onResolution, encoding: "utf8", env: quietEnv() });
  assert.equal(refused.status, 65, refused.stderr);
});
