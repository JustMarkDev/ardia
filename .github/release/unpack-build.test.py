import io
from pathlib import Path
import plistlib
import subprocess
import sys
import tarfile
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("unpack-build.py")
APP = "Ardia.xcarchive/Products/Applications/Ardia.app"
INFO = plistlib.dumps(dict(CFBundleIdentifier="com.ardia.browser", CFBundleExecutable="Ardia", CFBundleShortVersionString="1.2.3"))


def archive(extra):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as tar:
        for path, value in [("provenance.txt", b"port"), (f"{APP}/Contents/Info.plist", INFO),
                            (f"{APP}/Contents/MacOS/Ardia", b"binary"), *extra]:
            member = tarfile.TarInfo(path)
            if isinstance(value, str):
                member.type = tarfile.SYMTYPE
                member.linkname = value
                tar.addfile(member)
            else:
                member.mode = 0o755
                member.size = len(value)
                tar.addfile(member, io.BytesIO(value))
    return buffer.getvalue()


class Unpack(unittest.TestCase):
    def check(self, extra, error=None, version="1.2.3", truncate=False):
        data = archive(extra)
        for compressed in ([True] if truncate else [False, True]):
            with self.subTest(compressed=compressed, extra=extra), tempfile.TemporaryDirectory() as temp:
                source = Path(temp, "build ; test.tar.zst" if compressed else "build.tar")
                dest = Path(temp, "out")
                encoded = subprocess.check_output(["zstd", "-qc"], input=data) if compressed else data
                source.write_bytes(encoded[:-1] if truncate else encoded)
                result = subprocess.run([sys.executable, "-I", SCRIPT, source, dest, version], capture_output=True, text=True)
                if error:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(error, result.stderr)
                else:
                    self.assertEqual(result.returncode, 0, result.stderr)
                    link = dest / APP / "Current"
                    self.assertTrue(link.is_symlink())
                    self.assertEqual(link.read_bytes(), b"binary")
                    self.assertTrue(link.stat().st_mode & 0o111)

    def test_bundles(self):
        self.check([(f"{APP}/Current", "Contents/MacOS/Ardia")])
        self.check([], "CFBundleShortVersionString", version="1.2.4")
        self.check([], "invalid zstd stream", truncate=True)

    def test_rejected_members(self):
        self.check([(f"{APP}/../escape", b"")], "component")
        self.check([("/absolute", b"")], "absolute")
        self.check([("provenance.txt", b"repeat")], "appears twice")
        self.check([(f"{APP}/link", "../outside")], "points outside")
        self.check([(f"{APP}/link", "Contents"), (f"{APP}/link/file", b"")], "goes through the symlink")


if __name__ == "__main__":
    unittest.main()
