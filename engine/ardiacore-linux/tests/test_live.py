import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

from support import core_rs_flags, ROOT, REPO, LINUX

HELPERS = ['ac_linux_live.cc', 'ac_linux_sync_keystore.cc', 'ac_linux_sync_json.cc', 'ac_linux_sync_keys.cc',
           'ac_linux_sync.cc', 'ac_linux_sync_vault.cc']
LIBSECRET = next((path for path in ['/usr/lib/libsecret-1.so.0', '/usr/lib/x86_64-linux-gnu/libsecret-1.so.0',
                                    '/usr/lib64/libsecret-1.so.0'] if os.path.exists(path)), None)


def run(test, command, env=None, timeout=120, cwd=None):
    result = subprocess.run([str(part) for part in command], capture_output=True, text=True, timeout=timeout,
                            env={**os.environ, **(env or {})}, cwd=cwd)
    test.assertEqual(result.returncode, 0, result.stdout + result.stderr)
    return result.stdout


def rust_string_const(text, name):
    match = re.search(rf'pub const {name}: &str = "((?:\\.|[^"\\])*)";', text)
    assert match is not None, f'missing {name}'
    return json.loads(f'"{match.group(1)}"')


def rust_drive_query(text):
    match = re.search(r'pub const DRIVE_QUERY:[^=]+=\s*\[([\s\S]*?)\];', text)
    assert match is not None, 'missing DRIVE_QUERY'
    pairs = re.findall(r'\(\s*"([^"]+)",\s*"((?:\\.|[^"\\])*)"\s*,?\s*\)', match.group(1))
    return {key: json.loads(f'"{value}"') for key, value in pairs}


def rust_notion_search_body(text):
    match = re.search(r'pub fn notion_search_body\(\) -> Value \{\s*json!\(([\s\S]*?)\)\s*\}', text)
    assert match is not None, 'missing notion_search_body'
    return json.loads(match.group(1))


def cpp_string_const(text, name):
    match = re.search(rf'constexpr char {name}\[\] =\s*((?:"(?:\\.|[^"\\])*"\s*)+);', text)
    assert match is not None, f'missing {name}'
    return ''.join(json.loads(part) for part in re.findall(r'"(?:\\.|[^"\\])*"', match.group(1)))


def cpp_contract():
    source = (LINUX / 'ac_linux_live.cc').read_text()
    header = (LINUX / 'ac_linux_live.h').read_text()
    drive_match = re.search(r'kDriveQuery\[\] = \{([\s\S]*?)\};', source)
    assert drive_match is not None, 'missing kDriveQuery'
    drive = {}
    for entry in re.findall(r'\{\s*"([^"]+)",\s*((?:"(?:\\.|[^"\\])*"\s*)+)\}', drive_match.group(1)):
        drive[entry[0]] = ''.join(json.loads(part) for part in re.findall(r'"(?:\\.|[^"\\])*"', entry[1]))
    return {
        'viewerQuery': cpp_string_const(source, 'kViewerQuery'),
        'confluenceCql': cpp_string_const(source, 'kConfluenceCql'),
        'driveQuery': drive,
        'notionSearchBody': cpp_string_const(source, 'kNotionSearchBody'),
        'notionVersion': cpp_string_const(header, 'kNotionVersion'),
        'githubScope': cpp_string_const(source, 'kGithubScope'),
        'googleRedirect': cpp_string_const(header, 'kGoogleRedirect'),
    }


class LiveServiceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tool = None
        if not sys.platform.startswith('linux'):
            return
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            return
        cls.scratch = tempfile.TemporaryDirectory(prefix='ardia-live-')
        cls.addClassCleanup(cls.scratch.cleanup)
        cls.tool = pathlib.Path(cls.scratch.name) / 'live_host_tool'
        includes, core = core_rs_flags(cls(), cls.scratch.name)
        compiled = subprocess.run([
            compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g', '-fsanitize=address,undefined',
            '-fno-omit-frame-pointer', '-I', str(ROOT / 'src'), '-I', str(ROOT.parent / 'ardiacore-desktop' / 'src'), *includes, *[str(LINUX / source) for source in HELPERS],
            str(ROOT / 'tests/fixtures/live_host_tool.cc'), '-o', str(cls.tool), *core, '-ldl', '-lpthread',
        ], capture_output=True, text=True, timeout=300)
        if compiled.returncode:
            raise AssertionError(compiled.stderr)

    def test_core_against_local_fake_providers(self):
        if self.tool is None:
            self.skipTest('Linux live_host_tool requires Linux and a C++ compiler')
        self.assertIn('live self-test passed', run(self, [self.tool, '--self-test']))
        if LIBSECRET:
            bus = f'unix:path={pathlib.Path(self.scratch.name) / "no-such-bus"}'
            secret = run(self, [self.tool, '--secret-service', LIBSECRET], env={
                'DBUS_SESSION_BUS_ADDRESS': bus, 'DBUS_SYSTEM_BUS_ADDRESS': bus, 'DISPLAY': '',
                'ASAN_OPTIONS': 'detect_leaks=0'})
            self.assertIn('secret service without a bus: unavailable', secret)

    def test_native_fixed_requests_match_the_shared_provider_contract(self):
        native = json.loads(run(self, [self.tool, '--contract'])) if self.tool is not None else cpp_contract()
        state_live = REPO / 'crates/ardia-state/src/live'
        app_live = REPO / 'crates/ardia-app/src/live'
        github = (state_live / 'github.rs').read_text()
        documents = (state_live / 'documents.rs').read_text()
        sources = (app_live / 'sources.rs').read_text()
        oauth = (app_live / 'oauth.rs').read_text()
        self.assertEqual(native['viewerQuery'], rust_string_const(github, 'VIEWER_QUERY'))
        self.assertEqual(native['confluenceCql'], rust_string_const(documents, 'CONFLUENCE_CQL'))
        self.assertEqual(native['driveQuery'], rust_drive_query(documents))
        self.assertEqual(json.loads(native['notionSearchBody']), rust_notion_search_body(documents))
        self.assertIn(f'("Notion-Version", "{native["notionVersion"]}".into())', sources)
        self.assertIn(f'("scope", "{native["githubScope"]}")', oauth)
        self.assertEqual(native['googleRedirect'], rust_string_const(oauth, 'GOOGLE_REDIRECT'))


if __name__ == '__main__':
    unittest.main()
