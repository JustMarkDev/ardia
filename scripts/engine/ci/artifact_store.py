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
  artifact_store.py fetch --name N --dest DIR [--branch main]
                                      the newest unexpired artifact called N from a run on the branch

Only artifacts from trusted runs count: Engine seed or Engine CI runs of this repository (not a fork) on main, started by
a push, a dispatch or the schedule, never by a pull request. Anything a pull request uploads, under any name, is ignored.
GH_TOKEN (actions: read) and GITHUB_REPOSITORY come from the job. Downloads follow GitHub's redirect without the token.
"""

import argparse
import concurrent.futures
import errno
import http.client
import json
import os
import pathlib
import random
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile

API = os.environ.get("GITHUB_API_URL", "https://api.github.com")
REPO = os.environ.get("GITHUB_REPOSITORY", "ardia-browser/ardia")
WORKFLOWS = ["engine-seed.yml", "engine-ci.yml"]
TRUSTED_EVENTS = {"push", "workflow_dispatch", "schedule"}
TRUSTED_PATHS = {f".github/workflows/{w}" for w in WORKFLOWS}
MAX_CANDIDATES = 100
CHUNK = 64 << 20
STREAMS_PER_FILE = 6
PARALLEL_PARTS = 4
API_ATTEMPTS = 5
BLOB_SIZE_ATTEMPTS = 5
RANGE_ATTEMPTS = 8
UNRANGED_ATTEMPTS = 6
BACKOFF_BASE = 0.5
BACKOFF_CAP = 30.0
URL_REFRESH_AFTER_ERRORS = 2
RETRYABLE_HTTP_CODES = {408, 429}
LOCAL_FS_ERRNOS = {errno.ENOSPC, errno.EBADF, errno.EROFS, errno.EACCES, errno.EPERM}
TRANSIENT_ERRORS = (urllib.error.URLError, http.client.HTTPException, OSError, TimeoutError)
SLEEP = time.sleep
UNIFORM = random.uniform
_runs = {}
PART_DIRS = {"overlay": "overlay", "out": "out", "listing": "listing"}


def is_retryable_http(code):
    return (500 <= code < 600) or code in RETRYABLE_HTTP_CODES


def is_local_fs_error(error):
    return isinstance(error, OSError) and error.errno in LOCAL_FS_ERRNOS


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


def classify_api_error(error, attempt, max_attempts):
    if isinstance(error, urllib.error.HTTPError):
        headers = error.headers
        code = error.code
        close_quietly(error)
        if not is_retryable_http(code) or attempt == max_attempts - 1:
            return None
        return f"HTTP {code}", retry_after_seconds(headers)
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


def api(path, sleep=None, uniform=None):
    wait = SLEEP if sleep is None else sleep
    request = urllib.request.Request(f"{API}{path}", headers={
        "Authorization": f"Bearer {token()}", "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28"})
    for attempt in range(API_ATTEMPTS):
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                return json.load(response)
        except TRANSIENT_ERRORS as error:
            outcome = classify_api_error(error, attempt, API_ATTEMPTS)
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
    return not artifact.get("expired") and run.get("id") is not None and trusted_run(run["id"], branch)


def named(name, branch):
    query = urllib.parse.urlencode({"name": name, "per_page": 100})
    listed = sorted(api(f"/repos/{REPO}/actions/artifacts?{query}").get("artifacts", []),
                    key=lambda a: a["created_at"], reverse=True)
    for artifact in listed[:MAX_CANDIDATES]:
        if usable(artifact, branch):
            return artifact
    return None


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
    request = urllib.request.Request(f"{API}/repos/{REPO}/actions/artifacts/{artifact['id']}/zip", headers={
        "Authorization": f"Bearer {token()}", "Accept": "application/vnd.github+json"})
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
            outcome = classify_api_error(error, attempt, API_ATTEMPTS)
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
        request = urllib.request.Request(location, headers={"Range": "bytes=0-0"})
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                total = (response.headers.get("Content-Range") or "").rpartition("/")[2]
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
    for attempt in range(RANGE_ATTEMPTS):
        location, generation = url.get()
        try:
            request = urllib.request.Request(location, headers={"Range": f"bytes={offset}-{end}"})
            with urllib.request.urlopen(request, timeout=120) as response:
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
                    view = memoryview(block)
                    while view:
                        written = os.pwrite(fd, view, offset)
                        if written <= 0:
                            raise IOError("short pwrite")
                        offset += written
                        view = view[written:]
            if offset != end + 1:
                raise IOError(f"short read: {offset - start} of {end + 1 - start} bytes")
            return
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
        tmp.seek(0)
        tmp.truncate(0)
        try:
            with urllib.request.urlopen(location, timeout=120) as response:
                expected_header = response.headers.get("Content-Length") if response.headers else None
                expected = int(expected_header) if expected_header and expected_header.isdigit() else None
                written = 0
                while True:
                    block = response.read(1 << 22)
                    if not block:
                        break
                    tmp.write(block)
                    written += len(block)
            if expected is not None and written != expected:
                raise IOError(f"short read: {written} of {expected} bytes")
            tmp.flush()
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
    tmp.truncate(size)
    tmp.flush()
    spans = [(start, min(start + CHUNK, size) - 1) for start in range(0, size, CHUNK)]
    with concurrent.futures.ThreadPoolExecutor(max_workers=STREAMS_PER_FILE) as pool:
        for future in [pool.submit(fetch_range, url, tmp.fileno(), a, b, sleep, uniform) for a, b in spans]:
            future.result()


def download(artifact, dest):
    dest = pathlib.Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=dest.parent, suffix=".zip") as tmp:
        ranged_download(SignedUrl(artifact), tmp)
        with zipfile.ZipFile(tmp.name) as archive:
            for member in archive.infolist():
                target = (dest / member.filename).resolve()
                if dest.resolve() not in target.parents and target != dest.resolve():
                    sys.exit(f"artifact_store: {artifact['name']} has an entry outside its folder: {member.filename}")
            archive.extractall(dest)
    print(f"artifact_store: {artifact['name']} ({artifact['size_in_bytes'] / 2**30:.2f} GiB) from run "
          f"{artifact['workflow_run']['id']}", file=sys.stderr)


def fetch(name, dest, branch):
    artifact = named(name, branch)
    if artifact is None:
        sys.exit(f"artifact_store: no unexpired artifact {name} on {branch or 'any branch'}")
    download(artifact, dest)


def seeded_with_run_suffix(name, branch):
    query = urllib.parse.urlencode({"branch": branch, "per_page": 10})
    for run in api(f"/repos/{REPO}/actions/workflows/engine-seed.yml/runs?{query}").get("workflow_runs", []):
        _runs[run["id"]] = run
        if not trusted(run, branch):
            continue
        artifacts = api(f"/repos/{REPO}/actions/runs/{run['id']}/artifacts?per_page=100").get("artifacts", [])
        found = [a for a in artifacts if a["name"].startswith(name + "-") and not a.get("expired")]
        if found:
            return max(found, key=lambda a: a["created_at"])
    return None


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


def fetch_parts(index_file, parts, branch):
    index = json.loads(pathlib.Path(index_file).read_text())
    jobs = [(key, pathlib.Path(parts) / f"base-{i}") for i, key in enumerate(index["base"]["keys"], 1)]
    jobs += [(index[part]["key"], pathlib.Path(parts) / folder) for part, folder in PART_DIRS.items()]
    with concurrent.futures.ThreadPoolExecutor(max_workers=PARALLEL_PARTS) as pool:
        for future in [pool.submit(fetch, key, dest, branch) for key, dest in jobs]:
            future.result()


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["fetch", "fetch-index", "fetch-parts"])
    p.add_argument("--name")
    p.add_argument("--dest")
    p.add_argument("--prefix")
    p.add_argument("--kind", choices=["seed-index", "index"])
    p.add_argument("--run", default="")
    p.add_argument("--index")
    p.add_argument("--parts")
    p.add_argument("--branch", default="main", choices=["main"])
    a = p.parse_args()
    branch = a.branch
    if a.command == "fetch":
        fetch(a.name, a.dest, branch)
    elif a.command == "fetch-index":
        fetch_index(a.prefix, a.kind, a.dest, a.run, branch)
    else:
        fetch_parts(a.index, a.parts, branch)


if __name__ == "__main__":
    main()
