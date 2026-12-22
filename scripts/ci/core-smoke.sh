#!/usr/bin/env bash
set -euo pipefail

root=$(mktemp -d "$RUNNER_TEMP/core-smoke.XXXXXX")
names=()
pids=()

smoke() {
  local compiler=$1 standard=$2 source=$3 library=$4
  shift 4
  "$compiler" "-std=$standard" -Wall -Wextra -Werror -pedantic -I include "$source" "target/release/libardia_$library.a" "$@" -o "$TMPDIR/smoke"
  if [[ $* == *-fsanitize=* ]]; then
    LD_PRELOAD="" "$TMPDIR/smoke"
  else
    "$TMPDIR/smoke"
  fi
}

start() {
  local name=$1
  shift
  names+=("$name")
  mkdir "$root/$name"
  (
    export TMPDIR="$root/$name"
    case "$1" in
      cc|c++) smoke "$@" ;;
      *) "$@" ;;
    esac
  ) >"$root/$name.log" 2>&1 &
  pids+=("$!")
}

imports() {
  local suite=$1 required=$2 file classes class
  file="tests/$suite/test_${suite//-/_}.py"
  classes=$(python3 -I - "$file" "$required" <<'PY'
import runpy
import sys
import unittest

required = set(filter(None, sys.argv[2].split(",")))
for name, value in runpy.run_path(sys.argv[1]).items():
    if not (isinstance(value, type) and issubclass(value, unittest.TestCase)):
        continue
    plat = getattr(value, "platform", None)
    if plat is not None:
        if plat in required:
            print(name)
    elif name == "HostileInputsThroughTheCAbi":
        if "rust" in required:
            print(name)
    else:
        print(name)
PY
  )
  [[ -n "$classes" ]]
  for class in $classes; do
    start "$suite-$class" env ARDIA_REQUIRE_IMPORT_CROSSCHECK="$required" python3 -I "$file" -v "$class"
  done
}

case "$1" in
  linux)
    imports import-netscape rust,linux
    imports import-bookmarks rust
    start linux-sync env ARDIA_REQUIRE_LINUX_CROSSCHECK=1 python3 -I tests/linux-sync/test_linux_sync.py -v
    start linux-update env ARDIA_REQUIRE_LINUX_CROSSCHECK=1 python3 -I tests/linux-update/test_linux_update.py -v
    start windows-update env ARDIA_REQUIRE_WINDOWS_CROSSCHECK=1 python3 -I tests/windows-update/test_windows_update.py -v
    start windows-sign node --test ../../scripts/windows/sign-update.test.mjs
    extra=(-lpthread -ldl -lm)
    sanitize=("-fsanitize=address,undefined" -fno-omit-frame-pointer -fno-sanitize-recover=all -g)
    for library in core update import; do
      source=${library}_smoke
      if [[ $library == core ]]; then source=smoke; fi
      start "$library-c" cc c11 "tests/c/$source.c" "$library" "${extra[@]}"
      start "$library-cpp" c++ c++17 "tests/cpp/$source.cc" "$library" "${extra[@]}"
    done
    start import-c-asan cc c11 tests/c/import_smoke.c import "${extra[@]}" "${sanitize[@]}"
    start import-cpp-asan c++ c++17 tests/cpp/import_smoke.cc import "${extra[@]}" "${sanitize[@]}"
    ;;
  macos)
    imports import-netscape swift
    imports import-bookmarks swift
    extra=()
    ;;
  *) exit 64 ;;
esac
start apple-core cc c11 tests/c/smoke.c apple ${extra[@]+"${extra[@]}"}
start apple-import cc c11 tests/c/import_smoke.c apple ${extra[@]+"${extra[@]}"}

failed=0
for i in "${!pids[@]}"; do
  rc=0
  wait "${pids[$i]}" || rc=$?
  echo "::group::${names[$i]} (exit $rc)"
  cat "$root/${names[$i]}.log"
  echo "::endgroup::"
  if [ "$rc" -ne 0 ]; then
    echo "::error::${names[$i]} failed with exit code $rc"
    failed=1
  fi
done
exit "$failed"
