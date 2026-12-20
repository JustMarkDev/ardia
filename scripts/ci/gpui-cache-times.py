import argparse
import json
import os
from pathlib import Path
import stat
import subprocess


def git(*args):
    return subprocess.check_output(["git", *args])


def tracked_entries(commit):
    if git("rev-parse", "HEAD").decode().strip() != commit:
        raise ValueError("the checkout does not match the requested commit")
    git("diff", "--quiet", "HEAD", "--")
    for entry in git("ls-tree", "-r", "-t", "-z", "HEAD").split(b"\0"):
        if not entry:
            continue
        metadata, path = entry.split(b"\t", 1)
        if not metadata.startswith(b"160000 "):
            yield os.fsdecode(path), metadata.decode()


def package_dirs(metadata, root):
    root = Path(root).resolve()
    dirs = {}
    for package in metadata.get("packages", []):
        dirs[package["name"]] = Path(package["manifest_path"]).resolve().parent
        for dependency in package.get("dependencies", []):
            if dependency.get("path"):
                dirs.setdefault(dependency["name"], Path(dependency["path"]).resolve())
    return {name: path.relative_to(root).as_posix() if path.is_relative_to(root) else None for name, path in dirs.items()}


def built_closure(metadata, crates):
    by_name = {package["name"]: package for package in metadata.get("packages", [])}
    unknown = [name for name in crates if name not in by_name]
    if unknown:
        raise ValueError(f"no workspace package named {', '.join(unknown)}")
    seen = set()
    pending = list(crates)
    while pending:
        name = pending.pop()
        if name in seen:
            continue
        seen.add(name)
        for dependency in by_name.get(name, {}).get("dependencies", []):
            if dependency.get("path"):
                pending.append(dependency["name"])
    return seen


def skipped_package_dirs(metadata, root, crates):
    built = built_closure(metadata, crates)
    return sorted(path for name, path in package_dirs(metadata, root).items() if path and name not in built)


def recordable(path, skipped):
    return not any(path == folder or path.startswith(folder + "/") for folder in skipped)


def workspace_metadata():
    return json.loads(subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version", "1", "--offline"]))


def agreed_times(receipts):
    if not receipts:
        return {}
    if len(receipts) == 1:
        return receipts[0]
    agreed = {}
    for path, first in receipts[0].items():
        entries = [receipt.get(path) for receipt in receipts]
        if all(entry and entry[0] == first[0] for entry in entries):
            agreed[path] = [first[0], max(entry[1] for entry in entries)]
    return agreed


def holds_artifacts(target_dir):
    return target_dir.is_dir() and any(target_dir.iterdir())


def restore_times(commit, cached):
    supports_symlinks = os.utime in os.supports_follow_symlinks
    count = 0
    for path, identity in tracked_entries(commit):
        previous = cached.get(path)
        if not previous or previous[0] != identity:
            continue
        try:
            current = os.lstat(path)
        except (FileNotFoundError, NotADirectoryError):
            continue
        if not supports_symlinks and stat.S_ISLNK(current.st_mode):
            continue
        count += 1
        if current.st_mtime_ns == previous[1]:
            continue
        timestamps = (previous[1], previous[1])
        if supports_symlinks:
            os.utime(path, ns=timestamps, follow_symlinks=False)
        else:
            os.utime(path, ns=timestamps)
    return count


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=("restore", "record"))
    parser.add_argument("commit")
    parser.add_argument("receipt", type=Path, nargs="+")
    parser.add_argument("--crates", default="")
    args = parser.parse_args()
    if args.command == "restore":
        present = [receipt for receipt in args.receipt if receipt.is_file()]
        stale = [receipt for receipt in args.receipt if not receipt.is_file() and holds_artifacts(receipt.parent)]
        if present and not stale:
            agreed = agreed_times([json.loads(receipt.read_text()) for receipt in present])
            count = restore_times(args.commit, agreed)
            empty = [str(receipt.parent) for receipt in args.receipt if receipt not in present]
            beside = f"; {', '.join(empty)} holds no artifacts, so it builds from scratch" if empty else ""
            print(f"Restored timestamps for {count} unchanged paths{beside}")
        else:
            missing = ", ".join(str(receipt) for receipt in args.receipt if not receipt.is_file())
            print(f"Restored no timestamps: no receipt at {missing}")
    else:
        if len(args.receipt) != 1:
            parser.error("record takes one receipt")
        args.receipt = args.receipt[0]
        crates = [name for name in args.crates.split(",") if name]
        skipped = skipped_package_dirs(workspace_metadata(), Path.cwd(), crates) if crates else []
        recorded = {}
        for path, identity in tracked_entries(args.commit):
            if skipped and not recordable(path, skipped):
                continue
            try:
                recorded[path] = [identity, os.lstat(path).st_mtime_ns]
            except (FileNotFoundError, NotADirectoryError):
                continue
        if skipped:
            print(f"Recorded no timestamps for packages this build skipped: {', '.join(skipped)}")
        args.receipt.write_text(json.dumps(recorded, separators=(",", ":")))


if __name__ == "__main__":
    main()
