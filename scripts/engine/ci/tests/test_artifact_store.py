import email.message
import errno
import http.client
import http.server
import io
import json
import os
import pathlib
import shutil
import socket
import struct
import sys
import tempfile
import threading
import unittest
from unittest import mock
import urllib.error
import urllib.parse
import zipfile
import zlib

CI = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(CI))

import artifact_store  # noqa: E402
import snapshot_index  # noqa: E402


def http_error(code, headers=None, url="https://blob.example/part.zip", body=b""):
    message = email.message.Message()
    for key, value in (headers or {}).items():
        message[key] = value
    return urllib.error.HTTPError(url, code, f"HTTP {code}", message, io.BytesIO(body))


class FakeResponse:
    def __init__(self, chunks, status=206, headers=None, error=None):
        self.chunks = list(chunks)
        self.status = status
        self.headers = headers or {}
        self.error = error
        self.closed = False

    def __enter__(self):
        return self

    def __exit__(self, *args):
        self.closed = True
        return False

    def read(self, amt=-1):
        if self.chunks:
            return self.chunks.pop(0)
        if self.error is not None:
            err = self.error
            self.error = None
            raise err
        return b""

    def close(self):
        self.closed = True


class ArtifactStoreTestBase(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="artifact-store-test-"))
        self.sleeps = []
        self.uniform = lambda lo, hi: hi
        self.stderr_patch = mock.patch("sys.stderr", new_callable=io.StringIO)
        self.stderr_patch.start()
        self.addCleanup(self.stderr_patch.stop)
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def signed_url(self, locations):
        it = iter(locations)
        calls = []

        def fake_redirect(artifact):
            calls.append(artifact["name"])
            return next(it)

        patcher = mock.patch.object(artifact_store, "redirect_location", side_effect=fake_redirect)
        patcher.start()
        self.addCleanup(patcher.stop)
        return artifact_store.SignedUrl({"id": 42, "name": "out-part"}), calls


class FetchRangeRetryTest(ArtifactStoreTestBase):
    def test_recovers_from_repeated_connection_resets_with_backoff_and_url_refresh(self):
        payload = b"A" * 1024
        url, redirects = self.signed_url(["https://blob.example/v1", "https://blob.example/v2"])
        seen_urls = []
        outcomes = [
            ConnectionResetError(errno.ECONNRESET, "Connection reset by peer"),
            ConnectionResetError(errno.ECONNRESET, "Connection reset by peer"),
            ConnectionResetError(errno.ECONNRESET, "Connection reset by peer"),
            FakeResponse([payload], status=206, headers={"Content-Range": "bytes 0-1023/1024"}),
        ]

        def fake_urlopen(request, timeout=None):
            seen_urls.append(request.full_url)
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        out_path = self.tmp / "part.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(len(payload))
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                artifact_store.fetch_range(url, handle.fileno(), 0, len(payload) - 1,
                                           sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(self.sleeps, [0.5, 1.0, 2.0])
        self.assertEqual(len(redirects), 2)
        self.assertEqual(seen_urls, [
            "https://blob.example/v1",
            "https://blob.example/v1",
            "https://blob.example/v2",
            "https://blob.example/v2",
        ])

    def test_single_transient_reset_does_not_refresh_signed_url(self):
        payload = b"B" * 512
        url, redirects = self.signed_url(["https://blob.example/v1", "https://blob.example/v2"])
        outcomes = [
            ConnectionResetError(errno.ECONNRESET, "Connection reset by peer"),
            FakeResponse([payload], status=206, headers={"Content-Range": "bytes 0-511/512"}),
        ]

        def fake_urlopen(request, timeout=None):
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        out_path = self.tmp / "single.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(len(payload))
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                artifact_store.fetch_range(url, handle.fileno(), 0, len(payload) - 1,
                                           sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(self.sleeps, [0.5])
        self.assertEqual(len(redirects), 1)

    def test_recovers_from_http_exceptions_and_resumes_from_partial_offset(self):
        payload = bytes(range(256)) * 4
        url, redirects = self.signed_url(["https://blob.example/v1", "https://blob.example/v2"])
        seen_ranges = []
        outcomes = [
            http.client.RemoteDisconnected("Remote end closed connection without response"),
            FakeResponse([payload[:300]], status=206, headers={"Content-Range": "bytes 0-1023/1024"},
                         error=http.client.IncompleteRead(b"", 724)),
            FakeResponse([payload[300:700]], status=206, headers={"Content-Range": "bytes 300-1023/1024"}),
            FakeResponse([payload[700:]], status=206, headers={"Content-Range": "bytes 700-1023/1024"}),
        ]

        def fake_urlopen(request, timeout=None):
            seen_ranges.append(request.get_header("Range"))
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        out_path = self.tmp / "resume.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(len(payload))
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                artifact_store.fetch_range(url, handle.fileno(), 0, len(payload) - 1,
                                           sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(seen_ranges, ["bytes=0-1023", "bytes=0-1023", "bytes=300-1023", "bytes=700-1023"])
        self.assertEqual(self.sleeps, [0.5, 1.0, 2.0])
        self.assertEqual(len(redirects), 2)

    def test_retries_5xx_408_429_and_401_403_with_retry_after_and_url_refresh(self):
        payload = b"C" * 256
        url, redirects = self.signed_url([
            "https://blob.example/v1",
            "https://blob.example/v2",
            "https://blob.example/v3",
        ])
        outcomes = [
            http_error(503),
            http_error(429, headers={"Retry-After": "7"}),
            http_error(408),
            http_error(401),
            FakeResponse([payload], status=206, headers={"Content-Range": "bytes 0-255/256"}),
        ]

        def fake_urlopen(request, timeout=None):
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        out_path = self.tmp / "http.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(len(payload))
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                artifact_store.fetch_range(url, handle.fileno(), 0, len(payload) - 1,
                                           sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(self.sleeps, [0.5, 7.0, 2.0, 4.0])
        self.assertEqual(len(redirects), 3)

    def test_403_immediately_refreshes_signed_url(self):
        payload = b"F" * 128
        url, redirects = self.signed_url(["https://blob.example/v1", "https://blob.example/v2"])
        seen_urls = []
        outcomes = [
            http_error(403),
            FakeResponse([payload], status=206, headers={"Content-Range": "bytes 0-127/128"}),
        ]

        def fake_urlopen(request, timeout=None):
            seen_urls.append(request.full_url)
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        out_path = self.tmp / "auth.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(len(payload))
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                artifact_store.fetch_range(url, handle.fileno(), 0, len(payload) - 1,
                                           sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(seen_urls, ["https://blob.example/v1", "https://blob.example/v2"])
        self.assertEqual(self.sleeps, [0.5])
        self.assertEqual(len(redirects), 2)

    def test_retry_after_is_capped_at_backoff_cap(self):
        payload = b"D" * 64
        url, _ = self.signed_url(["https://blob.example/v1"])
        outcomes = [
            http_error(429, headers={"Retry-After": "9999"}),
            FakeResponse([payload], status=206, headers={"Content-Range": "bytes 0-63/64"}),
        ]

        def fake_urlopen(request, timeout=None):
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        out_path = self.tmp / "cap.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(len(payload))
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                artifact_store.fetch_range(url, handle.fileno(), 0, len(payload) - 1,
                                           sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(self.sleeps, [artifact_store.BACKOFF_CAP])

    def test_non_retryable_4xx_fails_fast_without_sleep(self):
        for code in (400, 404, 410, 416):
            with self.subTest(code=code):
                self.sleeps.clear()
                url, redirects = self.signed_url(["https://blob.example/v1", "https://blob.example/v2"])
                attempts = []

                def fake_urlopen(request, timeout=None):
                    attempts.append(request.full_url)
                    raise http_error(code)

                out_path = self.tmp / f"fail-{code}.zip"
                with open(out_path, "w+b") as handle:
                    handle.truncate(64)
                    with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                        with self.assertRaises(urllib.error.HTTPError) as ctx:
                            artifact_store.fetch_range(url, handle.fileno(), 0, 63,
                                                       sleep=self.sleeps.append, uniform=self.uniform)

                self.assertEqual(ctx.exception.code, code)
                self.assertEqual(len(attempts), 1)
                self.assertEqual(self.sleeps, [])
                self.assertEqual(len(redirects), 1)

    def test_local_disk_full_fails_fast_without_sleep(self):
        url, _ = self.signed_url(["https://blob.example/v1"])
        out_path = self.tmp / "diskfull.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(64)
            with mock.patch.object(artifact_store.urllib.request, "urlopen",
                                   return_value=FakeResponse([b"x" * 64], status=206)):
                with mock.patch.object(artifact_store.os, "pwrite",
                                       side_effect=OSError(errno.ENOSPC, "No space left on device")):
                    with self.assertRaises(OSError) as ctx:
                        artifact_store.fetch_range(url, handle.fileno(), 0, 63,
                                                   sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(ctx.exception.errno, errno.ENOSPC)
        self.assertEqual(self.sleeps, [])

    def test_unexpected_200_response_retries_without_corrupting_file(self):
        payload = b"E" * 128
        url, _ = self.signed_url(["https://blob.example/v1"])
        outcomes = [
            FakeResponse([b"Z" * 128], status=200, headers={}),
            FakeResponse([payload], status=206, headers={"Content-Range": "bytes 0-127/128"}),
        ]

        out_path = self.tmp / "status200.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(len(payload))
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=outcomes):
                artifact_store.fetch_range(url, handle.fileno(), 0, len(payload) - 1,
                                           sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(self.sleeps, [0.5])

    def test_exhausted_retries_raise_after_bounded_exponential_backoff(self):
        url, redirects = self.signed_url([f"https://blob.example/v{i}" for i in range(10)])

        def always_reset(request, timeout=None):
            raise ConnectionResetError(errno.ECONNRESET, "Connection reset by peer")

        out_path = self.tmp / "exhausted.zip"
        with open(out_path, "w+b") as handle:
            handle.truncate(64)
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=always_reset):
                with self.assertRaises(ConnectionResetError):
                    artifact_store.fetch_range(url, handle.fileno(), 0, 63,
                                               sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(self.sleeps, [0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 30.0])
        self.assertEqual(len(redirects), 4)


class SiblingHelpersRetryTest(ArtifactStoreTestBase):
    def test_blob_size_retries_transient_resets_and_refreshes_url(self):
        url, redirects = self.signed_url(["https://blob.example/v1", "https://blob.example/v2"])
        outcomes = [
            ConnectionResetError(errno.ECONNRESET, "reset"),
            http.client.RemoteDisconnected("closed"),
            http_error(503),
            FakeResponse([b"x"], status=206, headers={"Content-Range": "bytes 0-0/4096"}),
        ]

        def fake_urlopen(request, timeout=None):
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
            size = artifact_store.blob_size(url, sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(size, 4096)
        self.assertEqual(self.sleeps, [0.5, 1.0, 2.0])
        self.assertEqual(len(redirects), 2)

    def test_blob_size_fails_fast_on_404(self):
        url, _ = self.signed_url(["https://blob.example/v1"])
        with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=http_error(404)):
            with self.assertRaises(urllib.error.HTTPError) as ctx:
                artifact_store.blob_size(url, sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(ctx.exception.code, 404)
        self.assertEqual(self.sleeps, [])

    def test_ranged_download_unranged_fallback_retries_and_truncates_partial_output(self):
        payload = b"FALLBACK-CONTENT-" * 64
        url, redirects = self.signed_url(["https://blob.example/v1", "https://blob.example/v2"])
        outcomes = [
            FakeResponse([b"0"], status=200, headers={}),
            FakeResponse([b"GARBAGE"], status=200, headers={"Content-Length": str(len(payload))},
                         error=ConnectionResetError(errno.ECONNRESET, "reset")),
            FakeResponse([b"SHORT"], status=200, headers={"Content-Length": str(len(payload))}),
            http_error(502),
            FakeResponse([payload], status=200, headers={"Content-Length": str(len(payload))}),
        ]

        def fake_urlopen(request, timeout=None):
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        out_path = self.tmp / "unranged.zip"
        with open(out_path, "w+b") as handle:
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                artifact_store.ranged_download(url, handle, sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), payload)
        self.assertEqual(self.sleeps, [0.5, 1.0, 2.0])
        self.assertEqual(len(redirects), 2)

    def test_download_unranged_fails_fast_on_404(self):
        url, _ = self.signed_url(["https://blob.example/v1"])
        out_path = self.tmp / "unranged-404.zip"
        with open(out_path, "w+b") as handle:
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=http_error(404)):
                with self.assertRaises(urllib.error.HTTPError) as ctx:
                    artifact_store.download_unranged(url, handle, sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(ctx.exception.code, 404)
        self.assertEqual(self.sleeps, [])

    def test_redirect_location_retries_transient_errors_and_fails_fast_on_403(self):
        outcomes = [
            ConnectionResetError(errno.ECONNRESET, "reset"),
            http.client.RemoteDisconnected("closed"),
            http_error(502),
            http_error(403, headers={"Retry-After": "6"}),
            http_error(302, headers={"Location": "https://blob.example/signed"}),
        ]

        class FakeOpener:
            def open(self, request, timeout=None):
                outcome = outcomes.pop(0)
                raise outcome

        with mock.patch.dict(os.environ, {"GH_TOKEN": "test-token"}):
            with mock.patch.object(artifact_store.urllib.request, "build_opener", return_value=FakeOpener()):
                location = artifact_store.redirect_location({"id": 7, "name": "out"},
                                                            sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(location, "https://blob.example/signed")
        self.assertEqual(self.sleeps, [0.5, 1.0, 2.0, 6.0])

        self.sleeps.clear()

        class ForbiddenOpener:
            def open(self, request, timeout=None):
                raise http_error(403)

        with mock.patch.dict(os.environ, {"GH_TOKEN": "test-token"}):
            with mock.patch.object(artifact_store.urllib.request, "build_opener", return_value=ForbiddenOpener()):
                with self.assertRaises(urllib.error.HTTPError) as ctx:
                    artifact_store.redirect_location({"id": 7, "name": "out"},
                                                     sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(ctx.exception.code, 403)
        self.assertEqual(self.sleeps, [])

    def test_api_retries_resets_http_exceptions_and_429_and_fails_fast_on_404(self):
        body = json.dumps({"ok": True}).encode()
        outcomes = [
            ConnectionResetError(errno.ECONNRESET, "reset"),
            http.client.IncompleteRead(b"{", 10),
            http_error(429, headers={"Retry-After": "3"}),
            FakeResponse([body], status=200),
        ]

        def fake_urlopen(request, timeout=None):
            outcome = outcomes.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome

        with mock.patch.dict(os.environ, {"GH_TOKEN": "test-token"}):
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=fake_urlopen):
                result = artifact_store.api("/repos/o/r/actions/runs/1",
                                            sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(result, {"ok": True})
        self.assertEqual(self.sleeps, [0.5, 1.0, 3.0])

        self.sleeps.clear()
        with mock.patch.dict(os.environ, {"GH_TOKEN": "test-token"}):
            with mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=http_error(404)):
                with self.assertRaises(urllib.error.HTTPError) as ctx:
                    artifact_store.api("/repos/o/r/actions/runs/1",
                                       sleep=self.sleeps.append, uniform=self.uniform)

        self.assertEqual(ctx.exception.code, 404)
        self.assertEqual(self.sleeps, [])


class GitHubApiTest(ArtifactStoreTestBase):
    PATH = "/repos/o/r/actions/runs/1"

    def request(self, *outcomes):
        with mock.patch.dict(os.environ, {"GH_TOKEN": "test-token"}), \
                mock.patch.object(artifact_store.urllib.request, "urlopen", side_effect=outcomes) as urlopen:
            self.urlopen = urlopen
            return artifact_store.api(self.PATH, sleep=self.sleeps.append, uniform=self.uniform)

    def test_api_identifies_engine_ci(self):
        self.request(io.BytesIO(b"{}"))
        request = self.urlopen.call_args.args[0]
        self.assertEqual(request.get_header("User-agent"), f"ardia-engine-ci ({artifact_store.REPO})")

    def test_api_waits_for_primary_limit_reset_with_a_cap(self):
        for reset, delay in (("1012", 12), ("9000", artifact_store.BACKOFF_CAP), ("invalid", 0.5)):
            with self.subTest(reset=reset), mock.patch.object(artifact_store, "NOW", return_value=1000, create=True):
                self.sleeps.clear()
                error = http_error(403, {"X-RateLimit-Remaining": "0", "X-RateLimit-Reset": reset})
                self.assertEqual(self.request(error, io.BytesIO(b'{"id":1}')), {"id": 1})
                self.assertEqual(self.sleeps, [delay])
                self.assertTrue(error.closed)

    def test_api_retries_secondary_limits_by_header_or_body(self):
        for headers, body, delay in (({"Retry-After": "4"}, b"", 4),
                                     ({}, b'{"message":"Secondary RATE LIMIT"}', 0.5)):
            with self.subTest(headers=headers):
                self.sleeps.clear()
                self.assertEqual(self.request(http_error(403, headers, body=body), io.BytesIO(b"{}")), {})
                self.assertEqual(self.sleeps, [delay])

    def test_exhausted_body_only_limit_is_recoverable_after_close(self):
        errors = [http_error(403, url=artifact_store.API + self.PATH, body=b"API rate limit exceeded")
                  for _ in range(artifact_store.API_ATTEMPTS)]
        with self.assertRaises(urllib.error.HTTPError) as ctx:
            self.request(*errors)
        self.assertIs(ctx.exception, errors[-1])
        self.assertTrue(ctx.exception.closed)
        self.assertTrue(artifact_store.is_recoverable_artifact_error(ctx.exception))
        self.assertIn("API rate limit exceeded", sys.stderr.getvalue())

    def test_api_logs_permission_errors_without_retrying(self):
        for code in (401, 403):
            with self.subTest(code=code), mock.patch("sys.stderr", new_callable=io.StringIO) as stderr:
                headers = {"X-RateLimit-Remaining": "10", "X-RateLimit-Reset": "1234"}
                body = b'{"message":"Resource not accessible by integration\\ntest-token","other":"ignored"}'
                error = http_error(code, headers, artifact_store.API + self.PATH, body)
                with self.assertRaises(urllib.error.HTTPError) as ctx:
                    self.request(error)
                self.assertIs(ctx.exception, error)
                self.assertFalse(artifact_store.is_recoverable_artifact_error(error))
                self.assertEqual(self.sleeps, [])
                log = stderr.getvalue()
                self.assertEqual(len(log.splitlines()), 1)
                for detail in (f"HTTP {code}", self.PATH, "Resource not accessible by integration [redacted]",
                               "X-RateLimit-Remaining=10", "X-RateLimit-Reset=1234", "Retry-After="):
                    self.assertIn(detail, log)
                self.assertNotIn("ignored", log)
                self.assertNotIn("test-token", log)

    def test_usable_skips_run_lookup_for_wrong_branch_or_fork(self):
        for metadata in ({"head_branch": "feature"}, {"repository_id": 1, "head_repository_id": 2}):
            with self.subTest(metadata=metadata), mock.patch.object(artifact_store, "trusted_run") as check:
                artifact = {"workflow_run": {"id": 42, **metadata}}
                self.assertFalse(artifact_store.usable(artifact, "main"))
                check.assert_not_called()

    def test_usable_still_requires_trusted_run_for_matching_or_partial_metadata(self):
        for metadata in ({}, {"repository_id": 1}, {"head_repository_id": 1},
                         {"head_branch": "main", "repository_id": 1, "head_repository_id": 1}):
            with self.subTest(metadata=metadata), mock.patch.object(artifact_store, "trusted_run") as check:
                check.return_value = False
                self.assertFalse(artifact_store.usable({"workflow_run": {"id": 42, **metadata}}, "main"))
                check.assert_called_once_with(42, "main")


class ParallelSocketResetTest(ArtifactStoreTestBase):
    def test_parallel_ranged_download_survives_real_tcp_resets_and_url_rotations(self):
        body = os.urandom(256 * 1024)
        lock = threading.Lock()
        state = {"hits": {}, "resets": 0, "short": 0, "forbidden": 0}

        class FaultyHandler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def finish(self):
                try:
                    super().finish()
                except OSError:
                    pass

            def do_GET(self):
                ranged = self.headers.get("Range")
                if not ranged:
                    self.send_response(200)
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                    return
                first, last = ranged.split("=")[1].split("-")
                start, end = int(first), min(int(last), len(body) - 1)
                if start == 0 and end == 0:
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes 0-0/{len(body)}")
                    self.send_header("Content-Length", "1")
                    self.end_headers()
                    self.wfile.write(body[:1])
                    return
                chunk_key = start // (16 * 1024)
                with lock:
                    count = state["hits"].get(chunk_key, 0) + 1
                    state["hits"][chunk_key] = count
                if self.path == "/v1" and chunk_key in (1, 2):
                    with lock:
                        state["resets"] += 1
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes {start}-{end}/{len(body)}")
                    self.send_header("Content-Length", str(end - start + 1))
                    self.end_headers()
                    partial = body[start:start + max(1, (end - start + 1) // 3)]
                    self.wfile.write(partial)
                    self.wfile.flush()
                    self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
                    self.connection.close()
                    return
                if chunk_key == 4 and count == 1:
                    with lock:
                        state["short"] += 1
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes {start}-{end}/{len(body)}")
                    self.send_header("Content-Length", str(end - start + 1))
                    self.end_headers()
                    self.wfile.write(body[start:start + 1024])
                    self.wfile.flush()
                    self.close_connection = True
                    return
                if self.path == "/v2" and chunk_key == 6 and count == 1:
                    with lock:
                        state["forbidden"] += 1
                    self.send_response(403)
                    self.end_headers()
                    return
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{end}/{len(body)}")
                self.send_header("Content-Length", str(end - start + 1))
                self.end_headers()
                self.wfile.write(body[start:end + 1])

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), FaultyHandler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

        base = f"http://127.0.0.1:{server.server_port}"
        locations = [f"{base}/v{i}" for i in range(1, 10)]
        url, redirects = self.signed_url(locations)
        sleep_lock = threading.Lock()
        recorded = []

        def record_sleep(delay):
            with sleep_lock:
                recorded.append(delay)

        out_path = self.tmp / "parallel.zip"
        with mock.patch.object(artifact_store, "CHUNK", 16 * 1024):
            with open(out_path, "w+b") as handle:
                artifact_store.ranged_download(url, handle, sleep=record_sleep, uniform=self.uniform)

        self.assertEqual(out_path.read_bytes(), body)
        self.assertGreaterEqual(state["resets"], 2)
        self.assertEqual(state["short"], 1)
        self.assertGreaterEqual(len(redirects), 2)
        self.assertGreater(len(recorded), 0)
        self.assertTrue(all(0.0 < delay <= artifact_store.BACKOFF_CAP for delay in recorded))


def make_zip_bytes(entries):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as archive:
        for name, content in entries.items():
            archive.writestr(name, content)
    return buf.getvalue()


class FetchTreeFallbackTest(ArtifactStoreTestBase):
    PREFIX = "engine-mac-158.0-17A1-27"
    TRIPWIRE_KEY = "k" * 40

    def setUp(self):
        super().setUp()
        self.saved_runs = dict(artifact_store._runs)
        artifact_store._runs.clear()
        self.addCleanup(self._restore_runs)
        self.stdout_patch = mock.patch("sys.stdout", new_callable=io.StringIO)
        self.stdout = self.stdout_patch.start()
        self.addCleanup(self.stdout_patch.stop)
        self.next_id = 1000

    def _restore_runs(self):
        artifact_store._runs.clear()
        artifact_store._runs.update(self.saved_runs)

    def run_record(self, run_id, **changes):
        record = {
            "id": run_id,
            "event": "push",
            "head_branch": "main",
            "head_repository": {"id": 1},
            "repository": {"id": 1},
            "path": ".github/workflows/engine-ci.yml",
        }
        record.update(changes)
        return record

    def artifact_record(self, name, run_id, created_at, expired=False, size_in_bytes=1024):
        self.next_id += 1
        return {
            "id": self.next_id,
            "name": name,
            "created_at": created_at,
            "expired": expired,
            "size_in_bytes": size_in_bytes,
            "workflow_run": {"id": run_id},
        }

    def signed_index(self, run_label, base_sha="a" * 64, base_count=3, complete=True, prefix=None, sign=True):
        use_prefix = prefix or self.PREFIX
        index = {
            "format": 1,
            "prefix": use_prefix,
            "run": run_label,
            "commit": "c" * 40,
            "complete": complete,
            "base": {
                "sha256": base_sha,
                "count": base_count,
                "keys": [f"{use_prefix}-base-{base_sha[:16]}-{i}" for i in range(1, base_count + 1)],
            },
            "overlay": {"sha256": "1" * 64, "key": f"{use_prefix}-overlay-{run_label}"},
            "out": {"sha256": "2" * 64, "key": f"{use_prefix}-out-{run_label}"},
            "listing": {"sha256": "3" * 64, "key": f"{use_prefix}-listing-{run_label}"},
            "base_new": False,
        }
        if sign:
            with mock.patch.dict(os.environ, {"TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
                index["mac"] = snapshot_index.signature(index)
        return index

    def fake_api(self, runs, artifacts_by_name, seed_runs=None, run_artifacts=None):
        def handler(path, sleep=None, uniform=None):
            parsed = urllib.parse.urlparse(path)
            if parsed.path.endswith("/actions/artifacts"):
                name = urllib.parse.parse_qs(parsed.query).get("name", [""])[0]
                return {"artifacts": list(artifacts_by_name.get(name, []))}
            if "/actions/runs/" in parsed.path and parsed.path.endswith("/artifacts"):
                run_id = int(parsed.path.split("/actions/runs/")[1].split("/")[0])
                return {"artifacts": list((run_artifacts or {}).get(run_id, []))}
            if "/actions/runs/" in parsed.path:
                run_id = int(parsed.path.split("/actions/runs/")[1])
                return runs[run_id]
            if parsed.path.endswith("/actions/workflows/engine-seed.yml/runs"):
                return {"workflow_runs": list(seed_runs or [])}
            raise AssertionError(f"unexpected API path: {path}")

        return handler

    def test_falls_back_to_earlier_trusted_index_on_http_500_and_reuses_healthy_base_parts(self):
        runs = {
            49133335022: self.run_record(49133335022),
            49116553373: self.run_record(49116553373),
            49000000001: self.run_record(49000000001, event="workflow_dispatch",
                                         path=".github/workflows/engine-seed.yml"),
        }
        idx_new = self.signed_index("49133335022-1")
        idx_prev = self.signed_index("49116553373-1")
        art_idx_new = self.artifact_record(f"{self.PREFIX}-index", 49133335022, "2026-12-13T10:00:00Z")
        art_idx_prev = self.artifact_record(f"{self.PREFIX}-index", 49116553373, "2026-12-13T08:00:00Z")
        artifacts_by_name = {
            f"{self.PREFIX}-index": [art_idx_new, art_idx_prev],
        }
        payloads = {
            art_idx_new["id"]: {"index.json": json.dumps(idx_new).encode()},
            art_idx_prev["id"]: {"index.json": json.dumps(idx_prev).encode()},
        }
        for i, key in enumerate(idx_new["base"]["keys"], 1):
            art = self.artifact_record(key, 49000000001, "2026-12-10T00:00:00Z")
            artifacts_by_name[key] = [art]
            payloads[art["id"]] = {"piece": f"base-{i}".encode()}
        for run_id, idx, tag in ((49133335022, idx_new, "new"), (49116553373, idx_prev, "prev")):
            for part, filename in (("overlay", "part.tar.zst"), ("out", "part.tar.zst"), ("listing", "listing.zst")):
                key = idx[part]["key"]
                art = self.artifact_record(key, run_id, "2026-12-13T09:00:00Z")
                artifacts_by_name[key] = [art]
                payloads[art["id"]] = {filename: f"{part}-{tag}".encode()}

        download_counts = {}
        count_lock = threading.Lock()
        all_bases_done = threading.Event()
        base_finished = set()

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            with count_lock:
                download_counts[artifact["name"]] = download_counts.get(artifact["name"], 0) + 1
            if artifact["name"] == idx_new["out"]["key"]:
                all_bases_done.wait(timeout=5)
                (dest / "stale-partial").write_bytes(b"partial")
                raise http_error(500, url="https://blob.example/out-49133335022.zip")
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)
            if artifact["name"] in idx_new["base"]["keys"]:
                with count_lock:
                    base_finished.add(artifact["name"])
                    if len(base_finished) == len(idx_new["base"]["keys"]):
                        all_bases_done.set()

        parts = self.tmp / "parts"
        index_dest = self.tmp / "index"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX,
                        parts,
                        "main",
                        index_dest=index_dest,
                        check_signature=True,
                        require_complete=True,
                    )

        self.assertEqual(chosen["id"], art_idx_prev["id"])
        self.assertEqual(json.loads((parts / "index.json").read_text())["run"], "49116553373-1")
        self.assertEqual(json.loads((index_dest / "index.json").read_text())["run"], "49116553373-1")
        self.assertEqual((parts / "out/part.tar.zst").read_bytes(), b"out-prev")
        self.assertFalse((parts / "out/stale-partial").exists())
        self.assertEqual((parts / "overlay/part.tar.zst").read_bytes(), b"overlay-prev")
        self.assertEqual((parts / "listing/listing.zst").read_bytes(), b"listing-prev")
        for i, key in enumerate(idx_new["base"]["keys"], 1):
            self.assertEqual((parts / f"base-{i}/piece").read_bytes(), f"base-{i}".encode())
            self.assertEqual(download_counts[key], 1)
        self.assertEqual(download_counts[idx_new["out"]["key"]], 1)
        self.assertEqual(download_counts[idx_prev["out"]["key"]], 1)

    def test_falls_back_to_trusted_seed_index_when_all_index_snapshots_fail(self):
        runs = {
            300: self.run_record(300),
            200: self.run_record(200),
            100: self.run_record(100),
            50: self.run_record(50, event="workflow_dispatch", path=".github/workflows/engine-seed.yml"),
        }
        idx_300 = self.signed_index("300-1", base_count=2)
        idx_200 = self.signed_index("200-1", base_count=2)
        idx_100 = self.signed_index("100-1", base_count=2)
        idx_seed = self.signed_index("50-1-4", base_count=2)
        art_300 = self.artifact_record(f"{self.PREFIX}-index", 300, "2026-12-13T12:00:00Z")
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T11:00:00Z")
        art_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T10:00:00Z")
        art_seed = self.artifact_record(f"{self.PREFIX}-seed-index", 50, "2026-12-12T00:00:00Z")
        artifacts_by_name = {
            f"{self.PREFIX}-index": [art_300, art_200, art_100],
            f"{self.PREFIX}-seed-index": [art_seed],
        }
        payloads = {
            art_300["id"]: {"index.json": json.dumps(idx_300).encode()},
            art_200["id"]: {"index.json": json.dumps(idx_200).encode()},
            art_100["id"]: {"index.json": json.dumps(idx_100).encode()},
            art_seed["id"]: {"index.json": json.dumps(idx_seed).encode()},
        }
        for i, key in enumerate(idx_seed["base"]["keys"], 1):
            art = self.artifact_record(key, 50, "2026-12-12T00:00:00Z")
            artifacts_by_name[key] = [art]
            payloads[art["id"]] = {"piece": f"seed-base-{i}".encode()}
        for run_id, idx, tag in ((300, idx_300, "300"), (200, idx_200, "200"), (100, idx_100, "100"), (50, idx_seed, "seed")):
            for part, filename in (("overlay", "part.tar.zst"), ("out", "part.tar.zst"), ("listing", "listing.zst")):
                if run_id == 200 and part == "out":
                    continue
                key = idx[part]["key"]
                art = self.artifact_record(key, run_id, "2026-12-13T00:00:00Z")
                artifacts_by_name[key] = [art]
                payloads[art["id"]] = {filename: f"{part}-{tag}".encode()}

        seen_artifacts = []
        lock = threading.Lock()

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            with lock:
                seen_artifacts.append((artifact["id"], artifact["name"]))
            if artifact["name"] == idx_300["out"]["key"]:
                raise http_error(500, url="https://blob.example/out-300.zip")
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX,
                        parts,
                        "main",
                        max_candidates=2,
                        check_signature=True,
                        require_complete=True,
                    )

        self.assertEqual(chosen["id"], art_seed["id"])
        self.assertEqual(json.loads((parts / "index.json").read_text())["run"], "50-1-4")
        self.assertEqual((parts / "out/part.tar.zst").read_bytes(), b"out-seed")
        downloaded_ids = [item[0] for item in seen_artifacts]
        self.assertIn(art_300["id"], downloaded_ids)
        self.assertIn(art_200["id"], downloaded_ids)
        self.assertNotIn(art_100["id"], downloaded_ids)
        self.assertIn(art_seed["id"], downloaded_ids)
        for key in idx_seed["base"]["keys"]:
            self.assertEqual(sum(1 for _, name in seen_artifacts if name == key), 1)

    def test_skips_duplicate_failed_part_keys_across_index_and_seed_index(self):
        runs = {
            100: self.run_record(100, event="workflow_dispatch", path=".github/workflows/engine-seed.yml"),
            50: self.run_record(50, event="workflow_dispatch", path=".github/workflows/engine-seed.yml"),
        }
        idx_100 = self.signed_index("100-1-4", base_count=1)
        idx_50 = self.signed_index("50-1-4", base_count=1)
        art_idx_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T10:00:00Z")
        art_seed_100 = self.artifact_record(f"{self.PREFIX}-seed-index", 100, "2026-12-13T09:59:00Z")
        art_seed_50 = self.artifact_record(f"{self.PREFIX}-seed-index", 50, "2026-12-12T00:00:00Z")
        artifacts_by_name = {
            f"{self.PREFIX}-index": [art_idx_100],
            f"{self.PREFIX}-seed-index": [art_seed_100, art_seed_50],
        }
        payloads = {
            art_idx_100["id"]: {"index.json": json.dumps(idx_100).encode()},
            art_seed_100["id"]: {"index.json": json.dumps(idx_100).encode()},
            art_seed_50["id"]: {"index.json": json.dumps(idx_50).encode()},
        }
        base_key = idx_100["base"]["keys"][0]
        base_art = self.artifact_record(base_key, 50, "2026-12-12T00:00:00Z")
        artifacts_by_name[base_key] = [base_art]
        payloads[base_art["id"]] = {"piece": b"base-1"}
        for run_id, idx, tag in ((100, idx_100, "100"), (50, idx_50, "50")):
            for part, filename in (("overlay", "part.tar.zst"), ("out", "part.tar.zst"), ("listing", "listing.zst")):
                key = idx[part]["key"]
                art = self.artifact_record(key, run_id, "2026-12-13T00:00:00Z")
                artifacts_by_name[key] = [art]
                payloads[art["id"]] = {filename: f"{part}-{tag}".encode()}

        counts = {}
        lock = threading.Lock()

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            with lock:
                counts[artifact["name"]] = counts.get(artifact["name"], 0) + 1
            if artifact["name"] == idx_100["out"]["key"]:
                raise http_error(500, url="https://blob.example/out-100.zip")
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX, parts, "main", check_signature=True, require_complete=True
                    )

        self.assertEqual(chosen["id"], art_seed_50["id"])
        self.assertEqual(counts[idx_100["out"]["key"]], 1)
        self.assertEqual(counts[idx_50["out"]["key"]], 1)
        self.assertEqual((parts / "out/part.tar.zst").read_bytes(), b"out-50")

    def test_local_fs_error_enospc_fails_fast_without_falling_back(self):
        runs = {200: self.run_record(200), 100: self.run_record(100)}
        idx_200 = self.signed_index("200-1", base_count=1)
        idx_100 = self.signed_index("100-1", base_count=1)
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T10:00:00Z")
        art_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T09:00:00Z")
        artifacts_by_name = {f"{self.PREFIX}-index": [art_200, art_100]}
        payloads = {
            art_200["id"]: {"index.json": json.dumps(idx_200).encode()},
            art_100["id"]: {"index.json": json.dumps(idx_100).encode()},
        }
        for key in idx_200["base"]["keys"] + [idx_200["overlay"]["key"], idx_200["out"]["key"], idx_200["listing"]["key"]]:
            art = self.artifact_record(key, 200, "2026-12-13T10:00:00Z")
            artifacts_by_name[key] = [art]
            payloads[art["id"]] = {"piece": b"x"}

        downloaded_ids = []
        lock = threading.Lock()

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            with lock:
                downloaded_ids.append(artifact["id"])
            if artifact["name"] == idx_200["out"]["key"]:
                (dest / "partial.tmp").write_bytes(b"half")
                raise OSError(errno.ENOSPC, "No space left on device")
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    with self.assertRaises(OSError) as ctx:
                        artifact_store.fetch_tree(
                            self.PREFIX, parts, "main", check_signature=True, require_complete=True
                        )

        self.assertEqual(ctx.exception.errno, errno.ENOSPC)
        self.assertNotIn(art_100["id"], downloaded_ids)
        self.assertFalse((parts / "out").exists())
        self.assertFalse((parts / "index.json").exists())

    def test_bad_signature_and_wrong_prefix_fail_fast_without_falling_back(self):
        runs = {200: self.run_record(200), 100: self.run_record(100)}
        idx_forged = self.signed_index("200-1", base_count=1, sign=False)
        idx_forged["mac"] = "0" * 64
        idx_good = self.signed_index("100-1", base_count=1)
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T10:00:00Z")
        art_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T09:00:00Z")
        artifacts_by_name = {f"{self.PREFIX}-index": [art_200, art_100]}
        payloads = {
            art_200["id"]: {"index.json": json.dumps(idx_forged).encode()},
            art_100["id"]: {"index.json": json.dumps(idx_good).encode()},
        }
        downloaded_ids = []

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            downloaded_ids.append(artifact["id"])
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    with self.assertRaises(SystemExit) as ctx:
                        artifact_store.fetch_tree(
                            self.PREFIX, parts, "main", check_signature=True, require_complete=True
                        )

        self.assertIn("isn't one main saved", str(ctx.exception))
        self.assertEqual(downloaded_ids, [art_200["id"]])

        downloaded_ids.clear()
        idx_wrong_prefix = self.signed_index("200-1", base_count=1, prefix="engine-mac-other-1-27")
        payloads[art_200["id"]] = {"index.json": json.dumps(idx_wrong_prefix).encode()}
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t"}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    with self.assertRaises(SystemExit) as ctx:
                        artifact_store.fetch_tree(
                            self.PREFIX, parts, "main", check_signature=False, require_complete=True
                        )

        self.assertIn("not", str(ctx.exception))
        self.assertEqual(downloaded_ids, [art_200["id"]])

    def test_untrusted_pr_fork_and_other_workflow_artifacts_are_rejected(self):
        runs = {
            500: self.run_record(500, event="pull_request"),
            400: self.run_record(400, head_repository={"id": 999}),
            300: self.run_record(300, path=".github/workflows/other.yml"),
            200: self.run_record(200),
            100: self.run_record(100, event="schedule", path=".github/workflows/engine-ci.yml"),
        }
        idx_200 = self.signed_index("200-1", base_count=1)
        idx_100 = self.signed_index("100-1", base_count=1)
        art_pr = self.artifact_record(f"{self.PREFIX}-index", 500, "2026-12-13T15:00:00Z")
        art_fork = self.artifact_record(f"{self.PREFIX}-index", 400, "2026-12-13T14:00:00Z")
        art_other = self.artifact_record(f"{self.PREFIX}-index", 300, "2026-12-13T13:00:00Z")
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T12:00:00Z")
        art_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T11:00:00Z")
        artifacts_by_name = {
            f"{self.PREFIX}-index": [art_pr, art_fork, art_other, art_200, art_100],
        }
        payloads = {
            art_200["id"]: {"index.json": json.dumps(idx_200).encode()},
            art_100["id"]: {"index.json": json.dumps(idx_100).encode()},
        }
        base_key = idx_100["base"]["keys"][0]
        pr_base = self.artifact_record(base_key, 500, "2026-12-13T15:00:00Z")
        trusted_base = self.artifact_record(base_key, 100, "2026-12-13T11:00:00Z")
        artifacts_by_name[base_key] = [pr_base, trusted_base]
        payloads[trusted_base["id"]] = {"piece": b"trusted-base"}
        for run_id, idx, tag in ((200, idx_200, "200"), (100, idx_100, "100")):
            for part, filename in (("overlay", "part.tar.zst"), ("out", "part.tar.zst"), ("listing", "listing.zst")):
                key = idx[part]["key"]
                art = self.artifact_record(key, run_id, "2026-12-13T11:00:00Z")
                artifacts_by_name[key] = [art]
                payloads[art["id"]] = {filename: f"{part}-{tag}".encode()}

        downloaded_ids = []
        lock = threading.Lock()

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            with lock:
                downloaded_ids.append(artifact["id"])
            if artifact["name"] == idx_200["out"]["key"]:
                raise http_error(500, url="https://blob.example/out-200.zip")
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX, parts, "main", check_signature=True, require_complete=True
                    )

        self.assertEqual(chosen["id"], art_100["id"])
        for untrusted_id in (art_pr["id"], art_fork["id"], art_other["id"], pr_base["id"]):
            self.assertNotIn(untrusted_id, downloaded_ids)
        self.assertEqual((parts / "base-1/piece").read_bytes(), b"trusted-base")
        self.assertEqual((parts / "out/part.tar.zst").read_bytes(), b"out-100")

    def test_submits_out_first_and_cleans_extra_base_dirs_when_falling_back_across_bases(self):
        idx_new = self.signed_index("200-1", base_sha="a" * 64, base_count=3)
        idx_old = self.signed_index("100-1", base_sha="b" * 64, base_count=2)
        jobs = artifact_store.part_jobs(idx_new, self.tmp / "parts")
        self.assertEqual([folder for folder, _, _ in jobs], ["out", "base-1", "base-2", "base-3", "overlay", "listing"])

        runs = {200: self.run_record(200), 100: self.run_record(100)}
        art_new = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T10:00:00Z")
        art_old = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T09:00:00Z")
        artifacts_by_name = {f"{self.PREFIX}-index": [art_new, art_old]}
        payloads = {
            art_new["id"]: {"index.json": json.dumps(idx_new).encode()},
            art_old["id"]: {"index.json": json.dumps(idx_old).encode()},
        }
        for run_id, idx, tag in ((200, idx_new, "a"), (100, idx_old, "b")):
            for i, key in enumerate(idx["base"]["keys"], 1):
                art = self.artifact_record(key, run_id, "2026-12-13T00:00:00Z")
                artifacts_by_name[key] = [art]
                payloads[art["id"]] = {"piece": f"{tag}-{i}".encode()}
            for part, filename in (("overlay", "part.tar.zst"), ("out", "part.tar.zst"), ("listing", "listing.zst")):
                key = idx[part]["key"]
                art = self.artifact_record(key, run_id, "2026-12-13T00:00:00Z")
                artifacts_by_name[key] = [art]
                payloads[art["id"]] = {filename: f"{part}-{tag}".encode()}

        all_new_bases = threading.Event()
        seen_new_bases = set()
        lock = threading.Lock()

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            if artifact["name"] == idx_new["out"]["key"]:
                all_new_bases.wait(timeout=5)
                raise http_error(500, url="https://blob.example/out-a.zip")
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)
            if artifact["name"] in idx_new["base"]["keys"]:
                with lock:
                    seen_new_bases.add(artifact["name"])
                    if len(seen_new_bases) == len(idx_new["base"]["keys"]):
                        all_new_bases.set()

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    artifact_store.fetch_tree(
                        self.PREFIX, parts, "main", check_signature=True, require_complete=True
                    )

        self.assertEqual((parts / "base-1/piece").read_bytes(), b"b-1")
        self.assertEqual((parts / "base-2/piece").read_bytes(), b"b-2")
        self.assertFalse((parts / "base-3").exists())

    def test_skips_incomplete_candidates_and_fails_fast_on_github_api_auth_error(self):
        runs = {200: self.run_record(200), 100: self.run_record(100)}
        idx_incomplete = self.signed_index("200-1", base_count=1, complete=False)
        idx_complete = self.signed_index("100-1", base_count=1, complete=True)
        art_inc = self.artifact_record(f"{self.PREFIX}-seed-index", 200, "2026-12-13T10:00:00Z")
        art_ok = self.artifact_record(f"{self.PREFIX}-seed-index", 100, "2026-12-13T09:00:00Z")
        artifacts_by_name = {f"{self.PREFIX}-seed-index": [art_inc, art_ok]}
        payloads = {
            art_inc["id"]: {"index.json": json.dumps(idx_incomplete).encode()},
            art_ok["id"]: {"index.json": json.dumps(idx_complete).encode()},
        }
        for key, fname, body in (
            (idx_complete["base"]["keys"][0], "piece", b"b1"),
            (idx_complete["overlay"]["key"], "part.tar.zst", b"ov"),
            (idx_complete["out"]["key"], "part.tar.zst", b"out"),
            (idx_complete["listing"]["key"], "listing.zst", b"ls"),
        ):
            art = self.artifact_record(key, 100, "2026-12-13T09:00:00Z")
            artifacts_by_name[key] = [art]
            payloads[art["id"]] = {fname: body}

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            for filename, data in payloads[artifact["id"]].items():
                (dest / filename).write_bytes(data)

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX, parts, "main", check_signature=True, require_complete=True
                    )
        self.assertEqual(chosen["id"], art_ok["id"])

        artifacts_only_inc = {f"{self.PREFIX}-seed-index": [art_inc]}
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_only_inc)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    with self.assertRaises(SystemExit) as ctx:
                        artifact_store.fetch_tree(
                            self.PREFIX, parts, "main", check_signature=True, require_complete=True
                        )
        self.assertIn("hasn't finished", str(ctx.exception))

        def api_forbidden_download(artifact, dest):
            raise http_error(403, url=f"{artifact_store.API}/repos/o/r/actions/artifacts/{artifact['id']}/zip")

        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=api_forbidden_download) as dl:
                    with self.assertRaises(urllib.error.HTTPError) as ctx:
                        artifact_store.fetch_tree(
                            self.PREFIX, parts, "main", check_signature=True, require_complete=True
                        )
        self.assertEqual(ctx.exception.code, 403)
        self.assertEqual(dl.call_count, 1)

    def test_end_to_end_real_ranged_download_recovers_from_unreadable_out_block(self):
        runs = {200: self.run_record(200), 100: self.run_record(100)}
        idx_200 = self.signed_index("200-1", base_count=1)
        idx_100 = self.signed_index("100-1", base_count=1)
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T10:00:00Z")
        art_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T09:00:00Z")
        artifacts_by_name = {f"{self.PREFIX}-index": [art_200, art_100]}
        zips = {
            art_200["id"]: make_zip_bytes({"index.json": json.dumps(idx_200).encode()}),
            art_100["id"]: make_zip_bytes({"index.json": json.dumps(idx_100).encode()}),
        }
        base_key = idx_200["base"]["keys"][0]
        base_art = self.artifact_record(base_key, 100, "2026-12-13T08:00:00Z")
        artifacts_by_name[base_key] = [base_art]
        zips[base_art["id"]] = make_zip_bytes({"piece": b"B" * 32768})
        broken_out_id = None
        for run_id, idx, tag in ((200, idx_200, b"new"), (100, idx_100, b"prev")):
            for part, filename in (("overlay", "part.tar.zst"), ("out", "part.tar.zst"), ("listing", "listing.zst")):
                key = idx[part]["key"]
                art = self.artifact_record(key, run_id, "2026-12-13T09:00:00Z")
                artifacts_by_name[key] = [art]
                zips[art["id"]] = make_zip_bytes({filename: tag * 8192})
                if run_id == 200 and part == "out":
                    broken_out_id = art["id"]

        lock = threading.Lock()
        blob_hits = {}

        class BlobHandler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                art_id = int(self.path.strip("/"))
                with lock:
                    blob_hits[art_id] = blob_hits.get(art_id, 0) + 1
                body = zips[art_id]
                ranged = self.headers.get("Range")
                first, last = ranged.split("=")[1].split("-")
                start, end = int(first), min(int(last), len(body) - 1)
                if start == 0 and end == 0:
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes 0-0/{len(body)}")
                    self.send_header("Content-Length", "1")
                    self.end_headers()
                    self.wfile.write(body[:1])
                    return
                if art_id == broken_out_id:
                    self.send_response(500)
                    self.end_headers()
                    return
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{end}/{len(body)}")
                self.send_header("Content-Length", str(end - start + 1))
                self.end_headers()
                self.wfile.write(body[start:end + 1])

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), BlobHandler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base_url = f"http://127.0.0.1:{server.server_port}"

        def fake_redirect(artifact, sleep=None, uniform=None):
            return f"{base_url}/{artifact['id']}"

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "SLEEP", self.sleeps.append):
                with mock.patch.object(artifact_store, "UNIFORM", self.uniform):
                    with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                        with mock.patch.object(artifact_store, "redirect_location", side_effect=fake_redirect):
                            chosen = artifact_store.fetch_tree(
                                self.PREFIX, parts, "main", check_signature=True, require_complete=True
                            )

        self.assertEqual(chosen["id"], art_100["id"])
        self.assertEqual((parts / "out/part.tar.zst").read_bytes(), b"prev" * 8192)
        self.assertEqual((parts / "base-1/piece").read_bytes(), b"B" * 32768)
        self.assertGreaterEqual(blob_hits[broken_out_id], artifact_store.RANGE_ATTEMPTS)
        self.assertGreaterEqual(len(self.sleeps), artifact_store.RANGE_ATTEMPTS - 1)

    def test_zlib_decompression_error_falls_back_to_earlier_index(self):
        self.assertTrue(artifact_store.is_recoverable_artifact_error(zlib.error("corrupt stream")))
        runs = {200: self.run_record(200), 100: self.run_record(100)}
        idx_100 = self.signed_index("100-1", base_count=1)
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T10:00:00Z")
        art_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T09:00:00Z")
        artifacts_by_name = {f"{self.PREFIX}-index": [art_200, art_100]}
        for key in idx_100["base"]["keys"] + [idx_100["overlay"]["key"], idx_100["out"]["key"], idx_100["listing"]["key"]]:
            artifacts_by_name[key] = [self.artifact_record(key, 100, "2026-12-13T09:00:00Z")]

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            if artifact["id"] == art_200["id"]:
                raise zlib.error("Error -3 while decompressing data")
            if artifact["id"] == art_100["id"]:
                (dest / "index.json").write_text(json.dumps(idx_100))
            else:
                (dest / "piece").write_bytes(b"ok")

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX, parts, "main", check_signature=True, require_complete=True
                    )
        self.assertEqual(chosen["id"], art_100["id"])

    def test_efbig_during_ranged_truncate_is_fatal_local_fs_error(self):
        class FakeTmp:
            def truncate(self, size):
                raise OSError(errno.EFBIG, "File too large")

            def flush(self):
                pass

        with mock.patch.object(artifact_store, "blob_size", return_value=4096):
            with self.assertRaises(artifact_store.LocalFilesystemError) as ctx:
                artifact_store.ranged_download(mock.Mock(), FakeTmp())
        self.assertEqual(ctx.exception.errno, errno.EFBIG)
        self.assertFalse(artifact_store.is_recoverable_artifact_error(ctx.exception))

    def test_legacy_seed_runs_http_500_still_falls_through_to_exact_seed_index(self):
        runs = {200: self.run_record(200), 10: self.run_record(10, workflow="engine-seed.yml")}
        idx_200 = self.signed_index("200-1", base_count=1)
        idx_seed = self.signed_index("10-1", base_count=1)
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T10:00:00Z")
        art_seed = self.artifact_record(f"{self.PREFIX}-seed-index", 10, "2026-12-12T08:00:00Z")
        artifacts_by_name = {
            f"{self.PREFIX}-index": [art_200],
            f"{self.PREFIX}-seed-index": [art_seed],
        }
        for idx, run_id in ((idx_200, 200), (idx_seed, 10)):
            for key in idx["base"]["keys"] + [idx["overlay"]["key"], idx["out"]["key"], idx["listing"]["key"]]:
                artifacts_by_name.setdefault(key, []).append(self.artifact_record(key, run_id, "2026-12-13T08:00:00Z"))
        base_api = self.fake_api(runs, artifacts_by_name)

        def flaky_api(path, sleep=None, uniform=None):
            if "engine-seed.yml/runs" in path:
                raise urllib.error.HTTPError(f"{artifact_store.API}{path}", 500, "Server Error", {}, None)
            return base_api(path)

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            if artifact["id"] == art_200["id"]:
                raise urllib.error.HTTPError("https://blob.example/200", 500, "Server Error", {}, None)
            if artifact["id"] == art_seed["id"]:
                (dest / "index.json").write_text(json.dumps(idx_seed))
            else:
                (dest / "piece").write_bytes(b"ok")

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=flaky_api):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX, parts, "main", check_signature=True, require_complete=True
                    )
        self.assertEqual(chosen["id"], art_seed["id"])

    def test_lookup_failure_does_not_blacklist_shared_part_for_next_snapshot(self):
        runs = {200: self.run_record(200), 100: self.run_record(100)}
        idx_200 = self.signed_index("200-1", base_count=1)
        idx_100 = self.signed_index("100-1", base_count=1)
        art_200 = self.artifact_record(f"{self.PREFIX}-index", 200, "2026-12-13T10:00:00Z")
        art_100 = self.artifact_record(f"{self.PREFIX}-index", 100, "2026-12-13T09:00:00Z")
        base_key = idx_200["base"]["keys"][0]
        artifacts_by_name = {f"{self.PREFIX}-index": [art_200, art_100]}
        for idx, run_id in ((idx_200, 200), (idx_100, 100)):
            for key in idx["base"]["keys"] + [idx["overlay"]["key"], idx["out"]["key"], idx["listing"]["key"]]:
                artifacts_by_name.setdefault(key, []).append(self.artifact_record(key, run_id, "2026-12-13T09:00:00Z"))
        base_api = self.fake_api(runs, artifacts_by_name)
        base_lookups = [0]

        def flaky_lookup_api(path, sleep=None, uniform=None):
            if f"name={urllib.parse.quote(base_key)}" in path or f"name={base_key}" in path:
                base_lookups[0] += 1
                if base_lookups[0] == 1:
                    raise urllib.error.HTTPError(f"{artifact_store.API}{path}", 500, "Server Error", {}, None)
            return base_api(path)

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            if artifact["id"] == art_200["id"]:
                (dest / "index.json").write_text(json.dumps(idx_200))
            elif artifact["id"] == art_100["id"]:
                (dest / "index.json").write_text(json.dumps(idx_100))
            else:
                (dest / "piece").write_bytes(b"ok")

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": self.TRIPWIRE_KEY}):
            with mock.patch.object(artifact_store, "api", side_effect=flaky_lookup_api):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    chosen = artifact_store.fetch_tree(
                        self.PREFIX, parts, "main", check_signature=True, require_complete=True
                    )
        self.assertEqual(chosen["id"], art_100["id"])
        self.assertEqual(base_lookups[0], 2)

    def test_unremovable_part_dir_raises_local_fs_error_before_download(self):
        parts = self.tmp / "parts"
        out_dir = parts / "out"
        out_dir.mkdir(parents=True)
        idx = self.signed_index("200-1", base_count=1)
        with mock.patch.object(artifact_store.shutil, "rmtree", side_effect=PermissionError(errno.EACCES, "denied")):
            with self.assertRaises(artifact_store.LocalFilesystemError):
                artifact_store.fetch_snapshot_parts(idx, parts, "main")

    def test_publish_index_copies_leaves_no_primary_index_when_second_dest_is_file(self):
        src = self.tmp / "stage-index.json"
        src.write_text('{"ok":true}')
        parts = self.tmp / "parts"
        bad_dest = self.tmp / "not-a-dir"
        bad_dest.write_text("file")
        with self.assertRaises(OSError):
            artifact_store.publish_index_copies(src, [parts, bad_dest])
        self.assertFalse((parts / "index.json").exists())
        self.assertFalse((parts / ".index.json.tmp").exists())

    def test_legacy_fetch_parts_preserves_submission_order_and_finishes_all_jobs(self):
        idx = self.signed_index("200-1", base_count=1)
        idx_file = self.tmp / "index.json"
        idx_file.write_text(json.dumps(idx))
        parts = self.tmp / "parts"
        base_key = idx["base"]["keys"][0]
        out_key = idx["out"]["key"]
        completed = []
        lock = threading.Lock()
        out_failed = threading.Event()

        def fake_fetch(key, dest, branch):
            if key == out_key:
                out_failed.set()
                raise urllib.error.HTTPError("https://blob.example/out", 500, "Server Error", {}, None)
            if key == base_key:
                out_failed.wait(timeout=2)
                sys.exit(f"missing {base_key}")
            with lock:
                completed.append(key)

        with mock.patch.object(artifact_store, "fetch", side_effect=fake_fetch):
            with self.assertRaises(SystemExit) as ctx:
                artifact_store.fetch_parts(idx_file, parts, "main")
        self.assertIn(base_key, str(ctx.exception))
        self.assertIn(idx["overlay"]["key"], completed)
        self.assertIn(idx["listing"]["key"], completed)

    def test_parallel_parts_downloads_eight_parts_concurrently(self):
        self.assertEqual(artifact_store.PARALLEL_PARTS, 8)
        runs = {200: self.run_record(200)}
        idx = self.signed_index("200-1", base_count=6)
        artifacts_by_name = {}
        for key in idx["base"]["keys"] + [idx["overlay"]["key"], idx["out"]["key"], idx["listing"]["key"]]:
            artifacts_by_name[key] = [self.artifact_record(key, 200, "2026-12-13T10:00:00Z")]

        barrier = threading.Barrier(8)
        lock = threading.Lock()
        state = {"entered": 0, "in_flight": 0, "peak": 0}

        def fake_download(artifact, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            with lock:
                state["entered"] += 1
                join_barrier = state["entered"] <= 8
                state["in_flight"] += 1
                state["peak"] = max(state["peak"], state["in_flight"])
            if join_barrier:
                barrier.wait(timeout=5)
            try:
                (dest / "part").write_bytes(artifact["name"].encode())
            finally:
                with lock:
                    state["in_flight"] -= 1

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t"}):
            with mock.patch.object(artifact_store, "api", side_effect=self.fake_api(runs, artifacts_by_name)):
                with mock.patch.object(artifact_store, "download", side_effect=fake_download):
                    artifact_store.fetch_snapshot_parts(idx, parts, "main")

        self.assertGreaterEqual(state["peak"], 8)
        for i in range(1, 7):
            self.assertTrue((parts / f"base-{i}/part").is_file())
        for folder in ("out", "overlay", "listing"):
            self.assertTrue((parts / folder / "part").is_file())


class KeepAliveAndInlineDigestsTest(ArtifactStoreTestBase):
    def test_range_reader_block_size_and_concurrent_stream_cap(self):
        self.assertGreaterEqual(artifact_store.RangeReader.block_size, 32 << 20)
        self.assertLessEqual(artifact_store.MAX_CONCURRENT_STREAMS, 24)

    def test_keep_alive_pool_reuses_connection_follows_redirect_and_recovers_from_closed_socket(self):
        payload = bytes(range(256)) * 64
        lock = threading.Lock()
        state = {"connections": 0, "requests": 0, "close_next": False}

        class KeepAliveHandler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def setup(self):
                with lock:
                    state["connections"] += 1
                super().setup()

            def do_GET(self):
                with lock:
                    state["requests"] += 1
                    close_now = state["close_next"]
                    state["close_next"] = False
                if close_now:
                    self.close_connection = True
                    self.connection.close()
                    return
                if self.path == "/redirect":
                    self.send_response(302)
                    self.send_header("Location", "/blob")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                ranged = self.headers.get("Range")
                first, last = ranged.split("=")[1].split("-")
                start, end = int(first), min(int(last), len(payload) - 1)
                chunk = payload[start:end + 1]
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{end}/{len(payload)}")
                self.send_header("Content-Length", str(len(chunk)))
                self.end_headers()
                self.wfile.write(chunk)

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), KeepAliveHandler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.addCleanup(artifact_store._BLOB_POOL.close_all)

        base = f"http://127.0.0.1:{server.server_port}"
        url, _ = self.signed_url([f"{base}/blob"])
        self.assertEqual(artifact_store.blob_size(url), len(payload))
        for start in range(0, len(payload), 4096):
            data = artifact_store.fetch_range(url, None, start, start + 4095,
                                              sleep=self.sleeps.append, uniform=self.uniform)
            self.assertEqual(bytes(data), payload[start:start + 4096])
        self.assertEqual(state["connections"], 1)
        self.assertEqual(self.sleeps, [])

        redirect_url, _ = self.signed_url([f"{base}/redirect"])
        data = artifact_store.fetch_range(redirect_url, None, 0, 1023,
                                          sleep=self.sleeps.append, uniform=self.uniform)
        self.assertEqual(bytes(data), payload[:1024])
        self.assertEqual(state["connections"], 1)

        with lock:
            state["close_next"] = True
        data = artifact_store.fetch_range(url, None, 0, 511,
                                          sleep=self.sleeps.append, uniform=self.uniform)
        self.assertEqual(bytes(data), payload[:512])
        self.assertEqual(state["connections"], 2)
        self.assertEqual(self.sleeps, [])

    def test_fetch_tree_writes_signed_inline_digests_verified_without_rereading_disk(self):
        import hashlib

        prefix = "engine-mac-158.0-17A1-27"
        key = "k" * 40
        saved_runs = dict(artifact_store._runs)
        artifact_store._runs.clear()
        self.addCleanup(lambda: (artifact_store._runs.clear(), artifact_store._runs.update(saved_runs)))

        part_bytes = {
            "base-1": ("piece", b"B" * 4096),
            "overlay": ("part.tar.zst", b"O" * 2048),
            "out": ("part.tar.zst", b"X" * 2048),
            "listing": ("listing.zst", b"L" * 1024),
        }
        base_sha = hashlib.sha256(part_bytes["base-1"][1]).hexdigest()
        index = {
            "format": 1,
            "prefix": prefix,
            "run": "200-1",
            "commit": "c" * 40,
            "complete": True,
            "base": {
                "sha256": base_sha,
                "count": 1,
                "keys": [f"{prefix}-base-{base_sha[:16]}-1"],
                "pieces": [base_sha],
            },
            "overlay": {"sha256": hashlib.sha256(part_bytes["overlay"][1]).hexdigest(), "key": f"{prefix}-overlay-200-1"},
            "out": {"sha256": hashlib.sha256(part_bytes["out"][1]).hexdigest(), "key": f"{prefix}-out-200-1"},
            "listing": {"sha256": hashlib.sha256(part_bytes["listing"][1]).hexdigest(), "key": f"{prefix}-listing-200-1"},
            "base_new": False,
        }
        with mock.patch.dict(os.environ, {"TRIPWIRE_KEY": key}):
            index["mac"] = snapshot_index.signature(index)

        run_rec = {
            "id": 200, "event": "push", "head_branch": "main",
            "head_repository": {"id": 1}, "repository": {"id": 1},
            "path": ".github/workflows/engine-ci.yml",
        }
        art_idx = {"id": 10, "name": f"{prefix}-index", "created_at": "2026-12-20T00:00:00Z", "expired": False,
                   "size_in_bytes": 512, "workflow_run": {"id": 200}}
        zips = {10: make_zip_bytes({"index.json": json.dumps(index).encode()})}
        artifacts_by_name = {f"{prefix}-index": [art_idx]}
        next_id = 11
        for folder, (fname, body) in part_bytes.items():
            art_name = index["base"]["keys"][0] if folder == "base-1" else index[folder]["key"]
            art = {"id": next_id, "name": art_name, "created_at": "2026-12-20T00:00:00Z", "expired": False,
                   "size_in_bytes": len(body), "workflow_run": {"id": 200}}
            artifacts_by_name[art_name] = [art]
            zips[next_id] = make_zip_bytes({fname: body})
            next_id += 1

        class BlobHandler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def do_GET(self):
                art_id = int(self.path.strip("/"))
                body = zips[art_id]
                ranged = self.headers.get("Range")
                first, last = ranged.split("=")[1].split("-")
                start, end = int(first), min(int(last), len(body) - 1)
                chunk = body[start:end + 1]
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{end}/{len(body)}")
                self.send_header("Content-Length", str(len(chunk)))
                self.end_headers()
                self.wfile.write(chunk)

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), BlobHandler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.addCleanup(artifact_store._BLOB_POOL.close_all)
        base_url = f"http://127.0.0.1:{server.server_port}"

        def fake_api(path, sleep=None, uniform=None):
            parsed = urllib.parse.urlparse(path)
            if parsed.path.endswith("/actions/artifacts"):
                name = urllib.parse.parse_qs(parsed.query).get("name", [""])[0]
                return {"artifacts": list(artifacts_by_name.get(name, []))}
            if "/actions/runs/" in parsed.path:
                return run_rec
            return {"workflow_runs": []}

        parts = self.tmp / "parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": key}), \
                mock.patch("sys.stdout", new_callable=io.StringIO), \
                mock.patch.object(artifact_store, "api", side_effect=fake_api), \
                mock.patch.object(artifact_store, "redirect_location", side_effect=lambda a, **kw: f"{base_url}/{a['id']}"):
            artifact_store.fetch_tree(prefix, parts, "main", check_signature=True, require_complete=True)
            self.assertTrue((parts / artifact_store.INLINE_DIGESTS_FILE).is_file())
            with mock.patch.object(snapshot_index.tree_scan, "digest", side_effect=AssertionError("should not re-read disk")):
                verified = snapshot_index.verify_parts(index, str(parts))
            self.assertEqual(verified["pieces"], [base_sha])

    @unittest.skipUnless(shutil.which("zstd") and (shutil.which("bsdtar") or shutil.which("tar")), "zstd and tar")
    def test_fetch_tree_streaming_unpack_handles_out_of_order_parts_fallback_and_corrupt_digest(self):
        import hashlib
        import subprocess
        import tarfile

        def make_tar_zst(files):
            tar_buf = io.BytesIO()
            with tarfile.open(fileobj=tar_buf, mode="w", format=tarfile.PAX_FORMAT) as tf:
                for rel, content in files.items():
                    data = content.encode()
                    info = tarfile.TarInfo(rel)
                    info.size = len(data)
                    info.mode = 0o644
                    tf.addfile(info, io.BytesIO(data))
            return subprocess.run(["zstd", "-1", "-q", "-c"], input=tar_buf.getvalue(), check=True, capture_output=True).stdout

        def make_zst(text):
            return subprocess.run(["zstd", "-1", "-q", "-c"], input=text.encode(), check=True, capture_output=True).stdout

        base_archive = make_tar_zst({"src/a.txt": "from-base", "src/keep.txt": "keep"})
        split_at = len(base_archive) // 2
        base_1, base_2 = base_archive[:split_at], base_archive[split_at:]
        overlay_archive = make_tar_zst({"src/a.txt": "from-overlay"})
        out_archive = make_tar_zst({"out/app.bin": "built"})
        listing_bytes = make_zst("src/a.txt\n")

        prefix = "engine-mac-gen-x-27"
        key = "k" * 32
        base_sha = hashlib.sha256(base_archive).hexdigest()
        b1_sha = hashlib.sha256(base_1).hexdigest()
        b2_sha = hashlib.sha256(base_2).hexdigest()
        index = {
            "format": 1,
            "prefix": prefix,
            "run": "300-1",
            "commit": "abcdef",
            "complete": True,
            "base": {
                "sha256": base_sha,
                "count": 2,
                "keys": [f"{prefix}-base-{base_sha[:16]}-1", f"{prefix}-base-{base_sha[:16]}-2"],
                "pieces": [b1_sha, b2_sha],
            },
            "overlay": {"sha256": hashlib.sha256(overlay_archive).hexdigest(), "key": f"{prefix}-overlay-300-1"},
            "out": {"sha256": hashlib.sha256(out_archive).hexdigest(), "key": f"{prefix}-out-300-1"},
            "listing": {"sha256": hashlib.sha256(listing_bytes).hexdigest(), "key": f"{prefix}-listing-300-1"},
            "base_new": False,
        }
        with mock.patch.dict(os.environ, {"TRIPWIRE_KEY": key}):
            index["mac"] = snapshot_index.signature(index)

        streaming_order = [folder for folder, _, _ in artifact_store.part_jobs(index, self.tmp / "p", streaming=True)]
        self.assertEqual(streaming_order, ["listing", "overlay", "base-1", "out", "base-2"])

        with mock.patch.dict(os.environ, {"GH_TOKEN": "secret-gh", "TRIPWIRE_KEY": "secret-tripwire", "KEEP_ME": "yes"}):
            clean = artifact_store.sanitized_unpack_env()
            self.assertNotIn("GH_TOKEN", clean)
            self.assertNotIn("TRIPWIRE_KEY", clean)
            self.assertEqual(clean["KEEP_ME"], "yes")

        part_map = {
            index["base"]["keys"][0]: ("piece", base_1),
            index["base"]["keys"][1]: ("piece", base_2),
            index["overlay"]["key"]: ("part.tar.zst", overlay_archive),
            index["out"]["key"]: ("part.tar.zst", out_archive),
            index["listing"]["key"]: ("listing.zst", listing_bytes),
        }
        base2_done = threading.Event()

        def fake_fetch_artifact(name, dest, branch):
            if name == index["base"]["keys"][0]:
                base2_done.wait(timeout=5)
            fname, body = part_map[name]
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            target = dest / fname
            target.write_bytes(body)
            st = os.lstat(target)
            digests = getattr(artifact_store._stream_ctx, "digests", None)
            if digests is not None:
                digests[fname] = {
                    "sha256": hashlib.sha256(body).hexdigest(),
                    "size": st.st_size,
                    "mtime_ns": st.st_mtime_ns,
                    "ino": st.st_ino,
                    "dev": st.st_dev,
                }
            if name == index["base"]["keys"][1]:
                base2_done.set()

        good_idx_art = {"id": 30, "name": f"{prefix}-index", "workflow_run": {"id": 300}}
        bad_index = json.loads(json.dumps(index))
        bad_index["run"] = "301-1"
        bad_index["out"] = {"sha256": index["out"]["sha256"], "key": f"{prefix}-out-301-missing"}
        with mock.patch.dict(os.environ, {"TRIPWIRE_KEY": key}):
            bad_index["mac"] = snapshot_index.signature(bad_index)
        bad_idx_art = {"id": 31, "name": f"{prefix}-index", "workflow_run": {"id": 301}}

        def fake_download(art, dest):
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            payload = bad_index if art["id"] == 31 else index
            (dest / "index.json").write_text(json.dumps(payload))

        def fake_fetch_with_fallback(name, dest, branch):
            if name == bad_index["out"]["key"]:
                raise artifact_store.ArtifactUnavailableError("missing out")
            fake_fetch_artifact(name, dest, branch)

        parts = self.tmp / "stream-parts"
        unpack_root = self.tmp / "stream-root"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": key}), \
                mock.patch("sys.stdout", new_callable=io.StringIO), \
                mock.patch.object(artifact_store, "iter_index_candidates", return_value=iter([bad_idx_art, good_idx_art])), \
                mock.patch.object(artifact_store, "download", side_effect=fake_download), \
                mock.patch.object(artifact_store, "fetch_artifact", side_effect=fake_fetch_with_fallback):
            artifact_store.fetch_tree(
                prefix, parts, "main", check_signature=True, require_complete=True, unpack_root=unpack_root
            )
        self.assertEqual((unpack_root / "src/a.txt").read_text(), "from-overlay")
        self.assertEqual((unpack_root / "src/keep.txt").read_text(), "keep")
        self.assertEqual((unpack_root / "out/app.bin").read_text(), "built")
        self.assertEqual((parts / "listing.tsv").read_text(), "src/a.txt\n")

        corrupt_root = self.tmp / "corrupt-root"
        corrupt_parts = self.tmp / "corrupt-parts"
        corrupt_map = dict(part_map)
        corrupt_map[index["out"]["key"]] = ("part.tar.zst", out_archive + b"corrupt")

        def fake_corrupt_fetch(name, dest, branch):
            fname, body = corrupt_map[name]
            dest = pathlib.Path(dest)
            dest.mkdir(parents=True, exist_ok=True)
            target = dest / fname
            target.write_bytes(body)
            st = os.lstat(target)
            digests = getattr(artifact_store._stream_ctx, "digests", None)
            if digests is not None:
                digests[fname] = {
                    "sha256": hashlib.sha256(body).hexdigest(),
                    "size": st.st_size,
                    "mtime_ns": st.st_mtime_ns,
                    "ino": st.st_ino,
                    "dev": st.st_dev,
                }

        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": key}), \
                mock.patch("sys.stdout", new_callable=io.StringIO), \
                mock.patch.object(artifact_store, "iter_index_candidates", return_value=iter([good_idx_art])), \
                mock.patch.object(artifact_store, "download", side_effect=fake_download), \
                mock.patch.object(artifact_store, "fetch_artifact", side_effect=fake_corrupt_fetch):
            with self.assertRaisesRegex(artifact_store.PartIntegrityError, "out doesn't match"):
                artifact_store.fetch_tree(
                    prefix, corrupt_parts, "main", check_signature=True, require_complete=True, unpack_root=corrupt_root
                )
        self.assertEqual(list(corrupt_root.iterdir()), [])
        self.assertFalse((corrupt_parts / "listing.tsv").exists())

        pub_fail_root = self.tmp / "pub-fail-root"
        pub_fail_parts = self.tmp / "pub-fail-parts"
        with mock.patch.dict(os.environ, {"GH_TOKEN": "t", "TRIPWIRE_KEY": key}), \
                mock.patch("sys.stdout", new_callable=io.StringIO), \
                mock.patch.object(artifact_store, "iter_index_candidates", return_value=iter([good_idx_art])), \
                mock.patch.object(artifact_store, "download", side_effect=fake_download), \
                mock.patch.object(artifact_store, "fetch_artifact", side_effect=fake_fetch_artifact), \
                mock.patch.object(artifact_store, "publish_index_copies", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                artifact_store.fetch_tree(
                    prefix, pub_fail_parts, "main", check_signature=True, require_complete=True, unpack_root=pub_fail_root
                )
        self.assertEqual(list(pub_fail_root.iterdir()), [])
        self.assertFalse((pub_fail_parts / "listing.tsv").exists())

    def test_engine_ci_wires_shallow_pr_checkout_and_streaming_mac_unpack(self):
        import subprocess
        repo_root = pathlib.Path(__file__).resolve().parents[4]
        workflow = (repo_root / ".github/workflows/engine-ci.yml").read_text()
        pr_tree = workflow.split("  pr-tree:\n", 1)[1].split("  pr-mac:\n", 1)[0]
        pr_mac = workflow.split("  pr-mac:\n", 1)[1].split("  keepalive:\n", 1)[0]
        main_mac = workflow.split("  main-mac:\n", 1)[1].split("  tables:\n", 1)[0]
        self.assertIn("fetch-depth: 1", pr_tree)
        self.assertNotIn("fetch-depth: 0", pr_tree)
        self.assertIn("fetch-depth: 1", pr_mac)
        self.assertNotIn("fetch-depth: 0", pr_mac)
        for section in (pr_mac, main_mac):
            self.assertIn('--unpack-root "$TREE_ROOT_MAC"', section)
            self.assertIn("--finish-preunpacked", section)
        self.assertIn("grep -- --unpack-root >/dev/null", pr_mac)
        self.assertIn("mac_tree.sh unpack --help 2>&1 | grep -- --finish-preunpacked >/dev/null", pr_mac)
        self.assertIn("elif python3 -I scripts/engine/ci/artifact_store.py --help", pr_mac)
        probe = subprocess.run(
            [
                "bash",
                "-eo",
                "pipefail",
                "-c",
                f'python3 -I "{repo_root / "scripts/engine/ci/artifact_store.py"}" --help 2>&1 | grep -- --unpack-root >/dev/null && '
                f'"{repo_root / "scripts/engine/ci/mac_tree.sh"}" unpack --help 2>&1 | grep -- --finish-preunpacked >/dev/null && '
                f'"{repo_root / "scripts/engine/ci/mac_tree.sh"}" --help 2>&1 | grep -- --finish-preunpacked >/dev/null',
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(probe.returncode, 0, probe.stdout + probe.stderr)


if __name__ == "__main__":
    unittest.main()
