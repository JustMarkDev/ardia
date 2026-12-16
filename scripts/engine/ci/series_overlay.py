#!/usr/bin/env python3
"""Puts a pull request's series into this checkout, so a series base packed here covers the files it patches.

  series_overlay.py --from <pull request checkout> [--to <checkout>]

Copies only data: engine/patches/series and the top-level engine/patches/*.patch files, each a regular file (no
symlinks, no other names, nothing under build/). Every script stays this checkout's. Refuses a pull request that
changes a step-3 input under engine/patches/build, since a base packed with this checkout's inputs wouldn't match
its pins: land that change first. Prints each patch it adds or changes.
"""

import argparse
import os
import pathlib
import stat
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import series_base  # noqa: E402

PATCHES = pathlib.Path("engine/patches")


def regular(path):
    try:
        mode = os.lstat(path).st_mode
    except FileNotFoundError:
        return False
    return stat.S_ISREG(mode)


def overlay(source, target):
    source, target = pathlib.Path(source), pathlib.Path(target)
    series = source / PATCHES / "series"
    if not regular(series):
        raise series_base.Problem(f"{series} isn't a regular file")
    changed_inputs = [name for name in series_base.STEP3_FILES
                      if (source / PATCHES / "build" / name).is_file()
                      and (source / PATCHES / "build" / name).read_bytes() != (target / PATCHES / "build" / name).read_bytes()]
    if changed_inputs:
        raise series_base.Problem("the pull request changes step 3's inputs (" + ", ".join(changed_inputs) + "): land "
                                  "that change first, then pack its base")
    entries = sorted((source / PATCHES).iterdir())
    links = [entry.name for entry in entries if entry.name.endswith(".patch") and not regular(entry)]
    if links:
        raise series_base.Problem("these patches aren't regular files: " + ", ".join(links))
    copied = []
    for entry in [series] + [entry for entry in entries if entry.name.endswith(".patch")]:
        dest = target / PATCHES / entry.name
        data = entry.read_bytes()
        if regular(dest) and dest.read_bytes() == data:
            continue
        if os.path.lexists(dest) and not regular(dest):
            raise series_base.Problem(f"{dest} isn't a regular file")
        dest.write_bytes(data)
        copied.append(entry.name)
    return copied


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--from", dest="source", required=True)
    parser.add_argument("--to", dest="target", default=str(series_base.REPO))
    args = parser.parse_args()
    try:
        copied = overlay(args.source, args.target)
    except series_base.Problem as error:
        series_base.die(str(error), 2)
    for name in copied:
        print(f"series_overlay: {name}")
    print(f"series_overlay: {len(copied)} files from the pull request")


if __name__ == "__main__":
    main()
