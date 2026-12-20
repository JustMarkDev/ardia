#!/usr/bin/env python3
"""The open "Prebuilt engine rows for ..." issues commit-tables.sh opened earlier that issue --new supersedes.

  superseded_tables.py --issues <gh issue list json> --new <issue number> [--reused] --repo <engine-tables checkout>
  superseded_tables.py --issues <gh issue list json> --branches <tsv> --keep <file> --repo <engine-tables checkout> [--ref <commit>]
  superseded_tables.py --issues <gh issue list json> --named

--repo is the checkout of --new's branch: main plus the rows --new adds. An earlier issue is superseded once every
"<platform> <key:12>" its title names is either in --repo's table for that platform (on main, or added by --new's
branch) or no longer --repo's engine key for that platform (engine/engine-key.sh), so closing it drops no row main
still needs. An issue whose title can't be read, that github-actions didn't open, or numbered --new or later is kept; with --reused, --new is an
older issue this run reuses, so only --new itself is kept for its number.
Prints <number><TAB><branch> per superseded issue, the branch being the engine-tables/<run> its body names, or empty.

--branches (<branch><TAB><sha> lines, tips fetched with their parent and main's history back to it) prints those stale:
named in full in neither --keep nor an --issues body, the branch one github-actions commit past main (--ref, or HEAD) that only
appends rows to the tables or repins prebuilt.json, and every row it adds superseded as above, judged at --ref when
given, or held by a branch an --issues body names. A branch with any other commit main lacks is kept. --named prints <number><TAB><branch> per issue naming one, newest first.
"""

import argparse
import json
import pathlib
import re
import subprocess
import sys

PREFIX = "Prebuilt engine rows for "
BOTS = {"app/github-actions", "github-actions", "github-actions[bot]"}
TABLES = {
    "mac-arm64": "packages/ardiacore/prebuilt-engines.tsv",
    "mac-x64": "packages/ardiacore/prebuilt-engines-mac-x64.tsv",
    "linux-x64": "packages/ardiacore/prebuilt-engines-linux.tsv",
    "linux-arm64": "packages/ardiacore/prebuilt-engines-linux-arm64.tsv",
}
FAMILIES = {"mac-arm64": "macos", "mac-x64": "macos", "linux-x64": "linux", "linux-arm64": "linux", "windows": "win"}
WINDOWS_PIN = "scripts/windows/engine/prebuilt.json"
BOT_EMAIL = "41898282+github-actions[bot]@users.noreply.github.com"
KEY = re.compile(r"[0-9a-f]{40}")
BRANCH = re.compile(r"\bengine-tables/[0-9]+(?:-[0-9]+)?\b")
ENTRY = re.compile(r"([a-z0-9-]+) ([0-9a-f]{12})")


def entries(title):
    if not title.startswith(PREFIX):
        return None
    words = title[len(PREFIX):].split(" ")
    if len(words) < 2 or len(words) % 2:
        return None
    found = []
    for platform, key in zip(words[::2], words[1::2]):
        if platform not in FAMILIES or not ENTRY.fullmatch(f"{platform} {key}"):
            return None
        found.append((platform, key))
    return found


class Checkout:
    def __init__(self, repo, ref=None):
        self.repo = pathlib.Path(repo)
        self.ref = ref
        self.keys = {}

    def read(self, path):
        return self.git("show", f"{self.ref}:{path}") if self.ref else (self.repo / path).read_text()

    def engine_key(self, family):
        if family not in self.keys:
            self.keys[family] = subprocess.run([self.repo / "engine/engine-key.sh", "--platform", family, *[self.ref] * bool(self.ref)],
                                               cwd=self.repo, capture_output=True, text=True, check=True).stdout.strip()
        return self.keys[family]

    def published(self, platform, key):
        if platform == "windows":
            return json.loads(self.read(WINDOWS_PIN)).get("key", "").startswith(key)
        return any(line.split("\t", 1)[0].startswith(key) for line in self.read(TABLES[platform]).splitlines() if line and line[0] != "#")

    def superseded(self, platform, key):
        return self.published(platform, key) or not self.engine_key(FAMILIES[platform]).startswith(key)

    def git(self, *args):
        return subprocess.run(["git", "-C", self.repo, *args], capture_output=True, text=True, check=True).stdout

    def branch_rows(self, tip):
        try:
            return self.appended_rows(tip)
        except (subprocess.CalledProcessError, ValueError, AttributeError, TypeError):
            return None

    def appended_rows(self, tip):
        if self.git("log", "-1", "--format=%ae %ce", tip).split() != [BOT_EMAIL, BOT_EMAIL]:
            return None
        if len(self.git("rev-list", "--parents", "-n", "1", tip).split()) != 2:
            return None
        if subprocess.run(["git", "-C", self.repo, "merge-base", "--is-ancestor", f"{tip}^", self.ref or "HEAD"],
                          capture_output=True).returncode != 0:
            return None
        changed = set(self.git("diff", "--name-only", f"{tip}^", tip).split())
        if not changed or not changed <= set(TABLES.values()) | {WINDOWS_PIN}:
            return None
        rows = []
        for platform, table in TABLES.items():
            if table not in changed:
                continue
            before = self.git("show", f"{tip}^:{table}").splitlines()
            after = self.git("show", f"{tip}:{table}").splitlines()
            if after[:len(before)] != before:
                return None
            rows += [(platform, line.split("\t", 1)[0]) for line in after[len(before):]]
        if WINDOWS_PIN in changed:
            rows.append(("windows", json.loads(self.git("show", f"{tip}:{WINDOWS_PIN}")).get("key", "")))
        return rows if rows and all(isinstance(key, str) and KEY.fullmatch(key) for _, key in rows) else None


def superseded(issues, new, checkout, reused=False):
    closing = []
    for issue in sorted(issues, key=lambda item: item["number"]):
        later = issue["number"] == new or (issue["number"] > new and not reused)
        if later or (issue.get("author") or {}).get("login") not in BOTS:
            continue
        found = entries(issue.get("title", ""))
        if not found or not all(checkout.superseded(platform, key) for platform, key in found):
            continue
        branch = BRANCH.search(issue.get("body") or "")
        closing.append((issue["number"], branch.group(0) if branch else ""))
    return closing


def named_branches(issues):
    named = []
    for item in sorted(issues, key=lambda item: -item["number"]):
        branch = BRANCH.search(item.get("body") or "")
        if branch:
            named.append((item["number"], branch.group(0)))
    return named


def named_in(name, bodies):
    whole = re.compile(rf"(?<![\w/-]){re.escape(name)}(?![\w/-])")
    return any(whole.search(body) for body in bodies)


def stale_branches(branches, keep, issues, checkout):
    bodies = [item.get("body") or "" for item in issues]
    named = {name for name, _ in branches if named_in(name, bodies)}
    held = {row for name, tip in branches if name in named for row in checkout.branch_rows(tip) or []}
    stale = []
    for name, tip in branches:
        if name in named or name in keep:
            continue
        rows = checkout.branch_rows(tip)
        if rows is not None and all(row in held or checkout.superseded(*row) for row in rows):
            stale.append((name, tip))
    return stale


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--issues", required=True)
    p.add_argument("--new", type=int)
    p.add_argument("--branches")
    p.add_argument("--keep")
    p.add_argument("--named", action="store_true")
    p.add_argument("--reused", action="store_true")
    p.add_argument("--repo")
    p.add_argument("--ref")
    a = p.parse_args()
    if not a.named and (a.repo is None or (a.new is None) == (a.branches is None) or (a.branches is None) != (a.keep is None)):
        p.error("pass --new or --branches with --keep, and --repo; or --named")
    issues = json.loads(pathlib.Path(a.issues).read_text())
    if not isinstance(issues, list):
        sys.exit("superseded_tables: --issues isn't a list")
    if a.named:
        found = named_branches(issues)
    elif a.branches:
        branches = [line.split("\t") for line in pathlib.Path(a.branches).read_text().splitlines() if line]
        found = stale_branches(branches, pathlib.Path(a.keep).read_text().split(), issues, Checkout(a.repo, a.ref))
    else:
        found = superseded(issues, a.new, Checkout(a.repo), a.reused)
    for first, second in found:
        print(f"{first}\t{second}")


if __name__ == "__main__":
    main()
