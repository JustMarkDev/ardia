import argparse
from fnmatch import fnmatchcase
import json
import os
from pathlib import Path
import re
import subprocess
try:
    import tomllib
except ImportError:
    tomllib = None

ROOT = Path(__file__).resolve().parents[2]
WORKSPACE = (
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates/ardia-test-features/*",
    ".github/workflows/gpui.yml", ".github/actions/rust-*", "scripts/ci/rustup.sh",
    "scripts/ci/gpui-tests.py", "scripts/ci/gpui-cache-times.py",
    "scripts/gpui-checks.sh", "scripts/lib/runtime-shaders.sh",
)
LINT_ONLY = (
    "rustfmt.toml", "tools/lint-rules/*", "sgconfig.yml",
    "scripts/lint-patterns.sh", "scripts/lint-render-reach.mjs",
)
CLIPPY_ONLY = ("clippy.toml",)
GPUI_INPUTS = (
    "crates/*", "third_party/*",
    "packages/core-rs/crates/ardia-crypto/*", "packages/core-rs/crates/ardia-sync-core/*",
    "packages/core-rs/crates/ardia-import-core/*", "packages/core-rs/crates/ardia-update-core/*",
    "packages/core-rs/crates/ardia-shell-migration/*",
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "rustfmt.toml", "clippy.toml",
    "scripts/build-gpui-macos*", "scripts/release/gpui-*",
    "scripts/ci/gpui-cache-times.py", "scripts/ci/gpui-linux-*", "scripts/ci/linux-*",
    "scripts/linux/apt-install.sh", "scripts/linux/install.sh", "scripts/linux/package.py",
    "scripts/linux/linux_formats.py", "scripts/linux/rpm/*.repo",
    "scripts/windows/sign-update.mjs", "scripts/release/windows-feeds.sh",
    "scripts/ci/gpui-plan.py", "scripts/ci/gpui-plan.test.py",
    "engine/chromium/*.icns", "engine/chromium/resources/*", "engine/chromium/*/resources/*",
    "engine/patches/build/chromium-originals/resources/*", "engine/patches/build/chromium-originals/*/resources/*",
    ".github/workflows/agent-check.yml", ".github/actions/rust-env/*", ".github/actions/rust-cache-save/*",
    ".github/actions/tune-runner/*", "scripts/ci/tune-runner.sh", "scripts/gpui-checks.sh",
    "scripts/lib/runtime-shaders.sh", "scripts/lib/cargo-path.sh", "scripts/lib/current-copy.sh",
    "scripts/lib/releases.sh", "scripts/lint-patterns.sh", "scripts/lint-render-reach.mjs",
    "sgconfig.yml", "tools/lint-rules/*", "scripts/agent/deadline",
    "scripts/ci/metal-inputs.py", "scripts/ci/metal-inputs.test.py", "scripts/ci/metal-fallback/xcrun",
    "scripts/ci/metal-toolchain.sh", "scripts/ci/rustup.sh", "scripts/ci/free-disk.sh",
    "scripts/ci/gpui-film-tools.sh", "scripts/ci/gpui-rustdoc.rs",
    "scripts/ci/gpui-tests.py", "scripts/ci/gpui-tests.test.py", "scripts/ci/xcode-cache-build.sh",
    "engine/chromium/src/chrome/browser/ardia/*", "engine/ardiacore/src/ardia/core/*",
    "engine/ardiacore-desktop/src/ardia/desktop/renderer/favicon_links.js",
    "engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_crash.h",
    "engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.cc",
    "engine/ardiacore-linux/src/ardia/linux/ac_linux_page_status.cc",
    "engine/patches/build/env.sh", "apps/browser/official-plugins.json",
    "packages/core/src/tlds.ts", "packages/core/src/bangList.json",
    "extras/plugins/opencode-sidechat/plugin.json", "extras/plugins/zen-tiling-shell/plugin.json",
    ".github/workflows/gpui.yml",
)
MAC_SOURCES = ("crates/*.mm", "third_party/*.mm", "engine/*.mm", "crates/*.swift", "third_party/*.swift", "engine/*.swift")
MAC_ONLY = (
    "third_party/gpui/gpui_macos/*", "third_party/gpui/gpui_apple/*",
    "crates/ardia-app/swift/*", "crates/ardia-app/tests/macos_integration/*", "crates/ardia-app/tests/integration/macos_integration/*",
    "crates/ardia-app/tests/macos_harnesses/*",
    "crates/ardia-engine/tests/appkit_main_thread/*", "crates/ardia-engine/tests/framework_load/*",
    "*/macos/*", "*_macos.rs", "*_mac.rs",
    *MAC_SOURCES,
    "scripts/build-gpui-macos*", "scripts/ci/gpui-film-tools.sh",
    "scripts/ci/metal-inputs.py", "scripts/ci/metal-fallback/xcrun", "scripts/ci/metal-toolchain.sh", "scripts/ci/xcode-cache-build.sh",
)
LINUX_ONLY = (
    "third_party/gpui/gpui_linux/*", "*/linux/*", "*_linux.rs", "crates/ardia-engine/src/linux.rs",
    "crates/ardia-app/src/linux_update*.rs", "engine/ardiacore-linux/*",
    "scripts/linux/*", "scripts/ci/gpui-linux-*", "scripts/ci/linux-*",
    ".github/actions/tune-runner/*", "scripts/ci/tune-runner.sh", ".github/workflows/linux.yml",
)
WINDOWS_ONLY = (
    "third_party/gpui/gpui_windows/*", "*/windows/*", "*_windows.rs", "crates/ardia-engine/src/windows.rs",
    "crates/ardia-app/src/shared_folders/windows.rs", "scripts/windows/*", "scripts/release/windows-*",
    ".github/actions/rust-env/windows*", ".github/actions/rust-cache-save/windows*",
    ".github/workflows/windows.yml",
)
ENGINE_SERVICE_MM = (
    "engine/chromium/src/chrome/browser/ardia/*.mm",
    "engine/ardiacore/src/ardia/core/*.mm",
)
READ_ON_EVERY_PLATFORM = (
    "crates/ardia-engine/src/macos/bridge.mm",
    "crates/ardia-ui/tests/fixtures/WindowTreatmentView.swift",
    *ENGINE_SERVICE_MM,
)
MAC_BUNDLE = (
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "*/Cargo.toml",
    "*/build.rs", "build.rs",
    "scripts/build-gpui-macos*", "scripts/gpui-checks.sh", "scripts/lib/runtime-shaders.sh",
    "scripts/ci/metal-toolchain.sh", "scripts/ci/xcode-cache-build.sh", "scripts/lib/releases.sh", "scripts/lib/cargo-path.sh",
    "scripts/release/gpui-*",
    "crates/*/resources/*", "third_party/*/resources/*", "crates/*/icons/*",
    "crates/*.icns", "engine/chromium/*.icns",
    "engine/*/resources/*", *MAC_SOURCES,
)
BACKENDS = {"linux": {"gpui_linux"}, "windows": {"gpui_windows"}, "macos": {"gpui_macos", "gpui_apple"}}
MOBILE_ONLY = frozenset({"ardia-mobile", "ardia-mobile-store", "ardia-uniffi-bindgen"})
MOBILE_ONLY_PATHS = ("crates/ardia-mobile/*", "crates/ardia-mobile-store/*", "crates/ardia-uniffi-bindgen/*")
MACOS_IGNORED = ("*/proofs/*", "*.md")
PLANNER_ONLY = ("scripts/ci/gpui-plan.py", "scripts/ci/gpui-*.test.py", "scripts/ci/metal-inputs.test.py")
PACKAGE_IGNORED = MOBILE_ONLY_PATHS + (
    "*/tests/*", "*_tests.rs", "*/tests.rs", "tests.rs", "*.swift", "*.mm",
    "*.md", "*/proofs/*", "*.test.mjs", "*.test.ps1", "*/test_*.py", "test_*.py",
)
ALL_OS = frozenset(BACKENDS)
ALL_BUILDS = frozenset((os_name, test) for os_name in ALL_OS for test in (False, True))
MACOS_CLIPPY_CRATES = frozenset({"ardia-webkit", "ardia-engine", "ardia-app", "ardia-hotpatch"})
LINUX_SHARDS = 12
WINDOWS_SHARDS = 5
BRACE_TOKEN = re.compile(r'''[{}"']|/[*/]|b?r#*"|b"''')
CFG = re.compile(r'#(!?)\[cfg\(([^\]]+)\)\]|\bcfg(?:_attr)?!?\(|CARGO_CFG_TARGET_(?:OS|FAMILY)\b[^\n]*')
CFG_TOKEN = re.compile(r'\w+|"(?:[^"\\]|\\.)*"|[(),=]')
MODULE = re.compile(r"\bmod\s+(\w+)\s*([;{])")
INCLUDED_SOURCE = re.compile(r'\binclude!\s*\(\s*"([^"]+\.rs)"\s*\)')
INNER_CFG = re.compile(r"#!\[cfg\(([^\]]+)\)\]")
LEADING_INNER_ATTRS = re.compile(r"\A(?:\s*#!\[[^\]]+\])*")
OUTER_CFG = re.compile(r"#\[cfg\(([^\]]+)\)\]")
HUNK = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", re.MULTILINE)


def cargo_packages(root=ROOT):
    root = Path(root).resolve()
    if tomllib is not None:
        workspace = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8")).get("workspace", {})
        excluded = {
            match.resolve()
            for pattern in workspace.get("exclude", ())
            for match in (root.glob(pattern) if any(ch in pattern for ch in "*?[") else [root / pattern])
        }
        ws_deps = {}
        for dep_key, spec in workspace.get("dependencies", {}).items():
            if isinstance(spec, dict) and spec.get("path"):
                ws_deps[dep_key] = str((root / spec["path"]).resolve())
        packages = {}
        for pattern in workspace.get("members", ()):
            matches_list = sorted(root.glob(pattern)) if any(ch in pattern for ch in "*?[") else [root / pattern]
            for member_dir in matches_list:
                member_dir = member_dir.resolve()
                manifest = member_dir / "Cargo.toml"
                if member_dir in excluded or not manifest.is_file():
                    continue
                data = tomllib.loads(manifest.read_text(encoding="utf-8"))
                pkg = data.get("package")
                if not isinstance(pkg, dict) or "name" not in pkg:
                    continue
                dep_paths = set()
                tables = [
                    data.get("dependencies", {}),
                    data.get("dev-dependencies", {}),
                    data.get("build-dependencies", {}),
                ]
                for target_cfg in data.get("target", {}).values():
                    if isinstance(target_cfg, dict):
                        tables += [
                            target_cfg.get("dependencies", {}),
                            target_cfg.get("dev-dependencies", {}),
                            target_cfg.get("build-dependencies", {}),
                        ]
                for table in tables:
                    if not isinstance(table, dict):
                        continue
                    for dep_key, spec in table.items():
                        if not isinstance(spec, dict):
                            continue
                        if spec.get("path"):
                            dep_paths.add(str((member_dir / spec["path"]).resolve()))
                        elif spec.get("workspace"):
                            ws_key = spec.get("package") or dep_key
                            if ws_key in ws_deps:
                                dep_paths.add(ws_deps[ws_key])
                packages[member_dir.relative_to(root).as_posix()] = {
                    "name": pkg["name"],
                    "dependencies": [{"path": path} for path in sorted(dep_paths)],
                }
        return packages
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=root,
    ))
    return {
        Path(package["manifest_path"]).parent.relative_to(root).as_posix(): package
        for package in metadata["packages"]
        if package["id"] in metadata["workspace_members"]
    }


def matches(path, patterns):
    return any(fnmatchcase(path, pattern) for pattern in patterns)


def mac_only(path):
    return matches(path, MAC_ONLY) and not matches(path, READ_ON_EVERY_PLATFORM)


def platform_path(path):
    if mac_only(path):
        return "macos"
    if matches(path, LINUX_ONLY):
        return "linux"
    if matches(path, WINDOWS_ONLY) and path != "crates/ardia-app/src/hidden_windows.rs":
        return "windows"
    return None


def reverse_closure(packages, touched):
    scoped = set(touched)
    while True:
        dependents = {
            path for path, package in packages.items()
            if any(
                dependency.get("path") and Path(dependency["path"]).is_relative_to(ROOT)
                and Path(dependency["path"]).relative_to(ROOT).as_posix() in scoped
                for dependency in package["dependencies"]
            )
        }
        if dependents <= scoped:
            return scoped
        scoped |= dependents


def balanced_parens(text, open_pos):
    depth = 0
    in_str = False
    escaped = False
    for index in range(open_pos, len(text)):
        ch = text[index]
        if in_str:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
        elif ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return index
    return len(text) - 1


def cfg_args(expr):
    start = 0
    depth = 0
    in_str = False
    escaped = False
    for index, ch in enumerate(expr):
        if in_str:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
        elif ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        elif ch == "," and depth == 0:
            yield expr[start:index].strip()
            start = index + 1
    yield expr[start:].strip()


def first_arg(expr):
    return next(cfg_args(expr))


def parse_cfg(tokens, at=0):
    name = tokens[at]
    if at + 1 < len(tokens) and tokens[at + 1] == "=":
        return ("=", name, tokens[at + 2].strip('"')), at + 3
    if at + 1 < len(tokens) and tokens[at + 1] == "(":
        children, at = [], at + 2
        while tokens[at] != ")":
            child, at = parse_cfg(tokens, at)
            children.append(child)
            if tokens[at] == ",":
                at += 1
        return (name, children), at + 1
    return ("?", name), at + 1


def eval_cfg(predicate, os_name, test=None):
    kind = predicate[0]
    if kind == "?":
        if predicate[1] == "test" and test is not None:
            return test, not test
        if predicate[1] == "unix":
            hit = os_name in ("linux", "macos")
            return hit, not hit
        if predicate[1] == "windows":
            hit = os_name == "windows"
            return hit, not hit
        if predicate[1] in ("popover_shim", "translate_shim"):
            return (True, True) if os_name == "macos" else (False, True)
        return True, True
    if kind == "=":
        key, value = predicate[1], predicate[2]
        if key == "target_os":
            hit = os_name == value
            return hit, not hit
        if key == "target_family":
            hit = (os_name in ("linux", "macos")) if value == "unix" else (os_name == value)
            return hit, not hit
        return True, True
    if kind == "not":
        if len(predicate[1]) != 1:
            return True, True
        can_true, can_false = eval_cfg(predicate[1][0], os_name, test)
        return can_false, can_true
    if kind == "all":
        results = [eval_cfg(child, os_name, test) for child in predicate[1]]
        return all(r[0] for r in results), any(r[1] for r in results)
    if kind == "any":
        results = [eval_cfg(child, os_name, test) for child in predicate[1]]
        return any(r[0] for r in results), all(r[1] for r in results)
    return True, True


def cfg_builds(condition):
    tokens = CFG_TOKEN.findall(condition)
    if not tokens:
        return ALL_BUILDS
    try:
        predicate, at = parse_cfg(tokens)
    except IndexError:
        return ALL_BUILDS
    if at != len(tokens):
        return ALL_BUILDS
    return frozenset((os_name, test) for os_name, test in ALL_BUILDS if eval_cfg(predicate, os_name, test)[0])


def build_platforms(builds, *, prefer_production=False):
    allowed = frozenset(os_name for os_name, _ in builds)
    if prefer_production and allowed == ALL_OS:
        production = frozenset(os_name for os_name, test in builds if not test)
        return production or allowed
    return allowed


def cfg_allowed_os(condition):
    return build_platforms(cfg_builds(condition))


def cfg_platforms(condition):
    tokens = CFG_TOKEN.findall(condition)
    if not tokens:
        return set()
    try:
        predicate, at = parse_cfg(tokens)
    except IndexError:
        return set()
    if at != len(tokens):
        return set()
    evaluated = {os_name: eval_cfg(predicate, os_name) for os_name in ALL_OS}
    matching = {os_name for os_name, (can_true, _) in evaluated.items() if can_true}
    if matching != ALL_OS:
        return matching
    return {os_name for os_name, (_, can_false) in evaluated.items() if not can_false}


def changed_platforms(text, ranges, brace_end):
    lines = [0, *(match.end() for match in re.finditer("\n", text)), len(text)]
    edits = [(lines[start - 1], lines[start - 1 + count]) for start, count in ranges if count]
    platforms = set()
    handled_cfg = set()
    for match in CFG.finditer(text):
        start, end = match.span()
        if start in handled_cfg:
            continue
        raw = match[0]
        if match[2] is not None:
            targets = cfg_platforms(match[2])
        elif raw.startswith("CARGO_CFG_TARGET_"):
            targets = {os_name for os_name in BACKENDS if re.search(rf"\b{os_name}\b", raw)}
            if re.search(r"\bunix\b", raw):
                targets.update(("linux", "macos"))
            if not targets:
                targets = set(ALL_OS)
        else:
            close = balanced_parens(text, end - 1)
            end = close + 1
            inner = text[match.end():close]
            expr = first_arg(inner) if raw.startswith("cfg_attr") else inner
            negated = raw.startswith("cfg!") and bool(re.search(r"(?<![!=\w])!\s*$", text[max(0, start - 16):start]))
            targets = cfg_platforms(f"not({expr})" if negated else expr)
        if not targets:
            continue
        if match[1] == "!":
            end = len(text)
        elif match[2] is not None or raw.startswith("cfg!"):
            body = re.search(r"[;{}]", text[end:])
            if body:
                pos = end + body.start()
                end = brace_end(text, pos) if text[pos] == "{" else pos + 1
        elif text[text.rfind("\n", 0, start) + 1:start].startswith("[target."):
            next_table = re.search(r"^\[", text[end:], re.MULTILINE)
            end = end + next_table.start() if next_table else len(text)
        if any(left < end and right > start for left, right in edits):
            platforms.update(targets)
        if raw.startswith("cfg!") and not re.search(r"\belse\s+if\s+!?\s*$", text[max(0, start - 32):start]):
            remaining = set(ALL_OS) - targets
            cursor = end
            while remaining:
                else_if_cfg = re.match(r"\s*else\s+if\s+(!?)\s*(cfg!\()", text[cursor:])
                if else_if_cfg:
                    handled_cfg.add(cursor + else_if_cfg.start(2))
                    cond_close = balanced_parens(text, cursor + else_if_cfg.end() - 1)
                    branch_expr = text[cursor + else_if_cfg.end():cond_close]
                    if else_if_cfg[1] == "!":
                        branch_expr = f"not({branch_expr})"
                    branch_targets = cfg_platforms(branch_expr) & remaining
                    branch_open = re.search(r"\{", text[cond_close + 1:])
                    if not branch_open:
                        break
                    branch_end = brace_end(text, cond_close + 1 + branch_open.start())
                    if any(left < branch_end and right > cursor for left, right in edits):
                        platforms.update(branch_targets or remaining)
                    remaining -= branch_targets
                    cursor = branch_end
                    continue
                else_if = re.match(r"\s*else\s+if\b", text[cursor:])
                if else_if:
                    branch_open = re.search(r"\{", text[cursor + else_if.end():])
                    if not branch_open:
                        break
                    branch_end = brace_end(text, cursor + else_if.end() + branch_open.start())
                    if any(left < branch_end and right > cursor for left, right in edits):
                        platforms.update(remaining)
                    cursor = branch_end
                    continue
                else_block = re.match(r"\s*else\s*\{", text[cursor:])
                if else_block:
                    branch_end = brace_end(text, cursor + else_block.end() - 1)
                    if any(left < branch_end and right > cursor for left, right in edits):
                        platforms.update(remaining)
                break
    return platforms


def attributes_before(text, offset):
    start = text.rfind("\n", 0, offset) + 1
    line = text[start:offset]
    if "{" in line:
        return line.rsplit("{", 1)[1]
    lines = [line]
    unclosed = 0
    while start > 0:
        previous = text.rfind("\n", 0, start - 1) + 1
        line = text[previous:start - 1].strip()
        if not unclosed and (
            not (line.startswith("#[") or line.endswith("]"))
            or re.search(r"[;}]\s*(?://.*|/\*.*\*/)?$", line)
        ):
            break
        unclosed += line.count("]") - line.count("[")
        lines.insert(0, line)
        start = previous
    return "\n".join(lines)


def attr_builds(attributes):
    allowed = ALL_BUILDS
    for condition in OUTER_CFG.findall(attributes):
        allowed = allowed & cfg_builds(condition)
    return allowed


def attr_allowed_os(attributes):
    return build_platforms(attr_builds(attributes))


def inline_module_scope(path, folder, enclosing):
    scope = folder
    for index, (name, attributes) in enumerate(enclosing):
        named = re.search(r'#\[path\s*=\s*"([^"]+)"\s*\]', attributes)
        if named and not index:
            scope = os.path.dirname(path)
        scope = os.path.join(scope, named.group(1) if named else name)
    return os.path.normpath(scope).replace("\\", "/") if scope else ""


def module_path_builds(attributes):
    allowed = attr_builds(attributes)
    named = re.search(r'#\[path\s*=\s*"([^"]+)"\s*\]', attributes)
    if named:
        yield named.group(1), allowed
        return
    remaining = allowed
    for inner in re.findall(r'#\[cfg_attr\s*\(([^\]]*)\)\s*\]', attributes):
        items = cfg_args(inner)
        condition = next(items)
        for item in items:
            path = re.fullmatch(r'path\s*=\s*"([^"]+)"', item)
            if path:
                yield path.group(1), allowed & cfg_builds(condition)
                remaining &= cfg_builds(f"not({condition})")
    if remaining:
        yield None, remaining


def module_paths(attributes, *, test_only=False):
    for path, builds in module_path_builds(attributes):
        if test_only:
            builds = {build for build in builds if build[1]}
        yield path, build_platforms(builds)


def file_inner_builds(text):
    allowed = ALL_BUILDS
    prefix = LEADING_INNER_ATTRS.match(text).group(0)
    for condition in INNER_CFG.findall(prefix):
        allowed = allowed & cfg_builds(condition)
    return allowed


def file_inner_allowed_os(text):
    return build_platforms(file_inner_builds(text))


def git_tree(revision):
    listed = subprocess.check_output(["git", "ls-tree", "-r", "-z", revision], cwd=ROOT)
    tree = {}
    for record in listed.split(b"\0"):
        if record:
            meta, path = record.split(b"\t", 1)
            _, kind, oid = meta.split()
            if kind == b"blob":
                tree[os.fsdecode(path)] = oid
    return tree


def promisor_remote():
    config = subprocess.run(
        ["git", "config", "--type=bool", "--get-regexp", r"^remote\..*\.promisor$"],
        cwd=ROOT, capture_output=True, text=True,
    )
    remotes = re.findall(r"^remote\.(.+)\.promisor true$", config.stdout, re.MULTILINE)
    if not remotes:
        return None
    return "origin" if "origin" in remotes else remotes[0]


def prefetch_promisor_blobs(query):
    remote = promisor_remote()
    if not remote:
        return
    checked = subprocess.run(
        ["git", "rev-list", "--missing=print", "--no-walk", "--stdin"],
        input=query, cwd=ROOT, capture_output=True,
    )
    if checked.returncode:
        return
    missing = [line[1:] for line in checked.stdout.splitlines() if line.startswith(b"?")]
    for start in range(0, len(missing), 10000):
        fetched = subprocess.run(
            ["git", "-c", "fetch.negotiationAlgorithm=noop", "fetch", "--no-tags", "--no-write-fetch-head",
             "--no-auto-gc", "--recurse-submodules=no", "--no-filter", "--stdin", remote],
            input=b"\n".join(missing[start:start + 10000]) + b"\n", cwd=ROOT, capture_output=True,
        )
        if fetched.returncode:
            return


def read_blobs(oids):
    unique = dict.fromkeys(oids)
    if not unique:
        return {}
    query = b"\n".join(unique) + b"\n"
    prefetch_promisor_blobs(query)
    raw = subprocess.check_output(["git", "cat-file", "--batch"], input=query, cwd=ROOT)
    contents = {}
    pos = 0
    for oid in unique:
        newline = raw.index(b"\n", pos)
        header = raw[pos:newline].decode("utf-8", "replace")
        pos = newline + 1
        if header.endswith(" missing"):
            continue
        size = int(header.rsplit(" ", 1)[1])
        contents[oid] = raw[pos:pos + size].decode("utf-8", "replace")
        pos += size + 1
    return contents


def git_read_files(revision, paths):
    if not paths:
        return {}
    tree = git_tree(revision)
    files = {path: tree[path] for path in paths if path in tree}
    blobs = read_blobs(files.values())
    return {path: blobs[oid] for path, oid in files.items() if oid in blobs}


def crate_dir_for(path, tree_files):
    parts = path.split("/")
    for depth in range(len(parts) - 1, 0, -1):
        prefix = "/".join(parts[:depth])
        if f"{prefix}/Cargo.toml" in tree_files:
            return prefix
    if "src" in parts:
        return "/".join(parts[:parts.index("src")])
    return "/".join(parts[:-1])


def crate_sources(crate_dir, tree_files):
    prefix = f"{crate_dir}/" if crate_dir else ""
    manifest = f"{prefix}Cargo.toml"
    return [path for path in tree_files if path == manifest or (path.startswith(prefix) and path.endswith(".rs"))]


def module_reached_builds(revision, crate_dir, tree_files, brace_end, *, contents=None):
    prefix = f"{crate_dir}/" if crate_dir else ""
    if contents is None:
        contents = git_read_files(revision, crate_sources(crate_dir, tree_files))
    rs_files = sorted(path for path in contents if path.endswith(".rs"))
    if not rs_files:
        return {}
    manifest_path = f"{prefix}Cargo.toml"
    rs_set = set(rs_files)
    roots = set()
    if manifest_path in contents:
        for rel in re.findall(r'^path\s*=\s*"([^"]+\.rs)"', contents[manifest_path], re.MULTILINE):
            candidate = os.path.normpath(f"{prefix}{rel}").replace("\\", "/")
            if candidate in rs_set:
                roots.add(candidate)
    for default in ("build.rs", "src/lib.rs", "src/main.rs"):
        candidate = f"{prefix}{default}"
        if candidate in rs_set:
            roots.add(candidate)
    for path in rs_files:
        rel = path[len(prefix):]
        rel_parts = rel.split("/")
        if rel_parts[0] in ("tests", "benches", "examples") and (len(rel_parts) == 2 or (len(rel_parts) == 3 and rel_parts[2] == "main.rs")):
            roots.add(path)
        elif len(rel_parts) == 3 and rel_parts[:2] == ["src", "bin"]:
            roots.add(path)
        elif len(rel_parts) == 4 and rel_parts[:2] == ["src", "bin"] and rel_parts[3] == "main.rs":
            roots.add(path)
    if not roots:
        roots = set(rs_files)
    reached = {}

    def walk(path, allowed, folder):
        if path not in contents or not allowed:
            return
        text = contents[path]
        effective = allowed & file_inner_builds(text)
        if not effective:
            return
        previous = reached.get(path, frozenset())
        combined = previous | effective
        if combined == previous:
            return
        reached[path] = combined
        modules = [(found, attributes_before(text, found.start())) for found in MODULE.finditer(text)]
        inline = [
            (found.end() - 1, brace_end(text, found.end() - 1), (found.group(1), attributes), attr_builds(attributes))
            for found, attributes in modules if found.group(2) == "{"
        ]
        for found, attributes in modules:
            if found.group(2) != ";":
                continue
            name = found.group(1)
            enclosing = sorted((m for m in inline if m[0] < found.start() < m[1]), key=lambda m: m[0])
            scope = inline_module_scope(path, folder, [m[2] for m in enclosing])
            child_allowed = effective
            for m in enclosing:
                child_allowed = child_allowed & m[3]
            base = scope if enclosing else os.path.dirname(path)
            for rel, builds in module_path_builds(attributes):
                path_allowed = child_allowed & builds
                if rel:
                    child = os.path.normpath(f"{base}/{rel}" if base else rel).replace("\\", "/")
                    walk(child, path_allowed, os.path.dirname(child))
                else:
                    folder_path = f"{scope}/{name}" if scope else name
                    walk(f"{folder_path}.rs", path_allowed, folder_path)
                    walk(f"{folder_path}/mod.rs", path_allowed, folder_path)
        for found in INCLUDED_SOURCE.finditer(text):
            parent_dir = os.path.dirname(path)
            inc = os.path.normpath(f"{parent_dir}/{found.group(1)}" if parent_dir else found.group(1)).replace("\\", "/")
            if inc in contents:
                walk(inc, effective & attr_builds(attributes_before(text, found.start())), os.path.dirname(inc))

    for start in sorted(roots):
        walk(start, ALL_BUILDS, os.path.dirname(start))
    return reached


def module_allowed_os(revision, crate_dir, tree_files, brace_end, *, prefer_production=False, contents=None):
    reached = module_reached_builds(revision, crate_dir, tree_files, brace_end, contents=contents)
    return {path: build_platforms(builds, prefer_production=prefer_production) for path, builds in reached.items()}


def skip_rust_non_code(text, idx):
    length = len(text)
    if text.startswith("//", idx):
        nl = text.find("\n", idx + 2)
        return length if nl == -1 else nl + 1
    if text.startswith("/*", idx):
        idx += 2
        nest = 1
        while idx < length and nest > 0:
            if text.startswith("/*", idx):
                nest += 1
                idx += 2
            elif text.startswith("*/", idx):
                nest -= 1
                idx += 2
            else:
                idx += 1
        return idx
    if text[idx] in {"r", "b"}:
        pos = idx + 1
        if text[idx] == "b" and pos < length and text[pos] == "r":
            pos += 1
        if text[idx] == "r" or pos > idx + 1:
            hashes = 0
            while pos < length and text[pos] == "#":
                hashes += 1
                pos += 1
            if pos < length and text[pos] == '"':
                closing = '"' + ("#" * hashes)
                end = text.find(closing, pos + 1)
                return length if end == -1 else end + len(closing)
        elif pos < length and text[pos] == '"':
            idx = pos
    if text[idx] == '"':
        idx += 1
        while idx < length:
            if text[idx] == "\\":
                idx += 2
            elif text[idx] == '"':
                return idx + 1
            else:
                idx += 1
        return length
    if text[idx] == "'" and idx + 1 < length:
        if text[idx + 1] == "\\":
            end = text.find("'", idx + 3)
            if end != -1 and end - idx <= 12:
                return end + 1
        elif idx + 2 < length and text[idx + 2] == "'" and text[idx + 1] != "'":
            return idx + 3
    return None


def brace_end(text, open_pos):
    depth = 0
    idx = open_pos
    length = len(text)
    while match := BRACE_TOKEN.search(text, idx):
        idx = match.start()
        skipped = skip_rust_non_code(text, idx)
        if skipped is not None:
            idx = skipped
            continue
        ch = text[idx]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return idx + 1
        idx += 1
    return length


def code_analysis(base, paths):
    paths = [path for path in paths if not platform_path(path) and matches(path, ("*.rs", "*Cargo.toml"))]
    if not paths:
        return {}, {}
    changes = {}
    file_only = {}
    trees = {rev: git_tree(rev) for rev in (base, "HEAD")}
    sources = {}
    needed = set()
    for revision, tree in trees.items():
        changed = tree.keys() & paths
        needed.update(tree[path] for path in changed)
        crates = {crate_dir_for(path, tree) for path in changed if path.endswith(".rs")}
        for crate_dir in crates:
            files = crate_sources(crate_dir, tree)
            sources[revision, crate_dir] = files
            needed.update(tree[path] for path in files)
    blob_cache = read_blobs(needed)
    reached_cache = {}
    complete_cache = {}

    def file_gate(revision, path, *, prefer_production=True):
        if not path.endswith(".rs"):
            return set()
        tree_files = trees[revision]
        if path not in tree_files:
            return set()
        crate_dir = crate_dir_for(path, tree_files)
        key = (revision, crate_dir)
        if key not in reached_cache:
            contents = {name: blob_cache[tree_files[name]] for name in sources[key] if tree_files[name] in blob_cache}
            complete_cache[key] = len(contents) == len(sources[key])
            reached_cache[key] = module_reached_builds(
                revision, crate_dir, tree_files, brace_end, contents=contents,
            )
        if not prefer_production and not complete_cache[key]:
            return set()
        builds = reached_cache[key].get(path)
        if not builds:
            return set()
        allowed = build_platforms(builds, prefer_production=prefer_production)
        return set(allowed) if allowed and allowed != ALL_OS else set()

    for path in paths:
        diff = subprocess.check_output(
            ["git", "diff", "--no-renames", "--no-color", "-U0", base, "HEAD", "--", path], cwd=ROOT,
        )
        hunks = HUNK.findall(diff.decode("utf-8", "replace"))
        platforms = set()
        for side, revision in ((0, base), (2, "HEAD")):
            ranges = [(int(h[side]), int(h[side + 1] or 1)) for h in hunks if h[side + 1] != "0"]
            if ranges:
                text = blob_cache.get(trees[revision].get(path))
                if text is None:
                    text = subprocess.check_output(["git", "show", f"{revision}:{path}"], cwd=ROOT).decode("utf-8", "replace")
                platforms |= changed_platforms(text, ranges, brace_end)
                platforms |= file_gate(revision, path, prefer_production=True)
                if (path == "build.rs" or path.endswith("/build.rs")) and re.search(r"\bCARGO_CFG_TARGET_(?:OS|FAMILY)\b", text):
                    named = {os_name for os_name in BACKENDS if re.search(rf"\b{os_name}\b", text)}
                    if re.search(r"\bunix\b", text):
                        named.update(("linux", "macos"))
                    platforms |= named or set(ALL_OS)
        if platforms:
            changes[path] = platforms
        if path.endswith(".rs"):
            strict_allowed = set()
            strict_known = True
            seen_any = False
            for revision in (base, "HEAD"):
                if path not in trees[revision]:
                    continue
                seen_any = True
                gate = file_gate(revision, path, prefer_production=False)
                if not gate:
                    strict_known = False
                    break
                strict_allowed |= gate
            if seen_any and strict_known and len(strict_allowed) == 1:
                file_only[path] = next(iter(strict_allowed))
    return changes, file_only


def code_changes(base, paths):
    return code_analysis(base, paths)[0]


def input_roots(packages, path, platform):
    owners = {pkg for pkg in packages if path.startswith(pkg + "/")}
    if owners:
        return owners
    if platform and not path.startswith("engine/ardiacore-linux/"):
        return {pkg for pkg in packages if packages[pkg]["name"] in BACKENDS[platform] | {"ardia-app"}}
    if path.startswith("packages/core-rs/crates/"):
        return {"/".join(path.split("/")[:4])}
    if path.startswith("packages/core/src/"):
        return {"crates/ardia-omnibox"}
    if path.startswith("engine/"):
        return {"crates/ardia-engine"}
    if path.startswith(("apps/browser/", "extras/plugins/")):
        return {"crates/ardia-app"}
    if path.startswith("third_party/"):
        return set(packages)
    return set()


def impacts_platform(path, only, changes, platform):
    if only[path] is not None:
        return only[path] == platform
    if path in changes:
        return platform in changes[path]
    return True


def shard_list(names, max_shards, *, full=False):
    if full or "ardia-app" in names or "ardia-ui" in names:
        count = max_shards
    elif len(names) > 2:
        count = min(max_shards, len(names))
    else:
        count = 1
    return list(range(1, count + 1))


def macos_clippy_crates(packages):
    return sorted(MACOS_CLIPPY_CRATES.intersection(packages))


def lint_crates_csv(names):
    return ",".join(sorted(name for name in names if not name.startswith("gpui"))) or "none"


def warm_lint_crates_csv(names, main):
    scoped = lint_crates_csv(names)
    if scoped == "none" or scoped == main:
        return scoped
    if "ardia-app" not in names:
        return main
    return scoped + ",ardia-test-features"


def is_gpui_input(packages, path):
    return matches(path, GPUI_INPUTS) or any(path.startswith(pkg + "/") for pkg in packages)


def plan(packages, paths, full=False, changes=None, land=False, allow_lint_only=True, file_only=None):
    packages = {path: pkg for path, pkg in packages.items() if pkg["name"] not in MOBILE_ONLY | {"ardia-test-features"}}
    workspace_names = {pkg["name"] for pkg in packages.values()}
    ignored_paths = MOBILE_ONLY_PATHS + PLANNER_ONLY
    paths = [path for path in paths if not matches(path, ignored_paths) and is_gpui_input(packages, path)]
    active_paths = set(paths)
    changes = {path: platforms for path, platforms in (changes or {}).items() if path in active_paths}
    file_only = {path: os_name for path, os_name in (file_only or {}).items() if path in active_paths and os_name in ALL_OS}
    lint_only = any(matches(path, LINT_ONLY) for path in paths)
    clippy_only = any(matches(path, CLIPPY_ONLY) for path in paths)
    lint_paths_full = not allow_lint_only and (lint_only or clippy_only)
    build_paths = paths if not allow_lint_only else [path for path in paths if not matches(path, LINT_ONLY + CLIPPY_ONLY)]
    only = {path: platform_path(path) or file_only.get(path) for path in build_paths}
    roots = {path: input_roots(packages, path, only[path]) for path in build_paths}
    shared = [path for path in build_paths if not only[path]]
    workspace = full or lint_paths_full or any(matches(path, WORKSPACE) for path in shared)
    rustdoc = "scripts/ci/gpui-rustdoc.rs" in shared
    native = set(only.values()) | set().union(*(changes[path] for path in build_paths if path in changes))
    gpui = any(path.startswith(("third_party/gpui/gpui/", "third_party/gpui/gpui_platform/")) for path in shared)
    gpui_platform_windows = any(
        path.startswith("third_party/gpui/gpui_platform/") and impacts_platform(path, only, changes, "windows")
        for path in shared
    )
    linux = full or bool(shared) or "linux" in native
    desktop_harness = any(
        path in ("crates/ardia-app/tests/refusal_dialog_attached.rs", "crates/ardia-app-host/tests/fake_engine.rs")
        or path.startswith("crates/ardia-app-host/tests/fake_engine/")
        or path.startswith("crates/ardia-app/tests/refusal_dialog/")
        for path in shared
    )
    linux_os = workspace or gpui or desktop_harness or "linux" in native
    host_stub = "crates/ardia-app-host/src/unsupported.rs" in build_paths
    macos_inputs = [
        path for path in build_paths
        if not matches(path, MACOS_IGNORED) and (
            only[path] == "macos" or "macos" in changes.get(path, ())
            or path == "crates/ardia-app-host/src/unsupported.rs"
            or ((full or land) and impacts_platform(path, only, changes, "macos") and path.startswith((
                "third_party/gpui/gpui/", "third_party/gpui/gpui_platform/",
                "crates/ardia-engine/", "crates/ardia-webkit/", "crates/ardia-ui/",
            )))
        )
    ]
    macos = workspace or bool(macos_inputs)
    bundle = full or (
        land and any(
            only[path] in (None, "macos") and not matches(path, ("*/tests/*",)) and matches(path, MAC_BUNDLE)
            for path in build_paths
        )
    )
    windows_lint = workspace or clippy_only or gpui or desktop_harness or "windows" in native
    windows_tests_run = (
        workspace or gpui or desktop_harness or rustdoc or "windows" in native
        if (full or land)
        else workspace or gpui_platform_windows or rustdoc or "windows" in native
    )
    windows_any = windows_lint or windows_tests_run
    run_linux_clippy = linux or clippy_only
    run_lint = linux or windows_lint or macos or lint_only or clippy_only

    def affected(inputs):
        touched = set().union(*(roots[path] for path in inputs))
        if workspace or not touched:
            return set(packages)
        return reverse_closure(packages, touched) & packages.keys() or set(packages)

    def names_for(platform, scope):
        excluded = set().union(*BACKENDS.values()) - BACKENDS[platform]
        if platform != "macos":
            excluded.add("ardia-dev-dylib")
        elif not host_stub:
            excluded.add("ardia-app-host")
        return {packages[p]["name"] for p in scope} - excluded

    dirty_all = set().union(*(roots[path] for path in build_paths)) if build_paths else set()

    def unify_scope_for(scope):
        dirty_outside = (dirty_all & packages.keys()) - scope
        blocked = reverse_closure(packages, dirty_outside) if dirty_outside else set()
        return (set(packages) - blocked) | scope

    selected = affected(build_paths) if (full or build_paths) else set()
    linux_scope = set(packages) if rustdoc else (affected(path for path in build_paths if only[path] != "windows") if linux else set())
    macos_test_scope = affected(path for path in build_paths if only[path] in (None, "macos")) if macos else set()
    macos_scope = affected(macos_inputs) if macos and linux else macos_test_scope
    windows_scope = set(packages) if rustdoc else (affected(
        path for path in build_paths if only[path] == "windows" or "windows" in changes.get(path, ()) or gpui or desktop_harness
    ) if (windows_tests_run or (windows_lint and not clippy_only)) else set())
    linux_names = names_for("linux", linux_scope)
    linux_lint_names = names_for("linux", packages) if clippy_only else linux_names
    macos_lint = macos_clippy_crates(workspace_names) if clippy_only else macos_clippy_crates(names_for("macos", macos_scope))
    windows_names = names_for("windows", windows_scope)
    if windows_tests_run or (windows_lint and not clippy_only):
        windows_names.update(pkg["name"] for pkg in packages.values() if pkg["name"] == "gpui_windows")
    windows_lint_names = names_for("windows", packages) if clippy_only else windows_names
    linux_unify_names = names_for("linux", unify_scope_for(linux_scope)) if linux else set()
    macos_unify_names = names_for("macos", unify_scope_for(macos_scope)) if macos else set()
    windows_portable = windows_names - linux_names - {"gpui_windows"}
    if not windows_tests_run:
        windows_tests = "none"
    elif linux and not windows_portable:
        windows_tests = "focused"
    elif windows_names & linux_names:
        windows_tests = "mixed"
    else:
        windows_tests = "all"
    linux_shards = shard_list(linux_names, LINUX_SHARDS, full=full) if linux else [1]
    windows_unify_names = windows_names | names_for("windows", unify_scope_for(windows_scope)) if windows_tests_run else set()
    if windows_tests == "focused":
        windows_shards = [1, 2] if {"ardia-app", "gpui_windows"} <= windows_names else [1]
    else:
        if windows_tests == "mixed":
            windows_shards = list(range(1, WINDOWS_SHARDS + 1)) if {"ardia-app", "ardia-ui"} & windows_portable else [1, 2]
        else:
            windows_shards = shard_list(windows_names, WINDOWS_SHARDS, full=full) if windows_tests == "all" else [1]
    main_lint = lint_crates_csv(names_for("linux", packages))
    main_macos_lint = lint_crates_csv(macos_clippy_crates(workspace_names))
    return {
        "linux_crates_csv": ",".join(sorted(linux_names)),
        "linux_unify_crates_csv": ",".join(sorted(linux_unify_names)),
        "linux_shards": linux_shards,
        "main_lint_crates_csv": main_lint,
        "main_macos_lint_crates_csv": main_macos_lint,
        "warm_linux_lint_crates_csv": warm_lint_crates_csv(linux_lint_names, main_lint),
        "warm_macos_lint_crates_csv": warm_lint_crates_csv(macos_lint, main_macos_lint),
        "warm_windows_lint_crates_csv": warm_lint_crates_csv(windows_lint_names, main_lint),
        "macos_lint_crates_csv": ",".join(macos_lint) or "none",
        "macos_crates_csv": ",".join(sorted(names_for("macos", macos_test_scope))),
        "macos_unify_crates_csv": ",".join(sorted(macos_unify_names)),
        "windows_test_crates_csv": ",".join(sorted(windows_names)),
        "windows_portable_crates_csv": ",".join(sorted(windows_portable)) if windows_tests == "mixed" else "",
        "windows_unify_crates_csv": ",".join(sorted(windows_unify_names)),
        "windows_lint_crates_csv": lint_crates_csv(windows_lint_names),
        "windows_tests": windows_tests,
        "windows_shards": windows_shards,
        "crates": sorted(packages[p]["name"] for p in selected),
        "crates_csv": lint_crates_csv(linux_lint_names),
        "full": workspace,
        "run_lint": run_lint,
        "run_linux_clippy": run_linux_clippy,
        "run_linux_portable": linux,
        "run_linux_os": linux_os,
        "run_macos": macos,
        "run_macos_lint": bool(macos_lint),
        "run_macos_bundle": bundle,
        "run_windows_lint": windows_lint,
        "run_windows_tests": windows_tests_run,
        "macos_all_tests": False,
        "macos_visual": full or any(
            path.startswith("crates/ardia-ui/") and only[path] in (None, "macos") and not matches(path, MACOS_IGNORED)
            for path in build_paths
        ),
        "macos_attached": workspace or gpui or any(path.startswith("third_party/gpui/") and only[path] == "macos" for path in build_paths),
    }


def package_rules(platform):
    release = (
        "engine/*", f"scripts/{platform}/*", f".github/workflows/{platform}.yml",
        *(("scripts/verify-packaged-features.mjs", "scripts/release/windows-*") if platform == "windows" else ()),
    )
    build = (
        ".github/actions/ubo/*", ".github/actions/rust-*", "crates/ardia-engine/*", "crates/ardia-app-host/*",
        "packages/core-rs/Cargo.toml", "packages/core-rs/Cargo.lock", "packages/core-rs/rust-toolchain.toml",
        "packages/core-rs/crates/ardia-update-verify/*", "packages/core-rs/crates/ardia-update-core/*",
        "packages/core-rs/crates/ardia-crypto/*", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml",
        "apps/browser/official-plugins.json", "scripts/lib/instance.mjs", "scripts/ci/rustup.sh",
        f"crates/*/{platform}_*",
    )
    if platform == "linux":
        build += (
            "packages/ardiacore/prebuilt-engines-linux*.tsv", "packages/ardiacore/scripts/fetch-engine.sh",
            "apps/cli/install.sh", "scripts/release/official-plugins.py", "scripts/lib/cargo-path.sh",
            "scripts/verify-packaged-features*", "scripts/ci/free-disk.sh", "scripts/ci/gpui-tests.py",
        )
    else:
        build += ("crates/ardia-app/src/control_ops/windows.rs",)
    return release, build


def package_cfg_candidates(platform, paths):
    release, build = package_rules(platform)
    return [
        path for path in paths
        if not matches(path, PACKAGE_IGNORED)
        and platform_path(path) is None
        and matches(path, ("*.rs", "*Cargo.toml"))
        and (matches(path, release) or matches(path, build))
    ]


def package_depth(platform, paths, changes=None):
    release, build = package_rules(platform)
    changes = changes or {}
    relevant = [
        path for path in paths
        if not matches(path, PACKAGE_IGNORED)
        and platform_path(path) in (None, platform)
        and not (platform_path(path) is None and path in changes and platform not in changes[path])
    ]
    full = any(matches(path, release) for path in relevant)
    result = {"full": full, "build": full or any(platform_path(path) == platform or matches(path, build) for path in relevant)}
    if platform == "linux":
        result["arm64"] = any(path == "packages/ardiacore/prebuilt-engines-linux-arm64.tsv" for path in relevant)
    return result


def service_registry_changed(base, paths):
    sources = [path for path in paths if matches(path, ENGINE_SERVICE_MM)]
    return bool(sources) and subprocess.run([
        "git", "diff", "--quiet", "--no-renames", r"-G^AC_(ENGINE|PROFILE|ARGS)_CALL\(",
        base, "HEAD", "--", *sources,
    ], cwd=ROOT).returncode != 0


def base_commit_exists(base):
    if not base or re.fullmatch(r"0+", base):
        return False
    return subprocess.run(
        ["git", "cat-file", "-e", f"{base}^{{commit}}"], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    ).returncode == 0


def main():
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--base")
    group.add_argument("--full", action="store_true")
    parser.add_argument("--land", action="store_true")
    parser.add_argument("--push", action="store_true")
    parser.add_argument("--package", choices=("linux", "windows"))
    args = parser.parse_args()
    use_full = args.full or (args.base is not None and not base_commit_exists(args.base))
    paths = []
    if args.base and not use_full:
        changed = subprocess.check_output(
            ["git", "diff", "--name-only", "--no-renames", "-z", args.base, "HEAD"], cwd=ROOT,
        )
        paths = [os.fsdecode(path) for path in changed.split(b"\0") if path]
    if args.package:
        full_pkg = {"full": True, "build": True}
        if args.package == "linux":
            full_pkg["arm64"] = True
        if use_full:
            print(json.dumps(full_pkg))
            return
        candidates = package_cfg_candidates(args.package, paths)
        pkg_changes = code_changes(args.base, candidates) if candidates else {}
        depth = package_depth(args.package, paths, pkg_changes)
        if not depth["full"] and service_registry_changed(args.base, paths):
            depth.update(full=True, build=True)
        print(json.dumps(depth))
        return
    changes, file_only = code_analysis(args.base, paths) if (args.base and not use_full) else ({}, {})
    data = plan(
        cargo_packages(), paths, use_full,
        changes,
        land=args.land,
        allow_lint_only=not args.push and os.environ.get("GITHUB_EVENT_NAME") != "push",
        file_only=file_only,
    )
    print(json.dumps(data, indent=2))
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a") as stream:
            for name, value in data.items():
                encoded = value if isinstance(value, str) else json.dumps(value, separators=(",", ":"))
                stream.write(f"{name}={encoded}\n")


if __name__ == "__main__":
    main()
