#!/usr/bin/env python3
import argparse
import hashlib
import pathlib
import struct
import sys
import zipfile

HELP = """Checks Talk to Me's Phonon library before anything uses it.

  phonon-check.py record DIR      write DIR/hashes.sha256 for the libraries and notices in a build
  phonon-check.py cache DIR --abis arm64-v8a[,x86_64]
                                  check a cached build: every listed file matches hashes.sha256 and every
                                  requested ABI's library passes the ELF checks
  phonon-check.py elf FILE --abis arm64-v8a       check one library against the ELF rules
  phonon-check.py apk APK --abis arm64-v8a[,x86_64]
                                  check an APK carries the library, libardiatalk.so and the notices, and that its
                                  libptts_ffi.so passes the ELF checks

The ELF checks: a 64-bit little-endian shared object for the ABI's machine, every LOAD segment aligned to a power of
two of at least 16 KB with its file offset congruent to its address, and no needed library beyond libc.so, libdl.so
and libm.so. Exits 1 with one line per problem."""

MACHINES = {"arm64-v8a": 183, "x86_64": 62}
ALLOWED_NEEDED = {"libc.so", "libdl.so", "libm.so"}
NOTICES = "assets/phonon/THIRD_PARTY_NOTICES.txt"
NOTICES_START = "Talk to Me on Android speaks through libptts_ffi.so"
HASHES = "hashes.sha256"


def elf_problems(data, abi):
    if len(data) < 64 or data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        return ["not a 64-bit little-endian ELF file"]
    kind, machine = struct.unpack_from("<HH", data, 16)
    problems = []
    if kind != 3:
        problems.append("not a shared object")
    if machine != MACHINES[abi]:
        problems.append(f"built for machine {machine}, not {abi}")
    phoff = struct.unpack_from("<Q", data, 0x20)[0]
    phentsize, phnum = struct.unpack_from("<HH", data, 0x36)
    if phentsize < 56 or phoff + phnum * phentsize > len(data):
        return problems + ["program headers out of range"]
    loads, dynamic = [], None
    for index in range(phnum):
        base = phoff + index * phentsize
        p_type = struct.unpack_from("<I", data, base)[0]
        offset, vaddr = struct.unpack_from("<QQ", data, base + 8)
        filesz = struct.unpack_from("<Q", data, base + 0x20)[0]
        align = struct.unpack_from("<Q", data, base + 0x30)[0]
        if p_type == 1:
            loads.append((offset, vaddr, filesz))
            if align < 16384 or align & (align - 1):
                problems.append(f"a LOAD segment aligned to {align}, not a power of two of at least 16 KB")
            elif (offset - vaddr) % align:
                problems.append(f"a LOAD segment at offset {offset} and address {vaddr}, not congruent modulo {align}")
        elif p_type == 2:
            dynamic = (offset, filesz)
    if not loads:
        problems.append("no LOAD segment")
    if dynamic is None or dynamic[0] + dynamic[1] > len(data):
        return problems + ["no readable dynamic section"]

    def file_offset(address):
        for offset, vaddr, filesz in loads:
            if vaddr <= address < vaddr + filesz:
                return offset + address - vaddr
        return None

    needed, strtab = [], None
    for at in range(dynamic[0], dynamic[0] + dynamic[1] - 15, 16):
        tag, value = struct.unpack_from("<qQ", data, at)
        if tag == 0:
            break
        if tag == 1:
            needed.append(value)
        elif tag == 5:
            strtab = file_offset(value)
    if strtab is None:
        return problems + ["no string table"]
    names = []
    for value in needed:
        start = strtab + value
        end = data.find(b"\0", start)
        if start >= len(data) or end < 0:
            return problems + ["a needed library name out of range"]
        names.append(data[start:end].decode("ascii", "replace"))
    extra = sorted(set(names) - ALLOWED_NEEDED)
    if extra:
        problems.append("needs " + ", ".join(extra))
    return problems


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def tracked(folder):
    return sorted(str(path.relative_to(folder)) for path in folder.glob("jniLibs/*/libptts_ffi.so")) + [NOTICES]


def record(folder):
    lines = [f"{sha256((folder / name).read_bytes())}  {name}" for name in tracked(folder)]
    (folder / HASHES).write_text("\n".join(lines) + "\n")
    return []


def check_cache(folder, abis):
    hashes = folder / HASHES
    if not hashes.is_file():
        return ["no hashes.sha256"]
    listed = {}
    for line in hashes.read_text().splitlines():
        digest, _, name = line.partition("  ")
        if len(digest) != 64 or not name:
            return ["hashes.sha256 is malformed"]
        listed[name] = digest
    problems = []
    for name in [f"jniLibs/{abi}/libptts_ffi.so" for abi in abis] + [NOTICES]:
        path = folder / name
        if name not in listed:
            problems.append(f"{name} isn't in hashes.sha256")
        elif not path.is_file():
            problems.append(f"{name} is missing")
        elif sha256(path.read_bytes()) != listed[name]:
            problems.append(f"{name} doesn't match its recorded hash")
    for abi in abis:
        path = folder / f"jniLibs/{abi}/libptts_ffi.so"
        if path.is_file():
            problems += [f"{abi}: {problem}" for problem in elf_problems(path.read_bytes(), abi)]
    notices = folder / NOTICES
    if notices.is_file() and not notices.read_text(errors="replace").startswith(NOTICES_START):
        problems.append("the notices aren't Phonon's")
    return problems


def check_apk(apk, abis):
    archive = zipfile.ZipFile(apk)
    names = set(archive.namelist())
    problems = [f"{name} is missing" for name in [NOTICES] + [f"lib/{abi}/{lib}" for abi in abis for lib in ("libptts_ffi.so", "libardiatalk.so")] if name not in names]
    for abi in abis:
        name = f"lib/{abi}/libptts_ffi.so"
        if name in names:
            problems += [f"{abi}: {problem}" for problem in elf_problems(archive.read(name), abi)]
    if NOTICES in names and not archive.read(NOTICES).decode("utf-8", "replace").startswith(NOTICES_START):
        problems.append("the notices aren't Phonon's")
    return problems


def main():
    parser = argparse.ArgumentParser(description=HELP, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("mode", choices=["record", "cache", "apk", "elf"])
    parser.add_argument("target")
    parser.add_argument("--abis", default="arm64-v8a")
    args = parser.parse_args()
    abis = [abi for abi in args.abis.split(",") if abi]
    if any(abi not in MACHINES for abi in abis):
        print(f"unknown ABI in {args.abis}", file=sys.stderr)
        return 64
    target = pathlib.Path(args.target)
    if args.mode == "record":
        problems = record(target)
    elif args.mode == "cache":
        problems = check_cache(target, abis)
    elif args.mode == "elf":
        if len(abis) != 1:
            print("elf takes one ABI", file=sys.stderr)
            return 64
        problems = elf_problems(target.read_bytes(), abis[0])
    else:
        problems = check_apk(target, abis)
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
