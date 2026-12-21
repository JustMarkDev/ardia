#!/usr/bin/env python3
"""The Mac engine tree's parts as Actions artifacts. macOS runners use GitHub's own Actions cache (10 GB a repository,
evicted least-recently-used), which can't hold a Mac tree, so each part is uploaded as an artifact named by its key and
fetched back from any earlier run on the branch.

  artifact_store.py fetch-index --prefix P --kind seed-index|index --dest DIR [--run ID] [--branch main]
                                      the newest trusted index artifact named P-<kind>, from run ID when given; prints
                                      found=true|false and name=. One name lookup plus a run lookup per candidate (at
                                      most 100), so it never walks the run history
  artifact_store.py fetch-parts --index FILE --parts DIR [--branch main]
                                      every part the index names, each into DIR/<part directory>
  artifact_store.py fetch-tree --prefix P --parts DIR [--dest INDEX_DIR] [--branch main]
                               [--max-candidates N] [--check-signature] [--require-complete]
                               [--unpack-root DIR]
                                      restore the newest healthy trusted index snapshot (falling back
                                      to earlier trusted index snapshots, then seed-index), reusing
                                      already-downloaded healthy parts across attempts; with --unpack-root,
                                      verify each part's SHA-256 as it finishes and stream-unpack into DIR
  artifact_store.py fetch --name N --dest DIR [--branch main]
                                      the newest unexpired artifact called N from a run on the branch

Only artifacts from trusted runs count: Engine seed or Engine CI runs of this repository (not a fork) on main, started by
a push, a dispatch or the schedule, never by a pull request. Anything a pull request uploads, under any name, is ignored.
GH_TOKEN (actions: read) and GITHUB_REPOSITORY come from the job. Downloads follow GitHub's redirect without the token.
"""

import argparse
import atexit
import concurrent.futures
import errno
import hashlib
import http.client
import io
import json
import os
import pathlib
import random
import shutil
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
import zlib

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import snapshot_index  # noqa: E402

API = os.environ.get("GITHUB_API_URL", "https://api.github.com")
REPO = os.environ.get("GITHUB_REPOSITORY", "ardia-browser/ardia")
WORKFLOWS = ["engine-seed.yml", "engine-ci.yml"]
TRUSTED_EVENTS = {"push", "workflow_dispatch", "schedule"}
TRUSTED_PATHS = {f".github/workflows/{w}" for w in WORKFLOWS}
MAX_CANDIDATES = 100
MAX_INDEX_CANDIDATES = 5
CHUNK = 64 << 20
STREAMS_PER_FILE = 4
PARALLEL_PARTS = 8
PARALLEL_PARTS_STREAMING = 3
MAX_CONCURRENT_STREAMS = min(24, max(8, (os.cpu_count() or 6) * 4))
MAX_REDIRECTS = 5
INLINE_DIGESTS_FILE = ".inline-digests.json"
API_ATTEMPTS = 5
BLOB_SIZE_ATTEMPTS = 5
RANGE_ATTEMPTS = 8
UNRANGED_ATTEMPTS = 6
BACKOFF_BASE = 0.5
BACKOFF_CAP = 30.0
URL_REFRESH_AFTER_ERRORS = 2
RETRYABLE_HTTP_CODES = {408, 429}
LOCAL_FS_ERRNOS = {errno.ENOSPC, errno.EBADF, errno.EROFS, errno.EACCES, errno.EPERM, errno.EFBIG}
TRANSIENT_ERRORS = (urllib.error.URLError, http.client.HTTPException, OSError, TimeoutError)
SLEEP = time.sleep
NOW = time.time
UNIFORM = random.uniform
_runs = {}
PART_DIRS = {"overlay": "overlay", "out": "out", "listing": "listing"}
_DEFAULT_URLOPEN = urllib.request.urlopen
_SSL_CONTEXT = ssl.create_default_context()
_stream_ctx = threading.local()


class PooledResponse:
    def __init__(self, pool, key, conn, response):
        self._pool = pool
        self._key = key
        self._conn = conn
        self._response = response
        self.status = response.status
        self.headers = response.headers
        self._closed = False

    def __enter__(self):
        return self

    def read(self, amt=None):
        return self._response.read(amt)

    def close(self):
        if self._closed:
            return
        self._closed = True
        if self._response.will_close or not self._response.isclosed():
            self._response.close()
            self._pool.discard(self._key, self._conn)

    def __exit__(self, exc_type, exc, tb):
        if exc_type is not None:
            self._closed = True
            self._response.close()
            self._pool.discard(self._key, self._conn)
            return False
        self.close()
        return False


class ConnectionPool:
    def __init__(self):
        self._local = threading.local()
        self._lock = threading.Lock()
        self._all = set()

    def _bucket(self):
        bucket = getattr(self._local, "conns", None)
        if bucket is None:
            bucket = {}
            self._local.conns = bucket
        return bucket

    def _make(self, scheme, host, port, timeout):
        if scheme == "https":
            conn = http.client.HTTPSConnection(host, port, timeout=timeout, context=_SSL_CONTEXT)
        elif scheme == "http":
            conn = http.client.HTTPConnection(host, port, timeout=timeout)
        else:
            raise urllib.error.URLError(f"unsupported scheme {scheme!r}")
        with self._lock:
            self._all.add(conn)
        return conn

    def discard(self, key, conn):
        bucket = self._bucket()
        if bucket.get(key) is conn:
            bucket.pop(key, None)
        with self._lock:
            self._all.discard(conn)
        try:
            conn.close()
        except Exception:
            pass

    def close_all(self):
        with self._lock:
            conns = list(self._all)
            self._all.clear()
        for conn in conns:
            try:
                conn.close()
            except Exception:
                pass

    def open(self, url, headers=None, timeout=120):
        current = url
        req_headers = dict(headers or {})
        for _ in range(MAX_REDIRECTS + 1):
            parsed = urllib.parse.urlsplit(current)
            scheme = parsed.scheme.lower()
            host = parsed.hostname
            if not host:
                raise urllib.error.URLError(f"missing host in {current!r}")
            port = parsed.port or (443 if scheme == "https" else 80)
            target = parsed.path or "/"
            if parsed.query:
                target = f"{target}?{parsed.query}"
            key = (scheme, host, port)
            send_headers = {"Connection": "keep-alive"}
            send_headers.update(req_headers)
            response, conn = self._request_once(key, target, send_headers, timeout)
            if response.status in (301, 302, 303, 307, 308):
                location = response.headers.get("Location")
                try:
                    response.read(4096)
                except Exception:
                    pass
                if response.will_close or not response.isclosed():
                    response.close()
                    self.discard(key, conn)
                if not location:
                    raise urllib.error.HTTPError(current, response.status, response.reason, response.headers, io.BytesIO(b""))
                current = urllib.parse.urljoin(current, location)
                req_headers.pop("Authorization", None)
                continue
            if response.status >= 400:
                try:
                    body = response.read(4096)
                except Exception:
                    body = b""
                if response.will_close or not response.isclosed():
                    response.close()
                    self.discard(key, conn)
                raise urllib.error.HTTPError(current, response.status, response.reason, response.headers, io.BytesIO(body))
            return PooledResponse(self, key, conn, response)
        raise urllib.error.HTTPError(current, 302, "Too many redirects", {}, io.BytesIO(b""))

    def _request_once(self, key, target, headers, timeout):
        scheme, host, port = key
        bucket = self._bucket()
        conn = bucket.get(key)
        reused = conn is not None
        if conn is None:
            conn = self._make(scheme, host, port, timeout)
            bucket[key] = conn
        else:
            conn.timeout = timeout
            if conn.sock is not None:
                try:
                    conn.sock.settimeout(timeout)
                except OSError:
                    pass
        try:
            conn.request("GET", target, headers=headers)
            return conn.getresponse(), conn
        except (http.client.HTTPException, OSError):
            self.discard(key, conn)
            if not reused:
                raise
            fresh = self._make(scheme, host, port, timeout)
            bucket[key] = fresh
            try:
                fresh.request("GET", target, headers=headers)
                return fresh.getresponse(), fresh
            except (http.client.HTTPException, OSError):
                self.discard(key, fresh)
                raise


_BLOB_POOL = ConnectionPool()
atexit.register(_BLOB_POOL.close_all)


def open_blob(location, headers=None, timeout=120):
    if urllib.request.urlopen is not _DEFAULT_URLOPEN:
        request = urllib.request.Request(location, headers=headers or {}) if headers else location
        return urllib.request.urlopen(request, timeout=timeout)
    return _BLOB_POOL.open(location, headers=headers, timeout=timeout)


class LocalFilesystemError(OSError):
    def __init__(self, error):
        super().__init__(getattr(error, "errno", None), str(error))
        self.cause = error


def is_retryable_http(code):
    return (500 <= code < 600) or code in RETRYABLE_HTTP_CODES


def is_local_fs_error(error):
    if isinstance(error, LocalFilesystemError):
        return True
    return isinstance(error, OSError) and error.errno in LOCAL_FS_ERRNOS


class ArtifactUnavailableError(RuntimeError):
    pass


class ArtifactLookupError(RuntimeError):
    def __init__(self, cause):
        super().__init__(str(cause))
        self.cause = cause


class SnapshotFetchError(RuntimeError):
    def __init__(self, failures):
        self.failures = list(failures)
        summary = ", ".join(f"{key}: {err}" for key, err in self.failures)
        super().__init__(summary)


class PartIntegrityError(SystemExit):
    pass


def api_error_body(error):
    if not hasattr(error, "github_body"):
        try:
            error.github_body = error.read(4096).decode("utf-8", errors="replace")
        except (OSError, http.client.HTTPException, ValueError):
            error.github_body = ""
    return error.github_body


def is_github_rate_limit(error):
    headers = error.headers or {}
    return error.code == 403 and (
        headers.get("X-RateLimit-Remaining") == "0" or headers.get("Retry-After") is not None
        or "rate limit" in api_error_body(error).lower()
    )


def is_github_api_auth_error(error):
    if not isinstance(error, urllib.error.HTTPError) or error.code not in (401, 403):
        return False
    url = getattr(error, "url", None) or (error.geturl() if hasattr(error, "geturl") else "")
    return bool(url) and url.startswith(f"{API}/") and not is_github_rate_limit(error)


def is_recoverable_artifact_error(error):
    if isinstance(error, (SystemExit, KeyboardInterrupt)) or is_local_fs_error(error):
        return False
    if isinstance(error, (ArtifactUnavailableError, ArtifactLookupError, zipfile.BadZipFile, zlib.error)):
        return True
    if is_github_api_auth_error(error):
        return False
    return isinstance(error, TRANSIENT_ERRORS)


def close_quietly(response):
    close = getattr(response, "close", None)
    if close is not None:
        try:
            close()
        except Exception:
            pass


def retry_after_seconds(headers):
    if not headers:
        return None
    raw = headers.get("Retry-After")
    if raw is None:
        return None
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return None
    return min(value, BACKOFF_CAP) if value >= 0 else None


def backoff_delay(attempt, retry_after=None, uniform=None):
    capped = min(BACKOFF_CAP, BACKOFF_BASE * (2 ** attempt))
    sampler = UNIFORM if uniform is None else uniform
    jittered = sampler(capped * 0.5, capped)
    if retry_after is not None:
        return max(jittered, min(retry_after, BACKOFF_CAP))
    return jittered


def log_retry(label, attempt, max_attempts, reason, delay):
    print(f"artifact_store: retry {attempt + 1}/{max_attempts - 1} for {label} after {reason} (sleep {delay:.2f}s)",
          file=sys.stderr)


def log_api_failure(path, error):
    headers = error.headers or {}
    body = api_error_body(error)
    try:
        payload = json.loads(body)
    except (ValueError, RecursionError):
        payload = None
    message = payload.get("message") if isinstance(payload, dict) else None
    snippet = " ".join((message if isinstance(message, str) else body).split())
    secret = os.environ.get("GH_TOKEN")
    if secret:
        snippet = snippet.replace(secret, "[redacted]")
    fields = ("X-RateLimit-Remaining", "X-RateLimit-Reset", "Retry-After")
    limits = " ".join(f"{key}={headers.get(key, '-')}" for key in fields)
    print(f"artifact_store: HTTP {error.code} for {path} {limits} message={json.dumps(snippet[:240])}",
          file=sys.stderr)


def api_retry_delay(error):
    headers = error.headers or {}
    delay = retry_after_seconds(headers)
    if delay is not None or error.code != 403 or headers.get("X-RateLimit-Remaining") != "0":
        return delay
    try:
        reset = float(headers.get("X-RateLimit-Reset"))
    except (TypeError, ValueError):
        return None
    return min(BACKOFF_CAP, max(0, reset - NOW()))


def classify_api_error(error, attempt, max_attempts, path):
    if isinstance(error, urllib.error.HTTPError):
        try:
            if attempt == max_attempts - 1 or not (is_retryable_http(error.code) or is_github_rate_limit(error)):
                log_api_failure(path, error)
                return None
            return f"HTTP {error.code}", api_retry_delay(error)
        finally:
            close_quietly(error)
    if is_local_fs_error(error) or attempt == max_attempts - 1:
        return None
    return type(error).__name__, None


def classify_signed_url_error(url, generation, error, attempt, max_attempts):
    if isinstance(error, urllib.error.HTTPError):
        headers = error.headers
        code = error.code
        close_quietly(error)
        if code in (401, 403):
            url.expire(generation)
            if attempt == max_attempts - 1:
                return None
            return f"HTTP {code}", None
        if is_retryable_http(code) and attempt < max_attempts - 1:
            url.note_failure(generation)
            return f"HTTP {code}", retry_after_seconds(headers)
        return None
    if is_local_fs_error(error) or attempt == max_attempts - 1:
        return None
    url.note_failure(generation)
    return type(error).__name__, None


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def token():
    value = os.environ.get("GH_TOKEN", "")
    if not value:
        sys.exit("artifact_store: GH_TOKEN is required")
    return value


def api_request(path):
    return urllib.request.Request(f"{API}{path}", headers={
        "Authorization": f"Bearer {token()}", "Accept": "application/vnd.github+json",
        "User-Agent": f"ardia-engine-ci ({REPO})", "X-GitHub-Api-Version": "2022-11-28"})


def api(path, sleep=None, uniform=None):
    wait = SLEEP if sleep is None else sleep
    request = api_request(path)
    for attempt in range(API_ATTEMPTS):
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                return json.load(response)
        except TRANSIENT_ERRORS as error:
            outcome = classify_api_error(error, attempt, API_ATTEMPTS, path)
            if outcome is None:
                raise
            reason, retry_after = outcome
        delay = backoff_delay(attempt, retry_after=retry_after, uniform=uniform)
        log_retry(f"api {path}", attempt, API_ATTEMPTS, reason, delay)
        wait(delay)


def trusted(run, branch):
    head = (run.get("head_repository") or {}).get("id")
    return (run.get("event") in TRUSTED_EVENTS and run.get("head_branch") == branch and head is not None
            and head == (run.get("repository") or {}).get("id") and run.get("path", "").split("@")[0] in TRUSTED_PATHS)


def trusted_run(run_id, branch):
    if run_id not in _runs:
        _runs[run_id] = api(f"/repos/{REPO}/actions/runs/{run_id}")
    return trusted(_runs[run_id], branch)


def usable(artifact, branch):
    run = artifact.get("workflow_run") or {}
    if artifact.get("expired") or run.get("id") is None:
        return False
    if run.get("head_branch") is not None and run["head_branch"] != branch:
        return False
    if run.get("repository_id") is not None and run.get("head_repository_id") is not None:
        if run["repository_id"] != run["head_repository_id"]:
            return False
    return trusted_run(run["id"], branch)


def iter_named_candidates(name, branch, limit=MAX_CANDIDATES):
    query = urllib.parse.urlencode({"name": name, "per_page": 100})
    listed = sorted(api(f"/repos/{REPO}/actions/artifacts?{query}").get("artifacts", []),
                    key=lambda a: (a["created_at"], a.get("id", 0)), reverse=True)
    yielded = 0
    for artifact in listed[:MAX_CANDIDATES]:
        if usable(artifact, branch):
            yield artifact
            yielded += 1
            if yielded >= limit:
                return


def named(name, branch):
    return next(iter_named_candidates(name, branch, limit=1), None)


class SignedUrl:
    def __init__(self, artifact):
        self.artifact = artifact
        self.lock = threading.Lock()
        self.value = None
        self.generation = 0
        self.failures = 0

    def get(self):
        with self.lock:
            if self.value is None:
                self.value = redirect_location(self.artifact)
                self.generation += 1
                self.failures = 0
            return self.value, self.generation

    def expire(self, generation):
        with self.lock:
            if generation == self.generation:
                self.value = None
                self.failures = 0

    def note_failure(self, generation):
        with self.lock:
            if generation == self.generation and self.value is not None:
                self.failures += 1
                if self.failures >= URL_REFRESH_AFTER_ERRORS:
                    self.value = None
                    self.failures = 0
                    return True
            return False


def redirect_location(artifact, sleep=None, uniform=None):
    wait = SLEEP if sleep is None else sleep
    opener = urllib.request.build_opener(NoRedirect)
    path = f"/repos/{REPO}/actions/artifacts/{artifact['id']}/zip"
    request = api_request(path)
    for attempt in range(API_ATTEMPTS):
        try:
            response = opener.open(request, timeout=60)
            close_quietly(response)
            sys.exit(f"artifact_store: {artifact['name']} answered without a redirect")
        except TRANSIENT_ERRORS as error:
            if isinstance(error, urllib.error.HTTPError) and error.code in (301, 302, 303, 307, 308):
                location = error.headers.get("Location") if error.headers else None
                close_quietly(error)
                if not location:
                    sys.exit(f"artifact_store: {artifact['name']} redirected without a Location header")
                return location
            outcome = classify_api_error(error, attempt, API_ATTEMPTS, path)
            if outcome is None:
                raise
            reason, retry_after = outcome
        delay = backoff_delay(attempt, retry_after=retry_after, uniform=uniform)
        log_retry(f"redirect {artifact['name']}", attempt, API_ATTEMPTS, reason, delay)
        wait(delay)


def blob_size(url, sleep=None, uniform=None):
    wait = SLEEP if sleep is None else sleep
    for attempt in range(BLOB_SIZE_ATTEMPTS):
        location, generation = url.get()
        try:
            with open_blob(location, headers={"Range": "bytes=0-0"}, timeout=60) as response:
                total = (response.headers.get("Content-Range") or "").rpartition("/")[2]
                if response.status == 206:
                    response.read(1)
                    response.read(1)
                return int(total) if response.status == 206 and total.isdigit() else None
        except TRANSIENT_ERRORS as error:
            outcome = classify_signed_url_error(url, generation, error, attempt, BLOB_SIZE_ATTEMPTS)
            if outcome is None:
                raise
            reason, retry_after = outcome
        delay = backoff_delay(attempt, retry_after=retry_after, uniform=uniform)
        log_retry("blob_size", attempt, BLOB_SIZE_ATTEMPTS, reason, delay)
        wait(delay)


def fetch_range(url, fd, start, end, sleep=None, uniform=None):
    wait = SLEEP if sleep is None else sleep
    offset = start
    data = bytearray() if fd is None else None
    for attempt in range(RANGE_ATTEMPTS):
        location, generation = url.get()
        try:
            with open_blob(location, headers={"Range": f"bytes={offset}-{end}"}, timeout=120) as response:
                status = getattr(response, "status", 206)
                if status != 206:
                    raise IOError(f"unexpected status {status} for range {offset}-{end}")
                headers = getattr(response, "headers", None)
                content_range = headers.get("Content-Range") if headers else None
                if content_range and not content_range.startswith(f"bytes {offset}-{end}/"):
                    raise IOError(f"unexpected Content-Range {content_range!r} for range {offset}-{end}")
                while True:
                    block = response.read(1 << 22)
                    if not block:
                        break
                    remaining = end + 1 - offset
                    if len(block) > remaining:
                        raise IOError(f"overlong read for range {start}-{end}")
                    if data is not None:
                        data.extend(block)
                        offset += len(block)
                        continue
                    view = memoryview(block)
                    while view:
                        try:
                            written = os.pwrite(fd, view, offset)
                        except OSError as error:
                            raise LocalFilesystemError(error) from error
                        if written <= 0:
                            raise LocalFilesystemError(IOError("short pwrite"))
                        offset += written
                        view = view[written:]
            if offset != end + 1:
                raise IOError(f"short read: {offset - start} of {end + 1 - start} bytes")
            return data
        except TRANSIENT_ERRORS as error:
            outcome = classify_signed_url_error(url, generation, error, attempt, RANGE_ATTEMPTS)
            if outcome is None:
                raise
            reason, retry_after = outcome
        delay = backoff_delay(attempt, retry_after=retry_after, uniform=uniform)
        log_retry(f"range {start}-{end} (at {offset})", attempt, RANGE_ATTEMPTS, reason, delay)
        wait(delay)


def download_unranged(url, tmp, sleep=None, uniform=None):
    wait = SLEEP if sleep is None else sleep
    for attempt in range(UNRANGED_ATTEMPTS):
        location, generation = url.get()
        try:
            tmp.seek(0)
            tmp.truncate(0)
        except OSError as error:
            raise LocalFilesystemError(error) from error
        try:
            with open_blob(location, timeout=120) as response:
                expected_header = response.headers.get("Content-Length") if response.headers else None
                expected = int(expected_header) if expected_header and expected_header.isdigit() else None
                written = 0
                while True:
                    block = response.read(1 << 22)
                    if not block:
                        break
                    try:
                        tmp.write(block)
                    except OSError as error:
                        raise LocalFilesystemError(error) from error
                    written += len(block)
            if expected is not None and written != expected:
                raise IOError(f"short read: {written} of {expected} bytes")
            try:
                tmp.flush()
            except OSError as error:
                raise LocalFilesystemError(error) from error
            return
        except TRANSIENT_ERRORS as error:
            outcome = classify_signed_url_error(url, generation, error, attempt, UNRANGED_ATTEMPTS)
            if outcome is None:
                raise
            reason, retry_after = outcome
        delay = backoff_delay(attempt, retry_after=retry_after, uniform=uniform)
        log_retry("download_unranged", attempt, UNRANGED_ATTEMPTS, reason, delay)
        wait(delay)


def ranged_download(url, tmp, sleep=None, uniform=None):
    size = blob_size(url, sleep=sleep, uniform=uniform)
    if size is None:
        download_unranged(url, tmp, sleep=sleep, uniform=uniform)
        return
    try:
        tmp.truncate(size)
        tmp.flush()
    except OSError as error:
        raise LocalFilesystemError(error) from error
    spans = [(start, min(start + CHUNK, size) - 1) for start in range(0, size, CHUNK)]
    with concurrent.futures.ThreadPoolExecutor(max_workers=STREAMS_PER_FILE) as pool:
        for future in [pool.submit(fetch_range, url, tmp.fileno(), a, b, sleep, uniform) for a, b in spans]:
            future.result()


class RangeReader(io.RawIOBase):
    block_size = 32 << 20

    def __init__(self, url, size, pool):
        self.url = url
        self.size = size
        self.pool = pool
        self.offset = 0
        self.blocks = {}

    def readable(self):
        return True

    def seekable(self):
        return True

    def seek(self, offset, whence=os.SEEK_SET):
        pos = (0, self.offset, self.size)[whence] + offset
        if pos < 0:
            raise OSError("negative seek")
        self.offset = pos
        return pos

    def readinto(self, buffer):
        if self.offset >= self.size:
            return 0
        start = self.offset - self.offset % self.block_size
        limit = min(start + STREAMS_PER_FILE * self.block_size, self.size)
        for block in list(self.blocks):
            if not start <= block < limit:
                self.blocks.pop(block).cancel()
        for block in range(start, limit, self.block_size):
            if block not in self.blocks:
                end = min(block + self.block_size, self.size) - 1
                self.blocks[block] = self.pool.submit(fetch_range, self.url, None, block, end)
        data = memoryview(self.blocks[start].result())
        chunk = data[self.offset - start:self.offset - start + len(buffer)]
        buffer[:len(chunk)] = chunk
        self.offset += len(chunk)
        return len(chunk)


def extract(source, artifact, dest, digests=None):
    dest_resolved = dest.resolve()
    with zipfile.ZipFile(source) as archive:
        for member in archive.infolist():
            target = (dest / member.filename).resolve()
            if dest_resolved not in target.parents and target != dest_resolved:
                sys.exit(f"artifact_store: {artifact['name']} has an entry outside its folder: {member.filename}")
        for member in archive.infolist():
            if member.is_dir():
                archive.extract(member, dest)
                continue
            target = dest / member.filename
            target.parent.mkdir(parents=True, exist_ok=True)
            hasher = hashlib.sha256() if digests is not None else None
            with archive.open(member) as src, target.open("wb") as output:
                while True:
                    chunk = src.read(4 << 20)
                    if not chunk:
                        break
                    output.write(chunk)
                    if hasher is not None:
                        hasher.update(chunk)
            if hasher is not None:
                st = os.lstat(target)
                rel = target.relative_to(dest).as_posix()
                digests[rel] = {
                    "sha256": hasher.hexdigest(),
                    "size": st.st_size,
                    "mtime_ns": st.st_mtime_ns,
                    "ino": st.st_ino,
                    "dev": st.st_dev,
                }


def download(artifact, dest):
    dest = pathlib.Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    url = SignedUrl(artifact)
    digests = getattr(_stream_ctx, "digests", None)
    shared_pool = getattr(_stream_ctx, "pool", None)
    size = blob_size(url)
    if size is None:
        with tempfile.TemporaryFile(dir=dest.parent) as tmp:
            download_unranged(url, tmp)
            extract(tmp, artifact, dest, digests=digests)
    elif shared_pool is not None:
        with io.BufferedReader(RangeReader(url, size, shared_pool)) as source:
            extract(source, artifact, dest, digests=digests)
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=STREAMS_PER_FILE) as pool:
            with io.BufferedReader(RangeReader(url, size, pool)) as source:
                extract(source, artifact, dest, digests=digests)
    run_id = (artifact.get("workflow_run") or {}).get("id", "unknown")
    size_gib = artifact.get("size_in_bytes", 0) / 2**30
    print(f"artifact_store: {artifact['name']} ({size_gib:.2f} GiB) from run {run_id}", file=sys.stderr)


def fetch_artifact(name, dest, branch):
    try:
        artifact = named(name, branch)
    except BaseException as error:
        if is_recoverable_artifact_error(error):
            raise ArtifactLookupError(error) from error
        raise
    if artifact is None:
        raise ArtifactUnavailableError(f"artifact_store: no unexpired artifact {name} on {branch or 'any branch'}")
    download(artifact, dest)


def fetch(name, dest, branch):
    try:
        fetch_artifact(name, dest, branch)
    except ArtifactUnavailableError as error:
        sys.exit(str(error))


def iter_seeded_with_run_suffix(name, branch, limit=MAX_CANDIDATES):
    query = urllib.parse.urlencode({"branch": branch, "per_page": 10})
    yielded = 0
    for run in api(f"/repos/{REPO}/actions/workflows/engine-seed.yml/runs?{query}").get("workflow_runs", []):
        _runs[run["id"]] = run
        if not trusted(run, branch):
            continue
        artifacts = api(f"/repos/{REPO}/actions/runs/{run['id']}/artifacts?per_page=100").get("artifacts", [])
        found = sorted(
            [a for a in artifacts if a["name"].startswith(name + "-") and not a.get("expired")],
            key=lambda a: (a["created_at"], a.get("id", 0)),
            reverse=True,
        )
        for artifact in found:
            yield artifact
            yielded += 1
            if yielded >= limit:
                return


def seeded_with_run_suffix(name, branch):
    return next(iter_seeded_with_run_suffix(name, branch, limit=1), None)


def iter_index_candidates(prefix, branch, max_candidates=MAX_INDEX_CANDIDATES):
    seen_ids = set()
    for kind in ("index", "seed-index"):
        name = f"{prefix}-{kind}"
        yielded = 0
        for artifact in iter_named_candidates(name, branch, limit=max_candidates):
            artifact_id = artifact.get("id")
            if artifact_id is not None and artifact_id in seen_ids:
                continue
            if artifact_id is not None:
                seen_ids.add(artifact_id)
            yield artifact
            yielded += 1
            if yielded >= max_candidates:
                break
        if yielded < max_candidates:
            try:
                for artifact in iter_seeded_with_run_suffix(name, branch, limit=max_candidates - yielded):
                    artifact_id = artifact.get("id")
                    if artifact_id is not None and artifact_id in seen_ids:
                        continue
                    if artifact_id is not None:
                        seen_ids.add(artifact_id)
                    yield artifact
                    yielded += 1
                    if yielded >= max_candidates:
                        break
            except BaseException as error:
                if not is_recoverable_artifact_error(error):
                    raise
                print(f"artifact_store: legacy seed lookup for {name} failed ({error}); continuing", file=sys.stderr)


def fetch_index(prefix, kind, dest, run, branch):
    name = f"{prefix}-{kind}"
    if run:
        if not trusted_run(int(run), branch):
            sys.exit(f"artifact_store: run {run} isn't a trusted run on {branch}")
        artifacts = api(f"/repos/{REPO}/actions/runs/{run}/artifacts?per_page=100").get("artifacts", [])
        found = [a for a in artifacts if not a.get("expired") and (a["name"] == name or a["name"].startswith(name + "-"))]
        best = max(found, key=lambda a: a["created_at"]) if found else None
    else:
        best = named(name, branch) or seeded_with_run_suffix(name, branch)
    if best is None:
        print("found=false\nname=")
        return
    download(best, dest)
    print(f"found=true\nname={best['name']}")


def part_jobs(index, parts, streaming=False):
    parts = pathlib.Path(parts)
    base_jobs = [(f"base-{i}", key, parts / f"base-{i}") for i, key in enumerate(index["base"]["keys"], 1)]
    out_job = ("out", index["out"]["key"], parts / PART_DIRS["out"])
    overlay_job = ("overlay", index["overlay"]["key"], parts / PART_DIRS["overlay"])
    listing_job = ("listing", index["listing"]["key"], parts / PART_DIRS["listing"])
    if streaming:
        jobs = [listing_job, overlay_job]
        if base_jobs:
            jobs.append(base_jobs[0])
        jobs.append(out_job)
        jobs.extend(base_jobs[1:])
        return jobs
    return [out_job, *base_jobs, overlay_job, listing_job]


def sanitized_unpack_env():
    return {k: v for k, v in os.environ.items() if k not in ("GH_TOKEN", "TRIPWIRE_KEY")}


def unpack_tools():
    zstd_bin = shutil.which("zstd")
    tar_bin = shutil.which("bsdtar") or shutil.which("tar")
    if not zstd_bin:
        sys.exit("artifact_store: zstd is required for --unpack-root")
    if not tar_bin:
        sys.exit("artifact_store: bsdtar or tar is required for --unpack-root")
    return zstd_bin, tar_bin


def prepare_unpack_root(root):
    root = pathlib.Path(root)
    if root.exists():
        if not root.is_dir() or os.listdir(root):
            sys.exit(f"artifact_store: {root} isn't empty")
        return root
    try:
        root.mkdir(parents=True, exist_ok=True)
    except PermissionError:
        env = sanitized_unpack_env()
        subprocess.run(["sudo", "mkdir", "-p", str(root)], check=True, env=env)
        subprocess.run(["sudo", "chown", f"{os.getuid()}:{os.getgid()}", str(root)], check=True, env=env)
    return root


def clear_unpack_root(root, parts):
    root = pathlib.Path(root)
    if root.is_dir():
        for entry in list(root.iterdir()):
            remove_path(entry)
    remove_path(pathlib.Path(parts) / "listing.tsv")
    remove_path(pathlib.Path(parts) / ".listing.tsv.tmp")


def part_expected_digests(index, folder):
    if folder == "listing":
        return [("listing.zst", index["listing"]["sha256"])]
    if folder == "overlay":
        return [("part.tar.zst", index["overlay"]["sha256"])]
    if folder == "out":
        expected = [("part.tar.zst", index["out"]["sha256"])]
        mtimes_sha = index["out"].get("mtimes_sha256")
        if mtimes_sha:
            expected.append(("mtimes.gz", mtimes_sha))
        return expected
    if folder.startswith("base-"):
        pieces = index["base"].get("pieces")
        if isinstance(pieces, list) and len(pieces) == len(index["base"]["keys"]):
            piece_idx = int(folder.split("-", 1)[1]) - 1
            return [("piece", pieces[piece_idx])]
        return None
    return []


def verify_folder_digests(index, dest, folder, folder_digests):
    expected = part_expected_digests(index, folder)
    if expected is None:
        return False
    for filename, want_sha in expected:
        entry = (folder_digests or {}).get(filename)
        if isinstance(entry, dict) and isinstance(entry.get("sha256"), str):
            actual = entry["sha256"]
        else:
            path = pathlib.Path(dest) / filename
            if not path.is_file():
                raise PartIntegrityError(f"snapshot: {folder}/{filename} is missing")
            actual = snapshot_index.tree_scan.digest(path)
        if actual != want_sha:
            raise PartIntegrityError(f"snapshot: {folder} doesn't match its SHA-256")
    return True


def verify_legacy_base_digests(index, parts):
    base_paths = snapshot_index.part_files(index, str(parts), "base")
    combined, _ = snapshot_index.legacy_base(base_paths)
    if combined != index["base"]["sha256"]:
        raise PartIntegrityError("snapshot: the base doesn't match its SHA-256")


class StreamUnpacker:
    def __init__(self, index, parts, root):
        self.index = index
        self.parts = pathlib.Path(parts)
        self.root = pathlib.Path(root)
        self.zstd_bin, self.tar_bin = unpack_tools()
        self.env = sanitized_unpack_env()
        self.base_count = len(index["base"]["keys"])
        pieces = index["base"].get("pieces")
        self.base_per_piece = isinstance(pieces, list) and len(pieces) == self.base_count
        self.lock = threading.Lock()
        self.cond = threading.Condition(self.lock)
        self.ready_base = {}
        self.overlay_path = None
        self.aborted = False
        self.error = None
        self.procs = []
        self.threads = []
        self._start_thread(self._run_base_and_overlay)

    def _start_thread(self, target, *args):
        thread = threading.Thread(target=self._run_guarded, args=(target, *args), daemon=True)
        with self.lock:
            self.threads.append(thread)
        thread.start()

    def _run_guarded(self, target, *args):
        try:
            target(*args)
        except BaseException as error:
            with self.lock:
                if self.aborted and isinstance(error, (BrokenPipeError, OSError)):
                    return
                if self.error is None:
                    self.error = error
                self.aborted = True
                self.cond.notify_all()
            self._terminate_procs()

    def _spawn(self, args, **kwargs):
        with self.lock:
            if self.aborted:
                raise RuntimeError("unpacker aborted")
            proc = subprocess.Popen(args, env=self.env, **kwargs)
            self.procs.append(proc)
            return proc

    def _terminate_procs(self):
        with self.lock:
            procs = list(self.procs)
        for proc in procs:
            if proc.poll() is None:
                try:
                    proc.terminate()
                except OSError:
                    pass
        for proc in procs:
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    proc.kill()
                except OSError:
                    pass
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    pass

    def _extract_archive_file(self, archive_path):
        zstd_proc = self._spawn([self.zstd_bin, "-d", "-T0", "-q", "-c", str(archive_path)], stdout=subprocess.PIPE)
        try:
            tar_proc = self._spawn(
                [self.tar_bin, "-xpf", "-", "--no-same-owner", "-C", str(self.root)],
                stdin=zstd_proc.stdout,
            )
        finally:
            if zstd_proc.stdout is not None:
                zstd_proc.stdout.close()
        tar_rc = tar_proc.wait()
        zstd_rc = zstd_proc.wait()
        if zstd_rc != 0 or tar_rc != 0:
            raise RuntimeError(f"artifact_store: failed to unpack {archive_path} (zstd={zstd_rc}, tar={tar_rc})")

    def _decompress_listing(self, listing_path):
        with self.lock:
            if self.aborted:
                return
        fd, tmp_name = tempfile.mkstemp(prefix=".listing-", suffix=".tmp", dir=self.parts)
        tmp_path = pathlib.Path(tmp_name)
        final_path = self.parts / "listing.tsv"
        try:
            with os.fdopen(fd, "wb") as output:
                proc = self._spawn([self.zstd_bin, "-d", "-q", "-c", str(listing_path)], stdout=output)
                rc = proc.wait()
            if rc != 0:
                raise RuntimeError(f"artifact_store: failed to decompress {listing_path} (zstd={rc})")
            with self.lock:
                if self.aborted:
                    return
                os.replace(tmp_path, final_path)
        finally:
            remove_path(tmp_path)

    def _wait_for_base_piece(self, piece_idx):
        with self.cond:
            while not self.aborted and piece_idx not in self.ready_base:
                self.cond.wait()
            if self.aborted:
                return None
            return self.ready_base[piece_idx]

    def _run_base_and_overlay(self):
        if not self.base_per_piece:
            with self.cond:
                while not self.aborted and len(self.ready_base) < self.base_count:
                    self.cond.wait()
                if self.aborted:
                    return
            verify_legacy_base_digests(self.index, self.parts)
        first_piece = self._wait_for_base_piece(1)
        if first_piece is None:
            return
        zstd_proc = self._spawn([self.zstd_bin, "-d", "-T0", "-q"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        try:
            tar_proc = self._spawn(
                [self.tar_bin, "-xpf", "-", "--no-same-owner", "-C", str(self.root)],
                stdin=zstd_proc.stdout,
            )
        finally:
            if zstd_proc.stdout is not None:
                zstd_proc.stdout.close()
        try:
            for piece_idx in range(1, self.base_count + 1):
                piece_path = first_piece if piece_idx == 1 else self._wait_for_base_piece(piece_idx)
                if piece_path is None:
                    break
                with pathlib.Path(piece_path).open("rb") as src:
                    while True:
                        with self.lock:
                            if self.aborted:
                                break
                        chunk = src.read(4 << 20)
                        if not chunk:
                            break
                        zstd_proc.stdin.write(chunk)
        finally:
            if zstd_proc.stdin is not None:
                try:
                    zstd_proc.stdin.close()
                except OSError:
                    pass
        tar_rc = tar_proc.wait()
        zstd_rc = zstd_proc.wait()
        with self.lock:
            if self.aborted:
                return
        if zstd_rc != 0 or tar_rc != 0:
            raise RuntimeError(f"artifact_store: failed to unpack base (zstd={zstd_rc}, tar={tar_rc})")
        with self.cond:
            while not self.aborted and self.overlay_path is None:
                self.cond.wait()
            if self.aborted:
                return
            overlay_path = self.overlay_path
        self._extract_archive_file(overlay_path)

    def on_part_ready(self, folder, dest, folder_digests):
        with self.lock:
            if self.error is not None:
                raise self.error
        verify_folder_digests(self.index, dest, folder, folder_digests)
        dest = pathlib.Path(dest)
        if folder == "listing":
            self._start_thread(self._decompress_listing, dest / "listing.zst")
        elif folder == "out":
            self._start_thread(self._extract_archive_file, dest / "part.tar.zst")
        elif folder == "overlay":
            with self.cond:
                self.overlay_path = dest / "part.tar.zst"
                self.cond.notify_all()
        elif folder.startswith("base-"):
            piece_idx = int(folder.split("-", 1)[1])
            with self.cond:
                self.ready_base[piece_idx] = dest / "piece"
                self.cond.notify_all()

    def finish(self):
        with self.lock:
            threads = list(self.threads)
        for thread in threads:
            thread.join()
        with self.lock:
            if self.error is not None:
                raise self.error

    def abort(self):
        with self.cond:
            self.aborted = True
            self.cond.notify_all()
        self._terminate_procs()
        with self.lock:
            threads = list(self.threads)
        for thread in threads:
            thread.join()
        clear_unpack_root(self.root, self.parts)


def remove_path(path):
    path = pathlib.Path(path)
    try:
        if path.is_symlink() or path.is_file():
            path.unlink()
        elif path.is_dir():
            shutil.rmtree(path)
    except FileNotFoundError:
        return
    except OSError as error:
        raise LocalFilesystemError(error) from error


def write_inline_digests(parts, digests_by_folder):
    files = {
        f"{folder}/{rel}": entry
        for folder, entries in digests_by_folder.items()
        for rel, entry in entries.items()
    }
    target = pathlib.Path(parts) / INLINE_DIGESTS_FILE
    if not files:
        remove_path(target)
        return
    record = {"format": 1, "files": files}
    if len(os.environ.get("TRIPWIRE_KEY", "").encode()) >= 32:
        record["mac"] = snapshot_index.signature(record)
    tmp = pathlib.Path(parts) / f".{INLINE_DIGESTS_FILE}.tmp"
    try:
        tmp.write_text(json.dumps(record, sort_keys=True))
        os.replace(tmp, target)
    except OSError as error:
        try:
            tmp.unlink()
        except OSError:
            pass
        raise LocalFilesystemError(error) from error


def fetch_part_with_pool(fn, key, dest, branch, stream_pool):
    digests = {}
    _stream_ctx.pool = stream_pool
    _stream_ctx.digests = digests
    try:
        fn(key, dest, branch)
    finally:
        _stream_ctx.pool = None
        _stream_ctx.digests = None
    return digests


def fetch_snapshot_parts(index, parts, branch, reusable=None, digests_by_folder=None, unpacker=None):
    parts = pathlib.Path(parts)
    parts.mkdir(parents=True, exist_ok=True)
    jobs = part_jobs(index, parts, streaming=unpacker is not None)
    desired = {folder: key for folder, key, _ in jobs}
    if reusable is not None:
        for folder in list(reusable):
            if desired.get(folder) != reusable[folder]:
                remove_path(parts / folder)
                reusable.pop(folder, None)
                if digests_by_folder is not None:
                    digests_by_folder.pop(folder, None)
    for entry in parts.iterdir():
        if entry.name.startswith("base-") and entry.name not in desired and entry.is_dir():
            remove_path(entry)
            if digests_by_folder is not None:
                digests_by_folder.pop(entry.name, None)
    to_fetch = []
    for folder, key, dest in jobs:
        if reusable is not None and reusable.get(folder) == key and dest.is_dir():
            print(f"artifact_store: reusing {folder} ({key})", file=sys.stderr)
            if unpacker is not None:
                unpacker.on_part_ready(folder, dest, (digests_by_folder or {}).get(folder))
            continue
        remove_path(dest)
        if digests_by_folder is not None:
            digests_by_folder.pop(folder, None)
        to_fetch.append((folder, key, dest))
    if not to_fetch:
        return
    fatal_error = None
    recoverable_errors = []
    part_workers = PARALLEL_PARTS_STREAMING if unpacker is not None else PARALLEL_PARTS
    with concurrent.futures.ThreadPoolExecutor(max_workers=MAX_CONCURRENT_STREAMS) as stream_pool, \
            concurrent.futures.ThreadPoolExecutor(max_workers=part_workers) as pool:
        futures = {
            pool.submit(fetch_part_with_pool, fetch_artifact, key, dest, branch, stream_pool): (folder, key, dest)
            for folder, key, dest in to_fetch
        }
        for future in concurrent.futures.as_completed(futures):
            folder, key, dest = futures[future]
            try:
                part_digests = future.result()
            except concurrent.futures.CancelledError:
                continue
            except BaseException as error:
                shutil.rmtree(dest, ignore_errors=True)
                if reusable is not None:
                    reusable.pop(folder, None)
                if digests_by_folder is not None:
                    digests_by_folder.pop(folder, None)
                for pending in futures:
                    pending.cancel()
                if is_recoverable_artifact_error(error):
                    recoverable_errors.append((key, error))
                elif fatal_error is None:
                    fatal_error = error
            else:
                if reusable is not None:
                    reusable[folder] = key
                if digests_by_folder is not None:
                    digests_by_folder[folder] = part_digests
                if unpacker is not None and fatal_error is None and not recoverable_errors:
                    try:
                        unpacker.on_part_ready(folder, dest, part_digests)
                    except BaseException as error:
                        for pending in futures:
                            pending.cancel()
                        fatal_error = error
    if fatal_error is not None:
        raise fatal_error
    if recoverable_errors:
        raise SnapshotFetchError(recoverable_errors)


def fetch_parts(index_file, parts, branch):
    index = json.loads(pathlib.Path(index_file).read_text())
    parts = pathlib.Path(parts)
    parts.mkdir(parents=True, exist_ok=True)
    remove_path(parts / INLINE_DIGESTS_FILE)
    jobs = [(f"base-{i}", key, parts / f"base-{i}") for i, key in enumerate(index["base"]["keys"], 1)]
    jobs += [(PART_DIRS[part], index[part]["key"], parts / PART_DIRS[part]) for part in ("overlay", "out", "listing")]
    digests_by_folder = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=MAX_CONCURRENT_STREAMS) as stream_pool, \
            concurrent.futures.ThreadPoolExecutor(max_workers=PARALLEL_PARTS) as pool:
        futures = [
            (folder, pool.submit(fetch_part_with_pool, fetch, key, dest, branch, stream_pool))
            for folder, key, dest in jobs
        ]
        first_error = None
        for folder, future in futures:
            try:
                digests_by_folder[folder] = future.result()
            except BaseException as error:
                if first_error is None:
                    first_error = error
        if first_error is not None:
            raise first_error
    write_inline_digests(parts, digests_by_folder)


def publish_index_copies(src, dest_dirs):
    prepared = []
    try:
        for dest_dir in dest_dirs:
            target_dir = pathlib.Path(dest_dir)
            target_dir.mkdir(parents=True, exist_ok=True)
            tmp = target_dir / ".index.json.tmp"
            shutil.copyfile(src, tmp)
            prepared.append((tmp, target_dir / "index.json"))
    except BaseException:
        for tmp, _ in prepared:
            try:
                tmp.unlink()
            except OSError:
                pass
        raise
    published = []
    try:
        for tmp, final in prepared:
            os.replace(tmp, final)
            published.append(final)
    except BaseException:
        for final in published:
            try:
                final.unlink()
            except OSError:
                pass
        for tmp, _ in prepared:
            try:
                tmp.unlink()
            except OSError:
                pass
        raise


def fetch_tree(prefix, parts, branch, index_dest=None, max_candidates=MAX_INDEX_CANDIDATES,
               check_signature=False, require_complete=False, unpack_root=None):
    if not prefix or not parts:
        sys.exit("artifact_store: fetch-tree requires --prefix and --parts")
    if max_candidates < 1:
        sys.exit("artifact_store: --max-candidates must be at least 1")
    parts = pathlib.Path(parts)
    parts.mkdir(parents=True, exist_ok=True)
    if unpack_root is not None:
        unpack_root = prepare_unpack_root(unpack_root)
    stale_index = parts / "index.json"
    if stale_index.exists():
        stale_index.unlink()
    remove_path(parts / INLINE_DIGESTS_FILE)
    if index_dest:
        stale_dest_index = pathlib.Path(index_dest) / "index.json"
        if stale_dest_index.exists():
            stale_dest_index.unlink()
    reusable = {}
    digests_by_folder = {}
    failed_keys = set()
    tried = 0
    last_error = None
    saw_incomplete = False
    for candidate in iter_index_candidates(prefix, branch, max_candidates=max_candidates):
        run_id = (candidate.get("workflow_run") or {}).get("id", "unknown")
        stage_dir = pathlib.Path(tempfile.mkdtemp(prefix=".index-", dir=parts))
        try:
            try:
                download(candidate, stage_dir)
            except BaseException as error:
                if not is_recoverable_artifact_error(error):
                    raise
                tried += 1
                last_error = error
                print(f"artifact_store: index {candidate['name']} from run {run_id} failed ({error}); "
                      f"trying earlier snapshot", file=sys.stderr)
                continue
            stage_index = stage_dir / "index.json"
            if not stage_index.is_file():
                sys.exit(f"artifact_store: {candidate['name']} from run {run_id} has no index.json")
            try:
                index = json.loads(stage_index.read_text())
            except json.JSONDecodeError as error:
                sys.exit(f"artifact_store: {candidate['name']} from run {run_id} has invalid index.json: {error}")
            if check_signature:
                snapshot_index.check_signature(index, prefix=prefix)
            _, complete = snapshot_index.validate_keys(index, prefix=prefix)
            if require_complete and not complete:
                saw_incomplete = True
                print(f"artifact_store: skipping incomplete {candidate['name']} from run {run_id}", file=sys.stderr)
                continue
            needed_keys = {key for _, key, _ in part_jobs(index, parts)}
            overlap = sorted(needed_keys & failed_keys)
            if overlap:
                print(f"artifact_store: skipping {candidate['name']} from run {run_id}: "
                      f"references already-failed part(s) {', '.join(overlap)}", file=sys.stderr)
                continue
            tried += 1
            unpacker = StreamUnpacker(index, parts, unpack_root) if unpack_root is not None else None
            try:
                fetch_snapshot_parts(
                    index,
                    parts,
                    branch,
                    reusable=reusable,
                    digests_by_folder=digests_by_folder,
                    unpacker=unpacker,
                )
                if unpacker is not None:
                    unpacker.finish()
                write_inline_digests(parts, digests_by_folder)
                dest_dirs = [parts] + ([index_dest] if index_dest else [])
                publish_index_copies(stage_index, dest_dirs)
            except SnapshotFetchError as error:
                if unpacker is not None:
                    unpacker.abort()
                for key, failure in error.failures:
                    if not isinstance(failure, ArtifactLookupError):
                        failed_keys.add(key)
                last_error = error
                print(f"artifact_store: snapshot {candidate['name']} from run {run_id} failed ({error}); "
                      f"trying earlier snapshot", file=sys.stderr)
                continue
            except BaseException:
                if unpacker is not None:
                    unpacker.abort()
                raise
            print(f"found=true\nname={candidate['name']}\nrun={run_id}")
            print(f"artifact_store: restored {candidate['name']} from run {run_id} (attempt {tried})", file=sys.stderr)
            return candidate
        finally:
            shutil.rmtree(stage_dir, ignore_errors=True)
    if tried == 0 and saw_incomplete:
        sys.exit(f"artifact_store: the tree's seed for {prefix} hasn't finished")
    if tried == 0:
        sys.exit(f"artifact_store: no tree for {prefix}: a maintainer runs the Engine seed workflow")
    sys.exit(f"artifact_store: all {tried} trusted snapshot(s) for {prefix} failed (last error: {last_error})")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["fetch", "fetch-index", "fetch-parts", "fetch-tree"])
    p.add_argument("--name")
    p.add_argument("--dest")
    p.add_argument("--prefix")
    p.add_argument("--kind", choices=["seed-index", "index"])
    p.add_argument("--run", default="")
    p.add_argument("--index")
    p.add_argument("--parts")
    p.add_argument("--branch", default="main", choices=["main"])
    p.add_argument("--max-candidates", type=int, default=MAX_INDEX_CANDIDATES)
    p.add_argument("--check-signature", action="store_true")
    p.add_argument("--require-complete", action="store_true")
    p.add_argument("--unpack-root")
    a = p.parse_args()
    branch = a.branch
    if a.command == "fetch":
        fetch(a.name, a.dest, branch)
    elif a.command == "fetch-index":
        fetch_index(a.prefix, a.kind, a.dest, a.run, branch)
    elif a.command == "fetch-tree":
        fetch_tree(
            a.prefix,
            a.parts,
            branch,
            index_dest=a.dest,
            max_candidates=a.max_candidates,
            check_signature=a.check_signature,
            require_complete=a.require_complete,
            unpack_root=a.unpack_root,
        )
    else:
        fetch_parts(a.index, a.parts, branch)


if __name__ == "__main__":
    main()
