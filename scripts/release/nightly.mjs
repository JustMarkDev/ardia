#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { REPO } from "../lib/repo.mjs";
import { channelOf, feedFacts, versionSettings } from "./preflight.mjs";

const USAGE = `usage: scripts/release/nightly.mjs [status] [<version>]    only reads: which step comes next, or what it waits for
       scripts/release/nightly.mjs [<version>] --go        does that one step, except publishing
       scripts/release/nightly.mjs <version> --publish     publishes the dry run whose speed gate passed, nothing else
  --issue <n>   the release issue, for the two steps that open a PR
It never merges, labels, reruns or cancels. Exits 0 when a step is ready or done, 75 while it waits, 1 when
something is wrong, 64 for a wrong command.`;
const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const SELF = "scripts/release/nightly.mjs";
const SKILL = ".claude/skills/release/scripts";
const API = `repos/${REPO}`;
const NOTES = "apps/site/src/content/release-notes";
const HISTORY = "apps/browser/official-plugins-history.json";
export const PINS = ["apps/site/src/data/release.json", "nix/nightly.json"];
const ENGINES = {
  macos: ["packages/ardiacore/prebuilt-engines.tsv", "packages/ardiacore/prebuilt-engines-mac-x64.tsv"],
  linux: ["packages/ardiacore/prebuilt-engines-linux.tsv", "packages/ardiacore/prebuilt-engines-linux-arm64.tsv"],
  win: ["scripts/windows/engine/prebuilt.json"],
};
const PLACEHOLDER = "REPLACE ME";
const BENCH = "mini";
const BENCH_STATE = `stat -f %Su /dev/console; ps -Axo comm | grep -cE '/(cargo|rustc|clang|swift-frontend)$'; df -g /System/Volumes/Data | awk 'NR == 2 { print $4 }'; sysctl -n vm.loadavg | awk '{ print $2 }'; echo $(( ($(date +%s) - $(sysctl -n kern.boottime | sed 's/^{ sec = \\([0-9]*\\).*/\\1/')) / 60 ))`;
const STEPS = ["bench Mac", "engines", "notes and bump", "bump PR", "notes", "main's checks", "dry run", "speed gate", "publish", "live feeds", "Homebrew tap", "Arch packages", "release files", "site downloads", "site deploy"];

class Stop extends Error {}

export function nextNightly(version) {
  const [base, n] = version.split("-nightly.");
  return n ? `${base}-nightly.${Number(n) + 1}` : `${base.replace(/\d+$/, (patch) => Number(patch) + 1)}-nightly.1`;
}

export function historyWith(text, pin, version) {
  const history = JSON.parse(text);
  const row = (entry) => `      { ${Object.entries(entry).map(([key, value]) => `"${key}": ${JSON.stringify(value)}`).join(", ")} }`;
  const layout = () => `{\n  "version": ${history.version},\n  "plugins": {\n${Object.entries(history.plugins).map(([name, rows]) => `    "${name}": [\n${rows.map(row).join(",\n")}\n    ]`).join(",\n")}\n  }\n}\n`;
  if (layout() !== text) throw new Stop(`${HISTORY} isn't laid out as expected: add v${version}'s rows by hand`);
  for (const { name, version: pinned, artifacts } of pin.plugins) {
    const artifact = artifacts["macos-arm64"]?.sha256;
    if (artifact) (history.plugins[name] ??= []).push({ release: `v${version}`, version: pinned, artifact });
  }
  return layout();
}

export function planScript(workflow) {
  const block = /\n {6}- id: plan\n[\s\S]*?\n {8}run: \|\n((?: {10}.*\n|\n)+)/.exec(workflow)?.[1];
  if (!block) throw new Stop("release.yml has no preflight plan step to check with");
  return block.replace(/^ {10}/gm, "");
}

async function survey(io, wanted, issue) {
  const steps = [];
  const done = (name, detail) => void steps.push({ name, state: "done", detail });
  const end = (name, state, detail, extra) => steps.push({ name, state, detail, ...extra });
  const local = (...argv) => {
    const { status, stdout, stderr } = io.exec(argv);
    if (status !== 0) throw new Stop(`${argv.join(" ")} failed: ${stderr.trim()}`);
    return stdout.trimEnd();
  };
  const retried = async (attempt) => {
    for (let turn = 1; ; turn++) {
      const { problem, value } = await attempt();
      if (!problem) return value;
      if (turn === 3) throw new Stop(`no answer after 3 tries, so this stops rather than guess: ${problem}`);
      await io.sleep(turn * (/rate limit/i.test(problem) ? 20_000 : 2000));
    }
  };
  const github = (path, jq, { missing = false, all = false } = {}) => retried(() => {
    const { status, stdout, stderr } = io.exec(["gh", "api", ...(all ? ["--paginate"] : []), path, "--jq", jq]);
    if (status !== 0) return missing && stderr.includes("HTTP 404") ? { value: [] } : { problem: `GitHub: ${stderr.trim()}` };
    return { value: stdout.split("\n").filter(Boolean).map((line) => JSON.parse(line)) };
  });
  const page = (url) => retried(async () => {
    const answer = await io.fetch(url).catch((error) => ({ status: 599, text: error.message }));
    return answer.status >= 500 ? { problem: `${url}: HTTP ${answer.status} ${answer.text.slice(0, 200)}` } : { value: answer };
  });
  const versionIn = (text) => versionSettings(text, "ARDIA_VERSION").distinct[0];
  const newestMain = async () => (await github(`${API}/commits/main`, "{sha}"))[0].sha;
  const listRuns = (query) => github(`${API}/actions/workflows/release.yml/runs?${query}`, ".workflow_runs[] | {id, status, conclusion, title: .display_title, sha: .head_sha, branch: .head_branch}");
  const newestRuns = () => listRuns("per_page=50");
  const releaseRuns = async () => {
    const runs = await newestRuns();
    for (const status of ["in_progress", "queued", "waiting", "requested", "pending"]) runs.push(...(await listRuns(`status=${status}&per_page=20`)));
    return [...new Map(runs.map((run) => [run.id, run])).values()];
  };
  const live = (run) => run.status !== "completed";
  const queued = async () => {
    const [count] = await github(`${API}/actions/runs?status=queued&per_page=1`, ".total_count");
    return count > 20 ? `. ${count} runs are queued in CI, so its jobs may wait for machines` : "";
  };
  const watch = (run) => ({ run: ["scripts/agent/ci-status", "--run", String(run.id), "--wait"] });

  const change = (argv, answers = [0]) => {
    io.say(`$ ${argv.join(" ")}`);
    const { status } = io.exec(argv, { write: true });
    if (!answers.includes(status)) throw new Stop(`${argv[0]} exited ${status}: read its output, then check ${SELF} before trying again`);
    return status;
  };
  const save = (path, text) => {
    io.say(`writing ${path}`);
    io.writeFile(path, text);
  };
  const startBranch = (branch) => {
    if (local("git", "status", "--porcelain", "--untracked-files=no")) throw new Stop("this checkout has uncommitted changes: use a clean one");
    change(["git", "switch", "-c", branch, main]);
  };
  const openPull = (branch, title, files, body) => {
    if (local("git", "status", "--porcelain", "--", ...files)) {
      change(["git", "add", "--", ...files]);
      change(["git", "commit", "-m", title, "--", ...files]);
    }
    const others = local("git", "diff", "--name-only", `${main}...HEAD`).split("\n").filter((file) => file && !files.includes(file));
    if (others.length) throw new Stop(`this branch also changes ${others.join(", ")}: the PR may only hold ${files.join(", ")}`);
    change(["git", "push", "origin", `HEAD:refs/heads/${branch}`]);
    change(["gh", "api", `${API}/pulls`, "-f", `title=${title}`, "-f", `head=${branch}`, "-f", "base=main", "-f", `body=${body}\n\nCloses #${issue}`]);
  };
  const openIssue = async () => {
    if (!issue) throw new Stop("every PR closes an issue: add --issue <the release issue's number>");
    const [{ state }] = await github(`${API}/issues/${issue}`, "{state}");
    if (state === "closed") change(["gh", "api", "-X", "PATCH", `${API}/issues/${issue}`, "-f", "state=open"]);
  };
  const dispatch = (title, inputs) => ({
    run: ["gh", "api", "-X", "POST", `${API}/actions/workflows/release.yml/dispatches`, "-f", "ref=main", ...Object.entries({ version, windows: true, linux: true, ...inputs }).flatMap(([name, value]) => ["-f", `inputs[${name}]=${value}`])],
    async act() {
      const before = await releaseRuns();
      const other = before.find(live);
      if (other) throw new Stop(`Release run ${other.id} (${other.title}) is live: nothing was dispatched`);
      if ((await newestMain()) !== main) throw new Stop("main moved during the checks: nothing was dispatched, run this again");
      io.say(`$ ${this.run.join(" ")}`);
      const accepted = io.exec(this.run, { write: true }).status === 0;
      let others = [];
      for (let turn = 0; turn < 8; turn++) {
        await io.sleep(5000);
        others = (await newestRuns()).filter(({ id }) => !before.some((run) => run.id === id));
        const started = others.find((run) => run.title === title && run.branch === "main" && run.sha === main);
        if (started) return io.say(`Release run ${started.id} started`);
      }
      if (others.length) throw new Stop(`it is uncertain whether this started a run: ${others.map(({ id, title: name }) => `${id} (${name})`).join(", ")} is new, but isn't the one asked for. Look at the Actions page before trying again`);
      throw new Stop(accepted ? "GitHub took it but lists no new run after 40 s: look at the Actions page before trying again, or two may run" : "GitHub refused it and no run started, often because of its burst limit: wait a minute and run this again");
    },
  });

  function benchProblems() {
    const { status, stdout } = io.exec(["ssh", "-o", "ConnectTimeout=8", "-o", "BatchMode=yes", BENCH, BENCH_STATE]);
    const [user, builds, free, load, minutes] = stdout.trim().split("\n");
    const problems = status !== 0 || !minutes ? [`${BENCH} doesn't answer over ssh`] : [
      ["root", "loginwindow"].includes(user) && `nobody is logged in at ${BENCH}'s screen`,
      Number(builds) > 0 && `${builds} compilers are running`,
      Number(free) < 20 && `only ${free} GB is free`,
      Number(load) > 4 && `its load is ${load}`,
      Number(minutes) < 10 && `it started ${minutes} minutes ago`,
    ].filter(Boolean);
    end("bench Mac", problems.length ? "problem" : "done", problems.length ? `the speed gate can't run yet: ${problems.join(", ")}` : `${BENCH} is ready for the speed gate`);
    return problems.join(", ");
  }

  async function notesAhead() {
    const notes = local("git", "show", `${main}:${NOTES}/${version}.md`);
    let written = "";
    for (const [, number] of local("git", "log", "--format=%s", main, "--", `${NOTES}/${version}.md`).matchAll(/\(#(\d+)\)$/gm)) {
      const [{ body }] = await github(`${API}/pulls/${number}`, "{body}");
      written += `${(body ?? "").split("<!--")[0].replace(/^closes #\d+.*$/gim, "")}\n`;
    }
    const named = [...new Set([...written.matchAll(/#(\d+)\b/g), ...notes.matchAll(/\/pull\/(\d+)\b/g)].map((match) => match[1]))];
    const onMain = local("git", "log", "--format=%s", main);
    const missing = [];
    for (const number of named.filter((candidate) => !onMain.includes(`(#${candidate})`))) {
      const [item] = await github(`${API}/issues/${number}`, "{title, state, pull: (.pull_request != null), merged: (.pull_request.merged_at != null)}", { missing: true });
      if (item?.pull && (item.state === "open" || item.merged)) missing.push(`#${number} (${item.title})`);
    }
    if (missing.length) return end("notes", "blocked", `they describe work that isn't on main: ${missing.join(", ")}. Merge it, or take it out of the notes`);
    return done("notes", `no PR named in them, or in the PRs that wrote them, is missing from main (${named.length} named, ${notes.match(/^- /gm)?.length ?? 0} items: check the others by hand)`);
  }

  function enginesMissing() {
    const tables = pulls.find(({ ref }) => ref.startsWith("engine-tables/"));
    if (tables) return end("engines", "waiting", `PR #${tables.number} adds published engines: it needs a review by hand and its turn in the Land queue, so start now`);
    const missing = Object.entries(ENGINES).flatMap(([platform, files]) => {
      const key = local("engine/engine-key.sh", "--platform", platform, main);
      return files.filter((file) => {
        const text = local("git", "show", `${main}:${file}`);
        return file.endsWith(".json") ? JSON.parse(text).key !== key : !text.split("\n").some((line) => line.startsWith(`${key}\t`));
      });
    });
    if (missing.length) return end("engines", "waiting", `main's engine isn't in ${missing.join(", ")}: wait for Engine CI on main and its engine-tables PR`);
    return done("engines", "published for all six targets");
  }

  async function refused(name, from = "") {
    if (local("git", "rev-parse", "HEAD") !== main) return end(name, "blocked", "the checks read this checkout, which isn't at main's newest commit", { run: ["git", "checkout", "--detach", main] });
    if (local("git", "status", "--porcelain", "--untracked-files=no")) return end(name, "blocked", "the checks read this checkout, which has uncommitted changes: use a clean one");
    if (local("git", "rev-parse", "--is-shallow-repository") === "true") return end(name, "blocked", "the checks need the whole history, and this checkout is shallow", { run: ["git", "fetch", "--unshallow", "origin"] });
    const [gpui] = from ? [] : await github(`${API}/actions/workflows/gpui.yml/runs?branch=main&event=push&per_page=1`, ".workflow_runs[] | {id, status, sha: .head_sha}");
    if (gpui && live(gpui)) return end(name, "waiting", `main's GPUI run for ${gpui.sha.slice(0, 10)} hasn't finished. A merge that changes the app starts this wait again, so hold merges`, watch(gpui));
    const script = planScript(io.readFile(".github/workflows/release.yml"));
    const env = { VERSION: version, DRY_RUN: String(!from), FROM_RUN: String(from), GPUI_REF: "", IPHONE: "false", LINUX_REQUESTED: "true", WINDOWS_REQUESTED: "true", GITHUB_REPOSITORY: REPO, GITHUB_SHA: main, RELEASE_PREFLIGHT_WAIT_BUDGET: "0" };
    const problem = await retried(() => {
      const { status, stdout, stderr } = io.plan(script, env);
      if (status === 0) return { value: "" };
      const said = [...stdout.matchAll(/^::error::(.*)$/gm)].map((match) => match[1]).join("; ") || stderr.trim() || `exit ${status}`;
      return /couldn't (read|ask|list|compare|fetch)/.test(said) ? { problem: said } : { value: said };
    });
    return problem ? end(name, problem.includes("still has checks running") ? "waiting" : "blocked", problem) : done("main's checks", "release.yml's own preflight passes");
  }

  const failedJobs = async (run) => (await github(`${API}/actions/runs/${run.id}/jobs?per_page=100`, ".jobs[] | {name, conclusion}", { all: true })).filter(({ conclusion }) => !["success", "skipped", "neutral"].includes(conclusion)).map(({ name, conclusion }) => `${name} (${conclusion})`).join(", ");
  const failedRun = async (name, run) => end(name, "blocked", `run ${run.id} ended ${run.conclusion}: ${(await failedJobs(run)) || "no job says why"}. Read the logs; rerun them yourself if the nightly isn't at fault`, { run: ["gh", "run", "rerun", String(run.id), "-R", REPO, "--failed"] });

  async function prepare() {
    const [branch, notes] = [`release/prep-${version}`, `${NOTES}/${version}.md`];
    const pull = pulls.find(({ ref, title }) => ref === branch || title.includes(version));
    if (pull) return benchProblems(), done("notes and bump", `on ${branch}`), end("bump PR", "waiting", `PR #${pull.number} has to be reviewed and merged by a person`);
    benchProblems();
    if (versionIn(io.readFile("version.env")) !== version) {
      if (enginesMissing()) return;
      return end("notes and bump", "next", `writes the bump on a new branch ${branch}, and ${notes} to fill in when there is none`, {
        act() {
          startBranch(branch);
          save("version.env", mainEnv.replace(/^ARDIA_VERSION=.*$/m, `ARDIA_VERSION=${version}`).replace(/^ARDIA_BUILD=(\d+)$/m, (_, build) => `ARDIA_BUILD=${Number(build) + 1}`));
          save(HISTORY, historyWith(io.readFile(HISTORY), JSON.parse(io.readFile("apps/browser/official-plugins.json")), version));
          if (!io.exists(notes)) save(notes, `---\ndate: ${io.today()}\nheadline: "${PLACEHOLDER}: one dry, true sentence of 30 to 60 characters."\n---\n\n## Fixed\n\n- **${PLACEHOLDER}: what works again, from the user's side.** At most three plain sentences.\n`);
        },
      });
    }
    if (!io.exists(notes) || io.readFile(notes).includes(PLACEHOLDER)) return end("notes and bump", "blocked", `${notes} is still the skeleton: a person writes it (${NOTES}/README.md)`);
    const check = io.exec(["scripts/release/preflight.mjs", version, "--mode", "dry-run"]);
    if (check.status !== 0) return end("notes and bump", "blocked", check.stderr.trim());
    done("notes and bump", "written, and preflight.mjs passes");
    return end("bump PR", "next", `opens it from ${branch}; needs --issue <n>`, {
      async act() {
        await openIssue();
        openPull(branch, `Nightly ${version}`, ["version.env", HISTORY, notes], `Bumps Ardia to ${version} and adds its release notes. The dry run, speed gate and publish follow once this is on main.`);
      },
    });
  }

  async function cut(runs) {
    done("bump PR", "merged; reopen the release issue if that closed it");
    const builtHere = (run) => run.title === "macOS release dry run" && run.branch === "main" && run.conclusion !== "cancelled" && versionIn(io.exec(["git", "show", `${run.sha}:version.env`]).stdout) === version;
    const dry = runs.find(builtHere);
    const other = runs.find((run) => live(run) && run !== dry);
    const busy = (name) => end(name, "waiting", `Release run ${other.id} (${other.title}) is live, and only one may run`, watch(other));
    const failed = dry && !live(dry) && dry.conclusion !== "success";
    if (failed && dry.sha === main) return failedRun("dry run", dry);
    if (!dry || failed) {
      benchProblems();
      if (enginesMissing() || (await notesAhead()) || (await refused("main's checks"))) return;
      if (other) return busy("dry run");
      return end("dry run", "next", `builds the candidate from ${main.slice(0, 10)}${failed ? `; run ${dry.id} failed on an older commit` : ""}${await queued()}`, dispatch("macOS release dry run", { dry_run: true }));
    }
    const artifacts = await github(`${API}/actions/runs/${dry.id}/artifacts?name=release-dmg&per_page=100`, ".artifacts[] | {id, expired}");
    const artifact = Math.max(...artifacts.filter(({ expired }) => !expired).map(({ id }) => id));
    if (artifact < 0) return live(dry) ? end("dry run", "waiting", `run ${dry.id} is building; the speed gate can start once its DMG exists${await queued()}`, watch(dry)) : end("dry run", "blocked", `run ${dry.id} has no DMG left to publish`);
    const record = `dist/${version}-gate/gate.json`;
    const gate = io.exists(record) ? JSON.parse(io.readFile(record)) : null;
    const judged = gate?.run === dry.id && gate.artifact === artifact;
    if (judged && gate.exit !== 0) return end("speed gate", "blocked", `it failed for run ${dry.id} (dist/${version}-gate/verdict.md). The owner has to decide; this command never publishes over it`);
    if (judged && live(dry)) return end("dry run", "waiting", `the speed gate passed, but run ${dry.id} hasn't finished`, watch(dry));
    const odd = live(dry) ? "" : await failedJobs(dry);
    end("dry run", live(dry) ? "running" : "done", `run ${dry.id}${odd ? `; these jobs failed without failing it, read them: ${odd}` : ""}`);
    if (!judged) {
      const unready = benchProblems();
      if (unready) return end("speed gate", "blocked", `${unready}. A person has to sort that out on ${BENCH} first`);
      const run = [`${SKILL}/nightly-gate.sh`, version, String(dry.id)];
      return end("speed gate", "next", `${gate ? `the last verdict is for another candidate (run ${gate.run}); this one` : "this candidate"} needs about 15 minutes on ${BENCH}: build nothing there and copy nothing to it meanwhile`, {
        run,
        act() {
          const exit = change(run, [0, 1]);
          save(record, `${JSON.stringify({ run: dry.id, artifact, exit })}\n`);
          if (exit === 1) throw new Stop("the speed gate failed: don't publish, the owner has to decide");
        },
      });
    }
    done("speed gate", `passed for run ${dry.id}`);
    if (other) return busy("publish");
    if (await refused("publish", dry.id)) return;
    return end("publish", "next", `ships run ${dry.id}'s files to everyone on Nightly${await queued()}`, { ...dispatch(`Publish macOS release ${version}`, { dry_run: false, from_run: dry.id }), flag: "--publish" });
  }

  async function aftercare() {
    done("publish", `v${version} is on GitHub`);
    for (const name of ["appcast.xml", "appcast-x86_64.xml"]) {
      const feed = await page(`https://ardia.dev/${name}`);
      if (feed.status !== 200 || !feedFacts(feed.text, version)?.listed) return end("live feeds", "blocked", `ardia.dev/${name} doesn't list ${version}: see Feed recovery in .agents/guides/releasing-reference.md`);
    }
    const windows = await page(`https://github.com/${REPO}/releases/latest/download/windows-update-nightly.feed`);
    if (windows.status !== 200 || !windows.text.includes(`{"version":"${version}",`)) return end("live feeds", "blocked", `the Windows feed doesn't offer ${version}: see step 5e of .agents/skills/release/SKILL.md`);
    const story = await page(`https://ardia.dev/release-notes/${version}/`);
    if (story.status !== 200) return end("live feeds", "waiting", `https://ardia.dev/release-notes/${version}/ answers ${story.status}: check the Deploy workflow`);
    done("live feeds", "both Mac feeds and the Windows feed offer it, and its notes page is up");
    const [cask] = await github("repos/ardia-browser/homebrew-tap/contents/Casks/ardia@nightly.rb", "{content}");
    const run = [`${SKILL}/update-tap.sh`, version];
    if (!Buffer.from(cask.content, "base64").toString().includes(`\n  version "${version}"\n`)) return end("Homebrew tap", "next", "CI has no token for the tap, so it is updated from here", { run, act: () => change(run) });
    done("Homebrew tap", `ardia@nightly is ${version}`);
    const [arch] = await github(`${API}/actions/workflows/arch.yml/runs?event=workflow_dispatch&per_page=20`, `[.workflow_runs[] | select(.display_title == "Publish ardia-bin ${version}")][0] // empty | {id, status, conclusion}`);
    if (!arch) return end("Arch packages", "blocked", "arch.yml has no run for it: start that workflow by hand with this version");
    if (live(arch)) return end("Arch packages", "waiting", `run ${arch.id} is adding them`, watch(arch));
    if (arch.conclusion !== "success") return failedRun("Arch packages", arch);
    done("Arch packages", `added by run ${arch.id}`);
    const [base, count] = version.split("-nightly.");
    const earlier = `${base}-nightly.${count - 1}`;
    const files = async (name) => (await github(`${API}/releases/tags/v${name}`, "[.assets[].name]", { missing: true }))[0]?.filter((file) => !file.endsWith(".delta")) ?? [];
    const [now, then] = [await files(version), await files(earlier)];
    const lost = then.map((file) => file.replaceAll(earlier, version).replaceAll(earlier.replace("-", ""), version.replace("-", ""))).filter((file) => !now.includes(file));
    if (lost.length) return end("release files", "blocked", `${earlier} had these and it doesn't: ${lost.join(", ")}`);
    done("release files", then.length ? `all ${now.length} there, none that ${earlier} had is missing` : `${now.length} there; no ${earlier} to compare with, so check them by hand`);
    const pinned = (read) => {
      const [release, nix] = PINS.map((file) => JSON.parse(read(file)));
      return release.linux === version && release.windows === version && nix.version === version;
    };
    const branch = `release/site-${version}`;
    const pull = pulls.find(({ ref, title }) => ref === branch || (/downloads/i.test(title) && title.includes(version)));
    if (!pinned((file) => local("git", "show", `${main}:${file}`))) {
      if (pull) return end("site downloads", "waiting", `PR #${pull.number} has to be reviewed and merged by a person`);
      return end("site downloads", "next", `opens a PR from ${branch} with the Linux, Windows and Nix downloads; needs --issue <n>`, {
        run: [`${SKILL}/site-version.mjs`, version],
        async act() {
          await openIssue();
          startBranch(branch);
          change(this.run);
          if (!pinned(io.readFile)) throw new Stop(`${PINS.join(" and ")} don't all name ${version}: check the release has its Linux and Windows files`);
          openPull(branch, `Site: desktop downloads ${version}`, PINS, `Points the site's Linux and Windows downloads and the Nix package at ${version}.`);
        },
      });
    }
    done("site downloads", `Linux, Windows and Nix are at ${version} on main`);
    const merged = local("git", "log", "-1", "--format=%H", main, "--", ...PINS);
    const deploys = (await github(`${API}/actions/workflows/deploy.yml/runs?branch=main&per_page=30`, ".workflow_runs[] | {id, status, conclusion, sha: .head_sha}")).filter(({ sha }) => io.exec(["git", "merge-base", "--is-ancestor", merged, sha]).status === 0);
    for (const run of deploys.filter((candidate) => !live(candidate)).slice(0, 5)) {
      const [job] = await github(`${API}/actions/runs/${run.id}/jobs?per_page=100`, '.jobs[] | select(.name == "site / deploy") | {conclusion}');
      if (job?.conclusion === "success") return done("site deploy", `run ${run.id} put them live`);
    }
    const going = deploys.find(live);
    if (going) return end("site deploy", "waiting", `run ${going.id} hasn't finished`, watch(going));
    return end("site deploy", "blocked", `no deploy of the site has succeeded since ${merged.slice(0, 10)} put them on main: read the Deploy workflow's logs`, { run: ["gh", "api", "-X", "POST", `${API}/actions/workflows/deploy.yml/dispatches`, "-f", "ref=main", "-f", "inputs[service]=site"] });
  }

  const main = await newestMain();
  if (io.exec(["git", "cat-file", "-e", `${main}^{commit}`]).status !== 0) throw new Stop("this checkout doesn't have main's newest commit: run git fetch origin main");
  const mainEnv = io.exec(["git", "show", `${main}:version.env`]).stdout;
  const current = versionIn(mainEnv);
  const upcoming = nextNightly(current);
  const published = (await github(`${API}/releases/tags/v${current}`, "{id}", { missing: true })).length > 0;
  const pulls = await github(`${API}/pulls?state=open&sort=created&direction=desc&per_page=100`, ".[] | {number, title, ref: .head.ref}");
  const begun = channelOf(current) === "stable" || versionIn(io.readFile("version.env")) === upcoming || pulls.some(({ ref }) => ref === `release/prep-${upcoming}`);
  const version = wanted ?? (published && begun ? upcoming : current);
  if (channelOf(version) !== "nightly") throw new Stop(`main is at ${version}, a stable that isn't published: follow .agents/skills/release/SKILL.md`);
  if (version !== current && version !== upcoming) throw new Stop(`${version} is neither main's version (${current}) nor the next nightly (${upcoming})`);
  if (version === upcoming && !published) throw new Stop(`main is at ${current}, which isn't published yet: finish that one first`);
  if (version === upcoming) await prepare();
  else {
    const runs = await releaseRuns();
    const publishing = runs.find((run) => run.title === `Publish macOS release ${version}`);
    if (publishing && live(publishing)) end("publish", "waiting", `run ${publishing.id} is publishing it`, watch(publishing));
    else if (publishing && publishing.conclusion !== "success") await failedRun("publish", publishing);
    else await (published ? aftercare() : cut(runs));
  }
  return { version, upcoming, main, steps, beforePublish: version === upcoming || !published };
}

export async function nightly(argv, io) {
  const say = (code, text) => (io.say(text), code);
  let values, positionals;
  try {
    ({ values, positionals } = parseArgs({ args: argv, allowPositionals: true, options: { go: { type: "boolean" }, publish: { type: "boolean" }, issue: { type: "string" }, help: { type: "boolean", short: "h" } } }));
    const status = positionals[0] === "status" && positionals.shift();
    if (positionals.length > 1 || [status, values.go, values.publish].filter(Boolean).length > 1 || !/^[1-9]\d*$/.test(values.issue ?? "1")) throw new Error("these arguments don't go together");
  } catch (error) {
    return say(64, `error: ${error.message}\n${USAGE}`);
  }
  if (values.help) return say(0, USAGE);
  const [wanted] = positionals;
  if (values.publish && !wanted) return say(64, "publishing needs the version by name: scripts/release/nightly.mjs <version> --publish");
  if (wanted && channelOf(wanted) !== "nightly") return say(64, `${wanted} isn't a nightly (<next stable>-nightly.<n>): a stable follows .agents/skills/release/SKILL.md`);
  try {
    const { version, upcoming, main, steps, beforePublish } = await survey(io, wanted, values.issue);
    const last = steps.at(-1);
    io.say(`Nightly ${version}, main at ${main.slice(0, 10)}`);
    for (const { name, state, detail } of steps) io.say(`  ${state.padEnd(8)} ${name.padEnd(15)} ${detail}`);
    if (last.state === "done") return say(0, `${version} is published and checked. ${upcoming} needs the owner's word; then: ${SELF} ${upcoming} --go`);
    io.say(`  later    ${STEPS.slice(STEPS.indexOf(last.name) + 1).filter((name) => !steps.some((step) => step.name === name)).join(", ") || "nothing"}`);
    if (last.run) io.say(`${last.act ? "It will run" : "Run"}: ${last.run.join(" ")}`);
    if (last.state === "waiting") return say(75, `Waiting at ${last.name}: run ${SELF} ${version} again later`);
    if (last.state === "blocked") return say(1, `Stopped at ${last.name}: run ${SELF} ${version} again once that is settled`);
    if (beforePublish) io.say(`A nightly needs the owner's word: go on only if they asked for ${version}`);
    const flag = last.flag ?? "--go";
    if (!values.go && !values.publish) return say(0, `Next: ${SELF} ${version} ${flag}`);
    if (!values[flag.slice(2)]) return say(1, `Nothing was done: the next step is ${last.name}, which needs ${flag}`);
    await last.act();
    return say(0, `Done: ${last.name}. Run ${SELF} ${version} for what comes next`);
  } catch (error) {
    if (!(error instanceof Stop)) throw error;
    return say(1, `Stopped: ${error.message}`);
  }
}

function exec(argv, { write = false, env } = {}) {
  const { status, stdout, stderr, error } = spawnSync(argv[0], argv.slice(1), { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 26, stdio: write ? "inherit" : ["ignore", "pipe", "pipe"], env: { ...process.env, ...env } });
  return { status, stdout: stdout ?? "", stderr: error?.message ?? stderr ?? "" };
}

export const realIo = {
  exec,
  sleep,
  say: console.log,
  today: () => new Date().toLocaleDateString("en-CA"),
  exists: (path) => existsSync(join(ROOT, path)),
  readFile: (path) => readFileSync(join(ROOT, path), "utf8"),
  writeFile(path, text) {
    mkdirSync(dirname(join(ROOT, path)), { recursive: true });
    writeFileSync(join(ROOT, path), text);
  },
  async fetch(url) {
    const response = await fetch(url, { signal: AbortSignal.timeout(20_000) });
    return { status: response.status, text: await response.text() };
  },
  plan(script, env) {
    const temp = mkdtempSync(join(tmpdir(), "nightly-plan-"));
    try {
      return exec(["bash", "-c", script], { env: { ...env, RUNNER_TEMP: temp, GITHUB_OUTPUT: join(temp, "out"), GITHUB_STEP_SUMMARY: join(temp, "summary") } });
    } finally {
      rmSync(temp, { recursive: true, force: true });
    }
  },
};

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  process.exitCode = await nightly(process.argv.slice(2), realIo);
}
