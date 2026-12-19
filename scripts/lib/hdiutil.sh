#!/usr/bin/env bash

HDIUTIL_BUSY=16
HDIUTIL_ATTEMPTS=5

hdiutil_retry() {
  local cleanup="$1" attempt status
  shift
  for ((attempt = 1; attempt <= HDIUTIL_ATTEMPTS; attempt++)); do
    status=0
    hdiutil "$@" || status=$?
    [ "$status" = "$HDIUTIL_BUSY" ] || return "$status"
    [ "$attempt" -lt "$HDIUTIL_ATTEMPTS" ] || break
    echo "    hdiutil $1: Resource busy (attempt $attempt of $HDIUTIL_ATTEMPTS), cleaning up and retrying" >&2
    "$cleanup"
    sleep "$((attempt * 2))"
  done
  echo "error: hdiutil $1 stayed Resource busy after $HDIUTIL_ATTEMPTS attempts" >&2
  return "$HDIUTIL_BUSY"
}
