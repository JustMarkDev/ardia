#!/usr/bin/env bash
set -euo pipefail

archive=target/cargo-cache.tar
native_tar="$(cygpath -u "${SYSTEMROOT:-C:/Windows}")/System32/tar.exe"
windows_tar() {
  if [[ ! -x $native_tar ]] || ! "$native_tar" "$@"; then
    tar "$@"
  fi
}

if [[ $1 == unpack && ! -f $archive ]]; then
  if [[ -f target/fingerprints.tar ]]; then
    windows_tar -xf target/fingerprints.tar
    rm target/fingerprints.tar
  fi
  exit 0
fi

stage=$(mktemp -d "$RUNNER_TEMP/cargo-cache.XXXXXXXX")
if [[ $1 == unpack ]]; then
  windows_tar -xf "$archive" -C "$stage"
  rm "$archive"
  rmdir target 2>/dev/null || true
fi

while IFS= read -r path; do
  path=${path%$'\r'}
  case "$path" in
    "") continue ;;
    target) dest=target ;;
    \~/.cargo/registry/index|\~/.cargo/registry/cache|\~/.cargo/git/db)
      path=${path#\~/}
      dest="$HOME/$path" ;;
    *) echo "::error::Unsupported Windows Cargo cache path: $path"; exit 1 ;;
  esac
  if [[ $1 == pack ]]; then
    [[ -d $dest ]] || continue
    mkdir -p "$stage/$(dirname "$path")"
    mv "$dest" "$stage/$path"
  elif [[ -d $stage/$path ]]; then
    if [[ -d $dest ]]; then
      cp -a "$stage/$path/." "$dest/"
    else
      mkdir -p "$(dirname "$dest")"
      mv "$stage/$path" "$dest"
    fi
  fi
done <<< "$CACHE_PATHS"

if [[ $1 == pack ]]; then
  mkdir -p target
  windows_tar --format=pax -cf "$archive" -C "$stage" .
fi
