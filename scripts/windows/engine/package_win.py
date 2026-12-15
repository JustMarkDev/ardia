#!/usr/bin/env python3
"""Packs a Windows out dir with chrome/tools/build/make_zip.py and the tree's archive config, checks the zip against
gn's runtime deps of //chrome:chrome, adds RUN.txt and writes the result. Run by 06-package.sh (and 05-build.sh with
--write-build-stamp after a completed chrome build).

Usage: package_win.py --src SRC --out OUT --config JSON --runtime-deps TXT --work DIR --zip ZIP --cpu CPU
         --chromium VERSION --helium TAG
       package_win.py --write-build-stamp --src SRC --out OUT --cpu CPU
"""
import argparse
import datetime
import hashlib
import json
import os
import platform
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import zipfile

RUN_TXT = """Ardia's engine for Windows ({cpu})

Chromium {chromium} with Helium {helium} and Ardia's patches, cross-built on {host} on {date}.
Official build (ThinLTO, PGO). Nothing in it is signed: Windows SmartScreen and Smart App Control may
warn or block it, and there is no Authenticode signature to check.{emulated}

1. Unblock the download before unzipping (files from the internet carry Mark of the Web), in PowerShell:
     Unblock-File .\\{zip_name}
2. Unzip it. Everything is in the chrome-win folder.
3. Start it with a throwaway profile, from the folder that holds chrome-win:

   PowerShell:
     .\\chrome-win\\chrome.exe --user-data-dir="$env:TEMP\\ardia-throwaway-profile" --no-first-run --no-default-browser-check

   cmd.exe:
     chrome-win\\chrome.exe --user-data-dir="%TEMP%\\ardia-throwaway-profile" --no-first-run --no-default-browser-check

   For a log, add --enable-logging --v=1: it is written to chrome_debug.log in that profile folder.
4. To throw the profile away, quit it and delete %TEMP%\\ardia-throwaway-profile.

It installs nothing and registers nothing. The product name it shows is "Chromium"; Ardia's app is not in it.
"""

SKIP_SUFFIXES = ('.pdb', '.lib', '.exp', '.ilk', '.info', '.runtime_deps')
BUILD_STAMP = '.ardia-chrome-built.json'
VALID_CPUS = ('x64', 'arm64')
GN_KEY = re.compile(r'^[A-Za-z_][A-Za-z0-9_]*$')
GN_SCALAR_VALUE = re.compile(r'^(?:true|false|-?[0-9]+|"(?:[^"\\]|\\.)*")$')


def recovery_hint(cpu):
    return (
        f're-run WIN_CPU={cpu} scripts/agent/locked chromium -- scripts/windows/engine/02-gn-args.sh --apply and '
        f'WIN_CPU={cpu} TARGETS=chrome scripts/agent/locked chromium -- scripts/windows/engine/05-build.sh --apply before packaging'
    )


def reject_link(path, check_hardlinks=False):
    if os.path.islink(path):
        sys.exit(f'package_win.py: {path} is a symlink: refusing to use it')
    if check_hardlinks:
        try:
            st = os.lstat(path)
        except FileNotFoundError:
            return
        except OSError as exc:
            sys.exit(f'package_win.py: cannot stat {path} ({exc.strerror or exc})')
        if stat.S_ISREG(st.st_mode) and st.st_nlink > 1:
            sys.exit(f'package_win.py: {path} is a hard link: refusing to write through it')


def file_sha256(path, cpu):
    reject_link(path)
    digest = hashlib.sha256()
    try:
        with open(path, 'rb') as f:
            while True:
                chunk = f.read(1024 * 1024)
                if not chunk:
                    break
                digest.update(chunk)
    except OSError as exc:
        sys.exit(f'package_win.py: cannot read {path} ({exc.strerror or exc}); {recovery_hint(cpu)}')
    return digest.hexdigest()


def read_gn_args(out_dir, cpu):
    path = os.path.join(out_dir, 'args.gn')
    reject_link(path)
    try:
        with open(path, 'rb') as f:
            raw_bytes = f.read()
        lines = raw_bytes.decode('utf-8').split('\n')
    except (OSError, UnicodeError) as exc:
        sys.exit(
            f'package_win.py: cannot read {path} ({getattr(exc, "strerror", None) or exc}); '
            f'{recovery_hint(cpu)}'
        )
    parsed = {}
    for lineno, raw in enumerate(lines, 1):
        in_quote = False
        escaped = False
        cut = len(raw)
        for i, ch in enumerate(raw):
            if escaped:
                escaped = False
                continue
            if ch == '\\' and in_quote:
                escaped = True
            elif ch == '"':
                in_quote = not in_quote
            elif ch == '#' and not in_quote:
                cut = i
                break
        if in_quote:
            sys.exit(f'package_win.py: unclosed string at {path}:{lineno}')
        stmt = raw[:cut].strip()
        if not stmt:
            continue
        if '=' not in stmt:
            sys.exit(f'package_win.py: unsupported GN statement at {path}:{lineno}: {stmt}')
        key, value = stmt.split('=', 1)
        key = key.strip()
        value = value.strip()
        if not GN_KEY.match(key) or not GN_SCALAR_VALUE.match(value):
            sys.exit(f'package_win.py: unsupported GN assignment at {path}:{lineno}: {stmt}')
        if key in parsed:
            sys.exit(f'package_win.py: duplicate GN arg {key} at {path}:{lineno}')
        parsed[key] = value
    return parsed, path, hashlib.sha256(raw_bytes).hexdigest()


def require_official_gn_args(out_dir, cpu):
    parsed, path, args_sha256 = read_gn_args(out_dir, cpu)
    expected = (
        ('target_os', '"win"'),
        ('target_cpu', f'"{cpu}"'),
        ('is_official_build', 'true'),
        ('chrome_pgo_phase', '2'),
    )
    problems = [
        f'{key}={parsed[key] if key in parsed else "<unset>"} (expected {want})'
        for key, want in expected
        if parsed.get(key) != want
    ]
    if parsed.get('use_thin_lto') not in (None, 'true'):
        problems.append(f'use_thin_lto={parsed["use_thin_lto"]} (expected unset or true)')
    if problems:
        sys.exit(
            f'package_win.py: {path} is not configured for an official Windows {cpu} ThinLTO+PGO build '
            f'({", ".join(problems)}); {recovery_hint(cpu)}'
        )
    return args_sha256


def write_build_stamp(out_dir, cpu):
    reject_link(out_dir)
    stamp_path = os.path.join(out_dir, BUILD_STAMP)
    reject_link(stamp_path, check_hardlinks=True)
    payload = {
        'cpu': cpu,
        'args_gn_sha256': file_sha256(os.path.join(out_dir, 'args.gn'), cpu),
        'chrome_exe_sha256': file_sha256(os.path.join(out_dir, 'chrome.exe'), cpu),
        'chrome_dll_sha256': file_sha256(os.path.join(out_dir, 'chrome.dll'), cpu),
    }
    tmp_path = None
    try:
        with tempfile.NamedTemporaryFile(
            mode='w', encoding='utf-8', dir=out_dir, prefix='.ardia-chrome-built.', delete=False
        ) as f:
            tmp_path = f.name
            json.dump(payload, f, indent=2, sort_keys=True)
            f.write('\n')
        os.chmod(tmp_path, 0o644)
        os.replace(tmp_path, stamp_path)
    except BaseException:
        if tmp_path and os.path.exists(tmp_path):
            os.unlink(tmp_path)
        raise


def require_chrome_build_stamp(out_dir, cpu, args_sha256):
    stamp_path = os.path.join(out_dir, BUILD_STAMP)
    reject_link(stamp_path)
    try:
        with open(stamp_path, encoding='utf-8') as f:
            stamp = json.load(f)
    except (OSError, UnicodeError, json.JSONDecodeError) as exc:
        sys.exit(
            f'package_win.py: missing or unreadable build stamp {stamp_path} '
            f'({getattr(exc, "strerror", None) or exc}); {recovery_hint(cpu)}'
        )
    if not isinstance(stamp, dict):
        sys.exit(f'package_win.py: invalid build stamp {stamp_path}; {recovery_hint(cpu)}')
    expected = (
        ('cpu', cpu),
        ('args_gn_sha256', args_sha256),
        ('chrome_exe_sha256', file_sha256(os.path.join(out_dir, 'chrome.exe'), cpu)),
        ('chrome_dll_sha256', file_sha256(os.path.join(out_dir, 'chrome.dll'), cpu)),
    )
    problems = [
        f'{key} mismatch'
        for key, want in expected
        if stamp.get(key) != want
    ]
    if problems:
        sys.exit(
            f'package_win.py: build stamp {stamp_path} does not match current args.gn and chrome binaries '
            f'({", ".join(problems)}); {recovery_hint(cpu)}'
        )


def runtime_deps(path):
    deps = []
    for line in open(path):
        line = line.strip()
        if not line:
            continue
        deps.append(line[2:] if line.startswith('./') else line)
    return deps


def with_built_case(config, out_dir):
    with open(config) as f:
        data = json.load(f)
    renamed = []
    for archive in data.get('archive_datas', []):
        files = archive.get('files', [])
        for i, name in enumerate(files):
            if any(c in name for c in '*?[') or os.path.exists(os.path.join(out_dir, name)):
                continue
            folder = os.path.join(out_dir, os.path.dirname(name))
            if not os.path.isdir(folder):
                continue
            built = [n for n in os.listdir(folder) if n.lower() == os.path.basename(name).lower()]
            if built:
                files[i] = os.path.join(os.path.dirname(name), built[0]).replace(os.sep, '/')
                renamed.append(f'{name} -> {files[i]}')
    with open(config, 'w') as f:
        json.dump(data, f, indent=2)
    return renamed


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--write-build-stamp', action='store_true')
    for flag in ('--src', '--out', '--cpu'):
        parser.add_argument(flag, required=True)
    for flag in ('--config', '--runtime-deps', '--work', '--zip', '--chromium', '--helium'):
        parser.add_argument(flag)
    args = parser.parse_args()
    if args.cpu not in VALID_CPUS:
        sys.exit(f'package_win.py: --cpu must be x64 or arm64, got {args.cpu}')
    out_dir = os.path.join(args.src, args.out)
    if args.write_build_stamp:
        write_build_stamp(out_dir, args.cpu)
        return 0
    missing_flags = [
        f'--{name.replace("_", "-")}'
        for name in ('config', 'runtime_deps', 'work', 'zip', 'chromium', 'helium')
        if not getattr(args, name)
    ]
    if missing_flags:
        parser.error('the following arguments are required: ' + ', '.join(missing_flags))
    args_sha256 = require_official_gn_args(out_dir, args.cpu)
    require_chrome_build_stamp(out_dir, args.cpu, args_sha256)
    stage = os.path.join(args.work, 'chrome-win.zip')
    if os.path.exists(stage):
        os.remove(stage)
    for line in with_built_case(args.config, out_dir):
        print(f'archive config: {line}')
    p = subprocess.run([sys.executable, os.path.join(args.src, 'chrome/tools/build/make_zip.py'), out_dir,
                        args.config, stage], capture_output=True, text=True)
    with open(os.path.join(args.work, 'make_zip.log'), 'w') as f:
        f.write(p.stdout + p.stderr)
    if p.returncode:
        sys.exit(f'make_zip.py failed:\n{p.stdout}{p.stderr}')
    not_built = [l.split('warning: ', 1)[1].split(' not found', 1)[0] for l in p.stderr.splitlines() if 'warning:' in l]
    with zipfile.ZipFile(stage) as z:
        in_zip = {n.split('/', 1)[1].lower() for n in z.namelist() if '/' in n}
    deps = runtime_deps(args.runtime_deps)
    outside = [d for d in deps if d.startswith('../')]
    inside = [d for d in deps if not d.startswith('../')]
    missing, absent = [], []
    for d in inside:
        full = os.path.join(out_dir, d)
        if d.endswith('/'):
            files = [os.path.relpath(os.path.join(r, f), out_dir) for r, _, fs in os.walk(full) for f in fs]
        else:
            files = [d]
        for f in files:
            if f.endswith(SKIP_SUFFIXES) or f.lower() in in_zip:
                continue
            (missing if os.path.exists(os.path.join(out_dir, f)) else absent).append(f)
    report = os.path.join(args.work, 'missing-runtime-deps.txt')
    with open(report, 'w') as f:
        f.write(f'# runtime_deps of //chrome:chrome: {len(deps)} entries, {len(outside)} outside the out dir\n')
        f.write('# built but not in the zip:\n')
        f.writelines(m + '\n' for m in sorted(missing))
        f.write('# listed by gn, not in the out dir:\n')
        f.writelines(m + '\n' for m in sorted(absent))
        f.write('# outside the out dir (source files gn lists as data):\n')
        f.writelines(m + '\n' for m in sorted(outside))
        f.write('# in the archive config, not built:\n')
        f.writelines(m + '\n' for m in sorted(not_built))
    final = args.zip
    tmp = final + '.tmp'
    shutil.copyfile(stage, tmp)
    zip_name = os.path.basename(final)
    emulated = ('\nOn Windows on ARM this x64 build runs under emulation; use the arm64 zip there.'
                if args.cpu == 'x64' else '')
    with zipfile.ZipFile(tmp, 'a', compression=zipfile.ZIP_DEFLATED) as z:
        z.writestr('chrome-win/RUN.txt', RUN_TXT.format(
            cpu=args.cpu, chromium=args.chromium, helium=args.helium, zip_name=zip_name, emulated=emulated,
            host={'Darwin': 'macOS'}.get(platform.system(), platform.system()),
            date=datetime.date.today().isoformat()).replace('\n', '\r\n'))
    os.replace(tmp, final)
    with zipfile.ZipFile(final) as z:
        infos = z.infolist()
    print(f'{final}: {len(infos)} files, {sum(i.file_size for i in infos) / 1e6:.0f} MB unpacked, '
          f'{os.path.getsize(final) / 1e6:.0f} MB')
    print(f'runtime deps: {len(missing)} built but not in the zip, {len(absent)} not built, '
          f'{len(outside)} source files; archive config entries not built: {len(not_built)}; see {report}')


if __name__ == '__main__':
    sys.exit(main())
