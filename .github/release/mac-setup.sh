#!/usr/bin/env bash
prep="$RUNNER_TEMP/prep"

start_rustup() {
  mkdir -p "$prep"
  export RUST_TOOLCHAIN_LOG="$prep/rustup.log" RUST_TOOLCHAIN_STATUS="$prep/rustup.rc"
  (
    cd "$GPUI_TREE" || exit 1
    TARGET="${1:-}" nohup bash "$GITHUB_WORKSPACE/.github/actions/rust-env/toolchain.sh" >/dev/null 2>&1 </dev/null &
  )
}

start_bg() {
  local name="$1"
  shift
  mkdir -p "$prep"
  nohup bash -s "$prep/$name.rc" "$@" >"$prep/$name.out" 2>"$prep/$name.log" <<'RUN' &
    status=$1
    shift
    rc=0
    "$@" </dev/null || rc=$?
    printf "%s\n" "$rc" >"$status.part" && mv "$status.part" "$status"
RUN
}

wait_bg() {
  local name="$1" deadline=$((SECONDS + 900))
  until [ -f "$prep/$name.rc" ] || (( SECONDS > deadline )); do sleep 0.2; done
  [ -f "$prep/$name.rc" ] || { echo "::error::$name timed out"; exit 1; }
  [ ! -f "$prep/$name.log" ] || cat "$prep/$name.log" >&2
  [ "$(cat "$prep/$name.rc")" = 0 ] || { echo "::error::$name failed"; exit 1; }
}
