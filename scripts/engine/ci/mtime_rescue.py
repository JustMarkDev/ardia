#!/usr/bin/env python3
"""Makes siso's recorded state agree with a restored tree wherever the bytes are the same, so a tree that moved between
machines (a restored snapshot, a new runner image) builds incrementally instead of from scratch.

  mtime_rescue.py --out <out dir> [--siso <siso binary>] [--writable <prefix>]... [--dry-run]

It exports .siso_fs_state (siso fs export), and for every file or symlink entry whose mtime on disk differs from the
recorded one it checks the content: a file's SHA-256 against the recorded digest, a symlink's target against the
recorded target. When they match it puts the recorded mtime back on the disk if the path is under a --writable prefix
(default: the Chromium src the out dir belongs to), and otherwise (Xcode, a toolchain mount) patches the entry to the
disk's mtime and imports the state back (siso fs import). Entries whose content differs are left for siso to rebuild.
It prints how many entries were already right, restored, patched and changed.
"""

import argparse
import concurrent.futures
import gzip
import hashlib
import json
import os
import pathlib
import subprocess
import sys
import threading

FILE, SYMLINK = 1, 3


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 22), b""):
            h.update(chunk)
    return h.hexdigest()


def judge(entry, writable):
    name = entry["name"]
    recorded = int(entry.get("id", {}).get("mod_time", 0))
    try:
        st = os.lstat(name)
    except FileNotFoundError:
        return "missing", entry
    if st.st_mtime_ns == recorded:
        return "right", entry
    kind = entry.get("kind")
    if kind == SYMLINK:
        if not os.path.islink(name) or os.readlink(name) != entry.get("target"):
            return "changed", entry
    elif kind == FILE:
        digest = entry.get("digest")
        if not digest or not os.path.isfile(name) or os.path.islink(name):
            return "changed", entry
        if st.st_size != int(digest.get("size_bytes", -1)) or sha256(name) != digest.get("hash"):
            return "changed", entry
    else:
        return "right", entry
    if any(name.startswith(prefix) for prefix in writable):
        return "restore", entry
    return "patch", entry


def mtimes_match(record, state):
    if record["out"] != str(state.parent) or record["state"] != sha256(state):
        return False
    entries = record["entries"]
    if len(entries) <= 512:
        for name, recorded in entries:
            try:
                if os.lstat(name).st_mtime_ns != recorded:
                    return False
            except FileNotFoundError:
                continue
        return True
    workers = min(16, (os.cpu_count() or 6) * 2)
    chunk_size = max(256, (len(entries) + workers * 4 - 1) // (workers * 4))
    chunks = [entries[i:i + chunk_size] for i in range(0, len(entries), chunk_size)]
    mismatch = threading.Event()

    def check_chunk(chunk):
        for name, recorded in chunk:
            if mismatch.is_set():
                return False
            try:
                if os.lstat(name).st_mtime_ns != recorded:
                    mismatch.set()
                    return False
            except FileNotFoundError:
                continue
        return True

    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        return all(pool.map(check_chunk, chunks))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--out", required=True)
    p.add_argument("--siso")
    p.add_argument("--save-mtimes", type=pathlib.Path)
    p.add_argument("--index", type=pathlib.Path)
    p.add_argument("--writable", action="append", default=[])
    p.add_argument("--dry-run", action="store_true")
    a = p.parse_args()
    out = pathlib.Path(a.out).resolve()
    src = out.parent.parent
    siso = a.siso or str(src / "third_party/siso/cipd/siso")
    given = a.writable or [str(pathlib.Path(a.out).parent.parent)]
    writable = sorted({str(pathlib.Path(w)) + "/" for w in given} | {str(pathlib.Path(w).resolve()) + "/" for w in given})
    state_path = out / ".siso_fs_state"
    if not state_path.exists():
        sys.exit(f"mtime_rescue: no .siso_fs_state in {out}")
    if a.index:
        expected = json.loads(a.index.read_text())["out"].get("mtimes_sha256")
        if expected:
            path = a.index.parent / "out/mtimes.gz"
            if sha256(path) != expected:
                sys.exit("mtime_rescue: recorded mtimes don't match their SHA-256")
            with gzip.open(path) as f:
                if mtimes_match(json.load(f), state_path):
                    print("mtime_rescue: all present entries match")
                    return
    exported = subprocess.run([siso, "fs", "export", "-C", str(out)], capture_output=True, check=True).stdout
    state = json.loads(exported)
    if state.get("digest_function") not in (None, 1):
        sys.exit(f"mtime_rescue: unexpected digest function {state.get('digest_function')}")
    if a.save_mtimes:
        record = {"out": str(out), "state": sha256(state_path), "entries": [
            (e["name"], int(e.get("id", {}).get("mod_time", 0))) for e in state["entries"]
            if e.get("kind") in (FILE, SYMLINK)
        ]}
        with gzip.open(a.save_mtimes, "wb", compresslevel=1) as f:
            f.write(json.dumps(record, separators=(",", ":")).encode())
        return
    counts = {"right": 0, "restore": 0, "patch": 0, "changed": 0, "missing": 0}
    patched = False
    with concurrent.futures.ThreadPoolExecutor(max_workers=(os.cpu_count() or 8) * 2) as pool:
        for verdict, entry in pool.map(lambda e: judge(e, writable), state["entries"], chunksize=256):
            counts[verdict] += 1
            if a.dry_run or verdict not in ("restore", "patch"):
                continue
            recorded = int(entry["id"]["mod_time"])
            if verdict == "restore":
                st = os.lstat(entry["name"])
                os.utime(entry["name"], ns=(st.st_atime_ns, recorded), follow_symlinks=False)
            else:
                disk = os.lstat(entry["name"]).st_mtime_ns
                entry["id"]["mod_time"] = disk
                if "updated_time" in entry:
                    entry["updated_time"] = max(int(entry["updated_time"]), disk)
                patched = True
    if patched:
        subprocess.run([siso, "fs", "import", "-C", str(out)], input=json.dumps(state).encode(), check=True)
    print("mtime_rescue: " + ", ".join(f"{v} {k}" for k, v in counts.items()) + (" (dry run)" if a.dry_run else ""))


if __name__ == "__main__":
    main()
