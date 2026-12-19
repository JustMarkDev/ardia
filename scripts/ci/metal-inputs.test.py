import contextlib
import importlib.util
import io
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


class MetalInputsTest(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("metal_inputs", Path(__file__).with_name("metal-inputs.py"))
        self.metal = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.metal)

    def test_build_script_inputs(self):
        source = (Path(__file__).resolve().parents[2] / self.metal.APPLE / "build.rs").read_text()
        paths = {"Cargo.toml"}
        for value in re.findall(r'cargo::?rerun-if-changed=([^"]+)', source):
            if value == "{rel_path}":
                array = re.search(r'let relative_src_paths = \[(.*?)\];', source, re.S).group(1)
                paths.update(re.findall(r'"([^"]+)"', array))
            elif value.startswith("{"):
                paths.add(re.search(r'let ' + re.escape(value[1:-1]) + r' = "([^"]+)";', source).group(1))
            else:
                paths.add(value)
        self.assertEqual(set(self.metal.FILES), paths)
        variables = re.findall(r'cargo::?rerun-if-env-changed=([^"]+)', source)
        self.assertEqual(set(self.metal.ENV), {"XCODE", *variables})

    def test_release_profiles_use_the_port_checkout(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, XCODE="27A1"):
            workspace = Path(directory)
            root = workspace / "gpui"
            (root / self.metal.APPLE).mkdir(parents=True)
            for name in ["Cargo.lock", "rust-toolchain.toml", *(self.metal.APPLE / f for f in self.metal.FILES)]:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"input")
            stamp = workspace / ".gpui-target/gpui-metal-inputs.sha256"

            def run(command, *options):
                return subprocess.run([sys.executable, "-I", self.metal.__file__, command, stamp, *options],
                                      cwd=workspace, capture_output=True).returncode

            for profile in ("release", "x86_64-apple-darwin/release"):
                args = ("--root", root, "--profile", profile)
                out = stamp.parent / profile / "build/gpui_apple/abcd/out"
                out.mkdir(parents=True)
                for file in ("shaders.metallib", "shaders.stamp"):
                    (out / file).write_text(profile)
                self.assertEqual(run("cached", *args), 0)
                self.assertEqual(run("cached"), 1)
                self.assertEqual(run("record", *args), 0)
                self.assertEqual(run("verify", *args), 0)
                self.assertNotEqual(run("verify", "--root", root), 0)
                self.assertNotEqual(run("verify", "--profile", profile), 0)
                for path in [root / "Cargo.lock", root / "rust-toolchain.toml",
                             root / self.metal.APPLE / "build.rs", out / "shaders.metallib"]:
                    data = path.read_bytes()
                    path.write_bytes(b"changed")
                    self.assertEqual(run("verify", *args), 1)
                    path.unlink()
                    self.assertEqual(run("verify", *args), 1)
                    path.write_bytes(data)

    def test_cached_requires_one_complete_pair_in_the_same_directory_and_xcode(self):
        for layout in ("gpui_apple/abcd", "gpui_apple-abcd"):
            with self.subTest(layout=layout), tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, XCODE="27A1"):
                stamp = Path(directory) / "inputs"
                out = stamp.parent / "debug/build" / layout / "out"
                other = out.parent.parent / "other" / "out"
                for folder in (out, other):
                    folder.mkdir(parents=True)
                (out / "shaders.metallib").write_bytes(b"library")
                (other / "shaders.stamp").write_bytes(b"stamp")
                self.assertEqual(self.metal.main("cached", stamp), 1)
                (out / "shaders.stamp").write_bytes(b"stamp")
                self.assertEqual(self.metal.main("cached", stamp), 0)
                self.assertFalse(stamp.exists())
                with patch.dict(os.environ, XCODE=""):
                    self.assertEqual(self.metal.main("cached", stamp), 1)
                for path in out.iterdir():
                    path.write_bytes(b"")
                    self.assertEqual(self.metal.main("cached", stamp), 1)
                    path.write_bytes(b"restored")

    def test_fallback_serializes_installation_and_retries_after_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            installer = root / "scripts/ci/metal-toolchain.sh"
            installer.parent.mkdir(parents=True)
            installer.write_text('#!/bin/bash\necho setup\necho attempt >> "$RUNNER_TEMP/log"\nexit "$RESULT"\n')
            installer.chmod(0o755)
            fallback = root / "xcrun"
            source = Path(self.metal.__file__).with_name("metal-fallback") / "xcrun"
            fallback.write_text(source.read_text().replace('exec /usr/bin/xcrun', 'printf "%s\\n"'))
            fallback.chmod(0o755)
            env = dict(os.environ, GITHUB_WORKSPACE=directory, RUNNER_TEMP=directory, RESULT="7")
            ready = root / "metal-toolchain.ready"
            args = [fallback, "-sdk", "macosx", "metallib", "a path"]
            probe = subprocess.run([fallback, "metal", "--version"], env=env, capture_output=True, check=True)
            self.assertEqual(probe.stdout, b"metal\n--version\n")
            self.assertFalse((root / "log").exists())
            failed = subprocess.run(args, env=env, capture_output=True)
            self.assertEqual((failed.returncode, failed.stdout, failed.stderr), (7, b"", b"setup\n"))
            self.assertFalse(ready.exists())
            env["RESULT"] = "0"
            workers = []
            for tool in ["metal", "metallib"] * 6:
                args[3] = tool
                workers.append((tool, subprocess.Popen(args, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)))
            errors = []
            for tool, worker in workers:
                stdout, stderr = worker.communicate(timeout=15)
                self.assertEqual(worker.returncode, 0, stderr)
                self.assertEqual(stdout, f"-sdk\nmacosx\n{tool}\na path\n".encode())
                errors.append(stderr)
            self.assertEqual(b"".join(errors), b"setup\n")
            self.assertTrue(ready.is_file())
            installer.unlink()
            subprocess.run(args, env=env, check=True, capture_output=True)
            self.assertEqual((root / "log").read_text().splitlines(), ["attempt", "attempt"])

    def test_only_complete_matching_caches_skip_metal(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, XCODE="27A1"):
            root = Path(directory)
            with patch.object(self.metal, "ROOT", root), contextlib.redirect_stderr(io.StringIO()):
                (root / self.metal.APPLE).mkdir(parents=True)
                files = [root / self.metal.APPLE / name for name in self.metal.FILES]
                files.extend([root / "Cargo.lock", root / "rust-toolchain.toml"])
                for path in files:
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(b"input")
                stamp = root / "target/gpui-metal-inputs.sha256"
                for layout in ("gpui_apple/abcd", "gpui_apple-abcd"):
                    out = stamp.parent / "debug/build" / layout / "out"
                    out.mkdir(parents=True)
                    pair = [out / name for name in ("shaders.metallib", "shaders.stamp")]
                    for path in pair:
                        path.write_bytes(b"shader")
                    self.assertEqual(self.metal.main("verify", stamp), 1)
                    self.assertEqual(self.metal.main("record", stamp), 0)
                    self.assertEqual(self.metal.main("verify", stamp), 0)
                    signed = stamp.read_bytes()
                    stamp.write_bytes(signed + b"extra")
                    self.assertEqual(self.metal.main("verify", stamp), 1)
                    stamp.write_bytes(signed)
                    for path in files + pair:
                        data = path.read_bytes()
                        path.write_bytes(b"changed")
                        self.assertEqual(self.metal.main("verify", stamp), 1, path)
                        path.unlink()
                        self.assertEqual(self.metal.main("verify", stamp), 1, path)
                        path.write_bytes(data)
                    for key in self.metal.ENV:
                        with patch.dict(os.environ, {key: "changed"}):
                            self.assertEqual(self.metal.main("verify", stamp), 1, key)
                    for path in pair:
                        path.write_bytes(b"")
                        self.assertEqual(self.metal.main("verify", stamp), 1)
                        self.metal.main("record", stamp)
                        self.assertFalse(stamp.exists())
                        path.write_bytes(b"shader")


if __name__ == "__main__":
    unittest.main()
