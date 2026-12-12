#!/usr/bin/env python3
import importlib.util
import os
import pathlib
import stat
import subprocess
import sys

USAGE = 'usage: scripts/lib/engine-newer.py <Chromium Framework.framework> <chromium src>'
ROOT = pathlib.Path(__file__).resolve().parents[2]
OWNED = (('ardia', 'engine/ardiacore/src'), ('chrome/browser/ardia', 'engine/chromium/src'))
REPLACED_LAYER = 'engine/chromium/src'


def git(*args):
    return subprocess.run(['git', '-C', str(ROOT), *args], capture_output=True)


class HeadTree:
    def __init__(self):
        if git('rev-parse', '--verify', '--quiet', 'HEAD^{commit}').returncode != 0:
            raise SystemExit(f'error: {ROOT} has no HEAD commit to read engine/engine-key.test-paths from')

    def read(self, path):
        if git('cat-file', '-e', f'HEAD:{path}').returncode != 0:
            return None
        shown = git('show', f'HEAD:{path}')
        if shown.returncode != 0:
            raise SystemExit(f"error: couldn't read {path} at HEAD: {shown.stderr.decode(errors='replace').strip()}")
        return shown.stdout


def load_engine_key():
    spec = importlib.util.spec_from_file_location('engine_key', ROOT / 'engine' / 'engine-key.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def regular_mtime(path):
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return None
    return st.st_mtime_ns if stat.S_ISREG(st.st_mode) else None


def files_under(top):
    for dirpath, dirnames, filenames in os.walk(top):
        dirnames.sort()
        for name in sorted(filenames):
            yield os.path.join(dirpath, name)


def owned_files(chromium_src):
    for tree, layer in OWNED:
        top = chromium_src / tree
        if not top.is_dir():
            raise SystemExit(f'error: {top} is missing: run engine/{layer.split("/")[1]}/apply.sh')
        for path in files_under(top):
            relative = pathlib.Path(path).relative_to(chromium_src).as_posix()
            yield chromium_src / relative, f'{layer}/{relative}'


def replaced_files(chromium_src):
    listed = subprocess.run([str(ROOT / 'engine' / 'chromium' / 'apply.sh'), '--paths'],
                            check=True, capture_output=True, text=True).stdout
    for relative in listed.splitlines():
        if relative:
            yield chromium_src / relative, f'{REPLACED_LAYER}/{relative}'


def framework_newest(framework):
    times = [mtime for mtime in map(regular_mtime, files_under(framework / 'Versions' / 'Current')) if mtime is not None]
    if not times:
        raise SystemExit(f'error: {framework}/Versions/Current holds no files')
    return max(times)


def first_newer(files, reference, built):
    for path, repo_path in files:
        mtime = regular_mtime(path)
        if mtime is not None and mtime > reference and built(repo_path):
            return path
    return None


def main():
    if len(sys.argv) != 3:
        raise SystemExit(USAGE)
    framework, chromium_src = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    binary = regular_mtime(framework / 'Versions' / 'Current' / 'Chromium Framework')
    if binary is None:
        raise SystemExit(f'error: no Chromium Framework in {framework}')
    engine_key = load_engine_key()
    try:
        patterns = engine_key.test_paths(HeadTree())
    except engine_key.Problem as problem:
        raise SystemExit(f'error: {problem}')
    built = lambda repo_path: not engine_key.test_only(patterns, repo_path)
    newest = (first_newer(owned_files(chromium_src), binary, built)
              or first_newer(replaced_files(chromium_src), framework_newest(framework), built))
    if newest is not None:
        print(newest)


if __name__ == '__main__':
    main()
