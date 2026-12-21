#!/usr/bin/env python3
"""A main-only seal on a sticky-disk tree: proves the tree a main job starts from is exactly the one the last
successful main job left, every byte of it.

  tripwire.py verify --root R --platform P --generation G --state S    before a main job builds
  tripwire.py seal --root R --platform P --generation G --state S --commit SHA --run ID
                                                                       after its build and package succeeded

The seal is a manifest of every entry under R (path, type, mode, size, mtime_ns, and the sha256 of each file or the
target of each symlink), gzip'd at R/.ardia-ci-seal/manifest.gz, plus an HMAC (TRIPWIRE_KEY, which only the
engine-publish environment holds) over the manifest's sha256, the platform, the generation, the commit and the run.
A mount point under R (the Windows toolchain's ciopfs view) fails both commands: tree.sh release unmounts it first, so
only the backing files are sealed.
verify hashes every file again and fails on any difference, a seal for another platform or generation, or a tree with
no seal; it leaves its table at S so seal re-hashes only what the build changed. An empty disk verifies as cold.
"""

import argparse
import concurrent.futures
import gzip
import hashlib
import hmac
import json
import os
import pathlib
import shutil
import stat
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import tree_scan

SEAL_DIR = ".ardia-ci-seal"
SKIP = {SEAL_DIR, "lost+found"}
V2 = b"tripwire-v2\n"
LARGE_FILE_BYTES = 4 << 20
BATCH_MAX_FILES = 256
BATCH_MAX_BYTES = 8 << 20


def walk_entries(root):
    yield from tree_scan.walk(tree_scan.root_task(root, True), SKIP)


def escape(value):
    return value.replace("%", "%25").replace("\t", "%09").replace("\n", "%0a")


def unescape(value):
    return value.replace("%0a", "\n").replace("%09", "\t").replace("%25", "%")


def init_worker(reuse):
    global reuse_rows
    os.environ.pop("TRIPWIRE_KEY", None)
    reuse_rows = reuse


def collect_shard(job):
    records = []
    for rel, full, st in tree_scan.entries(job):
        kind, mode, size, mtime = stat.S_IFMT(st.st_mode), st.st_mode & 0o7777, st.st_size, st.st_mtime_ns
        target = os.readlink(full) if stat.S_ISLNK(st.st_mode) else None
        records.append((rel, full, kind, mode, size, mtime, target))
    return records


def pack_lpt_batches(items):
    ordered = sorted(items, key=lambda item: item[2], reverse=True)
    batches = []
    current = []
    current_bytes = 0
    for item in ordered:
        size = item[2]
        if size >= LARGE_FILE_BYTES:
            batches.append([item])
            continue
        if current and (len(current) >= BATCH_MAX_FILES or current_bytes + size > BATCH_MAX_BYTES):
            batches.append(current)
            current = []
            current_bytes = 0
        current.append(item)
        current_bytes += size
    if current:
        batches.append(current)
    return batches


def hash_batch(batch):
    return [(idx, tree_scan.digest(full, size)) for idx, full, size in batch]


def metadata_diff(records, expected):
    seen = set()
    diff = []
    for rel, _full, kind, mode, size, mtime, target in records:
        seen.add(rel)
        old = expected.get(rel)
        if old is None:
            diff.append(rel)
            continue
        if kind == stat.S_IFREG:
            if old[:4] != (kind, mode, size, mtime):
                diff.append(rel)
        elif kind == stat.S_IFLNK:
            if old != (kind, mode, size, mtime, "->" + target):
                diff.append(rel)
        else:
            if old != (kind, mode, size, mtime, "special"):
                diff.append(rel)
    for rel in expected:
        if rel not in seen:
            diff.append(rel)
    diff.sort()
    return diff


def collect_records(root, expected_blob=None):
    jobs = list(tree_scan.shards(tree_scan.root_task(root, True), SKIP, ()))
    walk_workers = min(32, max(1, (os.cpu_count() or 1) * 2), max(1, len(jobs) + (1 if expected_blob is not None else 0)))
    records = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=walk_workers) as pool:
        sealed_future = pool.submit(decode, expected_blob) if expected_blob is not None else None
        futures = [pool.submit(collect_shard, job) for job in jobs]
        for future in futures:
            records.extend(future.result())
        sealed = sealed_future.result() if sealed_future is not None else None
    return records, sealed


def hash_records(records, reuse=None):
    reuse = reuse or {}
    digests = {}
    to_hash = []
    for idx, (rel, full, kind, mode, size, mtime, _target) in enumerate(records):
        if kind != stat.S_IFREG:
            continue
        old = reuse.get(rel)
        if old and old[:4] == (kind, mode, size, mtime):
            digests[idx] = old[4]
        else:
            to_hash.append((idx, full, size))
    if to_hash:
        batches = pack_lpt_batches(to_hash)
        max_workers = min(os.cpu_count() or 1, len(batches))
        if max_workers <= 1:
            for batch in batches:
                for idx, value in hash_batch(batch):
                    digests[idx] = value
        else:
            with concurrent.futures.ThreadPoolExecutor(max_workers=max_workers) as pool:
                for result in pool.map(hash_batch, batches):
                    for idx, value in result:
                        digests[idx] = value
    rows = []
    for idx, (rel, _full, kind, mode, size, mtime, target) in enumerate(records):
        if kind == stat.S_IFLNK:
            value = "->" + escape(target)
        elif kind == stat.S_IFREG:
            value = digests[idx]
        else:
            value = "special"
        rows.append(f"{escape(rel)}\t{kind}\t{mode}\t{size}\t{mtime}\t{value}\n")
    return V2 + "".join(rows).encode("utf-8", "surrogateescape")


def scan(root, reuse=None, legacy=None):
    records, sealed = collect_records(root, expected_blob=legacy)
    return hash_records(records, reuse=reuse), sealed


def decode(blob):
    rows = {}
    if blob.startswith(V2):
        for line in blob.decode("utf-8", "surrogateescape").split("\n")[1:-1]:
            rel, kind, mode, size, mtime, value = line.split("\t")
            rows[unescape(rel)] = (int(kind), int(mode), int(size), int(mtime), unescape(value))
    else:
        for line in blob.decode("utf-8", "surrogateescape").split("\n"):
            if line:
                rel, *row = json.loads(line)
                rows[rel] = tuple(row)
    return rows


def signature(key, manifest_sha, platform, generation, commit, run, version=1):
    message = json.dumps([version, manifest_sha, platform, generation, commit, run])
    return hmac.new(key, message.encode(), hashlib.sha256).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["verify", "seal"])
    p.add_argument("--root", required=True)
    p.add_argument("--platform", required=True)
    p.add_argument("--generation", required=True)
    p.add_argument("--state", required=True)
    p.add_argument("--commit", default="")
    p.add_argument("--run", default="")
    a = p.parse_args()
    key = os.environ.pop("TRIPWIRE_KEY", "").encode()
    if len(key) < 32:
        sys.exit("tripwire: TRIPWIRE_KEY is missing or short")
    root, seal_dir, state = pathlib.Path(a.root), pathlib.Path(a.root) / SEAL_DIR, pathlib.Path(a.state)

    if a.command == "verify":
        if not (seal_dir / "seal.json").exists():
            if any(e.name not in SKIP for e in root.iterdir()):
                sys.exit("tripwire: the tree has files but no seal: reseed it")
            state.write_text(json.dumps({"cold": True}))
            print("tripwire: empty disk (cold)")
            return
        seal = json.loads((seal_dir / "seal.json").read_text())
        blob = gzip.decompress((seal_dir / "manifest.gz").read_bytes())
        manifest_sha = hashlib.sha256(blob).hexdigest()
        version = seal.get("format", 1)
        if version not in (1, 2) or (version == 2) != blob.startswith(V2):
            sys.exit("tripwire: invalid seal format")
        expected = signature(key, manifest_sha, a.platform, a.generation, seal.get("commit", ""), seal.get("run", ""), version)
        if not hmac.compare_digest(expected, str(seal.get("mac", ""))):
            sys.exit("tripwire: the seal isn't a main job's for this platform and generation: reseed the tree")
        records, sealed = collect_records(root, expected_blob=blob)
        diff = metadata_diff(records, sealed)
        if diff:
            sys.exit(f"tripwire: {len(diff)} entries differ from main's run {seal.get('run')} (first: {diff[:5]}): "
                     "something other than a successful main job committed this disk. Reseed it and check "
                     "sticky-disk branch protection")
        live = hash_records(records)
        now = decode(live) if version == 1 else live
        if now != (sealed if version == 1 else blob):
            if version == 2:
                now = decode(live)
            diff = sorted(set(now) ^ set(sealed) | {r for r in now.keys() & sealed.keys() if now[r] != sealed[r]})
            sys.exit(f"tripwire: {len(diff)} entries differ from main's run {seal.get('run')} (first: {diff[:5]}): "
                     "something other than a successful main job committed this disk. Reseed it and check "
                     "sticky-disk branch protection")
        shutil.copyfile(seal_dir / "manifest.gz", state)
        count = live.count(b"\n") - 1
        print(f"tripwire: {count} entries match main's run {seal.get('run')} ({seal.get('commit', '')[:12]})")
        return

    reuse = None
    if state.exists():
        with state.open("rb") as f:
            if f.read(2) == b"\x1f\x8b":
                reuse = decode(gzip.decompress(state.read_bytes()))
    blob, _ = scan(root, reuse)
    manifest_sha = hashlib.sha256(blob).hexdigest()
    seal_dir.mkdir(exist_ok=True)
    (seal_dir / "manifest.gz.tmp").write_bytes(gzip.compress(blob, 1))
    body = {"format": 2, "platform": a.platform, "generation": a.generation, "commit": a.commit, "run": a.run,
            "mac": signature(key, manifest_sha, a.platform, a.generation, a.commit, a.run, 2)}
    (seal_dir / "seal.json.tmp").write_text(json.dumps(body, sort_keys=True) + "\n")
    os.replace(seal_dir / "manifest.gz.tmp", seal_dir / "manifest.gz")
    os.replace(seal_dir / "seal.json.tmp", seal_dir / "seal.json")
    count = blob.count(b"\n") - 1
    print(f"tripwire: sealed {count} entries for {a.platform} {a.generation} at {a.commit[:12]}")


if __name__ == "__main__":
    main()
