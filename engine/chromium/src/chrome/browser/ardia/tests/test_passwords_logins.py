import pathlib
import shutil
import subprocess
import tempfile
import unittest


TESTS = pathlib.Path(__file__).resolve().parent
ROOT = TESTS.parent
STUBS = TESTS / "passwords_logins"
REPLACE_STUBS = TESTS / "passwords_replace"
SOURCE = ROOT / "ac_passwords_logins.cc"
BUILD_CONFIG = (
    "#pragma once\n"
    "#define BUILDFLAG(flag) (BUILDFLAG_INTERNAL_##flag())\n"
    "#define BUILDFLAG_INTERNAL_IS_WIN() (0)\n"
)


class PasswordsLoginsTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
    def test_a_login_with_an_empty_password_is_listed_as_passwordless_not_left_out(self):
        with tempfile.TemporaryDirectory(prefix="ardia-passwords-logins-") as directory:
            build = pathlib.Path(directory) / "build"
            build.mkdir()
            (build / "build_config.h").write_text(BUILD_CONFIG)
            executable = pathlib.Path(directory) / "logins"
            compiled = subprocess.run([
                "clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-Wno-missing-field-initializers", "-g",
                "-fsanitize=address,undefined", "-fno-omit-frame-pointer",
                "-I", directory, "-I", str(STUBS), "-I", str(REPLACE_STUBS), "-I", str(ROOT.parents[2]),
                str(SOURCE), str(STUBS / "scenarios.cc"), "-o", str(executable),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("passwords logins scenarios passed", result.stdout)


if __name__ == "__main__":
    unittest.main()
