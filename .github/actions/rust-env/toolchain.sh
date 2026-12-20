#!/usr/bin/env bash
set -euo pipefail
if [[ ${1:-} == --start ]]; then
  export RUST_TOOLCHAIN_LOG="$RUNNER_TEMP/rust-toolchain.log"
  export RUST_TOOLCHAIN_STATUS="$RUNNER_TEMP/rust-toolchain.status"
  rm -f "$RUST_TOOLCHAIN_STATUS" "$RUST_TOOLCHAIN_STATUS.part"
  nohup bash "${BASH_SOURCE[0]}" >/dev/null 2>&1 </dev/null &
  exit 0
fi
if [[ ${1:-} != --check ]]; then
  exec >"$RUST_TOOLCHAIN_LOG" 2>&1 </dev/null
  trap 'printf "%s\n" "$?" >"$RUST_TOOLCHAIN_STATUS.part" && mv "$RUST_TOOLCHAIN_STATUS.part" "$RUST_TOOLCHAIN_STATUS"' EXIT
fi
TOOLCHAIN=${TOOLCHAIN:-}
COMPONENTS=${COMPONENTS:-}
TARGET=${TARGET:-}
# shellcheck source=SCRIPTDIR/../../../scripts/ci/rustup.sh
source "$(dirname "${BASH_SOURCE[0]//\\//}")/../../../scripts/ci/rustup.sh"

channel=$TOOLCHAIN
wanted_components=$COMPONENTS
wanted_targets=$TARGET
verifiable=true
if [ -z "$channel" ] && [ -f rust-toolchain.toml ]; then
  channel=$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust-toolchain.toml)
  wanted_components="$wanted_components $(sed -n 's/^[[:space:]]*components[[:space:]]*=[[:space:]]*\[\(.*\)\].*/\1/p' rust-toolchain.toml | tr '",' '  ')"
  wanted_targets="$wanted_targets $(sed -n 's/^[[:space:]]*targets[[:space:]]*=[[:space:]]*\[\(.*\)\].*/\1/p' rust-toolchain.toml | tr '",' '  ')"
  if grep -Eq '^[[:space:]]*(components|targets)[[:space:]]*=[[:space:]]*\[[^]]*$' rust-toolchain.toml; then verifiable=false; fi
fi

toolchain_ready() {
  [ "$verifiable" = true ] || return 1
  [[ $channel =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || $channel =~ ^(stable|beta|nightly)-[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || return 1
  local version host installed targets item
  version=$(RUSTUP_AUTO_INSTALL=0 rustup run "$channel" rustc -vV 2>/dev/null) || return 1
  host=$(sed -n 's/^host: //p' <<<"$version")
  installed=$(RUSTUP_AUTO_INSTALL=0 rustup component list --installed --toolchain "$channel" 2>/dev/null) || return 1
  for item in $wanted_components; do
    grep -Fxq -e "$item" -e "$item-$host" <<<"$installed" || return 1
  done
  targets=$(RUSTUP_AUTO_INSTALL=0 rustup target list --installed --toolchain "$channel" 2>/dev/null) || return 1
  for item in $wanted_targets; do
    grep -Fxq -e "$item" <<<"$targets" || return 1
  done
}

if [[ ${1:-} == --check ]]; then
  PATH="$HOME/.cargo/bin:$PATH" toolchain_ready || exit 1
  exit 0
fi

GITHUB_PATH="" ensure_rustup
if toolchain_ready; then
  echo "Rust $channel with every requested component and target is already installed, so nothing is downloaded from static.rust-lang.org"
  if [ -n "$TOOLCHAIN" ]; then rustup override set "$TOOLCHAIN"; fi
  exit 0
fi
if [ -n "$TOOLCHAIN" ]; then
  with_retries rustup toolchain install "$TOOLCHAIN" --profile minimal
  rustup override set "$TOOLCHAIN"
else
  with_retries rustup toolchain install --profile minimal
fi
if [ -n "$COMPONENTS" ]; then
  read -r -a comp_list <<<"$COMPONENTS"
  with_retries rustup component add "${comp_list[@]}"
fi
if [ -n "$TARGET" ]; then
  with_retries rustup target add "$TARGET"
fi
echo "Rust toolchain installation completed in ${SECONDS}s"
