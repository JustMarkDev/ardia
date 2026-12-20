import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

CI = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(CI))

import superseded_tables  # noqa: E402

GIT_ENV = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "T", "GIT_AUTHOR_EMAIL": "t@example.com",
           "GIT_COMMITTER_NAME": "T", "GIT_COMMITTER_EMAIL": "t@example.com"}
MAC, LINUX, WIN = "a1" * 20, "b2" * 20, "c3" * 20
OLD_MAC, OLD_LINUX, OLD_WIN = "d4" * 20, "e5" * 20, "f6" * 20
ON_MAIN = "0f" * 20
SHA = "9" * 64
BOT = {"login": "app/github-actions", "is_bot": True}
BOT_GIT = {"GIT_AUTHOR_EMAIL": superseded_tables.BOT_EMAIL, "GIT_COMMITTER_EMAIL": superseded_tables.BOT_EMAIL}
TABLES = superseded_tables.TABLES

FAKE_GH = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
state = pathlib.Path(os.environ["GH_FIXTURE"])
args = sys.argv[1:]
with open(state / "calls.jsonl", "a") as log:
    log.write(json.dumps(args) + "\n")
def flag(name):
    return args[args.index(name) + 1] if name in args else None
def closed(kind):
    return (state / f"closed-{kind}").read_text().split()
verb = " ".join(args[:2])
hook = state / f"on-{verb.replace(' ', '-')}"
if hook.exists():
    os.system(str(hook))
if verb == "issue create":
    print("https://github.com/o/r/issues/50")
elif verb == "pr create":
    failure = state / "pr-create-fails"
    if failure.exists():
        sys.stderr.write(failure.read_text())
        sys.exit(1)
    print("https://github.com/o/r/pull/51")
elif verb == "issue list":
    if (state / "issue-list-fails").exists():
        sys.stderr.write("HTTP 502\n")
        sys.exit(1)
    issues = [item for item in json.loads((state / "issues.json").read_text()) if str(item["number"]) not in closed("issues")]
    print(json.dumps([item for item in issues if "in:title" not in (flag("--search") or "") or item["title"].startswith("Prebuilt engine rows for")]))
elif verb == "issue close":
    if args[2] in (state / "close-fails").read_text().split():
        sys.stderr.write("HTTP 500\n")
        sys.exit(1)
    (state / "closed-issues").open("a").write(args[2] + "\n")
elif verb == "issue comment":
    pass
elif verb == "pr list":
    pulls = [(head, str(n)) for head, ns in json.loads((state / "pulls.json").read_text()).items() for n in ns if str(n) not in closed("pulls")]
    print("\n".join(n if flag("--head") else head for head, n in pulls if flag("--head") in (None, head)))
elif verb == "pr close":
    (state / "closed-pulls").open("a").write(args[2] + "\n")
else:
    sys.exit(9)
'''


def write(path, text, mode=0o644):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    os.chmod(path, mode)
    return path


def issue(number, title, run=None, author=BOT):
    body = f"Engine CI run {run} published engines. The branch engine-tables/{run} adds them." if run else ""
    return {"number": number, "title": title, "body": body, "author": author}


def checkout(root, keys=None, tables=None, pinned=OLD_WIN):
    keys = keys or {"macos": MAC, "linux": LINUX, "win": WIN}
    for family, key in keys.items():
        write(root / f"keys/{family}", key + "\n")
    write(root / "engine/engine-key.sh", '#!/bin/sh\n[ "$1" = --platform ] || exit 2\n[ -z "$3" ] || exec git show "$3:keys/$2"\n'
          'cat "$(dirname "$0")/../keys/$2"\n', 0o755)
    for platform, table in TABLES.items():
        rows = (tables or {}).get(platform, [ON_MAIN])
        write(root / table, "# header\n" + "".join(f"{key}\tengine-{key[:12]}\t{SHA}\n" for key in rows))
    write(root / "scripts/windows/engine/prebuilt.json", json.dumps({"key": pinned}))
    return root


class SupersededTablesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="superseded-tables-test-"))

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def verdict(self, issues, new=50, **kwargs):
        return superseded_tables.superseded(issues, new, superseded_tables.Checkout(checkout(self.tmp / "repo", **kwargs)))

    def test_rows_on_main_or_past_main_s_key_are_superseded_and_main_s_current_rows_are_kept(self):
        issues = [
            issue(40, f"Prebuilt engine rows for linux-x64 {OLD_LINUX[:12]} mac-arm64 {OLD_MAC[:12]}", "40-1"),
            issue(41, f"Prebuilt engine rows for mac-arm64 {MAC[:12]}", "41-1"),
            issue(42, f"Prebuilt engine rows for linux-arm64 {LINUX[:12]}", "42-1"),
            issue(43, f"Prebuilt engine rows for windows {OLD_WIN[:12]}", "43-1"),
            issue(44, f"Prebuilt engine rows for linux-arm64 {LINUX[:12]} mac-arm64 {OLD_MAC[:12]}", "44-1"),
            issue(45, f"Prebuilt engine rows for windows {WIN[:12]}", "45-1"),
            issue(46, f"Prebuilt engine rows for mac-x64 {ON_MAIN[:12]}"),
        ]
        closing = self.verdict(issues, tables={"mac-arm64": [ON_MAIN, MAC]})
        self.assertEqual(closing, [(40, "engine-tables/40-1"), (41, "engine-tables/41-1"), (43, "engine-tables/43-1"), (46, "")])

    def test_a_pinned_windows_key_is_superseded(self):
        closing = self.verdict([issue(45, f"Prebuilt engine rows for windows {WIN[:12]}", "45-1")], pinned=WIN)
        self.assertEqual(closing, [(45, "engine-tables/45-1")])

    def test_unrelated_human_later_and_unreadable_issues_are_kept(self):
        stale = f"Prebuilt engine rows for mac-arm64 {OLD_MAC[:12]}"
        issues = [
            issue(30, "Prebuilt engine rows are missing for Linux"),
            issue(31, stale, "31-1", author={"login": "someone", "is_bot": False}),
            issue(32, f"Prebuilt engine rows for mac-arm64 {OLD_MAC[:12]} linux-x64"),
            issue(33, f"Prebuilt engine rows for riscv {OLD_MAC[:12]}"),
            issue(34, f"Prebuilt engine rows for mac-arm64 {OLD_MAC}"),
            issue(35, "Engine CI is red", "35-1"),
            issue(50, stale, "50-1"),
            issue(60, stale, "60-1"),
        ]
        self.assertEqual(self.verdict(issues), [])

    def test_nothing_earlier_closes_nothing(self):
        self.assertEqual(self.verdict([]), [])

    def test_a_failing_engine_key_raises_instead_of_closing(self):
        root = checkout(self.tmp / "repo")
        write(root / "engine/engine-key.sh", "#!/bin/sh\nexit 3\n", 0o755)
        with self.assertRaises(subprocess.CalledProcessError):
            superseded_tables.superseded([issue(40, f"Prebuilt engine rows for mac-arm64 {OLD_MAC[:12]}", "40-1")], 50,
                                         superseded_tables.Checkout(root))


class CommitTablesSupersedeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="commit-tables-test-"))
        self.origin = checkout(self.tmp / "origin")
        for name in ("commit-tables.sh", "superseded_tables.py"):
            shutil.copy(CI / name, write(self.origin / "scripts/engine/ci" / name, ""))
        self.git(self.origin, "init", "-q", "-b", "main")
        self.git(self.origin, "add", "-A")
        self.git(self.origin, "commit", "-q", "-m", "main")
        self.clone = self.tmp / "tables"
        subprocess.run(["git", "clone", "-q", "--depth=1", self.origin.as_uri(), self.clone], check=True,
                       env=dict(os.environ, **GIT_ENV), capture_output=True)
        self.state = self.tmp / "gh"
        write(self.tmp / "bin/gh", FAKE_GH, 0o755)
        for name in ("close-fails", "closed-issues", "closed-pulls"):
            write(self.state / name, "")
        write(self.state / "pulls.json", json.dumps({"engine-tables/40-1": [7]}))
        self.issues([])

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def git(self, root, *args, env=None):
        return subprocess.run(["git", "-C", root, *args], capture_output=True, text=True, check=True,
                              env={**os.environ, **GIT_ENV, **(env or {})}).stdout.strip()

    def issues(self, issues):
        write(self.state / "issues.json", json.dumps(issues))

    def env(self):
        return dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", PATH=f"{self.tmp}/bin:{os.environ['PATH']}",
                    GITHUB_REPOSITORY="o/r", GH_TOKEN="fixture", GH_FIXTURE=str(self.state))

    def run_tables(self, rows=None, run="50-1"):
        rows = rows or [{"row-mac-arm64": f"{MAC}\tengine-{MAC[:12]}\t{SHA}", "row-linux-x64": f"{LINUX}\tengine-{LINUX[:12]}\t{SHA}"}]
        return subprocess.run([self.clone / "scripts/engine/ci/commit-tables.sh", "--run", run, "--rows-json", json.dumps(rows),
                               "--retries", "1"], env=self.env(), capture_output=True, text=True)

    def prune(self, *flags, clone=None):
        return subprocess.Popen([(clone or self.clone) / "scripts/engine/ci/commit-tables.sh", "--prune", *flags], env=self.env(),
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def branch(self, name, rows=(), pin=None, extra=None, author=BOT_GIT, on="origin/main"):
        work = self.tmp / "work"
        if not work.exists():
            self.git(self.tmp, "clone", "-q", self.origin.as_uri(), work)
        self.git(work, "fetch", "-q", "origin", "main")
        self.git(work, "checkout", "-q", "-B", name, on)
        for platform, key in rows:
            with open(work / TABLES[platform], "a") as table:
                table.write(f"{key}\tengine-{key[:12]}\t{SHA}\n")
        if pin:
            write(work / "scripts/windows/engine/prebuilt.json", json.dumps({"key": pin}))
        if extra:
            write(work / extra, "edited\n")
        self.git(work, "add", "-A")
        self.git(work, "commit", "-q", "-m", name, env=author)
        self.git(work, "push", "-q", "origin", f"HEAD:refs/heads/{name}")
        return self.git(work, "rev-parse", "HEAD")

    def remote_branches(self):
        return sorted(self.git(self.origin, "for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads/engine-tables/").split())

    def calls(self, *verb):
        path = self.state / "calls.jsonl"
        logged = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
        return [call for call in logged if not verb or call[:len(verb)] == list(verb)]

    def closed(self):
        return [call[2] for call in self.calls("issue", "close")]

    def standing(self):
        return [
            issue(40, f"Prebuilt engine rows for linux-x64 {OLD_LINUX[:12]} mac-arm64 {OLD_MAC[:12]}", "40-1"),
            issue(41, f"Prebuilt engine rows for mac-arm64 {MAC[:12]}", "41-1"),
            issue(42, f"Prebuilt engine rows for linux-arm64 {LINUX[:12]}", "42-1"),
            issue(44, f"Prebuilt engine rows for linux-arm64 {LINUX[:12]} mac-arm64 {OLD_MAC[:12]}", "44-1"),
            issue(45, "Prebuilt engine rows are missing for Linux", None, author={"login": "someone", "is_bot": False}),
        ]

    def test_a_new_issue_closes_the_issues_and_pull_requests_it_supersedes_with_a_pointer(self):
        self.issues(self.standing())
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.calls("issue", "create")), 1)
        self.assertEqual(self.closed(), ["40", "41"])
        for call in self.calls("issue", "close"):
            comment = call[call.index("--comment") + 1]
            self.assertTrue(comment.startswith("Superseded by #50:"), comment)
            self.assertIn("engine-tables/50-1", comment)
            self.assertEqual(call[call.index("--reason") + 1], "not planned")
        self.assertEqual([call[2] for call in self.calls("pr", "close")], ["7"])
        self.assertNotIn("--delete-branch", self.calls("pr", "close")[0])
        self.assertIn("Superseded by #50.", self.calls("pr", "close")[0])
        listing = next(call for call in self.calls("issue", "list") if "number,title,body,author" in call)
        self.assertIn('in:title "Prebuilt engine rows for" author:app/github-actions', listing)
        self.assertLess(self.calls().index(self.calls("issue", "create")[0]), self.calls().index(listing))

    def test_no_earlier_issue_closes_nothing(self):
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.calls("issue", "create")), 1)
        self.assertEqual(self.closed(), [])
        self.assertEqual(self.calls("pr", "close"), [])

    def test_rows_already_on_main_open_and_close_nothing(self):
        self.issues(self.standing())
        result = self.run_tables(rows=[{"row-mac-x64": f"{ON_MAIN}\tengine-{ON_MAIN[:12]}\t{SHA}"}])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("every row is on main already", result.stdout)
        self.assertEqual(self.calls(), [])

    def test_a_failed_close_warns_and_moves_on(self):
        self.issues(self.standing())
        write(self.state / "close-fails", "40\n")
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("::warning::couldn't close superseded #40", result.stdout)
        self.assertEqual(self.closed(), ["40", "41"])
        self.assertEqual(self.calls("pr", "close"), [])
        self.assertEqual(len(self.calls("pr", "create")), 1)

    def test_a_failed_listing_still_leaves_the_new_issue_and_pull_request(self):
        self.issues(self.standing())
        write(self.state / "issue-list-fails", "")
        self.branch("engine-tables/41-1", [("mac-arm64", OLD_MAC)])
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("::warning::couldn't close the prebuilt engine row issues #50 supersedes", result.stdout)
        self.assertIn("::warning::couldn't sweep the engine-tables branches", result.stdout)
        self.assertEqual(self.remote_branches(), ["engine-tables/41-1", "engine-tables/50-1"])
        self.assertEqual(len(self.calls("issue", "create")), 1)
        self.assertEqual(len(self.calls("pr", "create")), 1)
        self.assertEqual(self.closed(), [])

    def test_a_failed_pull_request_still_sweeps_and_then_fails(self):
        self.issues(self.standing())
        write(self.state / "pr-create-fails", "HTTP 500\n")
        result = self.run_tables()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertEqual(self.closed(), ["40", "41"])

    def test_actions_without_pull_request_rights_still_sweeps(self):
        self.issues(self.standing())
        write(self.state / "pr-create-fails", "GitHub Actions is not permitted to create or approve pull requests\n")
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.calls("issue", "comment")), 1)
        self.assertEqual(self.closed(), ["40", "41"])


    def test_superseded_branches_go_with_or_without_a_pull_request_and_needed_ones_stay(self):
        self.issues([issue(40, f"Prebuilt engine rows for mac-arm64 {OLD_MAC[:12]}", "40-1"),
                     issue(42, f"Prebuilt engine rows for linux-arm64 {LINUX[:12]}", "42-1"),
                     issue(43, "Investigate an engine regression", "48-1")])
        write(self.state / "pulls.json", json.dumps({"engine-tables/40-1": [7], "engine-tables/44-1": [8], "engine-tables/45-1": [9]}))
        write(self.state / "closed-pulls", "8\n")
        for name, rows in (("40-1", [("mac-arm64", OLD_MAC)]), ("41-1", [("mac-arm64", OLD_MAC), ("linux-x64", OLD_LINUX)]),
                           ("42-1", [("linux-arm64", LINUX)]), ("43-1", [("mac-arm64", MAC)]), ("44-1", [("linux-x64", OLD_LINUX)]),
                           ("45-1", [("mac-arm64", OLD_MAC)]), ("48-1", [("mac-arm64", OLD_MAC)]), ("49-4", [("mac-x64", MAC[:39] + "z")]),
                           ("49-5", [("mac-x64", MAC)]), ("49-6", [("linux-arm64", LINUX)])):
            self.branch(f"engine-tables/{name}", rows)
        self.branch("engine-tables/47-1", [("mac-x64", OLD_MAC)], extra="engine/fix.txt")
        self.branch("engine-tables/47-2", extra=TABLES["mac-arm64"])
        self.branch("engine-tables/47-3", extra="scripts/windows/engine/prebuilt.json")
        self.branch("engine-tables/49-1", [("mac-x64", OLD_MAC)], pin=WIN)
        self.branch("engine-tables/49-2", pin="aa" * 20)
        self.branch("engine-tables/49-3", [("mac-x64", OLD_MAC)], author={**BOT_GIT, "GIT_AUTHOR_EMAIL": "someone@example.com"})
        self.branch("engine-tables/49-7", [("mac-x64", OLD_MAC)], author={"GIT_AUTHOR_EMAIL": superseded_tables.BOT_EMAIL})
        write(self.origin / TABLES["mac-x64"], f"{MAC}\tengine-{MAC[:12]}\t{SHA}\n", 0o644)
        self.git(self.origin, "commit", "-q", "-am", "Land mac-x64")
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("reusing", result.stdout)
        self.assertEqual((self.closed(), [call[2] for call in self.calls("pr", "close")]), (["40"], ["7"]))
        for name in ("40-1", "41-1", "43-1", "44-1", "49-2", "49-5", "49-6"):
            self.assertIn(f"commit-tables: deleted engine-tables/{name} (", result.stdout)
        self.assertIn("commit-tables: deleted 7 of 17 engine-tables branches", result.stdout)
        self.assertEqual(self.remote_branches(), [f"engine-tables/{name}" for name in
                                                  ("42-1", "45-1", "47-1", "47-2", "47-3", "48-1", "49-1", "49-3", "49-4", "49-7", "50-1")])

    def test_a_branch_with_any_commit_main_lacks_below_its_bot_tip_is_kept(self):
        write(self.state / "pulls.json", "{}")
        fix = self.branch("engine-tables/46-1", extra="engine/fix.txt", author={})
        self.branch("engine-tables/46-1", [("mac-arm64", OLD_MAC)], on=fix)
        needed = self.branch("engine-tables/47-1", [("linux-arm64", LINUX)])
        self.branch("engine-tables/47-1", [("mac-arm64", OLD_MAC)], on=needed)
        merged = self.branch("engine-tables/48-1", [("mac-arm64", OLD_MAC)])
        self.git(self.tmp / "work", "checkout", "-q", "-B", "engine-tables/48-1", "origin/main")
        self.git(self.tmp / "work", "merge", "-q", "--no-ff", "-m", "merge", merged, env=BOT_GIT)
        self.git(self.tmp / "work", "push", "-q", "-f", "origin", "HEAD:refs/heads/engine-tables/48-1")
        self.branch("engine-tables/49-1", [("mac-arm64", OLD_MAC)])
        write(self.origin / TABLES["mac-x64"], f"{MAC}\tengine-{MAC[:12]}\t{SHA}\n", 0o644)
        self.git(self.origin, "commit", "-q", "-am", "Land mac-x64")
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("commit-tables: deleted 1 of 4 engine-tables branches", result.stdout)
        self.assertEqual(self.remote_branches(), [f"engine-tables/{name}" for name in ("46-1", "47-1", "48-1", "50-1")])
        out, err = (dry := self.prune("--dry-run")).communicate(timeout=60)
        self.assertEqual(dry.returncode, 0, err)
        self.assertIn("commit-tables: would delete 0 of 4 engine-tables branches", out)

    def test_a_branch_an_open_issue_names_in_full_is_kept_whatever_its_suffix(self):
        write(self.state / "pulls.json", "{}")
        self.issues([{**issue(43, "Keep the backup"), "body": "Kept on engine-tables/40-1-backup until the fix lands."}])
        for name in ("40-1-backup", "40-1", "41-1-backup"):
            self.branch(f"engine-tables/{name}", [("mac-arm64", OLD_MAC)])
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remote_branches(), ["engine-tables/40-1-backup", "engine-tables/50-1"])

    def test_a_branch_whose_windows_pin_has_no_string_key_is_kept_and_the_sweep_goes_on(self):
        write(self.state / "pulls.json", "{}")
        self.branch("engine-tables/40-1", [("mac-arm64", OLD_MAC)])
        for name, key in (("41-1", None), ("42-1", 7)):
            self.branch(f"engine-tables/{name}", [("mac-arm64", OLD_MAC)])
            work = self.tmp / "work"
            write(work / "scripts/windows/engine/prebuilt.json", json.dumps({"key": key}))
            self.git(work, "commit", "-q", "--amend", "-am", name, env=BOT_GIT)
            self.git(work, "push", "-q", "-f", "origin", f"HEAD:refs/heads/engine-tables/{name}")
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("::warning::", result.stdout)
        self.assertIn("commit-tables: deleted engine-tables/40-1 (", result.stdout)
        self.assertEqual(self.remote_branches(), ["engine-tables/41-1", "engine-tables/42-1", "engine-tables/50-1"])

    def test_no_engine_tables_branches_is_an_empty_sweep_not_a_failed_one(self):
        write(self.state / "pulls.json", "{}")
        out, err = (empty := self.prune()).communicate(timeout=60)
        self.assertEqual(empty.returncode, 0, err)
        self.assertIn("commit-tables: deleted 0 of 0 engine-tables branches", out)
        self.branch("engine-tables/40-1", [("mac-arm64", OLD_MAC)])
        out, err = (last := self.prune()).communicate(timeout=60)
        self.assertEqual(last.returncode, 0, err)
        self.assertIn("commit-tables: deleted 1 of 1 engine-tables branches", out)
        out, err = (after := self.prune()).communicate(timeout=60)
        self.assertEqual(after.returncode, 0, err)
        self.assertIn("commit-tables: deleted 0 of 0 engine-tables branches", out)
        self.assertEqual(self.git(self.clone, "for-each-ref", "refs/remotes/origin/engine-tables/"), "")
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("::warning::couldn't fetch", result.stdout)

    def test_a_rerun_with_the_same_rows_reuses_the_open_branch_instead_of_pushing_another(self):
        write(self.state / "pulls.json", json.dumps({"engine-tables/45-1": [9]}))
        self.branch("engine-tables/45-1", [("linux-x64", LINUX), ("mac-arm64", MAC)])
        self.branch("engine-tables/44-1", [("linux-x64", LINUX), ("mac-arm64", MAC)])
        self.branch("engine-tables/43-1", [("mac-arm64", MAC)])
        self.issues([issue(43, f"Prebuilt engine rows for mac-arm64 {MAC[:12]}", "43-1"),
                     issue(44, f"Prebuilt engine rows for linux-x64 {LINUX[:12]} mac-arm64 {MAC[:12]}", "44-1"),
                     issue(45, f"Prebuilt engine rows for linux-x64 {LINUX[:12]} mac-arm64 {MAC[:12]}", "45-1")])
        result = self.run_tables(run="50-2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("commit-tables: engine-tables/45-1 (#45) already adds these rows; reusing it", result.stdout)
        self.assertEqual(self.calls("issue", "create") + self.calls("pr", "create"), [])
        self.assertEqual(self.closed(), ["43", "44"])
        self.assertTrue(all("Superseded by #45:" in call[call.index("--comment") + 1] for call in self.calls("issue", "close")))
        self.assertEqual(self.remote_branches(), ["engine-tables/45-1"])

    def test_a_reused_branch_without_an_open_pull_request_gets_one(self):
        write(self.state / "pulls.json", "{}")
        self.branch("engine-tables/45-1", [("linux-x64", LINUX), ("mac-arm64", MAC)])
        self.issues([issue(45, f"Prebuilt engine rows for linux-x64 {LINUX[:12]} mac-arm64 {MAC[:12]}", "45-1")])
        result = self.run_tables(run="50-2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("reusing it", result.stdout)
        self.assertEqual(self.calls("issue", "create"), [])
        created = self.calls("pr", "create")
        self.assertEqual(len(created), 1)
        self.assertEqual(created[0][created[0].index("--head") + 1], "engine-tables/45-1")
        self.assertTrue(created[0][created[0].index("--body") + 1].startswith("Closes #45"))

    def test_reusing_an_older_issue_still_closes_a_later_one_its_rows_cover(self):
        write(self.state / "pulls.json", json.dumps({"engine-tables/40-1": [7], "engine-tables/41-1": [8]}))
        self.branch("engine-tables/40-1", [("linux-x64", LINUX), ("mac-arm64", MAC)])
        self.branch("engine-tables/41-1", [("mac-arm64", MAC)])
        self.issues([issue(40, f"Prebuilt engine rows for linux-x64 {LINUX[:12]} mac-arm64 {MAC[:12]}", "40-1"),
                     issue(41, f"Prebuilt engine rows for mac-arm64 {MAC[:12]}", "41-1")])
        result = self.run_tables(run="50-2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("commit-tables: engine-tables/40-1 (#40) already adds these rows; reusing it", result.stdout)
        self.assertEqual(self.closed(), ["41"])
        self.assertEqual([call[2] for call in self.calls("pr", "close")], ["8"])
        self.assertEqual(self.calls("pr", "create"), [])
        self.assertEqual(self.remote_branches(), ["engine-tables/40-1"])

    def test_a_bot_commit_that_appends_no_rows_keeps_its_branch(self):
        write(self.state / "pulls.json", "{}")
        work = self.tmp / "work"
        self.branch("engine-tables/40-1", [("mac-arm64", OLD_MAC)])
        self.git(work, "checkout", "-q", "-B", "engine-tables/41-1", "origin/main")
        self.git(work, "update-index", "--chmod=+x", TABLES["mac-arm64"])
        self.git(work, "commit", "-q", "-m", "mode only", env=BOT_GIT)
        self.git(work, "push", "-q", "origin", "HEAD:refs/heads/engine-tables/41-1")
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remote_branches(), ["engine-tables/41-1", "engine-tables/50-1"])

    def test_a_branch_that_moves_or_vanishes_after_it_is_judged_is_left_alone(self):
        write(self.state / "pulls.json", "{}")
        for name in ("40-1", "41-1", "42-1"):
            self.branch(f"engine-tables/{name}", [("mac-arm64", OLD_MAC)])
        moved = self.branch("engine-tables/43-1", [("mac-x64", OLD_MAC)])
        write(self.state / "on-pr-list", f"#!/bin/sh\ngit -C {self.origin} update-ref refs/heads/engine-tables/41-1 {moved}\n"
              f"git -C {self.origin} update-ref -d refs/heads/engine-tables/42-1\n", 0o755)
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("::warning::kept engine-tables/41-1: it moved after it was judged stale", result.stdout)
        self.assertIn("commit-tables: engine-tables/42-1 is already gone", result.stdout)
        self.assertIn("commit-tables: deleted 2 of 4 engine-tables branches", result.stdout)
        self.assertEqual((self.remote_branches(), self.git(self.origin, "rev-parse", "engine-tables/41-1")),
                         (["engine-tables/41-1", "engine-tables/50-1"], moved))

    def test_a_push_that_fails_outright_warns_instead_of_reporting_nothing_deleted(self):
        write(self.state / "pulls.json", "{}")
        self.branch("engine-tables/40-1", [("mac-arm64", OLD_MAC)])
        write(self.state / "on-pr-list", f"#!/bin/sh\nmv {self.origin}/.git {self.tmp}/gone.git\n", 0o755)
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("::warning::couldn't sweep the engine-tables branches", result.stdout)

    def test_prune_dry_run_lists_and_two_sweeps_at_once_delete_each_branch_once(self):
        write(self.state / "pulls.json", "{}")
        write(self.clone / "keys/macos", OLD_MAC + "\n")
        write(self.clone / TABLES["mac-arm64"], f"{MAC}\tengine-{MAC[:12]}\t{SHA}\n")
        names = [f"engine-tables/4{n}-1" for n in range(6)]
        for name in names:
            self.branch(name, [("mac-arm64", OLD_MAC)])
        self.branch("engine-tables/49-1", [("mac-arm64", MAC)])
        out, err = (dry := self.prune("--dry-run")).communicate(timeout=60)
        self.assertEqual(dry.returncode, 0, err)
        self.assertEqual(sorted(line.split()[3] for line in out.splitlines() if "would delete engine-tables/" in line), names)
        self.assertIn("commit-tables: would delete 6 of 7 engine-tables branches", out)
        self.assertEqual((len(self.remote_branches()), self.calls("issue", "close") + self.calls("pr", "close")), (7, []))
        shutil.copytree(self.clone, self.tmp / "tables-2")
        runs = [self.prune(), self.prune(clone=self.tmp / "tables-2")]
        outs = [run.communicate(timeout=60)[0] for run in runs]
        self.assertEqual([run.returncode for run in runs], [0, 0], outs)
        self.assertNotIn("::warning::", "".join(outs))
        self.assertEqual(sorted(line.split()[2] for out in outs for line in out.splitlines()
                                if line.startswith("commit-tables: deleted engine")), names)
        self.assertEqual(self.remote_branches(), ["engine-tables/49-1"])


if __name__ == "__main__":
    unittest.main()
