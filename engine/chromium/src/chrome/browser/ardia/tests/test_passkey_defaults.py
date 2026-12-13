import pathlib
import re
import shutil
import tempfile
import unittest

import sanitized_scenarios


TESTS = pathlib.Path(__file__).resolve().parent
PATCH = TESTS.parents[5] / "patches/chromium-mac-passkey-configured-cached.patch"


def patched_source():
    header, implementation = PATCH.read_text().split(
        "--- a/chrome/browser/webauthn/chrome_authenticator_request_delegate_mac.mm"
    )

    def after(hunk, start):
        lines = hunk[hunk.index(start):].splitlines()
        return "\n".join(line[1:] for line in lines if line.startswith((" ", "+")))

    source = after(header, "+void WarmICloud") + "\n" + after(implementation, " static bool g_override =")
    source = re.sub(
        r"\[ASAuthorizationWebBrowserPublicKeyCredentialManager\s+isDeviceConfiguredForPasskeys\]",
        "BackgroundAnswer()", source,
    )
    for original, fake in [
        ("@available(macOS 26.2, *)", "true"),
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
    def test_pending_device_answer_does_not_block_or_duplicate_profile_queries(self):
        with tempfile.TemporaryDirectory(prefix="ardia-passkey-defaults-") as directory:
            (pathlib.Path(directory) / "delegate.inc").write_text(patched_source())
            sanitized_scenarios.build_and_run(
                self, [TESTS / "passkey_defaults/scenarios.cc"], [directory],
                "passkey defaults passed", directory=directory,
            )


if __name__ == "__main__":
    unittest.main()
