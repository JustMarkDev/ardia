import pathlib
import re
import shutil
import tempfile
import unittest

import sanitized_scenarios


TESTS = pathlib.Path(__file__).resolve().parent
ENGINE = TESTS.parents[5]
PATCH = ENGINE / "patches/chromium-mac-passkey-configured-cached.patch"
RESTORATION = ENGINE / "patches/chromium-mac-window-restoration.patch"
WINDOW = ENGINE / "ardiacore/src/ardia/core/ardiacore_window.mm"


def patched_source():
    def section(path, start, end=None):
        hunk = PATCH.read_text().split(f"+++ b/{path}\n")[1].split("--- a/")[0]
        text = "\n".join(line[1:] for line in hunk.splitlines() if line.startswith((" ", "+")))
        return text[text.index(start):text.index(end) if end else None]

    cache = section("device/fido/mac/icloud_keychain_sys.mm", "namespace {\n\nusing PasskeyReply",
                    "SystemInterface::~SystemInterface")
    delegate = section("chrome/browser/webauthn/chrome_authenticator_request_delegate_mac.mm",
                       "static bool g_override =")
    live = section("content/browser/webauth/is_uvpaa.cc", "namespace {", "#elif BUILDFLAG(IS_WIN)")
    source = "namespace device::fido::icloud_keychain {\n" + cache + "}\n" + delegate + "\n" + live
    source = re.sub(
        r"\[ASAuthorizationWebBrowserPublicKeyCredentialManager\s+isDeviceConfiguredForPasskeys\]",
        "BackgroundAnswer()", source,
    )
    for original, fake in [
        ("@available(macOS 26.2, *)", "true"),
        ("__builtin_available(macOS 26.2, *)", "true"),
        ("API_AVAILABLE(macos(26.2))", ""),
        (" GUARDED_BY(lock)", ""),
        ("dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^", "[]"),
        ("@autoreleasepool", ""),
        ("[NSFileManager defaultManager].ubiquityIdentityToken != nil", "drive_available"),
    ]:
        if original not in source:
            raise AssertionError(f"Missing platform seam: {original}")
        source = source.replace(original, fake)
    return source


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class PasskeyDefaultsTests(unittest.TestCase):
    def test_profile_and_live_queries_share_one_background_refresh(self):
        with tempfile.TemporaryDirectory(prefix="ardia-passkey-defaults-") as directory:
            (pathlib.Path(directory) / "delegate.inc").write_text(patched_source())
            init = WINDOW.read_text().split("- (instancetype)initWithContentRect:")[1].split("return self;")[0]
            setting = re.search(r"_host->ns_window\(\)\.restorable = \w+;", init)
            self.assertIsNotNone(setting)
            (pathlib.Path(directory) / "window.inc").write_text(setting.group())
            guards = []
            for method in ("invalidateRestorableState", "saveRestorableState", "reallySaveRestorableState"):
                hunk = RESTORATION.read_text().split(f"- (void){method} {{")[1].split("@@")[0]
                guard = "\n".join(line[1:] for line in hunk.splitlines() if line.startswith("+"))
                guards.append("[](Host& self, bool& _willUpdateRestorableState) {\n" + guard + "\n}")
            (pathlib.Path(directory) / "guards.inc").write_text(",\n".join(guards))
            sanitized_scenarios.build_and_run(
                self, [TESTS / "passkey_defaults/scenarios.cc"], [directory, TESTS / "cli_fastpaths"],
                "passkey defaults passed", directory=directory,
            )


if __name__ == "__main__":
    unittest.main()
