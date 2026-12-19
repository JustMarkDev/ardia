#!/usr/bin/env python3
import contextlib
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import series_win as build

BASE = {
    'a.txt': ''.join(f'a line {n}\n' for n in range(1, 21)),
    'b.txt': ''.join(f'b line {n}\n' for n in range(1, 21)),
}


class LedgerTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.mkdtemp(prefix='series-win-ledger-')
        self.addCleanup(shutil.rmtree, self.scratch, ignore_errors=True)
        self.tree = os.path.join(self.scratch, 'chromium', 'src')
        self.patches = os.path.join(self.scratch, 'patches')
        os.makedirs(self.tree)
        os.makedirs(self.patches)
        self.write_tree(BASE)

    def write_tree(self, files):
        for rel, text in files.items():
            with open(os.path.join(self.tree, rel), 'w') as f:
                f.write(text)

    def tree_files(self):
        found = {}
        for rel in BASE:
            with open(os.path.join(self.tree, rel)) as f:
                found[rel] = f.read()
        return found

    def patch(self, name, rel, before, after, base=None):
        old = (base or BASE)[rel]
        assert before in old, before
        scratch = tempfile.mkdtemp(dir=self.scratch)
        for side, text in (('a', old), ('b', old.replace(before, after, 1))):
            os.makedirs(os.path.join(scratch, side))
            with open(os.path.join(scratch, side, rel), 'w') as f:
                f.write(text)
        diff = subprocess.run(['diff', '-u', '--label', f'a/{rel}', '--label', f'b/{rel}', f'a/{rel}', f'b/{rel}'],
                              cwd=scratch, capture_output=True, text=True).stdout
        path = os.path.join(self.patches, name)
        with open(path, 'w') as f:
            f.write(diff)
        return name, path

    def apply(self, plan):
        with contextlib.redirect_stdout(io.StringIO()):
            return build.apply_plan(self.tree, plan)

    def rewind(self, plan):
        with contextlib.redirect_stdout(io.StringIO()):
            return build.rewind(self.tree, plan)

    def test_each_applied_patch_is_recorded_with_its_place_content_and_a_copy(self):
        plan = [self.patch('one.patch', 'a.txt', 'a line 3\n', 'a line three\n'),
                self.patch('two.patch', 'b.txt', 'b line 9\n', 'b line nine\n')]
        rows, failed = self.apply(plan)
        self.assertEqual(failed, 0)
        self.assertEqual([r[1] for r in rows], ['clean', 'clean'])
        self.assertEqual(build.read_ledger(self.tree),
                         [(0, 'one.patch', build.patch_digest(plan[0][1])), (1, 'two.patch', build.patch_digest(plan[1][1]))])
        self.assertTrue(os.path.isfile(build.copy_of(self.tree, 1, 'two.patch')))
        rows, failed = self.apply(plan)
        self.assertEqual([r[1] for r in rows], ['already applied', 'already applied'])

    def test_a_patch_that_only_removes_a_block_between_look_alike_blocks_is_applied_not_taken_as_applied(self):
        rows_text = ''.join(f'  <row id="{n}">\n  </row>\n\n' for n in range(1, 5))
        base = dict(BASE, **{'a.txt': 'start\n' + rows_text + 'end\n'})
        self.write_tree(base)
        plan = [self.patch('drop-row.patch', 'a.txt', '  <row id="2">\n  </row>\n\n', '', base=base)]
        rows, failed = self.apply(plan)
        self.assertEqual(failed, 0)
        self.assertEqual([r[1] for r in rows], ['clean'])
        self.assertNotIn('id="2"', self.tree_files()['a.txt'])
        rows, failed = self.apply(plan)
        self.assertEqual([r[1] for r in rows], ['already applied'])

    def test_a_names_only_ledger_still_verifies_a_patch_that_went_in_with_fuzz(self):
        plan = [self.patch('fuzzed.patch', 'a.txt', 'a line 5\n', 'a line five\n')]
        fuzzed = BASE['a.txt'].replace('a line 2\n', 'a line two\n').replace('a line 5\n', 'a line five\n')
        self.write_tree({'a.txt': fuzzed})
        with open(build.state_path(self.tree), 'w') as f:
            f.write('fuzzed.patch\n')
        rows, failed = self.apply(plan)
        self.assertEqual(failed, 0)
        self.assertEqual(build.read_ledger(self.tree), [(0, 'fuzzed.patch', build.patch_digest(plan[0][1]))])
        self.assertEqual(self.tree_files()['a.txt'], fuzzed)

    def test_a_recorded_patch_whose_content_changed_is_refused_before_anything_is_patched(self):
        first = self.patch('one.patch', 'a.txt', 'a line 3\n', 'a line three\n')
        self.apply([first])
        changed = self.patch('one.patch', 'a.txt', 'a line 3\n', 'a line THREE\n')
        later = self.patch('two.patch', 'b.txt', 'b line 9\n', 'b line nine\n')
        before = self.tree_files()
        with self.assertRaisesRegex(build.InputError, 'other content than the current patch'):
            self.apply([changed, later])
        self.assertEqual(self.tree_files(), before)

    def test_a_patch_taken_earlier_in_the_plan_is_refused_before_anything_is_patched(self):
        win = self.patch('win.patch', 'a.txt', 'a line 10\n', 'a line ten\n')
        self.apply([win])
        taken = self.patch('taken.patch', 'a.txt', 'a line 9\n', 'a line nine\n')
        before = self.tree_files()
        with self.assertRaisesRegex(build.InputError, 'at place 0, where the plan applies taken.patch'):
            self.apply([taken, win])
        self.assertEqual(self.tree_files(), before)

    def test_rewind_reverses_back_to_where_the_plans_part_and_apply_then_matches_a_fresh_tree(self):
        shared = self.patch('shared.patch', 'b.txt', 'b line 2\n', 'b line two\n')
        old_win = self.patch('win.patch', 'a.txt', 'a line 10\n', 'a line ten\n')
        self.apply([shared, old_win])
        taken = self.patch('taken.patch', 'a.txt', 'a line 9\n', 'a line nine\n')
        rebased = self.patch('win.patch', 'a.txt', 'a line 10\n', 'a line ten\n',
                             base={'a.txt': BASE['a.txt'].replace('a line 9\n', 'a line nine\n')})
        plan = [shared, taken, rebased]
        self.assertEqual(self.rewind(plan), 1)
        self.assertEqual(build.read_ledger(self.tree), [(0, 'shared.patch', build.patch_digest(shared[1]))])
        self.assertFalse(os.path.exists(build.copy_of(self.tree, 1, 'win.patch')))
        rows, failed = self.apply(plan)
        self.assertEqual(failed, 0)
        self.assertEqual([r[1] for r in rows], ['already applied', 'clean', 'clean'])
        expected = dict(BASE)
        expected['a.txt'] = BASE['a.txt'].replace('a line 9\n', 'a line nine\n').replace('a line 10\n', 'a line ten\n')
        expected['b.txt'] = BASE['b.txt'].replace('b line 2\n', 'b line two\n')
        self.assertEqual(self.tree_files(), expected)

    def test_the_step_s_help_says_apply_stops_at_the_first_failure(self):
        script = os.path.join(os.path.dirname(os.path.abspath(build.__file__)), '04-series.sh')
        result = subprocess.run(['bash', script, '--help'], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        help_text = ' '.join(result.stdout.split())
        self.assertIn('Stops at the first patch that does not apply', help_text)
        self.assertIn('not reached', help_text)
        self.assertNotIn('after trying every one', help_text)

    def test_a_failed_patch_stops_apply_and_a_retry_resumes_in_plan_order(self):
        first = self.patch('first.patch', 'a.txt', 'a line 3\n', 'a line three\n')
        second = self.patch('second.patch', 'b.txt', 'b line 9\n', 'b line nine\n')
        self.write_tree({'a.txt': BASE['a.txt'].replace('a line 2\na line 3\na line 4\n', 'drifted\n')})
        rows, failed = self.apply([first, second])
        self.assertEqual(failed, 1)
        self.assertEqual([r[1] for r in rows], ['FAILED', 'not reached'])
        self.assertEqual(build.apply_summary(rows), '0 of 2 patches in, 1 failed, 1 not reached')
        self.assertEqual(build.read_ledger(self.tree), [])
        self.assertEqual(self.tree_files()['b.txt'], BASE['b.txt'])
        self.write_tree({'a.txt': BASE['a.txt']})
        rows, failed = self.apply([first, second])
        self.assertEqual(failed, 0)
        self.assertEqual([r[1] for r in rows], ['clean', 'clean'])
        self.assertEqual([entry[:2] for entry in build.read_ledger(self.tree)], [(0, 'first.patch'), (1, 'second.patch')])
        self.assertEqual(build.apply_summary(rows), '2 of 2 patches in')
        rows, failed = self.apply([first, second])
        self.assertEqual([r[1] for r in rows], ['already applied', 'already applied'])

    def test_a_ledger_with_a_hole_is_refused_as_out_of_order(self):
        first = self.patch('first.patch', 'a.txt', 'a line 3\n', 'a line three\n')
        second = self.patch('second.patch', 'b.txt', 'b line 9\n', 'b line nine\n')
        build.write_ledger(self.tree, [(1, 'second.patch', build.patch_digest(second[1]))])
        with self.assertRaisesRegex(build.InputError, 'out of order'):
            self.apply([first, second])

    def test_a_name_only_ledger_is_kept_when_it_is_a_prefix_the_tree_still_carries_and_refused_otherwise(self):
        one = self.patch('one.patch', 'a.txt', 'a line 3\n', 'a line three\n')
        two = self.patch('two.patch', 'b.txt', 'b line 9\n', 'b line nine\n')
        subprocess.run(['git', 'apply', one[1]], cwd=self.tree, check=True)
        with open(build.state_path(self.tree), 'w') as f:
            f.write('one.patch\n')
        rows, failed = self.apply([one, two])
        self.assertEqual([r[1] for r in rows], ['already applied', 'clean'])
        self.assertEqual([entry[:2] for entry in build.read_ledger(self.tree)], [(0, 'one.patch'), (1, 'two.patch')])
        self.assertTrue(os.path.isfile(build.copy_of(self.tree, 0, 'one.patch')))
        with open(build.state_path(self.tree), 'w') as f:
            f.write('two.patch\n')
        with self.assertRaisesRegex(build.InputError, 'rewind'):
            self.apply([one, two])
        with self.assertRaisesRegex(build.InputError, 'no copy of two.patch'):
            self.rewind([one, two])

    def test_every_windows_engine_call_is_defined_outside_non_windows_guards(self):
        work = os.path.join(self.scratch, 'ardia-layer')
        build.prepare_layer(work)
        calls = set(build.engine_calls(work))
        self.assertIn('ac_registrable_domains', calls)
        defined = set()
        for rel in build.windows_sources(build.ardia_build_file()):
            if not rel.endswith('.cc'):
                continue
            with open(os.path.join(work, rel), encoding='utf-8') as f:
                stack = []
                for line in f:
                    stripped = line.strip()
                    if stripped.startswith('#if'):
                        stack.append(stripped)
                    elif stripped.startswith('#else') or stripped.startswith('#elif'):
                        if stack:
                            stack[-1] = stack[-1] + ' / ' + stripped
                    elif stripped.startswith('#endif'):
                        if stack:
                            stack.pop()
                    match = re.match(r'^AC_(?:PROFILE|ARGS|ENGINE)_CALL\((ac_\w+)', line)
                    if match and not any('!BUILDFLAG(IS_WIN)' in guard and '/ #else' not in guard for guard in stack):
                        defined.add(match.group(1))
        self.assertEqual(sorted(calls - defined), [])

    def test_windows_exports_shared_cli_engine_calls_and_binary_search_dispatch(self):
        with tempfile.TemporaryDirectory(prefix='series-win-calls-') as scratch:
            work = build.overlaid_layer(os.path.join(scratch, 'ardia'))
            calls = set(build.engine_calls(work))
        for expected in (
            'ac_cli_act',
            'ac_cli_answer_dialog',
            'ac_cli_cancel',
            'ac_cli_click',
            'ac_cli_control',
            'ac_cli_devtools_close',
            'ac_cli_devtools_endpoint',
            'ac_cli_devtools_open',
            'ac_cli_devtools_send',
            'ac_cli_get_interceptors',
            'ac_cli_hit_test',
            'ac_cli_network_delta',
            'ac_cli_owns_tab',
            'ac_cli_page_delta',
            'ac_cli_screenshot',
            'ac_cli_set_interceptors',
            'ac_cli_snapshot',
            'ac_cli_token_revoke',
            'ac_cli_wait_settled',
        ):
            self.assertIn(expected, calls)
        generated = build.engine_calls_source(['ac_z', 'ac_a', 'ac_m', 'ac_a'])
        self.assertIn('std::lower_bound(', generated)
        self.assertLess(generated.index('{"ac_a"'), generated.index('{"ac_m"'))
        self.assertLess(generated.index('{"ac_m"'), generated.index('{"ac_z"'))
        empty = build.engine_calls_source([])
        self.assertNotIn('kCalls[]', empty)
        self.assertIn('return nullptr;', empty)


if __name__ == '__main__':
    unittest.main()
