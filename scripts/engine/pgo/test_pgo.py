import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[3]
BUILD = ROOT / "engine/patches/build"
sys.path.insert(0, str(BUILD))
import pgo
import stage


class Profiles(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.data = pgo.INDEXED + bytes(16)
        self.platform, self.version, self.revision = pgo.identity("linux-x64")
        self.pin = dict(platform=self.platform, chromium=self.version, revision=self.revision, source="1" * 40,
                        sha256=hashlib.sha256(self.data).hexdigest(), bytes=len(self.data))

    def manifest(self, *pins):
        return json.dumps({"schema": 1, "profiles": pins})

    def test_manifest_rejects_ambiguous_or_invalid_pins(self):
        self.assertEqual(pgo.parse(self.manifest(self.pin))[pgo.identity(self.platform)], self.pin)
        for text in ['{"schema":1,"schema":1,"profiles":[]}', '{}', self.manifest(self.pin, self.pin),
                     self.manifest(dict(self.pin, sha256="f" * 63)), self.manifest(dict(self.pin, source="../")),
                     self.manifest(dict(self.pin, platform="win")), self.manifest(dict(self.pin, bytes=0)),
                     self.manifest(dict(self.pin, revision="main")), self.manifest(dict(self.pin, chromium=""))]:
            with self.subTest(text=text), self.assertRaises(ValueError):
                pgo.parse(text)

    def test_download_and_cache_require_identical_sha256(self):
        def download(command, check):
            self.assertTrue(check)
            self.assertEqual(command[-1], f"https://github.com/ardia-browser/ardia/releases/download/pgo-{'1' * 40}/{pgo.asset(self.pin)}")
            Path(command[-2]).write_bytes(data)

        with patch.object(pgo.subprocess, "run", side_effect=download) as fetch:
            data = self.data[:-1] + b"1"
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                pgo.resolve(self.pin, self.root)
            self.assertEqual(list(self.root.iterdir()), [])
            data = self.data
            path = pgo.resolve(self.pin, self.root)
            self.assertEqual(pgo.resolve(self.pin, self.root), path)
            path.write_bytes(data[:-1] + b"2")
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                pgo.resolve(self.pin, self.root)
            self.assertEqual(fetch.call_count, 2)

    def test_candidate_round_trips_and_rejects_corruption_before_upload(self):
        profile = self.root / "candidate.profdata"
        profile.write_bytes(self.data)
        cmd = [sys.executable, "-I", str(BUILD / "pgo.py")]
        result = subprocess.check_output([*cmd, "candidate", self.platform, profile, self.pin["source"]], text=True)
        manifest = (self.root / "pgo-profiles.json").read_text()
        self.assertIn(manifest, result)
        self.assertEqual(pgo.parse(manifest)[pgo.identity(self.platform)], self.pin)
        verify = [*cmd, "verify", self.platform, self.root, self.pin["source"]]
        subprocess.run(verify, check=True)
        (self.root / pgo.asset(self.pin)).write_bytes(self.data[:-1] + b"1")
        self.assertIn("SHA-256", subprocess.run(verify, capture_output=True, text=True).stderr)

    def test_all_targets_use_only_matching_release_pins_and_isolate_phase_one(self):
        dest = self.root / "engine/patches/build"
        dest.mkdir(parents=True)
        for name in ("pgo.py", "helium-pins.ini", "env.sh", "target_config.py", "gn_defines.sh"):
            shutil.copy(BUILD / name, dest)
        src = self.root / "chromium_git/chromium/src"
        subprocess.run(["git", "init", "-q", src], check=True)
        cache = src / "chrome/build/pgo_profiles"
        cache.mkdir(parents=True)
        for platform in sorted(pgo.PLATFORMS):
            os_name, cpu = platform.split("-")
            env = dict(os.environ, AC_CHROMIUM_BUILD=str(self.root), AC_REPO=str(self.root),
                       AC_TARGET_OS=os_name, AC_TARGET_CPU=cpu, WIN_CPU=cpu, AC_PGO_DATA="")
            folder = ROOT / "scripts/windows/engine" if os_name == "win" else dest
            pin = dict(self.pin, platform=platform)
            path = cache / pgo.asset(pin)
            path.write_bytes(self.data)
            for mode in ("missing", "stale", "different-tree", "match", "instrument", "corrupt"):
                with self.subTest(platform=platform, mode=mode):
                    (src / ".git/HEAD").write_text(("2" * 40 if mode == "different-tree" else self.revision) + "\n")
                    row = dict(pin, revision="0" * 40) if mode == "stale" else pin
                    if mode == "corrupt":
                        path.write_bytes(self.data[:-1] + b"1")
                    (self.root / "engine/pgo-profiles.json").write_text(self.manifest(*([] if mode == "missing" else [row])))
                    phase = "1" if mode == "instrument" else ""
                    source = "build-env.sh" if os_name == "win" else "env.sh"
                    result = subprocess.run(["bash", "-euc",
                        'source "$1/$2"; source "$1/gn_defines.sh"; printf "%s\\n" "$GN_OUT_CONFIGS" "${_gn_args[@]}"',
                        "bash", folder, source], env=dict(env, AC_PGO_PHASE=phase, GN_OUT_CONFIGS="PGO_Instrument" if phase else ""),
                        capture_output=True, text=True)
                    if mode == "corrupt":
                        self.assertNotEqual(result.returncode, 0)
                        self.assertIn("SHA-256", result.stderr)
                        continue
                    self.assertEqual(result.returncode, 0, result.stderr)
                    output, *flags = result.stdout.splitlines()
                    self.assertEqual(output == "PGO_Instrument", bool(phase))
                    self.assertIn(f'target_os="{os_name}"', flags)
                    self.assertIn(f'target_cpu="{cpu}"', flags)
                    self.assertIn("is_official_build=true", flags)
                    self.assertNotIn("use_thin_lto=false", flags)
                    self.assertEqual([f for f in flags if f.startswith("chrome_pgo_phase=")], ["chrome_pgo_phase=" + (phase or "2")])
                    self.assertEqual([f for f in flags if f.startswith("pgo_data_path=")], [f'pgo_data_path="{path}"'] if mode == "match" else [])

    def test_training_accepts_only_the_requested_seed_and_checked_out_commit(self):
        subprocess.run(["git", "init", "-q", self.root], check=True)
        command = [sys.executable, "-I", str(BUILD / "pgo.py"), "check", self.platform, self.root]
        (self.root / ".git/HEAD").write_text(self.revision + "\n")
        for ref in ("pinned", self.version, "refs/tags/" + self.version, self.revision):
            subprocess.run([*command, ref], check=True)
        self.assertNotEqual(subprocess.run([*command, "main"], capture_output=True).returncode, 0)
        (self.root / ".git/HEAD").write_text("2" * 40 + "\n")
        self.assertNotEqual(subprocess.run([*command, self.version], capture_output=True).returncode, 0)

    def test_runtime_staging_rejects_release_outputs_and_preserves_the_browser(self):
        out = self.root / "PGO_Instrument"
        out.mkdir()
        flags = 'target_os="win"\ntarget_cpu="arm64"\nchrome_pgo_phase='
        (out / "args.gn").write_text(flags + "2")
        with self.assertRaisesRegex(ValueError, "phase-one"):
            stage.stage(out, "win-arm64", self.root)
        (out / "args.gn").write_text(flags + "1")
        for path in ("chrome.exe", "chrome.dll", "locales", "icudtl.dat", "resources.pak", "private.obj"):
            (out / path).touch()
        stage.stage(out, "win-arm64", self.root)
        with tarfile.open(self.root / "browser.tar") as archive:
            self.assertEqual(set(archive.getnames()), {"chrome.exe", "chrome.dll", "locales", "icudtl.dat", "resources.pak"})
