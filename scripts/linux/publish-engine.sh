#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/publish-engine.sh --out <chromium out dir> --source <ardia checkout> [--cpu x64|arm64] [--dest DIR] [--repo OWNER/NAME] [--upload]

Packs a Linux Chromium build into the prebuilt engine archive CI fetches with
packages/ardiacore/scripts/fetch-engine.sh --arch linux-x86_64|linux-arm64:
ArdiaCore-<key12>-linux-<cpu>.tar.xz and its .sha256, plus the symbols the
stripping removes, ArdiaCore-<key12>-linux-<cpu>-symbols.tar.xz and its .sha256
(scripts/linux/symbolize.py reads it), where key is the engine
key of <source> (engine/engine-key.sh --platform linux),
from a git checkout whose key paths are clean, or computed the same way over a
plain copy beside a <source>.commit file.

When chrome links libwayland-client.so.0, the engine must ship it, with that
SONAME, an $ORIGIN runpath in chrome, the client ABI the GPUI app calls
exported, and no glibc newer than 2.28 (scripts/linux/runtime_files.py);
publishing refuses anything else, before and after stripping.

  --out DIR        the Chromium out dir, e.g. out/Release_GN_linux_x64; copied
                   under the chromium lock and never modified
  --cpu CPU        x64 (default) or arm64: the target_cpu args.gn and every
                   ELF file must have; arm64 rows go to
                   packages/ardiacore/prebuilt-engines-linux-arm64.tsv, and an
                   x64 host strips them with binutils-aarch64-linux-gnu
  --source DIR     the Ardia source tree the engine was built from
  --dest DIR       where the archive goes (default: a new temporary dir);
                   existing archives are never overwritten
  --repo SLUG      the GitHub repo for --upload (default: $ARDIACORE_PREBUILT_REPO
                   or ardia-browser/ardia)
  --upload         create the engine-<key12> prerelease if needed, upload both
                   archives and their .sha256 files, and add the row to
                   packages/ardiacore/prebuilt-engines-linux.tsv, or the arm64
                   table (not committed)

Prints the archive path, then the table row.'
for arg in "$@"; do
  case "$arg" in -h|--help) echo "$usage"; exit 0 ;; esac
done
[ $# -gt 0 ] || { echo "$usage" >&2; exit 64; }
for tool in git python3 strip objcopy readelf tar xz flock; do
  command -v "$tool" >/dev/null || { echo "publish-engine.sh: $tool is required" >&2; exit 69; }
done
exec python3 "$(cd "$(dirname "$0")" && pwd)/publish_engine.py" "$@"
