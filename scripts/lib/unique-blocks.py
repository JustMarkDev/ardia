import collections
import ctypes
import json
import os
import struct
import sys

PRIVATE_SIZE = 0x8
CLONE_ID = 0x100
CLONE_REFCOUNT = 0x1000
NO_FOLLOW_EXTENDED = 0x21


class AttrList(ctypes.Structure):
    _fields_ = [
        ("bitmapcount", ctypes.c_ushort),
        ("reserved", ctypes.c_ushort),
        ("commonattr", ctypes.c_uint32),
        ("volattr", ctypes.c_uint32),
        ("dirattr", ctypes.c_uint32),
        ("fileattr", ctypes.c_uint32),
        ("forkattr", ctypes.c_uint32),
    ]


libc = ctypes.CDLL(None, use_errno=True)
wanted = AttrList(5, 0, 0, 0, 0, 0, PRIVATE_SIZE | CLONE_ID | CLONE_REFCOUNT)
buffer = ctypes.create_string_buffer(64)


def clone_attributes(path):
    if libc.getattrlist(os.fsencode(path), ctypes.byref(wanted), buffer, 64, NO_FOLLOW_EXTENDED) != 0:
        return None
    return struct.unpack_from("<qQI", buffer.raw, 4)


def files_under(root):
    if not os.path.isdir(root) or os.path.islink(root):
        yield root
        return
    for folder, _, names in os.walk(root):
        for name in names:
            yield os.path.join(folder, name)


def scan(paths):
    inodes = {}
    for path in paths:
        try:
            stat = os.lstat(path)
        except OSError:
            continue
        key = (stat.st_dev, stat.st_ino)
        if key in inodes:
            inodes[key][0] += 1
            continue
        attributes = clone_attributes(path) or (0, 0, 0)
        inodes[key] = [1, stat.st_nlink, stat.st_blocks * 512, *attributes]
    return inodes


def summarize(inodes):
    allocated = sum(entry[2] for entry in inodes.values())
    unique = 0
    families = collections.defaultdict(lambda: [0, 0, 0])
    for seen, links, blocks, private, clone, references in inodes.values():
        if seen < links:
            continue
        unique += private
        if references > 1:
            family = families[clone]
            family[0] += 1
            family[1] = references
            family[2] = max(family[2], blocks - private)
    unique += sum(shared for members, references, shared in families.values() if members >= references)
    return {"files": len(inodes), "allocated": allocated, "unique": unique}


def merge(scans):
    merged = {}
    for inodes in scans:
        for key, entry in inodes.items():
            if key in merged:
                merged[key][0] += entry[0]
            else:
                merged[key] = list(entry)
    return merged


def main(arguments):
    if sys.platform != "darwin":
        sys.exit("unique-blocks: needs macOS")
    if arguments == ["--files-from-stdin"]:
        paths = [os.fsdecode(path) for path in sys.stdin.buffer.read().split(b"\0") if path]
        print(json.dumps({"roots": [], "together": summarize(scan(paths))}))
        return
    scans = [scan(files_under(root)) for root in arguments]
    roots = [{"path": root, **summarize(inodes)} for root, inodes in zip(arguments, scans)]
    print(json.dumps({"roots": roots, "together": summarize(merge(scans))}))


main(sys.argv[1:])
