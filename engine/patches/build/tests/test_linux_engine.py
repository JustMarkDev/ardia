#!/usr/bin/env python3
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

REPO = pathlib.Path(__file__).resolve().parents[4]
LINUX = REPO / 'scripts/linux'
MAC_FETCH = 'packages/ardiacore/scripts/fetch-engine.sh'
DISPATCH = '''if [ "${1:-}" = --arch ]; then
  case "${2:-}" in
    linux-x86_64) shift 2; exec "$root/scripts/linux/fetch-engine.sh" --cpu x64 "$@" ;;
    linux-arm64|linux-aarch64) shift 2; exec "$root/scripts/linux/fetch-engine.sh" --cpu arm64 "$@" ;;
    *) die "usage: fetch-engine.sh [--nearest] | fetch-engine.sh --arch linux-x86_64|linux-arm64 [--nearest]" ;;
  esac
fi

'''
FIXTURE_FILES = ('engine/engine-key.sh', 'engine/engine-key.py', 'scripts/linux/fetch-engine.sh', 'scripts/linux/runtime_files.py', 'scripts/linux/publish-engine.sh',
                 'scripts/linux/publish_engine.py', 'scripts/linux/package.py', 'scripts/agent/locked', MAC_FETCH)
GIT_ENV = {'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_AUTHOR_NAME': 'Test', 'GIT_AUTHOR_EMAIL': 'test@example.com',
           'GIT_COMMITTER_NAME': 'Test', 'GIT_COMMITTER_EMAIL': 'test@example.com'}
ELF = pathlib.Path(shutil.which('true') or '/usr/bin/true')


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


sys.dont_write_bytecode = True
runtime = module('runtime_files', LINUX / 'runtime_files.py')
packaging = module('packaging', LINUX / 'package.py')
elf_fixture = module('elf_fixture', LINUX / 'elf_fixture.py')
publisher = module('publish_engine', LINUX / 'publish_engine.py')


def has_build_id(path):
    if not shutil.which('readelf') or not shutil.which('strip') or not path.is_file():
        return False
    notes = subprocess.run(['readelf', '-n', str(path)], capture_output=True, text=True)
    return 'Build ID' in notes.stdout


def fake_runtime(directory, junk=True, elf=False):
    directory.mkdir(parents=True, exist_ok=True)
    for name in runtime.REQUIRED:
        if name == 'locales':
            (directory / name).mkdir(exist_ok=True)
            (directory / name / 'en-US.pak').write_bytes(b'locale')
            (directory / name / 'en-US.pak.info').write_bytes(b'info')
        else:
            (directory / name).write_bytes(b'runtime')
    for name in ('libEGL.so', 'libGLESv2.so', 'snapshot_blob.bin', 'vk_swiftshader_icd.json', 'libvulkan.so.1'):
        (directory / name).write_bytes(b'optional')
    if elf:
        shutil.copyfile(ELF, directory / 'chrome')
        shutil.copyfile(ELF, directory / 'libEGL.so')
    with open(directory / 'chrome', 'ab') as engine:
        engine.write(b'Ardia hand-off: ')
    (directory / 'chrome').chmod(0o755)
    if junk:
        for name in ('libEGL.so.TOC', 'libVkICD_mock_icd.so', 'libVkLayer_khronos_validation.so', 'chrome.debug', 'args.gn', 'build.ninja'):
            (directory / name).write_bytes(b'junk')
        (directory / 'obj').mkdir(exist_ok=True)
    return directory


def run(command, cwd=None, env=None, timeout=120):
    return subprocess.run([str(part) for part in command], cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout)


class Fixture:
    def __init__(self, root):
        self.root = root
        self.repo = root / 'repo'
        self.repo.mkdir()
        self.env = {name: value for name, value in os.environ.items() if not name.startswith(('ARDIACORE_', 'AC_LOCK', 'GIT_'))}
        self.env.update(GIT_ENV)
        self.env['AC_LOCK_ROOT'] = str(root / 'locks')
        (root / 'locks').mkdir()
        for relative in FIXTURE_FILES:
            target = self.repo / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(REPO / relative, target)
        (self.repo / 'packages/ardiacore/prebuilt-engines-linux.tsv').write_text('')
        (self.repo / '.gitignore').write_text('apps/browser/build-ardiacore/\n')
        build = self.repo / 'engine/patches/build'
        build.mkdir(parents=True)
        (build / 'env.sh').write_text('export CHROMIUM_VERSION=156.0.1.2\n')
        for game in ('offline-game', 'offline-game-pipeline'):
            (self.repo / 'apps/browser/assets' / game).mkdir(parents=True)
            (self.repo / 'apps/browser/assets' / game / 'version.txt').write_text('one\n')
        self.git('init', '-q', '-b', 'main')
        self.commit_engine('one')

    def git(self, *args, cwd=None):
        result = run(['git', *args], cwd=cwd or self.repo, env=self.env)
        if result.returncode != 0:
            raise AssertionError(result.stderr)
        return result.stdout.strip()

    def commit_engine(self, content):
        (self.repo / 'engine/version.txt').write_text(content + '\n')
        self.git('add', '-A')
        self.git('commit', '-q', '-m', content)
        return self.key()

    def commit_game(self, content):
        (self.repo / 'apps/browser/assets/offline-game/version.txt').write_text(content + '\n')
        self.git('add', '-A')
        self.git('commit', '-q', '-m', content)
        return self.key()

    def commit_other(self, content):
        (self.repo / 'other.txt').write_text(content)
        self.git('add', '-A')
        self.git('commit', '-q', '-m', content)

    def key(self, rev='HEAD'):
        result = run([self.repo / 'engine/engine-key.sh', '--platform', 'linux', rev], cwd=self.repo, env=self.env)
        if result.returncode != 0:
            raise AssertionError(result.stderr)
        return result.stdout.strip()

    @property
    def store(self):
        return self.repo / 'apps' / 'browser' / 'build-ardiacore' / 'prebuilt-linux-x86_64'


class ArchiveMaker:
    def __init__(self, root):
        self.assets = root / 'assets'
        self.table = root / 'table.tsv'
        self.table.write_text('')

    def manifest(self, key, **overrides):
        manifest = {'format': 2, 'engine_key': key, 'source_commit': None, 'target_os': 'linux', 'target_cpu': 'x64',
                    'chrome_sha256': hashlib.sha256(b'runtime').hexdigest()}
        manifest.update(overrides)
        return json.dumps(manifest).encode()

    def publish(self, key, members=None, manifest=None, sha=None, skip=(), row_key=None, cpu='x64'):
        tag = runtime.release_tag(key)
        folder = self.assets / tag
        folder.mkdir(parents=True, exist_ok=True)
        archive = folder / runtime.archive_name(key, cpu=cpu)
        with tarfile.open(archive, 'w:xz') as packed:
            def add(name, data=b'', kind=tarfile.REGTYPE, mode=0o644, link=''):
                info = tarfile.TarInfo(name)
                info.type, info.mode, info.linkname = kind, mode, link
                info.size = len(data) if kind == tarfile.REGTYPE else 0
                packed.addfile(info, io.BytesIO(data) if kind == tarfile.REGTYPE else None)
            root = runtime.archive_root(cpu)
            add(root, kind=tarfile.DIRTYPE, mode=0o755)
            for name in runtime.REQUIRED:
                if name in skip:
                    continue
                if name == 'locales':
                    add(f'{root}/locales', kind=tarfile.DIRTYPE, mode=0o755)
                    add(f'{root}/locales/en-US.pak', b'locale')
                else:
                    add(f'{root}/{name}', b'runtime', mode=0o755 if name == 'chrome' else 0o644)
            add(f'{root}/manifest.json', manifest if manifest is not None else self.manifest(key, target_cpu=cpu))
            for member in members or ():
                add(**member)
        digest = sha or hashlib.sha256(archive.read_bytes()).hexdigest()
        with self.table.open('a') as handle:
            handle.write(f'{row_key}\t{tag}\t{digest}\t{key}\n' if row_key else f'{key}\t{tag}\t{digest}\n')
        return archive


class RuntimeSelectionTests(unittest.TestCase):
    def make_engine(self, directory, key, **overrides):
        fake_runtime(directory, junk=False)
        manifest = {'format': 2, 'engine_key': key, 'source_commit': None, 'target_os': 'linux', 'target_cpu': 'x64',
                    'chrome_sha256': hashlib.sha256((directory / 'chrome').read_bytes()).hexdigest()}
        manifest.update(overrides)
        (directory / 'manifest.json').write_text(json.dumps(manifest))
        return directory

    def test_an_engine_serves_its_own_key_and_the_keys_whose_rows_name_it(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = root / 'engine'
            engine.mkdir()
            table = root / 'table.tsv'
            built, alias, other = 'a' * 40, 'b' * 40, 'c' * 40
            table.write_text(f'{built}\tengine-{built[:12]}\t{"0" * 64}\n{alias}\tengine-{built[:12]}\t{"0" * 64}\t{built}\n')
            self.assertFalse(runtime.serves(engine, built, table))
            self.make_engine(engine, built)
            self.assertTrue(runtime.serves(engine, built, table))
            self.assertTrue(runtime.serves(engine, alias, table))
            self.assertFalse(runtime.serves(engine, other, table))
            self.assertEqual(runtime.built_key(table, alias), built)
            self.assertEqual(runtime.built_key(table, built), built)
            self.assertIsNone(runtime.built_key(table, other))
            command = [sys.executable, '-I', LINUX / 'runtime_files.py', 'serves', '--engine', engine, '--table', table, '--key']
            self.assertEqual(run([*command, alias]).returncode, 0)
            self.assertEqual(run([*command, other]).returncode, 1)

    def test_serves_needs_a_linux_x64_manifest_the_runtime_and_the_chrome_it_names(self):
        built, alias = 'a' * 40, 'b' * 40
        cases = [
            ('a manifest alone', lambda engine: (engine / 'manifest.json').write_text(json.dumps({'format': 1, 'engine_key': built, 'target_os': 'mac', 'target_cpu': 'arm64'}))),
            ('format 1', lambda engine: self.make_engine(engine, built, format=1)),
            ('a macOS target', lambda engine: self.make_engine(engine, built, target_os='mac')),
            ('an arm64 target', lambda engine: self.make_engine(engine, built, target_cpu='arm64')),
            ('no chrome digest', lambda engine: self.make_engine(engine, built, chrome_sha256=None)),
            ('another chrome', lambda engine: (self.make_engine(engine, built), (engine / 'chrome').write_bytes(b'other'))),
            ('a missing runtime file', lambda engine: (self.make_engine(engine, built), (engine / 'icudtl.dat').unlink())),
            ('a directory for a runtime file', lambda engine: (self.make_engine(engine, built), (engine / 'icudtl.dat').unlink(), (engine / 'icudtl.dat').mkdir())),
            ('a file for locales', lambda engine: (self.make_engine(engine, built), shutil.rmtree(engine / 'locales'), (engine / 'locales').write_bytes(b'locale'))),
            ('a chrome that is not executable', lambda engine: (self.make_engine(engine, built), (engine / 'chrome').chmod(0o644))),
            ('a broken manifest', lambda engine: (self.make_engine(engine, built), (engine / 'manifest.json').write_text('{'))),
        ]
        for name, prepare in cases:
            with self.subTest(name), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                engine = root / 'engine'
                engine.mkdir()
                table = root / 'table.tsv'
                table.write_text(f'{alias}\tengine-{built[:12]}\t{"0" * 64}\t{built}\n')
                prepare(engine)
                self.assertFalse(runtime.serves(engine, built, table))
                self.assertFalse(runtime.serves(engine, alias, table))

    def test_the_row_a_fetch_verified_makes_the_engine_exact_without_the_table(self):
        built, alias, other, sha = 'a' * 40, 'b' * 40, 'c' * 40, 'd' * 64
        tag = f'engine-{built[:12]}'
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = self.make_engine(root / alias[:12], built)
            empty = root / 'empty.tsv'
            empty.write_text('')
            complete = engine / '.complete'

            def bound(*row, digest=sha):
                complete.write_text(f'{digest}\n' + '\t'.join(row) + '\n')

            self.assertFalse(runtime.serves(engine, alias, empty))
            complete.write_text(sha + '\n')
            self.assertFalse(runtime.serves(engine, alias, empty))
            bound(alias, tag, sha, built)
            self.assertTrue(runtime.serves(engine, alias, empty))
            self.assertTrue(runtime.serves(engine, built, empty))
            self.assertFalse(runtime.serves(engine, other, empty))
            bound(other, tag, sha, built)
            self.assertFalse(runtime.serves(engine, other, empty))
            self.assertFalse(runtime.serves(engine, alias, empty))
            bound(alias, tag, sha, built, digest='e' * 64)
            self.assertFalse(runtime.serves(engine, alias, empty))
            bound(alias, tag, '', built, digest='')
            self.assertFalse(runtime.serves(engine, alias, empty))
            bound(alias, tag, 'damaged', built, digest='damaged')
            self.assertFalse(runtime.serves(engine, alias, empty))
            bound(alias, '1.2.3', sha, built)
            self.assertTrue(runtime.serves(engine, alias, empty))
            bound(alias, f'engine-{other[:12]}', sha, built)
            self.assertFalse(runtime.serves(engine, alias, empty))
            bound(alias, tag, sha, built)
            moved = engine.rename(root / other[:12])
            self.assertFalse(runtime.serves(moved, alias, empty))
            moved.rename(engine)
            conflicting = root / 'conflicting.tsv'
            conflicting.write_text(f'{alias}\tengine-{other[:12]}\t{sha}\t{other}\n')
            self.assertFalse(runtime.serves(engine, alias, conflicting))
            agreeing = root / 'agreeing.tsv'
            agreeing.write_text(f'{alias}\t{tag}\t{sha}\t{built}\n')
            complete.unlink()
            self.assertTrue(runtime.serves(engine, alias, agreeing))

    def test_allowlist_keeps_runtime_files_and_drops_build_files(self):
        with tempfile.TemporaryDirectory() as scratch:
            out = fake_runtime(pathlib.Path(scratch) / 'out')
            names = runtime.select(out)
            self.assertEqual(names[:len(runtime.REQUIRED)], list(runtime.REQUIRED))
            for name in ('libEGL.so', 'libGLESv2.so', 'snapshot_blob.bin', 'vk_swiftshader_icd.json', 'libvulkan.so.1'):
                self.assertIn(name, names)
            for name in ('libEGL.so.TOC', 'libVkICD_mock_icd.so', 'libVkLayer_khronos_validation.so', 'chrome.debug', 'args.gn', 'obj', 'chrome_sandbox', 'manifest.json'):
                self.assertNotIn(name, names)
            copied = pathlib.Path(scratch) / 'copy'
            runtime.copy(out, copied)
            self.assertEqual(sorted(path.name for path in copied.iterdir()), sorted(names))
            self.assertEqual([path.name for path in (copied / 'locales').iterdir()], ['en-US.pak'])
            (out / 'chrome_sandbox').write_bytes(b'sandbox')
            (out / 'manifest.json').write_text('{}')
            self.assertIn('chrome_sandbox', runtime.select(out))
            self.assertIn('manifest.json', runtime.select(out))
            self.assertNotIn(out / 'chrome_sandbox', runtime.strippable(out))

    def test_missing_required_file_fails(self):
        with tempfile.TemporaryDirectory() as scratch:
            out = fake_runtime(pathlib.Path(scratch) / 'out')
            (out / 'resources.pak').unlink()
            with self.assertRaisesRegex(ValueError, 'resources.pak'):
                runtime.select(out)
            with self.assertRaisesRegex(ValueError, 'resources.pak'):
                runtime.copy(out, pathlib.Path(scratch) / 'copy')
            app_lib = pathlib.Path(scratch) / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            with self.assertRaisesRegex(ValueError, 'resources.pak'):
                packaging.package(out, app_lib, pathlib.Path(scratch) / 'a.tar.xz')
            (out / 'resources.pak').write_bytes(b'runtime')
            (out / 'chrome').chmod(0o644)
            with self.assertRaisesRegex(ValueError, 'executable'):
                runtime.select(out)

    def test_package_accepts_a_fetched_engine_dir(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            engine = fake_runtime(root / 'engine', junk=False)
            (engine / 'manifest.json').write_text('{"format": 1}')
            (engine / '.complete').write_text('x\n')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            archive = packaging.package(engine, app_lib, root / 'ardia.tar.xz')
            with tarfile.open(archive) as packed:
                names = packed.getnames()
            self.assertIn('ardia/lib/ardia/manifest.json', names)
            self.assertIn('ardia/lib/ardia/ardia', names)
            self.assertIn('ardia/lib/ardia/libardia_app.so', names)
            self.assertIn('ardia/lib/ardia/locales/en-US.pak', names)
            self.assertNotIn('ardia/lib/ardia/.complete', names)
            self.assertFalse([name for name in names if name.endswith(('.TOC', '.info'))])


class CpuTests(unittest.TestCase):
    def elf(self, path, machine, little=True):
        order = 'little' if little else 'big'
        path.write_bytes(b'\x7fELF' + bytes([2, 1 if little else 2, 1]) + bytes(9) + (3).to_bytes(2, order) + machine.to_bytes(2, order) + bytes(44))
        return path

    def test_each_cpu_has_its_own_names_and_table(self):
        key = 'a' * 40
        self.assertEqual(runtime.archive_name(key), 'ArdiaCore-aaaaaaaaaaaa-linux-x64.tar.xz')
        self.assertEqual(runtime.archive_name(key, 'arm64'), 'ArdiaCore-aaaaaaaaaaaa-linux-arm64.tar.xz')
        self.assertEqual(runtime.symbols_name(key, 'arm64'), 'ArdiaCore-aaaaaaaaaaaa-linux-arm64-symbols.tar.xz')
        self.assertEqual((runtime.archive_root(), runtime.symbols_root()), (runtime.ARCHIVE_ROOT, runtime.SYMBOLS_ROOT))
        self.assertEqual((runtime.archive_root('arm64'), runtime.symbols_root('arm64')), ('ardiacore-linux-arm64', 'ardiacore-linux-arm64-symbols'))
        self.assertEqual(publisher.TABLES['x64'].name, 'prebuilt-engines-linux.tsv')
        self.assertEqual(publisher.TABLES['arm64'].name, 'prebuilt-engines-linux-arm64.tsv')
        self.assertEqual(set(publisher.TABLES), set(runtime.ELF_MACHINES))
        for table in publisher.TABLES.values():
            self.assertTrue(table.is_file(), table)

    def test_elf_machines_are_read_from_the_header(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            self.assertEqual(runtime.elf_machine(self.elf(root / 'x', 62)), 62)
            self.assertEqual(runtime.elf_machine(self.elf(root / 'a', 183)), 183)
            self.assertEqual(runtime.elf_machine(self.elf(root / 'b', 183, little=False)), 183)
            (root / 'text').write_bytes(b'#!/bin/sh\n')
            self.assertIsNone(runtime.elf_machine(root / 'text'))
            (root / 'short').write_bytes(b'\x7fELF')
            self.assertIsNone(runtime.elf_machine(root / 'short'))
            engine = root / 'engine'
            engine.mkdir()
            self.elf(engine / 'chrome', 62)
            self.elf(engine / 'libEGL.so', 183)
            with self.assertRaisesRegex(publisher.PublishError, 'chrome not built for arm64'):
                publisher.check_machines(engine, 'arm64')
            with self.assertRaisesRegex(publisher.PublishError, 'libEGL.so not built for x64'):
                publisher.check_machines(engine, 'x64')
            self.elf(engine / 'chrome', 183)
            publisher.check_machines(engine, 'arm64')

    def test_every_packed_elf_is_checked_including_the_sandbox_that_is_never_stripped(self):
        with tempfile.TemporaryDirectory() as scratch:
            engine = pathlib.Path(scratch) / 'engine'
            engine.mkdir()
            self.elf(engine / 'chrome', 183)
            self.elf(engine / 'libEGL.so', 183)
            self.elf(engine / 'chrome_sandbox', 62)
            (engine / 'locales').mkdir()
            (engine / 'locales/en-US.pak').write_bytes(b'locale')
            self.assertNotIn(engine / 'chrome_sandbox', runtime.strippable(engine))
            self.assertIn(engine / 'chrome_sandbox', runtime.elf_files(engine))
            with self.assertRaisesRegex(publisher.PublishError, r'^chrome_sandbox not built for arm64'):
                publisher.check_machines(engine, 'arm64')
            self.elf(engine / 'chrome_sandbox', 183)
            self.elf(engine / 'locales/stray.so', 62)
            with self.assertRaisesRegex(publisher.PublishError, r'^locales/stray.so not built for arm64'):
                publisher.check_machines(engine, 'arm64')
            (engine / 'locales/stray.so').unlink()
            publisher.check_machines(engine, 'arm64')

    def test_the_target_cpu_comes_from_args_gn_and_picks_the_binutils(self):
        self.assertEqual(publisher.target_cpu('is_debug=false\ntarget_cpu="arm64"\n', 'x86_64'), 'arm64')
        self.assertEqual(publisher.target_cpu('target_cpu = "x64"\n', 'aarch64'), 'x64')
        self.assertEqual(publisher.target_cpu('target_os="linux"\n', 'x86_64'), 'x64')
        self.assertEqual(publisher.target_cpu('target_os="linux"\n', 'aarch64'), 'arm64')
        self.assertEqual(publisher.target_cpu('v8_target_cpu="arm64"\n', 'x86_64'), 'x64')
        self.assertEqual(publisher.binutils('x64', 'x86_64'), {'strip': 'strip', 'objcopy': 'objcopy'})
        self.assertEqual(publisher.binutils('arm64', 'x86_64'), {'strip': 'aarch64-linux-gnu-strip', 'objcopy': 'aarch64-linux-gnu-objcopy'})
        self.assertEqual(publisher.binutils('arm64', 'aarch64'), {'strip': 'strip', 'objcopy': 'objcopy'})
        self.assertEqual(publisher.binutils('x64', 'aarch64'), {'strip': 'x86_64-linux-gnu-strip', 'objcopy': 'x86_64-linux-gnu-objcopy'})
        with self.assertRaisesRegex(publisher.PublishError, 'binutils-aarch64-linux-gnu'):
            publisher.require_binutils('arm64', {'strip': 'ardia-no-such-strip', 'objcopy': 'ardia-no-such-objcopy'})

    def test_staging_refuses_another_target_cpu_and_names_the_root_by_cpu(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            out = fake_runtime(root / 'src/out/Release_GN_linux_arm64', junk=False)
            (root / 'src/chrome').mkdir(parents=True)
            (root / 'src/chrome/VERSION').write_text('MAJOR=158\nMINOR=0\nBUILD=8127\nPATCH=88\n')
            (out / 'args.gn').write_text('target_cpu="x64"\ntarget_os="linux"\n')
            with self.assertRaisesRegex(publisher.PublishError, 'built for target_cpu x64, not arm64'):
                publisher.stage_from_out(out, root, root / 'refused', 'arm64')
            self.assertFalse((root / 'refused').exists())
            (out / 'args.gn').write_text('target_cpu="arm64"\ntarget_os="linux"\n')
            publisher.stage_from_out(out, root, root / 'stage', 'arm64')
            self.assertTrue((root / 'stage/ardiacore-linux-arm64/chrome').is_file())
            self.assertFalse((root / 'stage/ardiacore-linux-x64').exists())
            self.assertEqual(json.loads((root / 'stage/facts.json').read_text())['chromium_version'], '158.0.8127.88')


class FakeGitHub:
    def __init__(self, tagged=None, creates=True, sibling=None, unreadable=False):
        self.tagged, self.creates, self.sibling, self.unreadable, self.calls = tagged, creates, sibling, unreadable, []

    def __call__(self, *args, check=True):
        self.calls.append(args)
        code, out = 0, ''
        if args[:2] == ('release', 'view'):
            code, out = (0, json.dumps({'assets': []})) if self.tagged else (1, '')
        elif args[:2] == ('release', 'create'):
            if self.creates:
                self.tagged = args[args.index('--target') + 1]
            else:
                code, self.tagged = 1, self.sibling
        elif args[0] == 'api':
            code, out = (1, '') if self.unreadable else (0, self.tagged + '\n')
        elif args[:2] != ('release', 'upload'):
            raise AssertionError(args)
        if check and code != 0:
            raise publisher.PublishError(f'gh {args} failed')
        return subprocess.CompletedProcess(args, code, out, '')

    def named(self, verb):
        return [call for call in self.calls if call[:2] == ('release', verb)]


class UploadTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.scratch.name)
        self.fixture = Fixture(self.root)
        self.first = self.fixture.git('rev-parse', 'HEAD')
        self.old_key = self.fixture.key()
        self.key = self.fixture.commit_engine('two')
        self.built = self.fixture.git('rev-parse', 'HEAD')
        self.fixture.commit_other('main moved on')
        self.moved = self.fixture.git('rev-parse', 'HEAD')
        self.table = self.fixture.repo / 'packages/ardiacore/prebuilt-engines-linux-arm64.tsv'
        archive, checksum = self.root / 'a.tar.xz', self.root / 'a.tar.xz.sha256'
        archive.write_bytes(b'archive')
        checksum.write_text(f'{"c" * 64}  a.tar.xz\n')
        self.pairs = [(archive, checksum)]
        self.row = f'{self.key}\tengine-{self.key[:12]}\t{"c" * 64}'
        for patch in (mock.patch.object(publisher, 'CHECKOUT', self.fixture.repo), mock.patch.dict(publisher.TABLES, {'arm64': self.table})):
            patch.start()
            self.addCleanup(patch.stop)

    def tearDown(self):
        self.scratch.cleanup()

    def upload(self, github, source_commit=None):
        with mock.patch.object(publisher, 'gh', github):
            publisher.upload('o/r', self.key, source_commit or self.built, self.pairs, self.row, 'arm64')

    def refused(self, github, pattern, source_commit=None):
        with self.assertRaisesRegex(publisher.PublishError, pattern):
            if source_commit is False:
                with mock.patch.object(publisher, 'gh', github):
                    publisher.upload('o/r', self.key, None, self.pairs, self.row, 'arm64')
            else:
                self.upload(github, source_commit)
        self.assertEqual(github.named('upload'), [])
        self.assertFalse(self.table.exists())

    def test_a_new_release_is_tagged_at_the_commit_that_built_the_engine(self):
        github = FakeGitHub()
        self.upload(github)
        [create] = github.named('create')
        self.assertEqual(create[create.index('--target') + 1], self.built)
        self.assertEqual(len(github.named('upload')), 1)
        self.assertEqual(self.table.read_text(), self.row + '\n')

    def test_an_existing_tag_on_a_commit_of_the_same_key_takes_the_upload(self):
        github = FakeGitHub(tagged=self.moved)
        self.upload(github)
        self.assertEqual(github.named('create'), [])
        self.assertEqual(len(github.named('upload')), 1)

    def test_a_sibling_that_won_the_race_with_another_key_stops_the_upload(self):
        self.refused(FakeGitHub(tagged=self.first), f'points at {self.first[:12]}, whose engine key is {self.old_key[:12]}, not {self.key[:12]}')
        github = FakeGitHub(creates=False, sibling=self.first)
        self.refused(github, 'refusing to upload into it')
        self.assertEqual(len(github.named('create')), 1)

    def test_an_unknown_tag_commit_or_an_unrecorded_source_stops_the_upload(self):
        self.refused(FakeGitHub(tagged='d' * 40), 'is not a commit on main')
        self.refused(FakeGitHub(tagged=self.built, unreadable=True), 'could not read the commit')
        github = FakeGitHub()
        self.refused(github, 'no recorded source commit', source_commit=False)
        self.assertEqual(github.named('create'), [])


@unittest.skipUnless(sys.platform.startswith('linux') and shutil.which('flock') and has_build_id(ELF), 'Linux with flock, strip, readelf and an ELF with a build id')
class PublisherTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.scratch.name)
        self.fixture = Fixture(self.root)
        src = self.root / 'chromium/src'
        self.cpu = publisher.host_cpu()
        self.engine = runtime.archive_root(self.cpu)
        self.symbols = runtime.symbols_root(self.cpu)
        self.out = fake_runtime(src / f'out/Release_GN_linux_{self.cpu}', elf=True)
        (self.out / 'args.gn').write_text('target_os="linux"\n')
        (src / 'chrome').mkdir()
        (src / 'chrome/VERSION').write_text('MAJOR=156\nMINOR=0\nBUILD=8078\nPATCH=47\n')

    def tearDown(self):
        self.scratch.cleanup()

    def publish(self, source, dest, *extra):
        return run([self.fixture.repo / 'scripts/linux/publish-engine.sh', '--out', self.out, '--source', source, '--dest', dest, '--cpu', self.cpu, *extra], env=self.fixture.env)

    def snapshot(self, directory):
        return {str(path.relative_to(directory)): (path.stat().st_mtime_ns, hashlib.sha256(path.read_bytes()).hexdigest())
                for path in directory.rglob('*') if path.is_file()}

    def test_dry_run_from_a_checkout_packs_the_allowlist_with_a_manifest(self):
        before = self.snapshot(self.out)
        dest = self.root / 'dest'
        result = self.publish(self.fixture.repo, dest)
        self.assertEqual(result.returncode, 0, result.stderr)
        key, head = self.fixture.key(), self.fixture.git('rev-parse', 'HEAD')
        archive = dest / runtime.archive_name(key, self.cpu)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.assertEqual(result.stdout.splitlines(), [str(archive), f'{key}\tengine-{key[:12]}\t{digest}'])
        self.assertEqual((dest / (archive.name + '.sha256')).read_text(), f'{digest}  {archive.name}\n')
        self.assertEqual(self.snapshot(self.out), before)
        self.assertTrue((self.root / 'locks/ac-chromium.lockf').exists())
        self.assertFalse((self.root / 'locks/ac-chromium.holder').exists())
        self.assertEqual((self.fixture.repo / 'packages/ardiacore/prebuilt-engines-linux.tsv').read_text(), '')
        with tarfile.open(archive) as packed:
            names = packed.getnames()
            self.assertTrue(all(name == self.engine or name.startswith(f'{self.engine}/') for name in names), names)
            top = sorted(name.split('/')[1] for name in names if name.count('/') == 1)
            self.assertEqual(top, sorted(runtime.select(self.out) + ['manifest.json']))
            self.assertNotIn(f'{self.engine}/locales/en-US.pak.info', names)
            manifest = json.load(packed.extractfile(f'{self.engine}/manifest.json'))
            chrome = packed.extractfile(f'{self.engine}/chrome').read()
            self.assertTrue(packed.getmember(f'{self.engine}/chrome').mode & 0o111)
            self.assertEqual({member.uid for member in packed.getmembers()}, {0})
        self.assertEqual(manifest['format'], 2)
        self.assertEqual(manifest['engine_key'], key)
        self.assertEqual(manifest['source_commit'], head)
        self.assertEqual((manifest['target_os'], manifest['target_cpu']), ('linux', self.cpu))
        self.assertEqual(manifest['chromium_version'], '156.0.8078.47')
        self.assertEqual(manifest['args_gn_sha256'], hashlib.sha256(b'target_os="linux"\n').hexdigest())
        self.assertEqual(manifest['chrome_sha256'], hashlib.sha256(chrome).hexdigest())
        self.assertRegex(manifest['chrome_build_id'], r'^[0-9a-f]{16,}$')
        self.assertRegex(manifest['built_at'], r'^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$')
        self.assertRegex(manifest['packaged_at'], r'^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$')
        again = self.publish(self.fixture.repo, dest)
        self.assertNotEqual(again.returncode, 0)
        self.assertIn('refusing to overwrite', again.stderr)

    def test_the_symbols_of_every_stripped_file_are_kept_by_build_id_beside_the_engine(self):
        compiler = shutil.which('cc')
        if compiler:
            source = self.root / 'probe.c'
            source.write_text('int ardia_symbol_probe(int value) { return value + 1; }\nint main(int argc, char **argv) { return ardia_symbol_probe(argc) - argc - 1; }\n')
            subprocess.run([compiler, '-O0', '-Wl,--build-id', '-o', str(self.out / 'chrome'), str(source)], check=True)
        dest = self.root / 'dest'
        result = self.publish(self.fixture.repo, dest)
        self.assertEqual(result.returncode, 0, result.stderr)
        key = self.fixture.key()
        symbols = dest / runtime.symbols_name(key, self.cpu)
        digest = hashlib.sha256(symbols.read_bytes()).hexdigest()
        self.assertEqual((dest / (symbols.name + '.sha256')).read_text(), f'{digest}  {symbols.name}\n')
        with tarfile.open(dest / runtime.archive_name(key, self.cpu)) as packed:
            build_id = json.load(packed.extractfile(f'{self.engine}/manifest.json'))['chrome_build_id']
        with tarfile.open(symbols) as packed:
            names = packed.getnames()
            self.assertTrue(all(name == self.symbols or name.startswith(f'{self.symbols}/') for name in names), names)
            listed = json.load(packed.extractfile(f'{self.symbols}/symbols.json'))
            self.assertEqual({entry['file'] for entry in listed}, {path.name for path in runtime.strippable(self.out)})
            self.assertIn({'file': 'chrome', 'build_id': build_id}, listed)
            debug = packed.extractfile(f'{self.symbols}/.build-id/{build_id[:2]}/{build_id[2:]}.debug').read()
            self.assertEqual(debug[:4], b'\x7fELF')
            self.assertEqual({member.uid for member in packed.getmembers()}, {0})
        if compiler:
            self.assertIn(b'ardia_symbol_probe', debug)
            with tarfile.open(dest / runtime.archive_name(key, self.cpu)) as packed:
                self.assertNotIn(b'ardia_symbol_probe', packed.extractfile(f'{self.engine}/chrome').read())
        if compiler and shutil.which('addr2line') and shutil.which('nm'):
            symbols_table = subprocess.run(['nm', str(self.out / 'chrome')], capture_output=True, text=True, check=True).stdout
            address = lambda name: int(next(line.split()[0] for line in symbols_table.splitlines() if line.endswith(f' {name}')), 16)
            probe, entry = address('ardia_symbol_probe'), address('main')
            named = run([sys.executable, LINUX / 'symbolize.py', '--symbols', symbols, '--build-id', build_id, hex(entry), hex(probe + 1), hex(entry)])
            self.assertEqual(named.returncode, 0, named.stderr)
            lines = [line.split('\t') for line in named.stdout.splitlines()]
            self.assertEqual(lines[:2], [[hex(entry), 'main'], [hex(probe + 1), 'ardia_symbol_probe']])
            self.assertNotEqual(lines[2][1], 'main')
            missing = run([sys.executable, LINUX / 'symbolize.py', '--symbols', symbols, '--build-id', 'ab' * 20, '0x10'])
            self.assertEqual(missing.returncode, 1)
            self.assertIn('has no symbols for build ID', missing.stderr)

    def test_an_arm64_publish_refuses_an_x64_build_and_writes_nothing(self):
        tools = self.root / 'cross-bin'
        tools.mkdir()
        for tool in ('strip', 'objcopy'):
            for prefix in ('aarch64-linux-gnu-', 'x86_64-linux-gnu-'):
                (tools / f'{prefix}{tool}').symlink_to(shutil.which(tool))
        env = dict(self.fixture.env, PATH=f'{tools}:{self.fixture.env["PATH"]}')
        publish = lambda dest: run([self.fixture.repo / 'scripts/linux/publish-engine.sh', '--out', self.out, '--source', self.fixture.repo,
                                    '--dest', dest, '--cpu', 'arm64'], env=env)
        (self.out / 'args.gn').write_text('target_cpu="x64"\ntarget_os="linux"\n')
        result = publish(self.root / 'dest-args')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('built for target_cpu x64, not arm64', result.stderr)
        x64_elf = elf_fixture.elf_needing('GLIBC_2.34')
        (self.out / 'chrome').write_bytes(x64_elf)
        (self.out / 'chrome').chmod(0o755)
        (self.out / 'libEGL.so').write_bytes(x64_elf)
        (self.out / 'args.gn').write_text('target_cpu="arm64"\ntarget_os="linux"\n')
        result = publish(self.root / 'dest-elf')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('not built for arm64', result.stderr)
        for dest in ('dest-args', 'dest-elf'):
            self.assertFalse((self.root / dest).exists() and any((self.root / dest).iterdir()), dest)
        self.assertFalse((self.fixture.repo / 'packages/ardiacore/prebuilt-engines-linux-arm64.tsv').exists())
        self.assertEqual((self.fixture.repo / 'packages/ardiacore/prebuilt-engines-linux.tsv').read_text(), '')

    def test_dirty_checkout_is_refused(self):
        for index, relative in enumerate(('engine/version.txt', 'apps/browser/assets/offline-game-pipeline/version.txt')):
            with self.subTest(path=relative):
                self.fixture.git('checkout', '-q', '--', '.')
                (self.fixture.repo / relative).write_text('dirty\n')
                dest = self.root / f'dest{index}'
                result = self.publish(self.fixture.repo, dest)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('uncommitted', result.stderr)
                self.assertFalse(dest.exists() and any(dest.iterdir()))

    def test_plain_copy_uses_its_contents_key_and_checks_the_commit_file(self):
        first = self.fixture.git('rev-parse', 'HEAD')
        self.fixture.commit_engine('two')
        copy = self.root / 'builder/repo'
        shutil.copytree(self.fixture.repo, copy, ignore=shutil.ignore_patterns('.git'))
        (copy / 'engine/ignored.log').write_text('ignored')
        for checkout in (copy, self.fixture.repo):
            (checkout / 'engine/.gitignore').write_text('*.log\n')
        self.fixture.git('add', '-A')
        self.fixture.git('commit', '-q', '-m', 'ignore logs')
        key = self.fixture.key()
        head = self.fixture.git('rev-parse', 'HEAD')
        marker = self.root / 'builder/repo.commit'
        cases = [(head, head, ''), (first, None, 'source_commit is null'), ('0' * 40, None, 'source_commit is null')]
        for index, (commit, expected, warning) in enumerate(cases):
            marker.write_text(commit + '\n')
            result = self.publish(copy, self.root / f'dest{index}')
            self.assertEqual(result.returncode, 0, result.stderr)
            with tarfile.open(result.stdout.splitlines()[0]) as packed:
                manifest = json.load(packed.extractfile(f'{self.engine}/manifest.json'))
            self.assertEqual(manifest['engine_key'], key)
            self.assertEqual(manifest['source_commit'], expected)
            self.assertIn(warning, result.stderr)
        (copy / 'engine/version.txt').write_text('changed\n')
        marker.write_text(head + '\n')
        result = self.publish(copy, self.root / 'dest-changed')
        self.assertEqual(result.returncode, 0, result.stderr)
        with tarfile.open(result.stdout.splitlines()[0]) as packed:
            manifest = json.load(packed.extractfile(f'{self.engine}/manifest.json'))
        self.assertNotEqual(manifest['engine_key'], key)
        self.assertIsNone(manifest['source_commit'])
        (copy / 'engine/version.txt').write_text('two\n')
        (copy / 'apps/browser/assets/offline-game/version.txt').write_text('changed\n')
        result = self.publish(copy, self.root / 'dest-game')
        self.assertEqual(result.returncode, 0, result.stderr)
        with tarfile.open(result.stdout.splitlines()[0]) as packed:
            manifest = json.load(packed.extractfile(f'{self.engine}/manifest.json'))
        self.assertNotEqual(manifest['engine_key'], key)
        self.assertIsNone(manifest['source_commit'])
        self.assertEqual(manifest['engine_key'], self.fixture.commit_game('changed'))

    def test_help_and_missing_outputs(self):
        usage = run([self.fixture.repo / 'scripts/linux/publish-engine.sh', '--help'], env=self.fixture.env)
        self.assertEqual(usage.returncode, 0)
        self.assertIn('--upload', usage.stdout)
        (self.out / 'icudtl.dat').unlink()
        result = self.publish(self.fixture.repo, self.root / 'dest')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('icudtl.dat', result.stderr)


@unittest.skipUnless(sys.platform.startswith('linux') and shutil.which('sha256sum') and shutil.which('curl'), 'Linux with sha256sum and curl')
class FetcherTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.scratch.name)
        self.fixture = Fixture(self.root)
        self.assets = ArchiveMaker(self.root)
        self.env = dict(self.fixture.env, ARDIACORE_PREBUILT_ASSETS=self.assets.assets.as_uri(),
                        ARDIACORE_PREBUILT_LINUX_TABLE=str(self.assets.table), ARDIACORE_PREBUILT_TABLE_URL='none')

    def tearDown(self):
        self.scratch.cleanup()

    def fetch(self, *args, script='scripts/linux/fetch-engine.sh'):
        return run([self.fixture.repo / script, *args], env=self.env)

    def assert_fetched(self, result, key):
        self.assertEqual(result.returncode, 0, result.stderr)
        engine = self.fixture.store / key[:12]
        self.assertEqual(result.stdout, f'{engine}\n')
        self.assertTrue((engine / '.complete').is_file())
        self.assertEqual(json.loads((engine / 'manifest.json').read_text())['engine_key'], key)
        self.assertTrue(os.access(engine / 'chrome', os.X_OK))
        return engine

    def assert_rejected(self, result, key, message):
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(message, result.stderr)
        self.assertEqual(result.stdout, '')
        self.assertFalse((self.fixture.store / key[:12]).exists())
        self.assertEqual(list(self.fixture.store.glob('.tmp-*')), [])

    def test_exact_hit_and_cache_reuse_without_network(self):
        key = self.fixture.key()
        archive = self.assets.publish(key)
        engine = self.assert_fetched(self.fetch(), key)
        archive.unlink()
        again = self.fetch()
        self.assert_fetched(again, key)
        self.assertIn('cached', again.stderr)
        self.assertEqual(sorted(path.name for path in self.fixture.store.iterdir()), ['.lock', key[:12]])
        self.assertEqual((engine / '.complete').read_text().split('\n')[0], self.assets.table.read_text().split()[2])

    def test_a_row_built_under_another_key_fetches_that_archive_for_this_key(self):
        older = self.fixture.key()
        key = self.fixture.commit_engine('two')
        self.assets.publish(older, row_key=key)
        result = self.fetch()
        self.assertEqual(result.returncode, 0, result.stderr)
        engine = self.fixture.store / key[:12]
        self.assertEqual(result.stdout, f'{engine}\n')
        self.assertEqual(json.loads((engine / 'manifest.json').read_text())['engine_key'], older)
        again = self.fetch()
        self.assertEqual(again.stdout, f'{engine}\n')
        self.assertIn('cached', again.stderr)
        self.assertEqual((self.fixture.repo / 'packages/ardiacore/prebuilt-engines-linux.tsv').read_text(), '')
        serves = run([sys.executable, '-I', self.fixture.repo / 'scripts/linux/runtime_files.py', 'serves', '--engine', engine, '--key', key])
        self.assertEqual(serves.returncode, 0, serves.stderr)
        other = run([sys.executable, '-I', self.fixture.repo / 'scripts/linux/runtime_files.py', 'serves', '--engine', engine, '--key', older])
        self.assertEqual(other.returncode, 0, other.stderr)

    def test_a_cached_engine_fetched_through_a_carried_over_row_needs_no_table_again(self):
        older = self.fixture.key()
        key = self.fixture.commit_engine('two')
        self.assets.publish(older, row_key=key)
        engine = self.fixture.store / key[:12]
        self.assertEqual(self.fetch().stdout, f'{engine}\n')
        self.assets.table.unlink()
        for directory in self.assets.assets.iterdir():
            shutil.rmtree(directory)
        offline = self.fetch()
        self.assertEqual(offline.returncode, 0, offline.stderr)
        self.assertEqual(offline.stdout, f'{engine}\n')
        self.assertIn('cached', offline.stderr)
        (engine / '.complete').write_text((engine / '.complete').read_text().replace(key, 'f' * 40))
        tampered = self.fetch()
        self.assertNotEqual(tampered.returncode, 0)
        self.assertEqual(tampered.stdout, '')

    def test_exact_miss_names_the_key_to_build(self):
        older = self.fixture.key()
        result = self.fetch()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(older[:12], result.stderr)
        self.assertIn('publish-engine.sh --upload', result.stderr)
        self.assets.publish(older)
        key = self.fixture.commit_engine('two')
        result = self.fetch()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f'engine key {key[:12]}', result.stderr)
        self.assertIn("build this commit's engine", result.stderr)
        self.assertIn(f'--nearest to use {older[:12]}', result.stderr)
        self.assertEqual(result.stdout, '')

    def test_nearest_uses_the_key_before_the_last_engine_change(self):
        tests = self.fixture.repo / 'engine/demo/tests'
        tests.mkdir(parents=True)
        (tests / 'fixture').write_text('test')
        before = self.fixture.commit_engine('two')
        self.assets.publish(before)
        (self.fixture.repo / 'engine/engine-key.test-paths').write_text('engine/*/tests/**\n')
        self.fixture.commit_other('exclude tests')
        self.assert_fetched(self.fetch('--nearest'), before)
        previous = self.fixture.key()
        self.assets.publish(previous)
        self.fixture.commit_engine('three')
        self.assert_fetched(self.fetch('--nearest'), previous)

    def test_nearest_selects_the_closest_published_engine_with_a_warning(self):
        oldest = self.fixture.key()
        self.assets.publish(oldest)
        older = self.fixture.commit_engine('two')
        self.assets.publish(older)
        self.fixture.commit_engine('three')
        key = self.fixture.commit_engine('four')
        self.fixture.commit_other('docs only')
        result = self.fetch('--nearest')
        self.assert_fetched(result, older)
        self.assertIn(f'no prebuilt Linux engine for engine key {key[:12]}; using {older[:12]}, 2 engine commits older', result.stderr)
        mac = self.fetch('--arch', 'linux-x86_64', '--nearest', script=MAC_FETCH)
        self.assert_fetched(mac, older)

    def test_the_offline_game_is_part_of_the_key(self):
        engine_only = self.fixture.key()
        self.assets.publish(engine_only)
        key = self.fixture.commit_game('two')
        self.assertNotEqual(key, engine_only)
        exact = self.fetch()
        self.assertNotEqual(exact.returncode, 0)
        self.assertIn(f'engine key {key[:12]}', exact.stderr)
        nearest = self.fetch('--nearest')
        self.assert_fetched(nearest, engine_only)
        self.assertIn(f'using {engine_only[:12]}, 1 engine commits older', nearest.stderr)
        self.assets.publish(key)
        self.assert_fetched(self.fetch(), key)
        (self.fixture.repo / 'apps/browser/assets/offline-game/version.txt').write_text('dirty\n')
        dirty = self.fetch()
        self.assertNotEqual(dirty.returncode, 0)
        self.assertIn('apps/browser/assets/offline-game', dirty.stderr)
        self.assertIn('uncommitted', dirty.stderr)

    def test_checksum_mismatch_is_rejected_before_unpacking(self):
        key = self.fixture.key()
        self.assets.publish(key, sha='0' * 64)
        self.assert_rejected(self.fetch(), key, 'SHA-256')

    def test_unsafe_members_are_rejected(self):
        root = runtime.ARCHIVE_ROOT
        cases = [
            {'name': '../escape', 'data': b'x'},
            {'name': f'{root}/../../escape', 'data': b'x'},
            {'name': '/tmp/absolute-escape', 'data': b'x'},
            {'name': 'other/file', 'data': b'x'},
            {'name': f'{root}/link', 'kind': tarfile.SYMTYPE, 'link': '/etc/passwd'},
            {'name': f'{root}/locales/link', 'kind': tarfile.SYMTYPE, 'link': '../../outside'},
            {'name': f'{root}/hard', 'kind': tarfile.LNKTYPE, 'link': 'outside/file'},
            {'name': f'{root}/device', 'kind': tarfile.CHRTYPE},
            {'name': f'{root}/fifo', 'kind': tarfile.FIFOTYPE},
        ]
        for index, member in enumerate(cases):
            with self.subTest(member=member['name']):
                key = self.fixture.commit_engine(f'unsafe {index}')
                self.assets.publish(key, members=[member])
                self.assert_rejected(self.fetch(), key, 'isn\'t a valid Linux engine')
                self.assertFalse((self.root / 'escape').exists())
                self.assertFalse(pathlib.Path('/tmp/absolute-escape').exists())

    def test_inside_links_are_allowed(self):
        key = self.fixture.key()
        self.assets.publish(key, members=[{'name': f'{runtime.ARCHIVE_ROOT}/locales/default.pak', 'kind': tarfile.SYMTYPE, 'link': 'en-US.pak'}])
        engine = self.assert_fetched(self.fetch(), key)
        self.assertEqual((engine / 'locales/default.pak').read_bytes(), b'locale')

    def test_manifest_and_required_files_are_checked(self):
        cases = [({'manifest': self.assets.manifest('f' * 40)}, 'engine_key'), ({'skip': ('resources.pak',)}, 'resources.pak')]
        for index, (options, message) in enumerate(cases):
            with self.subTest(message=message):
                key = self.fixture.commit_engine(f'manifest {index}')
                self.assets.publish(key, **options)
                self.assert_rejected(self.fetch(), key, message)
        key = self.fixture.commit_engine('wrong target')
        self.assets.publish(key, manifest=self.assets.manifest(key, target_cpu='arm64'))
        self.assert_rejected(self.fetch(), key, 'target_cpu')

    def test_dirty_engine_is_refused_and_old_engines_are_pruned(self):
        keys = [self.fixture.key()]
        commits = [self.fixture.git('rev-parse', 'HEAD')]
        for name in ('two', 'three'):
            keys.append(self.fixture.commit_engine(name))
            commits.append(self.fixture.git('rev-parse', 'HEAD'))
        for key in keys:
            self.assets.publish(key)
        for commit, key in zip(commits, keys):
            self.fixture.git('checkout', '-q', commit)
            self.assert_fetched(self.fetch(), key)
        kept = sorted(path.name for path in self.fixture.store.iterdir() if path.is_dir())
        self.assertEqual(kept, sorted(key[:12] for key in keys[1:]))
        (self.fixture.repo / 'engine/version.txt').write_text('dirty\n')
        result = self.fetch()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('uncommitted', result.stderr)

    def test_usage(self):
        self.assertEqual(self.fetch('--help').returncode, 0)
        self.assertNotEqual(self.fetch('--bogus').returncode, 0)
        self.assertNotEqual(self.fetch('--nearest', 'extra').returncode, 0)
        self.assertNotEqual(self.fetch('--cpu', 'riscv64').returncode, 0)
        self.assertNotEqual(self.fetch('--arch', 'linux-arm64', '--cpu', 'x64', script=MAC_FETCH).returncode, 0)

    def test_arm64_engine_can_be_fetched_verified_and_checked_with_serves(self):
        key = self.fixture.key()
        archive = self.assets.publish(key, cpu='arm64')
        self.env.pop('ARDIACORE_PREBUILT_LINUX_TABLE')
        table = self.assets.table.rename(self.fixture.repo / 'packages/ardiacore/prebuilt-engines-linux-arm64.tsv')
        result = self.fetch('--arch', 'linux-arm64', script=MAC_FETCH)
        self.assertEqual(result.returncode, 0, result.stderr)
        engine = pathlib.Path(result.stdout.strip())
        self.assertEqual(engine, self.fixture.repo / 'apps' / 'browser' / 'build-ardiacore' / 'prebuilt-linux-arm64' / key[:12])
        manifest = json.loads((engine / 'manifest.json').read_text())
        self.assertEqual((manifest['engine_key'], manifest['target_cpu']), (key, 'arm64'))
        archive.unlink()
        again = self.fetch('--cpu', 'arm64')
        self.assertEqual(again.stdout, result.stdout)
        self.assertIn('cached', again.stderr)
        self.assertTrue(runtime.serves(engine, key, table, cpu='arm64'))
        self.assertFalse(runtime.serves(engine, key, table, cpu='x64'))


class MacDispatchTests(unittest.TestCase):
    def test_only_the_arch_dispatch_was_added(self):
        current = (REPO / MAC_FETCH).read_text()
        self.assertEqual(current.count(DISPATCH), 1)
        committed = subprocess.run(['git', 'show', f'HEAD:{MAC_FETCH}'], cwd=REPO, capture_output=True, text=True, check=True).stdout
        start = committed.index('if [ "${1:-}" = --arch ]; then')
        end = committed.index('nearest=0 describe=0\n')
        self.assertEqual(current.replace(DISPATCH, ''), committed[:start] + committed[end:])
        self.assertLess(current.index(DISPATCH), current.index('nearest=0 describe=0\n'))

    def test_unknown_arch_fails_and_mac_usage_is_unchanged(self):
        script = REPO / MAC_FETCH
        bogus = run([script, '--arch', 'bogus'])
        self.assertEqual(bogus.returncode, 1)
        self.assertIn('--arch linux-x86_64', bogus.stderr)
        self.assertNotEqual(run([script, '--arch']).returncode, 0)
        mac = run([script, '--bogus'])
        self.assertEqual((mac.returncode, mac.stderr), (1, 'error: usage: fetch-engine.sh [--nearest] [--describe [--offline]]\n'))


if __name__ == '__main__':
    unittest.main()
