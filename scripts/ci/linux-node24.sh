#!/usr/bin/env bash
set -euo pipefail

if [[ $(node --version 2>/dev/null) == v24.* ]]; then
  echo "ready=true" >> "$GITHUB_OUTPUT"
elif [[ -n ${RUNNER_TOOL_CACHE:-} ]]; then
  for exe in "$RUNNER_TOOL_CACHE"/node/24.*/x64/bin/node; do
    if [[ -x $exe && $("$exe" --version) == v24.* ]]; then
      echo "${exe%/*}" >> "$GITHUB_PATH"
      echo "ready=true" >> "$GITHUB_OUTPUT"
      break
    fi
  done
fi
