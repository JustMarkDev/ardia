#!/usr/bin/env python3
"""Which engine trees an Engine CI run builds.

  plan.py --event pull_request --base <sha>    tree= and build= (Linux-runner platforms whose key differs from the
                                               base's and isn't published yet), mac=, generation-<platform>= for
                                               each platform, and reseed=
                                               (platforms left out because the pull request changes what their tree is
                                               seeded from); only the PR_PLATFORMS build for a pull request
  plan.py --event push|schedule|workflow_dispatch [--only <platform>]
                                               tree= the Linux-runner trees whose key isn't published yet (on a
                                               schedule every one, so each sticky disk is mounted well inside
                                               Blacksmith's 7-day eviction), build= the ones to build, macrunner= the
                                               Mac-runner platforms (mac-arm64, mac-x64, win-arm64) to build; with
                                               --only, needed=true|false for one platform
  plan.py --generation-only --only <platform>  value=<chromium version>-<digest of the pins and the seed-only inputs>

A tree's generation covers everything its seed reads that a build doesn't sync again: the Helium pins, step 1 and
step 3 with the resources it copies, and on Windows its own step 1, toolchain, step 3 and resource list. A change to any
of them is a new generation, so a build never runs on a tree seeded from older inputs: a pull request leaves that
platform out (reseed=), and main fails until the tree is reseeded.

It fails when a key can't be computed where it should be, so no platform is silently left out.
"""

import argparse
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts" / "engine"))
import series_base  # noqa: E402

KEY = ROOT / "engine" / "engine-key.sh"
TREE_PLATFORMS = {"linux-x64": "linux", "win-x64": "win", "linux-arm64": "linux"}
PLATFORMS = [("mac-arm64", "macos"), ("linux-x64", "linux"), ("win-x64", "win"), ("win-arm64", "win"),
             ("mac-x64", "macos"), ("linux-arm64", "linux")]
MAC_RUNNER_PLATFORMS = ["mac-arm64", "win-arm64", "mac-x64"]
PR_PLATFORMS = {"mac-arm64", "linux-x64", "win-x64"}
TABLES = {
    "mac-arm64": "packages/ardiacore/prebuilt-engines.tsv",
    "mac-x64": "packages/ardiacore/prebuilt-engines-mac-x64.tsv",
    "linux-x64": "packages/ardiacore/prebuilt-engines-linux.tsv",
    "linux-arm64": "packages/ardiacore/prebuilt-engines-linux-arm64.tsv",
}
PINS = ["engine/patches/build/helium-pins.ini", "scripts/windows/engine/helium-pins.ini"]
STEP3 = [f"engine/patches/build/{name}" for name in series_base.STEP3_FILES] + ["engine/patches/build/01-sync.sh"]
WIN_STEP3 = [f"scripts/windows/engine/{name}" for name in
             ("01-sync.sh", "toolchain.sh", "cipd.ensure", "03-helium.py", "ardia_resources_win.txt", "env.sh")]
SEED_INPUTS = {
    "mac-arm64": (STEP3, ["engine/patches/build/ardia_resources.txt"]),
    "mac-x64": (STEP3, ["engine/patches/build/ardia_resources.txt"]),
    "linux-x64": (STEP3, ["engine/patches/build/ardia_resources.txt"]),
    "linux-arm64": (STEP3, ["engine/patches/build/ardia_resources.txt"]),
    "win-x64": (STEP3 + WIN_STEP3, ["engine/patches/build/ardia_resources.txt", "scripts/windows/engine/ardia_resources_win.txt"]),
    "win-arm64": (STEP3 + WIN_STEP3, ["engine/patches/build/ardia_resources.txt", "scripts/windows/engine/ardia_resources_win.txt"]),
}


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], check=True, capture_output=True, text=True).stdout.strip()


def key(platform, commit):
    p = subprocess.run([str(KEY), "--platform", platform, commit], capture_output=True, text=True)
    return p.stdout.strip() if p.returncode == 0 else None


def reader(commit):
    if commit is None:
        return lambda path: (ROOT / path).read_bytes() if (ROOT / path).is_file() else None

    def read(path):
        p = subprocess.run(["git", "-C", str(ROOT), "show", f"{commit}:{path}"], capture_output=True)
        return p.stdout if p.returncode == 0 else None
    return read


def resource_sources(text):
    sources = []
    for line in text.decode().splitlines():
        line = line.strip()
        if line and not line.startswith("#"):
            sources.append(line.split()[0])
    return sources


def generation(name, commit=None):
    read = reader(commit)
    env = read("engine/patches/build/env.sh") or b""
    match = re.search(rb'CHROMIUM_VERSION="?([0-9.]+)', env)
    if not match:
        sys.exit(f"plan: engine/patches/build/env.sh at {commit or 'the checkout'} sets no CHROMIUM_VERSION")
    files, listings = SEED_INPUTS[name]
    paths = set(PINS) | set(files)
    for listing in listings:
        paths |= set(resource_sources(read(listing) or b""))
    digest = hashlib.sha256()
    for path in sorted(paths):
        data = read(path)
        digest.update(path.encode() + b"\0" + (hashlib.sha256(data).digest() if data is not None else b"-") + b"\0")
    return f"{match.group(1).decode()}-{digest.hexdigest()[:12]}"


def published(name, k, commit=None):
    read = reader(commit)
    if name not in TABLES:
        return json.loads(read("scripts/windows/engine/prebuilt.json")).get("key") == k
    return any(line.split("\t", 1)[0] == k for line in read(TABLES[name]).decode().splitlines() if not line.startswith("#"))


def release_available(name, head_key, locked):
    if locked:
        git("fetch", "-q", "origin", "main")
        if published(name, head_key, "origin/main"):
            return True
    result = subprocess.run([str(ROOT / "scripts/engine/ci/publish.sh"), "--check-only", "--platform", name],
                            stdout=subprocess.PIPE, text=True)
    if result.returncode and locked:
        sys.exit(f"plan: cannot verify the release for {name} after acquiring the build lock")
    if result.returncode or not result.stdout:
        return False
    row = result.stdout.rstrip("\n")
    if not re.fullmatch(rf"row-{name}={head_key}\t[A-Za-z0-9._-]+\t[0-9a-f]{{64}}", row):
        sys.exit(f"plan: invalid published row for {name}")
    print(row)
    return True


def wanted_platforms(pr, base, head, gens, only="", check_releases=False):
    wanted, reseed = {}, []
    for name, platform in PLATFORMS:
        if only and name != only:
            continue
        if pr and name not in PR_PLATFORMS:
            wanted[name] = False
            continue
        head_key = key(platform, head)
        if pr:
            base_key = key(platform, base)
            if head_key is None and base_key is not None:
                sys.exit(f"plan: the {platform} engine key of {head} can't be computed (engine/engine-key.sh)")
            wanted[name] = head_key is not None and base_key != head_key and not published(name, head_key)
            if wanted[name] and gens[name] != generation(name, base):
                wanted[name] = False
                reseed.append(name)
        else:
            if head_key is None:
                sys.exit(f"plan: the {platform} engine key of main can't be computed (engine/engine-key.sh)")
            wanted[name] = not published(name, head_key)
            if wanted[name] and check_releases:
                wanted[name] = not release_available(name, head_key, bool(only))
    return wanted, reseed


def outputs(pr, wanted, keepalive=False):
    build = [n for n in TREE_PLATFORMS if wanted.get(n)]
    return {
        "tree": list(TREE_PLATFORMS) if keepalive and not pr else build,
        "build": build,
        "mac": wanted.get("mac-arm64", False),
        "macrunner": [n for n in MAC_RUNNER_PLATFORMS if wanted.get(n) and not pr],
    }


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--event", default="")
    p.add_argument("--base", default="")
    p.add_argument("--only", default="", choices=["", *SEED_INPUTS])
    p.add_argument("--generation-only", action="store_true")
    a = p.parse_args()
    if a.generation_only:
        if not a.only:
            sys.exit("plan: --generation-only needs --only <platform>")
        print(f"value={generation(a.only)}")
        return
    pr = a.event == "pull_request"
    if pr and not re.fullmatch(r"[0-9a-f]{40}", a.base):
        sys.exit("plan: a pull request needs --base")
    head = git("rev-parse", "HEAD")
    gens = {name: generation(name) for name, _ in PLATFORMS}
    main_ref = os.environ.get("GITHUB_REF") == "refs/heads/main"
    wanted, reseed = wanted_platforms(pr, a.base, head, gens, a.only, main_ref)
    if a.only:
        print(f"needed={'true' if wanted.get(a.only) else 'false'}")
        return
    plan = outputs(pr, wanted, keepalive=a.event == "schedule")
    print(f"tree={json.dumps(plan['tree'])}")
    print(f"build={json.dumps(plan['build'])}")
    print(f"mac={'true' if plan['mac'] else 'false'}")
    print(f"macrunner={json.dumps(plan['macrunner'])}")
    for name, _ in PLATFORMS:
        print(f"generation-{name}={gens[name]}")
    print(f"reseed={json.dumps(reseed)}")


if __name__ == "__main__":
    main()
