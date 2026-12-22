import pathlib
import re
import shutil
import tempfile
import unittest

from sanitized_scenarios import build_and_run


TESTS = pathlib.Path(__file__).resolve().parent
SOURCE = TESTS.parent / "ac_tracing.cc"
STUBS = TESTS / "tracing"


@unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
class TracingTests(unittest.TestCase):
    def test_a_trace_starts_once_stops_when_unconfirmed_and_saves_or_deletes_its_file(self):
        with tempfile.TemporaryDirectory(prefix="ardia-tracing-") as scratch:
            headers = pathlib.Path(scratch) / "headers"
            for name in re.findall(r'^#include "([^"]+)"', SOURCE.read_text(), re.MULTILINE):
                header = headers / name
                header.parent.mkdir(parents=True, exist_ok=True)
                header.write_text('#include "fake_chromium.h"\n')
            build_and_run(self, [SOURCE, STUBS / "scenarios.cc"], [headers, STUBS], "tracing scenarios passed", scratch)


if __name__ == "__main__":
    unittest.main()
