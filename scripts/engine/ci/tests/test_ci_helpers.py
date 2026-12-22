import gzip
import hashlib
import hmac
import io
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

CI = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(CI))

import snapshot_index  # noqa: E402
import sync_tree  # noqa: E402

KEY = "k" * 40


def run(*args, env=None, check=True):
    return subprocess.run([sys.executable, "-I", *map(str, args)], capture_output=True, text=True,
                          env=dict(os.environ, **(env or {})), check=check)


def write(path, text, mode=0o644):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    os.chmod(path, mode)
    return path


class Scratch(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="engine-ci-test-"))

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)


class TripwireTest(Scratch):
    def tripwire(self, command, *extra, platform="linux-x64", generation="g1", check=False):
        return run(CI / "tripwire.py", command, "--root", self.tmp / "root", "--platform", platform,
                   "--generation", generation, "--state", self.tmp / "state", *extra, env={"TRIPWIRE_KEY": KEY}, check=check)

    def seal(self):
        return self.tripwire("seal", "--commit", "c" * 40, "--run", "1-1", check=True)

    def test_an_empty_disk_is_cold_and_a_sealed_tree_verifies(self):
        (self.tmp / "root").mkdir()
        self.assertIn("cold", self.tripwire("verify", check=True).stdout)
        write(self.tmp / "root/src/a.cc", "a")
        os.symlink("a.cc", self.tmp / "root/src/l")
        self.seal()
        self.assertIn("match", self.tripwire("verify", check=True).stdout)

    def test_format_one_verifies_then_reseals_as_two_and_detects_deletion(self):
        root = self.tmp / "root"
        path = write(root / "src/legacy.cc", "legacy")
        st = path.stat()
        row = ["src/legacy.cc", stat.S_IFREG, 0o644, st.st_size, st.st_mtime_ns, hashlib.sha256(b"legacy").hexdigest()]
        blob = (json.dumps(row) + "\n").encode()
        message = json.dumps([1, hashlib.sha256(blob).hexdigest(), "linux-x64", "g1", "old", "42"]).encode()
        seal = {"format": 1, "commit": "old", "run": "42", "mac": hmac.new(KEY.encode(), message, "sha256").hexdigest()}
        folder = root / ".ardia-ci-seal"
        folder.mkdir()
        (folder / "manifest.gz").write_bytes(gzip.compress(blob))
        (folder / "seal.json").write_text(json.dumps(seal))
        self.tripwire("verify", check=True)
        self.seal()
        self.assertEqual(json.loads((folder / "seal.json").read_text())["format"], 2)
        self.tripwire("verify", check=True)
        path.unlink()
        result = self.tripwire("verify")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/legacy.cc", result.stderr)

    def test_a_tree_with_files_and_no_seal_is_refused(self):
        write(self.tmp / "root/src/a.cc", "a")
        self.assertNotEqual(self.tripwire("verify").returncode, 0)

    def test_a_content_change_that_keeps_size_and_mtime_is_caught(self):
        a = write(self.tmp / "root/src/a.cc", "hello")
        self.seal()
        st = a.stat()
        a.write_text("hellO")
        os.utime(a, ns=(st.st_atime_ns, st.st_mtime_ns))
        result = self.tripwire("verify")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("src/a.cc", result.stderr)

    def test_manifest_version_is_bound_to_the_seal(self):
        root = self.tmp / "root"
        write(root / "a", "a")
        self.seal()
        path = root / ".ardia-ci-seal/seal.json"
        seal = json.loads(path.read_text())
        seal["format"] = 1
        path.write_text(json.dumps(seal))
        self.assertIn("invalid seal format", self.tripwire("verify").stderr)

    def test_mode_symlink_and_new_files_are_caught(self):
        write(self.tmp / "root/src/a.cc", "a")
        os.symlink("a.cc", self.tmp / "root/src/l")
        self.seal()
        os.chmod(self.tmp / "root/src/a.cc", 0o600)
        self.assertNotEqual(self.tripwire("verify").returncode, 0)
        os.chmod(self.tmp / "root/src/a.cc", 0o644)
        self.seal()
        os.unlink(self.tmp / "root/src/l")
        os.symlink("b.cc", self.tmp / "root/src/l")
        self.assertNotEqual(self.tripwire("verify").returncode, 0)
        self.seal()
        write(self.tmp / "root/src/new.cc", "n")
        self.assertNotEqual(self.tripwire("verify").returncode, 0)

    def test_a_seal_for_another_platform_or_generation_or_key_is_refused(self):
        write(self.tmp / "root/src/a.cc", "a")
        self.seal()
        self.assertNotEqual(self.tripwire("verify", platform="win-x64").returncode, 0)
        self.assertNotEqual(self.tripwire("verify", generation="g2").returncode, 0)
        other = run(CI / "tripwire.py", "verify", "--root", self.tmp / "root", "--platform", "linux-x64",
                    "--generation", "g1", "--state", self.tmp / "state", env={"TRIPWIRE_KEY": "x" * 40}, check=False)
        self.assertNotEqual(other.returncode, 0)

    def test_seal_reuses_verify_hashes_and_sees_what_the_build_changed(self):
        write(self.tmp / "root/src/a.cc", "a")
        self.seal()
        self.tripwire("verify", check=True)
        write(self.tmp / "root/src/out/a.o", "object")
        self.seal()
        self.assertIn("match", self.tripwire("verify", check=True).stdout)

    def test_a_short_key_is_refused(self):
        (self.tmp / "root").mkdir()
        result = run(CI / "tripwire.py", "verify", "--root", self.tmp / "root", "--platform", "p", "--generation", "g",
                     "--state", self.tmp / "s", env={"TRIPWIRE_KEY": "short"}, check=False)
        self.assertNotEqual(result.returncode, 0)

    def test_verify_copies_manifest_to_state_and_handles_edge_filenames_and_large_files(self):
        import tripwire

        root = self.tmp / "root"
        write(root / "lost+found/ignored.txt", "skip")
        write(root / "sub/lost+found/kept.txt", "keep")
        write(root / "dir_target/inside.txt", "inside")
        os.symlink("dir_target", root / "a_dir_link")
        os.symlink("/nonexistent/target", root / "b_broken_link")
        for name, text in (
            ("-dash.txt", "dash"),
            ("with space.txt", "space"),
            ("back\\slash.txt", "slash"),
            ("new\nline.txt", "newline"),
            ("tab\t%09%25%0a.txt", "percent"),
            ("empty.txt", ""),
        ):
            write(root / "edge" / name, text)
        large = root / "big.bin"
        large.write_bytes(b"Z" * ((1 << 20) + 17))
        os.symlink("link\t%0a\n", root / "edge/strange")
        for i in range(6):
            write(root / "many" / f"f{i}.txt", f"payload-{i}")

        rows_default = tripwire.decode(tripwire.scan(root)[0])
        self.assertEqual(rows_default["edge/strange"][4], "->link\t%0a\n")
        self.assertIn("edge/tab\t%09%25%0a.txt", rows_default)
        for path, full, st in tripwire.walk_entries(root):
            if stat.S_ISREG(st.st_mode):
                self.assertEqual(rows_default[path][4], hashlib.sha256(pathlib.Path(full).read_bytes()).hexdigest())
        self.assertNotIn("lost+found/ignored.txt", rows_default)
        self.assertIn("sub/lost+found/kept.txt", rows_default)
        self.assertEqual(rows_default["a_dir_link"][4], "->dir_target")
        self.assertEqual(rows_default["b_broken_link"][4], "->/nonexistent/target")
        self.assertEqual(rows_default["big.bin"][4], hashlib.sha256(large.read_bytes()).hexdigest())

        self.seal()
        self.tripwire("verify", check=True)
        self.assertEqual((self.tmp / "state").read_bytes(), (root / tripwire.SEAL_DIR / "manifest.gz").read_bytes())

    def test_walk_entries_refuses_mount_points_in_sorted_order(self):
        from unittest import mock
        import tripwire

        root = self.tmp / "mount-root"
        (root / "z_mount").mkdir(parents=True)
        (root / "a_mount").mkdir(parents=True)
        real_scandir = os.scandir

        class FakeDirEntry:
            def __init__(self, entry, fake_dev=None):
                self._entry = entry
                self.name = entry.name
                self.path = entry.path
                self._fake_dev = fake_dev

            def is_dir(self, follow_symlinks=True):
                return self._entry.is_dir(follow_symlinks=follow_symlinks)

            def stat(self, follow_symlinks=True):
                st = self._entry.stat(follow_symlinks=follow_symlinks)
                if self._fake_dev is None:
                    return st
                return mock.Mock(st_dev=self._fake_dev, st_ino=st.st_ino, st_mode=st.st_mode,
                                 st_size=st.st_size, st_mtime_ns=st.st_mtime_ns)

        class FakeScandir:
            def __init__(self, path):
                self._ctx = real_scandir(path)

            def __enter__(self):
                entries = list(self._ctx.__enter__())
                out = []
                for e in entries:
                    if e.name in ("a_mount", "z_mount"):
                        st = e.stat(follow_symlinks=False)
                        out.append(FakeDirEntry(e, fake_dev=st.st_dev + 999))
                    else:
                        out.append(FakeDirEntry(e))
                return out

            def __exit__(self, *exc):
                return self._ctx.__exit__(*exc)

        with mock.patch.object(os, "scandir", side_effect=FakeScandir):
            with self.assertRaises(SystemExit) as ctx:
                list(tripwire.walk_entries(root))
        self.assertIn("a_mount", str(ctx.exception))
        self.assertIn("mount point", str(ctx.exception))

    def test_symlink_root_uses_target_device_and_helper_env_drops_tripwire_key(self):
        from unittest import mock
        import tripwire

        target = self.tmp / "target-root"
        write(target / "sub/file.txt", "ok")
        link_root = self.tmp / "link-root"
        os.symlink(target, link_root)
        real_stat = os.stat
        real_lstat = os.lstat

        def fake_lstat(path, *args, **kwargs):
            st = real_lstat(path, *args, **kwargs)
            if os.fspath(path) == os.fspath(link_root):
                return mock.Mock(st_dev=st.st_dev + 777, st_ino=st.st_ino, st_mode=st.st_mode,
                                 st_size=st.st_size, st_mtime_ns=st.st_mtime_ns)
            return st

        with mock.patch.object(os, "lstat", side_effect=fake_lstat), mock.patch.object(os, "stat", side_effect=real_stat):
            entries = list(tripwire.walk_entries(link_root))
        self.assertEqual([rel for rel, _, _ in entries], ["sub/file.txt"])

        with mock.patch.dict(os.environ, {"TRIPWIRE_KEY": KEY, "OTHER_VAR": "1"}):
            tripwire.init_worker({})
            env = os.environ.copy()
        self.assertNotIn("TRIPWIRE_KEY", env)
        self.assertEqual(env.get("OTHER_VAR"), "1")

    def test_two_phase_lpt_matches_serial_manifest_and_fails_fast_before_hashing(self):
        from unittest import mock
        import tree_scan
        import tripwire

        root = self.tmp / "root"
        (root / "out/Release_GN_win_x64").mkdir(parents=True)
        (root / "out/Release_GN_win_x64/big_a.pdb").write_bytes(b"A" * (tripwire.LARGE_FILE_BYTES + 128))
        (root / "out/Release_GN_win_x64/big_b.pdb").write_bytes(b"B" * (tripwire.LARGE_FILE_BYTES + 512))
        for i in range(40):
            write(root / f"out/Release_GN_win_x64/obj/third_party/blink/renderer/f{i:02d}.o", f"obj-{i}")
        write(root / "out/Release_GN_win_x64/thinlto-cache/item", "lto")
        os.symlink("item", root / "out/Release_GN_win_x64/thinlto-cache/link")

        batches = tripwire.pack_lpt_batches([
            (0, "small1", 10),
            (1, "big_a", tripwire.LARGE_FILE_BYTES + 128),
            (2, "small2", 20),
            (3, "big_b", tripwire.LARGE_FILE_BYTES + 512),
        ])
        self.assertEqual(batches[0], [(3, "big_b", tripwire.LARGE_FILE_BYTES + 512)])
        self.assertEqual(batches[1], [(1, "big_a", tripwire.LARGE_FILE_BYTES + 128)])
        self.assertEqual(batches[2], [(2, "small2", 20), (0, "small1", 10)])

        expected_rows = []
        for rel, full, st in tripwire.walk_entries(root):
            kind, mode, size, mtime = stat.S_IFMT(st.st_mode), st.st_mode & 0o7777, st.st_size, st.st_mtime_ns
            if stat.S_ISLNK(st.st_mode):
                value = "->" + tripwire.escape(os.readlink(full))
            elif stat.S_ISREG(st.st_mode):
                value = tree_scan.digest(full, size)
            else:
                value = "special"
            expected_rows.append(f"{tripwire.escape(rel)}\t{kind}\t{mode}\t{size}\t{mtime}\t{value}\n")
        expected_blob = tripwire.V2 + "".join(expected_rows).encode("utf-8", "surrogateescape")

        actual_blob, _ = tripwire.scan(root)
        self.assertEqual(actual_blob, expected_blob)

        self.seal()
        write(root / "extra.txt", "surprise")
        argv = ["tripwire.py", "verify", "--root", str(root), "--platform", "linux-x64",
                "--generation", "g1", "--state", str(self.tmp / "state")]
        with mock.patch.dict(os.environ, {"TRIPWIRE_KEY": KEY}), \
                mock.patch.object(sys, "argv", argv), \
                mock.patch.object(tripwire, "hash_records", side_effect=AssertionError("should fail fast before hashing")):
            with self.assertRaises(SystemExit) as ctx:
                tripwire.main()
        self.assertIn("extra.txt", str(ctx.exception))


@unittest.skipUnless(any(shutil.which(t) and b"GNU tar" in subprocess.run([shutil.which(t), "--version"], capture_output=True).stdout
                         for t in ("gtar", "tar")) and shutil.which("zstd"), "needs GNU tar and zstd")
class OverlayTest(Scratch):
    def setUp(self):
        super().setUp()
        self.env = {"TRIPWIRE_KEY": KEY}
        self.root = self.tmp / "branch"
        write(self.root / "a/b/x.o", "one")
        write(self.root / "a/y.o", "two")
        os.symlink("y.o", self.root / "a/link")
        write(self.root / "out/.siso_fs_state", "state")
        run(CI / "tripwire.py", "seal", "--root", self.root, "--platform", "linux-x64", "--generation", "g",
            "--state", self.tmp / "st", "--commit", "c", "--run", "r", env=self.env)
        self.main = self.tmp / "main"
        shutil.copytree(self.root, self.main, symlinks=True)

    def build(self):
        write(self.root / "a/b/x.o", "changed")
        write(self.root / "a/new.o", "new")
        (self.root / "a/y.o").unlink()
        write(self.root / "out/.siso_fs_state", "state after")
        run(CI / "overlay.py", "save", "--root", self.root, "--out", self.tmp / "ov", "--branch", "pr-1")

    def test_a_branch_build_comes_back_on_main_with_its_mtimes(self):
        self.build()
        out = run(CI / "overlay.py", "apply", "--root", self.main, "--dir", self.tmp / "ov", "--branch", "pr-1").stdout
        self.assertIn("applied=true", out)
        for rel in ("a/b/x.o", "a/new.o", "out/.siso_fs_state"):
            self.assertEqual((self.main / rel).read_text(), (self.root / rel).read_text())
            self.assertEqual(os.stat(self.main / rel).st_mtime_ns, os.stat(self.root / rel).st_mtime_ns)
        self.assertFalse((self.main / "a/y.o").exists())

    def test_another_branch_or_a_moved_main_starts_from_main(self):
        self.build()
        out = run(CI / "overlay.py", "apply", "--root", self.main, "--dir", self.tmp / "ov", "--branch", "pr-2").stdout
        self.assertIn("applied=false", out)
        run(CI / "tripwire.py", "seal", "--root", self.main, "--platform", "linux-x64", "--generation", "g",
            "--state", self.tmp / "st2", "--commit", "c2", "--run", "r2", env=self.env)
        out = run(CI / "overlay.py", "apply", "--root", self.main, "--dir", self.tmp / "ov", "--branch", "pr-1").stdout
        self.assertIn("applied=false", out)
        self.assertEqual((self.main / "a/b/x.o").read_text(), "one")
class ReleaseEligibleTest(Scratch):
    KEY = "5" * 40

    def engine(self, name, match=None, adopted=None, complete=None):
        d = self.tmp / name
        d.mkdir()
        if match is not None:
            write(d / "engine-match", f"match=exact key={self.KEY} version={match} source=s public_tree=p\n")
        if adopted is not None:
            write(d / "adopted", adopted)
        if complete is not None:
            write(d / ".complete", complete)
        return d

    def check(self, d, table=True):
        args = ["bash", CI / "release-eligible.sh", "--dir", d]
        if table:
            write(self.tmp / "table.tsv", f"# header\n{self.KEY}\t0.2.33\tabc\n")
            args += ["--key", self.KEY, "--table", self.tmp / "table.tsv"]
        return subprocess.run(list(map(str, args)), capture_output=True, text=True)

    def test_the_table_pinned_release_passes(self):
        self.assertEqual(self.check(self.engine("ok", match="0.2.33")).returncode, 0)

    def test_development_and_unpinned_engines_are_refused(self):
        cases = {
            "adopted": self.engine("adopted", match="0.2.33", adopted="ci-pr-12-3"),
            "ci": self.engine("ci", match="ci-pr-12-3"),
            "wrong": self.engine("wrong", match="0.2.30"),
            "none": self.engine("none"),
        }
        for name, d in cases.items():
            r = self.check(d)
            self.assertEqual(r.returncode, 1, name)
            self.assertIn("isn't release-eligible", r.stderr, name)
        write(self.tmp / "table.tsv", "")
        r = subprocess.run(["bash", str(CI / "release-eligible.sh"), "--dir", str(self.engine("norow", match="0.2.33")),
                            "--key", "6" * 40, "--table", str(self.tmp / "table.tsv")], capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)

    def test_a_gpui_engine_is_checked_from_its_complete_record(self):
        self.assertEqual(self.check(self.engine("gpui", complete="x engine-abc\n"), table=False).returncode, 0)
        self.assertEqual(self.check(self.engine("gpuici", complete="x ci-pr-4-1\n"), table=False).returncode, 1)


class ArtifactTrustTest(unittest.TestCase):
    def run_record(self, **changes):
        run = {"event": "push", "head_branch": "main", "head_repository": {"id": 1}, "repository": {"id": 1},
               "path": ".github/workflows/engine-ci.yml"}
        run.update(changes)
        return run

    def test_only_main_pushes_dispatches_and_schedules_of_the_engine_workflows_are_trusted(self):
        import artifact_store
        self.assertTrue(artifact_store.trusted(self.run_record(), "main"))
        self.assertTrue(artifact_store.trusted(self.run_record(event="workflow_dispatch",
                                                               path=".github/workflows/engine-seed.yml"), "main"))
        for bad in (dict(event="pull_request"), dict(event="pull_request_target"), dict(event="workflow_run"),
                    dict(head_branch="feature"), dict(head_repository={"id": 2}), dict(head_repository=None),
                    dict(path=".github/workflows/scratch.yml")):
            self.assertFalse(artifact_store.trusted(self.run_record(**bad), "main"), bad)


class RangedDownloadTest(Scratch):
    def serve(self, body, refuse_first):
        import http.server
        import threading
        seen = {"refused": 0}

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                if self.path.startswith("/old") and seen["refused"] < refuse_first:
                    seen["refused"] += 1
                    self.send_response(403)
                    self.end_headers()
                    return
                start, end = 0, len(body) - 1
                ranged = self.headers.get("Range")
                if ranged:
                    first, last = ranged.split("=")[1].split("-")
                    start, end = int(first), min(int(last), len(body) - 1)
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes {start}-{end}/{len(body)}")
                else:
                    self.send_response(200)
                self.send_header("Content-Length", str(end - start + 1))
                self.end_headers()
                self.wfile.write(body[start:end + 1])

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return f"http://127.0.0.1:{server.server_port}", seen

    def test_stored_zip_streams_across_ranges_and_checks_crc_without_staging(self):
        from unittest import mock
        import artifact_store
        payload = bytes(range(256)) * 4096
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w", compression=zipfile.ZIP_STORED) as archive:
            archive.writestr("piece", payload)
        for corrupt in (False, True):
            blob = bytearray(data.getvalue())
            if corrupt:
                blob[len(blob) // 2] ^= 1
            url, _ = self.serve(blob, 0)
            with mock.patch.object(artifact_store, "redirect_location", return_value=url), \
                    mock.patch.object(artifact_store.RangeReader, "block_size", 65536), \
                    mock.patch.object(tempfile, "TemporaryFile", side_effect=AssertionError("staged ZIP")):
                if corrupt:
                    with self.assertRaises(zipfile.BadZipFile):
                        artifact_store.download({"name": "base"}, self.tmp / "bad")
                else:
                    artifact_store.download({"name": "base"}, self.tmp / "good")
                    self.assertEqual((self.tmp / "good/piece").read_bytes(), payload)

    def test_ranges_assemble_the_whole_file_and_a_refused_url_is_signed_again(self):
        import artifact_store
        body = os.urandom(300_000)
        base, seen = self.serve(body, refuse_first=3)
        locations = iter([f"{base}/old", f"{base}/new", f"{base}/new", f"{base}/new"])
        original = (artifact_store.redirect_location, artifact_store.CHUNK)
        artifact_store.redirect_location = lambda artifact: next(locations)
        artifact_store.CHUNK = 64_000
        try:
            with open(self.tmp / "out.zip", "w+b") as tmp:
                artifact_store.ranged_download(artifact_store.SignedUrl({"id": 1, "name": "x"}), tmp)
        finally:
            artifact_store.redirect_location, artifact_store.CHUNK = original
        self.assertEqual((self.tmp / "out.zip").read_bytes(), body)
        self.assertGreaterEqual(seen["refused"], 1)


class PublishReuseTest(Scratch):
    DIGEST = "b" * 64

    def run_published_row(self, status, body="", marker=None, tag_ok=True):
        reply = self.tmp / "reply"
        reply.write_text(f"HTTP/2.0 {status} X\r\nContent-Type: application/json\r\n\r\n{body}")
        (self.tmp / "marker").write_text(json.dumps({"sha256": marker}) if marker else "")
        write(self.tmp / "bin" / "gh", "#!/bin/bash\n"
              f"case \"$1 $2\" in\n  'api -i') cat {reply} ;;\n  'release download') cat {self.tmp / 'marker'} ;;\n"
              "  *) exit 9 ;;\nesac\n", 0o755)
        source = (CI / "publish.sh").read_text()
        functions = source[source.index("release_json() {"):source.index("mark_published() {")]
        tag_stub = "engine_tag_has_key() { return 0; }\n" if tag_ok else "engine_tag_has_key() { echo 'bad tag' >&2; return 1; }\n"
        script = ("set -euo pipefail\nsleep() { :; }\n" + tag_stub + functions +
                  "published_row K windows-engine-x64-k a.zip a.zip.sha256 || true\necho fell-through\n")
        env = dict(os.environ, PATH=f"{self.tmp / 'bin'}:{os.environ['PATH']}", gh_repo="o/r", platform="win-x64",
                   repo=str(self.tmp), dest=str(self.tmp))
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env)

    def asset(self, name, digest=True, size=10, state="uploaded"):
        entry = {"name": name, "size": size, "state": state}
        if digest:
            entry["digest"] = "sha256:" + self.DIGEST
        return entry

    def release(self, *assets, prerelease=True, draft=False):
        return json.dumps({"prerelease": prerelease, "draft": draft, "assets": list(assets)})

    def finished(self, **changes):
        return self.release(self.asset("a.zip"), self.asset("a.zip.sha256"), self.asset("a.zip.published.json"), **changes)

    def test_a_finished_publish_gives_the_row_of_its_asset(self):
        r = self.run_published_row(200, self.finished(), marker=self.DIGEST)
        self.assertIn(f"row-win-x64=K\twindows-engine-x64-k\t{self.DIGEST}", r.stdout)
        self.assertNotIn("fell-through", r.stdout)
        self.assertEqual(r.returncode, 0)

    def test_a_missing_release_or_archive_falls_through_to_publishing(self):
        self.assertIn("fell-through", self.run_published_row(404, '{"message": "Not Found"}').stdout)
        self.assertIn("fell-through", self.run_published_row(200, self.release(self.asset("other"))).stdout)

    def test_anything_else_stops_the_publish_without_a_row(self):
        cases = {
            "server error": (502, "", self.DIGEST),
            "unparseable": (200, '{"prerelease": true, "assets": null}', self.DIGEST),
            "asset not an object": (200, '{"prerelease": true, "draft": false, "assets": [42]}', self.DIGEST),
            "draft": (200, self.finished(draft=True), self.DIGEST),
            "final release": (200, self.finished(prerelease=False), self.DIGEST),
            "no digest": (200, self.release(self.asset("a.zip", digest=False), self.asset("a.zip.sha256"),
                                            self.asset("a.zip.published.json")), self.DIGEST),
            "upload not finished": (200, self.release(self.asset("a.zip", state="starter"), self.asset("a.zip.sha256"),
                                                      self.asset("a.zip.published.json")), self.DIGEST),
            "companion missing": (200, self.release(self.asset("a.zip"), self.asset("a.zip.published.json")), self.DIGEST),
            "no marker": (200, self.release(self.asset("a.zip"), self.asset("a.zip.sha256")), self.DIGEST),
            "marker for other bytes": (200, self.finished(), "c" * 64),
        }
        for name, (status, body, marker) in cases.items():
            r = self.run_published_row(status, body, marker)
            self.assertNotIn("fell-through", r.stdout, name)
            self.assertNotIn("row-", r.stdout, name)
            self.assertNotEqual(r.returncode, 0, name)


class PublishMarkTest(Scratch):
    DIGEST = "b" * 64

    def run_mark(self, assets):
        reply = self.tmp / "reply"
        reply.write_text("HTTP/2.0 200 OK\r\n\r\n" + json.dumps({"prerelease": True, "draft": False, "assets": assets}))
        write(self.tmp / "bin" / "gh", "#!/bin/bash\n"
              f"case \"$1 $2\" in\n  'api -i') cat {reply} ;;\n  'release upload') echo uploaded:$5 ;;\n  *) exit 9 ;;\nesac\n", 0o755)
        source = (CI / "publish.sh").read_text()
        functions = source[source.index("release_json() {"):source.index("\ncase \"$platform\" in")]
        script = "set -euo pipefail\nsleep() { :; }\nkey=K\n" + functions + f"mark_published t a.zip {self.DIGEST} a.zip.sha256 sym.tar.xz\n"
        env = dict(os.environ, PATH=f"{self.tmp / 'bin'}:{os.environ['PATH']}", gh_repo="o/r", dest=str(self.tmp))
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env)

    def asset(self, name, size=10, state="uploaded", digest=None):
        return {"name": name, "size": size, "state": state, "digest": "sha256:" + (digest or self.DIGEST)}

    def test_the_marker_goes_up_only_over_a_complete_release_of_these_bytes(self):
        good = [self.asset("a.zip"), self.asset("a.zip.sha256"), self.asset("sym.tar.xz")]
        self.assertIn("uploaded:", self.run_mark(good).stderr)
        for name, assets in {
            "starter companion": [self.asset("a.zip"), self.asset("a.zip.sha256"), self.asset("sym.tar.xz", size=0, state="starter")],
            "missing companion": [self.asset("a.zip"), self.asset("a.zip.sha256")],
            "other bytes": [self.asset("a.zip", digest="c" * 64), self.asset("a.zip.sha256"), self.asset("sym.tar.xz")],
        }.items():
            r = self.run_mark(assets)
            self.assertNotIn("uploaded:", r.stderr, name)
            self.assertNotEqual(r.returncode, 0, name)


class WindowsPinTest(Scratch):
    HEX = {"x64": "1", "arm64": "2"}

    def setUp(self):
        super().setUp()
        self.repo = CI.parents[2]
        self.source = subprocess.run(["git", "-C", str(self.repo), "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        self.key = subprocess.run([str(self.repo / "engine/engine-key.sh"), "--platform", "win", self.source],
                                  capture_output=True, text=True).stdout.strip()
        self.tag = f"windows-engine-{self.key[:12]}"

    def pin(self, cpus=("x64", "arm64"), markers=None, source=None, prerelease=True, size=9,
            companions=(".sha256", ".published.json")):
        assets = []
        for cpu in cpus:
            name = f"ardia-chromium-win-{cpu}.zip"
            assets.append({"name": name, "state": "uploaded", "size": size, "digest": "sha256:" + self.HEX[cpu] * 64})
            assets += [{"name": f"{name}{suffix}", "state": "uploaded", "size": 9} for suffix in companions]
        release = self.tmp / "release.json"
        release.write_text(json.dumps({"prerelease": prerelease, "draft": False, "assets": assets}))
        for cpu in ("x64", "arm64"):
            sha = (markers or {}).get(cpu, self.HEX[cpu] * 64)
            (self.tmp / f"release.json.{cpu}").write_text(json.dumps({"sha256": sha}))
        out = self.tmp / "prebuilt.json"
        r = run(CI / "windows_pin.py", "--key", self.key, "--tag", self.tag, "--release-json", release,
                "--source", source or self.source, "--repo", self.repo, "--out", out)
        return r.stdout, out

    def test_both_finished_engines_make_the_pin(self):
        stdout, out = self.pin()
        self.assertIn("written=true", stdout)
        pin = json.loads(out.read_text())
        self.assertEqual((pin["release"], pin["source"], pin["key"]), (self.tag, self.source, self.key))
        self.assertEqual(pin["x64"], {"asset": "ardia-chromium-win-x64.zip", "sha256": "1" * 64})
        self.assertEqual(pin["arm64"]["sha256"], "2" * 64)
        self.assertRegex(pin["chromium"], r"^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$")

    def test_the_chromium_version_comes_from_the_source_commit_not_the_checkout(self):
        clone = self.tmp / "clone"
        subprocess.run(["git", "clone", "-q", "--shared", "--no-checkout", str(self.repo), str(clone)], check=True)
        subprocess.run(["git", "-C", str(clone), "checkout", "-q", self.source], check=True)
        pins = clone / "scripts/windows/engine/helium-pins.ini"
        seeded = re.search(r"^version\s*=\s*(\S+)", pins.read_text(), re.M).group(1)
        pins.write_text(pins.read_text().replace(f"version = {seeded}", "version = 999.0.0.1", 1))
        self.repo = clone
        stdout, out = self.pin()
        self.assertIn("written=true", stdout)
        self.assertEqual(json.loads(out.read_text())["chromium"], seeded)

    def test_a_missing_or_unfinished_engine_or_another_source_waits(self):
        for name, kwargs in {
            "arm64 missing": {"cpus": ("x64",)},
            "marker for other bytes": {"markers": {"arm64": "c" * 64}},
            "not a prerelease": {"prerelease": False},
            "source of another key": {"source": "0" * 40},
            "a tree for a source": {"source": subprocess.run(["git", "-C", str(self.repo), "rev-parse", f"{self.source}^{{tree}}"],
                                                             capture_output=True, text=True).stdout.strip()},
            "negative size": {"size": -1},
            "no checksum": {"companions": (".published.json",)},
        }.items():
            stdout, out = self.pin(**kwargs)
            self.assertIn("written=false", stdout, name)
            self.assertFalse(out.exists(), name)


class SnapshotIndexTest(Scratch):
    def test_split_preserves_combined_hash_and_signed_piece_order(self):
        import snapshot_index
        payload = b"abcdefghijkl"
        for size in (3, 5):
            folder = self.tmp / str(size)
            folder.mkdir()
            result = snapshot_index.split_base(io.BytesIO(payload), folder, size)
            pieces = [payload[i:i+size] for i in range(0, len(payload), size)]
            self.assertEqual(result["sha256"], hashlib.sha256(payload).hexdigest())
            self.assertEqual(result["pieces"], [hashlib.sha256(part).hexdigest() for part in pieces])
            for n, part in enumerate(pieces, 1):
                self.assertEqual((folder / f"base-{n}/piece").read_bytes(), part)


    def listing(self, root, *exclude):
        args = [CI / "snapshot_index.py", "list", "--root", root]
        for e in exclude:
            args += ["--exclude", e]
        return run(*args).stdout

    def test_overlay_names_changed_and_new_entries_and_reconcile_removes_deleted_ones(self):
        root = self.tmp / "root"
        write(root / "a", "a")
        write(root / "gone", "g")
        write(root / "out/o", "o")
        (self.tmp / "base.tsv").write_text(self.listing(root, "out"))
        write(root / "a", "b")
        os.unlink(root / "gone")
        write(root / "new", "n", 0o755)
        (self.tmp / "now.tsv").write_text(self.listing(root))
        overlay = run(CI / "snapshot_index.py", "overlay", "--base", self.tmp / "base.tsv", "--now", self.tmp / "now.tsv",
                      "--exclude", "out").stdout.split()
        self.assertEqual(overlay, ["a", "new"])
        restored = self.tmp / "restored"
        shutil.copytree(root, restored, symlinks=True)
        write(restored / "gone", "g")
        run(CI / "snapshot_index.py", "reconcile", "--root", restored, "--listing", self.tmp / "now.tsv")
        self.assertFalse((restored / "gone").exists())
        os.utime(restored / "a", ns=(0, 1))
        bad = run(CI / "snapshot_index.py", "reconcile", "--root", restored, "--listing", self.tmp / "now.tsv", check=False)
        self.assertNotEqual(bad.returncode, 0)

    def test_index_keys_and_verify(self):
        parts = self.tmp / "parts"
        for name, payload in (("base-1/piece", b"aa"), ("base-2/piece", b"bb"), ("overlay/part.tar.zst", b"o"),
                              ("out/part.tar.zst", b"x"), ("listing/listing.zst", b"l")):
            path = parts / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(payload)
        base = hashlib.sha256(b"aabb").hexdigest()
        index = run(CI / "snapshot_index.py", "index", "--prefix", "engine-mac-g-x-27", "--run", "5-1", "--commit", "c",
                    "--complete", "true", "--base-sha", base, "--base-count", "2", "--base-new", "1", "--parts", parts).stdout
        (parts / "index.json").write_text(index)
        keys = dict(line.split("=", 1) for line in run(CI / "snapshot_index.py", "keys", parts / "index.json").stdout.split())
        self.assertEqual(keys["base1"], f"engine-mac-g-x-27-base-{base[:16]}-1")
        self.assertEqual(keys["out"], "engine-mac-g-x-27-out-5-1")
        self.assertEqual(keys["complete"], "true")
        run(CI / "snapshot_index.py", "verify", "--index", parts / "index.json", "--parts", parts)
        (parts / "base-2/piece").write_bytes(b"bc")
        bad = run(CI / "snapshot_index.py", "verify", "--index", parts / "index.json", "--parts", parts, check=False)
        self.assertNotEqual(bad.returncode, 0)

    def test_a_signed_index_for_another_prefix_is_refused(self):
        index = self.tmp / "index.json"
        index.write_text(json.dumps({"prefix": "engine-mac-a", "run": "1-1"}))
        run(CI / "snapshot_index.py", "sign", "--index", index, env={"TRIPWIRE_KEY": KEY})
        run(CI / "snapshot_index.py", "check-signature", "--index", index, "--prefix", "engine-mac-a", env={"TRIPWIRE_KEY": KEY})
        other = run(CI / "snapshot_index.py", "check-signature", "--index", index, "--prefix", "engine-mac-b",
                    env={"TRIPWIRE_KEY": KEY}, check=False)
        self.assertNotEqual(other.returncode, 0)
        forged = run(CI / "snapshot_index.py", "check-signature", "--index", index, env={"TRIPWIRE_KEY": "z" * 40}, check=False)
        self.assertNotEqual(forged.returncode, 0)

    def test_keys_refuse_a_key_outside_the_prefix(self):
        index = {"prefix": "engine-mac-a", "base": {"keys": ["engine-mac-b-base-1"]}, "overlay": {"key": "engine-mac-a-overlay-1"},
                 "out": {"key": "engine-mac-a-out-1"}, "listing": {"key": "engine-mac-a-listing-1"}}
        (self.tmp / "index.json").write_text(json.dumps(index))
        self.assertNotEqual(run(CI / "snapshot_index.py", "keys", self.tmp / "index.json", check=False).returncode, 0)

    def test_scandir_listing_handles_symlinks_symlinked_dirs_lost_and_found_excludes_and_order(self):
        import snapshot_index
        root = self.tmp / "scan-root"
        write(root / "lost+found/ignored.txt", "skip")
        write(root / "sub/lost+found/kept.txt", "keep")
        write(root / "dir_target/inside.txt", "inside")
        write(root / "z_root.txt", "root-file", 0o755)
        os.symlink("dir_target", root / "a_dir_link")
        os.symlink("z_root.txt", root / "m_file_link")
        os.symlink("/nonexistent/target", root / "b_broken_link")
        write(root / "out/a.o", "obj")
        write(root / "out/nested/b.o", "nested-obj")
        write(root / "out2/keep.o", "keep")
        write(root / "out2/siso_output", "log")
        write(root / "out2/siso_cache/entry", "cache")
        rows = snapshot_index.listing(root, ["out", "out2/siso_"])
        rels = [row[0] for row in rows]
        self.assertEqual(rels, [
            "a_dir_link",
            "b_broken_link",
            "m_file_link",
            "z_root.txt",
            "dir_target/inside.txt",
            "out2/keep.o",
            "sub/lost+found/kept.txt",
        ])
        by_rel = {row[0]: row for row in rows}
        self.assertEqual(by_rel["a_dir_link"][1], oct(stat.S_IFLNK))
        self.assertEqual(by_rel["a_dir_link"][5], "dir_target")
        self.assertEqual(by_rel["b_broken_link"][1], oct(stat.S_IFLNK))
        self.assertEqual(by_rel["b_broken_link"][5], "/nonexistent/target")
        self.assertEqual(by_rel["m_file_link"][5], "z_root.txt")
        st_root = os.lstat(root / "z_root.txt")
        self.assertEqual(by_rel["z_root.txt"], (
            "z_root.txt",
            oct(stat.S_IFREG),
            oct(st_root.st_mode & 0o7777),
            str(st_root.st_size),
            str(st_root.st_mtime_ns),
            "",
        ))
        self.assertEqual(snapshot_index.listing(self.tmp / "does-not-exist", []), [])

    def test_sharded_listing_matches_serial_files_first_walk_byte_for_byte(self):
        root = self.tmp / "tree"
        for part in ("third_party", "out", "base", "base.2"):
            for group in ("b", "a"):
                write(root / part / group / "z.cc", group)
                write(root / part / group / "a.cc", part)
                os.symlink("z.cc", root / part / group / "link")
            write(root / part / "z", part)
        expected = []
        for folder, dirs, files in os.walk(root):
            dirs.sort()
            for name in sorted(files):
                path = pathlib.Path(folder) / name
                st = path.lstat()
                expected.append("\t".join([str(path.relative_to(root)), oct(stat.S_IFMT(st.st_mode)),
                                           oct(st.st_mode & 0o7777), str(st.st_size), str(st.st_mtime_ns),
                                           os.readlink(path) if path.is_symlink() else ""]) + "\n")
        self.assertEqual(self.listing(root).encode(), "".join(expected).encode())

    def test_reconcile_lists_once_even_when_removing_files_and_directories(self):
        from unittest import mock
        import snapshot_index
        root = self.tmp / "rec-root"
        write(root / "a/f.txt", "hello")
        listing_file = self.tmp / "listing.tsv"
        listing_file.write_text(self.listing(root))

        real_listing = snapshot_index.listing
        with mock.patch.object(snapshot_index, "listing", side_effect=real_listing) as spy:
            snapshot_index.reconcile(root, listing_file)
        self.assertEqual(spy.call_count, 1)

        write(root / "a/extra.txt", "extra")
        with mock.patch.object(snapshot_index, "listing", side_effect=real_listing) as spy:
            snapshot_index.reconcile(root, listing_file)
        self.assertEqual(spy.call_count, 1)
        self.assertFalse((root / "a/extra.txt").exists())

        (root / "empty_parent/empty_child").mkdir(parents=True)
        with mock.patch.object(snapshot_index, "listing", side_effect=real_listing) as spy:
            snapshot_index.reconcile(root, listing_file)
        self.assertEqual(spy.call_count, 1)
        self.assertFalse((root / "empty_parent").exists())

        os.utime(root / "a/f.txt", ns=(0, 1))
        with mock.patch.object(snapshot_index, "listing", side_effect=real_listing) as spy:
            with self.assertRaises(SystemExit) as ctx:
                snapshot_index.reconcile(root, listing_file)
        self.assertEqual(spy.call_count, 1)
        self.assertIn("1 differ", str(ctx.exception))

    def test_parallel_verify_and_index_report_mismatches_in_deterministic_order(self):
        import snapshot_index
        parts = self.tmp / "par-parts"
        payloads = {
            "base-1/piece": b"base-one",
            "base-2/piece": b"base-two",
            "overlay/part.tar.zst": b"overlay-bytes",
            "out/part.tar.zst": b"out-bytes",
            "listing/listing.zst": b"listing-bytes",
        }
        for rel, data in payloads.items():
            path = parts / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        base_sha = hashlib.sha256(b"base-onebase-two").hexdigest()
        index = snapshot_index.build_index("engine-mac-g-x-27", "5-1", "c", "true", base_sha, "2", "1", str(parts))
        self.assertEqual(index["overlay"]["sha256"], hashlib.sha256(b"overlay-bytes").hexdigest())
        self.assertEqual(index["out"]["sha256"], hashlib.sha256(b"out-bytes").hexdigest())
        self.assertEqual(index["listing"]["sha256"], hashlib.sha256(b"listing-bytes").hexdigest())
        verified = snapshot_index.verify_parts(index, str(parts))
        self.assertEqual(index["base"]["pieces"], [hashlib.sha256(payloads[f"base-{n}/piece"]).hexdigest() for n in (1, 2)])
        legacy = snapshot_index.build_index("engine-mac-g-x-27", "6-1", "d", "true", base_sha, "2", "0", str(parts))
        self.assertEqual(snapshot_index.verify_parts(legacy, str(parts)), verified)
        upgraded = snapshot_index.build_index("engine-mac-g-x-27", "7-1", "e", "true", base_sha, "2", "0", str(parts), verified)
        self.assertEqual(upgraded["base"]["pieces"], verified["pieces"])
        (parts / "base-1/piece").write_bytes(b"base-One")
        for candidate in (legacy, upgraded):
            with self.assertRaisesRegex(SystemExit, "base doesn't match"):
                snapshot_index.verify_parts(candidate, str(parts))
        (parts / "base-1/piece").write_bytes(payloads["base-1/piece"])

        for rel in ("base-2/piece", "overlay/part.tar.zst", "out/part.tar.zst", "listing/listing.zst"):
            (parts / rel).write_bytes(b"corrupt")
        with self.assertRaises(SystemExit) as ctx:
            snapshot_index.verify_parts(index, str(parts))
        self.assertEqual(str(ctx.exception), "snapshot: the base doesn't match its SHA-256")

        (parts / "base-2/piece").write_bytes(payloads["base-2/piece"])
        with self.assertRaises(SystemExit) as ctx:
            snapshot_index.verify_parts(index, str(parts))
        self.assertEqual(str(ctx.exception), "snapshot: overlay doesn't match its SHA-256")

        (parts / "overlay/part.tar.zst").write_bytes(payloads["overlay/part.tar.zst"])
        with self.assertRaises(SystemExit) as ctx:
            snapshot_index.verify_parts(index, str(parts))
        self.assertEqual(str(ctx.exception), "snapshot: out doesn't match its SHA-256")

        (parts / "out/part.tar.zst").write_bytes(payloads["out/part.tar.zst"])
        with self.assertRaises(SystemExit) as ctx:
            snapshot_index.verify_parts(index, str(parts))
        self.assertEqual(str(ctx.exception), "snapshot: listing doesn't match its SHA-256")

        (parts / "listing/listing.zst").write_bytes(payloads["listing/listing.zst"])
        snapshot_index.verify_parts(index, str(parts))

    def test_inline_digests_avoid_rereading_parts_and_reject_tampered_files_or_signatures(self):
        from unittest import mock
        import snapshot_index

        parts = self.tmp / "inline-parts"
        payloads = {
            "base-1/piece": b"base-one",
            "base-2/piece": b"base-two",
            "overlay/part.tar.zst": b"overlay-bytes",
            "out/part.tar.zst": b"out-bytes",
            "listing/listing.zst": b"listing-bytes",
        }
        files_meta = {}
        for rel, data in payloads.items():
            path = parts / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            st = os.lstat(path)
            files_meta[rel] = {
                "sha256": hashlib.sha256(data).hexdigest(),
                "size": st.st_size,
                "mtime_ns": st.st_mtime_ns,
                "ino": st.st_ino,
                "dev": st.st_dev,
            }
        base_sha = hashlib.sha256(b"base-onebase-two").hexdigest()
        index = snapshot_index.build_index("engine-mac-g-x-27", "5-1", "c", "true", base_sha, "2", "1", str(parts))
        record = {"format": 1, "files": files_meta}
        with mock.patch.dict(os.environ, {"TRIPWIRE_KEY": KEY}):
            record["mac"] = snapshot_index.signature(record)
            (parts / ".inline-digests.json").write_text(json.dumps(record))
            with mock.patch.object(snapshot_index.tree_scan, "digest", side_effect=AssertionError("should not re-read disk")):
                verified = snapshot_index.verify_parts(index, str(parts))
            self.assertEqual(verified["pieces"], index["base"]["pieces"])

            (parts / "out/part.tar.zst").write_bytes(b"out-tampered")
            with self.assertRaisesRegex(SystemExit, "out doesn't match"):
                snapshot_index.verify_parts(index, str(parts))

            (parts / "out/part.tar.zst").write_bytes(payloads["out/part.tar.zst"])
            record["mac"] = "0" * 64
            (parts / ".inline-digests.json").write_text(json.dumps(record))
            with mock.patch.object(snapshot_index.tree_scan, "digest", wraps=snapshot_index.tree_scan.digest) as spy:
                snapshot_index.verify_parts(index, str(parts))
            self.assertEqual(spy.call_count, 5)


@unittest.skipUnless(sys.platform == "darwin" and shutil.which("zstd") and shutil.which("bsdtar"), "macOS with zstd")
class MacTreeTest(Scratch):
    def mac_tree(self, *args, check=True, key=KEY):
        env = dict(os.environ, TRIPWIRE_KEY=key) if key else {k: v for k, v in os.environ.items() if k != "TRIPWIRE_KEY"}
        return subprocess.run([str(CI / "mac_tree.sh"), *map(str, args)], capture_output=True, text=True, check=check, env=env)

    def test_a_saved_tree_comes_back_exactly_and_a_tampered_part_is_refused(self):
        root = self.tmp / "root"
        src = root / "chromium_git/chromium/src"
        write(src / "base/a.cc", "a")
        write(src / "base/gone.cc", "gone")
        os.symlink("a.cc", src / "base/l")
        write(src / "out/Release_GN_arm64/a.o", "o")
        write(src / "out/Release_GN_arm64/siso_output", "log")
        self.mac_tree("pack", "--root", root, "--parts", self.tmp / "p1", "--prefix", "engine-mac-g-x-27", "--run", "1-1",
                      "--commit", "c", "--base")
        write(src / "base/a.cc", "b", 0o600)
        os.unlink(src / "base/gone.cc")
        write(src / "base/new.cc", "n")
        write(src / "out/Release_GN_arm64/a.o", "o2")
        self.mac_tree("pack", "--root", root, "--parts", self.tmp / "p2", "--prefix", "engine-mac-g-x-27", "--run", "2-1",
                      "--commit", "d", "--complete")
        shutil.copytree(self.tmp / "p1/base-1", self.tmp / "p2/base-1")
        self.mac_tree("unpack", "--root", self.tmp / "restored", "--parts", self.tmp / "p2")
        listing = lambda r, *e: run(CI / "snapshot_index.py", "list", "--root", r, *sum((["--exclude", x] for x in e), [])).stdout
        self.assertEqual(listing(root, "chromium_git/chromium/src/out/Release_GN_arm64/siso_"), listing(self.tmp / "restored"))
        self.assertEqual((self.tmp / "restored/chromium_git/chromium/src/base/a.cc").read_text(), "b")
        index = json.loads((self.tmp / "p2/index.json").read_text())
        index["complete"] = False
        (self.tmp / "p2/index.json").write_text(json.dumps(index))
        refused = self.mac_tree("unpack", "--root", self.tmp / "restored3", "--parts", self.tmp / "p2", check=False)
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn("isn't one main saved", refused.stderr)
        index["complete"] = True
        (self.tmp / "p2/index.json").write_text(json.dumps(index))
        self.mac_tree("unpack", "--root", self.tmp / "restored4", "--parts", self.tmp / "p2")
        with open(self.tmp / "p2/out/part.tar.zst", "ab") as f:
            f.write(b"x")
        bad = self.mac_tree("unpack", "--root", self.tmp / "restored2", "--parts", self.tmp / "p2", check=False)
        self.assertNotEqual(bad.returncode, 0)
        self.assertFalse((self.tmp / "restored2/chromium_git").exists())

    def test_finish_preunpacked_verifies_reconciles_and_matches_full_unpack(self):
        import artifact_store
        root = self.tmp / "pre-root"
        src = root / "chromium_git/chromium/src"
        write(src / "base/a.cc", "a", 0o755)
        write(src / "base/gone.cc", "gone")
        write(src / "out/Release_GN_arm64/a.o", "o")
        self.mac_tree("pack", "--root", root, "--parts", self.tmp / "pre-p1", "--prefix", "engine-mac-g-x-27", "--run", "1-1",
                      "--commit", "c", "--base")
        write(src / "base/a.cc", "b", 0o600)
        os.unlink(src / "base/gone.cc")
        write(src / "out/Release_GN_arm64/a.o", "o2")
        self.mac_tree("pack", "--root", root, "--parts", self.tmp / "pre-p2", "--prefix", "engine-mac-g-x-27", "--run", "2-1",
                      "--commit", "d", "--complete")
        shutil.copytree(self.tmp / "pre-p1/base-1", self.tmp / "pre-p2/base-1")
        index = json.loads((self.tmp / "pre-p2/index.json").read_text())
        restored = self.tmp / "pre-restored"
        restored.mkdir()
        unpacker = artifact_store.StreamUnpacker(index, self.tmp / "pre-p2", restored)
        for folder in ("listing", "overlay", "base-1", "out"):
            unpacker.on_part_ready(folder, self.tmp / "pre-p2" / folder, None)
        unpacker.finish()
        self.mac_tree("unpack", "--root", restored, "--parts", self.tmp / "pre-p2", "--finish-preunpacked")
        listing = lambda r, *e: run(CI / "snapshot_index.py", "list", "--root", r, *sum((["--exclude", x] for x in e), [])).stdout
        self.assertEqual(listing(root, "chromium_git/chromium/src/out/Release_GN_arm64/siso_"), listing(restored))
        self.assertTrue((self.tmp / "pre-p2/verified-base.json").is_file())
        self.assertFalse((restored / "chromium_git/chromium/src/base/gone.cc").exists())

    def test_parallel_pack_and_unpack_handle_missing_out_symlinked_dirs_and_corrupt_stream(self):
        root = self.tmp / "par-root"
        src = root / "chromium_git/chromium/src"
        write(src / "base/a.cc", "a", 0o755)
        write(src / "dir_real/x.h", "x")
        os.symlink("dir_real", src / "dir_link")
        self.mac_tree("pack", "--root", root, "--parts", self.tmp / "no-out", "--prefix", "engine-mac-g-x-27", "--run", "1-1",
                      "--commit", "c", "--base")
        restored_no_out = self.tmp / "restored-no-out"
        self.mac_tree("unpack", "--root", restored_no_out, "--parts", self.tmp / "no-out")
        listing = lambda r, *e: run(CI / "snapshot_index.py", "list", "--root", r, *sum((["--exclude", x] for x in e), [])).stdout
        self.assertEqual(listing(root), listing(restored_no_out))
        self.assertTrue((restored_no_out / "chromium_git/chromium/src/dir_link").is_symlink())
        self.assertFalse((restored_no_out / "chromium_git/chromium/src/out").exists())

        proof = self.tmp / "no-out/verified-base.json"
        (self.tmp / "with-out").mkdir()
        shutil.copyfile(proof, self.tmp / "with-out/verified-base.json")
        for i in range(10):
            write(src / f"sub-{i}/f.cc", f"src-{i}")
            write(src / f"out/Release_GN_arm64/obj-{i}/f.o", f"obj-{i}")
        write(src / "out/Release_GN_arm64/siso_output", "ignored")
        self.mac_tree("pack", "--root", root, "--parts", self.tmp / "with-out", "--prefix", "engine-mac-g-x-27", "--run", "2-1",
                      "--commit", "d", "--complete")
        carried = json.loads((self.tmp / "with-out/index.json").read_text())
        self.assertEqual(carried["base"]["pieces"], json.loads(proof.read_text())["pieces"])
        shutil.copytree(self.tmp / "no-out/base-1", self.tmp / "with-out/base-1")
        restored_with_out = self.tmp / "restored-with-out"
        self.mac_tree("unpack", "--root", restored_with_out, "--parts", self.tmp / "with-out")
        self.assertEqual(listing(root, "chromium_git/chromium/src/out/Release_GN_arm64/siso_"), listing(restored_with_out))

        bad_parts = self.tmp / "bad-stream"
        shutil.copytree(self.tmp / "with-out", bad_parts)
        (bad_parts / "out/part.tar.zst").write_bytes(b"not-a-zstd-stream")
        index = json.loads((bad_parts / "index.json").read_text())
        index["out"]["sha256"] = hashlib.sha256(b"not-a-zstd-stream").hexdigest()
        (bad_parts / "index.json").write_text(json.dumps(index))
        run(CI / "snapshot_index.py", "sign", "--index", bad_parts / "index.json", env={"TRIPWIRE_KEY": KEY})
        failed = self.mac_tree("unpack", "--root", self.tmp / "restored-bad", "--parts", bad_parts, check=False)
        self.assertNotEqual(failed.returncode, 0)

    def test_hash_write_and_stat_checked_part_digests_avoid_rereading_parts(self):
        parts = self.tmp / "hw-parts"
        digests = self.tmp / "hw-digests"
        digests.mkdir()
        (parts / "base-1").mkdir(parents=True)
        (parts / "base-1/piece").write_bytes(b"base")
        payloads = {
            "overlay": (parts / "overlay/part.tar.zst", b"overlay-bytes"),
            "out": (parts / "out/part.tar.zst", b"out-bytes" * 100),
            "listing": (parts / "listing/listing.zst", b"listing-bytes"),
        }
        for name, (dest, data) in payloads.items():
            dest.parent.mkdir(parents=True, exist_ok=True)
            proc = subprocess.run(
                [sys.executable, "-I", str(CI / "snapshot_index.py"), "hash-write",
                 "--out", str(dest), "--digest-out", str(digests / f"{name}.json")],
                input=data, capture_output=True, check=True,
            )
            self.assertEqual(proc.returncode, 0)
            self.assertEqual(dest.read_bytes(), data)
        base_sha = hashlib.sha256(b"base").hexdigest()
        verified = {"sha256": base_sha, "pieces": [base_sha]}
        with mock.patch.object(snapshot_index.tree_scan, "digest", side_effect=AssertionError("unexpected disk re-read")):
            idx = snapshot_index.build_index(
                "engine-mac-g-x-27", "9-1", "abc", "true", base_sha, "1", "0", str(parts), verified, str(digests),
            )
        for name, (_, data) in payloads.items():
            self.assertEqual(idx[name]["sha256"], hashlib.sha256(data).hexdigest())
        out_path = payloads["out"][0]
        out_path.write_bytes(b"mutated-after-hash-write")
        self.assertEqual(
            snapshot_index.part_digest(str(out_path), str(digests / "out.json")),
            hashlib.sha256(b"mutated-after-hash-write").hexdigest(),
        )

    def test_mac_tree_prefix_reads_version_plist_without_xcodebuild_and_falls_back(self):
        fake_xcode = self.tmp / "Xcode.app/Contents"
        dev_dir = fake_xcode / "Developer"
        dev_dir.mkdir(parents=True)
        (fake_xcode / "version.plist").write_text("stub-plist")
        stub_bin = self.tmp / "stub-bin"
        stub_bin.mkdir()
        write(stub_bin / "plutil", "#!/bin/sh\necho 27A9275\n", 0o755)
        write(stub_bin / "xcrun", "#!/bin/sh\necho 27.0\n", 0o755)
        write(stub_bin / "xcodebuild", "#!/bin/sh\nexit 99\n", 0o755)
        env = dict(os.environ, DEVELOPER_DIR=str(dev_dir), PATH=f"{stub_bin}:{os.environ.get('PATH', '')}")
        res = subprocess.run(
            ["bash", str(CI / "mac_tree.sh"), "prefix", "--generation", "gen1"],
            capture_output=True, text=True, env=env, check=True,
        )
        self.assertEqual(res.stdout.strip(), "prefix=engine-mac-gen1-27A9275-27.0")
        (fake_xcode / "version.plist").unlink()
        write(stub_bin / "xcodebuild", "#!/bin/sh\nprintf 'Xcode 27.0\\nBuild version 27B100\\n'\n", 0o755)
        res_fallback = subprocess.run(
            ["bash", str(CI / "mac_tree.sh"), "prefix", "--generation", "gen1"],
            capture_output=True, text=True, env=env, check=True,
        )
        self.assertEqual(res_fallback.stdout.strip(), "prefix=engine-mac-gen1-27B100-27.0")


class UnpackArtifactTest(Scratch):
    def artifact(self, meta, files, extra=None):
        path = self.tmp / "artifact.zip"
        with zipfile.ZipFile(path, "w") as z:
            z.writestr("meta.json", json.dumps(meta))
            for name, data in files.items():
                z.writestr(name + ".age", data)
            for name, data in (extra or {}).items():
                z.writestr(name, data)
        return path

    def meta(self, **over):
        meta = {"format": 1, "pr": 7, "head": "a" * 40, "attempt": 2, "platform": "linux-x64", "key": "b" * 40,
                "files": [{"name": "engine.tar.xz", "sha256": "c" * 64, "size": 10}]}
        meta.update(over)
        return meta

    def unpack(self, path, check=False):
        return run(CI / "unpack_artifact.py", "--zip", path, "--into", self.tmp / "out", "--max-bytes", 1 << 20,
                   "--expect-pr", 7, "--expect-head", "a" * 40, "--expect-attempt", 2, "--expect-platform", "linux-x64", check=check)

    def test_a_good_artifact_lists_its_files(self):
        result = self.unpack(self.artifact(self.meta(), {"engine.tar.xz": b"cipher"}), check=True)
        self.assertEqual(result.stdout.strip(), "engine.tar.xz\t" + "c" * 64 + "\t10")

    def test_mismatched_runs_unlisted_files_and_bad_names_are_refused(self):
        cases = [
            self.artifact(self.meta(pr=8), {"engine.tar.xz": b"x"}),
            self.artifact(self.meta(head="d" * 40), {"engine.tar.xz": b"x"}),
            self.artifact(self.meta(platform="win-x64"), {"engine.tar.xz": b"x"}),
            self.artifact(self.meta(attempt=1), {"engine.tar.xz": b"x"}),
            self.artifact(self.meta(attempt="2"), {"engine.tar.xz": b"x"}),
            self.artifact(self.meta(), {"engine.tar.xz": b"x"}, extra={"other.age": b"y"}),
            self.artifact(self.meta(files=[{"name": "../x", "sha256": "c" * 64, "size": 1}]), {"engine.tar.xz": b"x"}),
            self.artifact(self.meta(files=[{"name": "engine.tar.xz", "sha256": "c" * 64, "size": True}]), {"engine.tar.xz": b"x"}),
            self.artifact(self.meta(), {}, extra={"sub/engine.tar.xz.age": b"x"}),
        ]
        for path in cases:
            self.assertNotEqual(self.unpack(path).returncode, 0)
            shutil.rmtree(self.tmp / "out", ignore_errors=True)

    def test_duplicate_names_and_crowded_directories_are_refused_before_parsing(self):
        path = self.tmp / "dup.zip"
        with zipfile.ZipFile(path, "w") as z:
            z.writestr("meta.json", json.dumps(self.meta()))
            z.writestr("engine.tar.xz.age", b"a")
            import warnings
            with warnings.catch_warnings():
                warnings.simplefilter("ignore")
                z.writestr("engine.tar.xz.age", b"b")
        self.assertNotEqual(self.unpack(path).returncode, 0)
        crowded = self.tmp / "crowded.zip"
        with zipfile.ZipFile(crowded, "w") as z:
            for i in range(40):
                z.writestr(f"f{i}.age", b"x")
        result = self.unpack(crowded)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("entries", result.stderr)

    def test_the_pointer_names_stored_assets(self):
        (self.tmp / "files.tsv").write_text("engine.tar.xz\t" + "c" * 64 + "\t10\n")
        (self.tmp / "meta.json").write_text(json.dumps(self.meta()))
        pointer = json.loads(run(CI / "unpack_artifact.py", "--pointer", "--files", self.tmp / "files.tsv", "--meta",
                                 self.tmp / "meta.json", "--pr", 7, "--head", "a" * 40, "--attempt", "9-1",
                                 "--platform", "linux-x64", "--prefix", "linux-x64-aaaaaaaaaaaa-9-1").stdout)
        self.assertEqual(pointer["files"][0]["asset"], "linux-x64-aaaaaaaaaaaa-9-1-engine.tar.xz")
        self.assertEqual(pointer["claimed_key"], "b" * 40)
        self.assertEqual(pointer["attempt"], "9-1")


class SyncReconcileTest(Scratch):
    def setUp(self):
        super().setUp()
        self.tree, self.want, self.base = self.tmp / "tree", self.tmp / "want", self.tmp / "base"

    def reconcile(self, inventory, previous=None):
        def original_of(rel):
            p = self.base / rel
            return p if p.exists() else None
        return sync_tree.reconcile(self.tree, self.want, inventory, previous, original_of)

    def test_only_differing_paths_are_written_and_others_keep_their_mtime(self):
        same = write(self.tree / "chrome/same.cc", "same")
        write(self.want / "chrome/same.cc", "same")
        write(self.tree / "chrome/edited.cc", "old")
        write(self.want / "chrome/edited.cc", "new")
        write(self.tree / "chrome/mode.sh", "x", 0o644)
        write(self.want / "chrome/mode.sh", "x", 0o755)
        os.utime(same, ns=(1, 1000))
        result = self.reconcile({"files": ["chrome/same.cc", "chrome/edited.cc", "chrome/mode.sh"], "dirs": []})
        self.assertEqual(sorted(result["changed"]), ["chrome/edited.cc", "chrome/mode.sh"])
        self.assertEqual(same.stat().st_mtime_ns, 1000)
        self.assertEqual((self.tree / "chrome/edited.cc").read_text(), "new")
        self.assertTrue(os.stat(self.tree / "chrome/mode.sh").st_mode & stat.S_IXUSR)

    def test_layer_directories_lose_stale_files_and_gain_new_ones(self):
        write(self.tree / "ardia/core/kept.cc", "k")
        write(self.tree / "ardia/core/stale.cc", "s")
        write(self.want / "ardia/core/kept.cc", "k")
        write(self.want / "ardia/core/added.cc", "a")
        result = self.reconcile({"files": [], "dirs": ["ardia"]})
        self.assertEqual(result["removed"], ["ardia/core/stale.cc"])
        self.assertEqual(result["changed"], ["ardia/core/added.cc"])
        self.assertIn("ardia/core/added.cc", result["paths"])

    def test_paths_the_series_stopped_touching_go_back_to_the_base_or_away(self):
        write(self.tree / "chrome/patched.cc", "patched")
        write(self.base / "chrome/patched.cc", "original")
        write(self.tree / "chrome/created.cc", "created")
        write(self.tree / "ardia/old/layer.cc", "layer")
        previous = {"paths": ["chrome/patched.cc", "chrome/created.cc", "ardia/old/layer.cc"]}
        result = self.reconcile({"files": [], "dirs": []}, previous)
        self.assertEqual(result["restored"], ["chrome/patched.cc"])
        self.assertEqual(sorted(result["removed"]), ["ardia/old/layer.cc", "chrome/created.cc"])
        self.assertEqual((self.tree / "chrome/patched.cc").read_text(), "original")

    def test_a_touched_file_the_series_no_longer_makes_is_removed(self):
        write(self.tree / "chrome/x.cc", "x")
        result = self.reconcile({"files": ["chrome/x.cc"], "dirs": []})
        self.assertEqual(result["removed"], ["chrome/x.cc"])

    def test_symlinks_compare_by_target(self):
        (self.tree / "chrome").mkdir(parents=True)
        (self.want / "chrome").mkdir(parents=True)
        os.symlink("a", self.tree / "chrome/l")
        os.symlink("b", self.want / "chrome/l")
        result = self.reconcile({"files": ["chrome/l"], "dirs": []})
        self.assertEqual(result["changed"], ["chrome/l"])
        self.assertEqual(os.readlink(self.tree / "chrome/l"), "b")

    def test_drop_from_base_unlinks_layer_outputs_and_prunes_empty_parents(self):
        write(self.base / "ardia/core/old/page_script.js", "old")
        write(self.base / "steady.cc", "steady")
        dropped = sync_tree.drop_from_base(self.base, ["ardia/core/old/page_script.js"])
        self.assertEqual(dropped, ["ardia/core/old/page_script.js"])
        self.assertFalse((self.base / "ardia").exists())
        self.assertEqual((self.base / "steady.cc").read_text(), "steady")

    def test_guard_writes_refuses_overlapping_tree_and_base(self):
        write(self.tree / "ardia/kept.cc", "kept")
        alias = self.tmp / "tree-alias"
        alias.symlink_to(self.tree)
        inventory = {"files": [], "dirs": ["ardia"]}
        for bad_base in (self.tree, self.tree / "nested", self.tree.parent, alias):
            with self.assertRaises(SystemExit, msg=bad_base):
                sync_tree.guard_writes(self.tree, bad_base, inventory, None)
        self.assertEqual((self.tree / "ardia/kept.cc").read_text(), "kept")


class SyncHydrateBaseTest(Scratch):
    def setUp(self):
        super().setUp()
        self.tree, self.base = self.tmp / "tree", self.tmp / "base"
        self.base.mkdir()

    def hydrate(self, files, previous=None, created=()):
        return sync_tree.hydrate_base(self.tree, self.base, {"files": files, "dirs": [], "created": list(created)},
                                      previous)

    def test_a_new_patchs_untouched_step3_file_joins_the_base_from_the_tree(self):
        write(self.tree / "components/detector.cc", "after domain substitution", 0o755)
        self.assertEqual(self.hydrate(["components/detector.cc"], {"paths": ["chrome/other.cc"]}),
                         ["components/detector.cc"])
        self.assertEqual((self.base / "components/detector.cc").read_text(), "after domain substitution")
        self.assertTrue(os.stat(self.base / "components/detector.cc").st_mode & stat.S_IXUSR)

    def test_a_freshly_seeded_tree_without_a_ledger_hydrates_only_upstream_tracked_files(self):
        write(self.tree / "chrome/new.cc", "step 3")
        write(self.tree / "chrome/seed_created.cc", "created by earlier series")
        result = sync_tree.hydrate_base(
            self.tree,
            self.base,
            {"files": ["chrome/new.cc", "chrome/seed_created.cc"], "dirs": [], "created": []},
            None,
            is_tracked=lambda rel: rel == "chrome/new.cc",
        )
        self.assertEqual(result, ["chrome/new.cc"])
        self.assertTrue((self.base / "chrome/new.cc").exists())
        self.assertFalse((self.base / "chrome/seed_created.cc").exists())

    def test_a_file_the_series_touched_before_is_never_taken_from_the_tree(self):
        write(self.tree / "chrome/patched.cc", "patched by an earlier series")
        self.assertEqual(self.hydrate(["chrome/patched.cc"], {"paths": ["chrome/patched.cc"]}), [])
        self.assertFalse((self.base / "chrome/patched.cc").exists())

    def test_the_base_keeps_its_captured_files_and_created_or_missing_ones_are_skipped(self):
        write(self.tree / "chrome/captured.cc", "tree")
        write(self.base / "chrome/captured.cc", "captured")
        write(self.tree / "chrome/created.cc", "made by a patch")
        result = self.hydrate(["chrome/captured.cc", "chrome/created.cc", "chrome/absent.cc"],
                              created=["chrome/created.cc"])
        self.assertEqual(result, [])
        self.assertEqual((self.base / "chrome/captured.cc").read_text(), "captured")
        self.assertFalse((self.base / "chrome/created.cc").exists())
        self.assertFalse((self.base / "chrome/absent.cc").exists())

    def test_a_hydrated_file_is_what_the_tree_goes_back_to_once_the_series_drops_it(self):
        write(self.tree / "components/detector.cc", "step 3")
        self.hydrate(["components/detector.cc"], {"paths": []})
        write(self.tree / "components/detector.cc", "patched")

        def original_of(rel):
            p = self.base / rel
            return p if p.exists() else None
        result = sync_tree.reconcile(self.tree, self.tmp / "want", {"files": [], "dirs": []},
                                     {"paths": ["components/detector.cc"]}, original_of)
        self.assertEqual(result["restored"], ["components/detector.cc"])
        self.assertEqual((self.tree / "components/detector.cc").read_text(), "step 3")

    def test_a_mismatched_base_target_is_rejected_before_hydration(self):
        from unittest.mock import patch
        src = self.tmp / "cb/chromium_git/chromium/src"
        write(src / "components/detector.cc", "mac x64 step 3")
        write(self.base / ".ardia-series-target", json.dumps({"platform": "mac", "cpu": "arm64"}))
        with patch.dict(os.environ, {"AC_TARGET_CPU": "x64"}), patch.object(
            sys, "argv", ["sync_tree.py", "--src", str(src), "--base", str(self.base), "--platform", "mac"]
        ):
            with self.assertRaises(SystemExit):
                sync_tree.main()
        self.assertFalse((self.base / "components/detector.cc").exists())
        write(self.base / ".ardia-series-target", json.dumps({"platform": "mac", "cpu": "x64"}))
        with patch.dict(os.environ, {"AC_TARGET_CPU": "x64"}), patch.object(
            sys, "argv", ["sync_tree.py", "--src", str(src), "--base", str(self.base), "--platform", "mac"]
        ), patch.object(sync_tree, "hydrate_base", side_effect=RuntimeError("hydrated")) as hydrate:
            with self.assertRaises(RuntimeError):
                sync_tree.main()
        self.assertTrue(hydrate.called)

    def test_a_failed_reconcile_records_attempted_paths_before_writing_and_blocks_retry_hydration(self):
        from unittest.mock import patch
        src = self.tmp / "cb/chromium_git/chromium/src"
        src.mkdir(parents=True)
        ledger = src.parent / ".ardia-ci-touched.json"
        write(ledger, json.dumps({"paths": ["chrome/existing.cc"]}))
        write(self.base / ".ardia-series-target", json.dumps({"platform": "mac", "cpu": "arm64"}))
        inventory = {"patches": [], "files": ["chrome/created.cc"], "dirs": [], "created": ["chrome/created.cc"], "last": "step"}

        def fake_series(_env, *args):
            if args[0] == "materialize":
                write(pathlib.Path(args[3]) / "chrome/created.cc", "generated")
            elif args[0] == "check":
                raise SystemExit("check failed")

        with patch.object(sync_tree.series_inventory, "inventory", return_value=inventory), \
                patch.object(sync_tree, "run_series", side_effect=fake_series), \
                patch.object(sys, "argv", ["sync_tree.py", "--src", str(src), "--base", str(self.base),
                                           "--platform", "mac", "--cpu", "arm64"]):
            with self.assertRaises(SystemExit):
                sync_tree.main()

        recorded = json.loads(ledger.read_text())
        self.assertEqual(recorded, {"paths": ["chrome/created.cc", "chrome/existing.cc"], "layer_paths": []})
        self.assertEqual((src / "chrome/created.cc").read_text(), "generated")
        self.assertEqual(
            sync_tree.hydrate_base(src, self.base, {"files": ["chrome/created.cc"], "dirs": [], "created": []}, recorded),
            [],
        )
        self.assertFalse((self.base / "chrome/created.cc").exists())

    def test_a_failed_first_sync_keeps_untracked_hydration_guard_until_complete(self):
        from unittest.mock import patch
        src = self.tmp / "cb/chromium_git/chromium/src"
        write(src / "chrome/seed_created.cc", "seed created")
        ledger = src.parent / ".ardia-ci-touched.json"
        write(self.base / ".ardia-series-target", json.dumps({"platform": "mac", "cpu": "arm64"}))
        inventory = {"patches": [], "files": ["chrome/created.cc"], "dirs": [], "created": ["chrome/created.cc"], "last": "step"}

        def fake_series(_env, *args):
            if args[0] == "materialize":
                write(pathlib.Path(args[3]) / "chrome/created.cc", "generated")
            elif args[0] == "check":
                raise SystemExit("check failed")

        with patch.object(sync_tree.series_inventory, "inventory", return_value=inventory), \
                patch.object(sync_tree, "run_series", side_effect=fake_series), \
                patch.object(sys, "argv", ["sync_tree.py", "--src", str(src), "--base", str(self.base),
                                           "--platform", "mac", "--cpu", "arm64"]):
            with self.assertRaises(SystemExit):
                sync_tree.main()

        recorded = json.loads(ledger.read_text())
        self.assertEqual(recorded, {"complete": False, "paths": ["chrome/created.cc"], "layer_paths": []})
        retry_inventory = {"patches": [], "files": ["chrome/seed_created.cc"], "dirs": [], "created": [], "last": "step"}
        with patch.object(sync_tree.series_inventory, "inventory", return_value=retry_inventory), \
                patch.object(sync_tree, "tracked_in_git", return_value=False), \
                patch.object(sync_tree, "run_series", side_effect=RuntimeError("stop")):
            with patch.object(sys, "argv", ["sync_tree.py", "--src", str(src), "--base", str(self.base),
                                            "--platform", "mac", "--cpu", "arm64"]):
                with self.assertRaises(RuntimeError):
                    sync_tree.main()
        self.assertFalse((self.base / "chrome/seed_created.cc").exists())


class MtimeRescueTest(Scratch):
    def fake_siso(self, entries):
        state = self.tmp / "state.json"
        state.write_text(json.dumps({"entries": entries, "digest_function": 1}))
        siso = self.tmp / "siso"
        siso.write_text(f"""#!/bin/sh
case "$2" in
  export) cat '{state}' ;;
  import) cat > '{self.tmp / "imported.json"}' ;;
esac
""")
        siso.chmod(0o755)
        out = self.tmp / "src/out/R"
        out.mkdir(parents=True)
        (out / ".siso_fs_state").write_bytes(b"x")
        return siso, out

    def entry(self, path, mtime):
        data = pathlib.Path(path).read_bytes()
        return {"name": str(path), "id": {"mod_time": mtime}, "kind": 1, "updated_time": mtime,
                "digest": {"hash": hashlib.sha256(data).hexdigest(), "size_bytes": len(data)}}

    def test_same_bytes_get_their_mtime_back_or_the_state_patched_and_changed_ones_are_left(self):
        src_file = write(self.tmp / "src/a.cc", "a")
        tool = write(self.tmp / "toolchain/sdk.h", "sdk")
        changed = write(self.tmp / "src/b.cc", "b")
        entries = [self.entry(src_file, 1_000_000_000), self.entry(tool, 2_000_000_000), self.entry(changed, 3_000_000_000)]
        changed.write_text("B")
        siso, out = self.fake_siso(entries)
        result = run(CI / "mtime_rescue.py", "--out", out, "--siso", siso)
        self.assertIn("1 restore, 1 patch, 1 changed", result.stdout)
        self.assertEqual(src_file.stat().st_mtime_ns, 1_000_000_000)
        imported = json.loads((self.tmp / "imported.json").read_text())
        patched = {e["name"]: e["id"]["mod_time"] for e in imported["entries"]}
        self.assertEqual(patched[str(tool)], tool.stat().st_mtime_ns)
        self.assertEqual(patched[str(changed)], 3_000_000_000)

    def test_mtime_record_skips_export_only_when_every_present_path_and_state_match(self):
        files = [write(self.tmp / f"src/{n}.cc", str(n)) for n in range(33)]
        entries = [self.entry(f, f.stat().st_mtime_ns) for f in files]
        siso, out = self.fake_siso(entries)
        record = self.tmp / "out/mtimes.gz"
        record.parent.mkdir()
        args = [CI / "mtime_rescue.py", "--out", out, "--siso", siso]
        run(*args, "--save-mtimes", record)
        index = write(self.tmp / "index.json", json.dumps({"out": {"mtimes_sha256": hashlib.sha256(record.read_bytes()).hexdigest()}}))
        args.extend(["--index", index])
        saved = siso.read_bytes()
        siso.unlink()
        self.assertIn("all present entries match", run(*args).stdout)
        siso.write_bytes(saved)
        siso.chmod(0o755)
        os.utime(files[17], ns=(1, 1))
        self.assertIn("1 restore", run(*args).stdout)
        self.assertEqual(files[17].stat().st_mtime_ns, entries[17]["id"]["mod_time"])
        (out / ".siso_fs_state").write_bytes(b"new")
        self.assertIn("33 right", run(*args).stdout)
        record.write_bytes(b"changed")
        self.assertIn("SHA-256", run(*args, check=False).stderr)

    def test_dry_run_writes_nothing(self):
        src_file = write(self.tmp / "src/a.cc", "a")
        before = src_file.stat().st_mtime_ns
        siso, out = self.fake_siso([self.entry(src_file, 1_000_000_000)])
        run(CI / "mtime_rescue.py", "--out", out, "--siso", siso, "--dry-run")
        self.assertEqual(src_file.stat().st_mtime_ns, before)
        self.assertFalse((self.tmp / "imported.json").exists())

    def test_parallel_mtimes_match_checks_large_entry_lists_and_detects_mismatch(self):
        import mtime_rescue

        out = self.tmp / "out/R"
        out.mkdir(parents=True)
        state = out / ".siso_fs_state"
        state.write_bytes(b"state-bytes")
        files = [write(self.tmp / f"many/{i}.cc", str(i)) for i in range(600)]
        record = {
            "out": str(out),
            "state": hashlib.sha256(b"state-bytes").hexdigest(),
            "entries": [(str(f), f.stat().st_mtime_ns) for f in files],
        }
        self.assertTrue(mtime_rescue.mtimes_match(record, state))
        os.utime(files[412], ns=(1, 1))
        self.assertFalse(mtime_rescue.mtimes_match(record, state))


class PlanTest(Scratch):
    def test_generation_names_the_chromium_version(self):
        for platform in ("linux-x64", "win-x64", "mac-arm64", "win-arm64", "linux-arm64", "mac-x64"):
            out = run(CI / "plan.py", "--generation-only", "--only", platform).stdout.strip()
            self.assertRegex(out, r"^value=[0-9.]+-[0-9a-f]{12}$")
        self.assertNotEqual(run(CI / "plan.py", "--generation-only", check=False).returncode, 0)

    def seed_repo(self):
        import plan
        repo = self.tmp / "repo"
        paths = set(plan.PINS)
        for files, listings in plan.SEED_INPUTS.values():
            paths |= set(files) | set(listings)
            for listing in listings:
                paths |= set(plan.resource_sources((plan.ROOT / listing).read_bytes()))
        for path in paths:
            target = repo / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(plan.ROOT / path, target)
        git = lambda *a: subprocess.run(["git", "-C", str(repo), *a], check=True, capture_output=True, text=True).stdout.strip()
        git("init", "-q")
        git("add", "-A")
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "seed")
        return plan, repo, git

    def test_plan_and_locked_recheck_recover_only_finished_release_rows(self):
        plan, repo, git = self.seed_repo()
        for path in ("scripts/engine/series_base.py", "scripts/engine/ci/plan.py", "scripts/engine/ci/publish.sh",
                     "scripts/lib/releases.sh"):
            shutil.copy(plan.ROOT / path, write(repo / path, ""))
        key, digest = "a" * 40, "b" * 64
        write(repo / "engine/engine-key.sh", f"#!/bin/sh\necho {key}\n", 0o755)
        for table in plan.TABLES.values():
            write(repo / table, "")
        write(repo / "scripts/windows/engine/prebuilt.json", '{"key":""}')
        git("branch", "-M", "main")
        git("add", "-A")
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "tables")
        git("remote", "add", "origin", repo.as_uri())
        write(self.tmp / "bin/gh", f"""#!/bin/bash
case "$1 $2" in
  'api -i') cat "{self.tmp}/release" ;;
  'api repos/o/r/commits/refs/tags/'*) echo {git("rev-parse", "HEAD")} ;;
  'release download') cat "{self.tmp}/marker" ;;
  *) exit 9 ;;
esac
""", 0o755)
        names = []
        for platform, kind in plan.PLATFORMS:
            suffix = "" if platform == "mac-arm64" else f"-{platform}"
            stem = f"ArdiaCore-{key[:12]}{suffix}"
            archive = f"ardia-chromium-{platform}.zip" if kind == "win" else f"{stem}.tar.xz"
            names.extend([archive, archive + ".sha256", archive + ".published.json"])
            if kind != "win":
                names.append(stem + "-symbols.tar.xz")
                if kind == "linux":
                    names.append(stem + "-symbols.tar.xz.sha256")
                else:
                    names.extend([stem + "-uuids.txt", stem + "-source.tar.xz"])
        assets = [{"name": n, "state": "uploaded", "size": 10, "digest": "sha256:" + digest} for n in names]
        release = json.dumps({"prerelease": True, "draft": False, "assets": assets})
        write(self.tmp / "release", "HTTP/2 200 OK\r\n\r\n" + release)
        write(self.tmp / "marker", json.dumps({"sha256": digest}))
        env = dict(PATH=f"{self.tmp}/bin:{os.environ['PATH']}", GITHUB_REPOSITORY="o/r",
                   GITHUB_REF="refs/heads/main", GH_TOKEN="fixture")
        args = [repo / "scripts/engine/ci/plan.py", "--event", "push"]
        out = run(*args, env=env).stdout
        self.assertIn("tree=[]", out)
        self.assertIn("macrunner=[]", out)
        for platform, kind in plan.PLATFORMS:
            tag = ("windows-" if kind == "win" else "") + "engine-" + key[:12]
            self.assertIn(f"row-{platform}={key}\t{tag}\t{digest}", out)
        locked = [*args, "--only", "win-arm64"]
        out = run(*locked, env=env).stdout
        self.assertIn("row-win-arm64=", out)
        self.assertIn("needed=false", out)
        write(self.tmp / "marker", '{"sha256":"wrong"}')
        bad = run(*locked, env=env, check=False)
        self.assertNotEqual(bad.returncode, 0)
        self.assertNotIn("row-", bad.stdout)
        write(self.tmp / "release", "HTTP/2 404 Not Found\r\n\r\n{}")
        self.assertEqual(run(*locked, env=env).stdout, "needed=true\n")

    def test_every_seed_only_input_moves_its_generation(self):
        plan, repo, git = self.seed_repo()
        original = plan.ROOT
        plan.ROOT = repo
        try:
            before = {name: plan.generation(name) for name in plan.SEED_INPUTS}
            seeded = git("rev-parse", "HEAD")
            icon = next(source for source in plan.resource_sources((repo / "engine/patches/build/ardia_resources.txt").read_bytes())
                        if source.endswith(".png"))
            every = {"linux-x64", "linux-arm64", "mac-arm64", "mac-x64", "win-x64", "win-arm64"}
            for path, moved in [(icon, every),
                                ("engine/patches/build/domsub-keep-store.txt", every),
                                ("engine/patches/build/ardia_namesub.py", every),
                                ("scripts/windows/engine/03-helium.py", {"win-x64", "win-arm64"}),
                                ("scripts/windows/engine/inputs/Ardia.ico", {"win-x64", "win-arm64"})]:
                with open(repo / path, "ab") as f:
                    f.write(b"\n")
                after = {name: plan.generation(name) for name in plan.SEED_INPUTS}
                self.assertEqual({name for name in after if after[name] != before[name]}, moved, path)
                self.assertEqual({name: plan.generation(name, seeded) for name in plan.SEED_INPUTS}, before, path)
                git("checkout", "-q", "--", path)
        finally:
            plan.ROOT = original

    def planned(self, pr, base_keys, head_keys, published=(), reseed=(), keepalive=False):
        import plan
        saved = plan.key, plan.generation, plan.published
        plan.key = lambda platform, commit: (base_keys if commit == "base" else head_keys).get(platform)
        plan.generation = lambda name, commit=None: f"{name}-old" if commit == "base" and name in reseed else name
        plan.published = lambda name, k: name in published
        try:
            gens = {name: name for name, _ in plan.PLATFORMS}
            wanted, reseeds = plan.wanted_platforms(pr, "base", "head", gens)
            return plan.outputs(pr, wanted, keepalive), wanted, reseeds
        finally:
            plan.key, plan.generation, plan.published = saved

    def test_pull_requests_build_only_their_platforms_and_main_every_unpublished_one(self):
        moved = {"macos": "m2", "linux": "l2", "win": "w2"}
        before = {"macos": "m1", "linux": "l1", "win": "w1"}
        out, wanted, reseed = self.planned(True, before, moved)
        self.assertEqual(out["build"], ["linux-x64", "win-x64"])
        self.assertEqual(out["tree"], ["linux-x64", "win-x64"])
        self.assertTrue(out["mac"])
        self.assertEqual(out["macrunner"], [])
        self.assertEqual({name for name, value in wanted.items() if value}, {"mac-arm64", "linux-x64", "win-x64"})
        self.assertEqual(reseed, [])
        out, wanted, _ = self.planned(True, before, moved, published={"mac-arm64", "linux-x64", "win-x64"})
        self.assertEqual((out["tree"], out["build"], out["mac"]), ([], [], False))
        self.assertFalse(any(wanted.values()))
        out, _, _ = self.planned(True, before, moved, published={"linux-x64"})
        self.assertEqual(out["build"], ["win-x64"])
        self.assertTrue(out["mac"])
        out, _, reseed = self.planned(True, before, moved, reseed={"linux-arm64", "mac-x64", "linux-x64"})
        self.assertEqual(reseed, ["linux-x64"])
        self.assertEqual(out["build"], ["win-x64"])
        out, wanted, _ = self.planned(False, {}, moved)
        self.assertEqual(out["tree"], ["linux-x64", "win-x64", "linux-arm64"])
        self.assertEqual(out["build"], ["linux-x64", "win-x64", "linux-arm64"])
        self.assertEqual(out["macrunner"], ["mac-arm64", "win-arm64", "mac-x64"])
        out, wanted, _ = self.planned(False, {}, moved, published={"mac-arm64", "linux-x64", "win-x64", "win-arm64"})
        self.assertEqual(out["build"], ["linux-arm64"])
        self.assertEqual(out["tree"], ["linux-arm64"])
        self.assertEqual(out["macrunner"], ["mac-x64"])
        self.assertFalse(out["mac"])
        everything = {"mac-arm64", "linux-x64", "win-x64", "win-arm64", "mac-x64", "linux-arm64"}
        out, _, _ = self.planned(False, {}, moved, published=everything)
        self.assertEqual((out["tree"], out["build"], out["macrunner"]), ([], [], []))
        out, _, _ = self.planned(False, {}, moved, published=everything, keepalive=True)
        self.assertEqual(out["tree"], ["linux-x64", "win-x64", "linux-arm64"])
        self.assertEqual(out["build"], [])
        out, _, _ = self.planned(True, before, moved, keepalive=True)
        self.assertEqual(out["tree"], ["linux-x64", "win-x64"])

    def test_only_a_schedule_mounts_trees_main_has_nothing_to_build_in(self):
        workflow = (CI.parents[2] / ".github/workflows/engine-ci.yml").read_text()
        self.assertRegex(workflow, r'(?m)^    - cron: "[^"]+ \* \* 1,4"$')
        keepalive = workflow.split("\n  keepalive:\n", 1)[1].split("\n\n  ", 1)[0]
        self.assertIn("needs.plan.outputs.tree != '[]'", keepalive)
        self.assertIn("github.event_name == 'schedule'", keepalive)
        main_tree = workflow.split("\n  main-tree:\n", 1)[1].split("\n\n  ", 1)[0]
        self.assertIn("needs.plan.outputs.tree != '[]'", main_tree)
        self.assertIn("github.event_name != 'schedule'", main_tree)

    def test_main_packages_only_windows_and_forwards_recovered_rows(self):
        import plan
        import paths_check
        path = CI.parents[2] / ".github/workflows/engine-ci.yml"
        self.assertFalse(paths_check.covered("scripts/windows/engine/prebuilt.json", paths_check.workflow_patterns(path)))
        workflow = path.read_text()
        self.assertIn("needs: [plan, main-tree, main-mac]", workflow)
        for job, platforms in (("main-tree", plan.TREE_PLATFORMS), ("main-mac", plan.MAC_RUNNER_PLATFORMS)):
            body = workflow.split(f"\n  {job}:\n", 1)[1].split("\n\n  ", 1)[0]
            package, publish = body.split("- id: package", 1)[1].split("- id: publish", 1)
            self.assertIn("&& startsWith(matrix.platform, 'win-')", package)
            self.assertIn("!startsWith(matrix.platform, 'win-') || steps.package.outcome == 'success'", publish)
            for platform in platforms:
                self.assertIn(f"steps.plan.outputs.row-{platform}", workflow)
                self.assertIn(f"steps.publish.outputs.row-{platform} || steps.todo.outputs.row-{platform}", body)

    def test_main_mac_overlaps_publish_and_pack_with_isolated_lock_root(self):
        publish_sh = (CI / "publish.sh").read_text()
        self.assertIn("AC_LOCK_ROOT=$dest/.locks", publish_sh)
        self.assertNotIn("AC_LOCK_ROOT=$root/.locks", publish_sh)
        workflow = (CI.parents[2] / ".github/workflows/engine-ci.yml").read_text()
        main_mac = workflow.split("\n  main-mac:\n", 1)[1].split("\n\n  ", 1)[0]
        self.assertIn("runs-on: blacksmith-6vcpu-macos-27", main_mac)
        publish_step = main_mac.split("      - id: publish\n", 1)[1].split("      - id: pack\n", 1)[0]
        pack_step = main_mac.split("      - id: pack\n", 1)[1].split("      - id: upload-overlay\n", 1)[0]
        pub_script = "\n".join(line[10:] for line in publish_step.split("        run: |\n", 1)[1].splitlines())
        pack_script = "\n".join(line[10:] for line in pack_step.split("        run: |\n", 1)[1].splitlines())
        pack_script = (pack_script
                       .replace("${{ matrix.platform }}", "mac-arm64")
                       .replace("${{ steps.prefix.outputs.prefix }}", "engine-mac-g1-27A-27")
                       .replace("${{ github.run_id }}-${{ github.run_attempt }}", "9-1"))
        for pub_rc, pack_rc in ((0, 0), (1, 0), (0, 2)):
            case_dir = self.tmp / f"overlap-{pub_rc}-{pack_rc}"
            repo = case_dir / "repo"
            runner_temp = case_dir / "temp"
            parts = case_dir / "parts"
            index_dir = case_dir / "index"
            tree_root = case_dir / "tree"
            for folder in (repo / "scripts/engine/ci", runner_temp, parts, tree_root):
                folder.mkdir(parents=True, exist_ok=True)
            subprocess.run(["git", "init", "-q", str(repo)], check=True)
            subprocess.run(["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@t",
                            "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "c"], check=True)
            started = case_dir / "started"
            write(repo / "scripts/engine/ci/publish.sh", f"""#!/usr/bin/env bash
set -euo pipefail
[ -z "${{TRIPWIRE_KEY:-}}" ] || exit 91
echo pub >> "{started}"
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
  grep -qx pack "{started}" 2>/dev/null && break
  sleep 0.05
done
grep -qx pack "{started}" || exit 92
echo "row-mac-arm64=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\tengine-aaaaaaaaaaaa\tbbbb"
exit {pub_rc}
""", 0o755)
            write(repo / "scripts/engine/ci/mac_tree.sh", f"""#!/usr/bin/env bash
set -euo pipefail
if [ "$1" = pack ]; then
  [ -z "${{GH_TOKEN:-}}" ] || exit 93
  echo pack >> "{started}"
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    grep -qx pub "{started}" 2>/dev/null && break
    sleep 0.05
  done
  grep -qx pub "{started}" || exit 94
  mkdir -p "{parts}"
  echo '{{}}' > "{parts}/index.json"
  exit {pack_rc}
fi
echo "overlay=k-overlay"
echo "out=k-out"
echo "listing=k-listing"
""", 0o755)
            pub_out_file = case_dir / "pub_github_output"
            pub_out_file.write_text("")
            env = dict(os.environ, RUNNER_TEMP=str(runner_temp), TREE_ROOT_MAC=str(tree_root),
                       MAC_PARTS=str(parts), MAC_INDEX=str(index_dir), GITHUB_OUTPUT=str(pub_out_file),
                       GH_TOKEN="tok", TRIPWIRE_KEY="secret", PLATFORM="mac-arm64",
                       PREFIX="engine-mac-g1-27A-27", RUN_ID="9-1", BUILD_STATUS="complete")
            r_pub = subprocess.run(["bash", "-c", pub_script], cwd=repo, capture_output=True, text=True, env=env)
            self.assertEqual(r_pub.returncode, pub_rc, (pub_rc, pack_rc, r_pub.stdout, r_pub.stderr))
            outputs = dict(line.split("=", 1) for line in pub_out_file.read_text().splitlines() if "=" in line)
            self.assertEqual(outputs.get("packed"), "true" if pack_rc == 0 else "false")
            if pub_rc == 0:
                self.assertIn("row-mac-arm64", outputs)
            else:
                self.assertNotIn("row-mac-arm64", outputs)
            pack_out_file = case_dir / "pack_github_output"
            pack_out_file.write_text("")
            pack_env = dict(env, GITHUB_OUTPUT=str(pack_out_file), PACKED=outputs.get("packed", ""),
                            PACK_CODE=outputs.get("pack_code", ""))
            r_pack = subprocess.run(["bash", "-c", pack_script], cwd=repo, capture_output=True, text=True, env=pack_env)
            self.assertEqual(r_pack.returncode, pack_rc, (pub_rc, pack_rc, r_pack.stdout, r_pack.stderr))
            if pack_rc == 0:
                self.assertTrue((index_dir / "index.json").is_file())
                self.assertIn("overlay=k-overlay", pack_out_file.read_text())
            else:
                self.assertFalse((index_dir / "index.json").exists())
        fallback_dir = self.tmp / "overlap-fallback"
        repo = fallback_dir / "repo"
        parts = fallback_dir / "parts"
        index_dir = fallback_dir / "index"
        (repo / "scripts/engine/ci").mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        subprocess.run(["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@t",
                        "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "c"], check=True)
        write(repo / "scripts/engine/ci/mac_tree.sh", f"""#!/usr/bin/env bash
set -euo pipefail
if [ "$1" = pack ]; then
  mkdir -p "{parts}"
  echo '{{"fallback":true}}' > "{parts}/index.json"
  exit 0
fi
echo "overlay=fb-overlay"
""", 0o755)
        fb_out = fallback_dir / "fb_out"
        fb_out.write_text("")
        fb_env = dict(os.environ, TREE_ROOT_MAC=str(fallback_dir / "tree"), MAC_PARTS=str(parts),
                      MAC_INDEX=str(index_dir), GITHUB_OUTPUT=str(fb_out), PACKED="", PACK_CODE="")
        r_fb = subprocess.run(["bash", "-c", pack_script], cwd=repo, capture_output=True, text=True, env=fb_env)
        self.assertEqual(r_fb.returncode, 0, r_fb.stdout + r_fb.stderr)
        self.assertIn('"fallback":true', (index_dir / "index.json").read_text())
        self.assertIn("overlay=fb-overlay", fb_out.read_text())

    def test_each_cpu_is_published_by_its_own_table(self):
        import plan
        root = self.tmp / "root"
        for name, table in plan.TABLES.items():
            write(root / table, f"# {name}\n{name[:1] * 40}\tengine-x\t{'0' * 64}\n")
        write(root / "scripts/windows/engine/prebuilt.json", json.dumps({"key": "w" * 40}))
        original = plan.ROOT
        plan.ROOT = root
        try:
            for name in plan.TABLES:
                self.assertTrue(plan.published(name, name[:1] * 40), name)
                others = {other[:1] for other in plan.TABLES} - {name[:1]}
                self.assertFalse(any(plan.published(name, other * 40) for other in others), name)
            self.assertFalse(plan.published("mac-x64", "#" * 40))
            self.assertTrue(plan.published("win-arm64", "w" * 40))
        finally:
            plan.ROOT = original
        self.assertEqual(set(plan.TABLES), {name for name, platform in plan.PLATFORMS if platform != "win"})
        self.assertEqual(len(set(plan.TABLES.values())), len(plan.TABLES))

    def test_publish_and_commit_tables_write_the_table_plan_reads(self):
        import plan
        commit_tables = (CI / "commit-tables.sh").read_text()
        arms = dict(re.findall(r"^\s+([a-z0-9-]+)\) table=(packages/ardiacore/[a-z0-9-]+\.tsv) ;;$", commit_tables, re.M))
        self.assertEqual(arms, plan.TABLES)
        publish = (CI / "publish.sh").read_text()
        for name, table in plan.TABLES.items():
            self.assertIn(f"table=$repo/{table}", publish, name)
            self.assertTrue((plan.ROOT / table).is_file(), table)
        for name in [n for n, _ in plan.PLATFORMS]:
            self.assertRegex(publish, rf"(?m)^#   {re.escape(name)}\s", name)

    def test_the_path_filter_covers_every_key_input(self):
        run(CI / "paths_check.py")

    def test_the_windows_sync_watches_patch_targets(self):
        out = run(CI / "sync_tree_win.py", "--src", "/nonexistent", "--build-root", "/nonexistent", "--dry-run").stdout.split()
        self.assertIn("components/neterror/resources/game/game.html", out)
        self.assertGreater(len(out), 100)


class TimeoutTest(unittest.TestCase):
    def test_external_term_starts_kill_after_before_the_build_budget_expires(self):
        import runpy
        import signal
        from unittest import mock

        helper = CI / "bin/timeout"
        handlers = {}

        def wait(timeout=None):
            handlers[signal.SIGTERM](signal.SIGTERM, None)
            killpg.assert_called_once_with(popen.return_value.pid, signal.SIGTERM)
            timer.assert_called_with(signal.ITIMER_REAL, 600)
            handlers[signal.SIGALRM](signal.SIGALRM, None)
            killpg.assert_called_with(popen.return_value.pid, signal.SIGKILL)
            return -signal.SIGKILL

        with mock.patch.object(sys, "argv", [str(helper), "-s", "INT", "-k", "600", "9000", "build"]), \
                mock.patch.object(signal, "signal", handlers.__setitem__), \
                mock.patch.object(signal, "setitimer") as timer, \
                mock.patch.object(os, "killpg") as killpg, \
                mock.patch.object(subprocess, "Popen") as popen:
            popen.return_value.wait.side_effect = wait
            with self.assertRaises(SystemExit) as exit_status:
                runpy.run_path(str(helper))
            self.assertEqual(exit_status.exception.code, 137)


class TreePlatformTest(Scratch):
    def tree(self, *args):
        env = {k: v for k, v in os.environ.items() if not k.startswith("AC_")}
        return subprocess.run([str(CI / "tree.sh"), *map(str, args)], capture_output=True, text=True, env=env)

    def test_every_platform_warms_only_its_own_tree(self):
        import plan
        for name, _ in plan.PLATFORMS:
            root = self.tmp / name
            cold = self.tree("warm", "--platform", name, "--root", root, "--generation", "g")
            self.assertNotEqual(cold.returncode, 0, name)
            self.assertIn(f"the {name} tree is cold", cold.stdout, name)
            write(root / ".ardia-ci-tree.json", json.dumps({"platform": name, "generation": "g"}))
            self.assertEqual(self.tree("warm", "--platform", name, "--root", root, "--generation", "g").returncode, 0, name)
            other = "mac-x64" if name != "mac-x64" else "mac-arm64"
            moved = self.tree("warm", "--platform", other, "--root", root, "--generation", "g")
            self.assertNotEqual(moved.returncode, 0, name)
            self.assertIn("another generation", moved.stdout, name)
        unknown = self.tree("warm", "--platform", "linux-riscv64", "--root", self.tmp / "x", "--generation", "g")
        self.assertEqual(unknown.returncode, 64)

    def fake_repo(self):
        repo = self.tmp / "repo"
        shutil.copy(CI / "tree.sh", write(repo / "scripts/engine/ci/tree.sh", ""))
        log = self.tmp / "calls.log"
        logger = f'#!/bin/sh\necho "$(basename "$0") $*" >> {log}\n'
        for rel in ("engine/patches/build/01-sync.sh", "engine/patches/build/04-series.sh",
                    "engine/patches/build/02-gn-args.sh", "scripts/windows/engine/01-sync.sh",
                    "scripts/windows/engine/toolchain.sh", "scripts/windows/engine/04-series.sh",
                    "scripts/windows/engine/02-gn-args.sh", "scripts/ci/metal-toolchain.sh"):
            write(repo / rel, logger, 0o755)
        for rel in ("scripts/engine/run-step3.py", "scripts/engine/run-capture.py", "scripts/engine/ci/sync_tree.py",
                    "scripts/windows/engine/03-helium.py", "scripts/engine/ci/sync_tree_win.py"):
            write(repo / rel, f"import pathlib, sys\nwith open({str(log)!r}, 'a') as f:\n"
                              "    f.write(pathlib.Path(sys.argv[0]).name + ' ' + ' '.join(sys.argv[1:]) + '\\n')\n")
        write(repo / "scripts/agent/locked", '#!/bin/sh\nwhile [ "$1" != -- ]; do shift; done\nshift\nexec "$@"\n', 0o755)
        helium = self.tmp / "helium-upstream"
        subprocess.run(["git", "init", "-q", str(helium)], check=True)
        subprocess.run(["git", "-C", str(helium), "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false",
                        "commit", "-q", "--allow-empty", "-m", "pin"], check=True)
        commit = subprocess.run(["git", "-C", str(helium), "rev-parse", "HEAD"], capture_output=True, text=True,
                                check=True).stdout.strip()
        pins = "".join(f"[{s}]\nurl = {helium}\ncommit = {commit}\n" for s in
                       ("helium-chromium", "helium-macos", "helium-linux", "helium-windows"))
        write(repo / "engine/patches/build/helium-pins.ini", pins)
        write(repo / "scripts/windows/engine/helium-pins.ini", pins)
        return repo, log

    def fake_root(self, name):
        root = self.tmp / name
        write(root / "depot_tools/gclient", "#!/bin/sh\n", 0o755)
        write(root / "depot_tools/python3_bin_reldir.txt", "")
        write(root / "depot_tools/.cipd_bin/luci-auth", "#!/bin/sh\n", 0o755)
        write(root / "chromium_git/chromium/src/.git/HEAD", "")
        return root

    def seed(self, repo, platform, root):
        env = {k: v for k, v in os.environ.items() if not k.startswith("AC_")}
        env["PATH"] = f"{self.tmp / 'bin'}:{env['PATH']}"
        write(self.tmp / "bin/sudo", "#!/bin/sh\nexit 0\n", 0o755)
        write(self.tmp / "bin/dpkg-query", "#!/bin/sh\necho 'install ok installed'\n", 0o755)
        return subprocess.run([str(repo / "scripts/engine/ci/tree.sh"), "seed", "--platform", platform, "--root", str(root),
                               "--generation", "g"], capture_output=True, text=True, env=env)

    def test_a_seed_syncs_the_current_series_before_gn_gen_even_when_it_resumes(self):
        repo, log = self.fake_repo()
        for platform, sync, gn_args, steps in (("linux-x64", "sync_tree.py", "02-gn-args.sh", ("sync", "helium", "capture", "series")),
                                                ("mac-arm64", "sync_tree.py", "02-gn-args.sh", ("sync", "helium", "capture", "series")),
                                                ("win-x64", "sync_tree_win.py", "02-gn-args.sh", ("sync", "helium", "series"))):
            for resumed in (False, True):
                root = self.fake_root(f"{platform}-{resumed}")
                if resumed:
                    for step in steps:
                        write(root / ".ardia-ci-seed" / step, "")
                log.write_text("")
                result = self.seed(repo, platform, root)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                calls = [line.split()[0] for line in log.read_text().splitlines()]
                self.assertIn(sync, calls, (platform, resumed, calls))
                self.assertIn(gn_args, calls, (platform, resumed, calls))
                self.assertLess(calls.index(sync), len(calls) - 1 - calls[::-1].index(gn_args), (platform, resumed, calls))
                self.assertEqual("04-series.sh" in calls, not resumed, (platform, resumed, calls))
                self.assertTrue((root / ".ardia-ci-tree.json").is_file())

    def run_base(self, repo, platform, root, dest):
        env = {k: v for k, v in os.environ.items() if not k.startswith("AC_")}
        return subprocess.run([str(repo / "scripts/engine/ci/tree.sh"), "base", "--platform", platform, "--root", str(root),
                               "--dest", str(dest)], capture_output=True, text=True, env=env)

    def test_base_packs_a_fresh_tree_after_step_4_and_never_builds_or_touches_a_seeded_one(self):
        repo, log = self.fake_repo()
        write(repo / "scripts/engine/series-base-pack.py", f"import sys\nwith open({str(log)!r}, 'a') as f:\n"
                                                           "    f.write('series-base-pack.py ' + ' '.join(sys.argv[1:]) + '\\n')\n")
        for platform, os_name, cpu, base in (("linux-x64", "linux", "x64", "series-base-linux-x64"),
                                             ("mac-arm64", "mac", "arm64", "series-base")):
            root = self.fake_root(f"base-{platform}")
            dest = self.tmp / f"dest-{platform}"
            log.write_text("")
            result = self.run_base(repo, platform, root, dest)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            calls = [line.split() for line in log.read_text().splitlines()]
            names = [call[0] for call in calls if call[0] != "metal-toolchain.sh"]
            self.assertEqual(names, ["01-sync.sh", "run-step3.py", "run-capture.py", "04-series.sh", "series-base-pack.py"])
            self.assertEqual(calls[-1][1:], ["pack", "--platform", os_name, "--cpu", cpu, "--base", str(root / base),
                                             "--src", str(root / "chromium_git/chromium/src"), "--dest", str(dest)])
            self.assertFalse((root / ".ardia-ci-tree.json").exists())
        seeded = self.fake_root("seeded")
        write(seeded / ".ardia-ci-tree.json", "{}")
        partial = self.fake_root("partial")
        write(partial / ".ardia-ci-seed/sync", "")
        for platform, root in (("linux-x64", seeded), ("linux-x64", partial), ("win-x64", self.fake_root("win"))):
            log.write_text("")
            result = self.run_base(repo, platform, root, self.tmp / "dest-refused")
            self.assertEqual(result.returncode, 64, (platform, root, result.stderr))
            self.assertEqual(log.read_text(), "")

    def test_the_mac_runner_trees_know_their_out_dirs(self):
        import plan
        source = (CI / "mac_tree.sh").read_text()
        tree = (CI / "tree.sh").read_text()
        for name in plan.MAC_RUNNER_PLATFORMS:
            arm = re.search(rf"(?m)^  {re.escape(name)}\) out_rel=chromium_git/chromium/src/(out/\S+) stem=(\S+) ;;$", source)
            self.assertIsNotNone(arm, name)
            self.assertRegex(tree, rf"(?m)^  {re.escape(name)}\) os=\w+ .*out={re.escape(arm.group(1))}$")
            r = subprocess.run([str(CI / "mac_tree.sh"), "nothing", "--platform", name], capture_output=True, text=True)
            self.assertNotIn("unknown platform", r.stderr, name)
        stems = re.findall(r"stem=(\S+) ;;", source)
        self.assertEqual(len(stems), len(set(stems)))
        r = subprocess.run([str(CI / "mac_tree.sh"), "nothing", "--platform", "linux-arm64"], capture_output=True, text=True)
        self.assertIn("unknown platform", r.stderr)

    def test_a_mac_x64_index_is_accepted_and_a_linux_one_is_not(self):
        parts = self.tmp / "parts"
        for name in ("overlay/part.tar.zst", "out/part.tar.zst", "listing/listing.zst"):
            write(parts / name, "x")
        args = ["--run", "5-1", "--commit", "c", "--complete", "true", "--base-sha", "0" * 64, "--base-count", "0",
                "--base-new", "0", "--parts", parts]
        ok = run(CI / "snapshot_index.py", "index", "--prefix", "engine-mac-x64-158.0-ab-27", *args)
        self.assertEqual(json.loads(ok.stdout)["prefix"], "engine-mac-x64-158.0-ab-27")
        bad = run(CI / "snapshot_index.py", "index", "--prefix", "engine-linux-arm64-158.0-ab-27", *args, check=False)
        self.assertNotEqual(bad.returncode, 0)

    def test_a_mac_build_that_relinks_nothing_still_dates_the_framework_and_a_failed_one_never_does(self):
        repo, _ = self.fake_repo()
        env = {k: v for k, v in os.environ.items() if not k.startswith("AC_")}
        for platform, out in (("mac-arm64", "Release_GN_arm64"), ("mac-x64", "Release_GN_x64")):
            for code in (0, 1):
                write(repo / "scripts/agent/engine-build", f"#!/bin/sh\nexit {code}\n", 0o755)
                root = self.fake_root(f"dated-{platform}-{code}")
                src = root / "chromium_git/chromium/src"
                binary = write(src / "out" / out / "Chromium Framework.framework/Versions/A/Chromium Framework", "binary")
                (binary.parent.parent / "Current").symlink_to("A")
                source = write(src / "chrome/browser/ardia/BUILD.gn", "changed for Linux")
                os.utime(binary, (1000, 1000))
                os.utime(source, (2000, 2000))
                result = subprocess.run([str(repo / "scripts/engine/ci/tree.sh"), "build", "--platform", platform, "--root", str(root),
                                         "--budget-minutes", "1"], capture_output=True, text=True, env=env)
                self.assertEqual(result.returncode, code, result.stdout + result.stderr)
                self.assertEqual(binary.stat().st_mtime > source.stat().st_mtime, code == 0, (platform, code))

    def test_win_seed_and_build_prune_staging_and_mac_build_avoids_duplicate_gn_gen(self):
        repo, log = self.fake_repo()
        logger = f'#!/bin/sh\necho "$(basename "$0") $*" >> {log}\n'
        for rel in ("scripts/agent/engine-build", "scripts/windows/engine/05-build.sh", "engine/engine-key.sh"):
            write(repo / rel, logger, 0o755)
        write(repo / "scripts/windows/engine/06-package.sh", f"""#!/bin/sh
echo "06-package.sh $*" >> {log}
mkdir -p "$AC_CHROMIUM_BUILD/package/$WIN_CPU" "$PACKAGE_DIR"
echo work > "$AC_CHROMIUM_BUILD/package/$WIN_CPU/tmp.txt"
echo zip > "$PACKAGE_DIR/ardia-chromium-win-$WIN_CPU.zip"
echo sha > "$PACKAGE_DIR/SHA256SUMS"
""", 0o755)

        root_resumed = self.fake_root("win-resumed")
        write(root_resumed / ".ardia-ci-seed/sync", "")
        write(root_resumed / ".ardia-ci-seed/helium", "")
        write(root_resumed / ".ardia-ci-seed/series", "")
        write(root_resumed / "win-toolchain/env.sh", "export KEEP=1\n")
        for dead in ("cache/x", "msvc/x", "zips/x.zip", "dbgeng/x", "msvc-wine/x", "package.log"):
            write(root_resumed / "win-toolchain" / dead, "dead")
        log.write_text("")
        res = self.seed(repo, "win-x64", root_resumed)
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        calls = [line.split()[0] for line in log.read_text().splitlines()]
        self.assertNotIn("toolchain.sh", calls)
        self.assertTrue((root_resumed / "win-toolchain/env.sh").is_file())
        for dead in ("cache", "msvc", "zips", "dbgeng", "msvc-wine", "package.log"):
            self.assertFalse((root_resumed / "win-toolchain" / dead).exists(), dead)

        write(root_resumed / "win-toolchain/cache/stale", "dead")
        write(root_resumed / "package/x64/stale.zip", "stale")
        env = {k: v for k, v in os.environ.items() if not k.startswith("AC_")}
        env["PATH"] = f"{self.tmp / 'bin'}:{env['PATH']}"
        env["RUNNER_TEMP"] = str(self.tmp / "runner-temp")
        (self.tmp / "runner-temp").mkdir(exist_ok=True)
        log.write_text("")
        build_win = subprocess.run([str(repo / "scripts/engine/ci/tree.sh"), "build", "--platform", "win-x64",
                                    "--root", str(root_resumed), "--budget-minutes", "10"],
                                   capture_output=True, text=True, env=env)
        self.assertEqual(build_win.returncode, 0, build_win.stdout + build_win.stderr)
        self.assertTrue((root_resumed / "win-toolchain/env.sh").is_file())
        self.assertFalse((root_resumed / "win-toolchain/cache").exists())
        self.assertFalse((root_resumed / "package").exists())

        dest = self.tmp / "pkg-dest"
        pkg = subprocess.run([str(repo / "scripts/engine/ci/tree.sh"), "package", "--platform", "win-x64",
                              "--root", str(root_resumed), "--dest", str(dest)],
                             capture_output=True, text=True, env=env)
        self.assertEqual(pkg.returncode, 0, pkg.stdout + pkg.stderr)
        self.assertFalse((root_resumed / "package").exists())
        self.assertFalse((root_resumed / "package").is_symlink())
        self.assertTrue((dest / "ardia-chromium-win-x64.zip").is_file())

        mac_root = self.fake_root("mac-build")
        log.write_text("")
        build_mac = subprocess.run([str(repo / "scripts/engine/ci/tree.sh"), "build", "--platform", "mac-arm64",
                                    "--root", str(mac_root), "--budget-minutes", "10"],
                                   capture_output=True, text=True, env=env)
        self.assertEqual(build_mac.returncode, 0, build_mac.stdout + build_mac.stderr)
        mac_lines = log.read_text().splitlines()
        self.assertFalse(any(line.startswith("02-gn-args.sh") for line in mac_lines), mac_lines)
        self.assertTrue(any(line.startswith("engine-build ") and "--synced" in line and "--write-args" in line for line in mac_lines), mac_lines)


class MacPublisherCpuTest(Scratch):
    def test_the_cpu_is_checked_before_anything_is_packed(self):
        repo = CI.parents[2]
        bad = subprocess.run([str(repo / "scripts/publish-engine.sh"), "--cpu", "riscv64", "--dry-run", "--out", self.tmp / "o"],
                             capture_output=True, text=True)
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn("--cpu takes arm64 or x64", bad.stderr)
        missing = subprocess.run([str(repo / "scripts/publish-engine.sh"), "--cpu", "x64", "--dry-run", "--out", self.tmp / "o",
                                  self.tmp / "none.framework"], capture_output=True, text=True)
        self.assertIn(f"no Chromium Framework at {self.tmp / 'none.framework'}", missing.stderr)
        self.assertFalse((self.tmp / "o").exists())
        symbols = subprocess.run([str(repo / "scripts/lib/engine-symbols-published.sh"), "--cpu", "riscv64", "engine-x", "f"],
                                 capture_output=True, text=True)
        self.assertNotEqual(symbols.returncode, 0)
        self.assertIn("--cpu takes arm64 or x64", symbols.stderr)

    def test_xz_preset_for_publish_dry_run_and_override(self):
        source = (CI.parents[2] / "scripts/publish-engine.sh").read_text()
        options = source[source.index("die() {"):source.index('case "$cpu" in')]
        pack = next(line for line in source.splitlines() if " | xz " in line)
        script = options + 'tar() { :; }\nxz() { echo "$*"; }\n' + pack
        archive = self.tmp / "archive"
        for args, override, preset in (([], "", 6), (["--dry-run"], "", 1), (["--dry-run"], "4", 4), ([], "0", 0)):
            env = dict(os.environ, archive=str(archive), work=str(self.tmp), ARDIA_ENGINE_XZ_LEVEL=override)
            subprocess.run(["bash", "-ec", script, "publish", *args], env=env, check=True)
            self.assertEqual(archive.read_text().strip(), f"-T0 -{preset}")
        env["ARDIA_ENGINE_XZ_LEVEL"] = "10"
        bad = subprocess.run(["bash", "-ec", script], env=env, capture_output=True)
        self.assertNotEqual(bad.returncode, 0)


class EngineTagTest(Scratch):
    GIT_ENV = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "T", "GIT_AUTHOR_EMAIL": "t@example.com",
               "GIT_COMMITTER_NAME": "T", "GIT_COMMITTER_EMAIL": "t@example.com"}

    def git(self, *args):
        return subprocess.run(["git", "-C", self.tmp / "repo", *args], capture_output=True, text=True, check=True,
                              env=dict(os.environ, **self.GIT_ENV)).stdout.strip()

    def commit(self, key):
        write(self.tmp / "repo/key.txt", key)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", key)
        return self.git("rev-parse", "HEAD")

    def setUp(self):
        super().setUp()
        repo = CI.parents[2]
        write(self.tmp / "repo/scripts/lib/releases.sh", (repo / "scripts/lib/releases.sh").read_text())
        write(self.tmp / "repo/engine/engine-key.sh", '#!/bin/bash\n[ "$1 $2" = "--platform macos" ] || exit 2\n'
              'git -C "$(dirname "$0")/.." show "$3:key.txt"\n', 0o755)
        subprocess.run(["git", "init", "-q", "-b", "main", self.tmp / "repo"], check=True, env=dict(os.environ, **self.GIT_ENV))
        self.old = self.commit("a" * 40)
        self.new = self.commit("b" * 40)

    def check(self, tagged, key="b" * 40, gh_exit=0):
        write(self.tmp / "bin/gh", f"#!/bin/bash\n[ \"$*\" = 'api repos/o/r/commits/refs/tags/engine-x --jq .sha' ] || exit 9\n"
              f"echo {tagged}\nexit {gh_exit}\n", 0o755)
        script = f'. "{self.tmp}/repo/scripts/lib/releases.sh"\nengine_tag_has_key "{self.tmp}/repo" o/r engine-x macos {key}\n'
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True,
                              env=dict(os.environ, PATH=f"{self.tmp / 'bin'}:{os.environ['PATH']}", **self.GIT_ENV))

    def test_shallow_tables_fetch_the_windows_tag_commit(self):
        repo = self.tmp / "repo"
        for name in ("commit-tables.sh", "windows_pin.py"):
            shutil.copy(CI / name, write(repo / "scripts/engine/ci" / name, ""))
        write(repo / "engine/engine-key.sh", '#!/bin/sh\ngit -C "$(dirname "$0")/.." show "${3:-HEAD}:key.txt"\n', 0o755)
        write(repo / "scripts/windows/engine/helium-pins.ini", "[chromium]\nversion = 123.0.0.1\n")
        write(repo / "scripts/windows/engine/prebuilt.json", '{"key":""}')
        key, sha = "b" * 40, "c" * 64
        tagged = self.commit(key)
        write(repo / "other", "main moved")
        self.commit(key)
        clone = self.tmp / "tables"
        subprocess.run(["git", "clone", "-q", "--depth=1", repo.as_uri(), clone], check=True)
        assets = [{"name": f"ardia-chromium-win-{cpu}.zip{suffix}", "state": "uploaded", "size": 1, "digest": "sha256:" + sha}
                  for cpu in ("arm64", "x64") for suffix in ("", ".sha256", ".published.json")]
        write(self.tmp / "release", json.dumps({"prerelease": True, "draft": False, "assets": assets}))
        write(self.tmp / "bin/gh", f"""#!/bin/bash
case "$1 $2" in
  'api repos/o/r/releases/'*) cat "{self.tmp}/release" ;;
  'api repos/o/r/commits/'*) echo {tagged} ;;
  'release download') echo '{{"sha256":"{sha}"}}' >"$9" ;;
  'issue create'|'pr create') echo https://example.org/1 ;;
  *) exit 9 ;;
esac
""", 0o755)
        rows = [{"row-win-arm64": f"{key}\twindows-engine-{key[:12]}\t{sha}"}]
        env = dict(os.environ, **self.GIT_ENV, PATH=f"{self.tmp}/bin:{os.environ['PATH']}",
                   GITHUB_REPOSITORY="o/r", GH_TOKEN="fixture")
        result = subprocess.run([clone / "scripts/engine/ci/commit-tables.sh", "--run", "1", "--rows-json", json.dumps(rows)],
                                env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("prebuilt.json waits", result.stdout)
        pin = json.loads(self.git("show", "engine-tables/1:scripts/windows/engine/prebuilt.json"))
        self.assertEqual(pin["source"], tagged)

    def test_the_tag_must_point_at_a_commit_of_the_engine_key(self):
        self.assertEqual(self.check(self.new).returncode, 0)
        wrong = self.check(self.old)
        self.assertNotEqual(wrong.returncode, 0)
        self.assertIn(f"engine-x points at {self.old[:12]}, whose macos engine key isn't bbbbbbbbbbbb: refusing to upload into it", wrong.stderr)
        unknown = self.check("d" * 40)
        self.assertNotEqual(unknown.returncode, 0)
        self.assertIn("isn't a commit on main", unknown.stderr)
        for tagged, gh_exit in (("", 0), (self.new, 1), ("not-a-sha", 0)):
            unread = self.check(tagged, gh_exit=gh_exit)
            self.assertNotEqual(unread.returncode, 0, (tagged, gh_exit))
            self.assertIn("couldn't read the commit engine-x points at", unread.stderr)

    def test_every_engine_publisher_tags_its_build_commit_and_checks_a_tag_it_did_not_create(self):
        repo = CI.parents[2]
        mac = (repo / "scripts/publish-engine.sh").read_text()
        self.assertIn('gh release create "$tag" -R "$REPO" --prerelease --latest=false --target "$commit"', mac)
        self.assertIn('engine_tag_has_key "$root" "$REPO" "$tag" macos "$tree"', mac)
        self.assertLess(mac.index("engine_tag_has_key"), mac.index("gh release upload"))
        ci = (CI / "publish.sh").read_text()
        self.assertIn('engine_tag_has_key "$repo" "$gh_repo" "$1" "$plat" "$2"', ci)
        self.assertLess(ci.index('tag_has_key "$tag" "$key"'), ci.index('echo "row-$platform='))
        self.assertEqual(ci.count("gh release create"), ci.count("--target \"$(git -C \"$repo\" rev-parse HEAD)\""))
        linux = (repo / "scripts/linux/publish_engine.py").read_text()
        self.assertIn("'--target', source_commit", linux)
        self.assertLess(linux.index("check_tag(repo, tag, key, source_commit)"), linux.index("gh('release', 'upload'"))

    def test_rerun_publish_refuses_an_existing_release_whose_tag_has_another_key(self):
        write(self.tmp / "repo/engine/engine-key.sh", '#!/bin/bash\n'
              'rev=${3:-HEAD}\ngit -C "$(dirname "$0")/.." show "$rev:key.txt"\n', 0o755)
        source = (CI / "publish.sh").read_text()
        functions = source[source.index("release_json() {"):source.index("mark_published() {")]
        key = "b" * 40
        k = key[:12]
        digest = "c" * 64
        cases = (
            ("mac-x64", "macos", f"ArdiaCore-{k}-mac-x64.tar.xz", f"ArdiaCore-{k}-mac-x64.tar.xz.sha256"),
            ("linux-arm64", "linux", f"ArdiaCore-{k}-linux-arm64.tar.xz", f"ArdiaCore-{k}-linux-arm64.tar.xz.sha256"),
        )
        for platform, expected_plat, asset, companion in cases:
            names = [asset, companion, f"{asset}.published.json"]
            release = json.dumps({"prerelease": True, "draft": False, "assets": [{"name": n, "state": "uploaded", "size": 10, "digest": f"sha256:{digest}"} for n in names]})
            reply = self.tmp / f"reply-{platform}"
            reply.write_text(f"HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n{release}")
            marker = self.tmp / f"marker-{platform}"
            marker.write_text(json.dumps({"sha256": digest}))
            for tagged, want_ok in ((self.old, False), (self.new, True)):
                write(self.tmp / "bin/gh", "#!/bin/bash\n"
                      f"case \"$1 $2\" in\n  'api -i') cat {reply} ;;\n  'api repos/o/r/commits/refs/tags/engine-{k}') echo {tagged} ;;\n"
                      f"  'release download') cat {marker} ;;\n  *) exit 9 ;;\nesac\n", 0o755)
                script = (f'set -euo pipefail\nsleep() {{ :; }}\n. "{self.tmp}/repo/scripts/lib/releases.sh"\n' + functions +
                          f'published_row "{key}" "engine-{k}" "{asset}" "{companion}" || true\necho fell-through\n')
                r = subprocess.run(["bash", "-c", script], capture_output=True, text=True,
                                   env=dict(os.environ, PATH=f"{self.tmp / 'bin'}:{os.environ['PATH']}",
                                            repo=str(self.tmp / "repo"), gh_repo="o/r", platform=platform,
                                            dest=str(self.tmp), **self.GIT_ENV))
                if want_ok:
                    self.assertEqual(r.returncode, 0, (platform, r.stderr))
                    self.assertIn(f"row-{platform}={key}\tengine-{k}\t{digest}", r.stdout)
                    self.assertNotIn("fell-through", r.stdout)
                else:
                    self.assertNotEqual(r.returncode, 0, (platform, r.stdout))
                    self.assertNotIn(f"row-{platform}=", r.stdout)
                    self.assertNotIn("fell-through", r.stdout)
                    self.assertIn(f"whose {expected_plat} engine key isn't {k}: refusing to upload into it", r.stderr)


class SeriesOverlayTest(Scratch):
    def checkout(self, name, files):
        root = self.tmp / name
        for rel, text in files.items():
            write(root / "engine/patches" / rel, text)
        return root

    def test_only_the_series_and_patch_files_come_from_the_pull_request(self):
        import series_overlay
        main = self.checkout("main", {"series": "chromium a.patch\n", "a.patch": "a\n", "series.py": "main\n",
                                      "build/03-helium.py": "step3\n"})
        pr = self.checkout("pr", {"series": "chromium a.patch\nchromium b.patch\n", "a.patch": "a\n", "b.patch": "b\n",
                                  "series.py": "evil\n", "build/03-helium.py": "step3\n", "build/04-series.sh": "evil\n",
                                  "notes.txt": "x\n"})
        self.assertEqual(series_overlay.overlay(pr, main), ["series", "b.patch"])
        self.assertEqual((main / "engine/patches/b.patch").read_text(), "b\n")
        self.assertEqual((main / "engine/patches/series.py").read_text(), "main\n")
        self.assertFalse((main / "engine/patches/build/04-series.sh").exists())
        self.assertFalse((main / "engine/patches/notes.txt").exists())

    def test_a_symlinked_patch_or_a_changed_step3_input_is_refused(self):
        import series_base
        import series_overlay
        main = self.checkout("main", {"series": "", "build/03-helium.py": "step3\n"})
        linked = self.checkout("linked", {"series": "", "build/03-helium.py": "step3\n"})
        os.symlink("/etc/hosts", linked / "engine/patches/x.patch")
        with self.assertRaises(series_base.Problem):
            series_overlay.overlay(linked, main)
        moved = self.checkout("moved", {"series": "", "build/03-helium.py": "changed\n"})
        with self.assertRaises(series_base.Problem) as caught:
            series_overlay.overlay(moved, main)
        self.assertIn("03-helium.py", str(caught.exception))
        self.assertFalse((main / "engine/patches/x.patch").exists())


class AuditSamplingTest(unittest.TestCase):
    def test_audit_uses_exact_event_counts_instead_of_recent_page_event_shares(self):
        import importlib.util
        from unittest import mock

        audit_path = CI.parents[2] / ".agents/skills/optimize-ci/scripts/audit.py"
        spec = importlib.util.spec_from_file_location("ci_audit_test", audit_path)
        audit = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(audit)

        def fake_gh_api(path):
            if path.endswith("/actions/cache/usage"):
                return {"active_caches_size_in_bytes": 0, "active_caches_count": 0}
            if "per_page=1&created=" in path:
                if "/workflows/engine-ci.yml/" not in path:
                    return {"total_count": 0}
                if "&event=pull_request" in path:
                    return {"total_count": 50}
                if "&event=push&branch=main" in path:
                    return {"total_count": 1}
                return {"total_count": 51}
            if "/workflows/engine-ci.yml/runs?" in path:
                if "&event=pull_request" in path:
                    return {"workflow_runs": [{"id": 101, "status": "completed", "event": "pull_request", "head_branch": "pr-1", "conclusion": "success"}]}
                if "&event=push&branch=main" in path:
                    return {"workflow_runs": [{"id": 202, "status": "completed", "event": "push", "head_branch": "main", "conclusion": "success"}]}
                return {"workflow_runs": []}
            if "/actions/runs/101/jobs" in path:
                return {"total_count": 1, "jobs": [{"name": "pr-tree", "conclusion": "success", "labels": ["blacksmith-32vcpu-ubuntu-2404"], "started_at": "2026-12-20T00:00:00Z", "completed_at": "2026-12-20T00:01:00Z"}]}
            if "/actions/runs/202/jobs" in path:
                return {"total_count": 1, "jobs": [{"name": "main-tree", "conclusion": "success", "labels": ["blacksmith-32vcpu-ubuntu-2404"], "started_at": "2026-12-20T00:00:00Z", "completed_at": "2026-12-20T00:10:00Z"}]}
            return {"workflow_runs": []}

        buf = io.StringIO()
        with mock.patch.object(audit, "gh_api", side_effect=fake_gh_api), \
                mock.patch("sys.stdout", buf):
            audit.run_audit(days=7, sample_pr=10, sample_main=10, exclude_prefix="", as_json=True)
        payload = json.loads(buf.getvalue())
        engine = payload["workflows"]["engine-ci.yml"]
        expected_pr = round(50 * 0.064 * 30.0, 2)
        expected_main = round(1 * (10 * 0.064) * 30.0, 2)
        self.assertEqual(engine["pr_monthly_usd"], expected_pr)
        self.assertEqual(engine["main_monthly_usd"], expected_main)
        self.assertEqual(engine["monthly_usd"], round(expected_pr + expected_main, 2))


if __name__ == "__main__":
    unittest.main()