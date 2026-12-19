#!/usr/bin/env python3
"""Tests for check_inputs.py on a copy of the engine inputs: --accept never writes a list it could not compute.

Usage: python3 scripts/windows/engine/check_inputs_test.py
"""
import gc
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import warnings
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, '..', '..', '..'))
ACCEPTED = ('accepted-patches.txt', 'accepted-layer-sources.txt')


class AcceptTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._template_scratch = tempfile.mkdtemp(prefix='check-inputs-template-')
        cls.addClassCleanup(shutil.rmtree, cls._template_scratch, True)
        cls._template_root = os.path.join(cls._template_scratch, 'repo')
        shutil.copytree(os.path.join(REPO, 'engine'), os.path.join(cls._template_root, 'engine'), symlinks=True)
        shutil.copytree(HERE, os.path.join(cls._template_root, 'scripts', 'windows', 'engine'), symlinks=True,
                        ignore=shutil.ignore_patterns('__pycache__'))
        for game in ('offline-game', 'offline-game-pipeline'):
            shutil.copytree(os.path.join(REPO, 'apps', 'browser', 'assets', game),
                            os.path.join(cls._template_root, 'apps', 'browser', 'assets', game))

    def _copy_writable(self, rel):
        src = os.path.join(self._template_root, rel)
        dst = os.path.join(self.root, rel)
        if os.path.exists(dst):
            os.unlink(dst)
            shutil.copy2(src, dst)

    def setUp(self):
        self.unclosed = []
        caught = warnings.catch_warnings()
        caught.__enter__()
        self.addCleanup(caught.__exit__, None, None, None)
        warnings.simplefilter('error', ResourceWarning)
        self.addCleanup(setattr, sys, 'unraisablehook', sys.unraisablehook)
        sys.unraisablehook = lambda unraisable: self.unclosed.append(repr(unraisable.exc_value))
        self.scratch = tempfile.mkdtemp(prefix='check-inputs-')
        self.root = os.path.join(self.scratch, 'repo')
        shutil.copytree(self._template_root, self.root, symlinks=True, copy_function=os.link)
        for rel in (
            'engine/engine-key.test-paths',
            'scripts/windows/engine/accepted-patches.txt',
            'scripts/windows/engine/accepted-layer-sources.txt',
            'scripts/windows/engine/accepted-linux-sources.txt',
            'scripts/windows/engine/key-inputs.json',
        ):
            self._copy_writable(rel)
        self.engine = os.path.join(self.root, 'scripts', 'windows', 'engine')

    def tearDown(self):
        shutil.rmtree(self.scratch, ignore_errors=True)
        gc.collect()
        self.assertEqual(self.unclosed, [], 'a file was left open')

    def accepted(self):
        found = {}
        for name in ACCEPTED:
            with open(os.path.join(self.engine, name), 'rb') as f:
                found[name] = f.read()
        return found

    def accept(self):
        result = subprocess.run([sys.executable, '-I', '-X', 'dev', '-W', 'error::ResourceWarning',
                                 os.path.join(self.engine, 'check_inputs.py'), '--accept'],
                                capture_output=True, text=True, env={**os.environ, 'PYTHONDONTWRITEBYTECODE': '1'})
        self.assertNotIn('ResourceWarning', result.stderr)
        return result

    def edit(self, rel, old, new):
        path = os.path.join(self.root, rel)
        with open(path, encoding='utf-8') as f:
            text = f.read()
        self.assertIn(old, text, rel)
        os.unlink(path)
        with open(path, 'w', encoding='utf-8') as f:
            f.write(text.replace(old, new, 1))

    def test_accepting_the_tree_as_it_is_changes_nothing(self):
        before = self.accepted()
        result = self.accept()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.accepted(), before)

    def test_a_series_line_it_cannot_read_writes_nothing(self):
        before = self.accepted()
        self.edit('engine/patches/series', 'chromium chromium-helium-branding.patch\n',
                  'chromium chromium-helium-branding.patch windows\n')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('nothing accepted', result.stdout)
        self.assertEqual(self.accepted(), before)

    def test_a_build_file_it_cannot_read_writes_nothing(self):
        before = self.accepted()
        self.edit('engine/chromium/src/chrome/browser/ardia/BUILD.gn', 'assert(is_mac || is_linux)', 'assert(true)')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('nothing accepted', result.stdout)
        self.assertEqual(self.accepted(), before)

    def test_a_target_whose_sources_replace_the_shared_list_is_refused(self):
        before = self.accepted()
        self.edit('engine/chromium/src/chrome/browser/ardia/BUILD.gn', '  sources = ardia_sources\n',
                  '  sources = [\n    "ac_engine.cc",\n  ]\n')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('only follows', result.stdout)
        self.assertEqual(self.accepted(), before)

    def test_a_target_that_takes_sources_out_is_refused(self):
        before = self.accepted()
        self.edit('engine/chromium/src/chrome/browser/ardia/BUILD.gn', '  sources = ardia_sources\n',
                  '  sources = ardia_sources\n  sources -= [ "ac_zoom.cc" ]\n')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('only follows', result.stdout)
        self.assertEqual(self.accepted(), before)

    def declare(self, edit):
        path = os.path.join(self.engine, 'key-inputs.json')
        with open(path) as f:
            declared = json.load(f)
        edit(declared)
        os.unlink(path)
        with open(path, 'w') as f:
            json.dump(declared, f)

    def test_key_inputs_that_leave_out_the_windows_plan_are_refused(self):
        before = self.accepted()
        self.declare(lambda declared: declared.update(
            trees=[tree for tree in declared['trees'] if tree != 'scripts/windows/engine'] + ['scripts/windows/engine/src'],
            files=declared['files'] + ['scripts/windows/engine/accepted-patches.txt'],
            excluded=['engine/patches/build/tests'], excluded_patterns=[]))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        for path in ('sources scripts/windows/engine/series_win.py', 'sources scripts/windows/engine/04-series.sh',
                     'sources scripts/windows/engine/gn_defines.sh'):
            self.assertIn(path, result.stdout)
        self.assertEqual(self.accepted(), before)

    def test_key_inputs_that_exclude_what_the_build_reads_are_refused(self):
        self.declare(lambda declared: declared['excluded'].append('engine/chromium/src/chrome/browser/ardia'))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('the Windows build reads engine/chromium/src/chrome/browser/ardia/BUILD.gn, which the Windows key does not hash',
                      result.stdout)

    def test_key_inputs_that_hash_the_accepted_lists_or_this_check_are_refused(self):
        lists = [f'scripts/windows/engine/{name}' for name in
                 ('accepted-layer-sources.txt', 'accepted-linux-sources.txt', 'accepted-patches.txt')]
        self.declare(lambda declared: declared.update(
            excluded=[path for path in declared['excluded'] if path != 'scripts/windows/engine/check_inputs.py'],
            excluded_patterns=[pattern for pattern in declared['excluded_patterns'] if 'accepted' not in pattern]))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        for path in ['scripts/windows/engine/check_inputs.py', *lists]:
            self.assertIn(f'the Windows key hashes {path}, which only this check reads', result.stdout)
        self.assertIn('nothing accepted', result.stdout)

    def test_the_accepted_lists_stay_out_of_the_windows_key(self):
        paths = subprocess.run([os.path.join(self.root, 'engine', 'engine-key.sh'), '--platform', 'win', '--paths'],
                               capture_output=True, text=True, cwd=self.root)
        self.assertEqual(paths.returncode, 0, paths.stderr)
        for name in ('accepted-layer-sources.txt', 'accepted-linux-sources.txt', 'accepted-patches.txt'):
            self.assertIn(f':(exclude)scripts/windows/engine/{name}', paths.stdout.split('\n'))
        result = self.accept()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn('which only this check reads', result.stdout)

    def test_the_test_trees_a_layer_copy_carries_stay_out_of_the_windows_key(self):
        paths = subprocess.run([os.path.join(self.root, 'engine', 'engine-key.sh'), '--platform', 'win', '--paths'],
                               capture_output=True, text=True, cwd=self.root)
        self.assertEqual(paths.returncode, 0, paths.stderr)
        for tree in ('engine/chromium/src/chrome/browser/ardia/tests', 'scripts/windows/engine/tests'):
            self.assertIn(f':(exclude,glob){tree}/**', paths.stdout.split('\n'))
        result = self.accept()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn('chrome/browser/ardia/tests/', result.stdout)

    def test_reading_a_test_path_outside_a_whole_layer_copy_is_refused(self):
        test = 'engine/chromium/src/chrome/browser/ardia/tests/test_linux_port.py'
        self.edit('scripts/windows/engine/series_win.py', 'def launch_switches_source():\n',
                  f'def launch_switches_source():\n    open(os.path.join(REPO, "{test}")).close()\n')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f'the Windows build reads {test}, which the Windows key does not hash', result.stdout)

    def test_a_source_windows_compiles_that_a_test_path_names_is_refused(self):
        with open(os.path.join(self.root, 'engine', 'engine-key.test-paths'), 'a') as f:
            f.write('engine/chromium/src/chrome/browser/ardia/ac_autofill.cc\n')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('engine/chromium/src/chrome/browser/ardia/BUILD.gn names engine/chromium/src/chrome/browser/ardia/ac_autofill.cc, '
                      'which engine/engine-key.test-paths leaves out of every engine key', result.stdout)

    def test_an_exclusion_spelled_with_dot_is_judged_as_the_key_reads_it(self):
        self.declare(lambda declared: declared['excluded'].append('./scripts/windows/engine/src'))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('the Windows build reads scripts/windows/engine/src/ardia/win/', result.stdout)

    def test_excluding_a_script_a_build_step_sources_is_refused(self):
        self.declare(lambda declared: declared['excluded'].extend(
            ['engine/patches/build/game-resource.sh', 'scripts/windows/engine/gn_defines.sh']))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('runs or sources engine/patches/build/game-resource.sh', result.stdout)
        self.assertIn('runs or sources scripts/windows/engine/gn_defines.sh', result.stdout)

    def test_a_build_step_cannot_hide_a_script_outside_the_sparse_checkout(self):
        self.edit('scripts/windows/engine/04-series.sh', 'set -euo pipefail', 'set -euo pipefail\nsource "$AC_REPO/extra.sh"')
        path = os.path.join(self.root, 'extra.sh')
        with open(path, 'w') as f:
            f.write('true\n')
        for args in (('init', '-q'), ('add', 'extra.sh'), ('update-index', '--skip-worktree', 'extra.sh')):
            subprocess.run(['git', *args], cwd=self.root, check=True)
        os.unlink(path)
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('runs or sources extra.sh', result.stdout)

    def test_a_skipped_script_in_a_keyed_tree_still_exposes_transitive_unkeyed_scripts(self):
        self.edit(
            'scripts/windows/engine/04-series.sh',
            'set -euo pipefail',
            'set -euo pipefail\nsource "$AC_REPO/engine/patches/build/outer.sh"',
        )
        outer = os.path.join(self.root, 'engine/patches/build/outer.sh')
        hidden = os.path.join(self.root, 'hidden.sh')
        with open(outer, 'w') as f:
            f.write('source "$AC_REPO/hidden.sh"\n')
        with open(hidden, 'w') as f:
            f.write('true\n')
        for args in (
            ('init', '-q'),
            ('add', 'engine/patches/build/outer.sh', 'hidden.sh'),
            ('update-index', '--skip-worktree', 'engine/patches/build/outer.sh', 'hidden.sh'),
        ):
            subprocess.run(['git', *args], cwd=self.root, check=True)
        os.unlink(outer)
        os.unlink(hidden)
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('runs or sources hidden.sh', result.stdout)

    def test_a_build_step_cannot_hide_an_unkeyed_directory_outside_the_sparse_checkout(self):
        self.edit('scripts/windows/engine/04-series.sh', 'set -euo pipefail', 'set -euo pipefail\nls "$AC_REPO/unkeyed_dir"')
        folder = os.path.join(self.root, 'unkeyed_dir', 'nested')
        os.makedirs(folder, exist_ok=True)
        leaf = os.path.join(folder, 'item.txt')
        with open(leaf, 'w') as f:
            f.write('data\n')
        for args in (
            ('init', '-q'),
            ('add', 'unkeyed_dir/nested/item.txt'),
            ('update-index', '--skip-worktree', 'unkeyed_dir/nested/item.txt'),
        ):
            subprocess.run(['git', *args], cwd=self.root, check=True)
        shutil.rmtree(os.path.join(self.root, 'unkeyed_dir'))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('runs or sources unkeyed_dir', result.stdout)

    def test_a_new_file_series_win_reads_must_be_in_the_key(self):
        self.edit('scripts/windows/engine/series_win.py', 'def launch_switches_source():\n',
                  'def launch_switches_source():\n    open(os.path.join(REPO, "README.md")).close()\n')
        with open(os.path.join(self.root, 'README.md'), 'w') as f:
            f.write('readme\n')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('the Windows build reads README.md, which the Windows key does not hash', result.stdout)

    def test_key_inputs_that_drop_a_resource_list_the_branding_reads_are_refused(self):
        self.declare(lambda declared: declared['resource_lists'].remove('scripts/windows/engine/ardia_resources_win.txt'))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('03-helium.py brands with scripts/windows/engine/ardia_resources_win.txt, which resource_lists does not name',
                      result.stdout)

    def test_key_inputs_that_exclude_the_offline_game_assets_are_refused(self):
        self.declare(lambda declared: declared['excluded'].append('apps/browser/assets/offline-game/assets'))
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('the Windows build reads apps/browser/assets/offline-game/assets/manifest.js, which the Windows key does not hash',
                      result.stdout)

    def test_the_observation_leaves_no_scratch_tree(self):
        scratch = tempfile.mkdtemp(prefix='check-inputs-tmp-')
        self.addCleanup(shutil.rmtree, scratch, True)
        result = subprocess.run([sys.executable, '-I', os.path.join(self.engine, 'check_inputs.py')], capture_output=True,
                                text=True, env={**os.environ, 'PYTHONDONTWRITEBYTECODE': '1', 'TMPDIR': scratch})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(os.listdir(scratch), [])

    def test_a_series_line_for_linux_and_win_still_reaches_windows(self):
        before = self.accepted()
        self.edit('engine/patches/series', 'chromium chromium-helium-branding.patch\n',
                  'chromium chromium-helium-branding.patch linux,win\n')
        result = self.accept()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.accepted(), before)

    def test_a_series_line_for_linux_alone_leaves_windows(self):
        self.edit('engine/patches/series', 'chromium chromium-helium-branding.patch\n',
                  'chromium chromium-helium-branding.patch linux\n')
        result = self.accept()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn('chromium-helium-branding.patch', self.accepted()['accepted-patches.txt'].decode().split())

    def test_a_linux_line_that_names_win_reaches_windows_at_its_place(self):
        self.edit('engine/patches/series', 'chromium chromium-linux-page-status.patch linux,win\n',
                  'chromium chromium-linux-page-status.patch linux\n')
        result = self.accept()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        without = self.accepted()['accepted-patches.txt'].decode().split()
        self.assertNotIn('chromium-linux-page-status.patch', without)
        self.edit('engine/patches/series', 'chromium chromium-linux-page-status.patch linux\n',
                  'chromium chromium-linux-page-status.patch linux,win\n')
        result = self.accept()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        taken = self.accepted()['accepted-patches.txt'].decode().split()
        self.assertEqual(taken.index('chromium-linux-page-status.patch') + 1, taken.index('chromium-linux-wheel-zoom.patch'))

    def test_a_skip_or_take_line_in_series_win_is_refused(self):
        for line in ('skip chromium-embedder-discard-veto.patch\n', 'take chromium-linux-page-status.patch\n'):
            with self.subTest(line=line):
                before = self.accepted()
                self.edit('scripts/windows/engine/series-win', 'chromium chromium-win-rtl-unittest-domsub.patch\n',
                          line + 'chromium chromium-win-rtl-unittest-domsub.patch\n')
                result = self.accept()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('expected a `chromium` or `layer` line', result.stdout)
                self.assertEqual(self.accepted(), before)
                self.edit('scripts/windows/engine/series-win', line, '')

    def test_a_series_layer_for_win_is_refused_until_windows_runs_series_layers(self):
        before = self.accepted()
        self.edit('engine/patches/series', 'layer engine/ardiacore-linux linux\n', 'layer engine/ardiacore-linux linux,win\n')
        result = self.accept()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('runs no series layer', result.stdout)
        self.assertEqual(self.accepted(), before)


class SelectorTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, HERE)
        cls.addClassCleanup(sys.path.remove, HERE)
        import series_win
        cls.build = series_win

    def test_series_lines_take_all_and_win_lines(self):
        text = ''.join(f'chromium {name}.patch {tag}\n'.replace(' all\n', '\n') for name, tag in (
            ('shared', 'all'), ('mac', 'mac'), ('linux', 'linux'), ('win', 'win'), ('desktop', 'linux,win'),
            ('posix', 'mac,linux'), ('every', 'mac,linux,win')))
        self.assertEqual(self.build.series_lines(text, 'series'),
                         ['shared.patch', 'win.patch', 'desktop.patch', 'every.patch'])
        self.assertEqual(len(self.build.series_lines(text, 'series', self.build.SERIES_TAGS)), 7)

    def test_series_lines_refuse_a_selector_they_cannot_read(self):
        for tag in ('windows', 'linux,', ',win', 'linux,linux', 'all,win', 'Linux'):
            with self.subTest(tag=tag), self.assertRaisesRegex(self.build.InputError, 'unknown platform'):
                self.build.series_lines(f'chromium x.patch {tag}\n', 'series')

    def test_windows_takes_a_condition_by_the_platforms_it_names(self):
        for condition, taken in (('is_win', True), ('is_mac', False), ('is_linux', False), ('!is_win', False),
                                 ('!is_mac', True), ('!is_linux', True), ('is_linux || is_win', True),
                                 ('is_mac || is_linux', False), ('!(is_mac || is_linux)', True), ('!is_mac && !is_linux', True),
                                 ('is_win && !is_mac', True), ('is_linux && is_win', False), (' ( is_win ) ', True)):
            with self.subTest(condition=condition):
                self.assertIs(self.build.windows_takes(condition), taken)
        for condition in ('use_ozone', 'is_win && use_ozone', 'is_win ||', '(is_win', 'is_win)', 'is_win == true', ''):
            with self.subTest(condition=condition):
                self.assertIsNone(self.build.windows_takes(condition))

    def test_windows_sources_follow_platform_sets(self):
        text = ('ardia_sources = [\n  "shared.cc",\n]\n\n'
                'if (is_linux || is_win) {\n  ardia_sources += [\n    "desktop.cc",\n  ]\n}\n\n'
                'if (!is_mac) {\n  ardia_sources += [\n    "not_mac.cc",\n  ]\n}\n\n'
                'if (is_mac || is_linux) {\n  ardia_sources += [\n    "posix.cc",\n  ]\n}\n\n'
                'source_set("ardia") {\n  sources = ardia_sources\n}\n')
        self.assertEqual(self.build.windows_sources(text), ['shared.cc', 'desktop.cc', 'not_mac.cc'])
        with self.assertRaisesRegex(self.build.InputError, "can't tell whether it takes `if \\(is_win && use_ozone\\)`"):
            self.build.windows_sources(text.replace('is_linux || is_win', 'is_win && use_ozone'))

    def test_windows_sources_read_a_condition_wrapped_over_lines(self):
        block = 'if ({}) {{\n  ardia_sources += [\n    "{}",\n  ]\n}}\n\n'
        text = ('ardia_sources = [\n  "shared.cc",\n]\n\n'
                + block.format('is_mac ||\n    is_linux', 'posix.cc')
                + block.format('is_linux ||\n    is_win', 'desktop.cc')
                + block.format('!(is_mac ||\n      is_linux)', 'neither.cc')
                + 'source_set("ardia") {\n  sources = ardia_sources\n}\n')
        self.assertEqual(self.build.windows_sources(text), ['shared.cc', 'desktop.cc', 'neither.cc'])

    def test_windows_sources_read_any_layout_of_a_block(self):
        tail = 'source_set("ardia") {\n  sources = ardia_sources\n}\n'
        for text in ('if (is_win) { ardia_sources += [ "x.cc" ] }\n',
                     'if (is_win)\n{\n  ardia_sources += [\n    "x.cc",\n  ]\n}\n',
                     'if (is_win) {\n  ardia_sources += [ "x.cc" ]  # }\n}\n'):
            with self.subTest(text=text):
                self.assertEqual(self.build.windows_sources(text + tail), ['x.cc'])

    def test_windows_sources_follow_else_branches_wrapped_after_a_closing_brace(self):
        text = ('if (is_mac) {\n  ardia_sources += [ "mac.cc" ]\n}\n'
                'else if (is_linux ||\n         is_mac) {\n  ardia_sources += [ "linux.cc" ]\n}\n'
                'else {\n  ardia_sources += [ "other.cc" ]\n}\n\n'
                'if (is_linux || is_win) {\n  ardia_sources += [ "desktop.cc" ]\n} else {\n  ardia_sources += [ "mac_only.cc" ]\n}\n\n'
                'if (is_win) {\n  ardia_sources += [ "first.cc" ]\n} else if (!is_mac) {\n  ardia_sources += [ "second.cc" ]\n}\n\n'
                'source_set("ardia") {\n  sources = ardia_sources\n}\n')
        self.assertEqual(self.build.windows_sources(text), ['other.cc', 'desktop.cc', 'first.cc'])

    def test_windows_sources_ignore_braces_and_quotes_in_comments_and_strings(self):
        text = ('ardia_sources = [\n  "shared.cc",\n]\n\n'
                'if (is_mac) {\n  # {\n  ardia_sources += [ "mac.cc" ]\n  marker = "{ ( \\" }"\n}\n\n'
                'if (is_linux) {\n  # }\n  ardia_sources += [ "linux.cc" ]\n}\n\n'
                'ardia_sources += [ "later.cc" ]\n\n'
                'source_set("ardia") {\n  sources = ardia_sources\n}\n')
        self.assertEqual(self.build.windows_sources(text), ['shared.cc', 'later.cc'])

    def test_windows_sources_refuse_what_they_cannot_follow(self):
        tail = 'source_set("ardia") {\n  sources = ardia_sources\n}\n'
        for text, message in (
                ('if (is_mac ||\n', 'the end of the file'),
                ('if (is_win) {\n  ardia_sources += [ "x.cc" ]\n', 'a block that never closes'),
                ('}\n', 'closes nothing'),
                ('if (is_mac && marker == "(" ||\n    is_win) {\n}\n', "can't tell whether it takes `if \\(is_mac && marker == \"\\(\" \\|\\|\n    is_win\\)`"),
                ('if (is_win) {\n} else if (use_ozone) {\n}\n', "can't tell whether it takes `if \\(use_ozone\\)`"),
                ('ardia_sources += some_list\n', 'with anything but a list of names'),
                ('ardia_sources -= [ "x.cc" ]\n', 'taken out of the list'),
                ('else {\n}\n', 'a statement starting with `else`'),
                ('marker = "unterminated\n', "a character it can't read")):
            with self.subTest(text=text), self.assertRaisesRegex(self.build.InputError, message):
                self.build.windows_sources(text + tail)

    def test_an_assignment_to_ardia_sources_replaces_the_list(self):
        text = ('ardia_sources = [ "old.cc" ]\n'
                'if (is_win) {\n  ardia_sources = [ "new.cc" ]\n}\n'
                'if (is_mac) {\n  ardia_sources = [ "mac.cc" ]\n}\n'
                'ardia_sources += [ "more.cc" ]\n'
                'source_set("ardia") {\n  sources = ardia_sources\n  sources += [ "own.cc" ]\n}\n')
        self.assertEqual(self.build.windows_sources(text), ['new.cc', 'more.cc', 'own.cc'])

    def test_windows_sources_refuse_a_source_spelled_with_dollar_or_backslash(self):
        tail = 'source_set("ardia") {\n  sources = ardia_sources\n}\n'
        for text in ('ardia_sources = [ "desktop.c$0x63" ]\n', 'ardia_sources = [ "${stem}.cc" ]\n',
                     'ardia_sources = [ "desk\\$top.cc" ]\n',
                     'ardia_sources = []\nsource_set("x") {\n  sources += [ "$unit" ]\n}\n'):
            with self.subTest(text=text), self.assertRaisesRegex(self.build.InputError, 'spelled with'):
                self.build.windows_sources(text + tail)

    def test_brackets_that_do_not_pair_fail_cleanly(self):
        tail = 'source_set("ardia") {\n  sources = ardia_sources\n}\n'
        for text in ('print([)\n', 'print({)\n', 'if (is_win && (is_mac]) {\n}\n'):
            with self.subTest(text=text), self.assertRaisesRegex(self.build.InputError, 'to close a bracket'):
                self.build.windows_sources(text + tail)

    def test_the_windows_build_file_keeps_a_line_it_cannot_cut_to_one_entry(self):
        real = self.build.build_text
        line = 'if (is_win) { ardia_sources += [ "desktop.cc" ] } else { ardia_sources += [ "desktop.mm" ] }\n'
        self.addCleanup(setattr, self.build, 'build_text', real)
        self.build.build_text = lambda: real().replace('source_set("ardia") {\n', line + '\nsource_set("ardia") {\n', 1)
        with self.assertRaisesRegex(self.build.InputError, 'this line holds more than one entry'):
            self.build.ardia_build_file()
        self.build.build_text = lambda: real().replace(
            'source_set("ardia") {\n', 'if (is_win) {\n  ardia_sources += [ "desktop.cc" ]\n} else {\n  ardia_sources += [\n'
            '    "desktop.mm",\n  ]\n}\n\nsource_set("ardia") {\n', 1)
        generated = self.build.ardia_build_file()
        self.assertNotIn('desktop.mm', generated)
        self.assertIn('desktop.cc', self.build.windows_sources(generated))

    def test_ardia_sources_changed_inside_a_call_block_is_refused(self):
        tail = 'source_set("ardia") {\n  sources = ardia_sources\n}\n'
        for text in ('ardia_sources = [ "outer.cc" ]\ngroup("local") {\n  ardia_sources = [ "inner.cc" ]\n}\n',
                     'ardia_sources = [ "outer.cc" ]\ntemplate("t") {\n  if (is_win) {\n    ardia_sources += [ "inner.cc" ]\n  }\n}\n',
                     'ardia_sources = [ "outer.cc" ]\nlocal = {\n  ardia_sources = [ "inner.cc" ]\n}\n'):
            with self.subTest(text=text), self.assertRaisesRegex(self.build.InputError, 'a scope of its own'):
                self.build.windows_sources(text + tail)
        self.assertEqual(self.build.windows_sources('ardia_sources = [ "outer.cc" ]\ngroup("local") {\n  deps = []\n}\n' + tail),
                         ['outer.cc'])

    def test_sources_written_inside_a_foreach_loop_are_refused(self):
        head = 'ardia_sources = [ "shared.cc" ]\n'
        for body in ('  sources += [ "ac_passwords_page.cc" ]\n',
                     '  if (is_win) {\n    sources += [ "ac_passwords_page.cc" ]\n  }\n',
                     '  sources = ardia_sources\n',
                     '  sources -= [ "shared.cc" ]\n'):
            text = f'{head}source_set("ardia") {{\n  sources = ardia_sources\n  foreach(item, []) {{\n  {body}  }}\n}}\n'
            with self.subTest(body=body), self.assertRaisesRegex(self.build.InputError, 'inside a `foreach\\(...\\)` loop'):
                self.build.windows_sources(text)
        nested = f'{head}if (is_win) {{\n  foreach(item, []) {{\n    sources += [ "ac_passwords_page.cc" ]\n  }}\n}}\n'
        with self.assertRaisesRegex(self.build.InputError, 'inside a `foreach\\(...\\)` loop'):
            self.build.windows_sources(nested + 'source_set("ardia") {\n  sources = ardia_sources\n}\n')
        reading = f'{head}source_set("ardia") {{\n  sources = ardia_sources\n  foreach(item, sources) {{\n    print(item)\n  }}\n}}\n'
        self.assertEqual(self.build.windows_sources(reading), ['shared.cc'])

    def test_clearing_ardia_sources_then_listing_it_again_passes_the_rewrite_and_the_reader(self):
        real = self.build.build_text
        self.addCleanup(setattr, self.build, 'build_text', real)
        self.build.build_text = lambda: real().replace(
            'source_set("ardia") {\n',
            'ardia_sources = []\nardia_sources = [\n  "ac_zoom.cc",\n  "pip/ac_pip_mac.mm",\n  "ac_shared.cc",\n]\n\n'
            'source_set("ardia") {\n', 1)
        generated = self.build.ardia_build_file()
        self.assertEqual(
            self.build.windows_sources(generated),
            ['ac_zoom.cc', 'ac_shared.cc', 'ac_reauth.cc', 'ac_cli_control_file_policy.h'],
        )
        self.build.build_text = lambda: real().replace('ardia_sources = [\n', 'shared_sources = [\n', 1)
        with self.assertRaisesRegex(self.build.InputError, 'needs the shared source list'):
            self.build.ardia_build_file()

    def test_series_lines_refuse_every_spelling_of_a_series_layer_for_windows(self):
        for line in ('layer engine/extra', 'layer engine/extra all', 'layer engine/extra win', 'layer engine/extra linux,win',
                     'layer engine/extra mac,linux,win'):
            with self.subTest(line=line), self.assertRaisesRegex(self.build.InputError, 'runs no series layer yet but engine/chromium'):
                self.build.series_lines(f'{line}\n', 'series')
        for line in ('layer engine/chromium', 'layer engine/chromium all', 'layer engine/ardiacore mac',
                     'layer engine/ardiacore-linux linux', 'layer engine/extra mac,linux'):
            with self.subTest(line=line):
                self.assertEqual(self.build.series_lines(f'{line}\n', 'series'), [])


class GnDefinesTest(unittest.TestCase):
    def eval_gn_defines(self, script, extra_env=None, extra_args=(), config_dir=HERE):
        with tempfile.TemporaryDirectory(prefix='win-gn-defines-') as cb:
            env = {k: v for k, v in os.environ.items()
                   if k not in (
                       'WIN_CPU', 'AC_PGO_PHASE', 'AC_PGO_DATA', 'GN_OUT_CONFIGS',
                       'GN_DEFINES', 'AC_REPO', 'AC_CHROMIUM_BUILD', 'AC_TARGET_OS', 'AC_TARGET_CPU',
                   )}
            env['AC_REPO'] = REPO
            env['AC_CHROMIUM_BUILD'] = cb
            if extra_env:
                env.update(extra_env)
            return subprocess.run(['bash', '-c', script, 'bash', config_dir, *extra_args], env=env, text=True, capture_output=True)

    def test_desktop_gn_defines_enable_official_pgo_and_thin_lto(self):
        targets = [(platform, cpu) for platform in ('mac', 'linux', 'win') for cpu in ('x64', 'arm64')]
        for platform, cpu in [*targets, ('win', None)]:
            with self.subTest(platform=platform, cpu=cpu):
                if platform == 'win':
                    config_dir = HERE
                    extra = {'WIN_CPU': cpu} if cpu else {}
                else:
                    config_dir = os.path.join(REPO, 'engine', 'patches', 'build')
                    extra = {'AC_TARGET_OS': platform, 'AC_TARGET_CPU': cpu}
                result = self.eval_gn_defines(
                    'set -euo pipefail; source "$1/env.sh"; source "$1/gn_defines.sh"; '
                    'printf "%s\\n" "${_gn_args[@]}"; '
                    '"$2" -c \'import os; print("EXPORTED_GN_DEFINES=" + os.environ["GN_DEFINES"])\'',
                    extra,
                    extra_args=(sys.executable,), config_dir=config_dir,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                lines = result.stdout.splitlines()
                gn_defines_line = lines.pop()
                self.assertEqual(gn_defines_line, 'EXPORTED_GN_DEFINES=' + ' '.join(lines))
                args = lines
                names = [arg.split('=', 1)[0] for arg in args]
                self.assertEqual(len(names), len(set(names)), 'duplicate GN arg emitted')
                for expected in (
                    'is_official_build=true',
                    'chrome_pgo_phase=2',
                    f'target_os="{platform}"',
                    f'target_cpu="{cpu or "x64"}"',
                    'enable_widevine=true',
                    'proprietary_codecs=true',
                    'ffmpeg_branding="Chrome"',
                    'is_debug=false',
                    'dcheck_always_on=false',
                    'is_component_build=false',
                    'symbol_level=0',
                    'blink_symbol_level=0',
                    'v8_symbol_level=0',
                    'enable_resource_allowlist_generation=false',
                ):
                    self.assertIn(expected, args)
                if platform == 'win':
                    for expected in ('enable_cdm_host_verification=false', 'enable_cdm_storage_id=true',
                                     'enable_rlz=true', 'enable_swiftshader=false'):
                        self.assertIn(expected, args)
                flags = dict(arg.split('=', 1) for arg in args)
                for key in ('is_clang', 'use_lld', 'use_thin_lto', 'thin_lto_enable_optimizations'):
                    self.assertEqual(flags.get(key, 'true'), 'true', f'{platform} overrides {key}')

    def test_windows_gn_defines_preserves_pgo_phase_overrides_and_propagates_errors(self):
        phase1 = self.eval_gn_defines(
            'set -euo pipefail; source "$1/env.sh"; GN_OUT_CONFIGS=PGO_win_x64 AC_PGO_PHASE=1 source "$1/gn_defines.sh"; '
            'printf "%s\\n" "${_gn_args[@]}"',
        )
        self.assertEqual(phase1.returncode, 0, phase1.stderr)
        phase1_args = phase1.stdout.splitlines()
        self.assertIn('is_official_build=true', phase1_args)
        self.assertIn('chrome_pgo_phase=1', phase1_args)
        self.assertNotIn('chrome_pgo_phase=2', phase1_args)
        self.assertNotIn('use_thin_lto=false', phase1_args)

        with tempfile.TemporaryDirectory(prefix='win-pgo-test-') as pgo_dir:
            pgo_path = os.path.join(pgo_dir, 'win.profdata')
            with open(pgo_path, 'wb') as pgo_file:
                pgo_file.write(b'\xfflprofi\x81' + b'\x00' * 16)

            phase2_missing = self.eval_gn_defines(
                'source "$1/env.sh"; GN_OUT_CONFIGS=PGO_win_x64 AC_PGO_PHASE=2 source "$1/gn_defines.sh"',
            )
            self.assertEqual(phase2_missing.returncode, 64)
            self.assertIn('AC_PGO_DATA needs an absolute path', phase2_missing.stderr)

            phase2_ok = self.eval_gn_defines(
                'set -euo pipefail; source "$1/env.sh"; GN_OUT_CONFIGS=PGO_win_x64 AC_PGO_PHASE=2 '
                'AC_PGO_DATA="$2" source "$1/gn_defines.sh"; printf "%s\\n" "${_gn_args[@]}"',
                extra_args=(pgo_path,),
            )
            self.assertEqual(phase2_ok.returncode, 0, phase2_ok.stderr)
            phase2_args = phase2_ok.stdout.splitlines()
            self.assertIn('chrome_pgo_phase=2', phase2_args)
            self.assertIn(f'pgo_data_path="{pgo_path}"', phase2_args)

        rejected = self.eval_gn_defines(
            'source "$1/env.sh"; AC_PGO_PHASE=1 source "$1/gn_defines.sh"',
        )
        self.assertEqual(rejected.returncode, 64)
        self.assertIn('needs an out dir of its own', rejected.stderr)

    def run_package_win(self, tmp, cpu, args_gn_text, write_stamp=False, chrome_dll=b'MZ-dll'):
        src = os.path.join(tmp, 'src')
        out = f'out/Release_GN_win_{cpu}'
        work = os.path.join(tmp, 'work')
        out_dir = os.path.join(src, out)
        os.makedirs(os.path.join(src, 'chrome/tools/build'), exist_ok=True)
        os.makedirs(out_dir, exist_ok=True)
        os.makedirs(work, exist_ok=True)
        with open(os.path.join(out_dir, 'chrome.exe'), 'wb') as f:
            f.write(b'MZ-exe')
        with open(os.path.join(out_dir, 'chrome.dll'), 'wb') as f:
            f.write(chrome_dll)
        if args_gn_text is not None:
            mode = 'wb' if isinstance(args_gn_text, bytes) else 'w'
            kwargs = {} if isinstance(args_gn_text, bytes) else {'encoding': 'utf-8'}
            with open(os.path.join(out_dir, 'args.gn'), mode, **kwargs) as f:
                f.write(args_gn_text)
        if write_stamp:
            stamp_result = subprocess.run(
                [
                    sys.executable, os.path.join(HERE, 'package_win.py'),
                    '--write-build-stamp', '--src', src, '--out', out, '--cpu', cpu,
                ],
                capture_output=True, text=True,
            )
            self.assertEqual(stamp_result.returncode, 0, stamp_result.stdout + stamp_result.stderr)
        with open(os.path.join(src, 'chrome/tools/build/make_zip.py'), 'w', encoding='utf-8') as f:
            f.write(
                'import sys, zipfile\n'
                'with zipfile.ZipFile(sys.argv[3], "w") as z:\n'
                '    z.writestr("chrome-win/chrome.exe", b"MZ-exe")\n'
                '    z.writestr("chrome-win/chrome.dll", b"MZ-dll")\n'
            )
        config = os.path.join(work, 'archive_config.json')
        with open(config, 'w', encoding='utf-8') as f:
            json.dump({'archive_datas': [{'files': ['chrome.exe', 'chrome.dll']}]}, f)
        deps = os.path.join(work, 'runtime_deps.txt')
        with open(deps, 'w', encoding='utf-8') as f:
            f.write('./chrome.exe\n./chrome.dll\n')
        out_zip = os.path.join(tmp, f'ardia-chromium-win-{cpu}.zip')
        result = subprocess.run(
            [
                sys.executable, os.path.join(HERE, 'package_win.py'),
                '--src', src, '--out', out, '--config', config, '--runtime-deps', deps,
                '--work', work, '--zip', out_zip, '--cpu', cpu,
                '--chromium', '159.0.8154.58', '--helium', '0.23.1',
            ],
            capture_output=True, text=True,
        )
        return result, out_zip, config, work, out_dir

    def test_package_win_writes_official_build_run_txt(self):
        for cpu, expect_emulated in (('x64', True), ('arm64', False)):
            with self.subTest(cpu=cpu), tempfile.TemporaryDirectory(prefix='pkg-win-test-') as tmp:
                generated = self.eval_gn_defines(
                    'set -euo pipefail; source "$1/env.sh"; source "$1/gn_defines.sh"; printf "%s\\n" "${_gn_args[@]}" | sort',
                    {'WIN_CPU': cpu},
                )
                self.assertEqual(generated.returncode, 0, generated.stderr)
                result, out_zip, _, _, _ = self.run_package_win(tmp, cpu, generated.stdout, write_stamp=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                with zipfile.ZipFile(out_zip) as z:
                    run_txt = z.read('chrome-win/RUN.txt').decode('utf-8')
                self.assertIn('Official build (ThinLTO, PGO). Nothing in it is signed:', run_txt)
                self.assertNotIn('Not an official build', run_txt)
                self.assertEqual('runs under emulation' in run_txt, expect_emulated)

        with tempfile.TemporaryDirectory(prefix='pkg-win-comment-test-') as tmp:
            args_gn = (
                'target_os = "win" # comment\n'
                'target_cpu = "x64"\n'
                'branding_file_path = "a\\"#b" # inline hash\n'
                'is_official_build = true\n'
                'chrome_pgo_phase = 2\n'
                'use_thin_lto = true\n'
            )
            result, out_zip, _, _, _ = self.run_package_win(tmp, 'x64', args_gn, write_stamp=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertTrue(os.path.exists(out_zip))

    def test_package_win_rejects_stale_or_mismatched_gn_args(self):
        cases = (
            (
                'stale_non_official',
                'x64',
                'target_os="win"\ntarget_cpu="x64"\nis_official_build=false\nchrome_pgo_phase=0\nuse_thin_lto=false\n',
                True,
                (
                    'is_official_build=false',
                    'chrome_pgo_phase=0',
                    'use_thin_lto=false',
                    'WIN_CPU=x64',
                    'scripts/agent/locked chromium --',
                    'TARGETS=chrome',
                ),
            ),
            (
                'missing_args_gn',
                'x64',
                None,
                False,
                ('cannot read', 'WIN_CPU=x64', 'TARGETS=chrome'),
            ),
            (
                'invalid_utf8_args_gn',
                'x64',
                b'is_official_build=\xff\xfe\n',
                False,
                ('cannot read', 'WIN_CPU=x64', 'TARGETS=chrome'),
            ),
            (
                'cpu_mismatch',
                'arm64',
                'target_os="win"\ntarget_cpu="x64"\nis_official_build=true\nchrome_pgo_phase=2\n',
                False,
                ('target_cpu="x64"', 'expected "arm64"', 'WIN_CPU=arm64', 'TARGETS=chrome'),
            ),
            (
                'duplicate_arg',
                'x64',
                'target_os="win"\ntarget_cpu="x64"\nis_official_build=false\nis_official_build=true\nchrome_pgo_phase=2\n',
                False,
                ('duplicate GN arg is_official_build',),
            ),
            (
                'scoped_block_rejected',
                'x64',
                'target_os="win"\ntarget_cpu="x64"\nis_official_build=true\nchrome_pgo_phase=2\nif (true) {\n  use_thin_lto=false\n}\n',
                False,
                ('unsupported GN statement',),
            ),
            (
                'same_line_smuggled_assignment_rejected',
                'x64',
                'target_os="win"\ntarget_cpu="x64"\nis_official_build=true\nchrome_pgo_phase=2\nfoo=1 use_thin_lto=false\n',
                False,
                ('unsupported GN assignment',),
            ),
            (
                'import_rejected',
                'x64',
                'import("//override.gni")\ntarget_os="win"\ntarget_cpu="x64"\nis_official_build=true\nchrome_pgo_phase=2\n',
                False,
                ('unsupported GN statement',),
            ),
            (
                'missing_build_stamp',
                'x64',
                'target_os="win"\ntarget_cpu="x64"\nis_official_build=true\nchrome_pgo_phase=2\n',
                False,
                ('missing or unreadable build stamp', 'WIN_CPU=x64', 'TARGETS=chrome'),
            ),
        )
        for name, cpu, args_gn_text, write_stamp, expected_tokens in cases:
            with self.subTest(case=name), tempfile.TemporaryDirectory(prefix='pkg-win-reject-') as tmp:
                prior_zip = os.path.join(tmp, f'ardia-chromium-win-{cpu}.zip')
                work_dir = os.path.join(tmp, 'work')
                os.makedirs(work_dir, exist_ok=True)
                stage_zip = os.path.join(work_dir, 'chrome-win.zip')
                with open(prior_zip, 'wb') as f:
                    f.write(b'prior-zip')
                with open(stage_zip, 'wb') as f:
                    f.write(b'prior-stage')
                result, out_zip, config, _, _ = self.run_package_win(tmp, cpu, args_gn_text, write_stamp=write_stamp)
                self.assertNotEqual(result.returncode, 0)
                with open(out_zip, 'rb') as f:
                    self.assertEqual(f.read(), b'prior-zip')
                with open(stage_zip, 'rb') as f:
                    self.assertEqual(f.read(), b'prior-stage')
                with open(config, encoding='utf-8') as f:
                    self.assertEqual(json.load(f), {'archive_datas': [{'files': ['chrome.exe', 'chrome.dll']}]})
                for token in expected_tokens:
                    self.assertIn(token, result.stderr)

        with tempfile.TemporaryDirectory(prefix='pkg-win-tamper-') as tmp:
            official = 'target_os="win"\ntarget_cpu="x64"\nis_official_build=true\nchrome_pgo_phase=2\n'
            result, out_zip, config, work, out_dir = self.run_package_win(tmp, 'x64', official, write_stamp=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            with open(out_zip, 'wb') as f:
                f.write(b'prior-zip')
            with open(os.path.join(out_dir, 'chrome.dll'), 'wb') as f:
                f.write(b'MZ-old-dll')
            tampered = subprocess.run(
                [
                    sys.executable, os.path.join(HERE, 'package_win.py'),
                    '--src', os.path.join(tmp, 'src'), '--out', 'out/Release_GN_win_x64',
                    '--config', config, '--runtime-deps', os.path.join(work, 'runtime_deps.txt'),
                    '--work', work, '--zip', out_zip, '--cpu', 'x64',
                    '--chromium', '159.0.8154.58', '--helium', '0.23.1',
                ],
                capture_output=True, text=True,
            )
            self.assertNotEqual(tampered.returncode, 0)
            self.assertIn('chrome_dll_sha256 mismatch', tampered.stderr)
            self.assertIn('TARGETS=chrome', tampered.stderr)
            with open(out_zip, 'rb') as f:
                self.assertEqual(f.read(), b'prior-zip')

    def test_step2_step5_package_lifecycle_rejects_default_target_and_cancelled_builds(self):
        with tempfile.TemporaryDirectory(prefix='win-lifecycle-') as tmp:
            cb = os.path.join(tmp, 'cb')
            locks = os.path.join(tmp, 'locks')
            depot = os.path.join(cb, 'depot_tools')
            src = os.path.join(cb, 'chromium_git', 'chromium', 'src')
            out_rel = 'out/Release_GN_win_x64'
            out_dir = os.path.join(src, out_rel)
            work = os.path.join(tmp, 'work')
            os.makedirs(locks, exist_ok=True)
            os.makedirs(depot, exist_ok=True)
            os.makedirs(os.path.join(src, 'chrome/tools/build'), exist_ok=True)
            os.makedirs(os.path.join(src, 'components/neterror/resources/game'), exist_ok=True)
            os.makedirs(out_dir, exist_ok=True)
            os.makedirs(work, exist_ok=True)

            gn_stub = os.path.join(depot, 'gn')
            with open(gn_stub, 'w', encoding='utf-8') as f:
                f.write('#!/usr/bin/env bash\nexit 0\n')
            os.chmod(gn_stub, 0o755)

            autoninja_log = os.path.join(tmp, 'autoninja.log')
            autoninja_stub = os.path.join(depot, 'autoninja')
            with open(autoninja_stub, 'w', encoding='utf-8') as f:
                f.write(
                    '#!/usr/bin/env bash\n'
                    'set -euo pipefail\n'
                    'printf "%s\\n" "$*" >> "$AUTONINJA_LOG"\n'
                    'for arg in "$@"; do\n'
                    '  case "$arg" in\n'
                    '    -n | --dry-run) exit 0 ;;\n'
                    '  esac\n'
                    'done\n'
                    'if [[ "${STUB_AUTONINJA_FAIL:-0}" != 0 ]]; then\n'
                    '  if [[ -z "${STUB_FAIL_ON:-}" || " $* " == *" ${STUB_FAIL_ON} "* ]]; then\n'
                    '    exit "${STUB_AUTONINJA_FAIL}"\n'
                    '  fi\n'
                    'fi\n'
                    'if [[ " $* " == *" chrome "* || " $* " == *" chrome:chrome "* ]]; then\n'
                    '  if [[ -n "${STUB_READY_FILE:-}" ]]; then\n'
                    '    sleep 30 &\n'
                    '    sp=$!\n'
                    '    trap \'kill "$sp" 2>/dev/null || true; printf "terminated\\n" > "$STUB_TERM_FILE"; exit 143\' TERM\n'
                    '    printf "%s\\n" "$PPID" > "${STUB_READY_FILE}.tmp" && mv -f "${STUB_READY_FILE}.tmp" "$STUB_READY_FILE"\n'
                    '    wait "$sp"\n'
                    '    exit 0\n'
                    '  fi\n'
                    '  printf "official-exe-%s" "${STUB_BUILD_REV:-1}" > "out/$GN_OUT_CONFIGS/chrome.exe"\n'
                    '  printf "official-dll-%s" "${STUB_BUILD_REV:-1}" > "out/$GN_OUT_CONFIGS/chrome.dll"\n'
                    'fi\n'
                )
            os.chmod(autoninja_stub, 0o755)

            with open(os.path.join(src, 'chrome/tools/build/make_zip.py'), 'w', encoding='utf-8') as f:
                f.write(
                    'import os, sys, zipfile\n'
                    'out_dir, _, stage = sys.argv[1], sys.argv[2], sys.argv[3]\n'
                    'with zipfile.ZipFile(stage, "w") as z:\n'
                    '    for name in ("chrome.exe", "chrome.dll"):\n'
                    '        z.write(os.path.join(out_dir, name), f"chrome-win/{name}")\n'
                )
            with open(os.path.join(out_dir, 'args.gn'), 'w', encoding='utf-8') as f:
                f.write('target_os="win"\ntarget_cpu="x64"\nis_official_build=false\nchrome_pgo_phase=0\nuse_thin_lto=false\n')
            with open(os.path.join(out_dir, 'chrome.exe'), 'wb') as f:
                f.write(b'old-non-official-exe')
            with open(os.path.join(out_dir, 'chrome.dll'), 'wb') as f:
                f.write(b'old-non-official-dll')
            config = os.path.join(work, 'archive_config.json')
            with open(config, 'w', encoding='utf-8') as f:
                json.dump({'archive_datas': [{'files': ['chrome.exe', 'chrome.dll']}]}, f)
            deps = os.path.join(work, 'runtime_deps.txt')
            with open(deps, 'w', encoding='utf-8') as f:
                f.write('./chrome.exe\n./chrome.dll\n')
            out_zip = os.path.join(tmp, 'ardia-chromium-win-x64.zip')
            with open(out_zip, 'wb') as f:
                f.write(b'old-zip')

            base_env = {k: v for k, v in os.environ.items()
                        if k not in (
                            'WIN_CPU', 'AC_PGO_PHASE', 'AC_PGO_DATA', 'GN_OUT_CONFIGS',
                            'GN_DEFINES', 'AC_REPO', 'AC_CHROMIUM_BUILD', 'AC_TARGET_OS',
                            'AC_TARGET_CPU', 'AC_LOCK_ROOT', 'CHROMIUM_SRC', 'TARGETS',
                        ) and not k.startswith('AC_LOCKED_')}
            base_env.update({
                'AC_REPO': REPO,
                'AC_CHROMIUM_BUILD': cb,
                'AC_LOCK_ROOT': locks,
                'WIN_CPU': 'x64',
                'AUTONINJA_LOG': autoninja_log,
            })

            def run_locked(script_name, extra_env=None):
                env = dict(base_env)
                if extra_env:
                    env.update(extra_env)
                return subprocess.run(
                    [
                        os.path.join(REPO, 'scripts/agent/locked'), 'chromium', '--wait', '10', '--',
                        os.path.join(HERE, script_name), '--apply',
                    ],
                    env=env, capture_output=True, text=True,
                )

            def run_pack():
                return subprocess.run(
                    [
                        sys.executable, os.path.join(HERE, 'package_win.py'),
                        '--src', src, '--out', out_rel, '--config', config, '--runtime-deps', deps,
                        '--work', work, '--zip', out_zip, '--cpu', 'x64',
                        '--chromium', '159.0.8154.58', '--helium', '0.23.1',
                    ],
                    capture_output=True, text=True,
                )

            pack_old = run_pack()
            self.assertNotEqual(pack_old.returncode, 0)
            self.assertIn('is_official_build=false', pack_old.stderr)
            self.assertIn('TARGETS=chrome', pack_old.stderr)
            with open(out_zip, 'rb') as f:
                self.assertEqual(f.read(), b'old-zip')

            step2 = run_locked('02-gn-args.sh')
            self.assertEqual(step2.returncode, 0, step2.stdout + step2.stderr)

            step5_default = run_locked('05-build.sh')
            self.assertEqual(step5_default.returncode, 0, step5_default.stdout + step5_default.stderr)
            with open(autoninja_log, encoding='utf-8') as f:
                self.assertIn('base_unittests', f.read())

            pack_after_default = run_pack()
            self.assertNotEqual(pack_after_default.returncode, 0)
            self.assertIn('missing or unreadable build stamp', pack_after_default.stderr)
            with open(out_zip, 'rb') as f:
                self.assertEqual(f.read(), b'old-zip')

            for bad_targets in ('-n chrome', 'chrome -n'):
                step5_dry = run_locked('05-build.sh', {'TARGETS': bad_targets})
                self.assertEqual(step5_dry.returncode, 64, step5_dry.stdout + step5_dry.stderr)
                self.assertIn('not options', step5_dry.stderr)
            pack_after_dry = run_pack()
            self.assertNotEqual(pack_after_dry.returncode, 0)
            self.assertIn('missing or unreadable build stamp', pack_after_dry.stderr)
            with open(out_zip, 'rb') as f:
                self.assertEqual(f.read(), b'old-zip')

            step5_cancel = run_locked(
                '05-build.sh',
                {'TARGETS': 'chrome', 'STUB_AUTONINJA_FAIL': '130', 'STUB_FAIL_ON': 'chrome'},
            )
            self.assertNotEqual(step5_cancel.returncode, 0)
            pack_after_cancel = run_pack()
            self.assertNotEqual(pack_after_cancel.returncode, 0)
            with open(out_zip, 'rb') as f:
                self.assertEqual(f.read(), b'old-zip')

            step5_chrome = run_locked('05-build.sh', {'TARGETS': 'chrome', 'STUB_BUILD_REV': '1'})
            self.assertEqual(step5_chrome.returncode, 0, step5_chrome.stdout + step5_chrome.stderr)
            pack_ok = run_pack()
            self.assertEqual(pack_ok.returncode, 0, pack_ok.stdout + pack_ok.stderr)
            with zipfile.ZipFile(out_zip) as z:
                self.assertIn('Official build (ThinLTO, PGO). Nothing in it is signed:', z.read('chrome-win/RUN.txt').decode('utf-8'))
                self.assertEqual(z.read('chrome-win/chrome.dll'), b'official-dll-1')

            step5_cancel_rebuild = run_locked('05-build.sh', {'TARGETS': 'chrome', 'STUB_AUTONINJA_FAIL': '130'})
            self.assertNotEqual(step5_cancel_rebuild.returncode, 0)
            pack_after_cancel_rebuild = run_pack()
            self.assertNotEqual(pack_after_cancel_rebuild.returncode, 0)
            self.assertIn('missing or unreadable build stamp', pack_after_cancel_rebuild.stderr)

            step5_chrome_2 = run_locked('05-build.sh', {'TARGETS': 'chrome:chrome', 'STUB_BUILD_REV': '2'})
            self.assertEqual(step5_chrome_2.returncode, 0, step5_chrome_2.stdout + step5_chrome_2.stderr)
            pack_colon = run_pack()
            self.assertEqual(pack_colon.returncode, 0, pack_colon.stdout + pack_colon.stderr)
            with zipfile.ZipFile(out_zip) as z:
                self.assertEqual(z.read('chrome-win/chrome.dll'), b'official-dll-2')

            ready_file = os.path.join(tmp, 'autoninja.ready')
            term_file = os.path.join(tmp, 'autoninja.term')
            term_env = dict(base_env)
            term_env.update({'TARGETS': 'chrome', 'STUB_READY_FILE': ready_file, 'STUB_TERM_FILE': term_file})
            with subprocess.Popen(
                [
                    os.path.join(REPO, 'scripts/agent/locked'), 'chromium', '--wait', '10', '--',
                    os.path.join(HERE, '05-build.sh'), '--apply',
                ],
                env=term_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            ) as proc:
                try:
                    deadline = time.monotonic() + 10.0
                    while not os.path.exists(ready_file) and time.monotonic() < deadline:
                        time.sleep(0.05)
                    self.assertTrue(os.path.exists(ready_file), 'autoninja stub did not start')
                    with open(ready_file, encoding='utf-8') as f:
                        step5_pid = int(f.read().strip())
                    os.kill(step5_pid, signal.SIGTERM)
                    _, term_err = proc.communicate(timeout=10)
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=5)
                self.assertEqual(proc.returncode, 143, term_err)
            self.assertTrue(os.path.exists(term_file), 'TERM was not forwarded to active autoninja child')
            pack_after_term = run_pack()
            self.assertNotEqual(pack_after_term.returncode, 0)
            self.assertIn('missing or unreadable build stamp', pack_after_term.stderr)

            step5_chrome_3 = run_locked('05-build.sh', {'TARGETS': 'chrome', 'STUB_BUILD_REV': '3'})
            self.assertEqual(step5_chrome_3.returncode, 0, step5_chrome_3.stdout + step5_chrome_3.stderr)
            step2_again = run_locked('02-gn-args.sh')
            self.assertEqual(step2_again.returncode, 0, step2_again.stdout + step2_again.stderr)
            pack_after_step2 = run_pack()
            self.assertNotEqual(pack_after_step2.returncode, 0)
            self.assertIn('missing or unreadable build stamp', pack_after_step2.stderr)


if __name__ == '__main__':
    unittest.main()
