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
TABLES = superseded_tables.TABLES

FAKE_GH = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
state = pathlib.Path(os.environ["GH_FIXTURE"])
args = sys.argv[1:]
with open(state / "calls.jsonl", "a") as log:
    log.write(json.dumps(args) + "\n")
def flag(name):
    return args[args.index(name) + 1] if name in args else None
verb = " ".join(args[:2])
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
    print((state / "issues.json").read_text())
elif verb == "issue close":
    if args[2] in (state / "close-fails").read_text().split():
        sys.stderr.write("HTTP 500\n")
        sys.exit(1)
elif verb == "issue comment":
    pass
elif verb == "pr list":
    pulls = json.loads((state / "pulls.json").read_text()).get(flag("--head"), [])
    print("\n".join(str(number) for number in pulls))
elif verb == "pr close":
    pass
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
    write(root / "engine/engine-key.sh", '#!/bin/sh\n[ "$1" = --platform ] || exit 2\ncat "$(dirname "$0")/../keys/$2"\n', 0o755)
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
        write(self.state / "close-fails", "")
        write(self.state / "pulls.json", json.dumps({"engine-tables/40-1": [7]}))
        self.issues([])

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def git(self, root, *args):
        return subprocess.run(["git", "-C", root, *args], capture_output=True, text=True, check=True,
                              env=dict(os.environ, **GIT_ENV)).stdout.strip()

    def issues(self, issues):
        write(self.state / "issues.json", json.dumps(issues))

    def run_tables(self, rows=None, run="50-1"):
        rows = rows or [{"row-mac-arm64": f"{MAC}\tengine-{MAC[:12]}\t{SHA}", "row-linux-x64": f"{LINUX}\tengine-{LINUX[:12]}\t{SHA}"}]
        env = dict(os.environ, **GIT_ENV, PATH=f"{self.tmp}/bin:{os.environ['PATH']}", GITHUB_REPOSITORY="o/r",
                   GH_TOKEN="fixture", GH_FIXTURE=str(self.state))
        return subprocess.run([self.clone / "scripts/engine/ci/commit-tables.sh", "--run", run, "--rows-json", json.dumps(rows),
                               "--retries", "1"], env=env, capture_output=True, text=True)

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
        self.assertIn("--delete-branch", self.calls("pr", "close")[0])
        self.assertIn("Superseded by #50.", self.calls("pr", "close")[0])
        listing = self.calls("issue", "list")[0]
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
        result = self.run_tables()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("::warning::couldn't close the prebuilt engine row issues #50 supersedes", result.stdout)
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


if __name__ == "__main__":
    unittest.main()
