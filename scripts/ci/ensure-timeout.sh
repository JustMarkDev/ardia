#!/usr/bin/env bash
set -euo pipefail
command -v timeout >/dev/null && exit 0
dir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/bin"
mkdir -p "$dir"
python3 -I - "$dir/timeout" <<'PY'
import pathlib, sys
shebang = chr(35) + "!/usr/bin/env python3\n"
body = """import subprocess, sys
def parse_secs(raw):
    if raw.endswith("s"):
        return float(raw[:-1])
    if raw.endswith("m"):
        return float(raw[:-1]) * 60
    if raw.endswith("h"):
        return float(raw[:-1]) * 3600
    return float(raw)
args = sys.argv[1:]
kill_after = None
while args and args[0].startswith("-"):
    opt = args.pop(0)
    if opt in ("-k", "--kill-after"):
        kill_after = parse_secs(args.pop(0))
    elif opt == "--":
        break
secs = parse_secs(args.pop(0))
proc = subprocess.Popen(args)
try:
    sys.exit(proc.wait(timeout=secs))
except subprocess.TimeoutExpired:
    proc.terminate()
    try:
        proc.wait(timeout=kill_after if kill_after is not None else 5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
    sys.exit(124)
"""
path = pathlib.Path(sys.argv[1])
path.write_text(shebang + body)
path.chmod(0o755)
PY
[ -z "${GITHUB_PATH:-}" ] || echo "$dir" >> "$GITHUB_PATH"
