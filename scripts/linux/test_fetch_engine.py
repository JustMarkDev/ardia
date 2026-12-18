import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
OLD, MIDDLE, HEAD = (char * 40 for char in 'abc')
SHA = 'd' * 64


def executable(path, body):
    path.write_text('#!/usr/bin/env bash\nset -eu\n' + body)
    path.chmod(0o755)


@unittest.skipUnless(sys.platform.startswith('linux'), 'Linux engine fetch')
class ShallowEngineTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = pathlib.Path(scratch.name)
        source = self.root / 'source'
        scripts = source / 'scripts/linux'
        scripts.mkdir(parents=True)
        shutil.copy2(HERE / 'fetch-engine.sh', scripts)
        (scripts / 'runtime_files.py').write_text("""
import os, sys
with open(os.environ['LOG'], 'a') as log:
    print(*sys.argv[1:], file=log)
sys.exit(int(os.environ.get('REJECT', '0')))
""")
        engine = source / 'engine'
        engine.mkdir()
        executable(engine / 'engine-key.sh', """
if [ "${3:-}" = --paths ]; then echo engine; exit 0; fi
git show "${3:-HEAD}:engine/key"
""")
        self.source = source
        self.repo = self.root / 'shallow'
        self.log = self.root / 'log'
        self.log.touch()
        self.table = self.root / 'table'
        self.table.write_text(f'{OLD}\tengine-{OLD[:12]}\t{SHA}\n')
        self.env = dict(os.environ, PATH=f'{self.root}:{os.environ["PATH"]}', LOG=str(self.log),
                        ARDIACORE_PREBUILT_LINUX_TABLE=str(self.table), ARDIACORE_PREBUILT_TABLE_URL='https://test/table')

        def git(*args):
            subprocess.run(['git', *args], cwd=source, check=True, capture_output=True)

        git('init', '-q')
        git('config', 'commit.gpgsign', 'false')
        git('config', 'uploadpack.allowFilter', 'true')
        for key in (OLD, MIDDLE, HEAD):
            (engine / 'key').write_text(key)
            git('add', '.')
            git('-c', 'user.name=Test', '-c', 'user.email=test@example.org', 'commit', '-qm', key)
        git('clone', '--depth=1', source.as_uri(), str(self.repo))
        cached = self.repo / 'apps/browser/build-ardiacore/prebuilt-linux-x86_64' / OLD[:12]
        cached.mkdir(parents=True)
        (cached / '.complete').write_text(SHA + '\n')
        self.cached = cached
        executable(self.root / 'curl', """
echo "curl $*" >> "$LOG"
while [ "$#" -gt 0 ]; do
  if [ "$1" = -o ]; then
    if [ "$3" = https://test/table ]; then echo "${REMOTE:-}" > "$2"; else echo invalid > "$2"; fi
    exit 0
  fi
  shift
done
exit 1
""")
        executable(self.root / 'timeout', """
echo "timeout $*" >> "$LOG"
shift 3
if [ "$1" = git ]; then
  if [ "${FAIL:-}" = always ]; then exit 124; fi
  if [ ! -e attempted ]; then touch attempted; exit 124; fi
  if [ "${WAIT_FULL:-}" = 1 ] && [ "$5" != --unshallow ]; then exit 0; fi
fi
exec "$@"
""")

    def fetch(self, *args, source=False, **env):
        return subprocess.run(['scripts/linux/fetch-engine.sh', *args], cwd=self.source if source else self.repo,
                              env={**self.env, **env}, capture_output=True, text=True, timeout=15)

    def test_only_non_release_consumers_deepen(self):
        workflow = (HERE.parents[1] / '.github/workflows/linux.yml').read_text()
        self.assertEqual(workflow.count('scripts/linux/fetch-engine.sh --print-history'), 1)
        self.assertEqual(workflow.count('--nearest --deepen'), 2)
        for job in ('gpui-verify', 'gpui-install'):
            body = workflow.split(f'\n  {job}:\n', 1)[1].split('\n\n  ', 1)[0]
            self.assertIn('ARDIA_ENGINE_HISTORY: ${{ needs.identity.outputs.engine_history }}', body)
            self.assertIn('fetch-engine.sh --arch "$ENGINE_ARCH" --nearest --deepen', body)
            self.assertNotIn('git fetch --', body)

    def test_shared_history_uses_the_closest_row_and_revalidates_the_cache(self):
        history = self.fetch('--print-history', source=True)
        self.assertEqual(history.stdout.strip(), f'{HEAD} {HEAD} {MIDDLE} {OLD}', history.stderr)
        self.assertEqual(self.log.read_text(), '')
        args = ('--nearest', '--deepen')
        env = dict(ARDIA_ENGINE_HISTORY=history.stdout.strip())
        hit = self.fetch(*args, **env)
        self.assertEqual(hit.stdout.strip(), str(self.cached), hit.stderr)
        self.assertIn(f'serves --engine {self.cached} --key {OLD}', self.log.read_text())
        for overrides, key in ((dict(REJECT='1'), OLD), (dict(REMOTE=f'{MIDDLE}\tengine-{MIDDLE[:12]}\t{SHA}'), MIDDLE)):
            result = self.fetch(*args, **env, **overrides)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(f'ArdiaCore-{key[:12]}-linux-x64.tar.xz has SHA-256', result.stderr)
        calls = self.log.read_text()
        self.assertNotIn(' fetch ', calls)
        self.assertIn('--retry 2 --connect-timeout 5 --max-time 10', calls)
        self.assertIn('--retry 3 --connect-timeout 10 --max-time 900 --speed-limit 16384 --speed-time 30', calls)

    def check_depths(self, depths, **env):
        result = self.fetch('--nearest', '--deepen', ARDIA_ENGINE_HISTORY=f'{MIDDLE} {OLD}', **env)
        self.assertEqual(result.returncode, int('FAIL' in env), result.stderr)
        calls = self.log.read_text().splitlines()
        self.assertEqual(sum(line.startswith('curl ') for line in calls), 1)
        fetches = [line for line in calls if ' fetch ' in line]
        self.assertEqual([line.split(' fetch ')[1].split()[0] for line in fetches], depths)
        for line in fetches:
            self.assertTrue(line.startswith('timeout -k 5 60 git '))
            self.assertIn('--filter=blob:none --no-tags origin', line)

    def test_shallow_retry_stops_at_first_match(self):
        self.check_depths(['--deepen=32'] * 2)

    def test_missing_history_escalates_to_full(self):
        self.check_depths(['--deepen=32'] * 2 + ['--deepen=200', '--unshallow'], WAIT_FULL='1')

    def test_failed_fetch_stops_after_retry(self):
        self.check_depths(['--deepen=32'] * 2, FAIL='always')

    def test_exact_fetch_never_accepts_shared_history_or_deepens(self):
        result = self.fetch(ARDIA_ENGINE_HISTORY=f'{HEAD} {OLD}')
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn(' fetch ', self.log.read_text())
        self.assertNotEqual(self.fetch('--deepen').returncode, 0)
