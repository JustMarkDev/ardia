#!/usr/bin/env bash
set -euo pipefail
COPYFILE_DISABLE=1 tar --no-mac-metadata -cf - -C "$DIST" Ardia.xcarchive provenance.txt |
  zstd -T0 -3 -o "$RUNNER_TEMP/build.tar.zst"
