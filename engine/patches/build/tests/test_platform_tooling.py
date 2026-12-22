#!/usr/bin/env python3
import argparse
import importlib.util
import gzip
import hashlib
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

BUILD = pathlib.Path(__file__).resolve().parents[1]
REPO = BUILD.parents[2]
sys.path.insert(0, str(BUILD))


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


target = module('target', BUILD / 'target_config.py')
series = module('series', BUILD.parent / 'series.py')
helium = module('helium', BUILD / '03-helium.py')
chromium_pin = module('chromium_pin', BUILD / 'chromium-pin.py')
ARDIA_THEME = REPO / 'engine/chromium/src/chrome/app/theme'
LINUX_LOGOS = {f'chrome/app/theme/chromium/linux/product_logo_{size}.png': ARDIA_THEME / f'chromium/product_logo_{size}.png' for size in (24, 48, 64, 128, 256)}
LINUX_LOGOS.update({f'chrome/app/theme/default_100_percent/chromium/linux/product_logo_{size}.png': ARDIA_THEME / f'default_100_percent/chromium/product_logo_{size}.png' for size in (16, 32)})
packaging = module('packaging', REPO / 'scripts/linux/package.py')
elf_fixture = module('elf_fixture', REPO / 'scripts/linux/elf_fixture.py')
formats = packaging.linux_formats


def bash_shells():
    found = {}
    for candidate in (shutil.which('bash'), '/bin/bash'):
        if candidate and os.path.exists(candidate):
            found.setdefault(os.path.realpath(candidate), candidate)
    return list(found.values())


class RetireSeriesBaseTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = pathlib.Path(scratch.name)
        self.src = self.root / 'src'
        self.base = self.root / 'series-base-linux-x64'

    def checkout(self, version):
        major, minor, build, patch = version.split('.')
        (self.src / 'chrome').mkdir(parents=True, exist_ok=True)
        (self.src / 'chrome/VERSION').write_text(f'MAJOR={major}\nMINOR={minor}\nBUILD={build}\nPATCH={patch}\n')

    def captured(self, path=None):
        path = path or self.base
        path.mkdir(parents=True)
        (path / 'value').write_text('base\n')

    def retire(self, version='157.0.8103.50'):
        result = subprocess.run([str(BUILD / 'retire-series-base.sh'), str(self.src), str(self.base), version], text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_a_base_for_the_synced_version_stays(self):
        self.checkout('157.0.8103.50')
        self.captured()
        self.assertEqual(self.retire(), '')
        self.assertEqual((self.base / 'value').read_text(), 'base\n')

    def test_a_version_move_sets_the_base_aside_under_the_old_version(self):
        self.checkout('156.0.8078.79')
        self.captured()
        self.assertIn('156.0.8078.79', self.retire())
        self.assertFalse(self.base.exists())
        self.assertEqual((self.root / 'series-base-linux-x64.156.0.8078.79/value').read_text(), 'base\n')

    def test_a_taken_name_gets_a_number_and_no_checkout_reads_as_unknown(self):
        self.captured(self.root / 'series-base-linux-x64.unknown')
        self.captured()
        self.retire()
        self.assertFalse(self.base.exists())
        self.assertTrue((self.root / 'series-base-linux-x64.unknown.1/value').is_file())

    def test_no_base_is_a_no_op(self):
        self.checkout('156.0.8078.79')
        self.assertEqual(self.retire(), '')
        self.assertEqual(sorted(p.name for p in self.root.iterdir()), ['src'])

    def test_usage_and_sync_wiring(self):
        self.assertIn('retire-series-base.sh SRC BASE VERSION', subprocess.run([str(BUILD / 'retire-series-base.sh'), '--help'], text=True, capture_output=True, check=True).stdout)
        self.assertEqual(subprocess.run([str(BUILD / 'retire-series-base.sh')], capture_output=True).returncode, 64)
        sync = (BUILD / '01-sync.sh').read_text()
        self.assertLess(sync.index('retire-series-base.sh'), sync.index('gclient sync'))
        self.assertLess(sync.index('retire-series-base.sh'), sync.index('git -C src fetch'))

class ChromiumPinTests(unittest.TestCase):
    def test_pins_hold_a_full_commit(self):
        self.assertRegex(chromium_pin.pinned_commit(), r'^[0-9a-f]{40}$')

    def test_a_pin_without_a_commit_stops(self):
        with tempfile.TemporaryDirectory() as tmp:
            pins = pathlib.Path(tmp, 'helium-pins.ini')
            pins.write_text('[chromium]\nversion = 1.2.3.4\ncommit = 0312\n')
            with self.assertRaises(SystemExit):
                chromium_pin.pinned_commit(pins)

    def test_the_peeled_commit_wins_for_an_annotated_tag(self):
        direct, peeled = 'a' * 40, 'b' * 40
        self.assertEqual(chromium_pin.tagged_commit(f'{direct}\trefs/tags/1.2.3.4\n{peeled}\trefs/tags/1.2.3.4^{{}}\n'), peeled)
        self.assertEqual(chromium_pin.tagged_commit(f'{direct}\trefs/tags/1.2.3.4\n'), direct)
        self.assertEqual(chromium_pin.tagged_commit(''), '')

    def test_sync_checks_the_tag_before_and_the_checkout_after(self):
        sync = (BUILD / '01-sync.sh').read_text()
        self.assertLess(sync.index('chromium-pin.py" tagged'), sync.index('gclient sync'))
        self.assertLess(sync.index('gclient sync'), sync.index('git -C src rev-parse HEAD'))
        self.assertLess(sync.index('git -C src rev-parse HEAD'), sync.index('gclient runhooks'))


class TargetTests(unittest.TestCase):
    def test_mac_defaults(self):
        config = target.configuration('mac', env={})
        self.assertEqual((config['AC_TARGET_CPU'], config['GN_OUT_CONFIGS'], config['AC_CHROMIUM_TARGET']), ('arm64', 'Release_GN_arm64', 'chrome_framework'))

    def test_linux_architectures_and_reject_traversal(self):
        for cpu in ('x64', 'arm64'):
            config = target.configuration('linux', cpu, {})
            self.assertEqual(config['GN_OUT_CONFIGS'], f'Release_GN_linux_{cpu}')
            self.assertEqual(config['AC_CHROMIUM_TARGET'], 'chrome chrome_sandbox')
        for value in ('../Release', 'a/b', '..', '/tmp/out', 'out;touch'):
            with self.assertRaises(ValueError):
                target.configuration('linux', 'x64', {'GN_OUT_CONFIGS': value})

    def test_shell_flags(self):
        for platform in ('mac', 'linux'):
            result = subprocess.run(['bash', '-c', 'source "$1/env.sh"; source "$1/gn_defines.sh"; printf "%s\\n" "${_gn_args[@]}"', 'bash', str(BUILD)], env=dict(os.environ, AC_TARGET_OS=platform, AC_TARGET_CPU='x64'), text=True, capture_output=True, check=True)
            self.assertIn('target_cpu="x64"', result.stdout)
            self.assertIn(f'target_os="{platform}"', result.stdout)
            self.assertIn('enable_cdm_host_verification=' + ('false' if platform == 'linux' else 'true'), result.stdout)
            for flag in ('enable_cdm_storage_id', 'enable_rlz'):
                assignments = [line for line in result.stdout.splitlines() if line.startswith(flag + '=')]
                self.assertEqual(assignments, [flag + '=' + ('false' if platform == 'linux' else 'true')])
            self.assertIn('enable_widevine=true', result.stdout)
            self.assertIn('proprietary_codecs=true', result.stdout)
            if platform == 'mac':
                self.assertIn('alternate_cdm_storage_id_key="968b476909da4373b08903c28e859454"', result.stdout)
            self.assertEqual('use_vaapi=true' in result.stdout, platform == 'linux')

    def test_linux_layer_materializes_launch_target_and_detects_drift(self):
        layer = REPO / 'engine/ardiacore-linux'
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            env = dict(os.environ, CHROMIUM_SRC=str(root))
            def apply(*args):
                return subprocess.run([str(layer / 'apply.sh'), *args], env=env, text=True, capture_output=True)
            for path in LINUX_LOGOS:
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_bytes(b'helium logo\n')
            result = apply()
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for path, directory in series.layer_paths(str(layer)):
                self.assertTrue((root / path).is_dir() if directory else (root / path).is_file(), path)
            self.assertEqual(apply('--check').returncode, 0)
            for path in ('ardia/core/BUILD.gn', 'ardia/core/ac_launch_switches.h', 'ardia/core/ac_launch_switches_linux.cc', 'ardia/linux/ac_linux_launch_config.h'):
                original = (root / path).read_bytes()
                (root / path).write_text('drift\n')
                self.assertNotEqual(apply('--check').returncode, 0, path)
                self.assertEqual(apply().returncode, 0)
                self.assertEqual((root / path).read_bytes(), original)
            self.assertEqual((root / 'ardia/core/ac_launch_switches.h').read_bytes(), (REPO / 'engine/ardiacore/src/ardia/core/ac_launch_switches.h').read_bytes())
            build = (root / 'ardia/core/BUILD.gn').read_text()
            self.assertIn('assert(is_linux)', build)
            self.assertNotIn('frameworks', build)
            self.assertNotIn('//ardia/linux"', build)

    def test_linux_layer_replaces_helium_window_logos_with_ardia(self):
        layer = REPO / 'engine/ardiacore-linux'
        self.assertLessEqual(set(LINUX_LOGOS), {path for path, directory in series.layer_paths(str(layer)) if not directory})
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            env = dict(os.environ, CHROMIUM_SRC=str(root))
            def apply(*args):
                return subprocess.run([str(layer / 'apply.sh'), *args], env=env, text=True, capture_output=True)
            for path in LINUX_LOGOS:
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_bytes(b'helium logo\n')
            result = apply()
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for path, source in LINUX_LOGOS.items():
                self.assertEqual((root / path).read_bytes(), source.read_bytes(), path)
            result = apply('--check')
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for path in LINUX_LOGOS:
                original = (root / path).read_bytes()
                (root / path).write_bytes(b'helium logo\n')
                self.assertIn(f'drift: {path}', apply('--check').stderr)
                (root / path).unlink()
                self.assertIn(f'drift: {path}', apply('--check').stderr)
                untouched = [other for other in LINUX_LOGOS if other != path]
                for other in untouched:
                    (root / other).write_bytes(b'helium logo\n')
                result = apply()
                self.assertNotEqual(result.returncode, 0, path)
                self.assertIn(f"{path} isn't in the tree", result.stderr)
                self.assertFalse((root / path).exists(), path)
                for other in untouched:
                    self.assertEqual((root / other).read_bytes(), b'helium logo\n', other)
                (root / path).write_bytes(original)
                result = apply()
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                result = apply('--check')
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


class BuildStepTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        root = pathlib.Path(scratch.name)
        self.repo = root / 'repo'
        self.build = self.repo / 'engine/patches/build'
        self.build.mkdir(parents=True)
        (self.repo / 'engine/patches/series').write_text('')
        for name in ('05-build.sh', 'env.sh', 'target_config.py'):
            shutil.copy2(BUILD / name, self.build / name)
        (self.build / 'step-guard.sh').write_text('')
        (self.build / 'pathguard.py').write_text('')
        game = self.build / 'game-resource.sh'
        game.write_text('#!/usr/bin/env bash\nexit 0\n')
        game.chmod(0o755)
        self.cb = root / 'chromium-build'
        (self.cb / 'chromium_git/chromium/src').mkdir(parents=True)
        (self.cb / 'depot_tools').mkdir()
        autoninja = self.cb / 'depot_tools/autoninja'
        autoninja.write_text('#!/usr/bin/env bash\nprintf "%s\\n" "$@"\n')
        autoninja.chmod(0o755)
        self.platform = 'mac' if sys.platform == 'darwin' else 'linux'
        self.config = target.configuration(self.platform, 'arm64', {})

    def autoninja_args(self, shell, **extra):
        env = {key: value for key, value in os.environ.items() if key not in ('JOBS', 'TARGETS', 'KEEP_GOING', 'GN_OUT_CONFIGS')}
        env.update(AC_CHROMIUM_BUILD=str(self.cb), AC_REPO=str(self.repo), AC_TARGET_OS=self.platform, AC_TARGET_CPU='arm64', **extra)
        result = subprocess.run([shell, str(self.build / '05-build.sh'), '--apply'], env=env, text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode, 0, f'{shell}: {result.stderr}')
        return result.stdout.split()

    def autoninja_tail(self):
        return ['-k', '0', '-C', f'out/{self.config["GN_OUT_CONFIGS"]}', *self.config['AC_CHROMIUM_TARGET'].split()]

    def test_autoninja_takes_no_job_flag_when_jobs_is_unset(self):
        for shell in bash_shells():
            with self.subTest(shell=shell):
                self.assertEqual(self.autoninja_args(shell), self.autoninja_tail())

    def test_jobs_becomes_the_job_flag(self):
        for shell in bash_shells():
            with self.subTest(shell=shell):
                self.assertEqual(self.autoninja_args(shell, JOBS='8'), ['-j', '8', *self.autoninja_tail()])

    def test_a_step_never_expands_an_array_that_can_stay_empty_without_the_guard(self):
        for script in sorted(BUILD.glob('*.sh')):
            text = script.read_text()
            for name in sorted(set(re.findall(r'^\s*(?:local\s+)?(\w+)=\(\)', text, re.M))):
                guarded = f'${{{name}[@]+"${{{name}[@]}}"}}'
                bare = re.findall(r'\$\{' + name + r'\[[@*]\]\}', text.replace(guarded, ''))
                self.assertEqual(bare, [], f'{script.name}: {name}=() can stay empty, and bash older than 4.4 (macOS /bin/bash 3.2) stops with "{name}[@]: unbound variable" under set -u; expand it as {guarded}')


class SeriesFixtureTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.temp.name)
        self.repo = self.root / 'repo'
        self.here = self.repo / 'engine/patches'
        (self.here / 'build').mkdir(parents=True)
        shutil.copy2(BUILD.parent / 'series.py', self.here / 'series.py')
        for name in ('pathguard.py', 'target_config.py'):
            shutil.copy2(BUILD / name, self.here / 'build' / name)
        guard = self.here / 'build/pathguard.py'
        guard.write_text(guard.read_text().replace("return os.path.realpath(os.path.join(pwd.getpwuid(os.getuid()).pw_dir, 'chromium-build'))", f'return {str(self.root / "protected-unused")!r}'))
        game = self.here / 'build/game-resource.sh'
        game.write_text('#!/usr/bin/env bash\nexit 0\n')
        game.chmod(0o755)
        for platform in ('mac', 'linux'):
            patch = self.here / f'{platform}.patch'
            patch.write_text(f'--- a/value\n+++ b/value\n@@ -1 +1 @@\n-base\n+{platform}\n')
            layer = self.repo / f'engine/{platform}'
            (layer / 'src/owned').mkdir(parents=True)
            (layer / 'src/owned/name').write_text(platform)
            script = layer / 'apply.sh'
            script.write_text('''#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in --paths) printf '%s\\n' shared/external.h; exit 0 ;; esac
here=$(cd "$(dirname "$0")" && pwd)
src=$CHROMIUM_SRC
mkdir -p "$src/owned" "$src/shared"
cp "$here/src/owned/name" "$src/owned/name"
cp "$here/../external.h" "$src/shared/external.h"
''')
            script.chmod(0o755)
        (self.repo / 'engine/external.h').write_text('replacement header\n')
        (self.here / 'series').write_text('chromium mac.patch mac\nchromium linux.patch linux\nlayer engine/mac mac\nlayer engine/linux linux\n')
        self.tree = self.root / 'tree'
        self.tree.mkdir()
        (self.tree / 'value').write_text('base\n')
        (self.tree / 'shared').mkdir()
        (self.tree / 'shared/external.h').write_text('original header\n')
        self.base = self.root / 'base'
        self.env = dict(os.environ, CHROMIUM_SRC=str(self.tree), AC_SERIES_BASE=str(self.base), AC_CHROMIUM_BUILD=str(self.root / 'build'))

    def tearDown(self):
        self.temp.cleanup()

    def run_command(self, command, *args, platform='linux', success=True):
        result = subprocess.run([sys.executable, str(self.here / 'series.py'), command, '--platform', platform, '--cpu', 'x64', *map(str, args)], env=self.env, capture_output=True, text=True)
        if success:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
        return result

    def test_every_command_selects_linux_and_reapplies_cleanly(self):
        files = self.run_command('files')
        self.assertNotIn('mac.patch:', files.stdout)
        self.run_command('capture-base')
        self.assertEqual((self.base / 'value').read_text(), 'base\n')
        self.assertEqual((self.base / 'shared/external.h').read_text(), 'original header\n')
        self.run_command('apply')
        self.run_command('apply')
        self.assertEqual((self.tree / 'value').read_text(), 'linux\n')
        self.assertEqual((self.tree / 'owned/name').read_text(), 'linux')
        self.assertEqual((self.tree / 'shared/external.h').read_text(), 'replacement header\n')
        self.run_command('check')
        (self.tree / 'shared/external.h').write_text('header drift\n')
        self.run_command('check', success=False)
        self.run_command('apply')
        materialized = self.root / 'materialized'
        self.run_command('materialize', '--until', 'linux.patch', materialized)
        self.assertEqual((materialized / 'value').read_text(), 'linux\n')
        self.assertEqual((materialized / 'shared/external.h').read_text(), 'original header\n')
        full = self.root / 'materialized-layer'
        self.run_command('materialize', '--until', 'engine/linux', full)
        self.assertEqual((full / 'shared/external.h').read_text(), 'replacement header\n')
        self.run_command('materialize', '--until', 'mac.patch', self.root / 'inactive', success=False)
        (self.tree / 'value').write_text('drift\n')
        self.run_command('check', success=False)

    def test_a_relative_materialize_dir_gets_the_layers_too(self):
        self.run_command('capture-base')
        work = self.root / 'work'
        work.mkdir()
        result = subprocess.run([sys.executable, str(self.here / 'series.py'), 'materialize', '--platform', 'linux',
                                 '--cpu', 'x64', '--until', 'engine/linux', 'relative'],
                                env=self.env, cwd=work, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((work / 'relative/shared/external.h').read_text(), 'replacement header\n')
        self.assertEqual((work / 'relative/owned/name').read_text(), 'linux')
        self.assertFalse((self.repo / 'relative').exists())

    def test_a_materialize_dir_through_a_symlink_and_dot_dot_is_where_the_filesystem_puts_it(self):
        self.run_command('capture-base')
        (self.root / 'a').mkdir()
        (self.root / 'b/subdir').mkdir(parents=True)
        (self.root / 'a/link').symlink_to(self.root / 'b/subdir')
        self.run_command('materialize', '--until', 'engine/linux', f'{self.root}/a/link/../out')
        self.assertEqual((self.root / 'b/out/value').read_text(), 'linux\n')
        self.assertEqual((self.root / 'b/out/shared/external.h').read_text(), 'replacement header\n')
        self.assertEqual((self.root / 'b/out/owned/name').read_text(), 'linux')
        self.assertFalse((self.root / 'a/out').exists())
        (self.root / 'c').mkdir()
        (self.root / 'c/link').symlink_to(self.tree / 'shared')
        refused = self.run_command('materialize', '--until', 'engine/linux', f'{self.root}/c/link/../fresh', success=False)
        self.assertIn('overlaps', refused.stderr)
        self.assertFalse((self.tree / 'fresh').exists())
        self.assertFalse((self.root / 'c/fresh').exists())

    def test_a_platform_set_selects_each_platform_it_names(self):
        (self.here / 'both.patch').write_text('--- a/other\n+++ b/other\n@@ -1 +1 @@\n-base\n+both\n')
        (self.here / 'win.patch').write_text('--- a/third\n+++ b/third\n@@ -1 +1 @@\n-base\n+win\n')
        (self.here / 'series').write_text('chromium mac.patch mac\nchromium linux.patch linux\nchromium both.patch mac,linux\n'
                                          'chromium win.patch linux,win\nlayer engine/mac mac\nlayer engine/linux linux\n')
        linux = self.run_command('files', platform='linux').stdout
        mac = self.run_command('files', platform='mac').stdout
        self.assertIn('chromium both.patch:', linux)
        self.assertIn('chromium win.patch:', linux)
        self.assertIn('chromium both.patch:', mac)
        self.assertNotIn('chromium win.patch:', mac)
        for selector in ('windows', 'mac,', 'all,linux', 'linux,linux'):
            (self.here / 'series').write_text(f'chromium mac.patch mac\nchromium linux.patch linux\nchromium both.patch {selector}\n'
                                              'chromium win.patch win\n')
            self.assertIn('unknown platform', self.run_command('files', success=False).stderr, selector)

    def test_a_patch_added_after_others_that_edit_the_same_file_applies_to_a_tree_holding_them(self):
        (self.tree / 'value').write_text('a\nb\nc\nd\ne\nf\ng\n')
        for unused in ('mac.patch', 'linux.patch'):
            (self.here / unused).unlink()
        (self.here / 'first.patch').write_text('--- a/value\n+++ b/value\n@@ -1,3 +1,3 @@\n a\n-b\n+b1\n c\n')
        (self.here / 'second.patch').write_text('--- a/value\n+++ b/value\n@@ -1,3 +1,3 @@\n a\n-b1\n+b2\n c\n')
        (self.here / 'series').write_text('chromium first.patch linux\nchromium second.patch linux\n')
        self.run_command('capture-base')
        self.run_command('apply')
        self.assertEqual((self.tree / 'value').read_text(), 'a\nb2\nc\nd\ne\nf\ng\n')
        (self.here / 'third.patch').write_text('--- a/value\n+++ b/value\n@@ -5,3 +5,3 @@\n e\n-f\n+f3\n g\n')
        (self.here / 'series').write_text('chromium first.patch linux\nchromium second.patch linux\nchromium third.patch linux\n')
        result = self.run_command('apply')
        self.assertIn('already applied first.patch', result.stdout)
        self.assertIn('already applied second.patch', result.stdout)
        self.assertIn('applied chromium third.patch', result.stdout)
        self.assertEqual((self.tree / 'value').read_text(), 'a\nb2\nc\nd\ne\nf3\ng\n')
        self.run_command('check')
        again = self.run_command('apply')
        self.assertIn('already applied third.patch', again.stdout)

    def test_a_file_a_patch_edits_and_a_later_layer_replaces_reapplies(self):
        (self.here / 'mac.patch').unlink()
        (self.here / 'linux.patch').write_text('--- a/shared/external.h\n+++ b/shared/external.h\n@@ -1 +1 @@\n-original header\n+patched header\n')
        (self.here / 'series').write_text('chromium linux.patch linux\nlayer engine/linux linux\n')
        self.run_command('capture-base')
        self.run_command('apply')
        self.assertEqual((self.tree / 'shared/external.h').read_text(), 'replacement header\n')
        again = self.run_command('apply')
        self.assertIn('already applied linux.patch', again.stdout)
        self.assertEqual((self.tree / 'shared/external.h').read_text(), 'replacement header\n')
        self.run_command('check')

    def test_mac_delete_only_patch_does_not_skip_on_fuzzy_reverse_match(self):
        original = 'topA\nshared\nremove this\nshared\nbottomA\nmiddle\ntopB\nshared\nshared\nbottomB\n'
        (self.tree / 'value').write_text(original)
        (self.here / 'mac.patch').write_text(
            '--- a/value\n+++ b/value\n@@ -1,5 +1,4 @@\n topA\n shared\n-remove this\n shared\n bottomA\n')
        self.run_command('capture-base', platform='mac')
        self.run_command('apply', platform='mac')
        self.assertEqual((self.tree / 'value').read_text(), original.replace('remove this\n', ''))
        self.run_command('check', platform='mac')
        self.assertIn('already applied mac.patch', self.run_command('apply', platform='mac').stdout)

    def test_mac_selection_and_separate_default_base(self):
        self.run_command('capture-base', platform='mac')
        self.run_command('apply', platform='mac')
        self.run_command('check', platform='mac')
        self.assertEqual((self.tree / 'value').read_text(), 'mac\n')
        env = dict(self.env)
        env.pop('AC_SERIES_BASE')
        result = subprocess.run([sys.executable, str(self.here / 'series.py'), 'check', '--platform', 'linux', '--cpu', 'arm64'], env=env, text=True, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('series-base-linux-arm64', result.stderr)

    def test_base_cannot_be_reused_for_another_platform(self):
        self.run_command('capture-base')
        result = self.run_command('capture-base', platform='mac', success=False)
        self.assertIn('use a separate base', result.stderr)

    def test_unknown_selector_is_rejected(self):
        with (self.here / 'series').open('a') as stream:
            stream.write('chromium linux.patch windows\n')
        self.run_command('files', success=False)


class HeliumTests(unittest.TestCase):
    def test_helium_chromium_skips_hold_on_every_platform_and_platform_repo_skips_on_their_own(self):
        for repo in ('helium-macos', 'helium-linux'):
            skips = helium.platform_skips(repo)
            self.assertIn('helium/linux/rename-chrome-binary.patch', skips)
            self.assertIn('helium/linux/change-chromium-branding.patch', skips)
            self.assertIn('helium/macos/change-keychain-name.patch', skips)
            self.assertIn('ungoogled-chromium/windows/windows-disable-encryption.patch', skips)
        self.assertIn('helium/macos/updater/sparkle-sources.patch', helium.platform_skips('helium-macos'))
        self.assertNotIn('helium/macos/updater/sparkle-sources.patch', helium.platform_skips('helium-linux'))

    def test_every_platform_takes_the_whole_shared_series_then_its_own_repository(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            hc, linux, macos = root / 'hc', root / 'linux', root / 'macos'
            (hc / 'patches').mkdir(parents=True)
            (macos / 'patches').mkdir(parents=True)
            linux.mkdir()
            shared = ['helium/core/shared.patch', 'ungoogled-chromium/windows/windows-fix-command-ids.patch',
                      'helium/macos/respect-swiftshader-buildflag.patch', 'helium/windows/honor-swiftshader-buildflag.patch']
            (hc / 'patches/series').write_text('\n'.join(shared[:2] + ['# helium/linux/commented.patch', ''] + shared[2:]) + '\n')
            (macos / 'patches/series').write_text('helium/macos/updater/sparkle-sources.patch\n')
            def names(platform, hm, platform_repo):
                ctx = argparse.Namespace(hc=hc, hm=hm, platform=platform, platform_repo=platform_repo)
                return [(tag, name) for tag, name, _ in helium.helium_patches(ctx)]
            self.assertEqual(names('mac', macos, 'helium-macos'), [('helium-chromium', name) for name in shared] + [
                ('helium-macos', 'helium/macos/updater/sparkle-sources.patch')])
            self.assertEqual(names('linux', linux, 'helium-linux'), [('helium-chromium', name) for name in shared])

    def test_helium_sources_are_copied_without_the_omitted_downloads_and_never_over_other_files(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            hc, tree = root / 'hc', root / 'src'
            sources = {'components/helium_services/schema.cc': 'schema', 'chrome/browser/same.cc': 'same',
                       'third_party/ublock/BUILD.gn': 'ublock'}
            for rel, text in sources.items():
                (hc / 'chromium' / rel).parent.mkdir(parents=True, exist_ok=True)
                (hc / 'chromium' / rel).write_text(text)
            (tree / 'chrome/browser').mkdir(parents=True)
            (tree / 'chrome/browser/same.cc').write_text('same')
            ctx = argparse.Namespace(hc=hc, tree=tree)
            self.assertEqual(helium.mount_helium_sources(ctx), (1, 1))
            self.assertEqual((tree / 'components/helium_services/schema.cc').read_text(), 'schema')
            self.assertFalse((tree / 'third_party/ublock').exists())
            (hc / 'chromium/chrome/browser/new.cc').write_text('new')
            (tree / 'chrome/browser/same.cc').write_text('changed')
            with self.assertRaisesRegex(helium.StageError, 'chrome/browser/same.cc'):
                helium.mount_helium_sources(ctx)
            self.assertFalse((tree / 'chrome/browser/new.cc').exists())

    def guard_context(self, root, sources):
        hc, macos = root / 'hc', root / 'macos'
        (hc / 'patches/helium/core').mkdir(parents=True)
        (macos / 'patches').mkdir(parents=True)
        skipped = sorted(helium.platform_skips('helium-macos'))
        (hc / 'patches/series').write_text('\n'.join(name for name in skipped if not name.startswith('helium/macos/updater/sparkle-sources')) + '\n')
        (macos / 'patches/series').write_text('helium/macos/updater/sparkle-sources.patch\n')
        for name in skipped:
            (hc / 'patches' / name).parent.mkdir(parents=True, exist_ok=True)
            (hc / 'patches' / name).write_text('')
        for rel, text in sources.items():
            (hc / 'chromium' / rel).parent.mkdir(parents=True, exist_ok=True)
            (hc / 'chromium' / rel).write_text(text)
        return argparse.Namespace(hc=hc, hm=macos, tree=root / 'src', platform='mac', platform_repo='helium-macos',
                                  guard_extra=[])

    def skipped_feature_sources(self):
        return {prefix + ('x.cc' if prefix.endswith(('.', '/')) else ''): 'feature\n'
                for prefix in helium.SKIPPED_FEATURE_SOURCES}

    def test_guard_refuses_a_copied_helium_source_that_touches_what_a_skip_protects(self):
        with tempfile.TemporaryDirectory() as scratch:
            sources = dict(self.skipped_feature_sources(),
                           **{'components/helium_services/schema.cc': 'const char kName[] = "Safe Storage";\n'})
            ctx = self.guard_context(pathlib.Path(scratch), sources)
            with mock.patch.object(helium, 'GUARD_ALLOWED', set()):
                with self.assertRaisesRegex(helium.StageError, r'components/helium_services/schema.cc .*\[Safe Storage\]'):
                    helium.stage_guard(ctx)

    def test_skipped_features_sources_are_never_copied_and_their_skips_must_stay(self):
        with tempfile.TemporaryDirectory() as scratch:
            sources = dict(self.skipped_feature_sources(),
                           **{'chrome/browser/mac/sparkle_glue.mm': 'SUUpdater* sparkle;\n',
                              'components/helium_services/schema.cc': 'int schema;\n'})
            ctx = self.guard_context(pathlib.Path(scratch), sources)
            with mock.patch.object(helium, 'GUARD_ALLOWED', set()):
                helium.stage_guard(ctx)
                ctx.tree.mkdir()
                helium.mount_helium_sources(ctx)
                self.assertTrue((ctx.tree / 'components/helium_services/schema.cc').is_file())
                self.assertFalse((ctx.tree / 'chrome/browser/mac/sparkle_glue.mm').exists())
                skips = {k: v for k, v in helium.SKIP.items() if k != 'helium/core/drm-consent.patch'}
                with mock.patch.object(helium, 'SKIP', skips):
                    with self.assertRaisesRegex(helium.StageError, 'drm-consent.patch, which is no longer skipped'):
                        helium.stage_guard(ctx)

    def test_linux_icon_generation_never_calls_sips(self):
        with mock.patch.object(helium.shutil, 'which', side_effect=lambda name: '/usr/bin/' + name if name in ('sips', 'magick') else None), mock.patch.object(helium.subprocess, 'run', return_value=argparse.Namespace(returncode=0)) as run:
            helium.resize_icon(pathlib.Path('input.png'), pathlib.Path('output.png'), 48, 'linux')
        self.assertEqual(run.call_args.args[0][0], 'magick')

    def test_pin_stage_requires_current_tree_and_actual_matching_submodule(self):
        pins = helium.pins()
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            (root / 'chrome').mkdir()
            (root / 'chromium_version.txt').write_text(pins['chromium']['version'])
            (root / 'deps.ini').write_text('')
            version = root / 'chrome/VERSION'
            def write_version(text):
                version.write_text(''.join(f'{key}={value}\n' for key, value in zip(('MAJOR', 'MINOR', 'BUILD', 'PATCH'), text.split('.'))))
            ctx = argparse.Namespace(hc=root, hm=root / 'linux', tree=root, platform='linux', platform_repo='helium-linux')
            def git(repo, *args):
                section = 'helium-chromium' if repo == ctx.hc else 'helium-linux'
                if args[:3] == ('rev-parse', '--verify', '-q'):
                    return argparse.Namespace(stdout=args[3].split(':', 1)[1] + '-tree', returncode=0)
                out = pins[section]['commit'] if args == ('rev-parse', 'HEAD') else '160000 commit ' + pins['helium-linux']['helium_chromium_commit'] + '\thelium-chromium' if args[0] == 'ls-tree' else ''
                return argparse.Namespace(stdout=out, returncode=0)
            with mock.patch.object(helium, 'git', side_effect=git), mock.patch.dict(os.environ, CHROMIUM_VERSION=pins['chromium']['version']):
                write_version(pins['chromium']['version'])
                helium.stage_pins(ctx)
                write_version('155.0.8059.84')
                with self.assertRaisesRegex(helium.StageError, 'the tree is Chromium 155'):
                    helium.stage_pins(ctx)
                write_version(pins['chromium']['version'])
                with mock.patch.object(helium, 'git', side_effect=lambda repo, *args: argparse.Namespace(stdout='160000 commit mismatched\thelium-chromium', returncode=0) if args[0] == 'ls-tree' else git(repo, *args)):
                    with self.assertRaisesRegex(helium.StageError, 'submodule does not match'):
                        helium.stage_pins(ctx)

    def test_copy_resources_expands_globs_and_rejects_empty_matches(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            res = root / 'res'
            tree = root / 'tree'
            (res).mkdir()
            (res / 'stub.png').write_bytes(b'stub')
            for rel in ('a/default_100_percent/sub/x.png', 'a/default_200_percent/sub/y.png'):
                target = tree / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(b'orig')
            listing = root / 'resources.txt'
            listing.write_text('stub.png a/default_*_percent/**/*.png\n')
            ctx = argparse.Namespace(tree=tree)
            self.assertEqual(helium.copy_resources(ctx, listing, [res]), 2)
            self.assertEqual((tree / 'a/default_100_percent/sub/x.png').read_bytes(), b'stub')
            self.assertEqual((tree / 'a/default_200_percent/sub/y.png').read_bytes(), b'stub')
            listing.write_text('stub.png a/missing/*.png\n')
            with self.assertRaisesRegex(helium.StageError, 'no matching files in the tree'):
                helium.copy_resources(ctx, listing, [res])


class PackagingTests(unittest.TestCase):
    def test_packaged_gpui_library_sits_beside_binary_and_runtime_files_survive(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            output = root / 'out'
            output.mkdir()
            for name in packaging.REQUIRED:
                if name == 'locales':
                    (output / name).mkdir()
                    (output / name / 'en-US.pak').write_bytes(b'locale')
                else:
                    (output / name).write_bytes(b'runtime')
            (output / 'chrome').write_bytes(b'runtime ' + packaging.HAND_OFF_MARKER)
            (output / 'chrome').chmod(0o755)
            (output / 'libEGL.so').write_bytes(b'library')
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            archive = packaging.package(output, app_lib, root / 'ardia.tar.xz')
            with tarfile.open(archive) as packed:
                names = packed.getnames()
                self.assertIn('ardia/lib/ardia/libardia_app.so', names)
                self.assertFalse(any('ardia-plugin' in name for name in names))
                self.assertIn('ardia/lib/ardia/libEGL.so', names)
                self.assertFalse(any('ardia-ui' in name for name in names))
                self.assertNotIn('--no-sandbox', packed.extractfile('ardia/bin/ardia').read().decode())
                policy = packed.extractfile('ardia/share/polkit-1/actions/dev.ardia.linux.policy').read().decode()
                self.assertIn('<action id="dev.ardia.linux.reauthenticate">', policy)
                self.assertIn('<allow_active>auth_self</allow_active>', policy)
                self.assertIn('<allow_any>no</allow_any>', policy)
                start = policy.index('<action id="dev.ardia.linux.update">')
                update = policy[start:policy.index('</action>', start)]
                self.assertIn('<allow_active>yes</allow_active>', update)
                self.assertIn('<allow_inactive>auth_self</allow_inactive>', update)
                self.assertIn('<allow_any>auth_self</allow_any>', update)
                self.assertNotIn('auth_self_keep', policy)
                self.assertNotIn('<!--', policy)
            with self.assertRaises(ValueError):
                packaging.package(output, app_lib, archive)
            (output / 'ardia-ui').mkdir()
            with self.assertRaisesRegex(ValueError, 'retired ardia-ui'):
                packaging.package(output, app_lib, root / 'retired.tar.xz')

    def test_content_blocker_ships_under_resources_extensions_with_fingerprint(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            output, ubo = root / 'out', root / 'ubo'
            output.mkdir()
            (ubo / 'js').mkdir(parents=True)
            (ubo / '_metadata').mkdir()
            (ubo / '_metadata/verified_contents.json').write_text('{}')
            for name in packaging.REQUIRED:
                if name == 'locales':
                    (output / name).mkdir()
                else:
                    (output / name).write_bytes(b'runtime')
            (output / 'chrome').write_bytes(b'runtime ' + packaging.HAND_OFF_MARKER)
            (output / 'chrome').chmod(0o755)
            app_lib = root / 'libardia_app_host.so'
            app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
            (ubo / 'js/background.js').write_text('ok')
            (ubo / 'manifest.json').write_text('{"manifest_version": 2, "key": "k", "version": "1.77.2.33"}')
            archive = packaging.package(output, app_lib, root / 'ardia.tar.xz', ubo)
            with tarfile.open(archive) as packed:
                names = packed.getnames()
                for name in ['manifest.json', 'js/background.js']:
                    self.assertIn(f'ardia/lib/ardia/Resources/Extensions/ublock/{name}', names)
                self.assertIn('ardia/lib/ardia/Resources/Extensions/ublock.fingerprint', names)
                fingerprint = packed.extractfile('ardia/lib/ardia/Resources/Extensions/ublock.fingerprint').read().decode().strip()
                self.assertRegex(fingerprint, r'^[0-9a-f]{64}$')
                self.assertFalse(any('_metadata' in name for name in names))
                self.assertFalse(any('extensions/ublock' in name for name in names))
            (ubo / 'manifest.json').write_text('{"manifest_version": 3}')
            with self.assertRaisesRegex(ValueError, 'keyed uBlock Origin'):
                packaging.package(output, app_lib, root / 'unkeyed.tar.xz', ubo)

    def fake_package(self, root, sandbox=False, **formats):
        output = root / 'out'
        output.mkdir()
        if sandbox:
            (output / 'chrome_sandbox').write_bytes(b'helper')
            (output / 'chrome_sandbox').chmod(0o755)
        for name in packaging.REQUIRED:
            if name == 'locales':
                (output / name).mkdir()
                (output / name / 'en-US.pak').write_bytes(b'locale')
            else:
                (output / name).write_bytes(b'runtime')
        (output / 'chrome').write_bytes(b'runtime ' + packaging.HAND_OFF_MARKER)
        (output / 'chrome').chmod(0o755)
        app_lib = root / 'libardia_app_host.so'
        app_lib.write_bytes(elf_fixture.elf_needing('GLIBC_2.2.5', 'GLIBC_2.28'))
        archive = packaging.package(output, app_lib, root / 'ardia.tar.xz', version=formats.get('version'), deb=formats.get('deb'), appimage=formats.get('appimage'))
        extracted = root / 'extracted'
        with tarfile.open(archive) as packed:
            self.assertIn('ardia/install.sh', packed.getnames())
            self.assertTrue(packed.getmember('ardia/install.sh').mode & 0o111)
            packed.extractall(extracted, **({'filter': 'tar'} if hasattr(tarfile, 'tar_filter') else {}))
        return archive, extracted / 'ardia'

    def test_installer_puts_the_polkit_policy_where_polkit_reads_it(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            _, package_root = self.fake_package(root)
            installer = package_root / 'install.sh'
            usage = subprocess.run([str(installer), '--help'], capture_output=True, text=True, timeout=30)
            self.assertEqual(usage.returncode, 0, usage.stderr)
            self.assertIn('/usr/share/polkit-1/actions', usage.stdout)
            for prefix in ['/usr', '/opt/ardia', '/usr/local']:
                destdir = root / ('dest' + prefix.replace('/', '-'))
                result = subprocess.run([str(installer), '--prefix', prefix, '--destdir', str(destdir)],
                                        capture_output=True, text=True, timeout=60)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                policy = destdir / 'usr/share/polkit-1/actions/dev.ardia.linux.policy'
                source_policy = (REPO / 'scripts/linux/dev.ardia.linux.policy').read_text()
                self.assertIn('>/usr/lib/ardia/ardia-update<', source_policy)
                if prefix == '/usr':
                    self.assertEqual(policy.read_text(), source_policy)
                else:
                    self.assertNotIn('dev.ardia.linux.update', policy.read_text())
                    self.assertIn('<action id="dev.ardia.linux.reauthenticate">', policy.read_text())
                self.assertEqual(policy.stat().st_mode & 0o777, 0o644)
                installed = destdir / prefix.lstrip('/')
                self.assertEqual(oct((installed / 'lib/ardia/ardia-update').stat().st_mode & 0o777), oct(0o755))
                self.assertEqual(oct((installed / 'lib/ardia/linux-update.pem').stat().st_mode & 0o777), oct(0o644))
                self.assertEqual([path.name for path in (installed / 'lib').iterdir()], ['ardia'])
                self.assertTrue((installed / 'lib/ardia/ardia').is_file())
                self.assertTrue(os.access(installed / 'lib/ardia/ardia', os.X_OK))
                self.assertTrue((installed / 'lib/ardia/libardia_app.so').is_file())
                self.assertFalse((installed / 'lib/ardia/ardia-ui').exists())
                launcher = (installed / 'bin/ardia').read_text()
                self.assertIn(f'exec "{prefix}/lib/ardia/ardia-launch" "$@"', launcher)
                self.assertTrue(os.access(installed / 'lib/ardia/ardia-launch', os.X_OK))
                self.assertNotIn(str(destdir), launcher)
                self.assertTrue(os.access(installed / 'bin/ardia', os.X_OK))
                desktop = (installed / 'share/applications/ardia.desktop').read_text()
                self.assertIn(f'Exec={prefix}/bin/ardia %U', desktop)
                self.assertFalse((installed / 'install.sh').exists())
                self.assertFalse((installed / 'share/polkit-1').exists() and prefix != '/usr')
                self.assertFalse((destdir / 'etc').exists())
            for bad in ['relative', '/opt/a|b', '/opt/a&b', '/opt/a b']:
                refused = subprocess.run([str(installer), '--prefix', bad, '--destdir', str(root / 'refused')],
                                         capture_output=True, text=True, timeout=30)
                self.assertNotEqual(refused.returncode, 0, bad)
                self.assertFalse((root / 'refused').exists(), bad)

    def test_package_modes_do_not_follow_the_builders_umask(self):
        with tempfile.TemporaryDirectory() as scratch:
            previous = os.umask(0o002)
            try:
                archive, _ = self.fake_package(pathlib.Path(scratch))
            finally:
                os.umask(previous)
            with tarfile.open(archive) as packed:
                modes = {member.name: member.mode & 0o7777 for member in packed.getmembers() if not member.issym()}
            self.assertEqual({name: oct(mode) for name, mode in modes.items() if mode not in (0o644, 0o755)}, {})
            self.assertEqual(modes['ardia/lib/ardia/libardia_app.so'], 0o755)
            self.assertEqual(modes['ardia/lib/ardia/ardia'], 0o755)
            self.assertEqual(modes['ardia/lib/ardia/chrome'], 0o755)
            self.assertEqual(modes['ardia/install.sh'], 0o755)

    @unittest.skipUnless(shutil.which('fakeroot'), 'fakeroot is required')
    def test_root_install_owns_every_file_as_root_whoever_unpacked_the_package(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            _, package_root = self.fake_package(root)
            destdir = root / 'dest'
            script = 'set -e; chown -R 1000:1000 "$1"; "$1/install.sh" --prefix /usr --destdir "$2"; find "$2" -printf "%U:%G %p\\n"'
            result = subprocess.run(['fakeroot', 'bash', '-c', script, 'install', str(package_root), str(destdir)],
                                    capture_output=True, text=True, timeout=120)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            owners = [line for line in result.stdout.splitlines() if line.strip()]
            self.assertTrue(any(line.endswith('/usr/lib/ardia/ardia') for line in owners), owners)
            self.assertEqual([line for line in owners if not line.startswith('0:0 ')], [])

    def test_package_ships_an_apparmor_profile_that_lets_the_sandbox_create_user_namespaces(self):
        profile = REPO / 'scripts/linux/ardia.apparmor'
        with tempfile.TemporaryDirectory() as scratch:
            _, package_root = self.fake_package(pathlib.Path(scratch))
            self.assertEqual((package_root / 'share/apparmor.d/ardia').read_text(), profile.read_text())
        text = profile.read_text()
        self.assertIn('profile ardia /usr/lib/ardia/ardia flags=(unconfined) {\n', text)
        self.assertIn('  userns,\n', text)
        self.assertNotIn('#', text)
        parser = shutil.which('apparmor_parser')
        if parser and pathlib.Path('/etc/apparmor.d/abi/4.0').exists():
            parsed = subprocess.run([parser, '--skip-kernel-load', '--skip-cache', '--names', str(profile)],
                                    capture_output=True, text=True, timeout=30)
            self.assertEqual((parsed.returncode, parsed.stdout.strip()), (0, 'ardia'), parsed.stderr)

    def test_installer_refuses_parent_segments_and_a_non_root_system_install_up_front(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            _, package_root = self.fake_package(root)
            installer = package_root / 'install.sh'
            for bad in ['/usr/../etc', '/opt/ardia/..', '/../usr']:
                refused = subprocess.run([str(installer), '--prefix', bad, '--destdir', str(root / 'dotdot')],
                                         capture_output=True, text=True, timeout=30)
                self.assertNotEqual(refused.returncode, 0, bad)
                self.assertFalse((root / 'dotdot').exists(), bad)
            if os.geteuid() == 0:
                self.skipTest('the non-root refusal needs a non-root user')
            target = root / 'system'
            refused = subprocess.run([str(installer), '--prefix', str(target)], capture_output=True, text=True, timeout=30)
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn('root', refused.stderr)
            self.assertFalse(target.exists())

    def test_the_package_ships_the_sandbox_helper_as_chrome_sandbox_and_starts_through_the_launcher(self):
        with tempfile.TemporaryDirectory() as scratch:
            archive, package_root = self.fake_package(pathlib.Path(scratch), sandbox=True)
            self.assertTrue((package_root / 'lib/ardia/chrome-sandbox').is_file())
            self.assertFalse((package_root / 'lib/ardia/chrome_sandbox').exists())
            self.assertEqual((package_root / 'lib/ardia/ardia-launch').read_bytes(), (REPO / 'scripts/linux/ardia-launch').read_bytes())
            self.assertIn('exec "$ardia_bin_dir/../lib/ardia/ardia-launch" "$@"', (package_root / 'bin/ardia').read_text())
            with tarfile.open(archive) as packed:
                self.assertEqual(packed.getmember('ardia/lib/ardia/chrome-sandbox').mode & 0o7777, 0o755)

    def launcher_run(self, root, env, extra=()):
        runtime = root / 'lib/ardia'
        runtime.mkdir(parents=True)
        shutil.copyfile(REPO / 'scripts/linux/ardia-launch', runtime / 'ardia-launch')
        (runtime / 'ardia-launch').chmod(0o755)
        (runtime / 'ardia').write_text(env.get('browser', '#!/usr/bin/env bash\nprintf "%s\\n" "$@"\n'))
        (runtime / 'ardia').chmod(0o755)
        proc = root / 'proc'
        if env.get('hosts_app'):
            (runtime / 'libardia_app.so').write_text('')
        for name, value in env.get('proc', {}).items():
            (proc / name).parent.mkdir(parents=True, exist_ok=True)
            (proc / name).write_text(value)
        script = (runtime / 'ardia-launch').read_text().replace('/proc/sys/', f'{proc}/sys/').replace('/etc/apparmor.d/', f'{root}/apparmor.d/')
        (runtime / 'ardia-launch').write_text(script)
        if env.get('profile'):
            (root / 'apparmor.d').mkdir()
            (root / 'apparmor.d/ardia').write_text(env['profile'].replace('BROWSER', str((runtime / 'ardia').resolve())))
        variables = {'PATH': os.environ['PATH'], **env.get('vars', {})}
        if 'APPIMAGE' in variables:
            variables.setdefault('APPDIR', str(root.resolve()))
        return subprocess.run([str(runtime / 'ardia-launch'), '--marker', *extra], capture_output=True, text=True, timeout=30, env=variables)

    def test_the_launcher_keeps_the_sandbox_and_runs_without_it_only_when_asked(self):
        restricted = {'sys/kernel/apparmor_restrict_unprivileged_userns': '1'}
        cases = [
            ('user namespaces', {}, (), 0, ['--marker']),
            ('a profile grants userns', {'proc': restricted, 'profile': 'profile ardia BROWSER flags=(unconfined) {\n  userns,\n}\n'}, (), 0, ['--marker']),
            ('AppImage, restricted', {'proc': restricted, 'vars': {'APPIMAGE': '/tmp/Ardia.AppImage'}}, (), 1, None),
            ('AppImage, clone off', {'proc': {'sys/kernel/unprivileged_userns_clone': '0'}, 'vars': {'APPIMAGE': '/tmp/Ardia.AppImage'}}, (), 1, None),
            ('extracted, restricted', {'proc': restricted}, (), 1, None),
            ('namespaces off', {'proc': {'sys/user/max_user_namespaces': '0'}}, (), 1, None),
            ('asked', {'proc': restricted}, ('--no-sandbox',), 0, None),
            ('AppImage, asked', {'proc': restricted, 'vars': {'APPIMAGE': '/tmp/Ardia.AppImage'}}, ('--no-sandbox',), 0, None),
            ('APPIMAGE without APPDIR', {'proc': restricted, 'vars': {'APPIMAGE': '/tmp/Ardia.AppImage', 'APPDIR': ''}}, (), 1, None),
        ]
        for label, env, extra, code, expected in cases:
            with self.subTest(label), tempfile.TemporaryDirectory() as scratch:
                result = self.launcher_run(pathlib.Path(scratch), env, extra)
                self.assertEqual(result.returncode, code, result.stdout + result.stderr)
                lines = result.stdout.splitlines()
                if expected is not None:
                    self.assertEqual(lines, expected)
                if code == 1:
                    self.assertEqual(lines, [])
                    self.assertIn("can't start Chromium's sandbox", result.stderr)
                if label == 'APPIMAGE without APPDIR':
                    self.assertNotIn("Ardia won't run without the sandbox", result.stderr)
                if label.startswith('AppImage') and code == 1:
                    self.assertIn("Ardia won't run without the sandbox", result.stderr)
                    self.assertIn("Install Ardia's .deb, which sets up the sandbox helper and its AppArmor profile", result.stderr)
                if label == 'AppImage, restricted':
                    self.assertIn('allow user namespaces with sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0.', result.stderr)
                if label == 'AppImage, clone off':
                    self.assertIn('allow user namespaces with sudo sysctl -w kernel.unprivileged_userns_clone=1.', result.stderr)
                if label in ('asked', 'AppImage, asked'):
                    self.assertEqual(lines, ['--ardia-sandbox-decision=Ardia was started with --no-sandbox', '--marker', '--no-sandbox'])

    def test_an_instance_with_its_own_user_data_dir_keeps_its_crash_dumps_there(self):
        cases = [
            ('default profile', (), {}, ''),
            ('own data dir', ('--user-data-dir=/scratch/one',), {}, '/scratch/one/Crash Reports'),
            ('last data dir wins', ('--user-data-dir=/scratch/one', '--user-data-dir=/scratch/two'), {}, '/scratch/two/Crash Reports'),
            ('no sandbox', ('--user-data-dir=/scratch/one', '--no-sandbox'), {}, '/scratch/one/Crash Reports'),
            ('chosen by the caller', ('--user-data-dir=/scratch/one',), {'BREAKPAD_DUMP_LOCATION': '/dumps'}, '/dumps'),
        ]
        for label, extra, variables, expected in cases:
            with self.subTest(label), tempfile.TemporaryDirectory() as scratch:
                root = pathlib.Path(scratch)
                result = self.launcher_run(root, {'vars': variables, 'browser': '#!/usr/bin/env bash\nprintf "%s\\n" "${BREAKPAD_DUMP_LOCATION:-}"\n'}, extra)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), [expected])

    def test_the_app_always_writes_crash_dumps_inside_the_profile_it_opens(self):
        home = {'HOME': '/home/me'}
        inherited = {'BREAKPAD_DUMP_LOCATION': '/home/me/.local/share/ardia-gpui/Chromium/Ardia Crash Reports'}
        cases = [
            ('everyday', (), home, '/home/me/.local/share/ardia-gpui/Chromium'),
            ('scratch', (), {**home, 'ARDIA_DATA_DIR': '/scratch'}, '/scratch/Chromium'),
            ('scratch that inherits the everyday folder', (), {**home, **inherited, 'ARDIA_DATA_DIR': '/scratch'}, '/scratch/Chromium'),
            ('scratch that names the everyday profile', ('--user-data-dir=/home/me/.local/share/ardia-gpui/Chromium',), {**home, 'ARDIA_DATA_DIR': '/scratch'}, '/scratch/Chromium'),
            ('a profile the app refuses', ('--user-data-dir=/one',), {**home, **inherited}, '/home/me/.local/share/ardia-gpui/Chromium'),
            ('config folders never matter', (), {**home, 'ARDIA_CONFIG_HOME': '/a', 'XDG_CONFIG_HOME': '/x'}, '/home/me/.local/share/ardia-gpui/Chromium'),
        ]
        for label, extra, variables, profile in cases:
            with self.subTest(label), tempfile.TemporaryDirectory() as scratch:
                result = self.launcher_run(pathlib.Path(scratch), {'vars': variables, 'hosts_app': True, 'browser': '#!/usr/bin/env bash\nprintf "%s\\n" "${BREAKPAD_DUMP_LOCATION:-}"\n'}, extra)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), [f'{profile}/Ardia Crash Reports'])

    def test_a_launch_without_the_app_or_with_two_data_folders_leaves_its_dumps_where_the_app_never_reads(self):
        everyday = '/home/me/.local/share/ardia-gpui'
        cases = [
            ('headless in the everyday profile', ('--headless', f'--user-data-dir={everyday}/Chromium'), {}, f'{everyday}/Chromium'),
            ('web UI', ('--ardia-shell=webui',), {'ARDIA_DATA_DIR': '/scratch'}, '/home/me/.config/ardia'),
            ('two data folders', (f'--data-dir={everyday}',), {'ARDIA_DATA_DIR': '/scratch'}, f'{everyday}/Chromium'),
        ]
        for label, extra, variables, profile in cases:
            with self.subTest(label), tempfile.TemporaryDirectory() as scratch:
                result = self.launcher_run(pathlib.Path(scratch), {'vars': {'HOME': '/home/me', **variables}, 'hosts_app': True, 'browser': '#!/usr/bin/env bash\nprintf "%s\\n" "${BREAKPAD_DUMP_LOCATION:-}"\n'}, extra)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), [f'{profile}/Crash Reports'])

    @unittest.skipUnless(shutil.which('dpkg-deb'), 'dpkg-deb is required')
    def test_the_deb_installs_under_usr_with_a_setuid_helper_the_policy_and_the_apparmor_profile(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            deb = root / 'ardia.deb'
            self.fake_package(root, sandbox=True, version='0.2.47-nightly.3', deb=deb)
            control = subprocess.run(['dpkg-deb', '-f', str(deb), 'Package', 'Version', 'Architecture'], capture_output=True, text=True, check=True).stdout
            self.assertEqual(control.split(), ['Package:', 'ardia', 'Version:', '0.2.47~nightly.3', 'Architecture:', 'amd64'])
            listing = subprocess.run(['dpkg-deb', '-c', str(deb)], capture_output=True, text=True, check=True).stdout
            entries = {line.split()[-1] if '->' not in line else line.split()[-3]: line.split()[:2] for line in listing.splitlines()}
            self.assertEqual(entries['./usr/lib/ardia/chrome-sandbox'], ['-rwsr-xr-x', 'root/root'])
            self.assertEqual(entries['./usr/lib/ardia/ardia'], ['-rwxr-xr-x', 'root/root'])
            self.assertIn('./usr/share/polkit-1/actions/dev.ardia.linux.policy', entries)
            self.assertIn('./usr/share/ardia/apparmor/ardia', entries)
            self.assertIn('./usr/bin/ardia -> ../lib/ardia/ardia-launch', listing)
            unpacked = root / 'deb'
            subprocess.run(['dpkg-deb', '-x', str(deb), str(unpacked)], check=True)
            self.assertIn('Exec=/usr/bin/ardia %U', (unpacked / 'usr/share/applications/ardia.desktop').read_text())
            self.assertFalse((unpacked / 'usr/share/apparmor.d').exists())
            scripts = root / 'control'
            subprocess.run(['dpkg-deb', '-e', str(deb), str(scripts)], check=True)
            postinst = (scripts / 'postinst').read_text()
            self.assertIn('chmod 4755 "$helper"', postinst)
            self.assertIn('apparmor_parser -r /etc/apparmor.d/ardia', postinst)
            self.assertIn('rm -f /etc/apparmor.d/ardia', (scripts / 'postrm').read_text())
            self.assertIn('update-alternatives --install "/usr/bin/$name" "$name" /usr/bin/ardia 100', postinst)
            self.assertIn('for name in x-www-browser gnome-www-browser', postinst)
            prerm = (scripts / 'prerm').read_text()
            self.assertIn('update-alternatives --remove "$name" /usr/bin/ardia', prerm)
            self.assertIn('if [ "$1" = remove ]; then', prerm)
            self.assertNotIn('deconfigure', prerm)
            for rollback in ('abort-remove', 'abort-deconfigure', 'abort-upgrade'):
                self.assertIn(f'[ "$1" = {rollback} ]', postinst)
            fields = subprocess.run(['dpkg-deb', '-f', str(deb), 'Depends', 'Provides'], capture_output=True, text=True, check=True).stdout
            self.assertIn('Provides: www-browser', fields)
            for package in ('libc6 (>= 2.17)', 'libgtk-3-0t64 | libgtk-3-0', 'libsecret-1-0', 'xdg-utils', 'curl', 'openssl'):
                self.assertIn(package, fields)
            self.assertIn('Upstream-Name: Ardia', (unpacked / 'usr/share/doc/ardia/copyright').read_text())
            with gzip.open(unpacked / 'usr/share/doc/ardia/changelog.gz', 'rt') as changelog:
                self.assertIn('ardia (0.2.47~nightly.3) stable', changelog.read())
            sums = dict(reversed(line.split('  ', 1)) for line in (scripts / 'md5sums').read_text().splitlines())
            self.assertEqual(sums['usr/lib/ardia/ardia'], hashlib.md5((unpacked / 'usr/lib/ardia/ardia').read_bytes()).hexdigest())
            self.assertIn('usr/share/doc/ardia/copyright', sums)
            self.assertFalse([name for name in sums if name.startswith('usr/bin/')])

    @unittest.skipUnless(shutil.which('dpkg-deb'), 'dpkg-deb is required')
    def test_a_deb_needs_a_version(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            with self.assertRaisesRegex(ValueError, 'needs --version'):
                self.fake_package(root, sandbox=True, deb=root / 'ardia.deb')
            self.assertFalse((root / 'ardia.tar.xz').exists())

    def test_the_appimage_carries_no_setuid_helper_runs_the_launcher_and_has_the_type_2_header(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            runtime = root / 'runtime'
            runtime.write_bytes(b'\x7fELF\x02\x01\x01\x00AI\x02' + bytes(500))
            built = {}
            def fake_mksquashfs(command, check, stdout):
                built['app'] = pathlib.Path(command[1])
                built['names'] = sorted(str(path.relative_to(built['app'])) for path in built['app'].rglob('*'))
                built['apprun'] = os.readlink(built['app'] / 'AppRun')
                built['desktop'] = (built['app'] / 'ardia.desktop').read_text()
                pathlib.Path(command[2]).write_bytes(bytes(int(command[4])) + b'squashfs')
            with mock.patch.object(formats.subprocess, 'run', fake_mksquashfs):
                _, package_root = self.fake_package(root, sandbox=True)
                formats.build_appimage(package_root, root / 'Ardia.AppImage', {'runtime': runtime, 'mksquashfs': root / 'mksquashfs'})
            self.assertEqual(built['apprun'], 'lib/ardia/ardia-launch')
            self.assertIn('Exec=AppRun %U', built['desktop'])
            self.assertNotIn('lib/ardia/chrome-sandbox', built['names'])
            self.assertNotIn('install.sh', built['names'])
            self.assertIn('lib/ardia/ardia', built['names'])
            image = (root / 'Ardia.AppImage').read_bytes()
            self.assertEqual(image[8:11], b'AI\x02')
            self.assertTrue(image.endswith(b'squashfs'))
            self.assertTrue(os.access(root / 'Ardia.AppImage', os.X_OK))

    def test_arch_package_installs_the_policy_through_the_installer(self):
        pkgbuild = (REPO / 'scripts/linux/arch/PKGBUILD').read_text()
        self.assertIn("'polkit'", pkgbuild)
        self.assertNotRegex(pkgbuild, r'(^|\s)#')
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            _, package_root = self.fake_package(root)
            srcdir, pkgdir = package_root.parent, root / 'pkg'
            pkgdir.mkdir()
            script = f'set -euo pipefail; source "$1"; srcdir="$2"; pkgdir="$3"; cd "$srcdir"; package'
            result = subprocess.run(['bash', '-c', script, 'pkgbuild', str(REPO / 'scripts/linux/arch/PKGBUILD'), str(srcdir), str(pkgdir)],
                                    capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertTrue((pkgdir / 'usr/share/polkit-1/actions/dev.ardia.linux.policy').is_file())
            self.assertTrue((pkgdir / 'usr/bin/ardia').is_file())
            self.assertTrue((pkgdir / 'usr/lib/ardia/ardia').is_file())
            self.assertEqual((pkgdir / 'usr/lib/ardia/package-manager').read_text(), 'pacman\n')
        if shutil.which('makepkg'):
            with tempfile.TemporaryDirectory() as scratch:
                shutil.copy(REPO / 'scripts/linux/arch/PKGBUILD', scratch)
                info = subprocess.run(['makepkg', '--printsrcinfo'], cwd=scratch, capture_output=True, text=True, timeout=60)
                self.assertEqual(info.returncode, 0, info.stderr)
                self.assertIn('depends = polkit', info.stdout)


if __name__ == '__main__':
    unittest.main()
