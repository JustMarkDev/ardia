#!/usr/bin/env python3
import argparse
import gzip
import hashlib
import json
import os
import re
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LINUX_SCRIPTS = ROOT / "scripts/linux"
PIN = ROOT / "apps/browser/official-plugins.json"
HISTORY = ROOT / "apps/browser/official-plugins-history.json"
FETCHED_ERA_MARKER = "packages/shell/ios/PluginCore/OfficialInstaller.swift"
INSTALLER = ROOT / "apps/cli/install.sh"
NAME = re.compile(r"^[a-z0-9][a-z0-9-]{0,63}$")
VERSION = re.compile(r"^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}(-[a-z]{1,16}\.[0-9]{1,4})?$")
SHA = re.compile(r"^[0-9a-f]{64}$")
FILE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
RELEASE = re.compile(r"^https://github\.com/[A-Za-z0-9-]+/[A-Za-z0-9._-]+/releases/download/[A-Za-z0-9._-]+$")
ARTIFACTS = {
    "macos-arm64": "the plugin folder Ardia fetches on Install on macOS",
    "macos-arm64-standalone": "the macOS arm64 standalone command",
    "linux-arm64": "the Linux arm64 plugin folder",
    "linux-arm64-standalone": "the Linux arm64 standalone command",
    "linux-x64": "the plugin folder Ardia fetches on Install on Linux",
    "linux-x64-standalone": "the standalone command's tarball the Linux package bundles",
    "windows-x64": "the plugin folder Ardia fetches on Install on Windows x64",
    "windows-x64-standalone": "the Windows x64 standalone command",
    "windows-arm64": "the plugin folder Ardia fetches on Install on Windows arm64",
    "windows-arm64-standalone": "the Windows arm64 standalone command",
    "installer": "install.sh",
}
PLUGIN_FOLDERS = {"macos-arm64", "linux-x64", "linux-arm64", "windows-x64", "windows-arm64"}
WINDOWS_FOLDERS = {key for key in PLUGIN_FOLDERS if key.startswith("windows-")}
WINDOWS_RUNNABLE = (".exe", ".com", ".cmd", ".bat")
CLI_SIBLINGS = {
    "linux-x64": ("linux-arm64", "windows-x64", "windows-arm64"),
    "linux-x64-standalone": ("linux-arm64-standalone", "windows-x64-standalone", "windows-arm64-standalone"),
}
STANDALONE = {key for key in ARTIFACTS if key.endswith("-standalone")}
LINUX_CPUS = {"linux-x64": "x64", "linux-x64-standalone": "x64", "linux-arm64": "arm64", "linux-arm64-standalone": "arm64"}
LIMIT = 512 * 1024 * 1024
DEFAULT_PIN_JOBS = 6
DOWNLOAD_ATTEMPTS = 3
RETRY_DELAY_BASE = 0.25
RETRYABLE_HTTP_STATUS = {408, 429, 500, 502, 503, 504}
LOOPBACK_HOSTS = {"127.0.0.1", "localhost", "::1"}
KNOWN_LEGACY_ROOTS = {"Library/Application Support/Ardia/CLI"}
COMPONENT = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
ANCHOR = re.compile(r"^[A-Za-z][A-Za-z0-9]{0,39}$")
REGISTRY_VERSION = 1
DESCRIPTION = """Reads and verifies the official plugins pinned in apps/browser/official-plugins.json. Ardia doesn't bundle them:
Install fetches the pinned plugin folder for the current platform and checks it against the pin the app is signed with.
Every byte a script takes from a release goes through fetch(), which refuses an artifact whose SHA-256 isn't the pinned
one, a plugin folder that isn't <name>/ with its plugin.json, and a standalone command that isn't ardia-cli-<version>/.

  check                         the pin file is well formed, and apps/cli/install.sh is the pinned installer
  published <name> <artifact>   exits 0 when that artifact has a pinned SHA-256, 1 while it isn't published yet
  describe                      one provenance line per pinned plugin: name, version and the macOS folder's SHA-256
  fetch <name> <artifact> <out> one pinned plugin folder, standalone command or installer, verified (a
                                windows-* plugin folder must name only programs Windows runs: .exe, .com, .cmd, .bat)
  fixtures <out dir>            every published macos-arm64 artifact, verified, under its own file name: the local
                                copy the release smoke hands a hidden instance (ARDIA_INSTANCE officialPluginsFrom)
  signed-pin                    prints the pin as export-sign.sh puts it in Info.plist (ArdiaOfficialPlugins): the
                                file itself, less artifacts that aren't published yet, with each plugin's "trusted"
                                artifacts and bundled payload digests from earlier releases (official-plugins-history.json)
  history-check                 checks official-plugins-history.json against every v* tag: each tag that pinned a
                                macOS artifact of a plugin still in the pin has its entry, and a tag from before fetched official plugins has the
                                payload digest of the copy it bundled
  history-check --upcoming <tag> checks the current pin against that history entry before the tag exists
  registry                      prints the program registry (reserved names, legacy installs) the pin implies, the
                                JSON export-sign.sh puts in Info.plist as ArdiaProgramRegistry
  verify-registry <json>        checks a recorded registry against the pin
  pin [--jobs N] [--write-installer <path>] <name> <version>  writes the SHA-256s of <version>'s artifacts into the pin file;
                                for cli it also pins the linux-arm64 and windows-x64/arm64 archives once a release
                                publishes them, and requires them in every later release
  linux-cli [--cpu x64|arm64] <app version> <out> the pinned standalone ardia command, verified and renamed ardia-cli-<app version>, the
                                name and top folder the Linux engine's installer expects (ac_linux_cli.cc)

--from <dir|url> reads artifacts from a folder or URL (https:// or loopback http://) instead of the plugin's GitHub release."""


class PinError(Exception):
    pass


def fail(message):
    sys.exit(f"official-plugins: {message}")


def load(path=PIN):
    try:
        pin = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        fail(f"{path} can't be read: {error}")
    problems = problems_of(pin)
    if problems:
        fail(f"{path}: " + "; ".join(problems))
    return pin


def problems_of(pin):
    problems = []
    if not isinstance(pin, dict) or pin.get("version") != 1:
        return ["version must be 1"]
    names = set()
    legacy_programs = set()
    reserved_programs = set()
    for index, plugin in enumerate(pin.get("plugins", [])):
        where = f"plugins[{index}]"
        if not isinstance(plugin, dict):
            problems.append(f"{where} must be an object")
            continue
        name = plugin.get("name")
        if not isinstance(name, str) or not NAME.match(name) or name in names:
            problems.append(f"{where}.name must be a unique plugin name")
        names.add(name)
        for key in ("title", "blurb", "icon"):
            if not isinstance(plugin.get(key), str) or not plugin[key]:
                problems.append(f"{where}.{key} must be text")
        if not isinstance(plugin.get("version"), str) or not VERSION.match(plugin["version"]):
            problems.append(f"{where}.version must be a version")
        if "preselected" in plugin and plugin["preselected"] is not True:
            problems.append(f"{where}.preselected must be true or left out")
        aliases = plugin.get("anchorAliases", [])
        if not isinstance(aliases, list) or not all(isinstance(a, str) and ANCHOR.match(a) for a in aliases):
            problems.append(f"{where}.anchorAliases must be a list of Settings row names")
        reserved = plugin.get("reservedPrograms", [])
        if not isinstance(reserved, list) or not all(isinstance(r, str) and NAME.match(r) for r in reserved) or len(set(reserved)) != len(reserved):
            problems.append(f"{where}.reservedPrograms must be a list of distinct program names")
            reserved = []
        for program in reserved:
            if program in reserved_programs:
                problems.append(f"{where}.reservedPrograms: {program} is reserved by another plugin too")
            reserved_programs.add(program)
        example = plugin.get("example")
        if example is not None and not (isinstance(example, str) and 0 < len(example) <= 120 and example.isprintable()):
            problems.append(f"{where}.example must be a command of 1 to 120 printable characters")
        telemetry = plugin.get("telemetry")
        if telemetry is not None and not (
            isinstance(telemetry, dict) and set(telemetry) == {"title", "items"} and isinstance(telemetry["title"], str) and telemetry["title"]
            and isinstance(telemetry["items"], list) and telemetry["items"] and all(isinstance(i, str) and i for i in telemetry["items"])
        ):
            problems.append(f"{where}.telemetry must be {{title, items}} with text")
        legacy = plugin.get("legacyInstall")
        if legacy is not None:
            if not isinstance(legacy, dict) or set(legacy) != {"program", "root", "current"}:
                problems.append(f"{where}.legacyInstall must have program, root and current")
            else:
                if not isinstance(legacy["program"], str) or not NAME.match(legacy["program"]):
                    problems.append(f"{where}.legacyInstall.program must be a program name")
                elif legacy["program"] not in reserved:
                    problems.append(f"{where}.legacyInstall.program {legacy['program']} must be one of its reservedPrograms")
                elif legacy["program"] in legacy_programs:
                    problems.append(f"{where}.legacyInstall.program {legacy['program']} is another plugin's legacy install too")
                else:
                    legacy_programs.add(legacy["program"])
                if legacy["root"] not in KNOWN_LEGACY_ROOTS:
                    problems.append(f"{where}.legacyInstall.root must be one of {', '.join(sorted(KNOWN_LEGACY_ROOTS))}")
                if not isinstance(legacy["current"], str) or not COMPONENT.match(legacy["current"]):
                    problems.append(f"{where}.legacyInstall.current must be one file name")
        if not isinstance(plugin.get("release"), str) or not RELEASE.match(plugin["release"]):
            problems.append(f"{where}.release must be a GitHub release download URL")
        artifacts = plugin.get("artifacts")
        if not isinstance(artifacts, dict) or not artifacts or not set(artifacts) <= set(ARTIFACTS):
            problems.append(f"{where}.artifacts must name some of {', '.join(ARTIFACTS)}")
            continue
        for key, artifact in artifacts.items():
            if not isinstance(artifact, dict) or not isinstance(artifact.get("file"), str) or not FILE.match(artifact["file"]):
                problems.append(f"{where}.artifacts.{key}.file must be a file name")
            elif artifact.get("sha256") is not None and not (isinstance(artifact["sha256"], str) and SHA.match(artifact["sha256"])):
                problems.append(f"{where}.artifacts.{key}.sha256 must be a SHA-256 or null (not published yet)")
    for index, soon in enumerate(pin.get("comingSoon", [])):
        if not isinstance(soon, dict) or not all(isinstance(soon.get(k), str) and soon[k] for k in ("name", "title", "blurb", "icon", "experiment")):
            problems.append(f"comingSoon[{index}] needs name, title, blurb, icon and experiment")
    return problems


def plugin_of(pin, name):
    for plugin in pin["plugins"]:
        if plugin["name"] == name:
            return plugin
    fail(f"{name} isn't pinned")


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def is_loopback_http(url):
    parsed = urllib.parse.urlparse(url)
    return parsed.scheme == "http" and parsed.hostname in LOOPBACK_HOSTS


def is_remote_url(value):
    return value.startswith("https://") or is_loopback_http(value)


def artifact_source(origin, release, filename):
    if origin is None:
        return f"{release}/{filename}"
    if origin.startswith(("https://", "http://")):
        parsed = urllib.parse.urlparse(origin)
        if not parsed.netloc or (parsed.scheme == "http" and parsed.hostname not in LOOPBACK_HOSTS):
            fail(f"--from URL must use https:// or loopback http://: {origin}")
        return f"{origin.rstrip('/')}/{filename}"
    return str(Path(origin) / filename)


def stream_to_digest(reader, source, out=None, cancel=None):
    digest = hashlib.sha256()
    total = 0
    handle = open(out, "wb") if out is not None else None
    try:
        while True:
            if cancel is not None and cancel.is_set():
                raise PinError("cancelled")
            chunk = reader.read(1 << 20)
            if not chunk:
                break
            total += len(chunk)
            if total > LIMIT:
                raise PinError(f"{source} is over {LIMIT} bytes")
            digest.update(chunk)
            if handle is not None:
                handle.write(chunk)
    except BaseException:
        if handle is not None:
            handle.close()
            handle = None
        if out is not None:
            Path(out).unlink(missing_ok=True)
        raise
    finally:
        if handle is not None:
            handle.close()
    return digest.hexdigest(), total


def download(source, out=None, cancel=None, proxies=None):
    import http.client
    import urllib.error
    import urllib.request

    if is_remote_url(source):
        handler = urllib.request.ProxyHandler({}) if is_loopback_http(source) else urllib.request.ProxyHandler(proxies)
        opener = urllib.request.build_opener(handler)
        for attempt in range(DOWNLOAD_ATTEMPTS):
            if cancel is not None and cancel.is_set():
                raise PinError("cancelled")
            try:
                with opener.open(source, timeout=120) as response:
                    expected = response.headers.get("Content-Length")
                    if expected is not None and expected.isdigit() and int(expected) > LIMIT:
                        raise PinError(f"{source} is over {LIMIT} bytes")
                    digest, total = stream_to_digest(response, source, out, cancel)
                    if expected is not None and expected.isdigit() and total != int(expected):
                        if out is not None:
                            Path(out).unlink(missing_ok=True)
                        raise http.client.IncompleteRead(b"", int(expected) - total)
                    return digest
            except urllib.error.HTTPError as error:
                if out is not None:
                    Path(out).unlink(missing_ok=True)
                if error.code not in RETRYABLE_HTTP_STATUS or attempt + 1 >= DOWNLOAD_ATTEMPTS or (cancel is not None and cancel.is_set()):
                    raise
            except (urllib.error.URLError, http.client.HTTPException, TimeoutError, ConnectionError, OSError):
                if out is not None:
                    Path(out).unlink(missing_ok=True)
                if attempt + 1 >= DOWNLOAD_ATTEMPTS or (cancel is not None and cancel.is_set()):
                    raise
            delay = RETRY_DELAY_BASE * (2 ** attempt)
            if cancel is not None:
                if cancel.wait(delay):
                    raise PinError("cancelled")
            else:
                time.sleep(delay)
    path = Path(source)
    if not path.is_file() or path.is_symlink():
        raise PinError(f"{source} isn't a file")
    with open(path, "rb") as reader:
        digest, _total = stream_to_digest(reader, source, out, cancel)
    return digest


def fetch(plugin, key, out, origin=None):
    import http.client
    import urllib.error

    artifact = plugin["artifacts"].get(key)
    if artifact is None:
        fail(f"{plugin['name']} {plugin['version']} pins no {key} artifact")
    if artifact.get("sha256") is None:
        fail(f"{plugin['name']} {plugin['version']} has no SHA-256 for {artifact['file']}: publish it from its repo, then run official-plugins.py pin {plugin['name']} {plugin['version']}")
    source = artifact_source(origin, plugin["release"], artifact["file"])
    out = Path(out)
    partial = out.with_name(out.name + ".partial")
    try:
        got = download(source, partial)
    except (PinError, urllib.error.URLError, http.client.HTTPException, OSError) as error:
        partial.unlink(missing_ok=True)
        fail(f"{artifact['file']}: {error}")
    if got != artifact["sha256"]:
        partial.unlink(missing_ok=True)
        fail(f"{artifact['file']} has SHA-256 {got}, not the pinned {artifact['sha256']}")
    problem = layout_problem(plugin, key, partial) or page_size_problem(key, partial)
    if problem:
        partial.unlink(missing_ok=True)
        fail(f"{artifact['file']}, pinned as {plugin['name']}'s {key} ({ARTIFACTS[key]}), {problem}")
    if key == "installer":
        os.chmod(partial, 0o755)
    os.replace(partial, out)
    return out


def layout_problem(plugin, key, path):
    if key in PLUGIN_FOLDERS:
        top = plugin["name"]
    elif key in STANDALONE:
        top = f"ardia-cli-{plugin['version']}"
    else:
        return None
    try:
        with tarfile.open(path, "r:gz") as archive:
            names = []
            manifest = None
            files = set()
            for member in archive:
                names.append(member.name)
                if member.isfile():
                    files.add(member.name)
                if key in PLUGIN_FOLDERS and member.name == f"{top}/plugin.json" and member.isfile():
                    manifest = archive.extractfile(member).read(1 << 20)
    except (OSError, tarfile.TarError) as error:
        return f"isn't a gzipped tar ({error})"
    outside = next((n for n in names if n.startswith("/") or ".." in n.split("/") or (n.rstrip("/") != top and not n.startswith(top + "/"))), None)
    if outside is not None:
        return f"has {outside!r} outside {top}/"
    if key not in PLUGIN_FOLDERS:
        return None
    if manifest is None:
        return f"has no {top}/plugin.json"
    try:
        declared = json.loads(manifest)
    except ValueError:
        return f"has a {top}/plugin.json that isn't JSON"
    if not isinstance(declared, dict):
        return f"has a {top}/plugin.json that isn't an object"
    if plugin.get("manifest") == 3 and (declared.get("manifest") != 3 or "id" not in declared):
        return f"has a {top}/plugin.json that isn't manifest 3 with an id, as the pin says"
    if declared.get("id", declared.get("name")) != plugin["name"] or declared.get("version") != plugin["version"]:
        return f"has a {top}/plugin.json that isn't {plugin['name']} {plugin['version']}"
    if key in WINDOWS_FOLDERS:
        return windows_program_problem(top, declared, files)
    return None


def linux_runtime_files():
    if str(LINUX_SCRIPTS) not in sys.path:
        sys.path.insert(0, str(LINUX_SCRIPTS))
    try:
        import runtime_files
    except ImportError as error:
        fail(f"checking a Linux artifact's ELF page sizes needs {LINUX_SCRIPTS}/runtime_files.py, which this checkout lacks ({error}): add scripts/linux to its sparse checkout")
    return runtime_files


def page_size_problem(key, path):
    cpu = LINUX_CPUS.get(key)
    if cpu is None:
        return None
    runtime_files = linux_runtime_files()
    try:
        with tarfile.open(path, "r:gz") as archive:
            problems = [f"{member.name} {problem}" for member in archive if (problem := runtime_files.packed_page_size_problem(archive, member, cpu))]
        runtime_files.refuse_page_size_problems(problems, cpu)
    except (OSError, EOFError, tarfile.TarError) as error:
        return f"isn't a gzipped tar ({error})"
    except ValueError as error:
        return f"has ELFs built for smaller pages: {error}"
    return None


def windows_program_problem(top, declared, files):
    contributes = declared.get("contributes")
    programs = contributes.get("programs") if isinstance(contributes, dict) else None
    for program in programs if isinstance(programs, list) else []:
        path = program.get("path") if isinstance(program, dict) else None
        if not isinstance(path, str) or not path.lower().endswith(WINDOWS_RUNNABLE):
            return f"declares the program {path!r} in {top}/plugin.json, which Windows can't run: it must end in {', '.join(WINDOWS_RUNNABLE)}"
        if f"{top}/{path}" not in files:
            return f"declares the program {path!r} in {top}/plugin.json, and {top}/{path} isn't in it"
    return None


def fixtures(pin, out, origin=None):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    for plugin in pin["plugins"]:
        artifact = plugin["artifacts"].get("macos-arm64")
        if not artifact or not artifact.get("sha256"):
            continue
        fetch(plugin, "macos-arm64", out / artifact["file"], origin)
        print(f"{plugin['name']} {plugin['version']}: {artifact['file']} verified")


def macos_plugins(pin):
    return [p for p in pin["plugins"] if (p["artifacts"].get("macos-arm64") or {}).get("sha256")]


def load_history(path=HISTORY):
    try:
        history = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        fail(f"{path} can't be read: {error}")
    if not isinstance(history, dict) or history.get("version") != 1 or not isinstance(history.get("plugins"), dict):
        fail(f"{path}: version must be 1 and plugins an object")
    for name, entries in history["plugins"].items():
        if not NAME.match(name) or not isinstance(entries, list):
            fail(f"{path}: plugins.{name} must be a list")
        for index, entry in enumerate(entries):
            where = f"{path}: plugins.{name}[{index}]"
            if not isinstance(entry, dict) or not isinstance(entry.get("release"), str) or not isinstance(entry.get("version"), str) or not VERSION.match(entry["version"]):
                fail(f"{where} needs release and version")
            if not isinstance(entry.get("artifact"), str) or not SHA.match(entry["artifact"]):
                fail(f"{where}.artifact must be a SHA-256")
            if "bundledDigest" in entry and not (isinstance(entry["bundledDigest"], str) and SHA.match(entry["bundledDigest"])):
                fail(f"{where}.bundledDigest must be a SHA-256")
    return history


def signed_pin(pin, history=None):
    signed = json.loads(json.dumps(pin))
    known = (history or {"plugins": {}})["plugins"]
    for plugin in signed["plugins"]:
        plugin["artifacts"] = {k: v for k, v in plugin["artifacts"].items() if v.get("sha256")}
        entries = known.get(plugin["name"], [])
        artifacts = sorted({e["artifact"] for e in entries})
        bundled = sorted({e["bundledDigest"] for e in entries if "bundledDigest" in e})
        if artifacts or bundled:
            plugin["trusted"] = {"artifacts": artifacts, "bundledDigests": bundled}
    return signed


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True)


def history_problems(tag, pinned, known, current, fetched_era):
    problems = []
    for plugin in pinned.get("plugins", []):
        sha = ((plugin.get("artifacts") or {}).get("macos-arm64") or {}).get("sha256")
        name = plugin.get("name")
        if not sha or name not in current:
            continue
        entry = next((e for e in known.get(name, []) if e["release"] == tag), None)
        expected = f"version {plugin.get('version')} and artifact {sha} (macos-arm64 SHA-256)"
        if entry is None:
            problems.append(f"plugins.{name} missing {tag}. Add it with {expected}")
        elif entry["artifact"] != sha or entry["version"] != plugin.get("version"):
            problems.append(f"plugins.{name} {tag} has version {entry['version']} and artifact {entry['artifact']}. Set {expected}")
        elif not fetched_era and "bundledDigest" not in entry:
            problems.append(f"{tag}: bundled {name} {plugin.get('version')}, so its entry needs the bundled copy's payload digest (plugin-digest.py on the shipped app's Contents/Resources/Plugins/{name})")
    return problems


def history_check(pin, history_path, upcoming=None):
    known = load_history(history_path)["plugins"]
    current = {plugin["name"] for plugin in pin["plugins"]}
    if upcoming:
        problems = history_problems(upcoming, pin, known, current, fetched_era=True)
        if problems:
            fail(f"{history_path}: " + "; ".join(problems))
        print(f"{history_path} matches the pinned plugins for {upcoming}")
        return
    tags = [t for t in git("tag", "-l", "v*").stdout.split() if t]
    if not tags:
        fail("no v* tags here (a shallow clone?); fetch tags to check the history")
    problems = []
    for tag in tags:
        shown = git("show", f"{tag}:apps/browser/official-plugins.json")
        if shown.returncode != 0:
            continue
        try:
            pinned = json.loads(shown.stdout)
        except ValueError:
            problems.append(f"{tag}: its official-plugins.json isn't JSON")
            continue
        fetched_era = (
            git("cat-file", "-e", f"{tag}:{FETCHED_ERA_MARKER}").returncode == 0
            or git("grep", "-q", "-F", '"$stages/gpui-archive.sh"', tag, "--", "scripts/release.sh").returncode == 0
        )
        problems.extend(history_problems(tag, pinned, known, current, fetched_era))
    if problems:
        fail("official-plugins-history.json is behind the release tags:\n  " + "\n  ".join(problems))
    print(f"history: {sum(len(v) for v in known.values())} entries cover every pinned release tag")


def registry(pin):
    claims = {}
    legacy = []
    for plugin in macos_plugins(pin):
        for program in plugin.get("reservedPrograms", []):
            if program in claims:
                fail(f"{program} is reserved by both {claims[program]} and {plugin['name']}")
            claims[program] = plugin["name"]
        entry = plugin.get("legacyInstall")
        if entry:
            legacy.append({"owner": plugin["name"], "program": entry["program"], "root": entry["root"], "current": entry["current"]})
    return {"version": REGISTRY_VERSION, "claims": dict(sorted(claims.items())), "legacyInstalls": legacy}


def verify_registry(pin, recorded):
    expected = registry(pin)
    try:
        given = json.loads(recorded)
    except ValueError:
        fail("the recorded program registry isn't JSON")
    for plugin in macos_plugins(pin):
        for program in plugin.get("reservedPrograms", []):
            if (given.get("claims") or {}).get(program) != plugin["name"]:
                fail(f"the recorded program registry lost the pin's reservation of {program} for {plugin['name']}")
    if given != expected:
        fail("the recorded program registry doesn't match the pin's reservations and legacy installs")
    print("program registry: matches the pin")


def linux_cli(pin, app_version, out, origin=None, cpu="x64"):
    if not VERSION.match(app_version):
        fail(f"bad app version: {app_version}")
    plugin = plugin_of(pin, "cli")
    out = Path(out)
    with tempfile.TemporaryDirectory() as scratch:
        fetched = fetch(plugin, f"linux-{cpu}-standalone", Path(scratch) / "pinned.tar.gz", origin)
        old, new = f"ardia-cli-{plugin['version']}", f"ardia-cli-{app_version}"
        renamed = lambda name: new + name[len(old):] if name == old or name.startswith(old + "/") else fail(f"{name!r} isn't inside {old}/")
        with tarfile.open(fetched, "r:gz") as source, gzip.GzipFile(out, "wb", mtime=0) as archive, tarfile.open(fileobj=archive, mode="w") as target:
            for member in source.getmembers():
                if member.name.startswith("/") or ".." in member.name.split("/"):
                    fail(f"{member.name!r} has an absolute or .. path")
                if not (member.isfile() or member.isdir() or member.issym() or member.islnk()):
                    fail(f"{member.name} is a special file")
                if member.issym() and (member.linkname.startswith("/") or os.path.normpath(os.path.join(os.path.dirname(member.name), member.linkname)).split("/")[0] != old):
                    fail(f"{member.name} links outside {old}/")
                body = source.extractfile(member) if member.isfile() else None
                member.name = renamed(member.name)
                if member.islnk():
                    member.linkname = renamed(member.linkname)
                target.addfile(member, body)
    Path(f"{out}.sha256").write_text(f"{sha256_of(out)}  {out.name}\n", encoding="ascii")
    print(f"{out}: cli {plugin['version']}, verified, as ardia-cli-{app_version}")


def check(pin):
    for plugin in pin["plugins"]:
        installer = plugin["artifacts"].get("installer")
        if installer and installer.get("sha256") and sha256_of(INSTALLER) != installer["sha256"]:
            fail(f"{INSTALLER.relative_to(ROOT)} isn't {plugin['name']} {plugin['version']}'s install.sh: copy it from that release")
    print(f"{PIN.relative_to(ROOT)}: {len(pin['plugins'])} pinned, {len(pin.get('comingSoon', []))} coming soon")


def write_pin(name, version, origin=None, path=PIN, write_installer=None, jobs=DEFAULT_PIN_JOBS):
    import concurrent.futures
    import urllib.error
    import urllib.request

    if jobs < 1:
        fail(f"bad jobs count: {jobs}")
    pin = load(path)
    plugin = plugin_of(pin, name)
    plugin["version"] = version
    plugin["release"] = re.sub(r"/[^/]+$", f"/{name}-v{version}", plugin["release"])
    artifacts = plugin["artifacts"]
    candidates = {key: dict(artifact) for key, artifact in artifacts.items()}
    if name == "cli":
        for key, siblings in CLI_SIBLINGS.items():
            if key in artifacts:
                for sibling in siblings:
                    platform = sibling.removesuffix("-standalone")
                    candidates.setdefault(sibling, {"file": artifacts[key]["file"].replace("linux-x64", platform)})
    pin_path = Path(path)
    installer_target = None
    if write_installer is not None:
        if "installer" not in candidates:
            fail(f"{name} {version} pins no installer artifact")
        installer_target = Path(write_installer)
        if installer_target.exists() and installer_target.is_dir():
            fail(f"--write-installer target is a directory: {installer_target}")
        same_target = installer_target.resolve() == pin_path.resolve()
        if not same_target and installer_target.exists() and pin_path.exists():
            same_target = os.path.samefile(installer_target, pin_path)
        if same_target:
            fail(f"--write-installer cannot target the pin file: {installer_target}")
    plan = []
    for key, artifact in candidates.items():
        filename = re.sub(r"\d+\.\d+\.\d+(-[a-z]+\.\d+)?", version, artifact["file"], count=1) if key != "installer" else artifact["file"]
        source = artifact_source(origin, plugin["release"], filename)
        plan.append((key, filename, source, key in artifacts))
    proxies = urllib.request.getproxies() if any(is_remote_url(source) and not is_loopback_http(source) for _, _, source, _ in plan) else {}
    staged_installer = None
    installer_backup = None
    installer_committed = False
    had_prior_installer = False
    staged_pin = None
    cancel = threading.Event()
    page_checked = tempfile.TemporaryDirectory(prefix="official-plugins-pin-")
    try:
        if installer_target is not None:
            installer_target.parent.mkdir(parents=True, exist_ok=True)
            fd, staged_name = tempfile.mkstemp(dir=str(installer_target.parent), prefix=f".{installer_target.name}.", suffix=".partial")
            os.close(fd)
            staged_installer = Path(staged_name)

        def pin_one(item):
            key, _filename, source, required = item
            if not required and not is_remote_url(source) and not Path(source).exists():
                return None
            out_path = staged_installer if (key == "installer" and staged_installer is not None) else None
            if key in LINUX_CPUS:
                out_path = Path(page_checked.name) / key
            try:
                return download(source, out_path, cancel=cancel, proxies=proxies)
            except urllib.error.HTTPError as error:
                if not required and error.code == 404:
                    return None
                raise

        results = {}
        first_error = None
        worker_count = max(1, min(jobs, len(plan)))
        with concurrent.futures.ThreadPoolExecutor(max_workers=worker_count) as pool:
            future_to_item = {pool.submit(pin_one, item): item for item in plan}
            for future in concurrent.futures.as_completed(future_to_item):
                key, filename, _source, _required = future_to_item[future]
                if future.cancelled():
                    continue
                try:
                    digest = future.result()
                except concurrent.futures.CancelledError:
                    continue
                except Exception as error:
                    if first_error is None:
                        first_error = (filename, error)
                        cancel.set()
                        for pending in future_to_item:
                            pending.cancel()
                else:
                    if digest is not None:
                        results[key] = digest
        if first_error is not None:
            filename, error = first_error
            fail(f"{filename}: {error}")
        for key, filename, _source, _required in plan:
            problem = page_size_problem(key, Path(page_checked.name) / key) if key in results else None
            if problem:
                fail(f"{filename}, {name} {version}'s {key} ({ARTIFACTS[key]}), {problem}")
        for key, filename, _source, _required in plan:
            if key not in results:
                continue
            updated = dict(candidates[key])
            updated["file"] = filename
            updated["sha256"] = results[key]
            artifacts[key] = updated
        pin_mode = stat.S_IMODE(pin_path.stat().st_mode) if pin_path.exists() else 0o644
        fd, staged_pin_name = tempfile.mkstemp(dir=str(pin_path.parent), prefix=f".{pin_path.name}.", suffix=".partial")
        os.close(fd)
        staged_pin = Path(staged_pin_name)
        staged_pin.write_text(json.dumps(pin, indent=2) + "\n", encoding="utf-8")
        os.chmod(staged_pin, pin_mode)
        if staged_installer is not None:
            if sha256_of(staged_installer) != results["installer"]:
                fail("installer digest mismatch before commit")
            os.chmod(staged_installer, 0o755)
            if installer_target.exists():
                had_prior_installer = True
                prior_mode = stat.S_IMODE(installer_target.stat().st_mode)
                fd, backup_name = tempfile.mkstemp(dir=str(installer_target.parent), prefix=f".{installer_target.name}.", suffix=".backup")
                os.close(fd)
                installer_backup = Path(backup_name)
                installer_backup.write_bytes(installer_target.read_bytes())
                os.chmod(installer_backup, prior_mode)
            os.replace(staged_installer, installer_target)
            staged_installer = None
            installer_committed = True
        try:
            os.replace(staged_pin, pin_path)
            staged_pin = None
        except BaseException:
            if installer_committed:
                if had_prior_installer and installer_backup is not None and installer_backup.exists():
                    os.replace(installer_backup, installer_target)
                    installer_backup = None
                elif not had_prior_installer:
                    installer_target.unlink(missing_ok=True)
            raise
    finally:
        page_checked.cleanup()
        if staged_installer is not None:
            staged_installer.unlink(missing_ok=True)
        if installer_backup is not None:
            installer_backup.unlink(missing_ok=True)
        if staged_pin is not None:
            staged_pin.unlink(missing_ok=True)
    print(f"pinned {name} {version}")
    if installer_target is not None:
        print(f"wrote {installer_target}")


def main():
    parser = argparse.ArgumentParser(description=DESCRIPTION, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pin", default=str(PIN), help="the pin file (default: apps/browser/official-plugins.json)")
    parser.add_argument("--history", default=str(HISTORY), help="the release history (default: apps/browser/official-plugins-history.json)")
    parser.add_argument("--from", dest="origin", help="read artifacts from this folder instead of the release")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check")
    commands.add_parser("describe")
    published = commands.add_parser("published")
    published.add_argument("name")
    published.add_argument("artifact", choices=sorted(ARTIFACTS))
    one = commands.add_parser("fetch")
    one.add_argument("name")
    one.add_argument("artifact", choices=sorted(ARTIFACTS))
    one.add_argument("out")
    every = commands.add_parser("fixtures")
    every.add_argument("out")
    commands.add_parser("signed-pin")
    commands.add_parser("history-check").add_argument("--upcoming", metavar="TAG")
    commands.add_parser("registry")
    verifying = commands.add_parser("verify-registry")
    verifying.add_argument("recorded")
    linux = commands.add_parser("linux-cli")
    linux.add_argument("--cpu", choices=("x64", "arm64"), default="x64")
    linux.add_argument("app_version")
    linux.add_argument("out")
    pinning = commands.add_parser("pin")
    pinning.add_argument("--jobs", type=int, default=DEFAULT_PIN_JOBS, help=f"parallel artifact fetches (default: {DEFAULT_PIN_JOBS})")
    pinning.add_argument("--write-installer", metavar="PATH", help="also write the verified installer artifact here (mode 0755)")
    pinning.add_argument("name")
    pinning.add_argument("version")
    args = parser.parse_args()
    if args.command == "pin":
        if not VERSION.match(args.version):
            fail(f"bad version: {args.version}")
        return write_pin(args.name, args.version, args.origin, args.pin, args.write_installer, args.jobs)
    pin = load(args.pin)
    if args.command == "check":
        return check(pin)
    if args.command == "published":
        artifact = plugin_of(pin, args.name)["artifacts"].get(args.artifact) or {}
        sys.exit(0 if artifact.get("sha256") else 1)
    if args.command == "describe":
        for plugin in pin["plugins"]:
            print(f"plugin {plugin['name']} {plugin['version']} {(plugin['artifacts'].get('macos-arm64') or {}).get('sha256')}")
        return
    if args.command == "fetch":
        fetch(plugin_of(pin, args.name), args.artifact, args.out, args.origin)
        return print(f"{args.out}: verified")
    if args.command == "verify-registry":
        return verify_registry(pin, args.recorded)
    if args.command == "registry":
        return print(json.dumps(registry(pin), separators=(",", ":")))
    if args.command == "signed-pin":
        return print(json.dumps(signed_pin(pin, load_history(args.history)), separators=(",", ":"), ensure_ascii=False))
    if args.command == "history-check":
        return history_check(pin, args.history, args.upcoming)
    if args.command == "linux-cli":
        return linux_cli(pin, args.app_version, args.out, args.origin, args.cpu)
    fixtures(pin, args.out, args.origin)


if __name__ == "__main__":
    main()
