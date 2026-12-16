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
import subprocess
import sys

SEAL_DIR = ".ardia-ci-seal"
SKIP = {SEAL_DIR, "lost+found"}
LARGE_FILE_BYTES = 1 << 20
BATCH_MAX_FILES = 512
BATCH_MAX_BYTES = 65536
EMPTY_SHA256 = b"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"


def walk_entries(root):
    root_str = os.fspath(root)
    root_st = os.stat(root_str)
    stack = [(root_str, "", root_st.st_dev, root_st.st_ino)]
    while stack:
        dirpath, rel_prefix, parent_dev, parent_ino = stack.pop()
        dirs = []
        items = []
        with os.scandir(dirpath) as entries:
            for entry in entries:
                if entry.is_dir(follow_symlinks=False):
                    if not rel_prefix and entry.name in SKIP:
                        continue
                    dirs.append(entry)
                else:
                    items.append(entry)
        dirs.sort(key=lambda e: e.name)
        items.sort(key=lambda e: e.name)
        for entry in dirs:
            st = entry.stat(follow_symlinks=False)
            if st.st_dev != parent_dev or st.st_ino == parent_ino:
                sys.exit(f"tripwire: {entry.path} is a mount point; unmount it first (tree.sh release)")
        for entry in items:
            rel = f"{rel_prefix}/{entry.name}" if rel_prefix else entry.name
            yield rel, entry.path, entry.stat(follow_symlinks=False)
        for entry in reversed(dirs):
            st = entry.stat(follow_symlinks=False)
            child_rel = f"{rel_prefix}/{entry.name}" if rel_prefix else entry.name
            stack.append((entry.path, child_rel, st.st_dev, st.st_ino))


def walk(root):
    for rel, full, _ in walk_entries(root):
        yield rel, full


def sha(full):
    fd = os.open(full, os.O_RDONLY)
    try:
        h = hashlib.sha256()
        while True:
            chunk = os.read(fd, 1 << 20)
            if not chunk:
                break
            h.update(chunk)
        return h.hexdigest()
    finally:
        os.close(fd)


def sha_batch_py(paths):
    return [sha(path) for path in paths]


def helper_env():
    return {k: v for k, v in os.environ.items() if k != "TRIPWIRE_KEY"}


def sha256sum_bin():
    exe = shutil.which("sha256sum")
    if not exe:
        return None
    try:
        probe = subprocess.run([exe, "-z", "--", os.devnull], capture_output=True, env=helper_env())
    except OSError:
        return None
    devnull = os.fsencode(os.devnull)
    if probe.returncode == 0 and probe.stdout in (
        EMPTY_SHA256 + b"  " + devnull + b"\0",
        EMPTY_SHA256 + b" *" + devnull + b"\0",
    ):
        return exe
    return None


def sha_batch_cmd(exe, paths, env=None):
    proc = subprocess.run([exe, "-z", "--", *paths], capture_output=True, check=True, env=helper_env() if env is None else env)
    records = proc.stdout.split(b"\0")
    if not records or records[-1] != b"" or len(records) - 1 != len(paths):
        raise RuntimeError(f"tripwire: unexpected sha256sum record count ({len(records) - 1} != {len(paths)})")
    digests = []
    for path, rec in zip(paths, records[:-1]):
        if len(rec) < 66 or rec[64:66] not in (b"  ", b" *") or rec[66:] != os.fsencode(path):
            raise RuntimeError(f"tripwire: unexpected sha256sum output for {path!r}")
        digests.append(rec[:64].decode("ascii"))
    return digests


def table(root, reuse=None):
    rows = {}
    exe = sha256sum_bin()
    if exe:
        workers = max(4, os.cpu_count() or 8)
        env = helper_env()
        hash_batch = lambda paths: sha_batch_cmd(exe, paths, env)
    else:
        workers = min(16, max(4, os.cpu_count() or 8))
        hash_batch = sha_batch_py
    pending = []
    batch_rels, batch_paths, batch_bytes = [], [], 0
    pool = concurrent.futures.ThreadPoolExecutor(max_workers=workers)
    try:
        for rel, full, st in walk_entries(root):
            kind = stat.S_IFMT(st.st_mode)
            meta = (kind, st.st_mode & 0o7777, st.st_size, st.st_mtime_ns)
            if stat.S_ISLNK(st.st_mode):
                rows[rel] = (*meta, "->" + os.readlink(full))
            elif stat.S_ISREG(st.st_mode):
                old = reuse.get(rel) if reuse else None
                if old and tuple(old[:4]) == meta:
                    rows[rel] = tuple(old)
                else:
                    rows[rel] = meta
                    if st.st_size >= LARGE_FILE_BYTES:
                        pending.append(([rel], pool.submit(hash_batch, [full])))
                    else:
                        path_bytes = len(os.fsencode(full)) + 1
                        if batch_paths and (len(batch_paths) >= BATCH_MAX_FILES or batch_bytes + path_bytes > BATCH_MAX_BYTES):
                            pending.append((batch_rels, pool.submit(hash_batch, batch_paths)))
                            batch_rels, batch_paths, batch_bytes = [], [], 0
                        batch_rels.append(rel)
                        batch_paths.append(full)
                        batch_bytes += path_bytes
            else:
                rows[rel] = (*meta, "special")
        if batch_paths:
            pending.append((batch_rels, pool.submit(hash_batch, batch_paths)))
        for rels, future in pending:
            for rel, digest in zip(rels, future.result()):
                rows[rel] = (*rows[rel], digest)
    except BaseException:
        pool.shutdown(wait=True, cancel_futures=True)
        raise
    else:
        pool.shutdown(wait=True)
    return rows


def encode(rows):
    lines = [json.dumps([rel, *row], ensure_ascii=False) for rel, row in sorted(rows.items())]
    return ("\n".join(lines) + "\n").encode("utf-8", "surrogateescape")


def decode(blob):
    rows = {}
    for line in blob.decode("utf-8", "surrogateescape").splitlines():
        rel, *row = json.loads(line)
        rows[rel] = tuple(row)
    return rows


def signature(key, manifest_sha, platform, generation, commit, run):
    message = json.dumps([1, manifest_sha, platform, generation, commit, run])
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
    key = os.environ.get("TRIPWIRE_KEY", "").encode()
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
        expected = signature(key, manifest_sha, a.platform, a.generation, seal.get("commit", ""), seal.get("run", ""))
        if not hmac.compare_digest(expected, str(seal.get("mac", ""))):
            sys.exit("tripwire: the seal isn't a main job's for this platform and generation: reseed the tree")
        sealed = decode(blob)
        now = table(root)
        if now != sealed:
            diff = sorted(set(now) ^ set(sealed) | {r for r in now.keys() & sealed.keys() if now[r] != sealed[r]})
            sys.exit(f"tripwire: {len(diff)} entries differ from main's run {seal.get('run')} (first: {diff[:5]}): "
                     "something other than a successful main job committed this disk. Reseed it and check "
                     "sticky-disk branch protection")
        shutil.copyfile(seal_dir / "manifest.gz", state)
        print(f"tripwire: {len(now)} entries match main's run {seal.get('run')} ({seal.get('commit', '')[:12]})")
        return

    reuse = None
    if state.exists() and state.read_bytes()[:2] == b"\x1f\x8b":
        reuse = decode(gzip.decompress(state.read_bytes()))
    rows = table(root, reuse)
    blob = encode(rows)
    manifest_sha = hashlib.sha256(blob).hexdigest()
    seal_dir.mkdir(exist_ok=True)
    (seal_dir / "manifest.gz.tmp").write_bytes(gzip.compress(blob, 1))
    body = {"format": 1, "platform": a.platform, "generation": a.generation, "commit": a.commit, "run": a.run,
            "mac": signature(key, manifest_sha, a.platform, a.generation, a.commit, a.run)}
    (seal_dir / "seal.json.tmp").write_text(json.dumps(body, sort_keys=True) + "\n")
    os.replace(seal_dir / "manifest.gz.tmp", seal_dir / "manifest.gz")
    os.replace(seal_dir / "seal.json.tmp", seal_dir / "seal.json")
    print(f"tripwire: sealed {len(rows)} entries for {a.platform} {a.generation} at {a.commit[:12]}")


if __name__ == "__main__":
    main()
