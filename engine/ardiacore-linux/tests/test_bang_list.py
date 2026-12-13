import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'src'
DESKTOP_SOURCE = SOURCE.parents[1] / 'ardiacore-desktop' / 'src'
LINUX = SOURCE / 'ardia/linux'
DESKTOP = LINUX.parents[3] / 'ardiacore-desktop' / 'src' / 'ardia' / 'desktop'
REPO = ROOT.parents[1]


class BangListTests(unittest.TestCase):
    def test_the_policy_bounds_the_etag_the_reply_and_the_fetches_in_flight(self):
        with tempfile.TemporaryDirectory(prefix='ardia-bang-list-') as directory:
            binary = Path(directory) / 'bang-list'
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                            '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                            str(ROOT / 'tests/bang_list_policy_test.cc'), '-o', str(binary)],
                           check=True, text=True, timeout=180)
            result = subprocess.run([str(binary)], text=True, timeout=60, capture_output=True,
                                    env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout, 'ok\n')

    def test_the_url_limit_and_reply(self):
        policy = (DESKTOP / 'ac_desktop_bang_list_policy.h').read_text()
        self.assertIn('kListUrl = "https://services.helium.imput.net/bangs.json"', policy)
        self.assertIn("kMaxBytes = 5'000'000", policy)
        self.assertIn('kMaxEtagBytes = 200', policy)
        self.assertIn('kErrorCode[] = "ERR_BANG_LIST"', policy)
        self.assertIn('https://services.helium.imput.net/bangs.json', (REPO / 'packages/core/scripts/bangs.ts').read_text())
        self.assertIn('pub fn document(etag: Option<&str>, slim: &str) -> String', (REPO / 'crates/ardia-omnibox/src/bangs.rs').read_text())
        glue = (LINUX / 'ac_linux_bang_list.cc').read_text()
        for key in ('"status"', '"etag"', '"contentType"', '"body"', '"bytes"'):
            self.assertEqual(glue.count(f'.Set({key},'), 1)

    def test_the_fetch_goes_only_to_the_list_without_cookies_cache_or_redirects(self):
        glue = (LINUX / 'ac_linux_bang_list.cc').read_text()
        self.assertEqual(glue.count('GURL('), 1)
        load = glue[glue.index('void Load('):glue.index('void OnLoaded(')]
        for line in ('request->url = GURL(bang_list::kListUrl);', 'request->method = "GET";',
                     'request->credentials_mode = network::mojom::CredentialsMode::kOmit;',
                     'request->redirect_mode = network::mojom::RedirectMode::kError;',
                     'request->load_flags = net::LOAD_DISABLE_CACHE;',
                     'if (bang_list::EtagSent(etag)) request->headers.SetHeader(net::HttpRequestHeaders::kIfNoneMatch, etag);',
                     'loader_->SetTimeoutDuration(base::Seconds(bang_list::kTimeoutSeconds));'):
            self.assertIn(line, load)
        self.assertIn('bang_list::kMaxBytes);', load)
        self.assertIn('manager->GetSharedURLLoaderFactory()', glue)
        self.assertIn('cookies_allowed: NO', glue)
        fetch = glue[glue.index('void FetchLinuxBangList('):]
        self.assertLess(fetch.index('if (BackgroundInstance())'), fetch.index('SystemLoaderFactory()'))
        self.assertLess(fetch.index('bang_list::Admits('), fetch.index('SystemLoaderFactory()'))
        loaded = glue[glue.index('void OnLoaded('):glue.index('Done done_;')]
        self.assertLess(loaded.index('Done done = std::move(done_);'), loaded.index('std::erase_if(Running()'))
        self.assertNotIn('done_', loaded[loaded.index('std::erase_if(Running()'):])
        self.assertNotIn('loader_', loaded[loaded.index('std::erase_if(Running()'):])

    def test_the_host_advertises_and_routes_the_call(self):
        host = (LINUX / 'ac_linux_host.cc').read_text()
        self.assertIn('capabilities.Append("ArdiaShell.fetchBangList");', host)
        self.assertIn('if (method == ardia::desktop_bang_list::kCall) return ardiacore::FetchLinuxBangList(values, std::move(done));', host)
        self.assertIn('kCall[] = "ArdiaShell.fetchBangList"', (DESKTOP / 'ac_desktop_bang_list_policy.h').read_text())
        build = (LINUX / 'BUILD.gn').read_text()
        for name in ('ac_linux_bang_list.cc', 'ac_linux_bang_list.h', '//ardia/desktop'):
            self.assertIn(f'"{name}"', build)
        self.assertIn('"ac_desktop_bang_list_policy.h"', (DESKTOP / 'BUILD.gn').read_text())
        self.assertIn('["ArdiaShell.fetchBangList", 75000],', (LINUX / 'bootstrap.js').read_text())
        self.assertIn('kTimeoutSeconds = 60;', (DESKTOP / 'ac_desktop_bang_list_policy.h').read_text())


if __name__ == '__main__':
    unittest.main()
