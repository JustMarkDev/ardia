#!/usr/bin/env python3
"""Listings and indexes for mac_tree.sh.

  snapshot_index.py list --root R [--exclude PREFIX]...        every entry under R: path, type, mode, size, mtime_ns,
                                                               link target (tab-separated, sorted); a PREFIX ending
                                                               in _ also drops names that start with it
  snapshot_index.py overlay --base B --now N [--exclude P]...  paths in N that are new or differ from B
  snapshot_index.py reconcile --root R --listing L             removes entries L doesn't have, then fails unless the
                                                               tree's listing equals L
  snapshot_index.py index --prefix P --run ID --commit C --complete true|false --base-sha SHA --base-count N
                          --base-new 0|1 --parts DIR           the index JSON for the parts in DIR
  snapshot_index.py keys INDEX                                 name=key lines for the workflow's cache steps
  snapshot_index.py verify --index INDEX --parts DIR           fails unless every part matches its SHA-256
  snapshot_index.py files --index INDEX --parts DIR --part P   the part's files, in order
  snapshot_index.py sign --index INDEX                         adds an HMAC of the index (TRIPWIRE_KEY, main's secret)
  snapshot_index.py check-signature --index INDEX [--prefix P] fails unless that HMAC is main's (and the index is for
                                                               prefix P): an index anything else saved is refused,
                                                               whatever cache scoping the backend has
"""

import argparse
import hashlib
import hmac
import json
import os
import re
import stat
import sys

KEY = re.compile(r"[A-Za-z0-9._-]{1,400}")
SLOTS = 6
SKIP = {"lost+found"}


def listing(root, excludes):
    rows = []
    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = os.path.relpath(dirpath, root)
        dirnames[:] = sorted(d for d in dirnames if not (rel_dir == "." and d in SKIP))
        for name in sorted(filenames + [d for d in dirnames if os.path.islink(os.path.join(dirpath, d))]):
            full = os.path.join(dirpath, name)
            rel = os.path.relpath(full, root)
            if any(rel == e or rel.startswith(e.rstrip("/") + "/") or (e.endswith("_") and rel.startswith(e)) for e in excludes):
                continue
            st = os.lstat(full)
            target = os.readlink(full) if stat.S_ISLNK(st.st_mode) else ""
            rows.append((rel, oct(stat.S_IFMT(st.st_mode)), oct(st.st_mode & 0o7777), str(st.st_size), str(st.st_mtime_ns), target))
    return rows


def read(path):
    out = {}
    with open(path, encoding="utf-8", errors="surrogateescape") as f:
        for line in f:
            row = line.rstrip("\n").split("\t")
            out[row[0]] = tuple(row[1:])
    return out


def emit(rows):
    for row in rows:
        sys.stdout.write("\t".join(row) + "\n")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 22), b""):
            h.update(chunk)
    return h


def part_files(index, parts, part):
    if part == "base":
        count = int(index["base"]["count"])
        if not 0 < count <= SLOTS:
            sys.exit("snapshot: bad base piece count")
        return [os.path.join(parts, f"base-{i}", "piece") for i in range(1, count + 1)]
    names = {"overlay": "part.tar.zst", "out": "part.tar.zst", "listing": "listing.zst"}
    return [os.path.join(parts, part, names[part])]


def signature(index):
    key = os.environ.get("TRIPWIRE_KEY", "").encode()
    if len(key) < 32:
        sys.exit("snapshot: TRIPWIRE_KEY is missing or short")
    body = json.dumps({k: v for k, v in index.items() if k != "mac"}, sort_keys=True)
    return hmac.new(key, body.encode(), hashlib.sha256).hexdigest()


def check_signature(index, prefix=None):
    if not isinstance(index, dict):
        sys.exit("snapshot: index is not a JSON object")
    if not hmac.compare_digest(signature(index), str(index.get("mac", ""))):
        sys.exit("snapshot: this index isn't one main saved; refusing it")
    if prefix and index.get("prefix") != prefix:
        sys.exit(f"snapshot: this index is for {index.get('prefix')!r}, not {prefix!r}")


def validate_keys(index, prefix=None):
    if not isinstance(index, dict):
        sys.exit("snapshot: index is not a JSON object")
    index_prefix = index.get("prefix")
    if not isinstance(index_prefix, str) or not index_prefix:
        sys.exit("snapshot: index is missing prefix")
    if prefix and index_prefix != prefix:
        sys.exit(f"snapshot: this index is for {index_prefix!r}, not {prefix!r}")
    base = index.get("base")
    if not isinstance(base, dict) or not isinstance(base.get("keys"), list) or not base["keys"]:
        sys.exit("snapshot: index has no base keys")
    keys = {f"base{i}": k for i, k in enumerate(base["keys"], 1)}
    for part in ("overlay", "out", "listing"):
        entry = index.get(part)
        if not isinstance(entry, dict) or not isinstance(entry.get("key"), str):
            sys.exit(f"snapshot: index is missing {part} key")
        keys[part] = entry["key"]
    for name, key in sorted(keys.items()):
        if not isinstance(key, str) or not KEY.fullmatch(key) or not key.startswith(index_prefix + "-"):
            sys.exit(f"snapshot: bad cache key {key!r}")
    return keys, bool(index.get("complete"))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["list", "overlay", "reconcile", "index", "keys", "verify", "files", "sign", "check-signature"])
    p.add_argument("index_file", nargs="?")
    p.add_argument("--root")
    p.add_argument("--exclude", action="append", default=[])
    p.add_argument("--base")
    p.add_argument("--now")
    p.add_argument("--listing")
    p.add_argument("--prefix")
    p.add_argument("--run")
    p.add_argument("--commit")
    p.add_argument("--complete")
    p.add_argument("--base-sha")
    p.add_argument("--base-count")
    p.add_argument("--base-new")
    p.add_argument("--parts")
    p.add_argument("--index")
    p.add_argument("--part", choices=["base", "overlay", "out", "listing"])
    a = p.parse_args()

    if a.command == "list":
        emit(listing(a.root, a.exclude))
    elif a.command == "overlay":
        base, now = read(a.base), read(a.now)
        for rel, row in sorted(now.items()):
            if any(rel == e or rel.startswith(e.rstrip("/") + "/") for e in a.exclude):
                continue
            if base.get(rel) != row:
                print(rel)
    elif a.command == "reconcile":
        want = read(a.listing)
        have = {row[0]: tuple(row[1:]) for row in listing(a.root, [])}
        for rel in sorted(set(have) - set(want), reverse=True):
            os.unlink(os.path.join(a.root, rel))
        for dirpath, _, _ in os.walk(a.root, topdown=False):
            if dirpath != a.root and not os.listdir(dirpath):
                os.rmdir(dirpath)
        have = {row[0]: tuple(row[1:]) for row in listing(a.root, [])}
        missing = sorted(set(want) - set(have))
        differ = sorted(r for r in set(want) & set(have) if want[r] != have[r])
        if missing or differ:
            sys.exit(f"snapshot: restored tree differs from the saved one: {len(missing)} missing, {len(differ)} differ "
                     f"(first: {(missing + differ)[:5]})")
    elif a.command == "index":
        if not re.fullmatch(r"engine-(mac|mac-x64|win-arm64)-[A-Za-z0-9._-]+", a.prefix) or not re.fullmatch(r"[0-9]+(-[0-9]+)+", a.run):
            sys.exit("snapshot: bad --prefix or --run")
        index = {"format": 1, "prefix": a.prefix, "run": a.run, "commit": a.commit, "complete": a.complete == "true",
                 "base": {"sha256": a.base_sha, "count": int(a.base_count),
                          "keys": [f"{a.prefix}-base-{a.base_sha[:16]}-{i}" for i in range(1, int(a.base_count) + 1)]}}
        for part in ("overlay", "out", "listing"):
            (path,) = part_files(index, a.parts, part)
            index[part] = {"sha256": sha256(path).hexdigest(), "key": f"{a.prefix}-{part}-{a.run}"}
        index["base_new"] = a.base_new == "1"
        print(json.dumps(index, sort_keys=True))
    elif a.command == "keys":
        keys, complete = validate_keys(json.load(open(a.index_file)))
        for name, key in sorted(keys.items()):
            print(f"{name}={key}")
        print(f"complete={'true' if complete else 'false'}")
    elif a.command == "verify":
        index = json.load(open(a.index))
        base = hashlib.sha256()
        for path in part_files(index, a.parts, "base"):
            with open(path, "rb") as f:
                for chunk in iter(lambda: f.read(1 << 22), b""):
                    base.update(chunk)
        if base.hexdigest() != index["base"]["sha256"]:
            sys.exit("snapshot: the base doesn't match its SHA-256")
        for part in ("overlay", "out", "listing"):
            (path,) = part_files(index, a.parts, part)
            if sha256(path).hexdigest() != index[part]["sha256"]:
                sys.exit(f"snapshot: {part} doesn't match its SHA-256")
    elif a.command == "sign":
        index = json.load(open(a.index))
        index["mac"] = signature(index)
        with open(a.index + ".tmp", "w") as f:
            json.dump(index, f, sort_keys=True)
        os.replace(a.index + ".tmp", a.index)
    elif a.command == "check-signature":
        check_signature(json.load(open(a.index)), a.prefix)
    elif a.command == "files":
        print("\n".join(part_files(json.load(open(a.index)), a.parts, a.part)))


if __name__ == "__main__":
    main()
