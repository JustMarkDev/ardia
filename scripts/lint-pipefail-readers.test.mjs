import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, findEarlyReaders, findMaskedChecks, findSharedDownloads, findStdinModuleArguments, lintRepository } from "./lint-pipefail-readers.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

const strict = "#!/usr/bin/env bash\nset -euo pipefail\n";
const found = (body, path = "scripts/example.sh") => findEarlyReaders(path, strict + body).map((finding) => finding.kind);

test("readers that stop early are found under pipefail", () => {
  for (const body of [
    "if printf '%s\\n' \"$x\" | grep -q y; then :; fi\n",
    "printf '%s\\n' \"$x\" | grep -qvx y || echo no\n",
    "ls | grep -E -q '^a'\n",
    "ls | grep --quiet a\n",
    "ls | grep -m1 a\n",
    "first=\"$(ls | head -1)\"\n",
    "first=\"$(ls | head -n 3)\"\n",
    "ls | sed 1q\n",
    "ls | awk '{ print; exit }'\n",
    "ls | awk -F '\\t' -v u=x '$1 == u { print; exit }'\n",
    "ls | awk 'NR > 3 { exit } { print }'\n",
    "ls | sed '/x/q'\n",
    "ls | sed -n '/x/{p;q}'\n",
    "ls | sed q\n",
    "ls | sed -e 's/a/b/' -e '1q'\n",
    "ls | sed -E '/a|b/q'\n",
    "ls | sed 's/|//;1q'\n",
    "ls | sed --expression=1q\n",
    "ls | sed -e1q\n",
    "printf '%s\\n' \"$large\" \\\\| head -1\n",
    "ls | read first\n",
    "ls |\n  grep -q a\n",
    "ls \\\n  | head -1\n",
    "ls |& head -1\n",
    'echo "$(ls | head -1)"\n',
    "x=`ls | head -1`\n",
    "(cd /tmp && ls | grep -q a)\n",
    "check='\nset -euo pipefail\nls | head -1\n'\ndocker run img bash -c \"$check\"\n",
    "check='\nset -euo pipefail\necho \"don'\"'\"'t\"\nls | head -1\n'\n",
  ]) {
    assert.equal(found(body).length, 1, body);
  }
});

test("readers that read everything, and lines that only look like pipes, are left alone", () => {
  for (const body of [
    "grep -q y <<<\"$x\"\n",
    "grep -q y file.txt\n",
    "ls | grep y >/dev/null\n",
    "ls | grep -c y\n",
    "ls | awk 'NR == 1'\n",
    "ls | awk 'NR == 1 && /a/ { found = 1 } END { exit !found }'\n",
    "[ \"$(ls | awk '{ print $1 }')\" = x ] || { echo no; exit 1; }\n",
    "true || head -1 file\n",
    "ls |& tee log\n",
    "# ls | grep -q a\n",
    "ls | sort | tail -1\n",
    "ls || grep -q a file\n",
    "echo \\| head -1\n",
    "ls | awk 'END { if (NR) { print NR } exit 0 }'\n",
    "ls | awk '{ print \"exit\" }'\n",
    "ls | sed 's/q//'\n",
    "ls | sed -n 's/.*SHA: //p'\n",
    "ls | sed '$d'\n",
    "ls | sed 's/|//'\n",
    "ls | sed --expression='s/a/b/'\n",
  ]) {
    assert.deepEqual(found(body), [], body);
  }
});

test("text that only shows a pipeline is flagged too, since the check reads text rather than parsing shell", () => {
  for (const body of [
    'echo "example | head -1"\n',
    "echo 'run ls | grep -q a first'\n",
    "cat <<'EOF'\nls | grep -q a\nEOF\n",
    "cat <<EOF\n$(printf x | head -1)\nEOF\n",
    "printf '%s\\n' $'don\\'t # literal'; ls | head -1\n",
  ]) {
    assert.equal(found(body).length, 1, body);
  }
});

test("only scripts that turn pipefail on are judged", () => {
  assert.deepEqual(findEarlyReaders("scripts/plain.sh", "#!/bin/sh\nls | grep -q a\n"), []);
  assert.deepEqual(findEarlyReaders("scripts/no-extension", "#!/usr/bin/env bash\nset -eo pipefail\nls | head -1\n").length, 1);
  assert.deepEqual(findEarlyReaders("scripts/notes.md", "set -o pipefail\nls | head -1\n"), []);
  assert.equal(findEarlyReaders(".github/workflows/x.yml", "defaults:\n  run:\n    shell: bash\nsteps:\n  - run: ls | grep -q a\n").length, 1);
  assert.deepEqual(findEarlyReaders(".github/workflows/x.yml", "steps:\n  - run: ls | grep -q a\n"), []);
  assert.equal(findEarlyReaders(".github/workflows/x.yml", "jobs:\n  a:\n    steps:\n      - run: 'ls | head -1'\n        shell: bash\n").length, 1);
  const blockStep = "defaults:\n  run:\n    shell: bash\nsteps:\n  - name: wait\n    run: |\n      grep -q ready status.txt\n      ls | head -1\n    env:\n      A: \"don't | head -1\"\n";
  assert.deepEqual(findEarlyReaders(".github/workflows/x.yml", blockStep).map((finding) => finding.line), [8]);
});

test("an early reader turns a match into a failure under pipefail, and reading everything does not", () => {
  const hits = (pipeline) =>
    spawnSync("bash", ["-c", `set -o pipefail\nhits=0\nfor n in $(seq 1 20); do if ${pipeline}; then hits=$((hits + 1)); fi; done\necho "$hits"\n`], {
      encoding: "utf8",
    }).stdout.trim();
  assert.equal(hits("yes first | grep -q '^first$'"), "0");
  assert.equal(hits("printf 'first\\n%.0s' $(seq 1 3000) | grep '^first$' >/dev/null"), "20");
});

const masked = (body, path = "scripts/example.sh") => findMaskedChecks(path, strict + body).map((finding) => finding.text);
const step = (run, after = "      - run: echo next\n") => `jobs:\n  a:\n    steps:\n${run}${after}`;

test("a program on the left of && is found when set -e would carry on past its failure", () => {
  const original = "case \"$check\" in\n  lint)\n    scripts/lint-patterns.sh --test && node scripts/lint-render-reach.mjs ;;\n  test) cargo test ;;\nesac\n";
  assert.deepEqual(masked(original), ["scripts/lint-patterns.sh --test && node scripts/lint-render-reach.mjs ;;"]);
  for (const body of [
    "node a.mjs && node b.mjs\necho done\n",
    "node a.mjs &&\n  node b.mjs\necho done\n",
    "node a.mjs \\\n  --flag && echo ok\necho done\n",
    "FOO=1 cargo test && echo ok\necho done\n",
    '"$root/scripts/check.sh" && echo ok\necho done\n',
    "if true; then\n  python3 a.py && echo ok\nfi\n",
  ])
    assert.equal(masked(body).length, 1, body);
  assert.equal(findMaskedChecks(".github/workflows/a.yml", step("      - run: |\n          node a.mjs && node b.mjs\n          echo done\n")).length, 1);
});

test("a && whose failure is seen, handled or only recorded is left alone", () => {
  for (const body of [
    "node a.mjs\nnode b.mjs\n",
    "node a.mjs && node b.mjs\n",
    "node a.mjs && node b.mjs || exit 1\necho done\n",
    "node a.mjs && ready=1\necho done\n",
    "if node a.mjs && node b.mjs; then echo ok; fi\necho done\n",
    "[ -f x ] && node a.mjs\necho done\n",
    "root=$(cd \"$here/..\" && pwd)\necho done\n",
    "run() {\n  node a.mjs && node b.mjs\n}\nrun\n",
    "(\n  node a.mjs && node b.mjs\n)\necho done\n",
    'node a.mjs "x && y"\necho done\n',
    "# node a.mjs && node b.mjs\necho done\n",
  ])
    assert.deepEqual(masked(body), [], body);
  assert.deepEqual(findMaskedChecks("scripts/example.sh", "#!/bin/bash\nnode a.mjs && node b.mjs\necho done\n"), []);
  assert.deepEqual(findMaskedChecks(".github/workflows/a.yml", step("      - run: node a.mjs && node b.mjs\n")), []);
  assert.deepEqual(findMaskedChecks(".github/workflows/a.yml", step("      - run: |\n          node a.mjs && node b.mjs\n")), []);
});

test("a background artifact download is found unless its folder names the artifact", () => {
  const shared = (body) => findSharedDownloads("scripts/example.sh", strict + body).length;
  assert.equal(shared('fetch() {\n  local name="$1" dest="$2"\n  gh run download "$RUN" -n "$name" -D "$dest" >"$name.log" 2>&1 &\n}\n'), 1);
  assert.equal(shared("gh run download 1 -n linux &\n"), 1);
  assert.equal(shared('gh run download 1 -n "$name" \\\n  -D dist &\n'), 1);
  assert.equal(shared('fetch() {\n  local name="$1"\n  local stage="$dl/out/$name"\n  gh run download "$RUN" -n "$name" -D "$stage" >"$name.log" 2>&1 &\n}\n'), 0);
  assert.equal(shared('gh run download 1 --name linux --dir "$tmp/linux" &\n'), 0);
  assert.equal(shared('gh run download 1 -n "$name" -D "$dest" >"$name.log" 2>&1\n'), 0);
  assert.equal(shared('gh run download 1 -n "$name" -D "$dest" && echo ok\n'), 0);
});

test("a script on node's stdin is found when it takes - for its first argument", () => {
  const misread = (body) => findStdinModuleArguments("scripts/example.sh", strict + body).length;
  assert.equal(misread("node --input-type=module - \"$dir\" <<'JS'\nconst [dir] = process.argv.slice(1);\nJS\n"), 1);
  assert.equal(misread("node - \"$dir\" <<'JS'\nconst dir = process.argv[1];\nJS\n"), 1);
  assert.equal(misread("node --input-type=module - \"$dir\" <<'JS'\nconst [dir] = process.argv.slice(2);\nJS\n"), 0);
  assert.equal(misread("node -e 'console.log(process.argv.slice(1))' \"$dir\"\n"), 0);
  const seen = spawnSync("node", ["-", "folder"], { input: "console.log(process.argv[1], process.argv[2])", encoding: "utf8" }).stdout.trim();
  assert.equal(seen, "- folder");
});

test("bash carries on past the pattern the check finds and stops at the shapes it allows", () => {
  const status = (body) => spawnSync("bash", ["-c", `${strict}${body}`], { encoding: "utf8" }).status;
  assert.equal(status("case x in\n  x) false && true ;;\nesac\ntrue\n"), 0);
  assert.equal(status("false && true\ntrue\n"), 0);
  assert.notEqual(status("false\ntrue\n"), 0);
  assert.notEqual(status("false && true\n"), 0);
  assert.notEqual(status("run() {\n  false && true\n}\nrun\ntrue\n"), 0);
  assert.notEqual(status("(\n  false && true\n)\ntrue\n"), 0);
});

test("no shell script or workflow in the repository stops reading early under pipefail or hides a failure behind &&", () => {
  const findings = lintRepository(root);
  assert.deepEqual(
    findings.map(describe),
    [],
    "Rewrite these to read all of their input (grep PAT >/dev/null, awk 'NR == 1', grep -q PAT <<<\"$output\", or capture the output first), and run a && b as two statements; `node scripts/lint-pipefail-readers.mjs --help` says why.",
  );
});
