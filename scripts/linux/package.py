#!/usr/bin/env python3
import argparse
from concurrent.futures import ThreadPoolExecutor
from functools import partial
import hashlib
import json
import os
import pathlib
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import glibc_baseline
import linux_formats
import runtime_files

REPO = pathlib.Path(__file__).resolve().parents[2]
CLI_INSTALLER = REPO / 'apps/cli/install.sh'
UPDATE_HELPER = REPO / 'scripts/linux/ardia-update'
UPDATE_KEY = REPO / 'scripts/linux/linux-update.pem'
UBO_SEED = REPO / 'scripts/ubo/seed.mjs'
UBO_SEED_TIMEOUT = 600
APP_LIBRARY_NAME = linux_formats.APP_LIBRARY_NAME
BROWSER_NAME = linux_formats.BROWSER_NAME
ENGINE_BROWSER_NAME = 'chrome'
PRE_RENAME_BROWSER_NAME = 'chrome'
PRE_RENAME_BROWSER_SHIM = '#!/bin/sh\nexec "$(dirname -- "$(readlink -f -- "$0")")/' + BROWSER_NAME + '" "$@"\n'
HAND_OFF_MARKER = b'Ardia hand-off: '
LEGACY_UI_DIR = 'ardia-ui'
UPDATE_VERIFY_TARGETS = {'x64': 'x86_64-unknown-linux-musl', 'arm64': 'aarch64-unknown-linux-musl'}
ELF_IDENT_64_LE_V1 = b'\x7fELF\x02\x01\x01'
ELF_HEADER_BYTES = 64
ELF_PROGRAM_HEADER_BYTES = 56
ELF_EXECUTABLE_TYPES = (2, 3)
HOST_MACHINES = {'x64': ('x86_64', 'amd64'), 'arm64': ('aarch64', 'arm64')}
PT_LOAD = 1
PT_INTERP = 3
VERSION_PATTERN = re.compile(r'^[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?$')
REQUIRED = runtime_files.REQUIRED
XZ_LEVEL = 6
FAST_XZ_LEVEL = 0


def check_content_blocker(source):
    manifest_path = source / 'manifest.json'
    if not manifest_path.is_file():
        raise ValueError(f'no uBlock Origin manifest at {manifest_path}')
    manifest = json.loads(manifest_path.read_text())
    key = manifest.get('key')
    if not isinstance(key, str) or not key or manifest.get('manifest_version') != 2:
        raise ValueError('the content blocker is not the keyed uBlock Origin build from crates/ardia-app/resources/ubo.sh')


def seed_content_blocker(runtime, blocker, cpu=runtime_files.TARGET_CPU, run=subprocess.run, machine=platform.machine):
    node = shutil.which('node')
    if node is None:
        raise ValueError('precompiling uBlock Origin needs node on PATH (or pass --no-ubo-seed)')
    host = machine().lower()
    if host not in HOST_MACHINES[cpu]:
        checked = run([node, str(UBO_SEED), '--check', '--blocker', str(blocker)], capture_output=True, text=True, timeout=UBO_SEED_TIMEOUT)
        if checked.returncode == 0:
            return
        raise ValueError(f"can't run the {cpu} engine on this {host} host to precompile uBlock Origin's filters, and the "
                         f'content blocker carries no seed for this build ({(checked.stderr or checked.stdout).strip()[-500:]}); '
                         'pass a seeded --content-blocker, package on a matching host or pass --no-ubo-seed')
    command = [node, str(UBO_SEED), '--if-unseeded', '--chrome', str(runtime / BROWSER_NAME), '--blocker', str(blocker)]
    try:
        result = run(command, capture_output=True, text=True, timeout=UBO_SEED_TIMEOUT)
    except subprocess.TimeoutExpired as error:
        raise ValueError(f'precompiling uBlock Origin took over {UBO_SEED_TIMEOUT} s') from error
    if result.returncode != 0:
        raise ValueError(f'precompiling uBlock Origin failed ({result.returncode}): {(result.stderr or result.stdout).strip()[-2000:]}')
    if result.stderr.strip():
        print(result.stderr.strip(), file=sys.stderr)


def write_ublock_fingerprint(extension_root, destination):
    lines = []
    for path in sorted(extension_root.rglob('*')):
        if not path.is_file() or path.is_symlink():
            continue
        rel = path.relative_to(extension_root).as_posix()
        if rel == '_metadata' or rel.startswith('_metadata/'):
            continue
        lines.append(f'{sha256_of(path)}  ./{rel}\n')
    digest = hashlib.sha256(''.join(lines).encode('utf-8')).hexdigest()
    destination.write_text(f'{digest}\n', encoding='utf-8')
    destination.chmod(0o644)
    return digest


def check_version(version):
    if not isinstance(version, str) or not VERSION_PATTERN.fullmatch(version):
        raise ValueError(f'bad version {version!r}: expected <major>.<minor>.<patch> or <major>.<minor>.<patch>-<channel>.<n>')
    return version


def cli_platform(cpu=runtime_files.TARGET_CPU):
    return f'linux-{runtime_files.check_cpu(cpu)}'


def cli_tarball_name(version, cpu=runtime_files.TARGET_CPU):
    return f'ardia-cli-{version}-{cli_platform(cpu)}.tar.gz'


def sha256_of(path):
    digest = hashlib.sha256()
    with path.open('rb') as handle:
        for block in iter(lambda: handle.read(1 << 20), b''):
            digest.update(block)
    return digest.hexdigest()


def check_cli(tarball, version, installer=CLI_INSTALLER, cpu=runtime_files.TARGET_CPU):
    expected = cli_tarball_name(version, cpu=cpu)
    if tarball.name != expected:
        raise ValueError(f'the CLI tarball is {tarball.name}, not {expected} (the package version and {cli_platform(cpu)})')
    if not tarball.is_file():
        raise ValueError(f'no CLI tarball at {tarball}')
    if not installer.is_file():
        raise ValueError(f'no CLI installer at {installer}')
    digest = sha256_of(tarball)
    sidecar = tarball.with_name(tarball.name + '.sha256')
    if sidecar.exists():
        recorded = (sidecar.read_text().split() or [''])[0]
        if recorded != digest:
            raise ValueError(f'{tarball.name} has sha256 {digest}, but {sidecar.name} says {recorded!r}')
    top = f'ardia-cli-{version}'
    try:
        with tarfile.open(tarball, 'r:gz') as packed:
            names = packed.getnames()
            page_problems = [f'{tarball.name}:{member.name} {problem}' for member in packed.getmembers() if (problem := runtime_files.packed_page_size_problem(packed, member, cpu))]
    except (tarfile.TarError, OSError, EOFError) as error:
        raise ValueError(f'{tarball.name} is not a gzipped tarball: {error}') from None
    runtime_files.refuse_page_size_problems(page_problems, cpu)
    stray = [name for name in names if name.rstrip('/') != top and not name.startswith(top + '/')]
    if stray:
        raise ValueError(f'{tarball.name} has entries outside {top}/: ' + ', '.join(stray[:3]))
    if f'{top}/bin/ardia' not in names:
        raise ValueError(f'{tarball.name} has no {top}/bin/ardia')
    return digest


def add_cli(runtime, tarball, digest, installer=CLI_INSTALLER):
    cli = runtime / 'cli'
    cli.mkdir()
    cli.chmod(0o755)
    shutil.copyfile(tarball, cli / tarball.name)
    (cli / tarball.name).chmod(0o644)
    shutil.copyfile(installer, cli / 'ardia-cli-install.sh')
    (cli / 'ardia-cli-install.sh').chmod(0o755)
    (cli / 'ardia-cli.sha256').write_text(f'{digest}  {tarball.name}\n')
    (cli / 'ardia-cli.sha256').chmod(0o644)
    return digest


def static_executable_problem(data, cpu=runtime_files.TARGET_CPU):
    cpu = runtime_files.check_cpu(cpu)
    machine = runtime_files.ELF_MACHINES[cpu]
    target = UPDATE_VERIFY_TARGETS[cpu]
    if len(data) < ELF_HEADER_BYTES or data[:7] != ELF_IDENT_64_LE_V1:
        return 'is not a 64-bit little-endian ELF'
    field = lambda offset, size: int.from_bytes(data[offset:offset + size], 'little')
    if field(16, 2) not in ELF_EXECUTABLE_TYPES:
        return 'is not an executable or position-independent executable ELF'
    if field(18, 2) != machine or field(20, 4) != 1:
        return f'is not an ELF for {cpu}'
    if field(24, 8) == 0:
        return 'has no entry point'
    offset, count = field(32, 8), field(56, 2)
    if field(52, 2) != ELF_HEADER_BYTES or field(54, 2) != ELF_PROGRAM_HEADER_BYTES or count == 0:
        return 'has no program headers of the 64-bit size'
    if offset < ELF_HEADER_BYTES or offset + count * ELF_PROGRAM_HEADER_BYTES > len(data):
        return 'has program headers past the end of the file'
    loads = 0
    for index in range(count):
        header = offset + index * ELF_PROGRAM_HEADER_BYTES
        kind, start, size = field(header, 4), field(header + 8, 8), field(header + 32, 8)
        if start + size > len(data):
            return 'has a segment past the end of the file'
        if kind == PT_INTERP:
            return f'is dynamically linked: build it for {target}, so it runs wherever Ardia does'
        loads += kind == PT_LOAD
    if loads == 0:
        return 'has no loadable segment'
    return None


def runs_here(cpu=runtime_files.TARGET_CPU):
    return sys.platform.startswith('linux') and platform.machine() in HOST_MACHINES[runtime_files.check_cpu(cpu)]


def check_update_verify(path, cpu=runtime_files.TARGET_CPU):
    if not path.is_file() or not os.access(path, os.X_OK):
        raise ValueError(f'no executable ardia-update-verify at {path}')
    problem = static_executable_problem(path.read_bytes(), cpu=cpu)
    if problem:
        raise ValueError(f'{path} {problem}')
    if runs_here(cpu):
        check_verifier_runs(path)
    if runtime_files.build_id(path) is None:
        raise ValueError(f'{path} has no GNU build ID: build it with scripts/linux/update-verify.sh, which links it with --build-id=sha1')


def check_verifier_runs(path):
    env = {'PATH': '/usr/bin:/bin', 'LC_ALL': 'C'}
    for args, status, line in [(['version', '0.2.0'], 0, 'ok\n'), (['version', 'v0.2.0'], 1, 'failed version\n')]:
        try:
            result = subprocess.run([str(path), *args], capture_output=True, text=True, timeout=30, env=env)
        except (OSError, subprocess.TimeoutExpired) as error:
            raise ValueError(f'{path} does not run here: {error}') from error
        if (result.returncode, result.stdout) != (status, line):
            raise ValueError(f'{path} does not run here: version {args[1]} exited {result.returncode} with {result.stdout!r}')


def normalize_modes(root):
    for path in [root, *root.rglob('*')]:
        if path.is_symlink():
            continue
        path.chmod(0o755 if path.is_dir() or path.stat().st_mode & 0o111 else 0o644)


def carries_hand_off(engine):
    overlap = len(HAND_OFF_MARKER) - 1
    tail = b''
    with open(engine, 'rb') as stream:
        while chunk := stream.read(1 << 20):
            if HAND_OFF_MARKER in tail + chunk:
                return True
            tail = chunk[-overlap:]
    return False


def stage_runtime(output, app_lib, root, content_blocker=None, version=None, cli=None, update_verify=None, cpu=runtime_files.TARGET_CPU, allow_host_glibc=False, ubo_seed=False, seed=seed_content_blocker):
    cpu = runtime_files.check_cpu(cpu)
    if version is not None:
        check_version(version)
    if update_verify is not None and not update_verify.is_file():
        raise ValueError(f'no ardia-update-verify at {update_verify}')
    cli_digest = None
    if cli is not None:
        if version is None:
            raise ValueError('a package with the CLI needs --version')
        cli_digest = check_cli(cli, version, cpu=cpu)
    missing = runtime_files.missing(output)
    if missing:
        raise ValueError('missing Linux build outputs: ' + ', '.join(missing))
    if (output / LEGACY_UI_DIR).exists():
        raise ValueError(f'refusing to package retired {LEGACY_UI_DIR} from {output}')
    if not app_lib.is_file() or app_lib.stat().st_size == 0:
        raise ValueError(f'no GPUI app library at {app_lib}')
    if not allow_host_glibc:
        glibc_baseline.check(app_lib)
    if runtime_files.build_id(app_lib) is None:
        raise ValueError(f'{app_lib} has no GNU build ID, so its frames in a Linux backtrace could never be symbolized: '
                         'build it with scripts/linux/build-gpui.sh, which links it with -Wl,--build-id=sha1')
    for path in (app_lib, output / ENGINE_BROWSER_NAME):
        machine = runtime_files.elf_machine(path)
        if machine is not None and machine != runtime_files.ELF_MACHINES[cpu]:
            raise ValueError(f'{path} is not an ELF for {cpu}')
    if not os.access(output / ENGINE_BROWSER_NAME, os.X_OK):
        raise ValueError(f'{ENGINE_BROWSER_NAME} is not executable')
    if not carries_hand_off(output / ENGINE_BROWSER_NAME):
        raise ValueError(f'{ENGINE_BROWSER_NAME} has no second-launch hand-off, which a browser named {BROWSER_NAME} needs: '
                         "Chromium's singleton only recognises a running browser named chrome")
    runtime_files.check_shared_wayland(output)
    runtime = root / 'lib/ardia'
    runtime.mkdir(parents=True)
    runtime_files.copy(output, runtime)
    if (runtime / 'chrome_sandbox').is_file():
        (runtime / 'chrome_sandbox').rename(runtime / 'chrome-sandbox')
    (runtime / ENGINE_BROWSER_NAME).rename(runtime / BROWSER_NAME)
    (runtime / PRE_RENAME_BROWSER_NAME).write_text(PRE_RENAME_BROWSER_SHIM)
    (runtime / PRE_RENAME_BROWSER_NAME).chmod(0o755)
    shutil.copyfile(app_lib, runtime / APP_LIBRARY_NAME)
    (runtime / APP_LIBRARY_NAME).chmod(0o755)
    shutil.copyfile(pathlib.Path(__file__).resolve().parent / 'ardia-launch', runtime / 'ardia-launch')
    (runtime / 'ardia-launch').chmod(0o755)
    shutil.copyfile(UPDATE_HELPER, runtime / 'ardia-update')
    (runtime / 'ardia-update').chmod(0o755)
    if update_verify is not None:
        shutil.copyfile(update_verify, runtime / 'ardia-update-verify')
        (runtime / 'ardia-update-verify').chmod(0o755)
    shutil.copyfile(UPDATE_KEY, runtime / 'linux-update.pem')
    (runtime / 'linux-update.pem').chmod(0o644)
    if version is not None:
        (runtime / 'VERSION').write_text(version + '\n')
        (runtime / 'VERSION').chmod(0o644)
    if cli is not None:
        add_cli(runtime, cli, cli_digest)
    if content_blocker is not None:
        check_content_blocker(content_blocker)
        extensions = runtime / 'Resources/Extensions'
        blocker = extensions / 'ublock'
        shutil.copytree(content_blocker, blocker, ignore=shutil.ignore_patterns('_metadata'))
        if ubo_seed:
            seed(runtime, blocker, cpu)
        write_ublock_fingerprint(blocker, extensions / 'ublock.fingerprint')
    launcher = root / 'bin/ardia'
    launcher.parent.mkdir()
    launcher.write_text('#!/usr/bin/env sh\nardia_bin_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)\nexec "$ardia_bin_dir/../lib/ardia/ardia-launch" "$@"\n')
    launcher.chmod(0o755)
    applications = root / 'share/applications'
    applications.mkdir(parents=True)
    for name, entry in linux_formats.desktop_entries().items():
        (applications / name).write_text(entry)
    policy = root / 'share/polkit-1/actions/dev.ardia.linux.policy'
    policy.parent.mkdir(parents=True)
    shutil.copyfile(pathlib.Path(__file__).resolve().parent / 'dev.ardia.linux.policy', policy)
    profile = root / 'share/apparmor.d/ardia'
    profile.parent.mkdir(parents=True)
    shutil.copyfile(pathlib.Path(__file__).resolve().parent / 'ardia.apparmor', profile)
    installer = root / 'install.sh'
    shutil.copyfile(pathlib.Path(__file__).resolve().parent / 'install.sh', installer)
    installer.chmod(0o755)
    icon = pathlib.Path(__file__).resolve().parents[2] / 'engine/chromium/src/chrome/app/theme/chromium/product_logo_256.png'
    if icon.is_file():
        target = root / 'share/icons/hicolor/256x256/apps/ardia.png'
        target.parent.mkdir(parents=True)
        shutil.copyfile(icon, target)
    if update_verify is not None:
        check_update_verify(runtime / 'ardia-update-verify', cpu=cpu)
    normalize_modes(root)
    return root


def pack_staged(root, destination=None, version=None, deb=None, appimage=None, rpm=None, flatpak=None, xz_level=None, fast=False, flatpak_repo=None, cpu=runtime_files.TARGET_CPU, ready_dir=None):
    cpu = runtime_files.check_cpu(cpu)
    for binary in (root / 'lib/ardia' / BROWSER_NAME, root / 'lib/ardia' / APP_LIBRARY_NAME):
        if binary.is_file():
            machine = runtime_files.elf_machine(binary)
            if machine is not None and machine != runtime_files.ELF_MACHINES[cpu]:
                raise ValueError(f'{binary} is not an ELF for {cpu}')
    runtime_files.check_page_sizes(runtime_files.elf_files(root), cpu)
    staged_version_file = root / 'lib/ardia/VERSION'
    if version is not None:
        check_version(version)
        if not staged_version_file.is_file():
            raise ValueError(f'staged tree has no lib/ardia/VERSION, cannot pack as {version}')
        staged_version = staged_version_file.read_text().strip()
        if staged_version != version:
            raise ValueError(f'staged tree holds VERSION {staged_version}, not {version}')
    if deb is not None:
        if version is None:
            raise ValueError('a package with a .deb needs --version')
        linux_formats.deb_version(version)
    if rpm is not None:
        if version is None:
            raise ValueError('a package with an .rpm needs --version')
        linux_formats.rpm_version(version)
    if flatpak is not None or flatpak_repo is not None:
        if version is None:
            raise ValueError('a package with a Flatpak needs --version')
        linux_formats.rpm_version(version)
    outputs = [path for path in (destination, deb, appimage, rpm, flatpak, flatpak_repo) if path is not None]
    if not outputs:
        raise ValueError('at least one output format is required')
    for path in outputs:
        if path.exists():
            raise ValueError(f'refusing to overwrite {path}')
    for path in outputs:
        path.parent.mkdir(parents=True, exist_ok=True)
    if xz_level is None:
        xz_level = FAST_XZ_LEVEL if fast else XZ_LEVEL
    tasks = []
    if destination is not None:
        tasks.append(('tar.xz', write_archive, (root, destination, xz_level)))
    if deb is not None:
        tasks.append(('deb', linux_formats.build_deb, (root, deb, version, fast, cpu)))
    if appimage is not None:
        tasks.append(('AppImage', linux_formats.build_appimage, (root, appimage, None, fast, cpu)))
    if rpm is not None:
        tasks.append(('rpm', linux_formats.build_rpm, (root, rpm, version, linux_formats.RPM_FAST_PAYLOAD if fast else linux_formats.RPM_PAYLOAD, cpu)))
    if flatpak is not None:
        tasks.append(('Flatpak', partial(linux_formats.build_flatpak_from_dir, cpu=cpu), (root, flatpak, version)))
    if flatpak_repo is not None:
        tasks.append(('Flatpak repo', partial(linux_formats.export_flatpak_repo_from_dir, cpu=cpu, fast=fast), (root, flatpak_repo, version)))
    if len(tasks) == 1:
        timed(*tasks[0], ready_dir=ready_dir)
    else:
        with ThreadPoolExecutor(max_workers=len(tasks)) as pool:
            futures = [pool.submit(timed, *task, ready_dir=ready_dir) for task in tasks]
            for future in futures:
                future.result()
    return destination or outputs[0]


def package(output, app_lib, destination=None, content_blocker=None, version=None, cli=None, deb=None, appimage=None, update_verify=None, rpm=None, flatpak=None, xz_level=None, fast=False, flatpak_repo=None, cpu=runtime_files.TARGET_CPU, allow_host_glibc=False, ubo_seed=False):
    with tempfile.TemporaryDirectory(prefix='ardia-package-') as scratch:
        root = stage_runtime(output, app_lib, pathlib.Path(scratch) / 'ardia', content_blocker, version, cli, update_verify, cpu=cpu, allow_host_glibc=allow_host_glibc, ubo_seed=ubo_seed)
        return pack_staged(root, destination, version, deb, appimage, rpm, flatpak, xz_level, fast, flatpak_repo, cpu=cpu)


def timed(label, build, build_args, ready_dir=None):
    started = time.monotonic()
    result = build(*build_args)
    if ready_dir is not None:
        (ready_dir / f'.ready-{label}').touch()
    print(f'package.py: {label} built in {time.monotonic() - started:.1f}s', file=sys.stderr, flush=True)
    return result


def write_archive(root, destination, xz_level=XZ_LEVEL):
    with destination.open('xb') as handle:
        try:
            xz = subprocess.Popen(['xz', '-T0', f'-{xz_level}', '-c'], stdin=subprocess.PIPE, stdout=handle)
        except OSError:
            destination.unlink(missing_ok=True)
            raise
        try:
            with tarfile.open(fileobj=xz.stdin, mode='w|', format=tarfile.PAX_FORMAT) as archive:
                archive.add(root, arcname='ardia')
        except BaseException:
            xz.kill()
            xz.wait()
            destination.unlink(missing_ok=True)
            raise
        finally:
            xz.stdin.close()
        if xz.wait() != 0:
            destination.unlink(missing_ok=True)
            raise OSError(f'xz exited {xz.returncode} while writing {destination}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--out', type=pathlib.Path)
    parser.add_argument('--app-lib', type=pathlib.Path, help='the libardia_app_host.so library built from crates/ardia-app-host, bundled as lib/ardia/libardia_app.so')
    parser.add_argument('--destination', type=pathlib.Path)
    parser.add_argument('--stage-only', type=pathlib.Path, help='stage and validate the runtime tree into this directory without compressing any package')
    parser.add_argument('--ready-dir', type=pathlib.Path, help='signal each completed --from-stage format to the release checks')
    parser.add_argument('--from-stage', type=pathlib.Path, help='pack from a staged runtime directory created with --stage-only')
    parser.add_argument('--cpu', choices=runtime_files.VALID_CPUS, default=runtime_files.TARGET_CPU)
    parser.add_argument('--xz-level', type=int, choices=range(10), help=f'the tarball\'s xz level (default {XZ_LEVEL}, or {FAST_XZ_LEVEL} with --fast)')
    parser.add_argument('--fast', action='store_true', help='compress every format quickly (xz -0, dpkg-deb zstd -1, AppImage zstd -1, rpm zstd -1, uncompressed local Flatpak repo), for CI '
                                                            'packages that are tested and thrown away; release.sh never passes it')
    parser.add_argument('--content-blocker', type=pathlib.Path, help='prepared uBlock Origin directory from crates/ardia-app/resources/ubo.sh, bundled in lib/ardia/Resources/Extensions/ublock')
    parser.add_argument('--no-ubo-seed', action='store_true', help="don't precompile the content blocker; by default a --content-blocker without a seed for its exact build is seeded by "
                                                              'running the staged engine headless once (scripts/ubo/seed.mjs), so a new profile filters its first page without compiling every list first')
    parser.add_argument('--version', help='the Ardia version, written to lib/ardia/VERSION')
    parser.add_argument('--cli', type=pathlib.Path, help='the ardia-cli-<version>-linux-<cpu>.tar.gz to bundle in lib/ardia/cli (needs --version)')
    parser.add_argument('--deb', type=pathlib.Path, help='also build a .deb at this path (dpkg-deb and readelf; needs --version)')
    parser.add_argument('--appimage', type=pathlib.Path, help='also build an AppImage at this path (a pinned type 2 runtime and mksquashfs)')
    parser.add_argument('--update-verify', type=pathlib.Path, help='the static musl ardia-update-verify to bundle in lib/ardia, as scripts/linux/update-verify.sh builds it (without it the package never updates itself)')
    parser.add_argument('--rpm', type=pathlib.Path, help='also build an .rpm at this path (rpmbuild; needs --version)')
    parser.add_argument('--flatpak', type=pathlib.Path, help='also build a Flatpak bundle at this path (flatpak-builder; needs --version)')
    parser.add_argument('--flatpak-repo', type=pathlib.Path, help='also build the Flatpak into an OSTree repository at this path, without the single-file bundle\'s '
                                                                   'slow LZMA compression, for CI install tests (flatpak-builder; needs --version); release.sh never passes it')
    parser.add_argument('--allow-host-glibc', action='store_true', help=f'skip the check that --app-lib needs no glibc newer than {glibc_baseline.GLIBC_BASELINE[0]}.{glibc_baseline.GLIBC_BASELINE[1]}, '
                                                                        'for FAST_CI=1 native builds that CI packages, tests on the build host and throws away; '
                                                                        'release.sh and full CI builds never pass it')
    args = parser.parse_args()
    if args.ready_dir and not args.from_stage:
        parser.error('--ready-dir requires --from-stage')
    if args.stage_only and args.from_stage:
        parser.error('--stage-only and --from-stage cannot be combined')
    if not args.from_stage and (args.out is None or args.app_lib is None):
        parser.error('--out and --app-lib are required unless --from-stage is set')
    if not args.stage_only and not any((args.destination, args.deb, args.appimage, args.rpm, args.flatpak, args.flatpak_repo)):
        parser.error('at least one output (--destination, --deb, --appimage, --rpm, --flatpak, --flatpak-repo) is required unless --stage-only is set')
    if args.cli is not None and args.version is None:
        parser.error('--cli needs --version')
    if args.allow_host_glibc and args.from_stage:
        parser.error('--allow-host-glibc has no effect with --from-stage, which never reads --app-lib')
    for flag in ('deb', 'rpm', 'flatpak', 'flatpak_repo'):
        if getattr(args, flag) is not None and args.version is None:
            parser.error(f'--{flag.replace("_", "-")} needs --version')
    try:
        destination = args.destination.resolve() if args.destination else None
        blocker = args.content_blocker.resolve() if args.content_blocker else None
        cli = args.cli.resolve() if args.cli else None
        deb = args.deb.resolve() if args.deb else None
        appimage = args.appimage.resolve() if args.appimage else None
        update_verify = args.update_verify.resolve() if args.update_verify else None
        if not args.from_stage and update_verify is None:
            print('package.py: no --update-verify, so this package has no lib/ardia/ardia-update-verify and its kind is "unsupported noVerifier": it never updates itself', file=sys.stderr)
        rpm = args.rpm.resolve() if args.rpm else None
        flatpak = args.flatpak.resolve() if args.flatpak else None
        flatpak_repo = args.flatpak_repo.resolve() if args.flatpak_repo else None
        if args.stage_only:
            print(stage_runtime(args.out.resolve(), args.app_lib.resolve(), args.stage_only.resolve(), blocker, args.version, cli, update_verify, cpu=args.cpu,
                                allow_host_glibc=args.allow_host_glibc, ubo_seed=not args.no_ubo_seed))
        elif args.from_stage:
            print(pack_staged(args.from_stage.resolve(), destination, args.version, deb, appimage, rpm, flatpak, args.xz_level, args.fast, flatpak_repo, cpu=args.cpu, ready_dir=args.ready_dir))
        else:
            print(package(args.out.resolve(), args.app_lib.resolve(), destination, blocker, args.version, cli, deb, appimage,
                          update_verify=update_verify, rpm=rpm, flatpak=flatpak, xz_level=args.xz_level, fast=args.fast,
                          flatpak_repo=flatpak_repo, cpu=args.cpu, allow_host_glibc=args.allow_host_glibc, ubo_seed=not args.no_ubo_seed))
    except (ValueError, OSError, json.JSONDecodeError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
