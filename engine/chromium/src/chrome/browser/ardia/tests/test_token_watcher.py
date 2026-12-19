import pathlib
import re
import shutil
import tempfile
import unittest

import sanitized_scenarios


TESTS = pathlib.Path(__file__).resolve().parent
ENGINE = TESTS.parents[5]
PATCH = ENGINE / "patches/chromium-mac-token-watcher-shared.patch"
SECURE_ENCLAVE_PATCH = ENGINE / "patches/chromium-mac-secure-enclave-token-watcher.patch"
SECURE_ENCLAVE_HELPER = "chrome/browser/enterprise/connectors/device_trust/key_management/core/mac/secure_enclave_helper_impl.mm"
CHROMIUM_WATCHER_MAKERS = {
    "crypto/apple/keychain_v2.mm": PATCH,
    SECURE_ENCLAVE_HELPER: SECURE_ENCLAVE_PATCH,
}
SERIES = ENGINE / "patches/series"
ENGINE_START = ENGINE / "ardiacore/src/ardia/core/ardiacore_engine.mm"
NEW_WATCHER = re.compile(r"\[\s*\[\s*TKTokenWatcher\s+alloc\s*\]\s+init\s*\]")


def file_hunks(path, patch=PATCH):
    return patch.read_text().split(f"+++ b/{path}\n")[1].split("--- a/")[0]


def patched_file(path, patch=PATCH):
    hunk = file_hunks(path, patch)
    return "\n".join(line[1:] for line in hunk.splitlines() if line.startswith((" ", "+")))


def added_lines(patch_text):
    return [line[1:] for line in patch_text.splitlines() if line.startswith("+") and not line.startswith("+++")]


def removed_lines(patch_text):
    return [line[1:] for line in patch_text.splitlines() if line.startswith("-") and not line.startswith("---")]


def patched_watcher():
    source = patched_file("crypto/apple/keychain_v2.mm")
    shared = source[source.index("namespace {\n\nTKTokenWatcher* SharedTokenWatcher()"):]
    shared = shared[:shared.index("\n}\n\n}\n") + 6]
    warm = source[source.index("void KeychainV2::WarmTokenWatcher() {"):]
    warm = warm[:warm.index("\n}\n", warm.index("NSArray* KeychainV2::GetTokenIDs()")) + 3]
    source = shared + "\n" + warm
    for original, fake in [
        ("[[TKTokenWatcher alloc] init]", "NewWatcher()"),
        ("TKTokenWatcher*", "Watcher*"),
        ("static Watcher* watcher = nil;", "static Watcher* watcher = nullptr;"),
        ("static dispatch_once_t once;", "static std::once_flag once;"),
        ("dispatch_once(&once, ^{", "std::call_once(once, [] {"),
        ("dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{", "Utility([] {"),
        ("@autoreleasepool ", ""),
        ("NSArray* KeychainV2::GetTokenIDs()", "std::vector<std::string> KeychainV2::GetTokenIDs()"),
        ("SharedTokenWatcher().tokenIDs", "SharedTokenWatcher()->TokenIDs()"),
    ]:
        if original not in source:
            raise AssertionError(f"Missing platform seam: {original}")
        source = source.replace(original, fake)
    return source


class TokenWatcherShapeTests(unittest.TestCase):
    def test_the_patch_is_a_mac_line_of_the_series(self):
        series = SERIES.read_text()
        self.assertIn("chromium chromium-mac-token-watcher-shared.patch mac\n", series)
        self.assertIn("chromium chromium-mac-secure-enclave-token-watcher.patch mac\n", series)

    def test_get_token_ids_reads_the_one_shared_watcher(self):
        source = patched_file("crypto/apple/keychain_v2.mm")
        self.assertEqual(len(NEW_WATCHER.findall(source)), 1)
        body = source[source.index("NSArray* KeychainV2::GetTokenIDs() {"):]
        body = body[:body.index("\n}\n")]
        self.assertIn("SharedTokenWatcher().tokenIDs", body)
        self.assertIsNone(NEW_WATCHER.search(body))

    def test_secure_enclave_support_reads_the_shared_watcher(self):
        source = patched_file(SECURE_ENCLAVE_HELPER, SECURE_ENCLAVE_PATCH)
        self.assertIn('#include "crypto/apple/keychain_v2.h"', source)
        self.assertIsNone(NEW_WATCHER.search(source))
        body = source[source.index("bool SecureEnclaveHelperImpl::IsSecureEnclaveSupported() {"):]
        body = body[:body.index("\n}\n")]
        self.assertIn("crypto::apple::KeychainV2::GetInstance().GetTokenIDs()", body)
        self.assertNotIn("TKTokenWatcher", body)

    def test_every_chromium_watcher_maker_is_patched_to_the_shared_one(self):
        remaining = 0
        for path, patch in CHROMIUM_WATCHER_MAKERS.items():
            hunks = file_hunks(path, patch)
            self.assertTrue(any(NEW_WATCHER.search(line) for line in removed_lines(hunks)),
                            f"{patch.name} should drop {path}'s own TKTokenWatcher")
            remaining += len(NEW_WATCHER.findall(patched_file(path, patch)))
        self.assertEqual(remaining, 1, "Only SharedTokenWatcher() may make a TKTokenWatcher")

    def test_the_browser_warms_the_watcher_before_chrome_main(self):
        start = ENGINE_START.read_text()
        browser = start[start.index("g_delegate = delegate;"):]
        warm = browser.index("crypto::apple::KeychainV2::WarmTokenWatcher();")
        self.assertLess(warm, browser.index("int rv = ChromeMain(argc, argv);"))
        self.assertIn('#include "crypto/apple/keychain_v2.h"', start)

    def test_no_other_engine_change_makes_a_token_watcher(self):
        makers = []
        for patch in sorted((ENGINE / "patches").glob("*.patch")):
            if patch == PATCH:
                continue
            if any(NEW_WATCHER.search(line) for line in added_lines(patch.read_text(errors="replace"))):
                makers.append(str(patch.relative_to(ENGINE)))
        for root in (ENGINE / "ardiacore/src", ENGINE / "chromium/src/chrome/browser/ardia"):
            for source in sorted(root.rglob("*")):
                if TESTS in source.parents or source.suffix not in (".mm", ".m", ".cc", ".h"):
                    continue
                if NEW_WATCHER.search(source.read_text(errors="replace")):
                    makers.append(str(source.relative_to(ENGINE)))
        self.assertEqual(makers, [], "Read crypto::apple::KeychainV2::GetInstance().GetTokenIDs() instead")


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class TokenWatcherScenarioTests(unittest.TestCase):
    def test_cold_profiles_share_one_watcher_warmed_off_the_ui_thread(self):
        with tempfile.TemporaryDirectory(prefix="ardia-token-watcher-") as directory:
            (pathlib.Path(directory) / "watcher.inc").write_text(patched_watcher())
            sanitized_scenarios.build_and_run(
                self, [TESTS / "token_watcher/scenarios.cc"], [directory],
                "token watcher passed", directory=directory,
            )


if __name__ == "__main__":
    unittest.main()
