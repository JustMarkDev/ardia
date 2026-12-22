import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { PINS, historyWith, nextNightly, nightly, planScript } from "./nightly.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const repoFile = (path) => readFileSync(join(root, path), "utf8");
const MAIN = "a".repeat(40);
const OLD = "b".repeat(40);
const V4 = "0.2.53-nightly.4";
const V5 = "0.2.53-nightly.5";
const NOTES = `apps/site/src/content/release-notes/${V5}.md`;
const GATE = `dist/${V5}-gate/gate.json`;
const versionEnv = (version, build) => `ARDIA_VERSION=${version}\nARDIA_BUILD=${build}\nARDIA_MIN_MACOS=14.0\n`;
const pins = (version) => [JSON.stringify({ version: "0.2.52", linux: version, windows: version }), JSON.stringify({ version })];
const feedOf = (version) => `<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item><sparkle:version>171</sparkle:version><sparkle:shortVersionString>${version}</sparkle:shortVersionString><sparkle:channel>nightly</sparkle:channel></item></channel></rss>`;
const dryRun = (fields = {}) => ({ id: 77, title: "macOS release dry run", status: "completed", conclusion: "success", sha: MAIN, branch: "main", ...fields });
const publishRun = (fields = {}) => dryRun({ id: 88, title: `Publish macOS release ${V5}`, ...fields });
const passed = (fields = {}) => JSON.stringify({ run: 77, artifact: 900, exit: 0, ...fields });

const filesOf = (version) => [`Ardia-${version}.dmg`, `ardia-bin-${version.replace("-", "")}-1-x86_64.pkg.tar.zst`, "appcast.xml"];

function world(changes = {}) {
  const w = {
    main: MAIN, head: MAIN, mainVersion: V5, mainBuild: 171, published: [V4], pulls: [], runs: [], gpui: { id: 5, status: "completed", sha: MAIN },
    keys: "published", artifacts: [{ id: 900, expired: false }], jobs: [{ name: "build", conclusion: "success" }], plan: [{ status: 0, stdout: "", stderr: "" }],
    cask: V5, pins: V5, feed: V5, page: 200, bench: { user: "barreloflube", builds: 0, free: 66, load: 1.2, minutes: 500 }, bumpBody: "Closes #3", notesBody: "", onMain: "", items: {}, queued: 3, issue: "open", shallow: "false", hidden: [], deploys: [{ id: 70, status: "completed", conclusion: "success", sha: MAIN }], siteJob: "success", feeds: {}, arch: [{ id: 95, status: "completed", conclusion: "success" }],
    assets: { [V4]: filesOf(V4), [V5]: filesOf(V5) }, dirty: "", changedFiles: "", preflight: { status: 0, stderr: "" }, exits: {}, github: () => null, ...changes,
    files: { "version.env": versionEnv(V5, 171), [NOTES]: "---\ndate: 2026-12-22\nheadline: Fine.\n---\n\n## Fixed\n\n- **It works.**\n", ...changes.files },
  };
  const writes = [];
  const reads = [];
  const said = [];
  const sleeps = [];
  const plans = [];
  const ok = (stdout = "") => ({ status: 0, stdout, stderr: "" });
  const lines = (list) => ok(list.map((entry) => JSON.stringify(entry)).join("\n"));
  const answer = (line) => {
    const refusal = w.github(line, reads.filter((read) => read === line).length);
    if (refusal) return refusal;
    if (line.includes("/commits/main")) return lines([{ sha: w.main }]);
    if (line.includes("/releases/tags/v")) return w.published.some((version) => line.includes(`/tags/v${version} `)) ? lines([line.includes("assets") ? w.assets[/tags\/v(\S+) /.exec(line)[1]] : { id: 1 }]) : { status: 1, stdout: "", stderr: "gh: Not Found (HTTP 404)" };
    if (line.includes("/pulls?state=open")) return lines(w.pulls.map((pull) => ({ title: "", ...pull })));
    if (line.includes("/pulls/12 ")) return lines([{ body: w.bumpBody }]);
    if (line.includes("/pulls/13 ")) return lines([{ body: w.notesBody }]);
    if (/\/issues\/\d+ --jq \{state\}$/.test(line)) return lines([{ state: w.issue }]);
    if (line.includes("/actions/runs?status=queued")) return lines([w.queued]);
    if (line.includes("workflows/deploy.yml/runs")) return lines(w.deploys);
    if (line.includes("site / deploy")) return lines(w.siteJob ? [{ conclusion: w.siteJob }] : []);
    const status = /release\.yml\/runs\?status=(\w+)/.exec(line)?.[1];
    if (status) return lines([...w.runs, ...w.hidden].filter((run) => run.status === status));
    if (line.includes("workflows/arch.yml/runs")) return lines(w.arch);
    const item = /\/issues\/(\d+) /.exec(line)?.[1];
    if (item) return w.items[item] ? lines([{ title: "A fix", state: "open", pull: true, merged: false, ...w.items[item] }]) : { status: 1, stdout: "", stderr: "gh: Not Found (HTTP 404)" };
    if (line.includes("workflows/release.yml/runs")) return lines(w.runs);
    if (line.includes("workflows/gpui.yml/runs")) return lines([w.gpui]);
    if (line.includes("/artifacts?name=release-dmg")) return lines(w.artifacts);
    if (line.includes("/jobs?")) return lines(w.jobs);
    if (line.includes("homebrew-tap")) return lines([{ content: Buffer.from(`cask "ardia@nightly" do\n  version "${w.cask}"\nend\n`).toString("base64") }]);
    return null;
  };
  const io = {
    exec(argv, { write = false } = {}) {
      const line = argv.join(" ");
      if (write) {
        writes.push(line);
        w.onWrite?.(line, w);
        const status = w.exits[argv[0]] ?? 0;
        const title = line.includes("inputs[dry_run]=true") ? "macOS release dry run" : `Publish macOS release ${V5}`;
        if (line.includes("release.yml/dispatches") && (w.starts ?? status === 0)) w.runs = [dryRun({ id: 200, title, status: "queued", conclusion: null, ...w.starts }), ...w.runs];
        return { status, stdout: "", stderr: "" };
      }
      reads.push(line);
      const reply = argv[0] === "gh" ? answer(line) : null;
      if (reply) return reply;
      if (line === `git cat-file -e ${w.main}^{commit}`) return ok();
      if (line === "git rev-parse HEAD") return ok(w.head);
      if (line === "git rev-parse --is-shallow-repository") return ok(w.shallow);
      if (line === `git log -1 --format=%H ${MAIN} -- ${PINS.join(" ")}`) return ok(MAIN);
      if (line.startsWith(`git merge-base --is-ancestor ${MAIN} `)) return { status: line.endsWith(MAIN) ? 0 : 1, stdout: "", stderr: "" };
      if (argv[0] === "ssh") return w.bench ? ok(`${Object.values(w.bench).join("\n")}\n`) : { status: 255, stdout: "", stderr: "timed out" };
      if (line === `git show ${MAIN}:${NOTES}`) return ok(w.files[NOTES]);
      if (line === `git log --format=%s ${MAIN} -- ${NOTES}`) return ok(`Final notes (#13)\nNightly ${V5} (#12)`);
      if (line === `git log --format=%s ${MAIN}`) return ok(`Nightly ${V5} (#12)\n${w.onMain}`);
      if (line === `git show ${MAIN}:version.env`) return ok(versionEnv(w.mainVersion, w.mainBuild));
      if (line === `git show ${OLD}:version.env`) return ok(versionEnv(w.oldVersion ?? V5, 171));
      if (line.startsWith("engine/engine-key.sh --platform ")) return ok(`key-${argv[2]}\n`);
      if (line.startsWith("git show ") && line.endsWith(".tsv")) return ok(`${w.keys === "published" ? `key-macos\tengine\tsha\nkey-linux\tengine\tsha` : "older\tengine\tsha"}\n`);
      if (line.endsWith("windows/engine/prebuilt.json")) return ok(JSON.stringify({ key: "key-win" }));
      if (line.endsWith("release.json")) return ok(pins(w.pins)[0]);
      if (line.endsWith("nightly.json")) return ok(pins(w.pins)[1]);
      if (line.startsWith("git status --porcelain --untracked-files=no")) return ok(w.dirty);
      if (line.startsWith("git status --porcelain -- ")) return ok(" M version.env");
      if (line.startsWith("git diff --name-only")) return ok(w.changedFiles);
      if (line.startsWith("scripts/release/preflight.mjs")) return { stdout: "", ...w.preflight };
      assert.fail(`the fake world has no answer for: ${line}`);
    },
    plan(script, env) {
      plans.push(env);
      return w.plan[Math.min(plans.length, w.plan.length) - 1];
    },
    fetch: async (url) => {
      const name = url.split("/").at(-1);
      if (name.endsWith(".xml")) return { status: 200, text: feedOf(w.feeds[name] ?? w.feed) };
      if (name.endsWith(".feed")) return { status: 200, text: `ardia-windows-update 1\nsigned{"version":"${w.feeds[name] ?? w.feed}","build":12500}` };
      return { status: w.page, text: "" };
    },
    sleep: async (ms) => void sleeps.push(ms),
    say: (text) => said.push(text),
    today: () => "2026-12-23",
    exists: (path) => path in w.files,
    readFile: (path) => w.files[path] ?? repoFile(path),
    writeFile(path, text) {
      writes.push(`write ${path}`);
      w.files[path] = text;
    },
  };
  return { w, io, writes, reads, sleeps, plans, run: async (...argv) => ({ code: await nightly(argv, io), text: said.splice(0).join("\n") }) };
}

const fresh = { mainVersion: V4, mainBuild: 170, files: { "version.env": versionEnv(V4, 170) }, cask: V4, pins: V4, feed: V4 };
const withoutNotes = (changes) => {
  const made = world(changes);
  delete made.w.files[NOTES];
  return made;
};
const dispatched = (inputs) => `gh api -X POST repos/ardia-browser/ardia/actions/workflows/release.yml/dispatches -f ref=main -f inputs[version]=${V5} -f inputs[windows]=true -f inputs[linux]=true ${inputs}`;
const redPlan = (error) => [{ status: 1, stdout: `::error::${error}\n`, stderr: "" }];

const bench = (fields) => ({ bench: { user: "barreloflube", builds: 0, free: 66, load: 1.2, minutes: 500, ...fields } });
const out = { published: [V4, V5], runs: [publishRun()] };
const STATES = {
  "nobody is logged in at the bench Mac": [{ ...fresh, ...bench({ user: "root" }) }, 0, /problem +bench Mac +the speed gate can't run yet: nobody is logged in at mini's screen\n[\s\S]*next +notes and bump/, [V5]],
  "the bench Mac isn't ready while the bump PR waits": [{ ...fresh, bench: null, pulls: [{ number: 12, ref: `release/prep-${V5}` }] }, 75, /problem +bench Mac .*mini doesn't answer over ssh/],
  "the bench Mac isn't ready at the gate": [{ runs: [dryRun()], ...bench({ builds: 3, free: 9, load: 7.5, minutes: 4 }) }, 1, /blocked +speed gate +3 compilers are running, only 9 GB is free, its load is 7\.5, it started 4 minutes ago\./],
  "the bump PR names a fix that isn't on main": [{ bumpBody: "The notes include #40 and #41.\n\nCloses #3\n\n<!-- bot -->\n#99", onMain: "Shared tabs (#40)", items: { 41: {}, 99: {} } }, 1, /blocked +notes +they describe work that isn't on main: #41 \(A fix\)\. Merge it/],
  "the notes credit a PR that merged elsewhere": [{ files: { [NOTES]: "- **It works.** Thanks, [@a](https://github.com/ardia-browser/ardia/pull/50).\n" }, items: { 50: { state: "closed", merged: true } } }, 1, /blocked +notes .*#50/],
  "the notes name an issue, a taken over PR and a merged one": [{ bumpBody: "See #60, #61 and #62.", onMain: "Done (#62)", items: { 60: { pull: false }, 61: { state: "closed" } } }, 0, /done +notes +no PR .* missing from main \(3 named, 1 items: check the others by hand\)[\s\S]*next +dry run/],
  "engines missing": [{ ...fresh, keys: "missing" }, 75, /waiting +engines .*prebuilt-engines\.tsv.*Engine CI.*\n +later +notes and bump, bump PR, notes, main's checks/, [V5]],
  "an engine-tables PR is open": [{ ...fresh, pulls: [{ number: 9, ref: "engine-tables/abc" }] }, 75, /waiting +engines +PR #9 .*by hand.*Land queue/, [V5]],
  "the bump can be written": [fresh, 0, /next +notes and bump[\s\S]*owner's word[\s\S]*Next: \S+nightly\.mjs 0\.2\.53-nightly\.5 --go/, [V5]],
  "the notes are still a skeleton": [{ ...fresh, files: { "version.env": versionEnv(V5, 171), [NOTES]: "- **REPLACE ME: x**" } }, 1, /blocked +notes and bump .*still the skeleton/],
  "preflight.mjs refuses the bump": [{ ...fresh, files: {}, preflight: { status: 1, stderr: "FAIL  the build number (170) must be above" } }, 1, /blocked +notes and bump +FAIL {2}the build number/],
  "the bump PR can be opened": [{ ...fresh, files: {} }, 0, /next +bump PR/],
  "the bump PR is open": [{ ...fresh, pulls: [{ number: 12, ref: `release/prep-${V5}` }] }, 75, /waiting +bump PR +PR #12/],
  "main's GPUI run is going": [{ gpui: { id: 5, status: "in_progress", sha: OLD } }, 75, /waiting +main's checks +main's GPUI run for bbbbbbbbbb hasn't finished\. A merge that changes the app starts this wait again.*\n.*\nRun: scripts\/agent\/ci-status --run 5 --wait/],
  "other checks are running": [{ plan: redPlan(`the port commit ${MAIN} still has checks running: in_progress null kani;`) }, 75, /waiting +main's checks .*kani/],
  "a check failed": [{ plan: redPlan(`the port commit ${MAIN} has failed checks: completed failure lint;`) }, 1, /blocked +main's checks .*failure lint/],
  "the checkout isn't at main": [{ head: OLD }, 1, /blocked +main's checks[\s\S]*Run: git checkout --detach a{40}/],
  "another release is live": [{ runs: [publishRun({ id: 66, title: "Publish macOS release 0.2.52", status: "queued", conclusion: null })] }, 75, /waiting +dry run +Release run 66 /],
  "the dry run can start": [{}, 0, /next +dry run[\s\S]*It will run: gh api -X POST \S+release\.yml\/dispatches/],
  "the dry run is building": [{ runs: [dryRun({ status: "in_progress", conclusion: null })], artifacts: [] }, 75, /waiting +dry run +run 77 is building/],
  "the dry run failed": [{ runs: [dryRun({ conclusion: "failure" })], jobs: [{ name: "gpui-smoke", conclusion: "failure" }, { name: "dmg", conclusion: "success" }] }, 1, /blocked +dry run +run 77 ended failure: gpui-smoke \(failure\)\.[\s\S]*Run: gh run rerun 77 -R ardia-browser\/ardia --failed/],
  "the gate can start beside the build": [{ runs: [dryRun({ status: "in_progress", conclusion: null })] }, 0, /running +dry run[\s\S]*next +speed gate[\s\S]*nightly-gate\.sh 0\.2\.53-nightly\.5 77/],
  "the gate passed before the build ended": [{ runs: [dryRun({ status: "in_progress", conclusion: null })], files: { [GATE]: passed() } }, 75, /waiting +dry run +the speed gate passed/],
  "the gate failed": [{ runs: [dryRun()], files: { [GATE]: passed({ exit: 1 }) } }, 1, /blocked +speed gate .*owner has to decide/],
  "the gate passed another run": [{ runs: [dryRun()], files: { [GATE]: passed({ run: 70 }) } }, 0, /next +speed gate +the last verdict is for another candidate \(run 70\)/],
  "the gate passed an earlier DMG of this run": [{ runs: [dryRun()], files: { [GATE]: passed({ artifact: 899 }) } }, 0, /next +speed gate +the last verdict is for another candidate/],
  "the nightly can be published": [{ runs: [dryRun()], files: { [GATE]: passed() } }, 0, /next +publish[\s\S]*inputs\[dry_run\]=false .*inputs\[from_run\]=77[\s\S]*Next: .* --publish$/],
  "another release is live at publish": [{ runs: [dryRun({ id: 78, status: "queued", conclusion: null, branch: "side" }), dryRun()], files: { [GATE]: passed() } }, 75, /waiting +publish +Release run 78 /],
  "it is being published": [{ runs: [publishRun({ status: "in_progress", conclusion: null }), dryRun()] }, 75, /waiting +publish +run 88 is publishing/],
  "the publish run failed": [{ published: [V4, V5], runs: [publishRun({ conclusion: "failure" })], jobs: [{ name: "publish", conclusion: "failure" }] }, 1, /blocked +publish +run 88 ended failure: publish \(failure\)/],
  "the queue is long": [{ queued: 93 }, 0, /next +dry run .*93 runs are queued in CI/],
  "a live run older than the newest 50": [{ hidden: [publishRun({ id: 12, title: "Publish macOS release 0.2.52", status: "waiting", conclusion: null })] }, 75, /waiting +dry run +Release run 12 /],
  "the checkout has uncommitted changes": [{ dirty: " M version.env" }, 1, /blocked +main's checks .*uncommitted changes/],
  "the checkout is shallow": [{ shallow: "true" }, 1, /blocked +main's checks .*shallow[\s\S]*Run: git fetch --unshallow origin/],
  "the site deploy is going": [{ ...out, deploys: [{ id: 71, status: "in_progress", conclusion: null, sha: MAIN }] }, 75, /waiting +site deploy +run 71/],
  "the site deploy failed": [{ ...out, siteJob: "failure" }, 1, /blocked +site deploy +no deploy of the site has succeeded/],
  "only an older site deploy succeeded": [{ ...out, deploys: [{ id: 69, status: "completed", conclusion: "success", sha: OLD }] }, 1, /blocked +site deploy/],
  "a deploy ran without the site": [{ ...out, siteJob: null }, 1, /blocked +site deploy/],
  "the site PR came from another branch": [{ ...out, pins: V4, pulls: [{ number: 15, ref: "side", title: `Site: desktop downloads ${V5}` }] }, 75, /waiting +site downloads +PR #15/],
  "a later PR finished the notes and names a fix that isn't on main": [{ notesBody: "Adds #41.", items: { 41: {} } }, 1, /blocked +notes .*#41/],
  "the Arch run is going": [{ ...out, arch: [{ id: 95, status: "in_progress", conclusion: null }] }, 75, /waiting +Arch packages +run 95/],
  "the Arch run failed": [{ ...out, arch: [{ id: 95, status: "completed", conclusion: "failure" }], jobs: [{ name: "publish", conclusion: "failure" }] }, 1, /blocked +Arch packages +run 95 ended failure: publish/],
  "nobody started the Arch run": [{ ...out, arch: [] }, 1, /blocked +Arch packages +arch\.yml has no run/],
  "a file is missing": [{ ...out, assets: { [V4]: [...filesOf(V4), `Ardia-${V4}-linux-x64.deb`, "Ardia170-169.delta"], [V5]: filesOf(V5) } }, 1, /blocked +release files +0\.2\.53-nightly\.4 had these and it doesn't: Ardia-0\.2\.53-nightly\.5-linux-x64\.deb\n/],
  "the Intel feed lacks it": [{ ...out, feeds: { "appcast-x86_64.xml": V4 } }, 1, /blocked +live feeds +ardia\.dev\/appcast-x86_64\.xml doesn't list/],
  "the Windows feed lacks it": [{ ...out, feeds: { "windows-update-nightly.feed": V4 } }, 1, /blocked +live feeds +the Windows feed/],
  "the tap is behind": [{ published: [V4, V5], runs: [publishRun()], cask: V4 }, 0, /next +Homebrew tap[\s\S]*update-tap\.sh 0\.2\.53-nightly\.5/],
  "the site pins are behind": [{ published: [V4, V5], runs: [publishRun()], pins: V4 }, 0, /next +site downloads/],
  "the site PR is open": [{ published: [V4, V5], runs: [publishRun()], pins: V4, pulls: [{ number: 14, ref: `release/site-${V5}` }] }, 75, /waiting +site downloads +PR #14/],
  "the feed lacks it": [{ published: [V4, V5], runs: [publishRun()], feed: V4 }, 1, /blocked +live feeds .*doesn't list/],
  "the notes page isn't up": [{ published: [V4, V5], runs: [publishRun()], page: 404 }, 75, /waiting +live feeds .*answers 404/],
  "GitHub is unreachable": [{ github: () => ({ status: 1, stdout: "", stderr: "error connecting to api.github.com" }) }, 1, /^Stopped: no answer after 3 tries.*error connecting/],
  "everything is done": [{ published: [V4, V5], runs: [publishRun()] }, 0, /done +release files +all 3 there[\s\S]*done +site downloads[\s\S]*done +site deploy +run 70[\s\S]*published and checked\. 0\.2\.53-nightly\.6 needs the owner's word/],
};

for (const [name, [changes, code, text, args = []]] of Object.entries(STATES)) {
  test(`status says what comes next and writes nothing: ${name}`, async () => {
    for (const argv of [args, ["status", ...args]]) {
      const { run, writes, reads } = world(changes);
      const result = await run(...argv);
      assert.match(result.text, text);
      assert.equal(result.code, code, result.text);
      assert.deepEqual(writes, []);
      assert.deepEqual(reads.filter((line) => /^gh (?!api )|^gh api .*(-X|-f|--method|--input)/.test(line)), [], "status only reads GitHub");
    }
  });

  test(`--go and --publish write nothing while waiting or stopped, and never take each other's step: ${name}`, async () => {
    for (const flag of ["--go", "--publish"]) {
      const { run, writes } = world(changes);
      const [publishing, finished] = [name === "the nightly can be published", name === "everything is done"];
      if (code === 0 && !finished && publishing === (flag === "--publish")) continue;
      const result = await run(V5, flag);
      assert.deepEqual(writes, [], `${flag}: ${result.text}`);
      if (code === 0 && !finished) assert.match(result.text, /Nothing was done: the next step is .*, which needs --/, flag);
      else assert.match(result.text, text, flag);
      assert.equal(result.code, code === 0 && !finished ? 1 : code, result.text);
    }
  });
}

test("--go writes the bump, a plugin row and a notes skeleton on a new branch, then refuses the skeleton", async () => {
  const { w, run, writes } = withoutNotes(fresh);
  const { code, text } = await run(V5, "--go");
  assert.equal(code, 0, text);
  assert.ok(text.indexOf("owner's word") < text.indexOf("$ git switch"));
  assert.deepEqual(writes, [`git switch -c release/prep-${V5} ${MAIN}`, "write version.env", "write apps/browser/official-plugins-history.json", `write ${NOTES}`]);
  assert.equal(w.files["version.env"], versionEnv(V5, 171));
  assert.match(w.files[NOTES], /^---\ndate: 2026-12-23\nheadline: /);
  writes.length = 0;
  const again = await run("--go");
  assert.equal(again.code, 1);
  assert.match(again.text, /still the skeleton/);
  assert.deepEqual(writes, []);
});

test("the bump starts from a clean checkout and keeps notes somebody already wrote", async () => {
  const dirty = world({ ...fresh, dirty: " M a.rs" });
  assert.match((await dirty.run(V5, "--go")).text, /uncommitted changes/);
  assert.deepEqual(dirty.writes, []);
  const written = world(fresh);
  await written.run(V5, "--go");
  assert.ok(!written.writes.includes(`write ${NOTES}`));
});

test("the bump PR needs an issue, holds only the bump, and never pushes to main, merges or labels", async () => {
  const bump = { ...fresh, files: {} };
  const none = world(bump);
  assert.match((await none.run("--go")).text, /every PR closes an issue/);
  assert.deepEqual(none.writes, []);
  const stray = world({ ...bump, changedFiles: "version.env\nengine/x.cc" });
  assert.match((await stray.run("--go", "--issue", "7")).text, /also changes engine\/x\.cc/);
  assert.ok(!stray.writes.some((line) => line.startsWith("git push")));
  const { run, writes } = world({ ...bump, changedFiles: "version.env", issue: "closed" });
  assert.equal((await run("--go", "--issue", "7")).code, 0);
  assert.equal(writes[0], "gh api -X PATCH repos/ardia-browser/ardia/issues/7 -f state=open");
  assert.ok(writes.includes(`git push origin HEAD:refs/heads/release/prep-${V5}`));
  assert.match(writes.at(-1), /^gh api repos\/ardia-browser\/ardia\/pulls [\s\S]*base=main[\s\S]*Closes #7$/);
  assert.doesNotMatch(writes.join("\n"), /label|merge|--admin|ALLOW_PUSH/);
});

test("the dry run is dispatched once, printed first, and only while no Release run is live and main stands still", async () => {
  const command = dispatched("-f inputs[dry_run]=true");
  const { run, writes, plans } = world();
  const { text } = await run("--go");
  assert.ok(text.includes(`$ ${command}`) && text.includes("Release run 200 started"), text);
  assert.deepEqual(writes, [command]);
  assert.match((await run("--go")).text, /waiting|running/);
  assert.equal(writes.filter((line) => line === command).length, 1);
  assert.equal(plans[0].DRY_RUN, "true");
  assert.equal(plans[0].GITHUB_SHA, MAIN);
  assert.equal(plans[0].RELEASE_PREFLIGHT_WAIT_BUDGET, "0");
  const live = JSON.stringify(dryRun({ id: 79, status: "queued", conclusion: null, branch: "side" }));
  const raced = world({ github: (line, turn) => (line.includes("release.yml/runs") && turn === 2 ? { status: 0, stdout: live, stderr: "" } : null) });
  assert.match((await raced.run("--go")).text, /Release run 79 .* is live: nothing was dispatched/);
  assert.deepEqual(raced.writes, []);
  const moved = world({ github: (line, turn) => (line.includes("/commits/main") && turn === 2 ? { status: 0, stdout: JSON.stringify({ sha: OLD }), stderr: "" } : null) });
  assert.match((await moved.run("--go")).text, /main moved/);
  assert.deepEqual(moved.writes, []);
});

test("a dispatch counts only once its run is listed, and a refusal that started one isn't repeated", async () => {
  for (const [changes, code, text] of [
    [{ exits: { gh: 1 } }, 1, /refused it and no run started/],
    [{ exits: { gh: 1 }, starts: {} }, 0, /Release run 200 started/],
    [{ exits: { gh: 1 }, starts: { title: "Publish macOS release 0.2.52" } }, 1, /uncertain whether this started a run: 200 \(Publish macOS release 0\.2\.52\) is new/],
    [{ starts: { sha: OLD } }, 1, /uncertain/],
    [{ starts: { branch: "side" } }, 1, /uncertain/],
    [{ starts: false }, 1, /lists no new run after 40 s/],
  ]) {
    const { run, writes } = world(changes);
    const answer = await run("--go");
    assert.equal(answer.code, code, answer.text);
    assert.match(answer.text, text);
    assert.equal(writes.length, 1);
  }
});

test("a cancelled dry run, one of another version and one that failed on an older commit all lead to a new one", async () => {
  for (const [runs, oldVersion] of [[[dryRun({ conclusion: "cancelled" })]], [[dryRun({ sha: OLD })], V4], [[dryRun({ sha: OLD, conclusion: "failure" })]]]) {
    const { code, text } = await world({ runs, oldVersion }).run();
    assert.equal(code, 0, text);
    assert.match(text, /next +dry run/);
  }
});

test("the gate's verdict is kept with the run and DMG it judged, and only a pass leads on to publishing", async () => {
  const runs = [dryRun()];
  const good = world({ runs });
  assert.equal((await good.run("--go")).code, 0);
  assert.deepEqual(JSON.parse(good.w.files[GATE]), { run: 77, artifact: 900, exit: 0 });
  assert.match((await good.run()).text, /next +publish/);
  const gate = ".claude/skills/release/scripts/nightly-gate.sh";
  const bad = world({ runs, exits: { [gate]: 1 } });
  assert.match((await bad.run("--go")).text, /owner has to decide/);
  bad.writes.length = 0;
  assert.equal((await bad.run(V5, "--publish")).code, 1);
  assert.deepEqual(bad.writes, []);
  const invalid = world({ runs, exits: { [gate]: 2 } });
  assert.equal((await invalid.run("--go")).code, 1);
  assert.equal(invalid.w.files[GATE], undefined);
});

test("--publish promotes exactly the gated dry run, after release.yml's own checks in publish mode", async () => {
  const ready = { runs: [dryRun()], files: { [GATE]: passed() } };
  const { run, writes, plans } = world(ready);
  assert.equal((await run(V5, "--publish")).code, 0);
  assert.deepEqual(writes, [dispatched("-f inputs[dry_run]=false -f inputs[from_run]=77")]);
  assert.equal(plans[0].DRY_RUN, "false");
  assert.equal(plans[0].FROM_RUN, "77");
  const go = world(ready);
  assert.match((await go.run("--go")).text, /Nothing was done: the next step is publish, which needs --publish/);
  assert.deepEqual(go.writes, []);
  const refused = world({ ...ready, plan: redPlan("source run 77's publish job didn't pass") });
  assert.equal((await refused.run(V5, "--publish")).code, 1);
  assert.deepEqual(refused.writes, []);
});

test("publishing doesn't wait for engines that reached main after the dry run", async () => {
  assert.match((await world({ keys: "missing", runs: [dryRun()], files: { [GATE]: passed() } }).run()).text, /next +publish/);
});

test("a GitHub read is tried three times, then the command stops", async () => {
  const flaky = world({ github: (line, turn) => (line.includes("/commits/main") && turn < 3 ? { status: 1, stdout: "", stderr: "HTTP 502" } : null) });
  assert.equal((await flaky.run()).code, 0);
  assert.deepEqual(flaky.sleeps, [2000, 4000]);
  const limited = world({ github: (line, turn) => (line.includes("/commits/main") && turn < 3 ? { status: 1, stdout: "", stderr: "gh: API rate limit exceeded for user ID 1." } : null) });
  assert.equal((await limited.run()).code, 0);
  assert.deepEqual(limited.sleeps, [20_000, 40_000]);
  const blip = world({ plan: [...redPlan("couldn't read the checks of the port commit: HTTP 503"), { status: 0, stdout: "", stderr: "" }] });
  assert.match((await blip.run()).text, /next +dry run/);
  const down = world({ plan: redPlan("couldn't ask GitHub whether it is published: HTTP 503") });
  const { code, text } = await down.run("--go");
  assert.equal(code, 1);
  assert.match(text, /no answer after 3 tries/);
  assert.equal(down.plans.length, 3);
  assert.deepEqual(down.writes, []);
});

test("after publishing, --go updates the tap, then opens the downloads PR", async () => {
  const tap = world({ ...out, cask: V4 });
  await tap.run("--go");
  assert.deepEqual(tap.writes, [`.claude/skills/release/scripts/update-tap.sh ${V5}`]);
  const site = world({ ...out, pins: V4, onWrite: (line, w) => line.includes("site-version") && PINS.forEach((file, i) => (w.files[file] = pins(V5)[i])) });
  const { code, text } = await site.run("--go", "--issue", "7");
  assert.equal(code, 0, text);
  assert.ok(site.writes.includes(`git push origin HEAD:refs/heads/release/site-${V5}`));
  assert.match(site.writes.at(-1), /Closes #7$/);
});

test("only the nightly on main or the next one is taken, and a stable goes to the release skill", async () => {
  for (const argv of [["0.2.53"], ["0.2.53", "--go"], ["nonsense"], ["status", "--go"], ["--go", "--publish"], ["--publish"], ["--issue", "x"], ["--force"]]) {
    const { run, writes, reads } = world();
    assert.equal((await run(...argv)).code, 64, argv.join(" "));
    assert.deepEqual([...writes, ...reads], []);
  }
  assert.match((await world({ mainVersion: "0.2.53" }).run("--go")).text, /a stable that isn't published/);
  assert.match((await world().run("0.2.53-nightly.9", "--go")).text, /neither main's version/);
  assert.match((await world().run("0.2.53-nightly.6", "--go")).text, /isn't published yet: finish that one first/);
  assert.equal(nextNightly("0.2.53-nightly.9"), "0.2.53-nightly.10");
  assert.equal(nextNightly("0.2.53"), "0.2.54-nightly.1");
});

test("the plugin history gains one row and keeps the file's layout", () => {
  const text = repoFile("apps/browser/official-plugins-history.json");
  const pin = JSON.parse(repoFile("apps/browser/official-plugins.json"));
  const next = historyWith(text, pin, "9.9.9-nightly.1");
  const added = next.split("\n").filter((line) => !text.split("\n").includes(line));
  assert.ok(added.some((line) => line.includes('"release": "v9.9.9-nightly.1"')));
  assert.equal(JSON.parse(next).plugins.cli.at(-1).artifact, pin.plugins.find(({ name }) => name === "cli").artifacts["macos-arm64"].sha256);
  assert.throws(() => historyWith(JSON.stringify(JSON.parse(text)), pin, "9.9.9-nightly.1"), /isn't laid out/);
});

test("release.yml still names its runs the way this command finds them", () => {
  const name = /^run-name: (.*)$/m.exec(repoFile(".github/workflows/release.yml"))[1];
  assert.ok(name.includes("inputs.dry_run && 'macOS release dry run'"), name);
  assert.ok(name.includes("format('Publish macOS release {0}', inputs.version)"), name);
  assert.match(repoFile(".github/workflows/deploy.yml"), /\n  site:\n[\s\S]*?uses: \.\/\.github\/workflows\/deploy-site\.yml/);
  assert.match(repoFile(".github/workflows/deploy-site.yml"), /\n  deploy:\n/);
});

test("release.yml's plan step is read whole, still parses, and still says the words this command sorts by", () => {
  const script = planScript(repoFile(".github/workflows/release.yml"));
  assert.match(script, /^set -euo pipefail\n/);
  assert.match(script, /GITHUB_STEP_SUMMARY"\n+$/);
  assert.doesNotMatch(script, /\$\{\{/);
  assert.equal(spawnSync("bash", ["-n"], { input: script }).status, 0);
  for (const words of ["still has checks running", "couldn't read the checks", "couldn't ask GitHub", "RELEASE_PREFLIGHT_WAIT_BUDGET", 'fail() { echo "::error::$*"; exit 1; }']) assert.ok(script.includes(words), words);
});
