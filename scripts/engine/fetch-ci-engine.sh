#!/usr/bin/env bash
# Downloads the engine Engine CI built for a pull request (--pr) or for a branch dispatch of Engine CI (--run), checks
# every file's SHA-256, unpacks the engine and prints where it is. It runs gh with your own login (gh auth login), and no
# token goes anywhere but GitHub. With --install (macOS) it also adopts the engine into
# packages/ardiacore/scripts/fetch-engine.sh's store when this checkout's macOS engine key is the one the build claims,
# so the next app build uses it.
#
# --pr <n>    The engines live in a private repository whose read access is synced from .github/TEAM.td and
#             .github/VOUCHED.td, so GitHub itself is the gate. It takes the pull request's newest manifest (by run and
#             attempt) and checks every file against it.
# --run <id>  A branch dispatch (gh workflow run engine-ci.yml --ref <branch>) posts no pull request comment and stores
#             nothing in the engines repository: each platform it builds is the engine-dev-<platform> Actions artifact
#             of that run, kept 3 days. It checks the run is an Engine CI workflow_dispatch run, takes the artifact, and
#             checks every file against the .sha256 and SHA256SUMS files packed beside it, the engine archive included,
#             and the engine key the build recorded.
#
#   scripts/engine/fetch-ci-engine.sh (--pr <n> | --run <id>) [--platform mac-arm64|linux-x64|win-x64]
#                                     [--dest <dir> | --out <dir>] [--install]
#   scripts/engine/fetch-ci-engine.sh -h | --help
#
# ARDIA_ENGINES_REPO names another engines repository (default ardia-browser/engines); ARDIA_CI_REPO the repository
# whose Engine CI runs --run reads (default ardia-browser/ardia).
set -euo pipefail
engines=${ARDIA_ENGINES_REPO:-ardia-browser/engines}
ci_repo=${ARDIA_CI_REPO:-ardia-browser/ardia}
root=$(cd "$(dirname "$0")/../.." && pwd)
die() { echo "fetch-ci-engine: $*" >&2; exit 1; }
pr="" run="" platform="" dest="" install=0
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) platform=mac-arm64 ;;
  Linux-x86_64) platform=linux-x64 ;;
esac
while [ $# -gt 0 ]; do
  case "$1" in
    --pr) pr=${2:-}; shift 2 ;;
    --run) run=${2:-}; shift 2 ;;
    --platform) platform=${2:-}; shift 2 ;;
    --dest | --out) dest=${2:-}; shift 2 ;;
    --install) install=1; shift ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) die "unknown argument $1 (--help)" ;;
  esac
done
[ -z "$pr" ] || [ -z "$run" ] || die "--pr and --run name different builds: pass one"
if [ -n "$run" ]; then
  [[ "$run" =~ ^[1-9][0-9]*$ ]] || die "--run <id> wants an Actions run id, such as the number in .../actions/runs/<id>"
else
  [[ "$pr" =~ ^[1-9][0-9]*$ ]] || die "--pr <number> or --run <id> is required"
fi
case "$platform" in mac-arm64 | linux-x64 | win-x64) ;; *) die "--platform must be mac-arm64, linux-x64 or win-x64" ;; esac
[[ "$engines" =~ ^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$ ]] || die "ARDIA_ENGINES_REPO must be owner/name"
[[ "$ci_repo" =~ ^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$ ]] || die "ARDIA_CI_REPO must be owner/name"
[ "$install" = 0 ] || [ "$platform" = mac-arm64 ] || die "--install is for mac-arm64 only"
for tool in gh python3 shasum tar; do command -v "$tool" >/dev/null || die "$tool is required"; done
gh auth status >/dev/null 2>&1 || die "sign in to GitHub first: gh auth login"

work=$(mktemp -d "${TMPDIR:-/tmp}/ci-engine.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/files"
archive=""

fetch_pr() {
  if ! gh release view "pr-$pr" -R "$engines" --json assets --jq '.assets[].name' >"$work/assets.txt" 2>"$work/error"; then
    if grep -qiE "not found|404" "$work/error"; then
      die "no engine for #$pr in $engines, or you can't see that repository yet: vouched contributors and maintainers get read access (accept the invitation GitHub emailed you)"
    fi
    die "gh couldn't read $engines: $(head -1 "$work/error")"
  fi
  manifest=$(python3 -I -c '
import re, sys
best = None
for name in open(sys.argv[1]).read().split():
    m = re.fullmatch(r"manifest-" + re.escape(sys.argv[2]) + r"-([0-9]+)-([0-9]+)\.json", name)
    if m and (best is None or (int(m[1]), int(m[2])) > best[0]):
        best = ((int(m[1]), int(m[2])), name)
print(best[1] if best else "")
' "$work/assets.txt" "$platform")
  [ -n "$manifest" ] || die "no $platform engine for #$pr yet"
  gh release download "pr-$pr" -R "$engines" -p "$manifest" -D "$work" || die "couldn't download $manifest"
  python3 -I - "$work/$manifest" "$pr" "$platform" >"$work/plan.tsv" <<'PY'
import json, re, sys
d = json.load(open(sys.argv[1]))
assert d["format"] == 1 and d["pr"] == int(sys.argv[2]) and d["platform"] == sys.argv[3]
assert re.fullmatch(r"[0-9a-f]{40}", d["head"]) and re.fullmatch(r"[0-9]+-[0-9]+", d["attempt"])
assert d.get("claimed_key", "") == "" or re.fullmatch(r"[0-9a-f]{40}", d["claimed_key"])
print("head", d["head"], d.get("claimed_key") or "-", d["attempt"])
for f in d["files"]:
    assert re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}", f["name"]) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,255}", f["asset"])
    assert re.fullmatch(r"[0-9a-f]{64}", f["sha256"]) and isinstance(f["size"], int)
    print("file", f["name"], f["asset"], f["sha256"], f["size"])
PY
  record="$work/$manifest"
  while read -r kind name asset sha size; do
    [ "$kind" = file ] || continue
    echo "downloading $name ($((size / 1048576)) MB)" >&2
    gh release download "pr-$pr" -R "$engines" -p "$asset" -D "$work/files" || die "couldn't download $asset"
    mv "$work/files/$asset" "$work/files/$name"
    [ "$(shasum -a 256 "$work/files/$name" | awk '{ print $1 }')" = "$sha" ] || die "$name doesn't match its SHA-256"
    case "$name" in
      *-symbols.* | *-source.* | *.sha256 | *.txt) ;;
      *.tar.xz | *.zip) archive="$work/files/$name" ;;
    esac
  done <"$work/plan.tsv"
}

fetch_run() {
  if ! gh run view "$run" -R "$ci_repo" --json workflowName,event,headSha,headBranch,attempt >"$work/run.json" 2>"$work/error"; then
    if grep -qiE "not found|404" "$work/error"; then
      die "no run $run in $ci_repo, or you can't see it"
    fi
    die "gh couldn't read run $run in $ci_repo: $(head -1 "$work/error")"
  fi
  python3 -I - "$work/run.json" "$run" >"$work/run.tsv" 2>"$work/error" <<'PY' || die "$(tail -1 "$work/error")"
import json, re, sys
d = json.load(open(sys.argv[1]))
run = sys.argv[2]
if d.get("workflowName") != "Engine CI":
    sys.exit(f"run {run} is a {d.get('workflowName')!r} run, not Engine CI")
if d.get("event") != "workflow_dispatch":
    sys.exit(f"run {run} was started by {d.get('event')}, and only a branch dispatch (gh workflow run engine-ci.yml --ref <branch>) uploads engine-dev artifacts: for a pull request use --pr")
if not re.fullmatch(r"[0-9a-f]{40}", d.get("headSha", "")) or not isinstance(d.get("attempt"), int):
    sys.exit(f"run {run} names no head commit or attempt")
print(d["headSha"], f"{run}-{d['attempt']}", re.sub(r"[^A-Za-z0-9._/-]", "?", d.get("headBranch") or "-"))
PY
  read -r run_head run_attempt run_branch <"$work/run.tsv"
  echo "downloading engine-dev-$platform from run $run ($run_branch at ${run_head:0:12})" >&2
  gh run download "$run" -R "$ci_repo" -n "engine-dev-$platform" -D "$work/files" >/dev/null 2>"$work/error" ||
    die "run $run has no engine-dev-$platform artifact: that platform didn't build in it, it hasn't finished, or its 3-day retention ran out ($(head -1 "$work/error"))"
  record="$work/ci-engine-run.json"
  python3 -I - "$work/files" "$run" "$run_attempt" "$run_head" "$platform" "$record" >"$work/plan.tsv" 2>"$work/error" <<'PY' || die "$(tail -1 "$work/error")"
import hashlib, json, os, re, stat, sys
folder, run, attempt, head, platform, record = sys.argv[1:7]
safe = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,255}")
names = sorted(os.listdir(folder))
for name in names:
    if not safe.fullmatch(name):
        sys.exit(f"the artifact holds {name!r}, which isn't a plain file name")
    if not stat.S_ISREG(os.lstat(os.path.join(folder, name)).st_mode):
        sys.exit(f"the artifact's {name} isn't a regular file")
if "engine-key" not in names:
    sys.exit("the artifact has no engine-key: it isn't an engine-dev artifact")
key = open(os.path.join(folder, "engine-key")).read().strip()
if not re.fullmatch(r"[0-9a-f]{40}", key):
    sys.exit("the artifact's engine-key isn't a 40-character key")
def digest(name):
    h = hashlib.sha256()
    with open(os.path.join(folder, name), "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()
expected = {}
for sums in [n for n in names if n.endswith(".sha256") or n == "SHA256SUMS"]:
    for line in open(os.path.join(folder, sums)).read().splitlines():
        if not line.strip():
            continue
        m = re.fullmatch(r"([0-9a-f]{64}) [ *]([^/]+)", line.strip())
        if not m:
            sys.exit(f"{sums} has a line that isn't <sha256>  <file>")
        sha, target = m[1], m[2]
        if target not in names:
            sys.exit(f"{sums} lists {target}, which the artifact doesn't hold")
        if expected.setdefault(target, sha) != sha:
            sys.exit(f"{target} has two different SHA-256s")
for target, sha in expected.items():
    if digest(target) != sha:
        sys.exit(f"{target} doesn't match its SHA-256")
archives = [n for n in names if n.endswith((".tar.xz", ".zip")) and "-symbols." not in n and "-source." not in n]
if len(archives) != 1:
    sys.exit(f"the artifact holds {len(archives)} engine archives ({', '.join(archives) or 'none'}), not one")
if archives[0] not in expected:
    sys.exit(f"no .sha256 or SHA256SUMS in the artifact covers {archives[0]}, so it can't be checked")
files = [{"name": n, "sha256": expected.get(n) or digest(n), "size": os.path.getsize(os.path.join(folder, n))} for n in names]
json.dump({"format": 1, "run": int(run), "attempt": attempt, "head": head, "platform": platform, "claimed_key": key, "files": files}, open(record, "w"), indent=1)
print("head", head, key, attempt)
print("archive", archives[0])
PY
  archive="$work/files/$(awk '$1 == "archive" { print $2 }' "$work/plan.tsv")"
}

if [ -n "$run" ]; then fetch_run; build="run-$run"; else fetch_pr; build="pr-$pr"; fi
read -r _ head key attempt < <(grep '^head ' "$work/plan.tsv")
adopt_version="ci-pr-$pr-$attempt"
[ -z "$run" ] || adopt_version="ci-run-$attempt"
local_head=$(git -C "$root" rev-parse HEAD 2>/dev/null || echo "")
[ "$local_head" = "$head" ] || echo "note: this engine is built from $head (run $attempt); your checkout is at ${local_head:-no commit}" >&2
[ -n "$archive" ] || die "the store listed no engine archive"

dest=${dest:-${XDG_CACHE_HOME:-$HOME/.cache}/ardia/ci-engines/$build/$platform-${head:0:12}}
rm -rf "$dest.tmp" && mkdir -p "$dest.tmp"
case "$archive" in
  *.tar.xz) tar -xJf "$archive" -C "$dest.tmp" ;;
  *.zip) python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "$archive" "$dest.tmp" ;;
esac
cp "$record" "$dest.tmp/ci-engine.json"
rm -rf "$dest" && mv "$dest.tmp" "$dest"

if [ "$install" = 1 ]; then
  [ "$key" != - ] || die "the build claimed no engine key, so --install can't place it"
  local_key=$("$root/engine/engine-key.sh" --platform macos)
  [ "$local_key" = "$key" ] || die "this checkout's macOS engine key is ${local_key:0:12}, the engine's is ${key:0:12}: check out $head first"
  "$root/packages/ardiacore/scripts/fetch-engine.sh" --adopt "$dest/Chromium Framework.framework" \
    --adopt-version "$adopt_version" --adopt-source "$head" >/dev/null
  echo "adopted for this checkout's engine key; the next app build uses it" >&2
fi
echo "$dest"
