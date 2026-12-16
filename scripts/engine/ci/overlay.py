#!/usr/bin/env python3
"""A branch's build state as an overlay on main's sealed tree, so a pull request or branch build resumes its own work
without ever writing main's tree.

  overlay.py save --root R --out DIR --branch B      every entry whose type, mode, size, mtime_ns or link target differs
                                                     from main's seal manifest (R/.ardia-ci-seal/manifest.gz), as a
                                                     zstd pax tar (nanosecond mtimes) plus meta.json naming the seal it
                                                     sits on and the paths deleted since
  overlay.py apply --root R --dir DIR --branch B     puts a saved overlay back on R when R carries the same seal and the
                                                     overlay is this branch's; prints applied=true|false and why

An overlay never crosses branches or seals: a mismatch prints applied=false and the build starts from main's tree.
"""

import argparse
import gzip
import json
import os
import pathlib
import shutil
import stat
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import tripwire  # noqa: E402

SKIP_TOP = {tripwire.SEAL_DIR, "lost+found", ".locks"}


def seal_id(root):
    seal = root / tripwire.SEAL_DIR / "seal.json"
    if not seal.exists():
        return None
    return json.loads(seal.read_text()).get("mac")


def sealed_rows(root):
    return tripwire.decode(gzip.decompress((root / tripwire.SEAL_DIR / "manifest.gz").read_bytes()))


def current(root):
    for rel, full, st in tripwire.walk_entries(root):
        if rel.split(os.sep, 1)[0] in SKIP_TOP:
            continue
        meta = (stat.S_IFMT(st.st_mode), st.st_mode & 0o7777, st.st_size, st.st_mtime_ns)
        if stat.S_ISLNK(st.st_mode):
            yield rel, (*meta, "->" + os.readlink(full))
        else:
            yield rel, meta


def tar_bin():
    for name in ("gtar", "tar"):
        path = shutil.which(name)
        if path and b"GNU tar" in subprocess.run([path, "--version"], capture_output=True).stdout:
            return path
    sys.exit("overlay: GNU tar is required (nanosecond mtimes)")


def save(root, out, branch):
    sid = seal_id(root)
    if not sid:
        sys.exit("overlay: the tree has no seal to sit on")
    sealed = sealed_rows(root)
    changed, seen = [], set()
    for rel, row in current(root):
        seen.add(rel)
        old = sealed.get(rel)
        if old is None or tuple(old[:4]) != row[:4] or (len(row) > 4 and (len(old) < 5 or old[4] != row[4])):
            changed.append(rel)
    deleted = sorted(r for r in sealed if r not in seen and r.split(os.sep, 1)[0] not in SKIP_TOP)
    out.mkdir(parents=True, exist_ok=True)
    listing = out / "changed.list"
    listing.write_bytes(b"".join(r.encode("utf-8", "surrogateescape") + b"\0" for r in sorted(changed)))
    subprocess.run([tar_bin(), "--format=posix", "--null", "--no-recursion", "-C", str(root), "-T", str(listing),
                    "-I", "zstd -T0 -3", "-cf", str(out / "overlay.tar.zst")], check=True)
    listing.unlink()
    (out / "meta.json").write_text(json.dumps({"format": 1, "seal": sid, "branch": branch, "changed": len(changed),
                                               "deleted": deleted}) + "\n")
    size = (out / "overlay.tar.zst").stat().st_size
    print(f"overlay: {len(changed)} changed, {len(deleted)} deleted, {size / 2**30:.2f} GiB")


def apply(root, src, branch):
    meta_path = src / "meta.json"
    if not meta_path.exists():
        print("applied=false\nreason=no overlay for this branch")
        return
    meta = json.loads(meta_path.read_text())
    if meta.get("branch") != branch:
        print("applied=false\nreason=the overlay belongs to another branch")
        return
    if meta.get("seal") != seal_id(root):
        print("applied=false\nreason=main's tree moved since the overlay was saved")
        return
    for rel in meta.get("deleted", []):
        target = root / rel
        if target.is_symlink() or target.is_file():
            target.unlink()
        elif target.is_dir():
            shutil.rmtree(target)
    subprocess.run([tar_bin(), "--format=posix", "-C", str(root), "-I", "zstd -d -T0", "--overwrite",
                    "--same-permissions", "-xf", str(src / "overlay.tar.zst")], check=True)
    print(f"applied=true\nreason={meta.get('changed')} entries from the branch's last build")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["save", "apply"])
    p.add_argument("--root", required=True)
    p.add_argument("--out")
    p.add_argument("--dir")
    p.add_argument("--branch", required=True)
    a = p.parse_args()
    root = pathlib.Path(a.root)
    if a.command == "save":
        save(root, pathlib.Path(a.out or sys.exit("overlay: --out is required")), a.branch)
    else:
        apply(root, pathlib.Path(a.dir or sys.exit("overlay: --dir is required")), a.branch)


if __name__ == "__main__":
    main()
