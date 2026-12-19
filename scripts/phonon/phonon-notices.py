#!/usr/bin/env python3
import argparse
import functools
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.request

HELP = """Writes the third-party notices for every crate linked into libptts_ffi.so. Each TREE.txt is the output of
`cargo tree -p ptts-ffi --target <triple> -e normal --prefix none --format "{p}"`; --archive TARGET FILE adds
the matching Rust toolchain crates from the archive's object members and checks that every member's crate is
covered. Run with that toolchain active and its target and rust-src components installed.
METADATA.json (`cargo metadata --format-version 1`) gives each one's licence, repository and folder. Each crate gets
its name, version, licence expression and repository, and the text of its LICENSE, LICENCE, COPYING, COPYRIGHT,
NOTICE and UNLICENSE files, nested ones included, each distinct text written once and referred to by number. A
workspace crate without its own files gets the workspace's; a registry crate packaged without any gets them from its
GitHub repository at the commit its .cargo_vcs_info.json names (fetched with git, without its history), from its
folder or the nearest folder above it that has some. Every crate also gets the standard text of each licence and
exception its expression names, from the SPDX licence list at SPDX_TAG, since a crate's own files may hold only its
copyright or, like objc2's LICENSE.md, only explain its licensing. --json writes the same as JSON for the
iPhone's Licenses page instead: the crates, each with the numbers of its texts, and the texts in that numbering, with
--revision and --version recorded beside them. Exits 1 when a linked crate is missing from the metadata, its licence
expression names a licence outside ALLOWED, no licence file for it is found in the crate or its repository, or its
repository or the standard texts can't be read."""

ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
    "Unicode-3.0", "Unicode-DFS-2016", "CC0-1.0", "Unlicense", "BSL-1.0", "0BSD", "CDLA-Permissive-2.0",
}
FILE_NAMES = re.compile(r"^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)([-._].*)?(?<!\.rs)(?<!\.c)(?<!\.h)(?<!\.py)(?<!\.js)(?<!\.ts)(?<!\.toml)(?<!\.json)$", re.IGNORECASE)
GITHUB = re.compile(r"^https?://github\.com/([^/]+)/([^/#?]+?)(?:\.git)?/?$")
SKIPPED_FOLDERS = {"target", ".git"}
SPDX_TAG = "v3.29.0"
SPDX_REPOSITORY = "https://github.com/spdx/license-list-data.git"
TREE_LINE = re.compile(r"^([A-Za-z0-9_.-]+) v([0-9A-Za-z.+-]+)(?: \(.*\))?$")
RUST_OBJECT = re.compile(r"^([\w]+)(?:-([0-9a-f]{16}))?\..+\.rcgu\.o$")
RUST_REPOSITORY = "https://github.com/rust-lang/rust"
EMBEDDED_LICENCES = {
    "compiler_builtins": ("compiler-builtins", "compiler-builtins/libm"),
    "core": ("stdarch/crates/core_arch", "portable-simd/crates/core_simd"),
    "std": ("backtrace", "portable-simd"),
}


def licences(expression):
    text = re.sub(r"\s+WITH\s+", " WITH ", (expression or "").replace("/", " OR "))
    return {part.strip() for part in re.split(r"\s+(?:OR|AND)\s+|[()]", text) if part.strip()}


def licence_files(directory, nested):
    if not directory.is_dir():
        return []
    paths = directory.rglob("*") if nested else directory.iterdir()
    found = sorted(path for path in paths if path.is_file() and FILE_NAMES.match(path.name) and not SKIPPED_FOLDERS & set(path.relative_to(directory).parts[:-1]))
    return [(path.relative_to(directory).as_posix(), path.read_text(errors="replace")) for path in found]


def git(clone, *args):
    command = ["git", "-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=20", "-C", str(clone), *args]
    for attempt in range(4):
        try:
            done = subprocess.run(command, capture_output=True, timeout=60)
        except subprocess.TimeoutExpired:
            if attempt == 3:
                raise
        else:
            if done.returncode == 0:
                return done.stdout
            if attempt == 3 or args[0] not in ("fetch", "show", "ls-tree"):
                raise ValueError(f"git {' '.join(map(str, args[:2]))} failed: {done.stderr.decode(errors='replace').strip()[-400:]}")
        time.sleep(2 ** attempt)


def bare_clone(scratch, name):
    clone = pathlib.Path(scratch) / name
    if not clone.is_dir():
        clone.mkdir(parents=True)
        git(clone, "init", "-q", "--bare")
    return clone


@functools.cache
def standard_texts(expression, scratch):
    clone = bare_clone(scratch, "spdx")
    if not git(clone, "tag", "--list", SPDX_TAG).strip():
        git(clone, "fetch", "-q", "--depth", "1", "--filter=blob:none", SPDX_REPOSITORY, f"+refs/tags/{SPDX_TAG}:refs/tags/{SPDX_TAG}")
    ids = sorted({part.strip() for licence in licences(expression) for part in licence.split(" WITH ")})
    return [(f"{spdx_id} (standard text, SPDX licence list {SPDX_TAG})", git(clone, "show", f"{SPDX_TAG}:text/{spdx_id}.txt").decode(errors="replace")) for spdx_id in ids]


def upstream_files(package, scratch):
    vcs = pathlib.Path(package["manifest_path"]).parent / ".cargo_vcs_info.json"
    match = GITHUB.match(package.get("repository") or "")
    if not vcs.is_file() or not match:
        return []
    info = json.loads(vcs.read_text())
    sha = info.get("git", {}).get("sha1") or ""
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        return []
    owner, repo = match.groups()
    clone = bare_clone(scratch, f"{owner}--{repo}".lower())
    if subprocess.run(["git", "--no-lazy-fetch", "-C", str(clone), "cat-file", "-e", f"{sha}^{{commit}}"], capture_output=True, timeout=60).returncode != 0:
        git(clone, "fetch", "-q", "--depth", "1", "--filter=blob:none", f"https://github.com/{owner}/{repo}.git", sha)
    parts = [part for part in info.get("path_in_vcs", "").split("/") if part]
    for depth in range(len(parts), -1, -1):
        prefix = "".join(f"{part}/" for part in parts[:depth])
        entries = [record.split(b"\t", 1) for record in git(clone, "ls-tree", "-z", sha, "--", prefix or ".").split(b"\0") if record]
        paths = sorted(path for meta, path in entries if meta.split()[1] == b"blob" and FILE_NAMES.match(path.rsplit(b"/", 1)[-1].decode(errors="replace")))
        if paths:
            return [(f"{path.decode(errors='replace')} ({owner}/{repo} at {sha[:12]})", git(clone, "show", sha.encode() + b":" + path).decode(errors="replace")) for path in paths]
    return []


def command(*args):
    return subprocess.check_output(args, text=True, timeout=60).strip()


def archive_crates(ar, target, archive):
    libdir = pathlib.Path(command("rustc", "--print", "target-libdir", "--target", target))
    libraries = {path.stem[3:] for path in libdir.glob("lib*.rlib")}
    cargo_crates = set()
    runtime_crates = set()
    for member in command(ar, "t", archive).splitlines():
        if not member.endswith(".rcgu.o"):
            continue
        match = RUST_OBJECT.fullmatch(member)
        if not match:
            raise ValueError(f"{target}: unrecognized Rust object {member}")
        name, digest = match.groups()
        if f"{name}-{digest}" in libraries:
            runtime_crates.add(name)
        else:
            cargo_crates.add(name)
    if "std" not in runtime_crates or not cargo_crates:
        raise ValueError(f"{target}: {archive} does not match the installed Rust target libraries")
    return cargo_crates, runtime_crates


def rust_packages(names):
    sysroot = pathlib.Path(command("rustc", "--print", "sysroot"))
    commit = re.search(r"^commit-hash: ([0-9a-f]{40})$", command("rustc", "-vV"), re.MULTILINE)
    if not commit:
        raise ValueError("rustc did not report its source commit")
    revision = commit.group(1)
    library = sysroot / "lib/rustlib/src/rust/library"
    manifests = [*library.glob("*/Cargo.toml"), *library.glob("vendor/*/Cargo.toml"),
                 library / "compiler-builtins/compiler-builtins/Cargo.toml"]
    result = {}
    for path in manifests:
        manifest = tomllib.loads(path.read_text()).get("package", {})
        name = manifest.get("name", "").replace("-", "_")
        if name not in names:
            continue
        if name in result:
            raise ValueError(f"multiple Rust manifests for {name}")
        vendored = path.is_relative_to(library / "vendor")
        package = {**manifest, "manifest_path": str(path), "source": "registry" if vendored else None}
        if not vendored:
            package["repository"] = f"{RUST_REPOSITORY}/tree/{revision}/library/{path.parent.relative_to(library)}"
        result[name] = package
    if names - result.keys():
        raise ValueError("missing Rust manifests: " + ", ".join(sorted(names - result.keys())))
    return library, revision, result


def rust_source_text(base, filename):
    with urllib.request.urlopen(base + filename, timeout=60) as response:
        return response.read().decode()


def rust_licences(library, revision, packages, scratch):
    base = f"https://raw.githubusercontent.com/rust-lang/rust/{revision}/"
    root_licences = [(f"{filename} (Rust at {revision[:12]})", rust_source_text(base, filename))
                     for filename in ("COPYRIGHT", "LICENSE-APACHE", "LICENSE-MIT")]
    annotations = tomllib.loads(rust_source_text(base, "REUSE.toml"))["annotations"]
    files = {}
    for crate, package in packages.items():
        if package["source"] is not None:
            continue
        texts = list(root_licences)
        for directory in EMBEDDED_LICENCES.get(crate, ()):
            texts.extend((f"{directory}/{name}", text) for name, text in licence_files(library / directory, nested=False))
        directory = pathlib.Path(package["manifest_path"]).parent.relative_to(library).as_posix()
        for annotation in annotations:
            paths = annotation["path"]
            paths = [paths] if isinstance(paths, str) else paths
            for path in paths:
                if not path.startswith(f"library/{directory}/"):
                    continue
                expression = annotation["SPDX-License-Identifier"]
                if licences(expression) - ALLOWED:
                    raise ValueError(f"{path}: {expression}")
                holders = annotation["SPDX-FileCopyrightText"]
                holders = [holders] if isinstance(holders, str) else holders
                attribution = "\n".join(holders)
                texts.append((f"{path} (Rust REUSE.toml)", f"{path}\n\nCopyright: {attribution}\nLicense: {expression}"))
                texts.extend(standard_texts(expression, scratch))
        files[package["name"], package["version"]] = texts
    return files


def main():
    parser = argparse.ArgumentParser(description=HELP, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", required=True)
    parser.add_argument("--metadata", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--revision")
    parser.add_argument("--version")
    parser.add_argument("--ar", default="ar")
    parser.add_argument("--archive", action="append", nargs=2, required=True, metavar=("TARGET", "FILE"))
    parser.add_argument("trees", nargs="+")
    args = parser.parse_args()
    root = pathlib.Path(args.root).resolve()
    metadata = json.loads(pathlib.Path(args.metadata).read_text())
    by_name = {(p["name"], p["version"]): p for p in metadata["packages"]}
    linked = set()
    for tree in args.trees:
        for line in pathlib.Path(tree).read_text().splitlines():
            line = line.replace(" (*)", "").strip()
            if not line:
                continue
            match = TREE_LINE.match(line)
            if not match:
                print(f"unreadable cargo tree line: {line}", file=sys.stderr)
                return 1
            linked.add((match.group(1), match.group(2)))
    cargo_names = {name.replace("-", "_") for name, _ in linked}
    scratch = tempfile.TemporaryDirectory()
    try:
        archives = [(target, *archive_crates(args.ar, target, archive)) for target, archive in args.archive]
        library, revision, runtime = rust_packages(set.union(*(crates for _, _, crates in archives)))
        extra_files = rust_licences(library, revision, runtime, scratch.name)
        for target, cargo_crates, runtime_crates in archives:
            missing = cargo_crates - cargo_names
            if missing:
                raise ValueError(f"{target}: archive crates absent from the Cargo tree: {', '.join(sorted(missing))}")
            print(f"{target} Cargo crates ({len(cargo_crates)}): {', '.join(sorted(cargo_crates))}")
            names = [f"{runtime[name]['name']} {runtime[name]['version']}" for name in sorted(runtime_crates)]
            print(f"{target} Rust runtime crates ({len(names)}): {', '.join(names)}")
        for package in runtime.values():
            key = (package["name"], package["version"])
            by_name[key] = package
            linked.add(key)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"could not audit the Phonon archives: {error}", file=sys.stderr)
        return 1
    problems = []
    texts = {}
    sections = []
    crates = []
    for name, version in sorted(linked):
        package = by_name.get((name, version))
        if package is None:
            problems.append(f"{name} {version}: not in the metadata")
            continue
        expression = package.get("license") or ""
        named = licences(expression)
        outside = sorted(named - ALLOWED)
        if not named or outside:
            problems.append(f"{name} {version}: {expression or 'no licence expression'}")
            continue
        files = licence_files(pathlib.Path(package["manifest_path"]).parent, nested=True) + extra_files.get((name, version), [])
        if not files and package.get("source") is None:
            files = licence_files(root, nested=False)
        if not files:
            try:
                files = upstream_files(package, scratch.name)
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                problems.append(f"{name} {version}: its repository's licence files could not be read ({error})")
                continue
        if not files:
            problems.append(f"{name} {version}: no licence file in the crate or its repository")
            continue
        try:
            files = files + standard_texts(expression, scratch.name)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            problems.append(f"{name} {version}: the standard licence texts could not be read ({error})")
            continue
        references = []
        numbers = []
        for label, content in files:
            text = content.strip()
            number = texts.setdefault(text, (len(texts) + 1, label))[0]
            if number in numbers:
                continue
            references.append(f"[{number}] {label}")
            numbers.append(number)
        crates.append({"name": name, "version": version, "license": expression, "source": package.get("repository") or "", "texts": numbers})
        lines = [f"{name} {version}", f"Licence: {expression}"]
        if package.get("repository"):
            lines.append(f"Source: {package['repository']}")
        lines.append("Licence texts: " + ", ".join(references))
        sections.append("\n".join(lines))
    if problems:
        print("crates the notices can't cover:\n  " + "\n  ".join(problems), file=sys.stderr)
        return 1
    ordered = sorted(texts.items(), key=lambda item: item[1][0])
    if args.json:
        document = {"revision": args.revision or "", "version": args.version or "", "crates": crates, "texts": [{"file": name, "text": text} for text, (_, name) in ordered]}
        pathlib.Path(args.out).write_text(json.dumps(document, indent=1, ensure_ascii=False) + "\n")
        print(f"third-party notices: {len(crates)} crates, {len(texts)} distinct licence texts, {pathlib.Path(args.out).stat().st_size} bytes")
        return 0
    intro = (
        "Talk to Me on Android speaks through libptts_ffi.so, built from Gradium's xn-ptts "
        "(https://github.com/gradium-ai/xn-ptts, MIT or Apache-2.0). It links the "
        f"{len(sections)} Rust crates below. Each lists its licence and the numbers of its licence texts, "
        "which follow the list, each written once."
    )
    bodies = [f"[{number}] {name}\n\n{text}" for text, (number, name) in ordered]
    divider = "\n\n" + "=" * 80 + "\n\n"
    pathlib.Path(args.out).write_text(intro + divider + "\n\n".join(sections) + divider + divider.join(bodies) + "\n")
    print(f"third-party notices: {len(sections)} crates, {len(texts)} distinct licence texts, {pathlib.Path(args.out).stat().st_size} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
