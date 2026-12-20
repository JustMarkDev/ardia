#!/usr/bin/env bash
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH" COPYFILE_DISABLE=1

test_lab_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$test_lab_dir/../.." && pwd -P)"
. "$repo_root/scripts/lib/launchservices.sh"
lab_root="${ARDIA_LAB_ROOT:-$HOME/test-lab}"
lab_remote_root="${ARDIA_LAB_REMOTE_ROOT:-test-lab}"
linux_vm="${ARDIA_LAB_LINUX_VM:-ardia-linux-test}"
linux_vm_key="${ARDIA_LAB_VM_KEY:-$HOME/.ssh/vm_ed25519}"
linux_vm_user="${ARDIA_LAB_VM_USER:-admin}"
release_repo="${ARDIA_LAB_RELEASE_REPO:-ardia-browser/ardia}"
export test_lab_dir repo_root lab_root lab_remote_root linux_vm linux_vm_key linux_vm_user release_repo

die() { echo "error: $*" >&2; exit 1; }
note() { echo "==> $*" >&2; }

lab_host() {
  local host="${1:-${ARDIA_LAB_HOST:-}}"
  case "$host" in
    "" | local | localhost) echo local ;;
    -*) die "a lab host is an ssh alias, got '$host'" ;;
    *) echo "$host" ;;
  esac
}

safe_id() {
  [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "${2:-an id} starts with a letter or digit and holds only letters, digits, '.', '_' and '-', got '$1'"
  printf '%s\n' "$1"
}

lab_ssh() {
  local host="$1"
  shift
  ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=30 "$host" "$@"
}

remote_sh() {
  local host="$1" script="$2"
  shift 2
  lab_ssh "$host" "$(printf '%q ' bash -c "$script" lab-remote "$@")"
}

lab_run_id() { safe_id "${1:-run}-$(date -u +%Y%m%dT%H%M%SZ)-$$" "a run id"; }

real_path() { python3 -I -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$1"; }

installed_app() {
  case "$(real_path "$1" | tr '[:upper:]' '[:lower:]')/" in
    /applications/* | /system/*) return 0 ;;
  esac
  return 1
}

release_version() {
  local tag="$1"
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.]+)?$ ]] || die "a release tag looks like v0.2.51 or v0.2.51-nightly.3, got '$tag'"
  echo "${tag#v}"
}

release_url() { echo "https://github.com/$release_repo/releases/download/$1/$2"; }

release_digest() {
  local tag="$1" name="$2"
  curl -fsSL --retry 3 "https://api.github.com/repos/$release_repo/releases/tags/$tag" \
    | python3 -I -c 'import json, sys; name = sys.argv[1]; print(next((a.get("digest") or "" for a in json.load(sys.stdin)["assets"] if a["name"] == name), "").removeprefix("sha256:"))' "$name"
}

with_file_lock() {
  local lock="$1"
  shift
  python3 -I -c '
import fcntl, os, signal, sys
lock, command = sys.argv[1], sys.argv[2:]
name = os.path.basename(lock)
limit = os.environ.get("ARDIA_LAB_LOCK_TIMEOUT_SECONDS", "600")
timeout = int(limit) if limit.isascii() and limit.isdigit() else 0
if not 0 < timeout <= 100_000_000:
    sys.exit(f"error: ARDIA_LAB_LOCK_TIMEOUT_SECONDS must be whole seconds from 1 to 100000000, got {limit!r}")
fd = os.open(lock, os.O_CREAT | os.O_RDWR, 0o600)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    signal.signal(signal.SIGALRM, lambda *_: sys.exit(f"error: timed out after {timeout}s waiting for {name}"))
    signal.alarm(timeout)
    print(f"==> waiting up to {timeout}s for another run to finish with {name}", file=sys.stderr)
    fcntl.flock(fd, fcntl.LOCK_EX)
    signal.alarm(0)
os.set_inheritable(fd, True)
signal.signal(signal.SIGPIPE, signal.SIG_DFL)
os.execvp(command[0], command)
' "$lock" "$@"
}

fetch_release_asset() {
  local tag="$1" name="$2" dest_dir="$3" file
  safe_id "$name" "a release asset name" >/dev/null
  mkdir -p "$dest_dir"
  file="$dest_dir/$name"
  with_file_lock "$file.lock" bash -c '. "$1" && fetch_locked_asset "$2" "$3" "$4"' lab-fetch "$test_lab_dir/lib.sh" "$tag" "$name" "$file" || exit 1
  echo "$file"
}

fetch_locked_asset() {
  local tag="$1" name="$2" file="$3" sum part="$3.part.$$"
  if [ ! -s "$file.sha256" ]; then
    if curl -fsSL --retry 3 -o "$part" "$(release_url "$tag" "$name.sha256")" 2>/dev/null; then
      mv "$part" "$file.sha256"
    else
      rm -f "$part"
      sum="$(release_digest "$tag" "$name")" || sum=""
      [ -n "$sum" ] || die "release $tag publishes neither $name.sha256 nor a GitHub digest for $name"
      echo "$sum  $name" >"$file.sha256"
    fi
  fi
  if [ ! -s "$file" ]; then
    note "downloading $name ($tag)"
    curl -fsSL --retry 3 -o "$part" "$(release_url "$tag" "$name")" || { rm -f "$part"; die "couldn't download $name from $tag"; }
    mv "$part" "$file"
  fi
  sum="$(awk 'NR == 1 {print $1}' "$file.sha256")"
  [ "$(shasum -a 256 "$file" | awk '{print $1}')" = "$sum" ] || { rm -f "$file" "$file.sha256"; die "$name doesn't match its published sha256"; }
}
