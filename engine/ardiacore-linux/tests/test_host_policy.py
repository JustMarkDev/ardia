import pathlib
import shutil
import subprocess
import tempfile
import unittest
from support import SOURCE, DESKTOP_SOURCE


class HostPolicyTests(unittest.TestCase):
    def test_resource_and_document_names_cannot_escape_their_roots(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            self.skipTest('C++ compiler is unavailable')
        code = '''#include <cassert>
#include <string>
#include "ardia/desktop/ac_desktop_policy.h"
int main() {
  using namespace ardia::desktop_policy;
  assert(ValidDocumentName("bookmarks-cache.json"));
  assert(ValidDocumentName("session.json"));
  assert(!ValidDocumentName("../session.json"));
  assert(!ValidDocumentName("/etc/passwd"));
  assert(!ValidDocumentName(".."));
  assert(!ValidDocumentName("."));
  assert(!ValidDocumentName(""));
  assert(!ValidDocumentName(std::string("state\\0.json", 11)));
  assert(!ValidDocumentName(std::string(129, 'a')));
  assert(ValidAssetPath("index.html"));
  assert(ValidAssetPath("assets/index-A8x.js"));
  assert(ValidAssetPath("favicons/en.wikipedia.org.png"));
  assert(!ValidAssetPath("../index.html"));
  assert(!ValidAssetPath("assets/../../index.html"));
  assert(!ValidAssetPath("assets/%2e%2e/index.html"));
  assert(!ValidAssetPath("assets/%2fetc/passwd"));
  assert(!ValidAssetPath("assets//index.js"));
  assert(!ValidAssetPath("assets/"));
  assert(!ValidAssetPath("/assets/index.js"));
  assert(!ValidAssetPath("assets\\\\index.js"));
  assert(!ValidAssetPath("assets/index.js?url=file:///etc/passwd"));
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-host-policy-test-') as scratch:
            scratch = pathlib.Path(scratch)
            cpp = scratch / 'policy.cc'
            cpp.write_text(code)
            binary = scratch / 'policy'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Werror', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE), str(cpp), '-o', str(binary)], check=True, capture_output=True)
            subprocess.run([str(binary)], check=True)


    def test_javascript_urls_are_found_under_any_number_of_view_source_prefixes(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            self.skipTest('C++ compiler is unavailable')
        code = r'''#include <cassert>
#include "ardia/desktop/ac_desktop_policy.h"
int main() {
  using namespace ardia::desktop_policy;
  assert(IsJavaScriptUrl("javascript:alert(1)"));
  assert(IsJavaScriptUrl("JavaScript:alert(1)"));
  assert(IsJavaScriptUrl("  javascript:alert(1)"));
  assert(IsJavaScriptUrl("java\tscript:alert(1)"));
  assert(IsJavaScriptUrl("view-source:javascript:alert(1)"));
  assert(IsJavaScriptUrl("VIEW-SOURCE:JavaScript:alert(1)"));
  assert(IsJavaScriptUrl("view-source:view-source:javascript:alert(1)"));
  assert(IsJavaScriptUrl("view-source: javascript:alert(1)"));
  assert(IsJavaScriptUrl("view-\nsource:java\rscript:alert(1)"));
  assert(!IsJavaScriptUrl("view-source:https://example.com/javascript:"));
  assert(!IsJavaScriptUrl("https://example.com/?q=javascript:alert(1)"));
  assert(!IsJavaScriptUrl("view-source:"));
  assert(!IsJavaScriptUrl("javascript"));
  assert(!IsJavaScriptUrl(""));
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-javascript-url-test-') as scratch:
            scratch = pathlib.Path(scratch)
            cpp = scratch / 'javascript_url.cc'
            cpp.write_text(code)
            binary = scratch / 'javascript_url'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Werror', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE), str(cpp), '-o', str(binary)], check=True, capture_output=True)
            subprocess.run([str(binary)], check=True)

    def test_the_host_url_guards_refuse_javascript_under_view_source(self):
        host = (SOURCE / 'ardia' / 'linux' / 'ac_linux_host.cc').read_text()
        self.assertEqual(host.count('url.SchemeIs("javascript") || desktop_policy::IsJavaScriptUrl(text)'), 2)

    def test_stored_document_reads_distinguish_missing_from_failed(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            self.skipTest('C++ compiler is unavailable')
        code = r'''#include <cassert>
#include <cerrno>
#include "ardia/desktop/ac_desktop_policy.h"
int main() {
  using namespace ardia::desktop_policy;
  assert(ClassifyStoredRead(ENOENT, false) == StoredRead::kMissing);
  assert(ClassifyStoredRead(0, true) == StoredRead::kFound);
  assert(ClassifyStoredRead(0, false) == StoredRead::kFailed);
  assert(ClassifyStoredRead(EACCES, false) == StoredRead::kFailed);
  assert(ClassifyStoredRead(EIO, false) == StoredRead::kFailed);
  assert(ClassifyStoredRead(ENOTDIR, false) == StoredRead::kFailed);
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-stored-read-test-') as scratch:
            scratch = pathlib.Path(scratch)
            cpp = scratch / 'stored.cc'
            cpp.write_text(code)
            binary = scratch / 'stored'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Werror', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE), str(cpp), '-o', str(binary)], check=True, capture_output=True)
            subprocess.run([str(binary)], check=True)


    def test_only_the_sync_state_may_exceed_the_document_limit_and_its_bound_covers_every_sealed_state(self):
        compiler = shutil.which('clang++') or shutil.which('c++')
        if compiler is None:
            self.skipTest('C++ compiler is unavailable')
        code = r'''#include <cassert>
#include "ardia/desktop/ac_desktop_policy.h"
#include "ardia/linux/ac_linux_sync.h"
int main() {
  using namespace ardia;
  constexpr size_t mib = 1024 * 1024;
  static_assert(desktop_policy::kDocumentLimit == 8 * mib);
  assert(desktop_policy::DocumentLimit(desktop_policy::kSyncStateDocument) == desktop_policy::kSyncStateDocumentLimit);
  assert(desktop_policy::DocumentLimit("sync-state.nns") > desktop_policy::kDocumentLimit);
  for (const char* name : {"settings.json", "sync.json", "sync-journal.nns", "sync-journal-1.nns", "sync-state.nns.bak", "live.json"})
    assert(desktop_policy::DocumentLimit(name) == desktop_policy::kDocumentLimit);
  constexpr size_t plain = 4 + linux_sync::kMaxPayloadBytes;
  constexpr size_t padded = (plain + linux_sync::kFilePadding - 1) / linux_sync::kFilePadding * linux_sync::kFilePadding;
  constexpr size_t sealed = 4 + linux_sync::kNonceBytes + padded + linux_sync::kTagBytes;
  static_assert(4 * ((sealed + 2) / 3) <= desktop_policy::kSyncStateDocumentLimit);
  static_assert(desktop_policy::kSyncStateDocumentLimit <= 48 * mib);
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-document-limit-test-') as scratch:
            scratch = pathlib.Path(scratch)
            cpp = scratch / 'limit.cc'
            cpp.write_text(code)
            binary = scratch / 'limit'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Werror', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE), str(cpp), '-o', str(binary)], check=True, capture_output=True)
            subprocess.run([str(binary)], check=True)


if __name__ == '__main__':
    unittest.main()
