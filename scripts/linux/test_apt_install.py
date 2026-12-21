import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("apt-install.sh")


class AptInstallTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.cache = self.root / "cache"
        self.log = self.root / "calls"
        self.eatmydata = self.root / "eatmydata"
        self.script = self.root / SCRIPT.name
        self.script.write_text(SCRIPT.read_text().replace("/usr/bin/eatmydata", str(self.eatmydata)))
        sudo = self.root / "sudo"
        sudo.write_text('''#!/usr/bin/env bash
set -eu
echo "$*" >> "$CALLS"
case " $* " in
  *" dpkg "*" -i "*) exit "${DPKG_RC:-1}" ;;
  *" --with-source "*)
    if [ "${INTERRUPTED:-}" = yes ]; then echo "E: dpkg was interrupted"; exit 100; fi
    echo "Local archives"
    exit "${OFFLINE_RC:-0}" ;;
  *" install "*)
    if [[ "$*" == *Dir::Cache::archives=* ]]; then
      printf package > "$ARDIA_APT_CACHE/debs/tool.deb"
      if [[ "$*" == *libasound2t64* ]]; then printf alsa > "$ARDIA_APT_CACHE/debs/libasound2t64_1_arm64.deb"; fi
      printf dependency > "$ARDIA_APT_CACHE/debs/lib.deb"
    fi
    exit "${INSTALL_RC:-0}" ;;
esac
''')
        sudo.chmod(0o755)
        query = self.root / "dpkg-query"
        query.write_text('#!/bin/sh\necho "${PACKAGE_STATUS:-installed}"\n')
        query.chmod(0o755)

    def install(self, *packages, status=0, **options):
        self.log.write_text("")
        env = dict(os.environ, PATH=f"{self.root}:{os.environ['PATH']}", CALLS=str(self.log),
                   ARDIA_APT_CACHE=str(self.cache), ARDIA_APT_OFFLINE="1", ARDIA_APT_EATMYDATA="0",
                   RUNNER_TEMP=str(self.root))
        env.update(options)
        result = subprocess.run(["bash", str(self.script), *packages], env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, status, result.stdout + result.stderr)
        return self.log.read_text()

    def test_ci_install_options_survive_missing_eatmydata_and_mirror_fallback(self):
        cold = self.install("tool", ARDIA_APT_EATMYDATA="1")
        retry = self.install("tool", ARDIA_APT_EATMYDATA="1", OFFLINE_RC="100")
        self.assertLess(retry.index("--with-source"), retry.index(" update "))
        self.assertLess(retry.index(" update "), retry.index("--fix-broken --no-remove tool"))
        installs = [line for line in (cold + retry).splitlines() if " install " in line]
        self.assertEqual(len(installs), 3)
        for line in installs:
            self.assertNotIn("eatmydata", line)
            self.assertIn("-o DPkg::Options::=--force-unsafe-io", line)
            for folder in ("doc", "man", "info"):
                self.assertIn(f"-o DPkg::Options::=--path-exclude=/usr/share/{folder}/*", line)
            self.assertLess(line.index("--path-exclude=/usr/share/doc/*"),
                            line.index("-o DPkg::Options::=--path-include=/usr/share/doc/*/copyright"))

    def test_documentation_filter_can_be_set_independently_of_eatmydata(self):
        self.assertIn("--path-exclude", self.install("tool", ARDIA_APT_NO_DOCS="1"))
        self.assertNotIn("--path-exclude", self.install("tool", ARDIA_APT_EATMYDATA="1", ARDIA_APT_NO_DOCS="0"))

    def test_sudo_wraps_apt_and_interrupted_dpkg_only_when_opted_in(self):
        self.eatmydata.write_text("#!/bin/sh\nexit 99\n")
        self.eatmydata.chmod(0o755)
        default = self.install("tool")
        self.assertNotIn("eatmydata", default)
        self.assertNotIn("--path-exclude", default)
        calls = self.install("tool", ARDIA_APT_EATMYDATA="1", INTERRUPTED="yes")
        self.assertEqual(calls.count(f"{self.eatmydata} apt-get "), 3)
        self.assertIn(f"{self.eatmydata} dpkg --configure -a", calls)
        self.assertNotIn("LD_PRELOAD", calls)

    def test_miss_populates_archives_then_resolves_only_local_sources(self):
        cold = self.install("xauth", "xvfb")
        self.assertLess(cold.index(" update "), cold.index(" install "))
        warm = self.install("xvfb", "xauth", "xvfb")
        self.assertEqual(len(warm.splitlines()), 2)
        self.assertLess(warm.index(" dpkg "), warm.index(" apt-get "))
        self.assertIn("Dir::Etc::sourcelist= -o Dir::Etc::sourceparts= ", warm)
        self.assertEqual(warm.count("--with-source "), 2)
        self.assertIn("--no-remove", warm)
        self.assertNotIn(" update ", warm)

    def test_verified_archives_use_dpkg_and_check_requested_packages(self):
        cold = self.install("tool")
        self.assertIn(" install ", cold)
        self.assertNotIn("--refuse-downgrade", cold)
        calls = self.install("tool", DPKG_RC="0", ARDIA_APT_NO_DOCS="1")
        self.assertIn("dpkg --force-unsafe-io --path-exclude=/usr/share/doc/*", calls)
        self.assertIn(f"--auto-deconfigure --refuse-downgrade --skip-same-version -i {self.cache}/debs/lib.deb {self.cache}/debs/tool.deb", calls)
        self.assertNotIn("apt-get", calls)
        missing = self.install("tool", DPKG_RC="0", PACKAGE_STATUS="unpacked")
        self.assertLess(missing.index(" dpkg "), missing.index("--with-source"))

    def test_only_verified_alsa_archives_replace_the_build_runner_oss_provider(self):
        opts = dict(ARDIA_APT_REPLACE_OSS="1", DPKG_RC="0")
        purge = "dpkg --purge --force-depends liboss4-salsa-asound2"
        self.assertNotIn(purge, self.install("libasound2t64", **opts))
        self.assertNotIn(purge, self.install("libasound2t64", DPKG_RC="0"))
        calls = self.install("libasound2t64", **opts)
        self.assertIn(purge, calls)
        self.assertLess(calls.index(purge), calls.index("dpkg --force-unsafe-io"))
        (self.cache / "debs/libasound2t64_1_arm64.deb").write_text("corrupt")
        self.assertNotIn(purge, self.install("libasound2t64", **opts))

    def test_missing_corrupt_stale_and_mismatched_caches_refresh(self):
        self.install("tool")
        for path, value in [("debs/lib.deb", None), ("debs/tool.deb", "corrupt"),
                            ("lists-fetched", "1"), ("packages", "other")]:
            with self.subTest(path=path):
                file = self.cache / path
                if value is None:
                    file.unlink()
                else:
                    file.write_text(value)
                calls = self.install("tool")
                self.assertNotIn(" dpkg ", calls)
                self.assertNotIn("--with-source", calls)
                self.assertIn(" update ", calls)
                self.assertIn("--with-source", self.install("tool"))

    def test_offline_failure_recovers_or_propagates_mirror_failure(self):
        self.install("tool")
        calls = self.install("tool", OFFLINE_RC="100")
        self.assertLess(calls.index("--with-source"), calls.index(" update "))
        self.assertLess(calls.index(" update "), calls.rindex(" install "))
        self.assertIn("--fix-broken --no-remove tool", calls)
        self.assertIn("--with-source", self.install("tool"))
        calls = self.install("tool", INTERRUPTED="yes", INSTALL_RC="42", status=42)
        self.assertLess(calls.index("dpkg --configure -a"), calls.index(" update "))

    def test_portable_subset_reuses_full_cache_without_requesting_mesa(self):
        self.install("tool", "xvfb", "xauth", "mesa-vulkan-drivers")
        calls = self.install(
            "tool",
            ARDIA_APT_CACHE_EXTRA="xvfb xauth mesa-vulkan-drivers",
            ARDIA_APT_CACHE_READ_ONLY="true",
        )
        self.assertIn("--with-source", calls)
        self.assertNotIn(" dpkg ", calls)
        for skipped in ("xvfb", "xauth", "mesa-vulkan-drivers"):
            self.assertNotIn(skipped, calls)
        self.assertIn(" update ", self.install("tool", ARDIA_APT_CACHE_READ_ONLY="true"))
        self.assertIn("--with-source", self.install("tool", "xvfb", "xauth", "mesa-vulkan-drivers"))

    def test_timeout_wrapper_sets_https_timeout_and_retries_stalled_mirror_once(self):
        timeout_log = self.root / "timeouts"
        counter = self.root / "timeout-count"
        timeout_bin = self.root / "timeout"
        timeout_bin.write_text('''#!/usr/bin/env bash
set -eu
duration="$1"
shift
echo "$duration $*" >> "$TIMEOUT_LOG"
n=0
[ -f "$TIMEOUT_COUNTER" ] && n=$(cat "$TIMEOUT_COUNTER")
n=$((n + 1))
echo "$n" > "$TIMEOUT_COUNTER"
if [ "$n" -le "${FAIL_TIMEOUTS:-0}" ]; then
  exit 124
fi
exec "$@"
''')
        timeout_bin.chmod(0o755)
        timeout_log.write_text("")
        counter.write_text("0")
        calls = self.install(
            "tool",
            ARDIA_APT_TIMEOUT_SECONDS="75",
            TIMEOUT_LOG=str(timeout_log),
            TIMEOUT_COUNTER=str(counter),
            FAIL_TIMEOUTS="1",
        )
        self.assertIn("-o Acquire::https::Timeout=30", calls)
        logged = timeout_log.read_text().splitlines()
        self.assertEqual(len(logged), 3)
        self.assertTrue(all(line.startswith("75 ") for line in logged))
        timeout_log.write_text("")
        counter.write_text("0")
        self.install(
            "tool",
            status=124,
            ARDIA_APT_OFFLINE="0",
            ARDIA_APT_TIMEOUT_SECONDS="75",
            TIMEOUT_LOG=str(timeout_log),
            TIMEOUT_COUNTER=str(counter),
            FAIL_TIMEOUTS="2",
        )
        self.assertEqual(len(timeout_log.read_text().splitlines()), 2)
        for bad in ("0", "-5", "abc"):
            with self.subTest(bad=bad):
                calls = self.install("tool", status=2, ARDIA_APT_TIMEOUT_SECONDS=bad)
                self.assertEqual(calls, "")
        timeout_bin.write_text('''#!/usr/bin/env bash
set -eu
duration="$1"
shift
echo "$duration $*" >> "$TIMEOUT_LOG"
case " $* " in
  *" install "*) exit 124 ;;
  *" dpkg --configure -a "*) exit 124 ;;
esac
exec "$@"
''')
        timeout_bin.chmod(0o755)
        timeout_log.write_text("")
        self.install(
            "tool",
            status=124,
            ARDIA_APT_OFFLINE="0",
            ARDIA_APT_TIMEOUT_SECONDS="75",
            TIMEOUT_LOG=str(timeout_log),
        )
        recovery_lines = timeout_log.read_text().splitlines()
        self.assertEqual(len(recovery_lines), 3)
        self.assertIn("dpkg --configure -a", recovery_lines[2])
        self.assertTrue(recovery_lines[2].startswith("75 "))
