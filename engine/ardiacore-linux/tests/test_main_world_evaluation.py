import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'src'
LINUX = SOURCE / 'ardia/linux'
HOST = LINUX / 'ac_linux_app_host.cc'
EVALUATOR = LINUX / 'ac_linux_main_world_evaluation.cc'

NODE_RUNNER = r'''
const expression = require('fs').readFileSync(0, 'utf8');
Promise.resolve((0, eval)(expression)).then(
  (value) => process.stdout.write(JSON.stringify({value})),
  (error) => process.stdout.write(JSON.stringify({threw: String(error && error.name)})));
'''


def between(text, start, end):
    return text[text.index(start):text.index(end, text.index(start))]


class MainWorldEvaluationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scratch = tempfile.TemporaryDirectory(prefix='ardia-main-world-evaluation-')
        cls.binary = Path(cls.scratch.name) / 'main-world-evaluation'
        subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                        '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-I', str(SOURCE),
                        str(ROOT / 'tests/main_world_evaluation_test.cc'), '-o', str(cls.binary)],
                       check=True, text=True, timeout=180)

    @classmethod
    def tearDownClass(cls):
        cls.scratch.cleanup()

    def wrapped(self, code):
        result = subprocess.run([str(self.binary), '--wrap'], input=code, text=True, timeout=60,
                                capture_output=True, env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def evaluate(self, code):
        node = shutil.which('node')
        if node is None:
            if os.environ.get('CI'):
                raise AssertionError('node is unavailable to run the wrapped expression')
            self.skipTest('node is unavailable to run the wrapped expression')
        result = subprocess.run([node, '-e', NODE_RUNNER], input=self.wrapped(code), text=True, timeout=30,
                                capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout)

    def test_the_policy_header_passes_its_checks_under_sanitizers(self):
        result = subprocess.run([str(self.binary)], text=True, timeout=60, capture_output=True,
                                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout, 'ok\n')

    def test_a_script_that_posts_at_once_answers_its_json(self):
        self.assertEqual(self.evaluate("post('result', JSON.stringify({a: 1}))"), {'value': '{"a":1}'})

    def test_a_script_that_posts_after_its_promises_settle_answers_its_json(self):
        code = ("Promise.resolve().then(() => new Promise((done) => setTimeout(done, 20)))"
                ".then(() => post('result', JSON.stringify({value: 'later'})))")
        self.assertEqual(self.evaluate(code), {'value': '{"value":"later"}'})

    def test_only_the_result_kind_answers(self):
        self.assertEqual(self.evaluate("post('event', '1'); post('result', '2'); post('result', '3')"),
                         {'value': '2'})

    def test_a_result_that_is_not_text_answers_null(self):
        self.assertEqual(self.evaluate("post('result', 5)"), {'value': 'null'})

    def test_the_script_runs_in_strict_mode(self):
        self.assertEqual(self.evaluate("undeclaredByTheScript = 1; post('result', '1')"),
                         {'threw': 'ReferenceError'})

    def test_the_host_evaluates_in_the_main_world_and_awaits_the_post(self):
        host = HOST.read_text()
        hooks = between(host, 'ardia::desktop::DesktopTabCallHooks TabCallHooks() {', 'void DispatchTabCall(')
        self.assertIn('EvaluateInMainWorld(', hooks)
        self.assertNotIn('evaluate_requires_live_frame = false', hooks)
        tab_calls = (ROOT.parent / 'ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_calls.cc').read_text()
        evaluate = between(tab_calls, 'void EvaluateDesktopTabScript(', 'bool DispatchDesktopTabCall(')
        self.assertNotIn('ExecuteJavaScriptInIsolatedWorld', evaluate)
        self.assertIn('if (require_live_frame && (!frame || !frame->IsRenderFrameLive())) {', evaluate)
        evaluator = EVALUATOR.read_text()
        for check in ('message.Set("method", "Runtime.evaluate");',
                      'params.Set("expression", script::Expression(code));',
                      'params.Set("awaitPromise", true);',
                      'params.Set("returnByValue", true);',
                      'result->FindDict("exceptionDetails")',
                      'script::KeepsResult(json->size())',
                      'bool MayReadLocalFiles() override { return false; }',
                      'bool MayWriteLocalFiles() override { return false; }'):
            self.assertIn(check, evaluator)
        build = (LINUX / 'BUILD.gn').read_text()
        for entry in ('"ac_linux_main_world_evaluation.cc"', '"ac_linux_main_world_evaluation.h"',
                      '"ac_linux_main_world_evaluation_script.h"'):
            self.assertIn(entry, build)


if __name__ == '__main__':
    unittest.main()
