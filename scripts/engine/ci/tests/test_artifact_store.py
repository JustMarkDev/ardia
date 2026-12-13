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

CI = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(CI))

import artifact_store  # noqa: E402


def http_error(code, headers=None, url="https://blob.example/part.zip"):
    message = email.message.Message()
    for key, value in (headers or {}).items():
        message[key] = value
    return urllib.error.HTTPError(url, code, f"HTTP {code}", message, io.BytesIO(b""))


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
        self.assertEqual(self.sleeps, [0.5, 1.0, 2.0])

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


if __name__ == "__main__":
    unittest.main()
