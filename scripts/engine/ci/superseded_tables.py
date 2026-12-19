#!/usr/bin/env python3
"""The open "Prebuilt engine rows for ..." issues commit-tables.sh opened earlier that issue --new supersedes.

  superseded_tables.py --issues <gh issue list json> --new <issue number> --repo <engine-tables checkout>

--repo is the checkout of --new's branch: main plus the rows --new adds. An earlier issue is superseded once every
"<platform> <key:12>" its title names is either in --repo's table for that platform (on main, or added by --new's
branch) or no longer --repo's engine key for that platform (engine/engine-key.sh), so closing it drops no row main
still needs. An issue whose title can't be read, that github-actions didn't open, or numbered --new or later is kept.
Prints <number><TAB><branch> per superseded issue, the branch being the engine-tables/<run> its body names, or empty.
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
    def __init__(self, repo):
        self.repo = pathlib.Path(repo)
        self.keys = {}

    def engine_key(self, family):
        if family not in self.keys:
            self.keys[family] = subprocess.run([self.repo / "engine/engine-key.sh", "--platform", family], cwd=self.repo,
                                               capture_output=True, text=True, check=True).stdout.strip()
        return self.keys[family]

    def published(self, platform, key):
        if platform == "windows":
            return json.loads((self.repo / WINDOWS_PIN).read_text()).get("key", "").startswith(key)
        table = self.repo / TABLES[platform]
        return any(line.split("\t", 1)[0].startswith(key) for line in table.read_text().splitlines() if line and line[0] != "#")

    def superseded(self, platform, key):
        return self.published(platform, key) or not self.engine_key(FAMILIES[platform]).startswith(key)


def superseded(issues, new, checkout):
    closing = []
    for issue in sorted(issues, key=lambda item: item["number"]):
        if issue["number"] >= new or (issue.get("author") or {}).get("login") not in BOTS:
            continue
        found = entries(issue.get("title", ""))
        if not found or not all(checkout.superseded(platform, key) for platform, key in found):
            continue
        branch = BRANCH.search(issue.get("body") or "")
        closing.append((issue["number"], branch.group(0) if branch else ""))
    return closing


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--issues", required=True)
    p.add_argument("--new", required=True, type=int)
    p.add_argument("--repo", required=True)
    a = p.parse_args()
    issues = json.loads(pathlib.Path(a.issues).read_text())
    if not isinstance(issues, list):
        sys.exit("superseded_tables: --issues isn't a list")
    for number, branch in superseded(issues, a.new, Checkout(a.repo)):
        print(f"{number}\t{branch}")


if __name__ == "__main__":
    main()
