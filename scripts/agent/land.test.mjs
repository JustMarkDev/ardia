import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const here = dirname(fileURLToPath(import.meta.url));
const land = join(here, "land");
const appTokenScript = join(here, "gh-app-token");
const scratch = mkdtempSync(join(tmpdir(), "land-test-"));
test.after(() => rmSync(scratch, { recursive: true, force: true }));

const NOW = Date.parse("2026-11-30T20:00:00Z") / 1000;
let counter = 0;

function entry(overrides = {}) {
  return { number: 7, title: "Fix it", head: "a".repeat(40), base: "main", gate: "success", gateReasons: [], threads: 0, mergeable: "MERGEABLE", autoMerge: true, stalled: [], ...overrides };
}

const MUTATION_OK = '{"data":{"enablePullRequestAutoMerge":{"pullRequest":{"autoMergeRequest":{"enabledAt":"now"}}}}}';

function ghScript({ mutation = MUTATION_OK, view = "{}", label = "ok" }) {
  return [
    'case "$*" in',
    `  *"/labels"*) [ "${label}" = ok ] && echo '[{"name":"land"}]' || { echo '${label}' >&2; exit 1; } ;;`,
    `  *enablePullRequestAutoMerge*) echo '${mutation}' ;;`,
    `  *"pullRequest(number"*) echo '{"data":{"repository":{"pullRequest":{"id":"PR_7"}}}}' ;;`,
    `  "pr view"*) echo '${view}' ;;`,
    "  *) exit 9 ;;",
    "esac",
  ].join("\n");
}

function setup({ prs = [entry()], generatedAt = "2026-11-30T19:58:00Z", gh = ghScript({}) } = {}) {
  counter += 1;
  const dir = join(scratch, String(counter));
  spawnSync("mkdir", ["-p", join(dir, "bin")]);
  const board = join(dir, "board.json");
  writeFileSync(board, JSON.stringify({ version: 1, generatedAt, defaultBranch: "main", prs }));
  const fake = join(dir, "bin", "gh");
  writeFileSync(fake, `#!/bin/bash\necho "$@" >> "${join(dir, "gh.log")}"\n${gh}\n`);
  chmodSync(fake, 0o755);
  return { dir, board, env: { ...process.env, PATH: `${join(dir, "bin")}:${process.env.PATH}`, LAND_BOARD_FILE: board, LAND_NOW: String(NOW), LAND_FETCH_EVERY: "0.05" } };
}

function run(args, env) {
  const result = spawnSync(land, args, { env, encoding: "utf8", timeout: 20000 });
  return { status: result.status, out: result.stdout + result.stderr };
}

test("land queues squash auto-merge through GitHub's own mutation, never gh pr merge, and prints the board's view", () => {
  const { dir, env } = setup();
  const result = run(["7"], env);
  assert.equal(result.status, 0, result.out);
  const log = spawnSync("cat", [join(dir, "gh.log")], { encoding: "utf8" }).stdout;
  assert.match(log, /enablePullRequestAutoMerge\(input: \{ pullRequestId: \$id, mergeMethod: SQUASH \}\)/);
  assert.match(log, /id=PR_7/);
  assert.doesNotMatch(log, /pr merge/);
  assert.match(result.out, /gate success {2}auto-merge on/);
});

test("a PR GitHub would merge on the spot isn't merged, and land says it needs a hand", () => {
  const { env } = setup({ gh: ghScript({ mutation: '{"errors":[{"message":"Pull request Pull request is in clean status"}]}' }) });
  const result = run(["7"], env);
  assert.equal(result.status, 3, result.out);
  assert.match(result.out, /Nothing was merged/);
});

test("a repository that merges by hand takes the label, waits on a pending gate and says to merge a green PR by hand", () => {
  const mutation = '{"errors":[{"message":"Auto merge is not allowed for this repository"}]}';
  const pending = setup({ prs: [entry({ gate: "pending", autoMerge: false, gateReasons: ["Running: Mac / build"], stalled: ["Still waiting: Running: Mac / build"] })], gh: ghScript({ mutation }) });
  const waiting = run(["7"], pending.env);
  assert.equal(waiting.status, 0, waiting.out);
  assert.match(waiting.out, /merges by hand/);
  const green = setup({ prs: [entry({ autoMerge: false })], gh: ghScript({ mutation }) });
  const ready = run(["7"], green.env);
  assert.equal(ready.status, 3, ready.out);
  assert.match(ready.out, /merge it by hand with gh pr merge 7 --squash --match-head-commit [0-9a-f]{40}\b/);
  const log = spawnSync("cat", [join(green.dir, "gh.log")], { encoding: "utf8" }).stdout;
  assert.doesNotMatch(log, /pr merge/);
});

test("status reads only the board and names what needs the agent", () => {
  const { dir, env } = setup({ prs: [entry({ gate: "failure", gateReasons: ["Failed: GPUI / GPUI crates"], threads: 2, mergeable: "CONFLICTING" })] });
  const result = run(["--status", "7"], env);
  assert.equal(result.status, 3);
  assert.match(result.out, /gate: Failed: GPUI \/ GPUI crates/);
  assert.match(result.out, /needs you: conflicts with main/);
  assert.match(result.out, /needs you: 2 unresolved review thread/);
  assert.equal(spawnSync("test", ["-e", join(dir, "gh.log")]).status, 1, "status never calls gh");
});

test("a stale board is refused rather than trusted", () => {
  const { env } = setup({ generatedAt: "2026-11-30T19:00:00Z" });
  const result = run(["--status", "7"], env);
  assert.equal(result.status, 2);
  assert.match(result.out, /60 min old/);
});

test("watch returns at once when the PR needs the agent", () => {
  const { env } = setup({ prs: [entry({ base: "stack/a" })] });
  const result = run(["--watch", "7", "--deadline", "5"], env);
  assert.equal(result.status, 3);
  assert.match(result.out, /based on stack\/a, not main/);
});

test("watch ends when the PR leaves the board merged, asking GitHub once", () => {
  const { dir, env } = setup({ prs: [], gh: ghScript({ view: '{"state":"MERGED","mergeCommit":{"oid":"bbbbbbbbbbbb"},"headRefOid":"aaaa"}' }) });
  const result = run(["--watch", "7", "--deadline", "5"], env);
  assert.equal(result.status, 0, result.out);
  assert.match(result.out, /#7 landed \(bbbbbbbbb\)/);
  assert.equal(spawnSync("wc", ["-l", join(dir, "gh.log")], { encoding: "utf8" }).stdout.trim().split(/\s+/)[0], "1");
});

test("watch reports a PR closed without landing", () => {
  const { env } = setup({ prs: [], gh: ghScript({ view: '{"state":"CLOSED","mergeCommit":null}' }) });
  assert.equal(run(["--watch", "7", "--deadline", "5"], env).status, 4);
});

test("watch waits for the head it was given and stops at its deadline", () => {
  const { env } = setup({ prs: [entry({ gate: "pending", gateReasons: ["Running: Mac / build"] })] });
  const started = Date.now();
  const result = run(["--watch", "7", "--head", "cccc", "--deadline", "0.3"], env);
  assert.equal(result.status, 124);
  assert.match(result.out, /waiting for cccc/);
  assert.ok(Date.now() - started < 5000);
});

test("a pending gate alone doesn't need the agent", () => {
  const { env } = setup({ prs: [entry({ gate: "pending", gateReasons: ["Running: Mac / build"], stalled: ["Still waiting: Running: Mac / build"] })] });
  assert.equal(run(["--status", "7"], env).status, 0);
});

test("the board view lists what's stuck and what's green without auto-merge", () => {
  const { env } = setup({ prs: [entry({ number: 1 }), entry({ number: 2, autoMerge: false }), entry({ number: 3, threads: 1 })] });
  const result = run(["--board", "--json"], env);
  assert.equal(result.status, 0);
  assert.deepEqual(JSON.parse(result.out).map((item) => item.number), [2, 3]);
});

test("help prints the header", () => {
  const result = run(["--help"], process.env);
  assert.equal(result.status, 0);
  assert.match(result.out, /Land a pull request/);
});

test("gh-app-token exits 2 with a pointer when the App isn't set up", () => {
  const result = spawnSync(appTokenScript, [], { env: { ...process.env, LAND_APP_ID_FILE: join(scratch, "none"), LAND_TOKEN_CACHE: join(scratch, "tc") }, encoding: "utf8" });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /#5613/);
});

test("gh-app-token serves a cached token for the same App, repository and permissions only, until close to its expiry", () => {
  const cache = join(scratch, "cached");
  spawnSync("mkdir", ["-p", cache]);
  const idFile = join(scratch, "app-id");
  writeFileSync(idFile, "12345\n");
  const scope = (permissions) => spawnSync("bash", ["-c", `printf '%s|%s|%s' 12345 ardia-browser/ardia '${permissions}' | shasum -a 256 | cut -c1-16`], { encoding: "utf8" }).stdout.trim();
  writeFileSync(join(cache, `token-${scope("")}`), `${Math.floor(Date.now() / 1000) + 3000}\nghs_cached\n`);
  const env = { ...process.env, LAND_APP_ID_FILE: idFile, LAND_TOKEN_CACHE: cache, PATH: `${join(scratch, "nosecurity")}:${process.env.PATH}` };
  spawnSync("mkdir", ["-p", join(scratch, "nosecurity")]);
  writeFileSync(join(scratch, "nosecurity", "security"), "#!/bin/bash\nexit 44\n");
  chmodSync(join(scratch, "nosecurity", "security"), 0o755);
  assert.equal(spawnSync(appTokenScript, [], { env, encoding: "utf8" }).stdout, "ghs_cached\n");
  assert.equal(spawnSync(appTokenScript, [], { env: { ...env, LAND_APP_PERMISSIONS: "contents=read" } }).status, 2, "a narrower request never gets the broader cached token");
  writeFileSync(join(cache, `token-${scope("")}`), `${Math.floor(Date.now() / 1000) + 60}\nghs_old\n`);
  assert.equal(spawnSync(appTokenScript, [], { env }).status, 2);
});

test("boards from different remotes never answer for each other", () => {
  const dir = join(scratch, "two-remotes");
  const git = (cwd, ...args) => spawnSync("git", args, { cwd, encoding: "utf8" });
  spawnSync("mkdir", ["-p", dir]);
  for (const name of ["one", "two"]) {
    const seed = join(dir, `seed-${name}`);
    spawnSync("mkdir", ["-p", seed]);
    git(dir, "init", "-q", "--bare", `${name}.git`);
    git(seed, "init", "-q", "-b", "pr-board");
    writeFileSync(join(seed, "board.json"), JSON.stringify({ version: 1, generatedAt: "2026-11-30T19:58:00Z", defaultBranch: "main", prs: [entry({ title: `from ${name}` })] }));
    git(seed, "add", ".");
    git(seed, "-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-q", "-m", "board");
    git(seed, "push", "-q", join(dir, `${name}.git`), "pr-board");
  }
  const env = { ...process.env, LAND_BOARD_CACHE: join(dir, "cache"), LAND_NOW: String(NOW), LAND_FETCH_EVERY: "60" };
  delete env.LAND_BOARD_FILE;
  assert.match(run(["--status", "7"], { ...env, LAND_BOARD_REMOTE: join(dir, "one.git") }).out, /from one/);
  assert.match(run(["--status", "7"], { ...env, LAND_BOARD_REMOTE: join(dir, "two.git") }).out, /from two/);
});

test("the board comes from a git fetch into one shared cache, refetched only after a minute", () => {
  const dir = join(scratch, "remote");
  const git = (cwd, ...args) => spawnSync("git", args, { cwd, encoding: "utf8" });
  spawnSync("mkdir", ["-p", join(dir, "seed")]);
  git(dir, "init", "-q", "--bare", "origin.git");
  const seed = join(dir, "seed");
  git(seed, "init", "-q", "-b", "pr-board");
  const write = (generatedAt) => {
    writeFileSync(join(seed, "board.json"), JSON.stringify({ version: 1, generatedAt, defaultBranch: "main", prs: [entry({ title: generatedAt })] }));
    git(seed, "add", ".");
    git(seed, "-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-q", "-m", "board");
    git(seed, "push", "-q", "-f", join(dir, "origin.git"), "pr-board");
  };
  write("2026-11-30T19:58:00Z");
  const env = { ...process.env, LAND_BOARD_REMOTE: join(dir, "origin.git"), LAND_BOARD_CACHE: join(dir, "cache"), LAND_NOW: String(NOW), LAND_FETCH_EVERY: "60" };
  delete env.LAND_BOARD_FILE;
  assert.match(run(["--status", "7"], env).out, /#7 2026-11-30T19:58:00Z/);
  write("2026-11-30T19:59:00Z");
  assert.match(run(["--status", "7"], env).out, /19:58:00Z/, "a second read within a minute reuses the cache");
  assert.match(run(["--status", "7"], { ...env, LAND_FETCH_EVERY: "0" }).out, /19:59:00Z/);
  assert.equal(run(["--status", "7"], { ...env, LAND_BOARD_REMOTE: join(dir, "missing.git"), LAND_BOARD_CACHE: join(dir, "cache2") }).status, 2);
});

test("watch checks which head landed, and asks GitHub about a PR missing from the board only every few minutes", () => {
  const { dir, env } = setup({ prs: [], gh: ghScript({ view: '{"state":"MERGED","mergeCommit":{"oid":"bb"},"headRefOid":"ffff"}' }) });
  const wrong = run(["--watch", "7", "--head", "aaaa", "--deadline", "5"], env);
  assert.equal(wrong.status, 3);
  assert.match(wrong.out, /from head ffff/);
  const open = setup({ prs: [], gh: ghScript({ view: '{"state":"OPEN"}' }) });
  const waited = run(["--watch", "7", "--deadline", "0.4"], open.env);
  assert.equal(waited.status, 124);
  assert.equal(spawnSync("wc", ["-l", join(open.dir, "gh.log")], { encoding: "utf8" }).stdout.trim().split(/\s+/)[0], "1");
  assert.ok(dir);
});

test("a board with no readable time is refused with exit 2", () => {
  const { env } = setup({ generatedAt: "not a time" });
  const result = run(["--status", "7"], env);
  assert.equal(result.status, 2);
  assert.match(result.out, /no readable generatedAt/);
});

test("a draft needs the agent instead of waiting out the deadline", () => {
  const { env } = setup({ prs: [entry({ draft: true, gate: "pending", gateReasons: ["Draft: mark it ready for review"] })] });
  const result = run(["--watch", "7", "--deadline", "5"], env);
  assert.equal(result.status, 3);
  assert.match(result.out, /draft/);
});

test("a board cache held by another fetch is given up on with exit 2, not waited on forever", () => {
  const dir = join(scratch, "locked");
  const env = { ...process.env, LAND_BOARD_REMOTE: join(dir, "none.git"), LAND_BOARD_CACHE: dir, LAND_NOW: String(NOW), LAND_LOCK_WAIT: "0.3" };
  delete env.LAND_BOARD_FILE;
  run(["--status", "7"], env);
  const cacheDir = spawnSync("bash", ["-c", `ls -d ${dir}/*/ | head -1`], { encoding: "utf8" }).stdout.trim();
  const holder = spawnSync("python3", ["-c", `import fcntl,time,subprocess,sys\nf=open("${cacheDir}.lock","w")\nfcntl.flock(f,fcntl.LOCK_EX)\nr=subprocess.run(sys.argv[1:],capture_output=True,text=True)\nprint(r.returncode)\nprint(r.stderr)`, land, "--status", "7"], { env, encoding: "utf8", timeout: 15000 });
  const [code, ...rest] = holder.stdout.split("\n");
  assert.equal(code, "2", holder.stdout + holder.stderr);
  assert.match(rest.join("\n"), /held its cache/);
});

test("a green PR with auto-merge off needs the agent: to queue it where auto-merge is allowed, to merge it by hand where not", () => {
  const allowed = setup({ prs: [entry({ autoMerge: false })], generatedAt: "2026-11-30T20:01:00Z" });
  const board = JSON.parse(readFileSync(allowed.board, "utf8"));
  writeFileSync(allowed.board, JSON.stringify({ ...board, autoMergeAllowed: true }));
  const result = run(["--watch", "7", "--deadline", "5"], allowed.env);
  assert.equal(result.status, 3);
  assert.match(result.out, /auto-merge is off: run scripts\/agent\/land 7/);
  const byHand = setup({ prs: [entry({ autoMerge: false })] });
  const handResult = run(["--watch", "7", "--deadline", "5"], byHand.env);
  assert.equal(handResult.status, 3);
  assert.match(handResult.out, /merge it by hand with gh pr merge 7 --squash --match-head-commit [0-9a-f]{40}\b/);
});

test("land adds the land label, the author's opt-in, before it queues auto-merge", () => {
  const { dir, env } = setup();
  assert.equal(run(["7"], env).status, 0);
  const log = spawnSync("cat", [join(dir, "gh.log")], { encoding: "utf8" }).stdout.split("\n");
  const labelled = log.findIndex((line) => /^api -X POST repos\/ardia-browser\/ardia\/issues\/7\/labels -f labels\[\]=land$/.test(line));
  const queued = log.findIndex((line) => line.includes("enablePullRequestAutoMerge"));
  assert.ok(labelled !== -1 && queued > labelled, log.join("\n"));
});

test("a label that couldn't be added needs the agent, and nothing is queued", () => {
  const { dir, env } = setup({ gh: ghScript({ label: "HTTP 403" }) });
  const result = run(["7"], env);
  assert.equal(result.status, 3);
  assert.match(result.out, /couldn't add the land label/);
  assert.doesNotMatch(spawnSync("cat", [join(dir, "gh.log")], { encoding: "utf8" }).stdout, /enablePullRequestAutoMerge/);
});

test("right after land, a board written before the label still says not queued, and that doesn't stop the watch", () => {
  const unqueued = entry({ gate: "failure", gateReasons: ["Not in the merge queue: its author adds the `land` label (`scripts/agent/land <pr>`) once it's done"], labels: ["vouch:trusted"] });
  const { env } = setup({ prs: [unqueued], generatedAt: "2026-11-30T19:58:00Z" });
  const watched = run(["--watch", "7", "--deadline", "0.3"], { ...env, LAND_NOW: String(NOW) });
  assert.equal(watched.status, 124, watched.out);
  assert.equal(run(["--status", "7"], env).status, 3, "a board read without land says it needs the agent");
  const fresh = setup({ prs: [unqueued], generatedAt: "2026-11-30T20:01:00Z" });
  assert.equal(run(["--watch", "7", "--deadline", "5"], { ...fresh.env, LAND_NOW: String(NOW) }).status, 3, "a board newer than the watch that still lacks land does");
});

test("a board written before land queued auto-merge doesn't send the agent back to run land again", () => {
  const { board, env } = setup({ prs: [entry({ autoMerge: false })], generatedAt: "2026-11-30T19:58:00Z" });
  writeFileSync(board, JSON.stringify({ ...JSON.parse(readFileSync(board, "utf8")), autoMergeAllowed: true }));
  const landed = run(["7"], env);
  assert.equal(landed.status, 0, landed.out);
  assert.equal(run(["--watch", "7", "--deadline", "0.3"], env).status, 124);
});

const gate = createRequire(import.meta.url)("../../.github/land/gate.cjs");
const gateCheck = (workflow, name, extra = {}) => ({ kind: "check", id: 1, suiteId: 1, app: "github-actions", workflow, event: "pull_request", runId: 1, name, status: "COMPLETED", conclusion: "SUCCESS", title: "", ...extra });
const gateGreen = () => [gateCheck("Conventions", "conventions"), gateCheck(gate.MERGE_CHECK.workflow, gate.MERGE_CHECK.job, { id: 9, suiteId: 9 }), { ...gateCheck("", "Greptile Review"), app: "greptile-apps", workflow: "", event: "" }];
const linkedIssue = { state: "linked", numbers: [12] };

test("a stale not-queued reason beside checks still running keeps the watch waiting, using the gate's own words", () => {
  const verdict = gate.evaluate({ labels: ["vouch:trusted"], issue: linkedIssue, contexts: [...gateGreen(), gateCheck("Mac", "build", { id: 2, suiteId: 2, status: "IN_PROGRESS", conclusion: "" })] });
  assert.equal(verdict.state, "failure");
  assert.ok(verdict.reasons.some((reason) => reason.startsWith("Running:")));
  const { env } = setup({ prs: [entry({ gate: verdict.state, gateReasons: verdict.reasons, labels: ["vouch:trusted"] })], generatedAt: "2026-11-30T19:58:00Z" });
  assert.equal(run(["--watch", "7", "--deadline", "0.3"], env).status, 124);
});

test("every reason the gate waits on reads as waiting to land, and every reason it fails on still needs the agent", () => {
  const waiting = gate.evaluate({ labels: ["land"], issue: { state: "unknown", detail: "Server Error" }, contexts: [gateCheck("Mac", "build", { status: "IN_PROGRESS", conclusion: "" })], complete: false, labelsComplete: false, suitesComplete: false });
  const failing = gate.evaluate({ labels: ["vouch:trusted", "land"], issue: linkedIssue, contexts: [...gateGreen(), gateCheck("Mac", "build", { id: 3, suiteId: 3, conclusion: "FAILURE" })] });
  assert.ok(waiting.reasons.some((reason) => reason.startsWith("Couldn't check whether it changes UI files")));
  assert.ok(waiting.reasons.some((reason) => reason.startsWith("Couldn't check whether it changes UI surfaces")));
  const fresh = "2026-11-30T20:01:00Z";
  const waitOnly = setup({ prs: [entry({ gate: "failure", gateReasons: waiting.reasons, labels: ["land"] })], generatedAt: fresh });
  assert.equal(run(["--status", "7"], waitOnly.env).status, 0, waiting.reasons.join(" | "));
  const unread = setup({ prs: [entry({ gate: "pending", gateReasons: [gate.GATE_UNCONFIRMED], labels: ["land"] })], generatedAt: fresh });
  assert.equal(run(["--status", "7"], unread.env).status, 0);
  const failed = setup({ prs: [entry({ gate: "failure", gateReasons: [...failing.reasons, ...waiting.reasons], labels: ["land"] })], generatedAt: fresh });
  const result = run(["--status", "7"], failed.env);
  assert.equal(result.status, 3);
  assert.match(result.out, /Failed: Mac \/ build/);
  const startup = gate.evaluate({ labels: ["vouch:trusted", "land"], issue: linkedIssue, contexts: gateGreen(), suites: [{ id: 3, runId: 4242, status: "COMPLETED", conclusion: "STARTUP_FAILURE", app: "github-actions", workflow: "Vouch", event: "pull_request_target", hasRun: true }] });
  const policyBlocked = setup({ prs: [entry({ gate: startup.state, gateReasons: startup.reasons, labels: ["vouch:trusted", "land"] })], generatedAt: fresh });
  const policyResult = run(["--status", "7"], policyBlocked.env);
  assert.equal(policyResult.status, 3);
  assert.match(policyResult.out, /Vouch didn't start \(run 4242/);
});

test("a PR that closes no issue needs the agent at once instead of waiting out the deadline on a check that may never run", () => {
  for (const issue of [{ state: "missing" }, { state: "missing", base: "stack/a", why: ["#13 is a pull request"] }, { state: "unreadable", count: 1 }]) {
    const verdict = gate.evaluate({ labels: ["vouch:trusted", "land"], issue, contexts: gateGreen() });
    assert.equal(verdict.state, "failure", JSON.stringify(issue));
    const { env } = setup({ prs: [entry({ gate: verdict.state, gateReasons: verdict.reasons, labels: ["vouch:trusted", "land"] })], generatedAt: "2026-11-30T20:01:00Z" });
    const result = run(["--watch", "7", "--deadline", "5"], env);
    assert.equal(result.status, 3, result.out);
    assert.match(result.out, /Closes no issue/);
  }
});

test("a PR blocked on human UI sign-off needs the agent at once and is never treated as waiting", () => {
  const verdict = gate.evaluate({
    labels: ["vouch:trusted", "land"],
    issue: linkedIssue,
    visual: { state: "shown" },
    uiSurface: { state: "needs_approval", files: ["crates/ardia-ui/src/omnibox/view.rs"], signals: ["new_element", "new_chrome_shape"], more: false },
    contexts: gateGreen(),
  });
  assert.equal(verdict.state, "failure");
  const { env } = setup({ prs: [entry({ gate: verdict.state, gateReasons: verdict.reasons, labels: ["vouch:trusted", "land"] })], generatedAt: "2026-11-30T20:01:00Z" });
  const result = run(["--watch", "7", "--deadline", "5"], env);
  assert.equal(result.status, 3, result.out);
  assert.match(result.out, /Needs human UI sign-off/);
});
