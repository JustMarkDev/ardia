#!/usr/bin/env bash
set -euo pipefail

usage="usage: [IOS_FULL=true] [IOS_LAND=true] scripts/ci/ios-changes.sh <base commit> [<head commit, default HEAD>]
Prints app=true|false and packages=true|false: whether the iOS workflow's simulator build (app) and its Swift
package tests (packages) read a file that changed between the two commits. Pure core-rs xcframework and
packages/sync changes defer the simulator build until IOS_LAND=true. A missing or unknown base, or
IOS_FULL=true, prints true for both."

case "${1:-}" in -h | --help) echo "$usage"; exit 0 ;; esac
[ $# -ge 1 ] && [ $# -le 2 ] || { echo "$usage" >&2; exit 2; }
base=$1
head=${2:-HEAD}

xcframework=(
  packages/core-rs/Cargo.toml
  packages/core-rs/Cargo.lock
  packages/core-rs/rust-toolchain.toml
  packages/core-rs/.cargo
  packages/core-rs/include
  packages/core-rs/scripts/build-xcframework.sh
  packages/core-rs/crates/ardia-crypto
  packages/core-rs/crates/ardia-sync-core
  packages/core-rs/crates/ardia-ffi
  packages/core-rs/crates/ardia-import-core
  packages/core-rs/crates/ardia-import-ffi
  packages/core-rs/crates/ardia-apple-ffi
  ":(exclude,glob)packages/core-rs/crates/*/tests/**"
  .github/actions/core-rs-xcframework
  scripts/ci/rustup.sh
)
shared=(
  .github/workflows/ios.yml
  scripts/ci/ios-changes.sh
)
app_direct=(
  "${shared[@]}"
  apps/phone/ios
  apps/phone/package.json
  apps/phone/pnpm-lock.yaml
  apps/phone/pnpm-workspace.yaml
  apps/phone/app.json
  apps/phone/patches
  apps/iphone/scripts/check-privacy-keys
  scripts/ci/pod-install.sh
  packages/phone/ios
  packages/phone/package.json
  packages/phone/expo-module.config.json
)
app=(
  "${app_direct[@]}"
  "${xcframework[@]}"
  packages/sync/Package.swift
  packages/sync/ios
)
packages=(
  "${xcframework[@]}"
  "${shared[@]}"
  packages/core-rs/tests
  packages/phone/ios
  packages/sync
  packages/core
  apps/phone/ios/Ardia
  apps/phone/scripts/bundle-shared.mjs
  apps/phone/src/components/ui/LookViews.tsx
  apps/phone/src/components/ui/tokens.ts
  packages/phone/android/ardia-design/src/main/java/com/ardia/design/FrostedStyle.kt
  packages/phone/android/src/main/java/com/ardia/phone/LiquidGlass.kt
  ":(exclude,glob)packages/sync/**/*.md"
  ":(exclude,glob)packages/sync/**/*.test.ts"
  ":(exclude,glob)packages/core/**/*.test.ts"
)

touched() {
  if git diff --quiet "$base" "$head" -- "$@"; then echo false; else echo true; fi
}

if [ "${IOS_FULL:-}" = true ] || [[ "$base" =~ ^0+$ ]] || ! git cat-file -e "$base^{commit}" 2>/dev/null; then
  echo "app=true"
  echo "packages=true"
  exit 0
fi
if [ "${IOS_LAND:-}" = true ]; then
  echo "app=$(touched "${app[@]}")"
else
  echo "app=$(touched "${app_direct[@]}")"
fi
echo "packages=$(touched "${packages[@]}")"
