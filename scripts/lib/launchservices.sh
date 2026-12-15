#!/usr/bin/env bash

ardia_ls_usage() {
  cat <<'EOF'
usage: scripts/lib/launchservices.sh forget [--strict] <app or dir>... | sweep [--dry-run] | reclaim

Keeps scratch Ardia.app copies out of macOS LaunchServices, so an https link or OAuth callback opens the installed
/Applications/Ardia.app instead of a test copy a script unpacked, signed, mounted or launched.

  forget [--strict] <path>...
                     unregister every .app at or under each path (never one in /Applications or ~/Applications),
                     then re-register the installed app; call it from a script's EXIT trap before it deletes
                     its scratch folder; --strict exits non-zero if unregister or reclaim fails
  sweep [--dry-run]  unregister every com.ardia.browser bundle LaunchServices knows under ~/ardia-scratch, /tmp,
                     /private/tmp, the per-user temp folders or a target/ folder, then re-register the installed app;
                     --dry-run only lists them
  reclaim            re-register the installed app when it exists

Source it to call ardia_ls_forget, ardia_ls_sweep and ardia_ls_reclaim from a script. Without lsregister (not macOS)
every command does nothing. Overrides: ARDIA_LSREGISTER (the lsregister tool), ARDIA_INSTALLED_APP (default
/Applications/Ardia.app), ARDIA_LS_HOME (default $HOME, for ~/ardia-scratch and ~/Applications).
EOF
}

ardia_ls_tool() {
  printf '%s\n' "${ARDIA_LSREGISTER:-/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister}"
}

ardia_ls_installed() {
  printf '%s\n' "${ARDIA_INSTALLED_APP:-/Applications/Ardia.app}"
}

ardia_ls_real() {
  (cd -P "$1" 2>/dev/null && pwd) || printf '%s\n' "$1"
}

ardia_ls_lower() {
  printf '%s' "$1" | tr '[:upper:]' '[:lower:]'
}

ardia_ls_protected() {
  local real installed folder spelling lowered
  real="$(ardia_ls_real "$1")"
  installed="$(ardia_ls_real "$(ardia_ls_installed)")"
  [ "$real" = "$installed" ] && return 0
  lowered="$(ardia_ls_lower "$real")"
  for folder in /Applications "${ARDIA_LS_HOME:-$HOME}/Applications"; do
    for spelling in "$folder" "$(ardia_ls_real "$folder")"; do
      spelling="$(ardia_ls_lower "${spelling%/}")"
      case "$lowered" in
        "$spelling"/*) return 0 ;;
      esac
    done
  done
  return 1
}

ardia_ls_bundles() {
  local path="$1"
  [ -d "$path" ] && [ ! -L "$path" ] || return 0
  case "$path" in
    *.app | *.app/) printf '%s\0' "${path%/}" ;;
    *) find "$path" -type d -name '*.app' -prune -print0 2>/dev/null || true ;;
  esac
}

ardia_ls_reclaim() {
  local tool installed
  tool="$(ardia_ls_tool)"
  installed="$(ardia_ls_installed)"
  [ -x "$tool" ] && [ -d "$installed" ] || return 0
  "$tool" -f "$installed" >/dev/null 2>&1
}

ardia_ls_forget() {
  local strict=0 status=0 tool path app
  if [ "${1:-}" = "--strict" ]; then
    strict=1
    shift
  fi
  tool="$(ardia_ls_tool)"
  [ -x "$tool" ] || return 0
  for path in "$@"; do
    [ -n "$path" ] || continue
    while IFS= read -r -d '' app; do
      [ -n "$app" ] || continue
      ardia_ls_protected "$app" && continue
      if ! "$tool" -u "$app" >/dev/null 2>&1; then
        [ "$strict" = 1 ] && printf 'failed to unregister %s\n' "$app" >&2
        status=1
      fi
    done < <(ardia_ls_bundles "$path")
  done
  if ! ardia_ls_reclaim; then
    [ "$strict" = 1 ] && printf 'failed to register %s\n' "$(ardia_ls_installed)" >&2
    status=1
  fi
  [ "$strict" = 1 ] && return "$status"
  return 0
}

ardia_ls_scratch_path() {
  local home="${ARDIA_LS_HOME:-$HOME}"
  case "$1" in
    "$home"/ardia-scratch/* | /tmp/* | /private/tmp/* | /var/folders/* | /private/var/folders/* | */target/*) return 0 ;;
  esac
  return 1
}

ardia_ls_registered_ardia() {
  "$(ardia_ls_tool)" -dump 2>/dev/null | awk '
    /^-----/ { path = ""; next }
    /^path:/ { path = $0; sub(/^path:[ \t]*/, "", path); sub(/ \(0x[0-9a-fA-F]+\)$/, "", path); next }
    /^identifier:/ {
      id = $0; sub(/^identifier:[ \t]*/, "", id); sub(/[ \t]+$/, "", id)
      if (id == "com.ardia.browser" && path != "" && path !~ /\/Contents\//) print path
    }
  ' | sort -u
}

ardia_ls_sweep() {
  local dry=0 tool app found=0 status=0
  case "${1:-}" in
    "") ;;
    --dry-run) dry=1 ;;
    *) ardia_ls_usage >&2; return 2 ;;
  esac
  tool="$(ardia_ls_tool)"
  if [ ! -x "$tool" ]; then
    echo "no lsregister at $tool; nothing to sweep"
    return 0
  fi
  while IFS= read -r app; do
    [ -n "$app" ] || continue
    ardia_ls_scratch_path "$app" || continue
    ardia_ls_protected "$app" && continue
    found=$((found + 1))
    if [ ! -d "$app" ]; then
      printf '%-17s %s\n' stale "$app"
    elif [ "$dry" = 1 ]; then
      printf '%-17s %s\n' would-unregister "$app"
    elif "$tool" -u "$app" >/dev/null 2>&1; then
      printf '%-17s %s\n' unregistered "$app"
    else
      printf '%-17s %s\n' failed "$app"
      status=1
    fi
  done < <(ardia_ls_registered_ardia)
  [ "$found" -gt 0 ] || echo "no scratch com.ardia.browser bundles registered"
  if [ -d "$(ardia_ls_installed)" ]; then
    if [ "$dry" = 1 ]; then
      printf '%-17s %s\n' would-register "$(ardia_ls_installed)"
    elif ardia_ls_reclaim; then
      printf '%-17s %s\n' registered "$(ardia_ls_installed)"
    else
      printf '%-17s %s\n' register-failed "$(ardia_ls_installed)"
      status=1
    fi
  fi
  return "$status"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  set -euo pipefail
  command="${1:-}"
  [ $# -eq 0 ] || shift
  case "$command" in
    forget) ardia_ls_forget "$@" ;;
    sweep) ardia_ls_sweep "$@" ;;
    reclaim) ardia_ls_reclaim ;;
    -h | --help) ardia_ls_usage ;;
    *) ardia_ls_usage >&2; exit 2 ;;
  esac
fi
