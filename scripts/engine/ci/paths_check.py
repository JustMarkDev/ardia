#!/usr/bin/env python3
"""Fails unless Engine CI's path filter covers every input of every engine key, so no engine change can skip the build.

  paths_check.py [--workflow .github/workflows/engine-ci.yml]

It reads the `paths: &engine` list of the workflow and every path engine/engine-key.sh --platform macos|linux|win
--paths prints (exclusions aside), and names each key input no pattern matches.
"""

import argparse
import fnmatch
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3]


def workflow_patterns(path):
    lines = pathlib.Path(path).read_text().splitlines()
    for i, line in enumerate(lines):
        if re.match(r"^\s+paths: &engine\s*$", line):
            indent = len(line) - len(line.lstrip()) + 2
            patterns = []
            for item in lines[i + 1:]:
                m = re.match(r'^\s{%d}- "([^"]+)"\s*$' % indent, item)
                if not m:
                    break
                patterns.append(m.group(1))
            return patterns
    sys.exit(f"paths_check: no `paths: &engine` list in {path}")


def covered(path, patterns):
    for entry in reversed(patterns):
        pattern = entry.removeprefix("!")
        if pattern.endswith("/**") and (path == pattern[:-3] or path.startswith(pattern[:-2])):
            return not entry.startswith("!")
        if fnmatch.fnmatchcase(path, pattern):
            return not entry.startswith("!")
    return False


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--workflow", default=str(ROOT / ".github/workflows/engine-ci.yml"))
    a = p.parse_args()
    patterns = workflow_patterns(a.workflow)
    missing = set()
    for platform in ("macos", "linux", "win"):
        out = subprocess.run([str(ROOT / "engine/engine-key.sh"), "--platform", platform, "--paths"],
                             capture_output=True, text=True, check=True, cwd=ROOT).stdout
        specs = out.splitlines()
        if platform == "win":
            pin = "scripts/windows/engine/prebuilt.json"
            if not covered(pin, patterns) and f":(exclude){pin}" not in specs:
                missing.add(pin)
        for spec in specs:
            if not spec or spec.startswith(":("):
                continue
            if not covered(spec, patterns):
                missing.add(spec)
    if missing:
        sys.exit("paths_check: Engine CI's path filter misses engine-key inputs:\n  " + "\n  ".join(sorted(missing)))
    print(f"paths_check: {len(patterns)} patterns cover every engine-key input")


if __name__ == "__main__":
    main()
