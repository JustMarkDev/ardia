#!/usr/bin/env python3
"""Tests that scripts/windows/engine/prebuilt.json pins the Windows engine key of the commit its engine was built from
(engine/engine-key.sh --platform win <source>), keyed with this checkout's engine/engine-key.test-paths so a change to
the test trees the key leaves out moves the pin without a new engine, and that the patches the key hashes are the ones
series_win.py applies. The macOS and Linux tables get the same check for each four-field row added since
CARRIED_BEFORE: the commit its built key's engine-<built key:12> tag names must key to the built key, and to the row's
key with the test paths of the commit that added the row (this checkout's for a row not committed yet), so a later
test path leaves earlier rows valid. Needs the source commits and tags in this checkout (CI checks out with
fetch-depth: 0).

Usage: python3 scripts/windows/engine/prebuilt_test.py
"""
import gc
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import warnings

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import series_win as build

PREBUILT = os.path.join(build.HERE, 'prebuilt.json')
ENGINE_KEY = os.path.join(build.REPO, 'engine', 'engine-key.sh')
TEST_PATHS = 'engine/engine-key.test-paths'
CARRIED_BEFORE = '24a4654cd144e6b6418e3c13db34c7108922ad33'
TABLES = {
    'packages/ardiacore/prebuilt-engines.tsv': 'macos',
    'packages/ardiacore/prebuilt-engines-mac-x64.tsv': 'macos',
    'packages/ardiacore/prebuilt-engines-linux.tsv': 'linux',
    'packages/ardiacore/prebuilt-engines-linux-arm64.tsv': 'linux',
}


def git(*args, env=None):
    return subprocess.run(['git', '-C', build.REPO, *args], capture_output=True, text=True, env=env)


def checkout_test_paths(text=None):
    if text is not None:
        return subprocess.run(['git', '-C', build.REPO, 'hash-object', '-w', '--stdin'], input=text, capture_output=True,
                              text=True).stdout.strip()
    if os.path.isfile(os.path.join(build.REPO, TEST_PATHS)):
        return git('hash-object', '-w', '--', TEST_PATHS).stdout.strip()
    return None


def committed_test_paths(rev):
    return git('rev-parse', '--verify', '--quiet', f'{rev}:{TEST_PATHS}').stdout.strip() or None


def adding_commit(table, row):
    line = '\t'.join(row)
    if line not in git('show', f'HEAD:{table}').stdout.splitlines():
        return None
    return git('log', '-n1', '--format=%H', '-S', line, 'HEAD', '--', table).stdout.strip() or None


def with_test_paths(commit, blob):
    scratch = tempfile.mkdtemp(prefix='prebuilt-key-')
    try:
        env = {**os.environ, 'GIT_INDEX_FILE': os.path.join(scratch, 'index')}
        steps = [('read-tree', commit)]
        if blob:
            steps.append(('update-index', '--add', '--cacheinfo', f'100644,{blob},{TEST_PATHS}'))
        else:
            steps.append(('update-index', '--force-remove', '--', TEST_PATHS))
        for step in steps:
            done = git(*step, env=env)
            if done.returncode != 0:
                raise AssertionError(f'git {step[0]} failed: {done.stderr.strip()}')
        return git('write-tree', '--missing-ok', env=env).stdout.strip()
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def engine_key(platform, tree):
    keyed = subprocess.run([ENGINE_KEY, '--platform', platform, tree], capture_output=True, text=True)
    return keyed.stdout.strip() if keyed.returncode == 0 else f'no key ({keyed.stderr.strip()})'


def carried_rows(text):
    rows = (line.split('\t') for line in text.splitlines() if line and not line.startswith('#'))
    return [tuple(fields) for fields in rows if len(fields) == 4]


def carried_row_problems(table, platform, text, before_text, current_test_paths=None):
    before = set(carried_rows(before_text))
    current = checkout_test_paths(current_test_paths)
    problems = []
    for row in carried_rows(text):
        if row in before:
            continue
        key, tag, _, built = row
        where = f'{table}: the row for {key[:12]}'
        if tag != f'engine-{built[:12]}':
            problems.append(f'{where} names {tag}, not engine-{built[:12]}, the release of its built key')
            continue
        source = git('rev-parse', '--verify', '--quiet', f'refs/tags/{tag}^{{commit}}').stdout.strip()
        if not source:
            problems.append(f'{where}: the tag {tag} is not in this checkout: fetch tags (fetch-depth: 0)')
            continue
        built_from = engine_key(platform, source)
        if built_from != built:
            problems.append(f'{where}: {tag} names {source[:12]}, whose {platform} key is {built_from[:12]}, not its built key {built[:12]}')
            continue
        added = adding_commit(table, row)
        rules = f'the {TEST_PATHS} of {added[:12]}, which added the row' if added else f'this checkout\'s {TEST_PATHS}'
        rekeyed = engine_key(platform, with_test_paths(source, committed_test_paths(added) if added else current))
        if rekeyed != key:
            problems.append(f'{where}: {source[:12]}, which {tag} was built from, keys to {rekeyed[:12]} with {rules}, '
                            'so the row would serve an engine built from other sources')
    return problems


class CarriedRowTest(unittest.TestCase):
    def before(self, table):
        if git('cat-file', '-e', f'{CARRIED_BEFORE}^{{commit}}').returncode != 0:
            self.fail(f'{CARRIED_BEFORE}, before which carried rows are not re-keyed, is not in this checkout: fetch its history (fetch-depth: 0)')
        return git('show', f'{CARRIED_BEFORE}:{table}').stdout

    def test_each_carried_row_since_the_rule_rekeys_its_built_engines_source_to_its_key(self):
        problems = []
        for table, platform in TABLES.items():
            with open(os.path.join(build.REPO, table)) as f:
                problems += carried_row_problems(table, platform, f.read(), self.before(table))
        self.assertEqual(problems, [])

    def test_a_carried_row_that_maps_a_key_to_an_engine_of_other_sources_is_refused(self):
        table = 'packages/ardiacore/prebuilt-engines.tsv'
        before = self.before(table)
        with open(os.path.join(build.REPO, table)) as f:
            text = f.read()
        rows = carried_rows(text)
        fresh = [row for row in rows if row not in set(carried_rows(before))]
        self.assertTrue(fresh, f'{table} has no carried row since {CARRIED_BEFORE[:12]} to tamper with')
        key, tag, sha, built = fresh[0]
        older = [fields for fields in (line.split('\t') for line in before.splitlines() if line and not line.startswith('#'))
                 if len(fields) == 3 and fields[0] != built and fields[1].startswith('engine-')][-1]
        stale = '\t'.join((key, older[1], older[2], older[0]))
        problems = carried_row_problems(table, 'macos', text.replace('\t'.join(fresh[0]), stale), before)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn('keys to', problems[0])
        relabelled = '\t'.join((key, 'engine-000000000000', sha, built))
        problems = carried_row_problems(table, 'macos', text.replace('\t'.join(fresh[0]), relabelled), before)
        self.assertEqual(problems, [f'{table}: the row for {key[:12]} names engine-000000000000, not {tag}, the release of its built key'])

    def test_a_committed_carried_row_keeps_the_test_paths_of_the_commit_that_added_it(self):
        table = 'packages/ardiacore/prebuilt-engines.tsv'
        before = self.before(table)
        with open(os.path.join(build.REPO, table)) as f:
            text = f.read()
        committed = [row for row in carried_rows(text) if row not in set(carried_rows(before)) and adding_commit(table, row)]
        self.assertTrue(committed, f'{table} has no committed carried row since {CARRIED_BEFORE[:12]}')
        key, tag, _, _ = committed[0]
        with open(os.path.join(build.REPO, TEST_PATHS)) as f:
            later = f.read() + 'engine/patches/build/env.sh\n'
        source = git('rev-parse', '--verify', '--quiet', f'refs/tags/{tag}^{{commit}}').stdout.strip()
        self.assertNotEqual(engine_key('macos', with_test_paths(source, checkout_test_paths(later))), key,
                            'the later test path must move the key, or this test proves nothing')
        self.assertEqual(carried_row_problems(table, 'macos', text, before, current_test_paths=later), [])


class PrebuiltKeyTest(unittest.TestCase):
    def setUp(self):
        self.unclosed = []
        caught = warnings.catch_warnings()
        caught.__enter__()
        self.addCleanup(caught.__exit__, None, None, None)
        warnings.simplefilter('error', ResourceWarning)
        self.addCleanup(setattr, sys, 'unraisablehook', sys.unraisablehook)
        sys.unraisablehook = lambda unraisable: self.unclosed.append(repr(unraisable.exc_value))
        with open(PREBUILT) as f:
            self.pin = json.load(f)

    def tearDown(self):
        gc.collect()
        self.assertEqual(self.unclosed, [], 'a file was left open')

    def test_the_pin_names_its_source_commit_and_key(self):
        self.assertRegex(self.pin.get('source', ''), r'^[0-9a-f]{40}$')
        self.assertRegex(self.pin.get('key', ''), r'^[0-9a-f]{40}$')

    def test_the_key_is_the_windows_key_of_the_source_commit(self):
        source = self.pin['source']
        if git('cat-file', '-e', f'{source}^{{commit}}').returncode != 0:
            self.fail(f'{source}, the prebuilt engine\'s source, is not in this checkout: fetch its history (fetch-depth: 0)')
        keyed = subprocess.run([ENGINE_KEY, '--platform', 'win', with_test_paths(source, checkout_test_paths())], capture_output=True, text=True)
        self.assertEqual(keyed.returncode, 0, keyed.stderr)
        self.assertEqual(keyed.stdout.strip(), self.pin['key'],
                         f'scripts/windows/engine/prebuilt.json: the Windows key of {source[:12]} with this checkout\'s {TEST_PATHS} '
                         f'is {keyed.stdout.strip()}, not the pinned key: pin the key engine/engine-key.sh --platform win gives '
                         'the engine\'s source commit with this checkout\'s test paths')

    def test_the_key_hashes_the_patches_the_build_applies_in_order(self):
        planned = build.plan_patches(build.checkout_text)
        self.assertEqual([(name, build.checkout_path(rel)) for name, rel in planned], build.names())
        with open(os.path.join(build.HERE, 'accepted-patches.txt')) as f:
            self.assertEqual([name for name, _ in planned], [line.strip() for line in f])
        steps = subprocess.run([sys.executable, '-I', '-c', KEY_STEPS, build.REPO], capture_output=True, text=True)
        self.assertEqual(steps.returncode, 0, steps.stderr)
        self.assertEqual(steps.stdout.split(), [rel for _, rel in planned])


KEY_STEPS = '''
import importlib.util, pathlib, sys
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location('engine_key', pathlib.Path(sys.argv[1], 'engine', 'engine-key.py'))
key = importlib.util.module_from_spec(spec)
spec.loader.exec_module(key)
print('\\n'.join(path for _, path in key.WinPlan(key.WorkTree()).steps))
'''


if __name__ == '__main__':
    unittest.main()
