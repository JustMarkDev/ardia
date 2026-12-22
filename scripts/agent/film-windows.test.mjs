import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./film-windows", import.meta.url));
const driver = readFileSync(new URL("../windows/film-gpui.ps1", import.meta.url), "utf8");
const workflow = readFileSync(new URL("../../.github/workflows/film-windows.yml", import.meta.url), "utf8");
const parse = (scenario) => {
  const code = `
import importlib.machinery, importlib.util, json, sys
sys.dont_write_bytecode = True
loader = importlib.machinery.SourceFileLoader("film", ${JSON.stringify(script)})
film = importlib.util.module_from_spec(importlib.util.spec_from_loader("film", loader))
loader.exec_module(film)
if sys.argv[1:] == ["verbs"]:
    print(json.dumps(sorted(film.VALUES)))
else:
    try:
        print(json.dumps(film.parse_scenario(sys.stdin.read())))
    except ValueError as problem:
        print(json.dumps(str(problem)))
`;
  const done = spawnSync("python3", ["-c", code, ...(scenario === undefined ? ["verbs"] : [])], { encoding: "utf8", input: scenario ?? "" });
  assert.equal(done.status, 0, done.stderr);
  return JSON.parse(done.stdout);
};

test("a scenario reads one step per line and keeps JSON and spaces whole", () => {
  assert.deepEqual(parse('setting mouseShortcuts {"a b": ["mouse:middle"]}\n\nkey ctrl+shift+l\nclick 95,400 middle\ntype two words\n'), [
    ["setting", 'mouseShortcuts {"a b": ["mouse:middle"]}'],
    ["key", "ctrl+shift+l"],
    ["click", "95,400 middle"],
    ["type", "two words"],
  ]);
});

test("a scenario that can't run is refused before a runner starts, with its line", () => {
  assert.match(parse("wait 1\njump 3"), /^line 2: no step called jump/);
  assert.match(parse("click here"), /^line 1: click can't take 'here'/);
  assert.match(parse("click 1,2 side"), /click can't take/);
  assert.match(parse("control run {command: x}"), /^line 1: control needs JSON/);
  assert.match(parse("shot ../out"), /shot can't take/);
  assert.match(parse("wait 100\nwait 100"), /keep it under 180 s/);
  assert.match(parse("setting theme 1"), /no steps to film/);
});

test("the Windows driver runs every step the script accepts, and no other", () => {
  const block = driver.slice(driver.indexOf("switch ($verb) {"), driver.indexOf("default { throw"));
  const handled = [...block.matchAll(/^\s+"([a-z]+)" \{/gm)].map(([, verb]) => verb).sort();
  assert.deepEqual(handled, parse());
});

test("each side runs the engine its own commit pins, read before the engine is fetched", () => {
  const pinned = workflow.indexOf("contents/scripts/windows/engine/prebuilt.json?ref=$($build.sha)");
  assert.ok(pinned > 0 && pinned < workflow.indexOf("fetch-engine.ps1 -Cpu"));
});

test("filming a branch runs main's workflow and driver, never the branch's own", (t) => {
  const root = mkdtempSync(join(tmpdir(), "film-windows-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const [origin, clone] = [join(root, "origin.git"), join(root, "clone")];
  const ran = (command, args, cwd) => spawnSync(command, args, { cwd, encoding: "utf8" });
  const git = (cwd, ...args) => {
    const done = ran("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", ...args], cwd);
    assert.equal(done.status, 0, done.stderr);
    return done.stdout.trim();
  };
  const files = [".github/workflows/film-windows.yml", "scripts/windows/film-gpui.ps1"];
  const write = (text) => files.forEach((file) => writeFileSync(join(clone, file), text));
  const commit = () => ran("python3", ["-c", `
import importlib.machinery, importlib.util, os, sys
sys.dont_write_bytecode = True
os.environ.update({f"GIT_{who}_{what}": "t@example.com" for who in ("AUTHOR", "COMMITTER") for what in ("NAME", "EMAIL")})
loader = importlib.machinery.SourceFileLoader("film", "scripts/agent/film-windows")
film = importlib.util.module_from_spec(importlib.util.spec_from_loader("film", loader))
loader.exec_module(film)
print(film.scratch_commit("wait 1\\n", {"before": {}, "after": {}}))
`], clone);
  git(root, "init", "-q", "--bare", "-b", "main", origin);
  git(root, "init", "-q", "-b", "main", clone);
  for (const folder of [".github/workflows", "scripts/windows", "scripts/agent"]) mkdirSync(join(clone, folder), { recursive: true });
  copyFileSync(script, join(clone, "scripts/agent/film-windows"));
  git(clone, "remote", "add", "origin", origin);
  git(clone, "add", ".");
  git(clone, "commit", "-qm", "main without a recorder");
  git(clone, "push", "-q", "origin", "main");
  assert.match(commit().stderr, /main has no \.github\/workflows\/film-windows\.yml yet/);
  write("trusted");
  git(clone, "add", ".");
  git(clone, "commit", "-qm", "main");
  git(clone, "push", "-q", "origin", "main");
  git(clone, "checkout", "-qb", "someone-elses-pr");
  write("untrusted");
  git(clone, "commit", "-qam", "pr");
  const made = commit();
  assert.equal(made.status, 0, made.stderr);
  const scratch = made.stdout.trim();
  for (const file of files) assert.equal(git(clone, "show", `${scratch}:${file}`), "trusted");
  assert.equal(git(clone, "show", `${scratch}:film-windows/scenario.txt`), "wait 1");
  assert.equal(git(clone, "rev-parse", `${scratch}^`), git(clone, "rev-parse", "main"));
});

test("help names every step", () => {
  const help = spawnSync("python3", [script, "--help"], { encoding: "utf8" }).stdout;
  for (const verb of parse()) assert.match(help, new RegExp(`\\b${verb}\\b`), verb);
});
