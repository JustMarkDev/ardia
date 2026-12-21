import hashlib
import os
import sys


FADVISE_THRESHOLD = 1 << 18


def digest(path, size=None):
    with open(path, "rb") as f:
        if (size is None or size >= FADVISE_THRESHOLD) and hasattr(os, "posix_fadvise") and hasattr(os, "POSIX_FADV_SEQUENTIAL"):
            try:
                os.posix_fadvise(f.fileno(), 0, 0, os.POSIX_FADV_SEQUENTIAL)
            except OSError:
                pass
        if hasattr(hashlib, "file_digest"):
            return hashlib.file_digest(f, "sha256").hexdigest()
        h = hashlib.sha256()
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
        return h.hexdigest()


def root_task(root, check_mounts=False):
    st = os.stat(root) if check_mounts else None
    return os.fspath(root), "", st.st_dev if st else None, st.st_ino if st else None


def directory(task, skip, excludes):
    path, prefix, dev, ino = task
    files, dirs = [], []
    with os.scandir(path) as entries:
        for entry in entries:
            is_dir = entry.is_dir(follow_symlinks=False)
            if not prefix and entry.name in skip and (is_dir or (dev is None and entry.is_dir())):
                continue
            rel = prefix + entry.name
            if excludes and any(rel == (e.rstrip("/") if is_dir else e) or rel.startswith(e.rstrip("/") + "/")
                                or (e.endswith("_") and rel.startswith(e)) for e in excludes):
                continue
            (dirs if is_dir else files).append(entry)
    children = []
    for entry in sorted(dirs, key=lambda e: e.name):
        child_ino = None
        if dev is not None:
            st = entry.stat(follow_symlinks=False)
            if st.st_dev != dev or st.st_ino == ino:
                sys.exit(f"tripwire: {entry.path} is a mount point; unmount it first (tree.sh release)")
            child_ino = st.st_ino
        children.append((entry.path, prefix + entry.name + "/", dev, child_ino))
    files.sort(key=lambda e: e.name)
    return files, children


def walk(task, skip=(), excludes=(), directories=None):
    stack = [task]
    while stack:
        current = stack.pop()
        files, children = directory(current, skip, excludes)
        if directories is not None:
            directories.append(current[1].rstrip("/"))
        for entry in files:
            yield current[1] + entry.name, entry.path, entry.stat(follow_symlinks=False)
        stack.extend(reversed(children))


def shards(task, skip, excludes, depth=0):
    name = os.path.basename(task[0])
    fan_out = name in ("chromium", "src", "third_party", "out", "obj", "gen", "blink", "renderer", "thinlto-cache") or name.startswith("Release_GN_")
    if depth >= 2 and not fan_out:
        yield task, None
        return
    files, children = directory(task, skip, excludes)
    yield task, [e.name for e in files]
    for child in children:
        yield from shards(child, skip, excludes, depth + 1)


def entries(shard, excludes=(), directories=None):
    task, names = shard
    if names is None:
        yield from walk(task, excludes=excludes, directories=directories)
    else:
        if directories is not None:
            directories.append(task[1].rstrip("/"))
        for name in names:
            path = os.path.join(task[0], name)
            yield task[1] + name, path, os.lstat(path)


def workers(jobs):
    return min(os.cpu_count() or 1, max(1, sum(names != [] for _, names in jobs)))
