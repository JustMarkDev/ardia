#!/usr/bin/env python3
"""Listings and indexes for mac_tree.sh.

  snapshot_index.py list --root R [--exclude PREFIX]...        every entry under R: path, type, mode, size, mtime_ns,
                                                               link target (tab-separated, sorted); a PREFIX ending
                                                               in _ also drops names that start with it
  snapshot_index.py overlay --base B --now N [--exclude P]...  paths in N that are new or differ from B
  snapshot_index.py reconcile --root R --listing L             removes entries L doesn't have, then fails unless the
                                                               tree's listing equals L
  snapshot_index.py index --prefix P --run ID --commit C --complete true|false --base-sha SHA --base-count N
                          --base-new 0|1 --parts DIR [--part-digests DIR]  the index JSON for the parts in DIR
  snapshot_index.py hash-write --out PATH --digest-out PATH    write stdin to PATH while recording its stat-bound SHA-256
  snapshot_index.py keys INDEX                                 name=key lines for the workflow's cache steps
  snapshot_index.py verify --index INDEX --parts DIR           fails unless every part matches its SHA-256
  snapshot_index.py files --index INDEX --parts DIR --part P   the part's files, in order
  snapshot_index.py sign --index INDEX                         adds an HMAC of the index (TRIPWIRE_KEY, main's secret)
  snapshot_index.py check-signature --index INDEX [--prefix P] fails unless that HMAC is main's (and the index is for
                                                               prefix P): an index anything else saved is refused,
                                                               whatever cache scoping the backend has
"""

import argparse
import concurrent.futures
import hashlib
import hmac
import json
import os
import pathlib
import re
import stat
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import tree_scan

KEY = re.compile(r"[A-Za-z0-9._-]{1,400}")
SLOTS = 6
SKIP = {"lost+found"}


def list_shard(job, excludes, collect_dirs):
    rows = []
    dirs = [] if collect_dirs else None
    for rel, path, st in tree_scan.entries(job, excludes, dirs):
        target = os.readlink(path) if stat.S_ISLNK(st.st_mode) else ""
        rows.append((rel, oct(stat.S_IFMT(st.st_mode)), oct(st.st_mode & 0o7777), str(st.st_size), str(st.st_mtime_ns), target))
    return rows, dirs


def listing(root, excludes, directories=None):
    if not os.path.isdir(root):
        return []
    jobs = list(tree_scan.shards(tree_scan.root_task(root), SKIP, excludes))
    rows = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=tree_scan.workers(jobs)) as pool:
        futures = [pool.submit(list_shard, job, excludes, directories is not None) for job in jobs]
        for future in futures:
            chunk, dirs = future.result()
            rows.extend(chunk)
            if directories is not None:
                directories.extend(dirs)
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


def split_base(source, parts, piece_size=3 << 30):
    combined = hashlib.sha256()
    pieces = []
    while chunk := source.read(min(piece_size, 4 << 20)):
        if len(pieces) == SLOTS:
            sys.exit("snapshot: base exceeds available slots")
        folder = pathlib.Path(parts) / f"base-{len(pieces) + 1}"
        folder.mkdir()
        piece = hashlib.sha256()
        with (folder / "piece").open("wb") as target:
            while chunk:
                target.write(chunk)
                combined.update(chunk)
                piece.update(chunk)
                chunk = source.read(min(piece_size - target.tell(), 4 << 20))
        pieces.append(piece.hexdigest())
    if not pieces:
        sys.exit("snapshot: empty base")
    return {"sha256": combined.hexdigest(), "pieces": pieces}


def legacy_base(paths):
    h = hashlib.sha256()
    pieces = []
    for path in paths:
        piece = hashlib.sha256()
        with open(path, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 22), b""):
                h.update(chunk)
                piece.update(chunk)
        pieces.append(piece.hexdigest())
    return h.hexdigest(), pieces


def reconcile(root, listing_path):
    root = str(root)
    want = read(listing_path)
    directories = []
    nonempty = set()
    differ = []
    for rel, *fields in listing(root, [], directories):
        expected = want.pop(rel, None)
        if expected is None:
            os.unlink(os.path.join(root, rel))
            continue
        nonempty.add(rel.rpartition("/")[0])
        if expected != tuple(fields):
            differ.append(rel)
    for rel in reversed(directories[1:]):
        if rel in nonempty:
            nonempty.add(rel.rpartition("/")[0])
        else:
            os.rmdir(os.path.join(root, rel))
    missing = sorted(want)
    differ.sort()
    if missing or differ:
        sys.exit(f"snapshot: restored tree differs from the saved one: {len(missing)} missing, {len(differ)} differ "
                 f"(first: {(missing + differ)[:5]})")


def hash_write(source, out_path, digest_out):
    h = hashlib.sha256()
    with open(out_path, "wb") as target:
        while chunk := source.read(4 << 20):
            target.write(chunk)
            h.update(chunk)
    st = os.lstat(out_path)
    record = {
        "sha256": h.hexdigest(),
        "size": st.st_size,
        "mtime_ns": st.st_mtime_ns,
        "ino": st.st_ino,
        "dev": st.st_dev,
    }
    tmp = f"{digest_out}.tmp"
    with open(tmp, "w", encoding="utf-8") as handle:
        json.dump(record, handle, sort_keys=True)
    os.replace(tmp, digest_out)


def part_digest(path, digest_path):
    if digest_path and os.path.isfile(digest_path) and not os.path.islink(digest_path):
        try:
            entry = json.loads(pathlib.Path(digest_path).read_text())
            st = os.lstat(path)
        except (OSError, ValueError):
            entry = None
            st = None
        if (isinstance(entry, dict) and st is not None and stat.S_ISREG(st.st_mode)
                and st.st_size == entry.get("size")
                and st.st_mtime_ns == entry.get("mtime_ns")
                and st.st_ino == entry.get("ino")
                and st.st_dev == entry.get("dev")
                and isinstance(entry.get("sha256"), str)
                and re.fullmatch(r"[0-9a-f]{64}", entry["sha256"])):
            return entry["sha256"]
    return tree_scan.digest(path)


def build_index(prefix, run, commit, complete, base_sha, base_count, base_new, parts, verified=None, part_digests=None):
    if not re.fullmatch(r"engine-(mac|mac-x64|win-arm64)-[A-Za-z0-9._-]+", prefix) or not re.fullmatch(r"[0-9]+(-[0-9]+)+", run):
        sys.exit("snapshot: bad --prefix or --run")
    index = {"format": 1, "prefix": prefix, "run": run, "commit": commit, "complete": complete == "true",
             "base": {"sha256": base_sha, "count": int(base_count),
                      "keys": [f"{prefix}-base-{base_sha[:16]}-{i}" for i in range(1, int(base_count) + 1)]}}
    other_paths = {part: part_files(index, parts, part)[0] for part in ("overlay", "out", "listing")}
    with concurrent.futures.ThreadPoolExecutor(max_workers=SLOTS + 3) as pool:
        part_futures = {
            part: pool.submit(
                part_digest,
                path,
                os.path.join(part_digests, f"{part}.json") if part_digests else None,
            )
            for part, path in other_paths.items()
        }
        if base_new == "1" and not verified:
            index["base"]["pieces"] = list(pool.map(tree_scan.digest, part_files(index, parts, "base")))
        elif verified and verified["sha256"] == base_sha and len(verified["pieces"]) == int(base_count):
            index["base"]["pieces"] = verified["pieces"]
        for part in ("overlay", "out", "listing"):
            index[part] = {"sha256": part_futures[part].result(), "key": f"{prefix}-{part}-{run}"}
    mtimes = pathlib.Path(parts) / "out/mtimes.gz"
    if mtimes.exists():
        index["out"]["mtimes_sha256"] = tree_scan.digest(mtimes)
    index["base_new"] = base_new == "1"
    return index


def load_inline_digests(parts):
    path = pathlib.Path(parts) / ".inline-digests.json"
    if not path.is_file() or path.is_symlink():
        return {}
    try:
        record = json.loads(path.read_text())
    except (OSError, ValueError):
        return {}
    if not isinstance(record, dict) or record.get("format") != 1 or not isinstance(record.get("files"), dict):
        return {}
    if os.environ.get("TRIPWIRE_KEY"):
        if not hmac.compare_digest(signature(record), str(record.get("mac", ""))):
            return {}
    return record["files"]


def digest_with_inline(path, parts, inline_digests):
    if inline_digests:
        try:
            rel = pathlib.Path(path).relative_to(parts).as_posix()
        except ValueError:
            rel = None
        entry = inline_digests.get(rel) if rel else None
        if isinstance(entry, dict):
            try:
                st = os.lstat(path)
            except OSError:
                st = None
            if (st is not None and stat.S_ISREG(st.st_mode)
                    and st.st_size == entry.get("size")
                    and st.st_mtime_ns == entry.get("mtime_ns")
                    and st.st_ino == entry.get("ino")
                    and st.st_dev == entry.get("dev")
                    and isinstance(entry.get("sha256"), str)):
                return entry["sha256"]
    return tree_scan.digest(path)


def verify_parts(index, parts):
    base_paths = part_files(index, parts, "base")
    other_paths = {part: part_files(index, parts, part)[0] for part in ("overlay", "out", "listing")}
    base = index["base"]
    inline_digests = load_inline_digests(parts)
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(base_paths) + 3) as pool:
        part_futures = {part: pool.submit(digest_with_inline, path, parts, inline_digests) for part, path in other_paths.items()}
        if "pieces" in base:
            pieces = list(pool.map(lambda p: digest_with_inline(p, parts, inline_digests), base_paths))
            valid = pieces == base["pieces"]
        else:
            combined, pieces = legacy_base(base_paths)
            valid = combined == base["sha256"]
        if not valid:
            sys.exit("snapshot: the base doesn't match its SHA-256")
        for part in ("overlay", "out", "listing"):
            if part_futures[part].result() != index[part]["sha256"]:
                sys.exit(f"snapshot: {part} doesn't match its SHA-256")
    expected = index["out"].get("mtimes_sha256")
    if expected and digest_with_inline(pathlib.Path(parts) / "out/mtimes.gz", parts, inline_digests) != expected:
        sys.exit("snapshot: recorded mtimes don't match their SHA-256")
    return {"sha256": base["sha256"], "pieces": pieces}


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
    p.add_argument("command", choices=["list", "split", "overlay", "reconcile", "index", "hash-write", "keys", "verify", "files", "sign", "check-signature"])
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
    p.add_argument("--part-digests")
    p.add_argument("--out")
    p.add_argument("--digest-out")
    p.add_argument("--verified-base")
    p.add_argument("--index")
    p.add_argument("--part", choices=["base", "overlay", "out", "listing"])
    a = p.parse_args()

    if a.command == "list":
        emit(listing(a.root, a.exclude))
    elif a.command == "hash-write":
        if not a.out or not a.digest_out:
            sys.exit("snapshot: hash-write needs --out and --digest-out")
        hash_write(sys.stdin.buffer, a.out, a.digest_out)
    elif a.command == "overlay":
        base, now = read(a.base), read(a.now)
        for rel, row in sorted(now.items()):
            if any(rel == e or rel.startswith(e.rstrip("/") + "/") for e in a.exclude):
                continue
            if base.get(rel) != row:
                print(rel)
    elif a.command == "reconcile":
        reconcile(a.root, a.listing)
    elif a.command == "index":
        verified = json.loads(a.verified_base) if a.verified_base else None
        if verified:
            check_signature(verified, a.prefix)
        index = build_index(
            a.prefix, a.run, a.commit, a.complete, a.base_sha, a.base_count, a.base_new, a.parts,
            verified, a.part_digests,
        )
        print(json.dumps(index, sort_keys=True))
    elif a.command == "keys":
        keys, complete = validate_keys(json.load(open(a.index_file)))
        for name, key in sorted(keys.items()):
            print(f"{name}={key}")
        print(f"complete={'true' if complete else 'false'}")
    elif a.command in ("verify", "split"):
        if a.command == "split":
            verified = split_base(sys.stdin.buffer, a.parts)
            metadata = pathlib.Path(a.root) / ".ardia-ci-base.tsv"
            metadata.write_text(f"{verified['sha256']}\t{len(verified['pieces'])}\n")
            verified["prefix"] = a.prefix
        else:
            index = json.loads(pathlib.Path(a.index).read_text())
            if os.environ.get("TRIPWIRE_KEY"):
                check_signature(index)
            verified = verify_parts(index, a.parts)
            verified["prefix"] = index["prefix"]
        if os.environ.get("TRIPWIRE_KEY"):
            verified["mac"] = signature(verified)
            print(json.dumps(verified))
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
